//! What the other devices of the account see of a code run (lot C6.1,
//! ADR-0130): its **run mirror**, one `code_run_mirrors` row (migration 088).
//!
//! The device that runs a run writes its mirror from the `code_runs` and
//! `code_run_steps` rows ([`refresh`], [`set_phase`]), in one immediate
//! transaction, at most once per [`MIN_INTERVAL_SECONDS`] unless its status
//! or phase moved, never at each delta of text. The row rides the account's
//! registry like any other (`account::sync_tables`, routing class
//! `artifact`), sealed under the vault key; the service reads nothing. It
//! leaves only once every app of the account reads it (the version gate of
//! ADR-0110 §5, `account::storage`). A phone reads the row from its own
//! database ([`list`]) and learns that it changed from the synchronisation's
//! own event, which the long wait drives (ADR-0109): no socket, no polling.
//!
//! A received row is untrusted input. [`admit_row`] is a closed list of
//! columns, types and bounds, the same check the writer passes its own row
//! through; a row that fails it is set aside as an issue and never stops the
//! synchronisation. A received mirror is history: nothing on the receiving
//! device runs, resumes or approves anything because of it.

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use crate::code::event::CodeEvent;
use crate::domain::types::AppError;

mod admit;
mod filters;
pub mod team;
#[cfg(desktop)]
pub mod team_writer;
#[cfg(desktop)]
mod writer;

pub use admit::admit_row;
pub use filters::{
    has_path_marks, has_secret, project_name, safe_model, safe_project, safe_relative, safe_title,
    safe_tool,
};
#[cfg(desktop)]
pub use team_writer::refresh_team;
#[cfg(all(desktop, test))]
pub(crate) use writer::TEST_NOW;
#[cfg(desktop)]
pub use writer::{digest, flush, follow_phases, observe, refresh, set_phase, StepRow};

/// The columns of a mirror, every one of which travels: the registry's codec
/// (`account::sync_tables`) and the receiver's closed list read this one.
pub const COLUMNS: &[&str] = &[
    "id",
    "run_id",
    "device_id",
    "title",
    "project",
    "engine",
    "mode",
    "model",
    "budget_usd",
    "spent_usd",
    "status",
    "phase",
    "step_count",
    "steps",
    "created_at",
    "updated_at",
    "ended_at",
    // Lot C6.4: 1 under an OS sandbox, 0 without one, null when the
    // running device did not say.
    "sandboxed",
    // Lot C7.6: the team's queue, a bounded JSON digest (`team`), or null.
    "team",
];

/// The columns a received mirror may lack (lot C6.4, ADR-0130 addendum of
/// 2026-11-18): a closed list of one. A row without `sandboxed` comes from
/// a writer that did not say, and is stored and shown as unknown, never as
/// jailed.
pub const OPTIONAL_COLUMNS: &[&str] = &["sandboxed", "team"];

/// The most steps a digest names: the last ones.
pub const MAX_STEPS: usize = 20;
/// The newest steps that carry file names; older ones carry a count.
pub const NAMED_STEPS: usize = 5;
/// The most file names a step of the digest names.
pub const MAX_NAMES_PER_STEP: usize = 3;
/// The longest file name, title, project, model and tool a mirror carries,
/// in characters.
pub const MAX_NAME_CHARS: usize = 120;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_PROJECT_CHARS: usize = 80;
pub const MAX_MODEL_CHARS: usize = 100;
pub const MAX_TOOL_CHARS: usize = 64;
/// The digest of the steps, serialized, in bytes.
pub const MAX_STEPS_BYTES: usize = 8 * 1024;
/// The whole row, serialized, in bytes: what one revision of a mirror can
/// cost the account's quota (ADR-0110), before sealing.
pub const MAX_ROW_BYTES: usize = 16 * 1024;
/// The bounds of the numbers a mirror carries.
pub const MAX_USD: f64 = 1_000_000.0;
pub const MAX_STEP_COUNT: i64 = 10_000_000;
pub const MAX_FILES: i64 = 1_000_000;
/// A mirror whose status and phase did not move is written at most once in
/// this many seconds: a run's steps and cost coalesce into one revision. The
/// end of a turn writes at once ([`flush`]).
pub const MIN_INTERVAL_SECONDS: i64 = 30;
/// How far ahead of this device's clock a received time may be: a clock
/// that runs a little fast passes, a time meant to pin a mirror at the top
/// of the list does not.
pub const MAX_AHEAD_MINUTES: i64 = 10;
/// The cost a mirror shows, rounded to this many dollars.
pub const COST_STEP_USD: f64 = 0.05;
/// The most mirrors the phone is handed at once.
const LIST_LIMIT: i64 = 200;

pub const STATUSES: &[&str] = &[
    "running",
    "completed",
    "failed",
    "budget_exceeded",
    "interrupted",
    "stopped",
];
pub const ENGINES: &[&str] = &["hermes", "claude_code", "opencode"];
pub const MODES: &[&str] = &["build", "plan"];
pub const ATTRIBUTIONS: &[&str] = &["tool", "background", "hand", "rewind"];

/// Where a run is, as a phone shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// A turn is under way.
    Working,
    /// The engine waits on a decision of the person (C6.2 answers it).
    Waiting,
    /// The turn ended: the run is ready to be read, or to take another turn.
    Idle,
    /// The run ended.
    Ended,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
            Self::Ended => "ended",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "working" => Some(Self::Working),
            "waiting" => Some(Self::Waiting),
            "idle" => Some(Self::Idle),
            "ended" => Some(Self::Ended),
            _ => None,
        }
    }
}

/// The phase a code event moves a run to, or `None` for an event that does
/// not change it (a delta of text, a tool's output, a usage line): those
/// never touch the mirror.
pub fn phase_after(event: &CodeEvent) -> Option<Phase> {
    match event {
        CodeEvent::RunStarted { .. }
        | CodeEvent::TurnStarted { .. }
        | CodeEvent::ApprovalResolved { .. } => Some(Phase::Working),
        CodeEvent::ApprovalRequested { .. } => Some(Phase::Waiting),
        CodeEvent::TurnFinished { .. } => Some(Phase::Idle),
        CodeEvent::RunFinished { .. } => Some(Phase::Ended),
        _ => None,
    }
}

/// The object a run's mirror travels under: the UUID inside its id
/// (`run_<32 hex>`, `cli::state::new_run_id`). Any other id has no mirror:
/// the service would refuse it, and guessing one could make two runs share
/// an object.
pub fn object_id(run_id: &str) -> Option<String> {
    let hex = run_id.strip_prefix("run_")?;
    if hex.len() != 32 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    uuid::Uuid::parse_str(hex)
        .ok()
        .map(|id| id.hyphenated().to_string())
}

/// A mirror, as the phone reads it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMirror {
    pub id: String,
    pub run_id: String,
    pub device_id: Option<String>,
    /// Whether this device runs the run: its own row in `code_runs` exists
    /// and the mirror names this device. A received mirror can never claim
    /// it: one naming the receiving device is refused on arrival
    /// ([`admit_row`]), and a receiver holds no `code_runs` row for it.
    pub here: bool,
    pub title: String,
    pub project: String,
    pub engine: String,
    pub mode: String,
    pub model: Option<String>,
    pub budget_usd: Option<f64>,
    pub spent_usd: f64,
    pub status: String,
    pub phase: String,
    pub step_count: i64,
    pub steps: Value,
    pub created_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
    /// Whether the run's agent works under an OS sandbox: `Some(false)` is
    /// a run without one (a server on Linux, lot C6.4), which the phone
    /// shows; `None`, the running device did not say.
    pub sandboxed: Option<bool>,
    /// The team's queue when a team works the run (lot C7.6): the digest
    /// as it was admitted, `None` for every other run. Read only.
    pub team: Option<Value>,
}

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_mirror_failed", error.to_string())
}

/// One stored row as the phone is handed it, or `None` for a row that does
/// not decode (left out, never a panic: a table may hold what an older
/// build of this module let in).
fn decode(row: &sqlx_sqlite::SqliteRow, me: Option<&str>) -> Option<RunMirror> {
    let device_id: Option<String> = row.try_get("device_id").ok()?;
    let local: i64 = row.try_get("local").ok()?;
    let step_count: i64 = row.try_get("step_count").ok()?;
    let steps: String = row.try_get("steps").ok()?;
    Some(RunMirror {
        id: row.try_get("id").ok()?,
        run_id: row.try_get("run_id").ok()?,
        here: local == 1 && me.is_some() && device_id.as_deref() == me,
        device_id,
        title: row.try_get("title").ok()?,
        project: row.try_get("project").ok()?,
        engine: row.try_get("engine").ok()?,
        mode: row.try_get("mode").ok()?,
        model: row.try_get("model").ok()?,
        budget_usd: row.try_get("budget_usd").ok()?,
        spent_usd: row.try_get("spent_usd").ok()?,
        status: row.try_get("status").ok()?,
        phase: row.try_get("phase").ok()?,
        step_count: step_count.clamp(0, MAX_STEP_COUNT),
        steps: serde_json::from_str(&steps).unwrap_or_else(|_| json!([])),
        created_at: row.try_get("created_at").ok()?,
        updated_at: row.try_get("updated_at").ok()?,
        ended_at: row.try_get("ended_at").ok()?,
        sandboxed: row
            .try_get::<Option<i64>, _>("sandboxed")
            .ok()?
            .map(|flag| flag == 1),
        // A digest that does not parse is shown as none: never half a team.
        team: row
            .try_get::<Option<String>, _>("team")
            .ok()?
            .and_then(|text| team::check(&text).ok().map(|()| text))
            .and_then(|text| serde_json::from_str(&text).ok()),
    })
}

/// The mirrors this device holds, its own and the ones it received, the
/// most recently changed first. A read of the local database: what the
/// phone shows is what the last synchronisation brought. A row that does
/// not decode is left out.
pub async fn list(pool: &SqlitePool) -> Result<Vec<RunMirror>, AppError> {
    let me: Option<String> = query("SELECT device_id FROM account_sync_control WHERE id=1")
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .and_then(|row| row.try_get("device_id").ok().flatten());
    let rows = query(
        "SELECT m.*, EXISTS(SELECT 1 FROM code_runs r WHERE r.id = m.run_id) AS local
         FROM code_run_mirrors m ORDER BY m.updated_at DESC, m.id LIMIT ?1",
    )
    .bind(LIST_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(failed)?;
    Ok(rows
        .iter()
        .filter_map(|row| decode(row, me.as_deref()))
        .collect())
}

/// The run mirrors this device holds, for the phone (lot C6.1). The screen
/// reads again when `subrosa://sync-updated` says a pass brought something;
/// it never asks on a clock.
#[tauri::command]
pub async fn code_run_mirrors_list(app: tauri::AppHandle) -> Result<Vec<RunMirror>, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    list(&pool).await
}

#[cfg(test)]
#[path = "mirror_team_tests.rs"]
mod team_tests;
#[cfg(test)]
#[path = "mirror_tests.rs"]
mod tests;
