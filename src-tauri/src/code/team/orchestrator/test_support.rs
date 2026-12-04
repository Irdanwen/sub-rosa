//! A database, a mandate with cards, a roster, and effects that follow a
//! script: what the loop's tests stand on.

use std::collections::VecDeque;
use std::sync::Mutex;

use sqlx::query::query;
use sqlx_sqlite::SqlitePool;

use super::budget::Price;
use super::drive::{Adopted, Controlled, Effects, Work};
use super::ledger::SeatRow;
use super::turns::TurnRequest;
use super::verdict::{Case, Judged, SeatJudgement};
use super::Outcome;
use crate::code::team::cards::{self, NewCard};

/// The runtime places are the process's, and a test that holds or counts
/// them holds this first, so that two of them never see one another's.
pub fn places() -> &'static tokio::sync::Mutex<()> {
    &crate::hermes_bridge::code_runtime::TEST_PLACES
}

pub async fn pool() -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

pub async fn mandate(pool: &SqlitePool, id: &str) {
    query(
        "INSERT INTO council_mandates (id, council_id, request, status, mandate_json, questions_json, created_at, updated_at)
         VALUES (?, 'mandate', 'Add the route, word for word.', 'ready', '{\"objective\":\"x\"}', '[]', '2026-11-30T00:00:00Z', '2026-11-30T00:00:00Z')",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

pub fn new_card(title: &str, kind: &str, budget: f64) -> NewCard {
    serde_json::from_value(serde_json::json!({
        "title": title, "objective": format!("Do {title}."), "interface": "fn f() -> u32",
        "checkKind": kind, "scope": ["src/a.rs"], "budgetUsd": budget,
    }))
    .unwrap()
}

/// A mandate with `kinds.len()` cards of 5 dollars each.
pub async fn mandate_with_cards(pool: &SqlitePool, id: &str, kinds: &[&str]) {
    mandate(pool, id).await;
    let cards: Vec<NewCard> = kinds
        .iter()
        .enumerate()
        .map(|(n, kind)| new_card(&format!("task{n}"), kind, 5.0))
        .collect();
    cards::create(pool, id, &cards, 100.0).await.unwrap();
}

/// The power composition: the builder on one family, the author and the
/// verdict seats on others.
pub fn seats() -> Vec<SeatRow> {
    let roster = crate::code::team::guard::roles()
        .unwrap()
        .roster(
            "power",
            &Default::default(),
            &crate::code::team::roles::Catalog::default(),
        )
        .unwrap();
    roster
        .seats
        .iter()
        .map(|seat| SeatRow {
            role: seat.role.clone(),
            model: seat.model.clone(),
        })
        .collect()
}

pub fn price_of(_model: &str) -> Option<Price> {
    Some((1.0, 4.0))
}

pub async fn started(pool: &SqlitePool, id: &str, tree: &str) {
    super::drive::start(
        pool,
        &price_of,
        &super::drive::Launch {
            parallel: 0,
            mandate_id: id,
            composition: "power",
            seats: &seats(),
            tree,
            brief: "A small Rust project.",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await
    .unwrap();
}

/// Effects that follow a script and remember what they were asked.
#[derive(Default)]
pub struct Script {
    pub emitted: Mutex<Vec<TurnRequest>>,
    pub adopted: Mutex<VecDeque<Outcome>>,
    pub controlled: Mutex<VecDeque<Outcome>>,
    pub judged: Mutex<VecDeque<Option<bool>>>,
    pub adopt_calls: Mutex<usize>,
    pub judge_models: Mutex<Vec<Vec<String>>>,
    pub finished: Mutex<usize>,
    pub unpriced: Mutex<Vec<String>>,
    /// An adoption that says adopted but names no batch.
    pub no_batch: Mutex<bool>,
    pub control_calls: Mutex<usize>,
    /// No surface listens (the handshake is not made).
    pub no_surface: Mutex<bool>,
    /// No runtime is free for a turn (a chat in Code mode holds the place).
    pub no_runtime_place: Mutex<bool>,
    /// The length of the evidence the seats are sent.
    pub evidence_chars: Mutex<usize>,
    /// How many calls the seats take, one entry a seat asked (default 1).
    pub seat_calls: Mutex<Vec<u32>>,
    /// Asked to judge, how many times.
    pub judge_calls: Mutex<usize>,
    /// Prices that are not the table's, by model.
    pub dear: Mutex<Vec<(String, Price)>>,
    /// What the operator declares of each model's privacy (nothing, when a
    /// model is not here).
    pub declared: Mutex<std::collections::HashMap<String, String>>,
    /// Whether each case the seats were asked was a confidential team's.
    pub private_cases: Mutex<Vec<bool>>,
    /// Makes `case` forget the confidential flag, as a careless implementation would.
    pub unflagged_cases: Mutex<bool>,
    /// The confidential flag of the work each adoption was handed.
    pub adopt_private: Mutex<Vec<bool>>,
}

impl Script {
    pub fn emitted(&self) -> Vec<TurnRequest> {
        self.emitted.lock().unwrap().clone()
    }

    pub fn last(&self) -> TurnRequest {
        self.emitted().last().cloned().unwrap()
    }
}

impl Effects for Script {
    fn privacy(&self, model: &str) -> Option<String> {
        self.declared.lock().unwrap().get(model).cloned()
    }

    fn price(&self, model: &str) -> Option<Price> {
        if self.unpriced.lock().unwrap().iter().any(|m| m == model) {
            return None;
        }
        if let Some((_, price)) = self.dear.lock().unwrap().iter().find(|(m, _)| m == model) {
            return Some(*price);
        }
        price_of(model)
    }

    fn emit(&self, turn: &TurnRequest) -> Result<(), String> {
        self.emitted.lock().unwrap().push(turn.clone());
        Ok(())
    }

    async fn base_tree(&self, _work: &Work<'_>) -> Result<String, String> {
        Ok("tree0".into())
    }

    async fn adopt(&self, work: &Work<'_>, _reply: &str) -> Adopted {
        *self.adopt_calls.lock().unwrap() += 1;
        self.adopt_private.lock().unwrap().push(work.private_only);
        let outcome = self
            .adopted
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Outcome::Adopted);
        Adopted {
            outcome,
            batch: if outcome == Outcome::Adopted && !*self.no_batch.lock().unwrap() {
                "batch1".into()
            } else {
                String::new()
            },
            reasons: String::new(),
        }
    }

    async fn visible_checks(&self, _work: &Work<'_>) -> Vec<(String, String)> {
        vec![("tests/test_a.py".into(), "assert f() == 3".into())]
    }

    async fn control(&self, _work: &Work<'_>) -> Controlled {
        *self.control_calls.lock().unwrap() += 1;
        let outcome = self
            .controlled
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Outcome::Green);
        Controlled {
            outcome,
            failing: if outcome == Outcome::Red {
                "assertion failed: f() == 3".into()
            } else {
                String::new()
            },
            report: serde_json::json!({}),
        }
    }

    fn surface_listening(&self) -> bool {
        !*self.no_surface.lock().unwrap()
    }

    fn runtime_place(&self) -> bool {
        !*self.no_runtime_place.lock().unwrap()
    }

    async fn case(&self, work: &Work<'_>, _control: &Controlled) -> Result<Case, String> {
        let extra = *self.evidence_chars.lock().unwrap();
        // A faulty implementation that forgets the flag, for the loop's own check.
        let private_only = work.private_only && !*self.unflagged_cases.lock().unwrap();
        Ok(Case::new(
            "You judge.",
            format!("Evidence: {}", "e".repeat(extra)),
            private_only,
        ))
    }

    async fn judge(&self, models: &[String], case: &Case) -> Judged {
        *self.judge_calls.lock().unwrap() += 1;
        self.private_cases.lock().unwrap().push(case.private_only());
        self.judge_models.lock().unwrap().push(models.to_vec());
        let held = self
            .judged
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Some(true));
        let calls = self.seat_calls.lock().unwrap().clone();
        // The first seat says what the script says, the others hold it, and
        // a seat that gives nothing readable ends the round.
        let seats = models
            .iter()
            .enumerate()
            .map(|(n, _)| {
                let said = if n == 0 { held } else { Some(true) };
                let asked = n == 0 || held.is_some();
                SeatJudgement {
                    held: if asked { said } else { None },
                    calls: if asked {
                        calls.get(n).copied().unwrap_or(1)
                    } else {
                        0
                    },
                }
            })
            .collect();
        Judged {
            why: "seen".into(),
            seats,
        }
    }

    async fn finish(&self, _mandate_id: &str) -> Result<(), String> {
        *self.finished.lock().unwrap() += 1;
        Ok(())
    }
}

/// The window's side: answers the turn last emitted.
pub async fn answer(pool: &SqlitePool, fx: &Script, reply: &str) -> super::drive::Drove {
    let line = fx.last().line_id;
    super::drive::report_turn(
        pool,
        fx,
        &super::turns::TurnReport {
            line_id: line,
            reply: Some(reply.to_string()),
            session: Some("session-1".into()),
            cost_usd: Some(0.2),
            ..Default::default()
        },
    )
    .await
    .unwrap()
}

pub const HANDOFF: &str = "Done.\n```subrosa-handoff\n{\"done\":[\"a\"],\"notDone\":[],\"risks\":[],\"files\":[\"src/a.rs\"]}\n```";
pub const CHECKS: &str = "The checks.\n```subrosa-checks\n{}\n```";

/// A real file database with several connections, like the app's.
pub async fn file_pool(dir: &std::path::Path) -> SqlitePool {
    let path = dir.join("june.db");
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(crate::db::open::options(&path).create_if_missing(true))
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

/// The first card of a mandate.
pub async fn card_id(pool: &SqlitePool, mandate: &str) -> String {
    use sqlx::row::Row as _;
    query("SELECT id FROM code_team_tasks WHERE mandate_id = ? ORDER BY position LIMIT 1")
        .bind(mandate)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("id")
}

/// A replan proposal of one card.
pub fn replan_with(kind: &str, budget: f64) -> String {
    format!(
        "```subrosa-cards\n{{\"cards\": [{{\"title\": \"Smaller\", \"objective\": \"Half of it.\", \"checkKind\": \"{kind}\", \"budgetUsd\": {budget}}}]}}\n```"
    )
}

/// A red_green card brought to the pilot's decision (two reprises used).
pub async fn waiting_for_the_pilot(
    pool: &SqlitePool,
    fx: &Script,
    mandate: &str,
    tree: &str,
) -> String {
    mandate_with_cards(pool, mandate, &["red_green"]).await;
    started(pool, mandate, tree).await;
    for _ in 0..3 {
        fx.controlled.lock().unwrap().push_back(Outcome::Red);
    }
    super::drive::drive(pool, fx, mandate).await;
    answer(pool, fx, CHECKS).await;
    answer(pool, fx, HANDOFF).await;
    answer(pool, fx, HANDOFF).await;
    answer(pool, fx, HANDOFF).await;
    card_id(pool, mandate).await
}

/// Waits until `done` holds, polling, at most a minute.
pub async fn until<F, Fut>(mut done: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    // A minute: a loaded machine runs a full suite beside this test.
    for _ in 0..12_000 {
        if done().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("the awaited state never came");
}

pub async fn join<T: Send + 'static>(handles: Vec<tokio::task::JoinHandle<T>>) -> Vec<T> {
    let mut out = Vec::new();
    for handle in handles {
        out.push(handle.await.unwrap());
    }
    out
}

/// Runs `work` as a task held at the point `at` (see `super::HOLD`): the
/// task parks when it gets there, and `die` ends it as a death does.
pub fn held<F>(
    at: &'static str,
    work: F,
) -> (
    tokio::task::JoinHandle<F::Output>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
)
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let parked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handle = tokio::spawn(super::HOLD.scope(
        super::Held {
            at,
            parked: parked.clone(),
            resume: None,
        },
        work,
    ));
    (handle, parked)
}

/// Runs `work` as a task paused at the point `at`: it parks there, and goes
/// on when the returned [`tokio::sync::Notify`] is notified.
pub fn paused<F>(
    at: &'static str,
    work: F,
) -> (
    tokio::task::JoinHandle<F::Output>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::sync::Arc<tokio::sync::Notify>,
)
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let parked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let resume = std::sync::Arc::new(tokio::sync::Notify::new());
    let handle = tokio::spawn(super::HOLD.scope(
        super::Held {
            at,
            parked: parked.clone(),
            resume: Some(resume.clone()),
        },
        work,
    ));
    (handle, parked, resume)
}

tokio::task_local! {
    /// The line the seats of the verdict are being asked for, in a test: the
    /// bench's operator writes it with each verdict it is asked.
    pub static JUDGING: String;
}

/// Waits for a held task to park, then kills it and the process's memory of
/// what was alive: the restart a sweep follows.
pub async fn die<T>(
    pool: &SqlitePool,
    handle: tokio::task::JoinHandle<T>,
    parked: &std::sync::atomic::AtomicBool,
) {
    until(|| async { parked.load(std::sync::atomic::Ordering::SeqCst) }).await;
    handle.abort();
    let _ = handle.await;
    super::drive::forget_process_of(pool).await;
}
