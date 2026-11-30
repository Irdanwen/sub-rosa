//! A database, a mandate with cards, a roster, and effects that follow a
//! script: what the loop's tests stand on.

use std::collections::VecDeque;
use std::sync::Mutex;

use sqlx::query::query;
use sqlx_sqlite::SqlitePool;

use super::budget::Price;
use super::drive::{Adopted, Controlled, Effects, Judged, Work};
use super::ledger::SeatRow;
use super::turns::TurnRequest;
use super::Outcome;
use crate::code::team::cards::{self, NewCard};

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
        .roster("power", &Default::default(), &[])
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
            mandate_id: id,
            composition: "power",
            seats: &seats(),
            tree,
            brief: "A small Rust project.",
            confirmed: true,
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
    fn price(&self, model: &str) -> Option<Price> {
        if self.unpriced.lock().unwrap().iter().any(|m| m == model) {
            return None;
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

    async fn adopt(&self, _work: &Work<'_>, _reply: &str) -> Adopted {
        *self.adopt_calls.lock().unwrap() += 1;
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

    async fn judge(&self, _work: &Work<'_>, models: &[String], _control: &Controlled) -> Judged {
        self.judge_models.lock().unwrap().push(models.to_vec());
        let held = self
            .judged
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Some(true));
        Judged {
            held,
            cost_usd: 0.01,
            why: "seen".into(),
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
