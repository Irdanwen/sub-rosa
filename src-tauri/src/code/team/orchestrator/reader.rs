//! What the team's surface reads (lot C7.6): the loop as rows, the quote
//! made before the start, and one lane opened on demand. The surface holds
//! no phase logic: this module says what the rows say and decides nothing.
//!
//! - [`view`]: the loop's status, its roster, what each role has spent and
//!   holds in reserve, what may have been billed, every line and the cards
//!   with their logs. Replies are not here (a lane is read when opened,
//!   [`lane`]), so the view stays small however long the work ran.
//! - [`preview`]: the quote by role, made without starting anything. The
//!   surface shows it before it offers the start.
//! - [`lane`]: the text of one line, bounded: what a model replied and what
//!   the app found. It is a model's text and travels as such.
//!
//! The two events the window hears are named here and in
//! `src/lib/code/team-events.json`, one file the Rust test and the
//! TypeScript test both read.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use sqlx_sqlite::SqlitePool;

use super::budget::{self, Prices};
use super::drive;
use super::ledger::{self, LoadError, SeatRow};
use super::{Outcome, State};
use crate::code::team::cards;
use crate::domain::types::AppError;

/// Emitted when something the surface shows may have changed without a turn
/// being asked of the window: the loop waited, stopped or finished.
pub const TEAM_CHANGED_EVENT: &str = "june://code-team-changed";

/// The most a lane carries of one text, in bytes.
pub const LANE_MAX_BYTES: usize = 16 * 1024;

fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn missing(error: LoadError) -> AppError {
    match error {
        LoadError::Missing => AppError::new("code_team_loop_missing", "This mandate has no loop."),
        LoadError::Illegible(bad) => AppError::new("code_team_loop_illegible", bad.sentence()),
        LoadError::Db(error) => error,
    }
}

/// The loop as the surface reads it.
///
/// # Errors
///
/// A loop that is missing or cannot be read.
pub async fn view(pool: &SqlitePool, mandate_id: &str) -> Result<Value, AppError> {
    let snapshot = ledger::load(pool, mandate_id).await.map_err(missing)?;
    let cards = cards::list(pool, mandate_id).await?;
    let roles: Vec<&str> = snapshot.row.caps.keys().map(String::as_str).collect();
    let spent: BTreeMap<&str, f64> = roles
        .iter()
        .map(|role| (*role, snapshot.counted_by_role(role) + 0.0))
        .collect();
    // (`+ 0.0`: an empty sum is negative zero, which a screen would write.)
    // What a call in flight holds back, by role: its reservation.
    let mut held: BTreeMap<&str, f64> = roles.iter().map(|role| (*role, 0.0)).collect();
    let mut maybe_billed = 0.0;
    for line in &snapshot.lines {
        if line.state == State::Intended {
            if let Some(total) = held.get_mut(line.role.as_str()) {
                *total += line.reserved_usd;
            }
        }
        if line.state == State::Lost {
            maybe_billed += line.reserved_usd;
        }
    }
    let lines: Vec<Value> = snapshot
        .lines
        .iter()
        .map(|line| {
            json!({
                "id": line.id, "taskId": line.task_id, "phase": line.phase.as_str(),
                "attempt": line.attempt, "turn": line.turn, "role": line.role,
                "state": line.state.as_str(), "outcome": line.outcome.map(Outcome::as_str),
                "reservedUsd": line.reserved_usd, "costUsd": line.cost_usd,
                "model": line.detail["model"].as_str().unwrap_or_default(),
                "batch": line.detail["batch"].as_str().unwrap_or_default(),
                "neverStarted": never_started(line),
            })
        })
        .collect();
    let waits_for = waits_for(&snapshot, drive::waits_for_place(mandate_id));
    let seats: Vec<Value> = snapshot
        .row
        .seats
        .iter()
        .map(|seat| json!({"role": seat.role, "model": seat.model}))
        .collect();
    Ok(json!({
        "mandateId": mandate_id,
        "status": snapshot.row.status.as_str(), "waiting": snapshot.row.waiting,
        "composition": snapshot.row.composition, "caps": snapshot.row.caps,
        "spent": spent, "reserved": held, "maybeBilledUsd": maybe_billed,
        "seats": seats, "lines": lines, "cards": cards,
        "waitsFor": waits_for,
    }))
}

/// What a running loop waits for before a turn can go (lot C7.6, pass 3,
/// D2), or `null`: a runtime place that the chats or another turn of a team
/// hold, with who holds them, or a turn that could not start and says why.
/// The surface says it in its own words; nothing here is a sentence.
fn waits_for(snapshot: &ledger::Snapshot, place_wait: bool) -> Value {
    if snapshot.row.status != super::Status::Running {
        return Value::Null;
    }
    let unstarted: Vec<&str> = snapshot
        .lines
        .iter()
        .filter(|line| line.state == State::Intended)
        .filter_map(|line| line.detail["unstarted"].as_str())
        .collect();
    if place_wait || unstarted.contains(&drive::NO_RUNTIME_PLACE) {
        let (chats, team) = crate::hermes_bridge::code_runtime::places();
        return json!({"kind": "place", "chats": chats, "team": team});
    }
    // A refusal that does not pass is said as such, not as a wait (B2), and
    // the cause is a sentence the catalog knows when the app knows it (B4).
    match unstarted.first() {
        Some(said) => {
            let cause = super::causes::of(said);
            let kind = if cause.permanent {
                "refused"
            } else if cause.kind == super::causes::Kind::Runtime {
                "runtime"
            } else {
                "start"
            };
            json!({"kind": kind, "why": cut(&cause.why, 300)})
        }
        None => Value::Null,
    }
}

/// What the team would cost, and what the cards allow. Nothing is started,
/// written or spent.
///
/// # Errors
///
/// A mandate with no card, or a seat whose model the operator does not price.
pub async fn preview(
    pool: &SqlitePool,
    prices: &dyn Prices,
    mandate_id: &str,
    seats: &[SeatRow],
) -> Result<Value, AppError> {
    let cards = cards::list(pool, mandate_id).await?;
    let quote = budget::quote(seats, cards.len(), prices)?;
    let allowed: f64 = cards.iter().map(|card| card.budget_usd).sum();
    Ok(json!({
        "quote": quote,
        "budgetUsd": allowed,
        "overBudget": quote.total_usd > allowed,
        "cards": cards.len(),
    }))
}

/// One line's text, bounded: the reply a model gave, the output the app
/// found failing, and the reasons it gave for a refusal.
///
/// # Errors
///
/// A line that does not exist or cannot be read.
pub async fn lane(pool: &SqlitePool, line_id: &str) -> Result<Value, AppError> {
    let Some(line) = ledger::line(pool, line_id).await? else {
        return Err(AppError::new(
            "code_team_line_unknown",
            "There is no such turn.",
        ));
    };
    let text = |key: &str| {
        cut(
            line.detail[key].as_str().unwrap_or_default(),
            LANE_MAX_BYTES,
        )
    };
    Ok(json!({
        "id": line.id, "taskId": line.task_id, "role": line.role, "phase": line.phase.as_str(),
        "state": line.state.as_str(), "outcome": line.outcome.map(Outcome::as_str),
        "reply": cut(&line.reply, LANE_MAX_BYTES),
        "failing": text("failing"), "reasons": text("reasons"), "why": text("why"),
        "batch": line.detail["batch"].as_str().unwrap_or_default(),
        "neverStarted": never_started(&line),
    }))
}

/// A turn the loop gave up on without ever starting it (a refusal or a
/// runtime that did not pass): its outcome is `silent` in the rows, but it
/// is not an agent that said nothing (pass 5, B5).
///
/// The contract of the view (pass 6, D3): true only for a line SETTLED
/// `silent` that carries the mark of a turn that did not start. A line that
/// is only waiting for another try (still `intended`, marked, no outcome) is
/// false: its wait is told by `waitsFor`, and a turn that was handed again
/// and then ran has had its mark taken off.
fn never_started(line: &ledger::Line) -> bool {
    line.outcome == Some(Outcome::Silent) && line.detail["unstarted"].is_string()
}

/// Tells the window that the loop moved while no turn was asked of it.
pub fn announce(app: &tauri::AppHandle, mandate_id: &str) {
    use tauri::Emitter as _;
    let _ = app.emit(TEAM_CHANGED_EVENT, json!({"mandateId": mandate_id}));
}

/// The loop, driven as far as it goes, then the window told.
pub async fn drive_then_announce(
    app: tauri::AppHandle,
    pool: SqlitePool,
    fx: super::effects::AppEffects,
    mandate_id: String,
) {
    drive::drive(&pool, &fx, &mandate_id).await;
    let _ = drive::take_place_wait_change(&mandate_id);
    // The phone's mirror of the run says what the loop now says.
    let _ = crate::code::mirror::refresh_team(&pool, &mandate_id).await;
    announce(&app, &mandate_id);
}
