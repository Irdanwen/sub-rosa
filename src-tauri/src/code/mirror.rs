//! What the other devices of the account see of a code run (lot C6.1,
//! ADR-0130): its **run mirror**, one `code_run_mirrors` row (migration 088).
//!
//! The device that runs a run writes its mirror from the `code_runs` and
//! `code_run_steps` rows, at each change of state ([`refresh`]) and of phase
//! ([`set_phase`]), never at each delta of text. The row rides the account's
//! registry like any other (`account::sync_tables`, routing class
//! `artifact`): the outbox coalesces the edits of one pass into one
//! revision, the revision is sealed under the vault key, and the service
//! reads nothing. A phone reads the row from its own database ([`list`]) and
//! learns that it changed from the synchronisation's own event, which the
//! long wait drives (ADR-0109): no socket, no polling.
//!
//! What never goes in it, and is refused when it arrives ([`admit_row`]):
//! the folder's path (only its last name, [`project_name`]), an absolute path
//! anywhere, a token-shaped word (`diagnostics::redact`), a diff, a
//! transcript, a file's content. A received mirror is history: nothing on the
//! receiving device runs, resumes or approves anything because of it.

use serde::Serialize;
use serde_json::{json, Map, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use crate::code::event::CodeEvent;
use crate::domain::types::AppError;

/// The most steps a digest names: the last ones.
pub const MAX_STEPS: usize = 20;
/// The most file names a step of the digest names.
pub const MAX_NAMES_PER_STEP: usize = 3;
/// The longest file name, title, project and model a mirror carries, in
/// characters.
pub const MAX_NAME_CHARS: usize = 120;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_PROJECT_CHARS: usize = 80;
pub const MAX_MODEL_CHARS: usize = 100;
/// The digest of the steps, serialized, in bytes.
pub const MAX_STEPS_BYTES: usize = 8 * 1024;
/// The whole row, serialized, in bytes: what one revision of a mirror can
/// cost the account's quota (ADR-0110), before sealing.
pub const MAX_ROW_BYTES: usize = 16 * 1024;
/// The most mirrors the phone is handed at once.
const LIST_LIMIT: i64 = 200;

const STATUSES: &[&str] = &[
    "running",
    "completed",
    "failed",
    "budget_exceeded",
    "interrupted",
    "stopped",
];
const ENGINES: &[&str] = &["hermes", "claude_code", "opencode"];
const MODES: &[&str] = &["build", "plan"];
const ATTRIBUTIONS: &[&str] = &["tool", "background", "hand", "rewind"];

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

/// Whether `text` names a path from a root: `/…`, `~/…`, `\…` or `C:\…`,
/// anywhere in it, or reaches out of the folder with `..`. A mirror refuses
/// such a text rather than trying to clean it.
pub fn has_absolute_path(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | '[' | '=' | ','))
        .any(|word| {
            let bytes = word.as_bytes();
            word.starts_with('/')
                || word.starts_with('\\')
                || word.starts_with("~/")
                || word.starts_with("~\\")
                || word == "~"
                || word.split(['/', '\\']).any(|part| part == "..")
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'\\' | b'/'))
                || word.contains("file://")
        })
}

/// Whether `text` holds a token-shaped word `diagnostics::redact` would hide.
fn has_secret(text: &str) -> bool {
    crate::diagnostics::redact(text).trim_end_matches('\n') != text.trim_end_matches('\n')
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// The folder's last name, which is all a mirror says of where a run works.
/// Empty when the folder has none that is safe to show.
pub fn project_name(folder: &str) -> String {
    let last = folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim();
    if last.is_empty()
        || last == "."
        || last == ".."
        || last.contains(':')
        || last.chars().any(char::is_control)
        || has_secret(last)
    {
        return String::new();
    }
    clip(last, MAX_PROJECT_CHARS)
}

/// A file name of a step as the digest may carry it: relative to the
/// folder, inside it, bounded. `None` for anything else.
pub fn safe_relative(path: &str) -> Option<String> {
    let path = path.trim();
    if path.is_empty()
        || path.chars().count() > MAX_NAME_CHARS
        || path.chars().any(char::is_control)
        || has_absolute_path(path)
        || has_secret(path)
    {
        return None;
    }
    Some(path.to_string())
}

/// A run's title as a mirror carries it: its chat's title, its first line,
/// bounded, and nothing if it names a path or holds a token.
pub fn safe_title(title: &str) -> String {
    let line = title.lines().next().unwrap_or_default().trim();
    if has_absolute_path(line) || has_secret(line) {
        return String::new();
    }
    clip(line, MAX_TITLE_CHARS)
}

/// One step as the digest carries it.
pub struct StepRow {
    pub n: i64,
    pub attribution: String,
    pub tool_name: Option<String>,
    pub files: Vec<String>,
    pub cost_usd: Option<f64>,
    pub at: String,
}

/// The digest of a run's last steps, newest last: for each, its number, who
/// made it, the tool, how many files it changed and at most three of their
/// names, its cost and its time. Bounded to [`MAX_STEPS_BYTES`]: past it the
/// names go first, then the oldest steps.
pub fn digest(rows: &[StepRow]) -> String {
    let start = rows.len().saturating_sub(MAX_STEPS);
    let mut steps: Vec<Value> = rows
        .iter()
        .skip(start)
        .map(|row| {
            let names: Vec<String> = row
                .files
                .iter()
                .filter_map(|file| safe_relative(file))
                .take(MAX_NAMES_PER_STEP)
                .collect();
            json!({
                "n": row.n,
                "by": if ATTRIBUTIONS.contains(&row.attribution.as_str()) { row.attribution.as_str() } else { "tool" },
                "tool": row.tool_name.as_deref().map(|tool| clip(tool, 40)).filter(|tool| !has_secret(tool) && !has_absolute_path(tool)),
                "files": row.files.len(),
                "names": names,
                "cost": row.cost_usd.filter(|cost| cost.is_finite()),
                "at": clip(&row.at, 40),
            })
        })
        .collect();
    let fits = |steps: &[Value]| {
        serde_json::to_string(steps).map_or(usize::MAX, |text| text.len()) <= MAX_STEPS_BYTES
    };
    if !fits(&steps) {
        for step in &mut steps {
            step["names"] = json!([]);
        }
    }
    while !fits(&steps) && !steps.is_empty() {
        steps.remove(0);
    }
    serde_json::to_string(&steps).unwrap_or_else(|_| "[]".to_string())
}

/// A mirror, as the phone reads it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMirror {
    pub id: String,
    pub run_id: String,
    pub device_id: Option<String>,
    /// Whether this device runs it.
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
}

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_mirror_failed", error.to_string())
}

/// The mirrors this device holds, its own and the ones it received, the
/// most recently changed first. A read of the local database: what the
/// phone shows is what the last synchronisation brought.
pub async fn list(pool: &SqlitePool) -> Result<Vec<RunMirror>, AppError> {
    let me: Option<String> = query("SELECT device_id FROM account_sync_control WHERE id=1")
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .and_then(|row| row.get("device_id"));
    let rows = query("SELECT * FROM code_run_mirrors ORDER BY updated_at DESC, id LIMIT ?1")
        .bind(LIST_LIMIT)
        .fetch_all(pool)
        .await
        .map_err(failed)?;
    Ok(rows
        .iter()
        .map(|row| {
            let device_id: Option<String> = row.get("device_id");
            RunMirror {
                id: row.get("id"),
                run_id: row.get("run_id"),
                here: device_id.is_some() && device_id == me,
                device_id,
                title: row.get("title"),
                project: row.get("project"),
                engine: row.get("engine"),
                mode: row.get("mode"),
                model: row.get("model"),
                budget_usd: row.get("budget_usd"),
                spent_usd: row.get("spent_usd"),
                status: row.get("status"),
                phase: row.get("phase"),
                step_count: row.get("step_count"),
                steps: serde_json::from_str(&row.get::<String, _>("steps"))
                    .unwrap_or_else(|_| json!([])),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
                ended_at: row.get("ended_at"),
            }
        })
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

/// Before a received mirror is written: what this device's own writer could
/// not have produced is refused (`sync_format_invalid`, so the revision is
/// parked and the others keep moving). Fails closed: a field it cannot
/// check is a refusal, never a pass.
pub fn admit_row(object: &str, row: &Map<String, Value>) -> Result<(), AppError> {
    let invalid = || AppError::new("sync_format_invalid", "A run mirror was refused.");
    let text = |field: &str| -> Result<Option<String>, AppError> {
        match row.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(invalid()),
        }
    };
    let number = |field: &str| -> Result<Option<f64>, AppError> {
        match row.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(value)) => value
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(Some)
                .ok_or_else(invalid),
            Some(_) => Err(invalid()),
        }
    };
    let run_id = text("run_id")?.ok_or_else(invalid)?;
    if object_id(&run_id).as_deref() != Some(object) || text("id")?.as_deref() != Some(object) {
        return Err(invalid());
    }
    let within = |value: Option<String>, chars: usize| {
        value.is_none_or(|value| {
            value.chars().count() <= chars && !has_absolute_path(&value) && !has_secret(&value)
        })
    };
    let one_of = |value: Option<String>, allowed: &[&str]| {
        value.is_some_and(|value| allowed.contains(&value.as_str()))
    };
    let project = text("project")?;
    if !within(project.clone(), MAX_PROJECT_CHARS)
        || project.is_some_and(|p| p.contains(['/', '\\', ':']))
        || !within(text("title")?, MAX_TITLE_CHARS)
        || !within(text("model")?, MAX_MODEL_CHARS)
        || !within(text("device_id")?, 64)
        || !one_of(text("status")?, STATUSES)
        || !one_of(text("engine")?, ENGINES)
        || !one_of(text("mode")?, MODES)
        || text("phase")?.and_then(|p| Phase::parse(&p)).is_none()
        || text("created_at")?.is_none()
        || text("updated_at")?.is_none()
    {
        return Err(invalid());
    }
    number("budget_usd")?;
    number("spent_usd")?.ok_or_else(invalid)?;
    if !matches!(row.get("step_count"), Some(Value::Number(n)) if n.as_u64().is_some()) {
        return Err(invalid());
    }
    let steps = text("steps")?.ok_or_else(invalid)?;
    if steps.len() > MAX_STEPS_BYTES {
        return Err(invalid());
    }
    let parsed: Vec<Value> = serde_json::from_str(&steps).map_err(|_| invalid())?;
    if parsed.len() > MAX_STEPS {
        return Err(invalid());
    }
    for step in &parsed {
        let names = step["names"].as_array().ok_or_else(invalid)?;
        let tool_ok = step["tool"]
            .as_str()
            .is_none_or(|tool| !has_absolute_path(tool) && !has_secret(tool));
        if names.len() > MAX_NAMES_PER_STEP
            || !tool_ok
            || names
                .iter()
                .any(|name| name.as_str().and_then(safe_relative).is_none())
        {
            return Err(invalid());
        }
    }
    let size = serde_json::to_string(row).map_or(usize::MAX, |text| text.len());
    if size > MAX_ROW_BYTES {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(desktop)]
pub use writer::{follow_phases, observe, refresh, set_phase};

#[cfg(desktop)]
mod writer {
    use super::*;

    fn now() -> String {
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    /// The columns compared before a mirror is rewritten: `updated_at` moves
    /// only when one of them changed, so a refresh that changes nothing
    /// queues nothing.
    const COMPARED: &[&str] = &[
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
        "ended_at",
    ];

    /// Rewrites the mirror of `run_id` from its rows. The cost is kept to the
    /// cent, so a run's metering does not make a revision per completion;
    /// the steps are the digest. A run of a temporary chat (ADR-0083) has no
    /// mirror, and one it had is deleted. A run whose id is no UUID has none.
    pub async fn refresh(pool: &SqlitePool, run_id: &str) -> Result<(), AppError> {
        let Some(id) = object_id(run_id) else {
            return Ok(());
        };
        let Some(run) = query(
            "SELECT folder, session_id, engine, mode, model, budget_usd, spent_usd, status,
                    created_at FROM code_runs WHERE id = ?1",
        )
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        else {
            return Ok(());
        };
        let session: Option<String> = run.get("session_id");
        let chat = match &session {
            Some(session) => query(
                "SELECT title, ephemeral FROM agent_tasks WHERE hermes_session_id = ?1
                 ORDER BY ephemeral DESC LIMIT 1",
            )
            .bind(session)
            .fetch_optional(pool)
            .await
            .map_err(failed)?,
            None => None,
        };
        if chat
            .as_ref()
            .is_some_and(|row| row.get::<i64, _>("ephemeral") != 0)
        {
            query("DELETE FROM code_run_mirrors WHERE id = ?1")
                .bind(&id)
                .execute(pool)
                .await
                .map_err(failed)?;
            return Ok(());
        }
        let title = chat
            .map(|row| safe_title(&row.get::<String, _>("title")))
            .unwrap_or_default();
        let count: i64 = query("SELECT count(*) AS n FROM code_run_steps WHERE run_id = ?1")
            .bind(run_id)
            .fetch_one(pool)
            .await
            .map_err(failed)?
            .get("n");
        let mut rows: Vec<StepRow> = query(
            "SELECT n, attribution, tool_name, files, cost_usd, created_at FROM code_run_steps
             WHERE run_id = ?1 ORDER BY n DESC LIMIT ?2",
        )
        .bind(run_id)
        .bind(i64::try_from(MAX_STEPS).unwrap_or(20))
        .fetch_all(pool)
        .await
        .map_err(failed)?
        .iter()
        .map(|row| StepRow {
            n: row.get("n"),
            attribution: row.get("attribution"),
            tool_name: row.get("tool_name"),
            files: serde_json::from_str(&row.get::<String, _>("files")).unwrap_or_default(),
            cost_usd: row.get("cost_usd"),
            at: row.get("created_at"),
        })
        .collect();
        rows.reverse();
        let device: Option<String> = query("SELECT device_id FROM account_sync_control WHERE id=1")
            .fetch_optional(pool)
            .await
            .map_err(failed)?
            .and_then(|row| row.get("device_id"));
        let existing = query("SELECT phase, ended_at FROM code_run_mirrors WHERE id = ?1")
            .bind(&id)
            .fetch_optional(pool)
            .await
            .map_err(failed)?;
        let status: String = run.get("status");
        let running = status == "running";
        let held = existing
            .as_ref()
            .and_then(|row| Phase::parse(&row.get::<String, _>("phase")));
        let phase = match held {
            _ if !running => Phase::Ended,
            Some(Phase::Ended) | None => Phase::Working,
            Some(phase) => phase,
        };
        let ended_at: Option<String> = if running {
            None
        } else {
            existing
                .and_then(|row| row.get::<Option<String>, _>("ended_at"))
                .or_else(|| Some(now()))
        };
        let spent: f64 = run.get("spent_usd");
        let spent = if spent.is_finite() {
            (spent.max(0.0) * 100.0).round() / 100.0
        } else {
            0.0
        };
        let model = run
            .get::<Option<String>, _>("model")
            .map(|m| clip(&m, MAX_MODEL_CHARS))
            .filter(|m| !has_absolute_path(m) && !has_secret(m));
        let mut row = Map::new();
        for (column, value) in [
            ("id", json!(id)),
            ("run_id", json!(run_id)),
            ("device_id", json!(device)),
            ("title", json!(title)),
            (
                "project",
                json!(project_name(&run.get::<String, _>("folder"))),
            ),
            ("engine", json!(run.get::<String, _>("engine"))),
            ("mode", json!(run.get::<String, _>("mode"))),
            ("model", json!(model)),
            (
                "budget_usd",
                json!(run
                    .get::<Option<f64>, _>("budget_usd")
                    .filter(|b| b.is_finite() && *b >= 0.0)),
            ),
            ("spent_usd", json!(spent)),
            ("status", json!(status)),
            ("phase", json!(phase.as_str())),
            ("step_count", json!(count)),
            ("steps", json!(digest(&rows))),
            ("created_at", json!(run.get::<String, _>("created_at"))),
            ("updated_at", json!(now())),
            ("ended_at", json!(ended_at)),
        ] {
            row.insert(column.to_string(), value);
        }
        // The writer checks what it wrote the way a receiver will: a row
        // another device would refuse is not sent (fails closed).
        if admit_row(&id, &row).is_err() {
            tracing::warn!("a run mirror was not written: it would not pass its own check");
            return Ok(());
        }
        let columns: Vec<&String> = row.keys().collect();
        let changed = COMPARED
            .iter()
            .map(|c| format!("code_run_mirrors.{c} IS NOT excluded.{c}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let assignments = columns
            .iter()
            .filter(|c| c.as_str() != "id")
            .map(|c| format!("{c}=excluded.{c}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "INSERT INTO code_run_mirrors ({}) VALUES ({}) ON CONFLICT(id) DO UPDATE SET {assignments}
             WHERE code_run_mirrors.run_id = excluded.run_id AND ({changed})",
            columns
                .iter()
                .map(|c| c.as_str())
                .collect::<Vec<_>>()
                .join(","),
            vec!["?"; columns.len()].join(","),
        );
        let mut q = query(&sql);
        for column in &columns {
            q = match &row[column.as_str()] {
                Value::Null => q.bind(Option::<String>::None),
                Value::String(s) => q.bind(s.clone()),
                Value::Number(n) if n.is_i64() => q.bind(n.as_i64()),
                Value::Number(n) => q.bind(n.as_f64()),
                _ => q.bind(Option::<String>::None),
            };
        }
        q.execute(pool).await.map_err(failed)?;
        Ok(())
    }

    /// Moves a running run's mirror to `phase`. An ended mirror stays ended
    /// (its run's status says so), and a phase it already has writes nothing.
    pub async fn set_phase(pool: &SqlitePool, run_id: &str, phase: Phase) -> Result<(), AppError> {
        let Some(id) = object_id(run_id) else {
            return Ok(());
        };
        query(
            "UPDATE code_run_mirrors SET phase = ?2, updated_at = ?3
             WHERE id = ?1 AND phase <> ?2 AND phase <> 'ended' AND status = 'running'",
        )
        .bind(&id)
        .bind(phase.as_str())
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?;
        Ok(())
    }

    type Sink = (String, tokio::sync::watch::Sender<Phase>);
    static PHASES: std::sync::Mutex<Option<Sink>> = std::sync::Mutex::new(None);

    /// Follows the phases of this process's run (the code CLI runs one): the
    /// emitter hands each event to [`observe`], and one task writes the
    /// latest phase. A watch keeps only the last value, so phases that come
    /// faster than the database takes them coalesce instead of queueing.
    pub fn follow_phases(pool: SqlitePool, run_id: String) {
        let (sink, mut phases) = tokio::sync::watch::channel(Phase::Working);
        if let Ok(mut slot) = PHASES.lock() {
            *slot = Some((run_id.clone(), sink));
        }
        tokio::spawn(async move {
            while phases.changed().await.is_ok() {
                let phase = *phases.borrow_and_update();
                if let Err(error) = set_phase(&pool, &run_id, phase).await {
                    tracing::warn!(code = %error.code, "a run mirror's phase was not written");
                }
            }
        });
    }

    /// Hands a code event of `run_id` to the phase writer, if this process
    /// follows that run.
    pub fn observe(run_id: &str, event: &CodeEvent) {
        let Some(phase) = phase_after(event) else {
            return;
        };
        if let Ok(slot) = PHASES.lock() {
            if let Some((followed, sink)) = slot.as_ref() {
                if followed == run_id {
                    sink.send_if_modified(|held| {
                        let moved = *held != phase;
                        *held = phase;
                        moved
                    });
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "mirror_tests.rs"]
mod tests;
