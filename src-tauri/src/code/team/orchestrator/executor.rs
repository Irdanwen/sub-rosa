//! The window's turn, made (lot C7.6): what the orchestrator asked
//! ([`TurnRequest`]) becomes one run of the app's own code runtime, made in
//! the app's process (`code::cli::run_in_app`, the very code of
//! `subrosa-code run`: the same backend, proxy, runtime, jail, guard, egress
//! filter and rules, minus a window), and what the run did becomes the
//! report ([`TurnReport`]) the loop keeps.
//!
//! The executor decides nothing. It runs the turn it is given, on the model
//! the roster gave the role, and reports the reply and the cost it read,
//! or says the cost is not known (the loop then counts the whole
//! reservation: "maybe billed"). Its refusals are all before the call:
//!
//! - **The model is the role's.** A turn whose model is not a seat of its
//!   role in the roster the loop froze is refused, and a run that says it
//!   used another model than the one asked is an error, never a reply
//!   (the run does not fall back, and this checks it).
//! - **The confidentiality is the composition's.** In the confidential
//!   composition a model the operator does not declare `e2ee` or `private`
//!   is refused: the surface shows the same word, and the turn cannot
//!   quietly run elsewhere.
//! - **The builder's run is kept.** Its first turn starts a run, and every
//!   later one resumes it (`--resume`), so its session lives from one task to
//!   the next. The other roles start a run of their own each time, in Plan
//!   (read only): the check author writes its block in its reply, the lead
//!   its cards.
//! - **The role is the session's.** The runtime of a turn is marked as a
//!   team's before it starts and its session is created on the role's model
//!   and bound to the role before its first prompt, so `code::team::guard`
//!   judges every call of it by its role, and a continuation the runtime
//!   forks at a compaction is bound to the same role.
//! - **A turn has its place.** A turn holds one of the team's runtime places
//!   for its whole length (`code_runtime::take_team_place`): the team never
//!   holds more than the chats leave it, and the loop does not reserve a
//!   turn that has none.
//!
//! The turn is a row, not a task (ADR-0018): this process only carries it
//! while it runs, and a restart reads the row back as lost and counted. A
//! desktop turn needs no background grace window
//! (`ios_background::BackgroundTask` is the phone's).
//!
//! There is no other path: nothing is added to the app's bundle, and a turn
//! is never made outside the jail.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::ledger::SeatRow;
use super::turns::{TurnReport, TurnRequest};
use crate::code::event::{CodeEvent, CodeEventLine, RunStatus};

/// The deadline of one turn.
pub const TURN_DEADLINE: Duration = Duration::from_secs(45 * 60);

/// What the loop asks of an operator: one run.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// The role the session is bound to.
    pub role: String,
    /// The roster the loop froze: its composition and its seats, one
    /// `(role, model)` each.
    pub composition: String,
    pub seats: Vec<(String, String)>,
    pub model: String,
    /// `build` or `plan`.
    pub mode: &'static str,
    pub tree: String,
    pub prompt: String,
    pub budget_usd: f64,
    /// The run to continue (the builder's, kept), or a new one.
    pub resume: Option<String>,
}

/// What a run gave back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub reply: Option<String>,
    /// The run's id: what a later turn resumes.
    pub session: Option<String>,
    /// What this turn cost, when the run said it whole.
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// The model the run says it used.
    pub model: Option<String>,
    /// A completion may have been billed that the cost leaves out.
    pub incomplete: bool,
    pub error: Option<String>,
    /// The run never began: a place taken, a refusal before the call.
    pub not_started: bool,
}

/// Whoever makes a run: the command line, or a script in a test.
#[allow(async_fn_in_trait)]
pub trait Operator: Sync {
    async fn run(&self, call: &Call) -> Outcome;
}

/// What a turn is held to: the roster the loop froze and what the operator
/// declares of each model.
pub struct Policy<'a> {
    pub composition: &'a str,
    pub seats: &'a [SeatRow],
    /// The privacy the catalog declares of a model (`e2ee`, `private`...).
    pub privacy: &'a (dyn Fn(&str) -> Option<String> + Sync),
}

/// The mode a role works in: only the builder writes.
#[must_use]
pub fn mode_of(role: &str) -> &'static str {
    if role == "builder" {
        "build"
    } else {
        "plan"
    }
}

fn refused(line_id: &str, why: &str) -> TurnReport {
    // No call was made: nothing was billed.
    TurnReport {
        line_id: line_id.to_string(),
        cost_usd: Some(0.0),
        error: Some(why.to_string()),
        ..Default::default()
    }
}

/// Checks a turn against its policy, before anything runs. `Err` is the
/// sentence.
fn held(policy: &Policy<'_>, turn: &TurnRequest) -> Result<(), String> {
    if !matches!(turn.role.as_str(), "lead" | "builder" | "check_author") {
        return Err(format!("{} is not a role that makes a turn.", turn.role));
    }
    if !policy
        .seats
        .iter()
        .any(|seat| seat.role == turn.role && seat.model == turn.model)
    {
        return Err(format!(
            "{} is not the model of the {} seat.",
            turn.model, turn.role
        ));
    }
    if policy.composition == crate::code::team::roles::CONFIDENTIAL
        && !crate::code::team::roles::declared_private(
            (policy.privacy)(crate::code::guard::priced_model(&turn.model)).as_deref(),
        )
    {
        return Err(format!(
            "{} is not declared private by the operator, and this team is confidential.",
            turn.model
        ));
    }
    Ok(())
}

/// Makes the turn and reports it.
pub async fn make_turn<O: Operator>(
    operator: &O,
    policy: &Policy<'_>,
    turn: &TurnRequest,
) -> TurnReport {
    if let Err(why) = held(policy, turn) {
        return refused(&turn.line_id, &why);
    }
    let call = Call {
        role: turn.role.clone(),
        composition: policy.composition.to_string(),
        seats: policy
            .seats
            .iter()
            .map(|seat| (seat.role.clone(), seat.model.clone()))
            .collect(),
        model: turn.model.clone(),
        mode: mode_of(&turn.role),
        tree: turn.tree.clone(),
        prompt: turn.prompt.clone(),
        budget_usd: turn.reserved_usd,
        // Only the builder's run is kept between tasks.
        resume: (turn.role == "builder")
            .then(|| turn.session.clone())
            .flatten()
            .filter(|run| !run.is_empty()),
    };
    let outcome = operator.run(&call).await;
    // A turn that never started ran nothing, whatever else it says.
    if outcome.not_started {
        return TurnReport {
            line_id: turn.line_id.clone(),
            cost_usd: Some(0.0),
            error: outcome.error,
            not_started: true,
            ..Default::default()
        };
    }
    // A run on another model than the one asked is not a reply: it may have
    // been billed, and the loop is told it came back with nothing.
    if let Some(used) = &outcome.model {
        if used != &turn.model {
            return TurnReport {
                line_id: turn.line_id.clone(),
                session: outcome.session,
                error: Some(format!(
                    "The run used {used} where {} was asked.",
                    turn.model
                )),
                ..Default::default()
            };
        }
    }
    let known_cost = outcome.cost_usd.filter(|_| !outcome.incomplete);
    TurnReport {
        line_id: turn.line_id.clone(),
        reply: outcome.reply,
        session: outcome.session,
        cost_usd: known_cost,
        input_tokens: known_cost.and(outcome.input_tokens),
        output_tokens: known_cost.and(outcome.output_tokens),
        error: outcome.error,
        not_started: false,
    }
}

/// The app's own code runtime as an operator: one run of `run_in_app`.
pub struct AppOperator {
    data_dir: PathBuf,
    runtime: Option<crate::hermes_bridge::headless::RuntimeChoice>,
    /// How long a turn may run before it is stopped.
    deadline: Duration,
}

impl AppOperator {
    /// The operator of an app whose runtime was resolved (its bundled one,
    /// or the managed one at the pin).
    #[must_use]
    pub(crate) fn new(
        data_dir: PathBuf,
        runtime: Option<crate::hermes_bridge::headless::RuntimeChoice>,
    ) -> Self {
        Self {
            data_dir,
            runtime,
            deadline: TURN_DEADLINE,
        }
    }

    /// How long this operator lets a turn run.
    #[must_use]
    pub fn deadline(&self) -> Duration {
        self.deadline
    }

    /// The operator of `app`, or `None` when the app has no runtime to run
    /// a turn on, or the jail does not engage here: no turn is made, and
    /// the surface offers no start. The same test as a chat in Code mode.
    #[must_use]
    pub fn of(app: &tauri::AppHandle) -> Option<Self> {
        if !crate::hermes_bridge::code_runtime::possible() {
            return None;
        }
        let runtime = crate::hermes_bridge::headless::runtime_choice(app)?;
        let data_dir = crate::app_paths::app_data_dir(app).ok()?;
        Some(Self::new(data_dir, Some(runtime)))
    }

    /// What the command line would have been given for `call`: the same
    /// words, read by the same parser (`code::cli::args`).
    ///
    /// # Errors
    ///
    /// What the parser refuses.
    pub fn invocation(&self, call: &Call) -> Result<crate::code::cli::args::RunArgs, String> {
        let mut args = vec![
            "run".to_string(),
            "--dir".into(),
            call.tree.clone(),
            "--model".into(),
            call.model.clone(),
            "--mode".into(),
            call.mode.into(),
            "--budget".into(),
            format!("{:.4}", call.budget_usd.max(0.0001)),
            "--prompt".into(),
            call.prompt.clone(),
            "--data-dir".into(),
            self.data_dir.to_string_lossy().into_owned(),
        ];
        if let Some(run) = &call.resume {
            args.push("--resume".into());
            args.push(run.clone());
        }
        match crate::code::cli::args::parse(args)? {
            crate::code::cli::args::Invocation::Run(run) => Ok(run),
            _ => Err("The turn is not a run.".into()),
        }
    }
}

/// Reads the run's lines into an outcome.
pub(super) fn read(lines: &[String]) -> Outcome {
    let mut out = Outcome::default();
    let (mut before, mut usage_cost, mut finished) = (0.0_f64, None::<f64>, false);
    for text in lines {
        let Ok(line) = serde_json::from_str::<CodeEventLine>(text) else {
            continue;
        };
        out.session = Some(line.run_id.clone());
        match line.event {
            CodeEvent::RunStarted {
                model, spent_usd, ..
            } => {
                out.model = Some(model);
                before = spent_usd.unwrap_or(0.0);
            }
            CodeEvent::MessageCompleted { text, interim, .. } if !interim => {
                out.reply = Some(text);
            }
            CodeEvent::Usage {
                input_tokens,
                output_tokens,
                cost_usd,
                estimated,
                ..
            } => {
                out.input_tokens = Some(input_tokens);
                out.output_tokens = Some(output_tokens);
                usage_cost = cost_usd;
                // An estimate is not what the operator billed.
                if estimated {
                    out.incomplete = true;
                }
            }
            CodeEvent::Error { message, .. } => out.error = Some(message),
            CodeEvent::RunFinished {
                status,
                reason,
                cost_usd,
                cost_incomplete,
                ..
            } => {
                finished = true;
                out.incomplete |= cost_incomplete;
                // Cumulative across the run's invocations: this turn's own
                // cost is what it added.
                out.cost_usd = cost_usd
                    .or(usage_cost)
                    .map(|total| (total - before).max(0.0));
                if status == RunStatus::Failed {
                    out.error
                        .get_or_insert_with(|| reason.unwrap_or_else(|| "The run failed.".into()));
                }
            }
            _ => {}
        }
    }
    if !finished {
        // No last line: the run was cut, and a completion may be billed.
        out.incomplete = true;
        out.cost_usd = None;
        out.error
            .get_or_insert_with(|| "The run ended without saying how.".into());
    }
    out
}

/// Whether a run that failed never reached the model (lot C7.6, pass 4,
/// M1): its proxy forwarded no completion, it brought no reply and no usage,
/// and it says it failed. A runtime that could not be launched, a backend
/// that did not listen, a jail that did not arm: nothing was asked of the
/// model, so nothing was billed. The rule is closed on the other side: a run
/// that sent ONE request is never "not started", whatever happened to it
/// after, or the loop would stop counting what it paid for.
#[must_use]
pub(super) fn never_reached_the_model(out: &Outcome, forwarded: u64) -> bool {
    forwarded == 0
        && out.error.is_some()
        && out.reply.is_none()
        && out.input_tokens.is_none()
        && out.output_tokens.is_none()
}

/// Whether the run is read as a turn that never started: it never reached the
/// model, and it did not hang until the deadline (a turn that ran past its
/// deadline keeps the prudent reading, counted).
#[must_use]
pub(super) fn is_not_started(out: &Outcome, forwarded: u64, past_deadline: bool) -> bool {
    !past_deadline && never_reached_the_model(out, forwarded)
}

/// The outcome of a run that failed before any completion: the same as a
/// turn refused before the call, with the reason the run gave.
pub(super) fn not_started_run(out: Outcome) -> Outcome {
    Outcome {
        cost_usd: Some(0.0),
        error: out.error,
        not_started: true,
        ..Default::default()
    }
}

/// A turn that was refused before its run began: nothing was billed.
fn not_started(why: impl Into<String>) -> Outcome {
    Outcome {
        cost_usd: Some(0.0),
        error: Some(why.into()),
        not_started: true,
        ..Default::default()
    }
}

/// Stops a run, as a second Ctrl-C would (twice), once `after` has passed.
/// Aborting the handle disarms it.
pub(super) fn arm_deadline(
    after: Duration,
    stop: tokio::sync::watch::Sender<u32>,
) -> tokio::task::JoinHandle<tokio::sync::watch::Sender<u32>> {
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        stop.send_modify(|count| *count += 2);
        stop
    })
}

impl Operator for AppOperator {
    async fn run(&self, call: &Call) -> Outcome {
        // Its place first: without one nothing starts, and nothing is billed.
        let Some(_place) = crate::hermes_bridge::code_runtime::take_team_place().await else {
            return not_started(super::drive::NO_RUNTIME_PLACE);
        };
        let args = match self.invocation(call) {
            Ok(args) => args,
            Err(why) => return not_started(why),
        };
        let (stop, stops) = tokio::sync::watch::channel(0_u32);
        let host = crate::code::cli::AppHost {
            stops,
            team: Some(crate::code::cli::TeamSeat {
                role: call.role.clone(),
                roster: crate::code::team::roles::Roster::frozen(&call.composition, &call.seats),
            }),
            runtime: self.runtime.clone(),
            forwarded: Arc::default(),
            #[cfg(test)]
            key: std::env::var("SUBROSA_DEV_API_KEY")
                .ok()
                .map(crate::redacted::Redacted::new),
        };
        // The deadline stops the run at once (twice), as a second Ctrl-C
        // would: its turn closes, what was metered is counted, and the run
        // says how it ended.
        let deadline = arm_deadline(self.deadline, stop);
        let ran =
            crate::code::cli::run_in_app(args, call.prompt.clone(), self.data_dir.clone(), host)
                .await;
        let past_deadline = deadline.is_finished();
        deadline.abort();
        let run = match ran {
            Ok(run) => run,
            Err(why) => return not_started(why),
        };
        let mut out = read(&run.lines);
        if is_not_started(&out, run.forwarded, past_deadline) {
            return not_started_run(out);
        }
        if past_deadline {
            out.incomplete = true;
            out.cost_usd = None;
            out.error
                .get_or_insert_with(|| "The turn ran past its deadline.".into());
        }
        out
    }
}

// --- The window's command ---------------------------------------------------------

use sqlx::query::query;
use sqlx_sqlite::SqlitePool;

use super::ledger::{self, LoadError};
use super::State;
use crate::domain::types::AppError;

fn refusal(code: &'static str, message: &'static str) -> AppError {
    AppError::new(code, message)
}

/// The turn a line asks for, rebuilt ENTIRELY from the registry, and claimed.
///
/// The window hands back a line id and nothing else: no task, role, model,
/// tree, reservation or session of its own is read (a window that is
/// compromised, or only late, could otherwise run a turn that is not the one
/// reserved). The line must be this process's open one (`intended`, asked of
/// the window just now), of a loop that is running, and it is claimed by one
/// conditional write, so two windows or two calls never make the same turn.
///
/// # Errors
///
/// A line that is unknown, not open, not asked by this process, of a loop
/// that is not running or of a later version, already taken, or without its
/// prompt: nothing runs, nothing is billed.
pub async fn claim(pool: &SqlitePool, line_id: &str) -> Result<TurnRequest, AppError> {
    let Some(line) = ledger::line(pool, line_id).await? else {
        return Err(refusal("code_team_line_unknown", "There is no such turn."));
    };
    if line.state != State::Intended || !line.paid {
        return Err(refusal(
            "code_team_turn_not_open",
            "This turn is not open: it was made, or settled, or never asked.",
        ));
    }
    if !super::drive::live(&line.id) {
        return Err(refusal(
            "code_team_turn_not_asked",
            "This turn was not asked of this window just now.",
        ));
    }
    let snapshot = match ledger::load(pool, &line.mandate_id).await {
        Ok(snapshot) => snapshot,
        Err(LoadError::Db(error)) => return Err(error),
        Err(_) => {
            return Err(refusal(
                "code_team_loop_illegible",
                "This team's loop cannot be read.",
            ))
        }
    };
    if snapshot.row.status != super::Status::Running {
        return Err(refusal(
            "code_team_turn_not_running",
            "This team is not running.",
        ));
    }
    let Some(prompt) = line.detail["prompt"].as_str().filter(|p| !p.is_empty()) else {
        return Err(refusal(
            "code_team_turn_no_prompt",
            "This turn holds no prompt to make.",
        ));
    };
    let model = line.detail["model"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // A parallel loop's builder keeps the run of its own card (the line
    // says it), never one that belongs to the loop as a whole.
    let session = (line.role == "builder")
        .then(|| {
            if snapshot.row.parallel > 0 {
                line.detail["resume"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            } else {
                snapshot.row.builder_session.clone()
            }
        })
        .filter(|session| !session.is_empty());
    // The claim: one write that only one caller wins.
    let claimed = query(
        "UPDATE code_team_lines SET detail_json = json_set(detail_json, '$.taken', 1)
         WHERE id = ? AND state = 'intended' AND json_extract(detail_json, '$.taken') IS NULL",
    )
    .bind(&line.id)
    .execute(pool)
    .await
    .map_err(|error| AppError::new("code_team_loop_failed", error.to_string()))?
    .rows_affected();
    if claimed != 1 {
        return Err(refusal(
            "code_team_turn_taken",
            "This turn is already being made.",
        ));
    }
    super::drive::claim_taken(&line.id);
    Ok(TurnRequest {
        line_id: line.id.clone(),
        mandate_id: line.mandate_id.clone(),
        task_id: line.task_id.clone(),
        phase: line.phase,
        role: line.role.clone(),
        model,
        attempt: line.attempt,
        turn: line.turn,
        session,
        // The folder the line works in: the card's own tree in parallel.
        tree: line.tree.clone(),
        prompt: prompt.to_string(),
        reserved_usd: line.reserved_usd,
    })
}

/// What the command does: claim the line, make its turn on the roster the
/// loop froze, and say what to report.
///
/// # Errors
///
/// What [`claim`] refuses.
pub async fn run_claimed<O: Operator>(
    pool: &SqlitePool,
    operator: &O,
    privacy: &(dyn Fn(&str) -> Option<String> + Sync),
    line_id: &str,
) -> Result<TurnOutput, AppError> {
    let request = claim(pool, line_id).await?;
    let snapshot = match ledger::load(pool, &request.mandate_id).await {
        Ok(snapshot) => snapshot,
        Err(_) => {
            return Err(refusal(
                "code_team_loop_illegible",
                "This team's loop cannot be read.",
            ))
        }
    };
    let report = make_turn(
        operator,
        &Policy {
            composition: &snapshot.row.composition,
            seats: &snapshot.row.seats,
            privacy,
        },
        &request,
    )
    .await;
    super::drive::claim_handed_back(&request.line_id);
    Ok(report.into())
}

/// What the window reports on, as it sends it to `code_team_loop_report`.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnOutput {
    pub reply: Option<String>,
    pub session: Option<String>,
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub error: Option<String>,
    pub not_started: bool,
}

impl From<TurnReport> for TurnOutput {
    fn from(report: TurnReport) -> Self {
        Self {
            reply: report.reply,
            session: report.session,
            cost_usd: report.cost_usd,
            input_tokens: report.input_tokens,
            output_tokens: report.output_tokens,
            error: report.error,
            not_started: report.not_started,
        }
    }
}
