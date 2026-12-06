//! The loop itself: [`drive`] takes the next step of [`super::plan::next`]
//! until a turn is out, the pilot is awaited, or the work is done.
//!
//! A turn of a model is never awaited here. The loop writes its line (the
//! reservation with it), asks the window for the turn through
//! [`Effects::emit`], and returns: the answer comes back through
//! [`report_turn`], a command, which keeps the reply and drives again. No
//! promise and no bare task holds the work (ADR-0018): what is in flight is
//! a row, and whether this process is the one making the call is [`live`].

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sqlx_sqlite::SqlitePool;

use super::budget::{self, Price, Prices};
pub use super::decision::{decide, Decision};
use super::ledger::{self, Intent, LoadError, Refusal, SeatRow, Snapshot};
use super::parallel_glue;
use super::plan::{self, Idle, Next, Step};
use super::plan_set;
use super::turns::{self, BuilderReply, TurnReport, TurnRequest};
use super::verdict;
pub use super::verdict::{Case, Judged};
use super::{Outcome, Phase, State, Status, MAX_REPRISES, TURN_DEADLINE};
use crate::code::team::cards::{self, Author, Card, LogKind};
use crate::code::team::roles;
use crate::domain::types::AppError;

// --- What is alive -----------------------------------------------------------

/// The lines this process is making the call of, each with when it was
/// handed out and how long it may stay out.
static LIVE: LazyLock<Mutex<HashMap<String, (Instant, Duration)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn live_set() -> MutexGuard<'static, HashMap<String, (Instant, Duration)>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether THIS process is making the call of `line_id`. Memory, never the
/// database: after a restart nothing is live, which is how a line left
/// `intended` is known for lost. A turn handed to the window has a deadline
/// ([`TURN_DEADLINE`]): past it the line is no longer alive, so a window that
/// was reloaded does not hold it until the next launch.
#[must_use]
pub fn live(line_id: &str) -> bool {
    live_set()
        .get(line_id)
        .is_some_and(|(since, deadline)| since.elapsed() < *deadline)
}

/// When `line_id` stops being alive, if it is: the moment a wake must bring
/// the loop back to it ([`super::surface::Wakes`]).
fn live_until(line_id: &str) -> Option<Instant> {
    live_set()
        .get(line_id)
        .map(|(since, deadline)| *since + *deadline)
}

fn mark_live(line_id: &str) {
    mark_live_for(line_id, TURN_DEADLINE);
}

/// Alive for `deadline` only.
pub fn mark_live_for(line_id: &str, deadline: Duration) {
    live_set().insert(line_id.to_string(), (Instant::now(), deadline));
}

fn unmark(line_id: &str) {
    live_set().remove(line_id);
}

/// The claims whose turn was made and handed back to the window (lot C7.6,
/// pass 4, B1): the only reports of "not started" the loop believes. A claim
/// is handed back once; a duplicate or late report of the same claim finds
/// nothing and changes nothing, so it cannot re-arm a line that was handed
/// again and is running. Memory, like what is alive.
static HANDED_BACK: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn handed_back_set() -> MutexGuard<'static, HashSet<String>> {
    HANDED_BACK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A window claimed the turn of `line_id`: nothing of an earlier claim is
/// left to be reported.
pub(super) fn claim_taken(line_id: &str) {
    handed_back_set().remove(line_id);
}

/// The turn of `line_id` was made and its output is handed to the window.
pub(super) fn claim_handed_back(line_id: &str) {
    handed_back_set().insert(line_id.to_string());
}

fn take_handed_back(line_id: &str) -> bool {
    handed_back_set().remove(line_id)
}

/// The turns whose line is written and whose window could not be reached
/// because no window held the lease any more when they were sent (N-I): a
/// lease that ran out between the guard and the send. Nothing left this
/// process, so no call can have been made. The line stays `intended` and
/// alive, and the next drive hands the same turn to the next holder: no
/// attempt is spent and nothing is counted. Memory, like what is alive: a
/// restart loses it, and the sweep then loses the line, counted, as for any
/// line a process left.
static UNSENT: LazyLock<Mutex<HashMap<String, TurnRequest>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn unsent_set() -> MutexGuard<'static, HashMap<String, TurnRequest>> {
    UNSENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Forgets the lines of this database that are live: what a restart is, for a
/// test. Scoped to a database so that the tests that run together never
/// forget one another's lines.
#[cfg(test)]
pub async fn forget_process_of(pool: &SqlitePool) {
    use sqlx::row::Row as _;
    let ids: Vec<String> = sqlx::query::query("SELECT id FROM code_team_lines")
        .fetch_all(pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|row| row.get("id"))
        .collect();
    let mut live = live_set();
    for id in ids {
        live.remove(&id);
    }
}

// --- What the world does for the loop ----------------------------------------

/// A card and what it needs to be worked on.
pub struct Work<'a> {
    pub mandate_id: &'a str,
    pub card: &'a Card,
    pub tree: &'a str,
    pub author_model: &'a str,
    pub builder_model: &'a str,
    /// The tree before the builder's code (step 0), once taken.
    pub base_tree: Option<&'a str>,
    /// The print of the adopted batch, once adopted.
    pub batch: Option<&'a str>,
    /// The team is confidential: what `Effects::case` hands to
    /// `Case::new`, which has no default (audit of 2026-12-04, B10).
    pub private_only: bool,
}

/// What the check author's reply became.
pub struct Adopted {
    /// `Adopted`, `Refused`, `Ok` (a kind that takes none) or `Silent`.
    pub outcome: Outcome,
    pub batch: String,
    pub reasons: String,
}

/// What a control found. The exit codes decided it, never a model.
pub struct Controlled {
    pub outcome: Outcome,
    /// The failing output exactly, for the builder's reprise.
    pub failing: String,
    pub report: Value,
}

/// What the loop asks of the world. The app's own implementation is
/// [`super::effects::AppEffects`]; the tests', a script.
#[allow(async_fn_in_trait)]
pub trait Effects: Sync {
    fn price(&self, model: &str) -> Option<Price>;
    /// What the operator declares of a model's privacy now. The default
    /// declares nothing, so a confidential team asks no seat of an effect
    /// that did not say (it fails closed).
    fn privacy(&self, _model: &str) -> Option<String> {
        None
    }
    /// Asks the window to make a turn: `Ok` once it is handed over.
    fn emit(&self, turn: &TurnRequest) -> Result<(), String>;
    /// The tree before the builder's code, taken for this card.
    async fn base_tree(&self, work: &Work<'_>) -> Result<String, String>;
    /// Adopts the check author's reply. No model, no cost.
    async fn adopt(&self, work: &Work<'_>, reply: &str) -> Adopted;
    /// The adopted checks' text, for the builder to read.
    async fn visible_checks(&self, work: &Work<'_>) -> Vec<(String, String)>;
    /// Runs the checks over the builder's tree, then the project's.
    async fn control(&self, work: &Work<'_>) -> Controlled;
    /// Whether a surface listens to the turns (the handshake,
    /// [`super::surface`]): without one no turn is reserved.
    fn surface_listening(&self) -> bool;
    /// Whether a runtime is free for a turn (lot C7.6, pass 2): the team
    /// holds fewer places than it may, and the chats' own leave one. Asked
    /// before any reservation, as the handshake is. No default: every
    /// implementor says it (pass 3), so that none can forget to.
    fn runtime_place(&self) -> bool;
    /// What each seat of the verdict is sent, made from the evidence of the
    /// card, BEFORE anything is reserved.
    async fn case(&self, work: &Work<'_>, control: &Controlled) -> Result<Case, String>;
    /// The seats judge: one call each, on `case`. A paid call.
    async fn judge(&self, models: &[String], case: &Case) -> Judged;
    /// The whole mandate is done: the global verdict, the review, the PR.
    async fn finish(&self, mandate_id: &str) -> Result<(), String>;
    /// The app's data folder, where the trees of parallel builders are
    /// watched (lot C7.7). `None` for effects that have no trees: a loop in
    /// parallel then stops, said, rather than work in the person's folder.
    fn team_data_dir(&self) -> Option<std::path::PathBuf> {
        None
    }
}

// --- The loop -----------------------------------------------------------------

/// Said when a turn waits for a runtime: nothing was reserved.
pub const NO_RUNTIME_PLACE: &str =
    "No runtime is free for the team's turn: a chat in Code mode holds the place, or another turn of the team does. The turn waits.";

/// How a drive ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Drove {
    /// A turn is out: the report continues the loop.
    Parked(String),
    /// The pilot, or the person, is awaited.
    Waiting(String),
    Finished,
    /// Said, not skipped.
    Stopped(String),
    /// Nothing was done and nothing spent, and the loop stays as it was: no
    /// surface listens yet, or the database was busy. The next drive goes on.
    Later(String),
    NotRunning,
}

fn storage(error: &AppError) -> String {
    format!("{}: {}", error.code, error.message)
}

/// What a storage error does to the loop: a busy database changes nothing
/// and the next drive goes on, anything else stops it.
fn on_error(error: &AppError) -> Flow {
    if ledger::transient(error) {
        Flow::Later(storage(error))
    } else {
        Flow::Stop(storage(error))
    }
}

async fn stop(pool: &SqlitePool, mandate: &str, why: String) -> Drove {
    if ledger::set_status(pool, mandate, Status::Failed, &why)
        .await
        .is_err()
    {
        // Not even said: the loop stays as it was, and the next drive finds
        // the same reason again.
        return Drove::Later(why);
    }
    Drove::Stopped(why)
}

/// What a flow that ended the drive becomes.
async fn ended(pool: &SqlitePool, mandate: &str, flow: Flow) -> Option<Drove> {
    match flow {
        Flow::Continue => None,
        Flow::Parked(line) => Some(Drove::Parked(line)),
        Flow::Later(why) => Some(Drove::Later(why)),
        Flow::Stop(why) => Some(stop(pool, mandate, why).await),
    }
}

/// One drive at a time for a mandate in this process: two (a sweep and a
/// report, a start and a decision) never read the same rows and both take
/// the next step.
static DRIVING: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) async fn exclusive(mandate_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    let gate = DRIVING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(mandate_id.to_string())
        .or_default()
        .clone();
    gate.lock_owned().await
}

/// Takes the loop of `mandate_id` as far as it goes.
pub async fn drive<E: Effects>(pool: &SqlitePool, fx: &E, mandate_id: &str) -> Drove {
    let _alone = exclusive(mandate_id).await;
    drive_held(pool, fx, mandate_id).await
}

/// [`drive`], the caller holding [`exclusive`]. However it ends, it leaves
/// the wake the next hello of the surface reads (N-E): a loop that waited on
/// a busy database is driven again at the next hello, a turn out is looked
/// at again when its deadline passes, and a loop that has nothing more to
/// do for the app forgets its wake.
pub(super) async fn drive_held<E: Effects>(pool: &SqlitePool, fx: &E, mandate_id: &str) -> Drove {
    let drove = drive_steps(pool, fx, mandate_id).await;
    wake_after(mandate_id, &drove);
    if matches!(drove, Drove::Finished | Drove::Stopped(_)) {
        forget_roles_of(pool, mandate_id).await;
    }
    drove
}

/// The loop of `mandate_id` ended: the roles the guard bound to the runs of
/// its turns are forgotten, and those runs are no team's any more (C7.6,
/// pass 3, B5). Only now: while the loop lives, a run that is resumed finds
/// its role bound and a session of another role is refused.
pub(super) async fn forget_roles_of(pool: &SqlitePool, mandate_id: &str) {
    let Ok(snapshot) = ledger::load(pool, mandate_id).await else {
        return;
    };
    for line in &snapshot.lines {
        if let Some(run) = line.detail["session"].as_str() {
            crate::code::team::guard::forget_run(run);
        }
    }
}

/// The loops that wait for a runtime place now, and the ones whose wait
/// changed since a caller last said so (D2). Memory, like what is alive: a
/// hint to the surface, never the truth.
#[derive(Default)]
struct PlaceWaits {
    waiting: std::collections::HashSet<String>,
    changed: std::collections::HashSet<String>,
}

static PLACE_WAITS: LazyLock<Mutex<PlaceWaits>> =
    LazyLock::new(|| Mutex::new(PlaceWaits::default()));

fn place_waits() -> MutexGuard<'static, PlaceWaits> {
    PLACE_WAITS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes whether `mandate_id` waits for a place now, and that the surface
/// is to be told when this is a change.
fn note_place_wait(mandate_id: &str, waits: bool) {
    let mut waits_for = place_waits();
    let was = waits_for.waiting.contains(mandate_id);
    if waits == was {
        return;
    }
    if waits {
        waits_for.waiting.insert(mandate_id.to_string());
    } else {
        waits_for.waiting.remove(mandate_id);
    }
    waits_for.changed.insert(mandate_id.to_string());
}

/// Whether the loop of `mandate_id` waits for a runtime place now.
#[must_use]
pub fn waits_for_place(mandate_id: &str) -> bool {
    place_waits().waiting.contains(mandate_id)
}

/// Whether the wait of `mandate_id` for a place began or ended since the
/// last time this was asked: the event of the loop that tells the surface,
/// once, so that nothing polls for it.
#[must_use]
pub fn take_place_wait_change(mandate_id: &str) -> bool {
    place_waits().changed.remove(mandate_id)
}

fn wake_after(mandate_id: &str, drove: &Drove) {
    let wakes = &*super::surface::WAKES;
    note_place_wait(
        mandate_id,
        matches!(drove, Drove::Later(why) if why == NO_RUNTIME_PLACE),
    );
    match drove {
        Drove::Later(_) => wakes.at(mandate_id, Instant::now()),
        Drove::Parked(line) => {
            wakes.at(mandate_id, live_until(line).unwrap_or_else(Instant::now));
        }
        Drove::Waiting(_) | Drove::Finished | Drove::Stopped(_) | Drove::NotRunning => {
            wakes.forget(mandate_id);
        }
    }
}

async fn drive_steps<E: Effects>(pool: &SqlitePool, fx: &E, mandate_id: &str) -> Drove {
    // A loop is a bounded thing: a plan that never settles would be a bug,
    // and stops here rather than spins.
    let mut recovered = false;
    for _ in 0..10_000 {
        let snapshot = match ledger::load(pool, mandate_id).await {
            Ok(snapshot) => snapshot,
            Err(LoadError::Missing) => return Drove::NotRunning,
            Err(LoadError::Illegible(bad)) => return stop(pool, mandate_id, bad.sentence()).await,
            Err(LoadError::Db(error)) if ledger::transient(&error) => {
                return Drove::Later(storage(&error))
            }
            Err(LoadError::Db(error)) => return Drove::Stopped(storage(&error)),
        };
        if let Some(later) = hand_again(pool, fx, &snapshot).await {
            return later;
        }
        // What a restart finds of merges and trees is settled FIRST, so that
        // the plan reads the rows as they stand after it.
        if snapshot.row.parallel > 0 && !recovered {
            recovered = true;
            if let Err(error) = parallel_glue::recover(pool, fx, mandate_id).await {
                if !ledger::transient(&error) {
                    return stop(pool, mandate_id, storage(&error)).await;
                }
                return Drove::Later(storage(&error));
            }
        }
        let owned = match parallel_glue::context(pool, &snapshot).await {
            Ok(owned) => owned,
            Err(error) => {
                return match on_error(&error) {
                    Flow::Later(why) => Drove::Later(why),
                    _ => Drove::Stopped(storage(&error)),
                }
            }
        };
        let parallel = owned.is_some();
        let nexts = match &owned {
            Some(owned) => plan_set::next_set(&snapshot, &live, &owned.ctx()),
            None => vec![plan::next(&snapshot, &live)],
        };
        for next in nexts {
            match next {
                Next::Idle(Idle::NotRunning) => return Drove::NotRunning,
                Next::Idle(Idle::InFlight(line)) => return Drove::Parked(line),
                Next::Idle(Idle::Finished) => {
                    if let Err(error) =
                        ledger::set_status(pool, mandate_id, Status::Finished, "").await
                    {
                        return Drove::Later(storage(&error));
                    }
                    return Drove::Finished;
                }
                Next::Idle(Idle::WaitingPilot(task)) => {
                    return wait(pool, mandate_id, &format!("decision:{task}")).await;
                }
                Next::Idle(Idle::WaitingAnswer(task)) => {
                    return wait(pool, mandate_id, &format!("answer:{task}")).await;
                }
                Next::Recover(ids) => {
                    for id in ids {
                        if let Err(error) = ledger::lose(pool, &id).await {
                            return match on_error(&error) {
                                Flow::Later(why) => Drove::Later(why),
                                _ => Drove::Stopped(storage(&error)),
                            };
                        }
                    }
                }
                Next::Resume(id) => {
                    if let Err(error) = resume_line(pool, fx, &snapshot, &id).await {
                        if let Some(drove) = ended(pool, mandate_id, on_error(&error)).await {
                            return drove;
                        }
                    }
                }
                Next::MarkDone(task) => {
                    if let Err(error) = ledger::set_card_status(pool, &task, "done").await {
                        return match on_error(&error) {
                            Flow::Later(why) => Drove::Later(why),
                            _ => Drove::Stopped(storage(&error)),
                        };
                    }
                }
                Next::Pilot { task_id, why } => {
                    let _ = ledger::set_card_status(pool, &task_id, "paused").await;
                    return wait(
                        pool,
                        mandate_id,
                        &format!("decision:{task_id}:{}", why.as_str()),
                    )
                    .await;
                }
                Next::Stop(bad) => return stop(pool, mandate_id, bad.sentence()).await,
                Next::Finish => match finish(pool, fx, &snapshot).await {
                    Ok(()) => return Drove::Finished,
                    Err(Flow::Stop(why)) => return stop(pool, mandate_id, why).await,
                    Err(Flow::Later(why)) => return Drove::Later(why),
                    Err(_) => return Drove::Finished,
                },
                Next::Run(step) => {
                    let flow = run_step(pool, fx, &snapshot, &step).await;
                    // With builders in parallel a turn that is out is no end
                    // of the drive: the others go on.
                    let flow = match flow {
                        Flow::Parked(_) if parallel => Flow::Continue,
                        other => other,
                    };
                    if let Some(drove) = ended(pool, mandate_id, flow).await {
                        return drove;
                    }
                }
                Next::Merge(task) => {
                    let flow = parallel_glue::merge_step(pool, fx, &snapshot, &task).await;
                    if let Some(drove) = ended(pool, mandate_id, flow).await {
                        return drove;
                    }
                }
            }
        }
    }
    stop(pool, mandate_id, "The loop did not settle.".into()).await
}

async fn wait(pool: &SqlitePool, mandate: &str, why: &str) -> Drove {
    if let Err(error) = ledger::set_status(pool, mandate, Status::Waiting, why).await {
        return Drove::Later(storage(&error));
    }
    Drove::Waiting(why.to_string())
}

async fn finish<E: Effects>(pool: &SqlitePool, fx: &E, snapshot: &Snapshot) -> Result<(), Flow> {
    fx.finish(&snapshot.row.mandate_id)
        .await
        .map_err(Flow::Stop)?;
    kill_point!("finish_after_fx");
    ledger::note(
        pool,
        &Intent {
            mandate_id: &snapshot.row.mandate_id,
            task_id: "",
            phase: Phase::Finish,
            attempt: 0,
            turn: 0,
            role: "app",
            tree: &snapshot.row.tree,
            paid: false,
            wanted_usd: 0.0,
            floor_usd: 0.0,
            detail: json!({}),
        },
        Outcome::Finished,
    )
    .await
    .map_err(|error| on_error(&error))?;
    ledger::set_status(pool, &snapshot.row.mandate_id, Status::Finished, "")
        .await
        .map_err(|error| on_error(&error))
}

pub(super) enum Flow {
    Continue,
    Parked(String),
    /// Nothing done, nothing spent, the loop as it was: a later drive goes on.
    Later(String),
    Stop(String),
}

fn family(model: &str) -> Option<&'static str> {
    roles::family_of(model)
}

/// The families of the roster the loop froze, checked at every turn: the
/// check author and every verdict seat on another family than the
/// builder's, and every model known. Refused otherwise, never bent.
fn families_hold(row: &ledger::LoopRow) -> Result<(), String> {
    let builder = row
        .model_of("builder")
        .and_then(family)
        .ok_or("The builder's model has no known family.")?;
    for role in ["check_author", "verdict"] {
        for model in row.models_of(role) {
            let found = family(model)
                .ok_or_else(|| format!("The {role}'s model {model} has no known family."))?;
            if found == builder {
                return Err(format!(
                    "The {role} would run on the builder's family ({builder}): refused."
                ));
            }
        }
    }
    Ok(())
}

/// The run a card's builder kept within `attempt` (parallel loops).
fn card_session(snapshot: &Snapshot, task: &str, attempt: i64) -> Option<String> {
    snapshot
        .lines_of(task)
        .into_iter()
        .rev()
        .filter(|line| line.phase == Phase::Code && line.attempt == attempt)
        .find_map(|line| line.detail["session"].as_str().map(str::to_string))
        .filter(|session| !session.is_empty())
}

fn card_of<'a>(cards: &'a [Card], id: &str) -> Option<&'a Card> {
    cards.iter().find(|card| card.id == id)
}

/// The last value `key` of a card's lines' detail, searching newest first.
fn detail_of(snapshot: &Snapshot, task: &str, phase: Phase, key: &str) -> Option<String> {
    snapshot
        .lines_of(task)
        .into_iter()
        .rev()
        .filter(|line| line.phase == phase)
        .find_map(|line| line.detail[key].as_str().map(str::to_string))
}

#[allow(clippy::too_many_lines)]
async fn run_step<E: Effects>(pool: &SqlitePool, fx: &E, snapshot: &Snapshot, step: &Step) -> Flow {
    let mandate = snapshot.row.mandate_id.as_str();
    let cards = match cards::list(pool, mandate).await {
        Ok(cards) => cards,
        Err(error) => return on_error(&error),
    };
    let Some(card) = card_of(&cards, &step.task_id) else {
        return Flow::Stop("A card of the loop is gone.".into());
    };
    if let Err(why) = families_hold(&snapshot.row) {
        return Flow::Stop(why);
    }
    let row = &snapshot.row;
    let tree = match parallel_glue::card_tree(pool, fx, snapshot, &card.id).await {
        Ok(tree) => tree,
        Err(flow) => return flow,
    };
    let base_tree = detail_of(snapshot, &card.id, Phase::Checks, "baseTree");
    let batch = detail_of(snapshot, &card.id, Phase::Checks, "batch").filter(|b| !b.is_empty());
    let work = Work {
        mandate_id: mandate,
        card,
        tree: &tree,
        author_model: row.model_of("check_author").unwrap_or_default(),
        builder_model: row.model_of("builder").unwrap_or_default(),
        base_tree: base_tree.as_deref(),
        batch: batch.as_deref(),
        private_only: row.composition == roles::CONFIDENTIAL,
    };
    let note = |role: &'static str, outcome: Outcome, detail: Value| {
        let intent = Intent {
            mandate_id: mandate,
            task_id: &card.id,
            phase: step.phase,
            attempt: step.attempt,
            turn: step.turn,
            role,
            tree: &tree,
            paid: false,
            wanted_usd: 0.0,
            floor_usd: 0.0,
            detail,
        };
        async move { ledger::note(pool, &intent, outcome).await }
    };
    match step.phase {
        Phase::Checks => {
            let _ = ledger::set_card_status(pool, &card.id, "checks").await;
            if step.role == "app" {
                return done(note("app", Outcome::Ok, json!({"batch": ""})).await);
            }
            let base = match fx.base_tree(&work).await {
                Ok(base) => base,
                Err(why) => return Flow::Stop(format!("The tree could not be captured: {why}")),
            };
            let prompt = turns::author_prompt(&row.brief, &role_block("check_author"), card);
            turn(
                pool,
                fx,
                snapshot,
                step,
                card,
                &tree,
                &prompt,
                json!({"baseTree": base}),
                None,
            )
            .await
        }
        Phase::Code => {
            let _ = ledger::set_card_status(pool, &card.id, "building").await;
            let visible = fx.visible_checks(&work).await;
            let failing = detail_of(snapshot, &card.id, Phase::Control, "failing")
                .filter(|_| step.attempt > 0);
            let prompt = turns::builder_prompt(
                &row.brief,
                &role_block("builder"),
                card,
                &visible,
                failing.as_deref(),
            );
            let mut detail = json!({});
            let session = if row.parallel > 0 {
                // A card's builder is its own, never another card's: its run
                // is kept for the card's attempt only.
                let session = card_session(snapshot, &card.id, step.attempt);
                detail["resume"] = json!(session);
                session
            } else {
                Some(row.builder_session.clone()).filter(|s| !s.is_empty())
            };
            turn(
                pool, fx, snapshot, step, card, &tree, &prompt, detail, session,
            )
            .await
        }
        Phase::Control => {
            let _ = ledger::set_card_status(pool, &card.id, "checking").await;
            if step.turn == 0 {
                let takes_checks = matches!(card.check_kind.as_str(), "red_green" | "green_green");
                if !takes_checks {
                    // A card of a kind with no checks: nothing to run, and
                    // the seats judge on the evidence.
                    return done(note("app", Outcome::Ok, json!({"failing": ""})).await);
                }
                if batch.is_none() {
                    // Checks were owed and none are held: never a green.
                    return done(
                        note(
                            "app",
                            Outcome::NotVerifiable,
                            json!({"failing": "No adopted checks are held for this card."}),
                        )
                        .await,
                    );
                }
                let controlled = fx.control(&work).await;
                return done(
                    note(
                        "app",
                        controlled.outcome,
                        json!({"failing": controlled.failing, "report": controlled.report}),
                    )
                    .await,
                );
            }
            seats(pool, fx, snapshot, step, card, &work).await
        }
        Phase::Decision => {
            let controls: Vec<&ledger::Line> = snapshot
                .lines_of(&card.id)
                .into_iter()
                .filter(|line| line.phase == Phase::Control && line.attempt == step.attempt)
                .collect();
            let green = controls.iter().any(|line| {
                line.turn == 0
                    && matches!(
                        line.outcome,
                        Some(Outcome::Ok | Outcome::Green | Outcome::GreenUnverified)
                    )
            });
            let held = controls
                .iter()
                .any(|line| line.turn == 1 && line.outcome == Some(Outcome::Held));
            let outcome = if green && held {
                Outcome::Done
            } else if step.attempt < MAX_REPRISES {
                Outcome::Retry
            } else {
                Outcome::Pilot
            };
            if let Err(error) = note("app", outcome, json!({})).await {
                return on_error(&error);
            }
            kill_point!("decision_after_note");
            match outcome {
                Outcome::Done => {
                    let _ = ledger::set_card_status(pool, &card.id, "done").await;
                }
                Outcome::Retry if step.attempt >= 1 => {
                    // A reprise that failed too: the builder's session is
                    // made new.
                    let _ = ledger::set_builder_session(pool, mandate, "").await;
                }
                Outcome::Pilot => {
                    let _ = ledger::set_card_status(pool, &card.id, "paused").await;
                    let _ = ledger::set_builder_session(pool, mandate, "").await;
                }
                _ => {}
            }
            Flow::Continue
        }
        Phase::Interview | Phase::Mandate | Phase::Finish => {
            Flow::Stop("A mandate-level phase was asked of a card.".into())
        }
    }
}

fn done(result: Result<ledger::Line, AppError>) -> Flow {
    match result {
        Ok(_) => Flow::Continue,
        Err(error) => on_error(&error),
    }
}

fn role_block(role: &str) -> String {
    roles::Roles::shipped()
        .ok()
        .and_then(|roles| roles.role(role).map(|found| found.prompt.clone()))
        .unwrap_or_default()
}

/// Why a paid line was not written, as a flow of the loop.
pub(super) async fn refused(pool: &SqlitePool, card: &Card, refusal: Refusal, what: &str) -> Flow {
    match refusal {
        Refusal::NoBudget { role } => Flow::Stop(format!(
            "The {role} has no budget left for this call: nothing was spent."
        )),
        Refusal::Busy => {
            // A line of the card is open. When this very process is making
            // it, the loop is simply where it was (two drives that meet are
            // no failure); otherwise something else holds the card or the
            // folder, and that is said.
            if let Ok(snapshot) = ledger::load(pool, &card.mandate_id).await {
                if let Some(line) = snapshot
                    .lines
                    .iter()
                    .find(|line| line.state.is_open() && line.task_id == card.id && live(&line.id))
                {
                    return Flow::Parked(line.id.clone());
                }
            }
            Flow::Stop("A turn of this card, or a builder in this folder, is already open.".into())
        }
        Refusal::NotRunning => Flow::Stop("The loop is not running.".into()),
        Refusal::Transient(why) => Flow::Later(why),
        Refusal::Db(why) => Flow::Stop(format!("{what}: {why}")),
    }
}

/// Writes the line of a paid turn (reserving), then asks the window.
#[allow(clippy::too_many_arguments)]
async fn turn<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    step: &Step,
    card: &Card,
    tree: &str,
    prompt: &str,
    mut detail: Value,
    session: Option<String>,
) -> Flow {
    let row = &snapshot.row;
    let Some(model) = row.model_of(step.role).map(str::to_string) else {
        return Flow::Stop(format!(
            "The roster has no model for the {} seat.",
            step.role
        ));
    };
    let Some(price) = fx.price(&model) else {
        return Flow::Stop(format!(
            "The operator has no price for {model}: the {} seat cannot be reserved.",
            step.role
        ));
    };
    // The handshake comes before any reservation: a turn nobody can take
    // would be reserved, lost at the next launch, and counted as spent.
    if !fx.surface_listening() {
        return Flow::Later("No surface listens to the team's turns yet.".into());
    }
    // And a place for its runtime: a turn that would wait for one after
    // being reserved would hold its price for nothing, and a team must never
    // take the place a chat in Code mode needs.
    if !fx.runtime_place() {
        return Flow::Later(NO_RUNTIME_PLACE.into());
    }
    let wanted = if step.role == "builder" {
        (card.budget_usd - card.spent_usd).max(0.0) * budget::BUILDER_TURN_FRACTION
    } else {
        budget::estimate(price, prompt.len(), 8_000)
    };
    let floor = budget::estimate(price, prompt.len(), 1_000);
    // Every turn that runs in a tree of a parallel loop is watched, whatever
    // its role: what it may do is not what it did.
    if row.parallel > 0 {
        match parallel_glue::marks_for(pool, fx, snapshot, &card.id, tree).await {
            Ok(marks) => detail["marks"] = marks,
            Err(flow) => return flow,
        }
    }
    detail["model"] = json!(model);
    detail["promptChars"] = json!(prompt.len());
    // What a window is later handed to make: the registry holds the turn, so a
    // window is told no more than a line id (lot C7.6).
    detail["prompt"] = json!(prompt);
    detail["priceIn"] = json!(price.0);
    detail["priceOut"] = json!(price.1);
    let line = match ledger::intend(
        pool,
        &Intent {
            mandate_id: &row.mandate_id,
            task_id: &card.id,
            phase: step.phase,
            attempt: step.attempt,
            turn: step.turn,
            role: step.role,
            tree,
            paid: true,
            wanted_usd: wanted,
            floor_usd: floor,
            detail,
        },
    )
    .await
    {
        Ok(line) => line,
        Err(refusal) => return refused(pool, card, refusal, "The turn's line was refused").await,
    };
    mark_live(&line.id);
    kill_point!("after_intend");
    let request = TurnRequest {
        line_id: line.id.clone(),
        mandate_id: row.mandate_id.clone(),
        task_id: card.id.clone(),
        phase: step.phase,
        role: step.role.to_string(),
        model,
        attempt: step.attempt,
        turn: step.turn,
        session,
        tree: tree.to_string(),
        prompt: prompt.to_string(),
        reserved_usd: line.reserved_usd,
    };
    if let Err(why) = fx.emit(&request) {
        if why == super::surface::NO_WINDOW {
            // The lease ran out between the guard and the send: the turn is
            // kept, not spent, and goes to the next holder.
            unsent_set().insert(line.id.clone(), request);
            return Flow::Later(why);
        }
        give_up(pool, &line.id, &why).await;
        return Flow::Continue;
    }
    kill_point!("after_emit");
    Flow::Parked(line.id)
}

/// The turn a line asks for, as the loop sent it: rebuilt from the rows (the
/// line's own detail and the loop's builder session), the same words
/// `turn` wrote.
fn request_of(snapshot: &Snapshot, line: &ledger::Line) -> TurnRequest {
    let session = (line.role == "builder")
        .then(|| snapshot.row.builder_session.clone())
        .filter(|session| !session.is_empty());
    TurnRequest {
        line_id: line.id.clone(),
        mandate_id: line.mandate_id.clone(),
        task_id: line.task_id.clone(),
        phase: line.phase,
        role: line.role.clone(),
        model: line.detail["model"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        attempt: line.attempt,
        turn: line.turn,
        session,
        tree: snapshot.row.tree.clone(),
        prompt: line.detail["prompt"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        reserved_usd: line.reserved_usd,
    }
}

/// How long a turn that could not start for a reason of its own (not a
/// place) waits before it is handed again: no sooner than the next hello of
/// the surface after this, never a clock of its own.
pub const UNSTARTED_RETRY: Duration = Duration::from_secs(60);

/// How long a turn that did not start waits before it is handed again. A
/// cause the app does not know is never given up on, so its wait grows with its
/// tries (pass 6, D2); a known one that passes keeps the plain wait.
fn retry_wait(kind: super::causes::Kind, tries: u64) -> Duration {
    if kind == super::causes::Kind::Unknown {
        super::causes::unknown_wait(tries, UNSTARTED_RETRY)
    } else {
        UNSTARTED_RETRY
    }
}

/// The longest reason a line keeps.
const MAX_WHY_CHARS: usize = 300;

/// The window says the turn never started (D1). The line is kept as it is,
/// `intended` and alive, marked with the reason: nothing ran, so no
/// attempt is spent, no cost is counted and the builder's session is kept.
/// The loop does not go on here: it hands the same turn again at its next
/// wake, when a window listens and a place is free.
async fn kept_unstarted(
    pool: &SqlitePool,
    line: &ledger::Line,
    said: &str,
) -> Result<Drove, AppError> {
    let why: String = said.chars().take(MAX_WHY_CHARS).collect();
    let why = if why.trim().is_empty() {
        "The turn did not start.".to_string()
    } else {
        why
    };
    let cause = super::causes::of(&why);
    ledger::mark_unstarted(pool, &line.id, &why, cause.kind.key()).await?;
    let tries = ledger::line(pool, &line.id)
        .await?
        .and_then(|line| line.detail[format!("tries_{}", cause.kind.key())].as_u64())
        .unwrap_or(0);
    if cause.kind.bounded() {
        // The same refusal comes back every time, or the runtime never
        // launches: tried a few times FOR THIS CAUSE (B1), then said and
        // stopped, not retried every minute for ever (B2, B4). Nothing was
        // billed.
        if tries >= super::causes::MAX_REFUSED_TRIES {
            give_up(pool, &line.id, &why).await;
            let drove = stop(pool, &line.mandate_id, cause.stopped).await;
            wake_after(&line.mandate_id, &drove);
            if matches!(drove, Drove::Stopped(_)) {
                forget_roles_of(pool, &line.mandate_id).await;
            }
            return Ok(drove);
        }
    }
    let place = why == NO_RUNTIME_PLACE;
    let wakes = &*super::surface::WAKES;
    wakes.at(
        &line.mandate_id,
        if place {
            Instant::now()
        } else {
            Instant::now() + retry_wait(cause.kind, tries)
        },
    );
    note_place_wait(&line.mandate_id, place);
    Ok(Drove::Later(why))
}

/// The window never got the turn, for a reason that is not the lease: no call
/// was made, nothing was billed, and the line ends `Silent`.
async fn give_up(pool: &SqlitePool, line_id: &str, why: &str) {
    unmark(line_id);
    unsent_set().remove(line_id);
    // `unstarted` stays on the settled line: it is what tells a turn given up
    // on from an agent that said nothing (pass 5, B5).
    let detail = json!({"error": why, "unstarted": why});
    let _ = ledger::answer(pool, line_id, "", 0.0, &detail).await;
    let _ = ledger::settle(pool, line_id, Outcome::Silent, &detail).await;
}

/// Hands again the turns of `snapshot`'s loop that no window could take
/// (N-I). `Some` when the drive must stop there: no window holds the lease
/// yet.
async fn hand_again<E: Effects>(pool: &SqlitePool, fx: &E, snapshot: &Snapshot) -> Option<Drove> {
    // The turns that never started (D1): their lines are marked in the rows,
    // so a restart reads them too. Each is handed again once a window listens
    // and a place is free, and not before: nothing is spent while it waits.
    if snapshot.row.status == Status::Running {
        for line in &snapshot.lines {
            if line.state != State::Intended || !line.detail["unstarted"].is_string() {
                continue;
            }
            if !fx.surface_listening() {
                return Some(Drove::Later(
                    "No surface listens to the team's turns yet.".into(),
                ));
            }
            if !fx.runtime_place() {
                return Some(Drove::Later(NO_RUNTIME_PLACE.into()));
            }
            match ledger::hand_again_unstarted(pool, &line.id).await {
                Ok(true) => {
                    unsent_set().insert(line.id.clone(), request_of(snapshot, line));
                }
                Ok(false) => {}
                Err(error) => return Some(Drove::Later(storage(&error))),
            }
        }
    }
    // Only the turns whose line is in this loop's rows: another database's
    // turns (a test's, a second mandate's store) are none of its business.
    let waiting: Vec<(TurnRequest, State)> = {
        let unsent = unsent_set();
        snapshot
            .lines
            .iter()
            .filter_map(|line| unsent.get(&line.id).map(|turn| (turn.clone(), line.state)))
            .collect()
    };
    for (turn, state) in waiting {
        if snapshot.row.status != Status::Running || state != State::Intended {
            unsent_set().remove(&turn.line_id);
            continue;
        }
        if !fx.surface_listening() {
            return Some(Drove::Later(
                "No surface listens to the team's turns yet.".into(),
            ));
        }
        if !fx.runtime_place() {
            return Some(Drove::Later(NO_RUNTIME_PLACE.into()));
        }
        match fx.emit(&turn) {
            Ok(()) => {
                unsent_set().remove(&turn.line_id);
                mark_live(&turn.line_id);
                kill_point!("after_emit");
            }
            Err(why) if why == super::surface::NO_WINDOW => return Some(Drove::Later(why)),
            Err(why) => give_up(pool, &turn.line_id, &why).await,
        }
    }
    None
}

/// What the seats of the verdict are asked, reserved and made, in this
/// process, on a line of their own.
///
/// Every seat is priced before anything is written. The proof is made first,
/// so the line reserves what the calls will really send: each seat at its own
/// price, for every call it may make. The judgement of every seat is kept
/// with the answer, before the step, so that a cut between the two is read
/// back and never asked again.
async fn seats<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    step: &Step,
    card: &Card,
    work: &Work<'_>,
) -> Flow {
    // The handshake comes before the verdict as before a turn (N-A): a
    // surface that lost its lease while the builder worked is a loop that
    // waits, and nothing is reserved or paid until it listens again.
    if !fx.surface_listening() {
        return Flow::Later("No surface listens to the team's turns yet.".into());
    }
    let row = &snapshot.row;
    let models: Vec<String> = row
        .models_of("verdict")
        .iter()
        .map(|m| (*m).to_string())
        .collect();
    if models.is_empty() {
        return Flow::Stop("The roster has no verdict seat.".into());
    }
    // A confidential team's seats are all private or none is asked, and
    // nothing is reserved for a question that would not be sent.
    let private_only = row.composition == roles::CONFIDENTIAL;
    if private_only {
        for model in &models {
            if !roles::declared_private(fx.privacy(model).as_deref()) {
                return Flow::Stop(verdict::not_private_sentence(model));
            }
        }
    }
    let mut prices = Vec::with_capacity(models.len());
    for model in &models {
        let Some(price) = fx.price(model) else {
            return Flow::Stop(format!("The operator has no price for {model}."));
        };
        prices.push(price);
    }
    let controlled = snapshot
        .lines_of(&card.id)
        .into_iter()
        .rev()
        .find(|line| line.phase == Phase::Control && line.turn == 0)
        .map(|line| Controlled {
            outcome: line.outcome.unwrap_or(Outcome::Silent),
            failing: line.detail["failing"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            report: line.detail["report"].clone(),
        })
        .unwrap_or(Controlled {
            outcome: Outcome::Silent,
            failing: String::new(),
            report: Value::Null,
        });
    let case = match fx.case(work, &controlled).await {
        Ok(case) => case,
        Err(why) => return Flow::Stop(format!("The evidence could not be gathered: {why}")),
    };
    // The effects built the case with the flag the loop gave them. One that
    // lowers it is a bug, and a confidential team never reserves on it.
    if private_only && !case.private_only() {
        return Flow::Stop(
            "The evidence was made without the confidential flag of this team: nothing was asked."
                .into(),
        );
    }
    let estimates = verdict::estimates(&prices, case.chars());
    let wanted = verdict::reservation(&estimates);
    let line = match ledger::intend(
        pool,
        &Intent {
            mandate_id: &row.mandate_id,
            task_id: &card.id,
            phase: Phase::Control,
            attempt: step.attempt,
            turn: 1,
            role: "verdict",
            tree: work.tree,
            paid: true,
            wanted_usd: wanted,
            // All the seats or none: a part of the sum would be a call the
            // line has not reserved.
            floor_usd: wanted,
            detail: json!({"models": models, "estimates": estimates, "promptChars": case.chars()}),
        },
    )
    .await
    {
        Ok(line) => line,
        Err(refusal) => return refused(pool, card, refusal, "The seats' line was refused").await,
    };
    mark_live(&line.id);
    kill_point!("seats_after_intend");
    #[cfg(test)]
    let judged = super::test_support::JUDGING
        .scope(line.id.clone(), fx.judge(&models, &case))
        .await;
    #[cfg(not(test))]
    let judged = fx.judge(&models, &case).await;
    kill_point!("seats_after_judge");
    let cost = verdict::counted(&estimates, &judged.seats, line.reserved_usd);
    let detail = verdict::detail(&models, &estimates, case.chars(), &judged);
    let kept = ledger::answer(pool, &line.id, &judged.why, cost, &detail).await;
    unmark(&line.id);
    match kept {
        Ok(_) => {
            kill_point!("seats_between_answer_and_settle");
            // The outcome is read from the line as it was kept, as a restart
            // reads it: one source.
            let Some(seats) = verdict::read(&detail) else {
                return Flow::Stop("The seats' judgement could not be kept.".into());
            };
            let outcome = verdict::outcome_of(&seats);
            match ledger::settle(pool, &line.id, outcome, &detail).await {
                Ok(_) => Flow::Continue,
                Err(error) => on_error(&error),
            }
        }
        Err(error) => on_error(&error),
    }
}

// --- The report of a turn -------------------------------------------------------

/// A turn ended: its reply is kept (and its cost counted), then the app's
/// step on it is made, then the loop goes on. A report for a line that is
/// not open, or that this process did not ask for, changes nothing: one
/// answer per call. The answer is claimed by one conditional write before
/// the step, and the whole report is made with the mandate held, so two
/// reports of one turn, or a report and a sweep, make the step once.
pub async fn report_turn<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    report: &TurnReport,
) -> Result<Drove, AppError> {
    let Some(line) = ledger::line(pool, &report.line_id).await? else {
        return Err(AppError::new(
            "code_team_line_unknown",
            "There is no such turn.",
        ));
    };
    let _alone = exclusive(&line.mandate_id).await;
    // Read again, now that the mandate is held: what a report that came
    // first left is seen.
    let Some(line) = ledger::line(pool, &report.line_id).await? else {
        return Err(AppError::new(
            "code_team_line_unknown",
            "There is no such turn.",
        ));
    };
    if line.state == State::Answered {
        // The answer of this turn is kept, and the step on it failed before
        // (a busy database, a cut): the window's new try takes the step
        // again, it never waits for the next launch (N-B). Free, and made
        // under the mandate's hold like any other.
        return carry_on(pool, fx, &line.mandate_id, &line.id).await;
    }
    if line.state != State::Intended || !live(&line.id) {
        return Ok(Drove::Parked(line.id));
    }
    if report.not_started {
        // Only a claim that was handed back says its turn did not start: a
        // duplicate or a late report of it is not believed (B1).
        if !take_handed_back(&line.id) {
            return Ok(Drove::Parked(line.id));
        }
        let why = report.error.as_deref().unwrap_or_default();
        return kept_unstarted(pool, &line, why).await;
    }
    let price = (
        line.detail["priceIn"].as_f64().unwrap_or(0.0),
        line.detail["priceOut"].as_f64().unwrap_or(0.0),
    );
    let chars = usize::try_from(line.detail["promptChars"].as_u64().unwrap_or(0)).unwrap_or(0);
    let tokens = (report.input_tokens.is_some() || report.output_tokens.is_some())
        .then_some((report.input_tokens, report.output_tokens));
    let cost = if report.reply.is_some() || report.cost_usd.is_some() || tokens.is_some() {
        budget::counted(report.cost_usd, tokens, price, chars, line.reserved_usd)
    } else {
        // Nothing came back and nothing was said of its cost: it may have
        // been billed, so the whole reservation counts.
        line.reserved_usd
    };
    let mut detail = line.detail.clone();
    if let Some(session) = &report.session {
        detail["session"] = json!(session);
    }
    if let Some(error) = &report.error {
        detail["error"] = json!(error);
    }
    let claimed = ledger::answer(
        pool,
        &line.id,
        report.reply.as_deref().unwrap_or_default(),
        cost,
        &detail,
    )
    .await?;
    if !claimed {
        // Another report, or the end of the loop, came first.
        return Ok(Drove::Parked(line.id));
    }
    unmark(&line.id);
    kill_point!("after_answer");
    carry_on(pool, fx, &line.mandate_id, &line.id).await
}

/// The step on an answered line, then the loop: the mandate is held. A
/// failure leaves a wake for the next hello (the line stays `answered`, and
/// the sweep it brings makes the step), and says so to the caller.
async fn carry_on<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    mandate_id: &str,
    line_id: &str,
) -> Result<Drove, AppError> {
    let failed = |error: AppError| {
        super::surface::WAKES.at(mandate_id, Instant::now());
        error
    };
    let snapshot = match ledger::load_retrying(pool, mandate_id).await {
        Ok(snapshot) => snapshot,
        Err(LoadError::Db(error)) => return Err(failed(error)),
        Err(_) => {
            return Err(failed(AppError::new(
                "code_team_loop_unreadable",
                "The loop cannot be read.",
            )))
        }
    };
    if snapshot.row.status != Status::Running {
        return Ok(Drove::Parked(line_id.to_string()));
    }
    resume_line(pool, fx, &snapshot, line_id)
        .await
        .map_err(failed)?;
    Ok(drive_held(pool, fx, mandate_id).await)
}

/// The app's step on the reply of an answered line: made again, free, when
/// it was cut. Never a call.
async fn resume_line<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    line_id: &str,
) -> Result<(), AppError> {
    let Some(line) = snapshot.lines.iter().find(|line| line.id == line_id) else {
        return Ok(());
    };
    if line.state != State::Answered {
        return Ok(());
    }
    let mandate = snapshot.row.mandate_id.as_str();
    let cards = cards::list(pool, mandate).await?;
    let Some(card) = card_of(&cards, &line.task_id) else {
        return Err(AppError::new(
            "code_team_card_gone",
            "A card of the loop is gone.",
        ));
    };
    let mut detail = line.detail.clone();
    // A turn that ran in a tree of a parallel loop (it was handed a prompt
    // to make: the seats of the verdict were not) is looked at first,
    // whatever its role, and a write outside what it may touch is the card's
    // pause whatever the reply says (lot C7.7). What its tree holds now is
    // the next link of the chain.
    if snapshot.row.parallel > 0 && line.detail["prompt"].is_string() {
        let seen = parallel_glue::escaped(pool, fx, snapshot, line, &card.scope).await?;
        detail["treeEnd"] = json!(seen.own_end);
        if !seen.escapes.is_empty() {
            let (text, found) = parallel_glue::said(&seen.escapes);
            detail["escapes"] = found;
            parallel_glue::pause(pool, &card.id, &text).await?;
            kill_point!("escaped_before_settle");
            ledger::settle(pool, line_id, Outcome::Escaped, &detail).await?;
            return Ok(());
        }
    }
    let outcome = match line.phase {
        Phase::Checks => {
            let work = Work {
                mandate_id: mandate,
                card,
                tree: &line.tree,
                author_model: snapshot.row.model_of("check_author").unwrap_or_default(),
                builder_model: snapshot.row.model_of("builder").unwrap_or_default(),
                base_tree: line.detail["baseTree"].as_str(),
                batch: None,
                private_only: snapshot.row.composition == roles::CONFIDENTIAL,
            };
            if line.reply.trim().is_empty() {
                Outcome::Silent
            } else {
                let adopted = fx.adopt(&work, &line.reply).await;
                detail["batch"] = json!(adopted.batch);
                detail["reasons"] = json!(adopted.reasons);
                adopted.outcome
            }
        }
        Phase::Code => {
            match turns::read_builder(&line.reply) {
            BuilderReply::Handoff(note) => {
                detail["handoff"] = note;
                if let Some(session) = line.detail["session"].as_str() {
                    ledger::set_builder_session(pool, mandate, session).await?;
                }
                Outcome::Handoff
            }
            BuilderReply::Question(text) => {
                let seq = match card
                    .log
                    .iter()
                    .rev()
                    .find(|entry| entry.kind == "question" && entry.author == "builder")
                    .filter(|entry| entry.text == text)
                {
                    Some(entry) => entry.seq,
                    None => {
                        cards::append(
                            pool,
                            &card.id,
                            LogKind::Question,
                            Author::Builder,
                            &text,
                            None,
                        )
                        .await?
                        .seq
                    }
                };
                detail["questionSeq"] = json!(seq);
                Outcome::Question
            }
            BuilderReply::Silent => {
                ledger::set_builder_session(pool, mandate, "").await?;
                Outcome::Silent
            }
            }
        }
        // The seats of the verdict: their judgement was kept with the answer,
        // and is read, never made again (a paid question stays asked).
        Phase::Control => match verdict::read(&line.detail) {
            Some(seats) => verdict::outcome_of(&seats),
            None => {
                return Err(AppError::new(
                    "code_team_judgement_unreadable",
                    "The seats' answer is kept but their judgement cannot be read: the team stops rather than ask again.",
                ))
            }
        },
        // No other phase has a paid call: nothing to guess for it.
        Phase::Interview | Phase::Mandate | Phase::Decision | Phase::Finish => {
            return Err(AppError::new(
                "code_team_answered_line_unreadable",
                "An answered line belongs to a phase that makes no call.",
            ))
        }
    };
    kill_point!("before_settle");
    ledger::settle(pool, line_id, outcome, &detail).await?;
    Ok(())
}

// --- The sweep ---------------------------------------------------------------------

/// The launch's sweep over a pool: every running loop is driven. A line
/// left `intended` by the process that died is lost and counted, a line
/// left `answered` has its step made again, and a turn is asked again only
/// as a counted reprise. [`resume_unfinished`] is this with the app's
/// pool and effects.
pub async fn resume_pool<E: Effects>(pool: &SqlitePool, fx: &E) -> Vec<(String, Drove)> {
    resume_some(pool, fx, None).await
}

/// [`resume_pool`] for the loops a wake named (`only`), or every running one.
/// A list of running loops that cannot be read leaves a wake for all of them:
/// the next hello sweeps again.
pub async fn resume_some<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    only: Option<&[String]>,
) -> Vec<(String, Drove)> {
    let running = match ledger::running(pool).await {
        Ok(running) => running,
        Err(_) => {
            super::surface::WAKES.at(super::surface::ALL, Instant::now());
            return Vec::new();
        }
    };
    let mut done = Vec::new();
    for mandate in running {
        if only.is_some_and(|only| !only.contains(&mandate)) {
            continue;
        }
        let drove = drive(pool, fx, &mandate).await;
        done.push((mandate, drove));
    }
    done
}

/// Called by `crate::background::sweep`, on a cold launch and on resume.
pub async fn resume_unfinished(app: &tauri::AppHandle) {
    resume_wanted(app, None).await;
}

/// Drives the loops again: all of the running ones, or only `only`.
pub async fn resume_wanted(app: &tauri::AppHandle, only: Option<&[String]>) {
    let Ok(repos) = crate::commands::repositories(app).await else {
        super::surface::WAKES.at(super::surface::ALL, Instant::now());
        return;
    };
    let fx = super::effects::AppEffects::priced(app.clone()).await;
    for (mandate, drove) in resume_some(&repos.pool, &fx, only).await {
        tracing::info!(mandate = %mandate, ?drove, "the team's loop was resumed");
        // A wait for a place that began or ended is told to the window once.
        if take_place_wait_change(&mandate) {
            super::reader::announce(app, &mandate);
        }
    }
}

// --- Start, and the pilot's decision --------------------------------------------------

/// What the start is given.
pub struct Launch<'a> {
    pub mandate_id: &'a str,
    pub composition: &'a str,
    pub seats: &'a [SeatRow],
    pub tree: &'a str,
    pub brief: &'a str,
    /// The builders at most at once, 0 for one tree (lot C7.7).
    pub parallel: i64,
    /// The person has read the quote and accepts it past the cards' budgets.
    pub confirmed: bool,
    /// A surface listens to the turns (the handshake): a loop that starts
    /// with none would reserve turns nobody takes.
    pub surface_listening: bool,
}

/// Starts the loop of a mandate whose cards exist: the roster's families
/// held, every model priced, the quote made and shown (refused past the
/// cards' budgets unless the person confirmed), the caps set. Returns the
/// quote.
pub async fn start(
    pool: &SqlitePool,
    prices: &dyn Prices,
    launch: &Launch<'_>,
) -> Result<budget::Quote, AppError> {
    if !launch.surface_listening {
        return Err(AppError::new(
            "code_team_no_surface",
            "No window listens to the team's turns yet: nothing was started and nothing was spent.",
        ));
    }
    let cards = cards::list(pool, launch.mandate_id).await?;
    if cards.is_empty() {
        return Err(AppError::new(
            "code_team_loop_no_cards",
            "The team starts from the cards of a mandate the council issued.",
        ));
    }
    let tree = crate::code::team::parallel::trees::plain_tree(launch.tree);
    let roster = ledger::LoopRow {
        mandate_id: launch.mandate_id.to_string(),
        composition: launch.composition.to_string(),
        seats: launch.seats.to_vec(),
        tree: tree.clone(),
        caps: Default::default(),
        brief: String::new(),
        builder_session: String::new(),
        parallel: 0,
        status: Status::Running,
        waiting: String::new(),
        updated_at: String::new(),
    };
    families_hold(&roster).map_err(|why| AppError::new("code_team_family", why))?;
    if launch.brief.len() > turns::MAX_BRIEF_BYTES {
        return Err(AppError::new(
            "code_team_brief_too_long",
            "The repository brief is too long.",
        ));
    }
    if !(0..=crate::code::team::parallel::MAX_PARALLEL).contains(&launch.parallel) {
        return Err(AppError::new(
            "code_team_parallel_invalid",
            "The number of builders at once is between 1 and 8.",
        ));
    }
    // Where git cannot take the folder's path, builders in parallel are
    // refused now, not at the first tree (audit of C7.7, pass 2, B6). The
    // path is first written plainly where Windows has a plain name for it:
    // only what is still verbatim, a share, or a tree past the path limit is
    // refused.
    let ids: Vec<&str> = cards.iter().map(|card| card.id.as_str()).collect();
    if let Some(refused) =
        crate::code::team::parallel::trees::launch_refusal(launch.parallel, &tree, &ids)
    {
        return Err(refused);
    }
    let quote = budget::quote(launch.seats, cards.len(), prices)?;
    let total: f64 = cards.iter().map(|card| card.budget_usd).sum();
    if quote.total_usd > total && !launch.confirmed {
        let mut refused = AppError::new(
            "code_team_quote_over_budget",
            "The quote is above the cards' budgets: confirm it, or change the cards.",
        );
        refused.details = Some(json!({"quote": quote, "budgetUsd": total}));
        return Err(refused);
    }
    let caps = budget::caps(total, launch.seats);
    for seat in launch.seats {
        if !caps.contains_key(&seat.role) {
            return Err(AppError::new(
                "code_team_no_cap",
                format!(
                    "The {} seat has no budget: nothing would be spent.",
                    seat.role
                ),
            ));
        }
    }
    ledger::start(
        pool,
        &ledger::Start {
            mandate_id: launch.mandate_id,
            composition: launch.composition,
            seats: launch.seats,
            tree: &tree,
            caps: &caps,
            brief: launch.brief,
            parallel: launch.parallel,
        },
    )
    .await?;
    Ok(quote)
}

/// The person answered a question the loop waits on: it goes on, once. Only
/// a loop waiting on `answer:<task>`, whose last question has a recorded
/// answer, goes on; the move out of waiting is one conditional write, so two
/// resumptions made together drive once.
pub async fn resume_after_answer<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    mandate_id: &str,
) -> Result<Drove, AppError> {
    let snapshot = match ledger::load_retrying(pool, mandate_id).await {
        Ok(snapshot) => snapshot,
        Err(LoadError::Db(error)) if ledger::transient(&error) => return Err(error),
        Err(_) => {
            return Err(AppError::new(
                "code_team_not_waiting_for_an_answer",
                "The loop cannot be read.",
            ))
        }
    };
    let waiting = snapshot.row.waiting.clone();
    let task = waiting.strip_prefix("answer:").unwrap_or_default();
    if snapshot.row.status != Status::Waiting || task.is_empty() {
        return Err(AppError::new(
            "code_team_not_waiting_for_an_answer",
            "The team is not waiting for an answer.",
        ));
    }
    let cards = cards::list(pool, mandate_id).await?;
    let answered = card_of(&cards, task).is_some_and(|card| {
        card.log
            .iter()
            .rev()
            .find(|entry| entry.kind == "question")
            .is_some_and(|question| {
                card.log
                    .iter()
                    .any(|entry| entry.kind == "answer" && entry.answers == Some(question.seq))
            })
    });
    if !answered {
        return Err(AppError::new(
            "code_team_not_waiting_for_an_answer",
            "The question has no recorded answer yet.",
        ));
    }
    if !ledger::resume_waiting(pool, mandate_id, &waiting).await? {
        return Err(AppError::new(
            "code_team_not_waiting_for_an_answer",
            "The team was already resumed.",
        ));
    }
    Ok(drive(pool, fx, mandate_id).await)
}

/// The loop as the surface reads it.
///
/// # Errors
///
/// A loop that is missing or cannot be read.
pub async fn view(pool: &SqlitePool, mandate_id: &str) -> Result<Value, AppError> {
    let snapshot = match ledger::load(pool, mandate_id).await {
        Ok(snapshot) => snapshot,
        Err(LoadError::Missing) => {
            return Err(AppError::new(
                "code_team_loop_missing",
                "This mandate has no loop.",
            ))
        }
        Err(LoadError::Illegible(bad)) => {
            return Err(AppError::new("code_team_loop_illegible", bad.sentence()))
        }
        Err(LoadError::Db(error)) => return Err(error),
    };
    let spent: serde_json::Map<String, Value> = snapshot
        .row
        .caps
        .keys()
        .map(|role| (role.clone(), json!(snapshot.counted_by_role(role))))
        .collect();
    let lines: Vec<Value> = snapshot
        .lines
        .iter()
        .map(|line| {
            json!({
                "id": line.id, "taskId": line.task_id, "phase": line.phase.as_str(),
                "attempt": line.attempt, "turn": line.turn, "role": line.role,
                "state": line.state.as_str(), "outcome": line.outcome.map(Outcome::as_str),
                "reservedUsd": line.reserved_usd, "costUsd": line.cost_usd,
            })
        })
        .collect();
    Ok(json!({
        "status": snapshot.row.status.as_str(), "waiting": snapshot.row.waiting,
        "composition": snapshot.row.composition, "caps": snapshot.row.caps,
        "spent": spent, "lines": lines,
    }))
}
