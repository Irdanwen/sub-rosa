//! The device that runs a run writes its mirror (desktop: the app and the
//! code CLI).
//!
//! One function writes, [`write`], in one `BEGIN IMMEDIATE` transaction:
//! the phase it reads is the phase it writes, so a phase another connection
//! set while a refresh was reading is never written over (audit of C6.1,
//! M1). A mirror whose status and phase did not move is written at most once
//! per [`MIN_INTERVAL_SECONDS`]; the cost is kept to [`COST_STEP_USD`]. A
//! write that moved the status or the phase wakes the synchronisation
//! (`account::poke`) instead of waiting for its tick: "waiting on you" is
//! what the phone must learn first. In a process without the driver (the
//! code CLI) the wake is nothing, and the app's tick sends the row.

use serde_json::{json, Map, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::filters::{project_name, safe_model, safe_relative, safe_title, safe_tool};
use super::{
    admit_row, failed, object_id, phase_after, Phase, ATTRIBUTIONS, COLUMNS, COST_STEP_USD,
    MAX_NAMES_PER_STEP, MAX_STEPS, MAX_STEPS_BYTES, MAX_STEP_COUNT, MAX_USD, MIN_INTERVAL_SECONDS,
    NAMED_STEPS,
};
use crate::code::event::CodeEvent;
use crate::domain::types::AppError;

#[cfg(test)]
tokio::task_local! {
    /// The clock a test runs a simulated run on, in milliseconds.
    pub(crate) static TEST_NOW: std::cell::Cell<i64>;
}

fn now() -> chrono::DateTime<chrono::Utc> {
    #[cfg(test)]
    if let Ok(ms) = TEST_NOW.try_with(std::cell::Cell::get) {
        return chrono::DateTime::from_timestamp_millis(ms).unwrap_or_else(chrono::Utc::now);
    }
    chrono::Utc::now()
}

fn stamp(at: chrono::DateTime<chrono::Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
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

fn usd(value: f64) -> Option<f64> {
    (value.is_finite() && value >= 0.0).then(|| value.min(MAX_USD))
}

/// The digest of a run's last steps, newest last: for each, its number, who
/// made it, the tool, how many files it changed, its cost and its time; the
/// newest [`NAMED_STEPS`] also name at most three files. Bounded to
/// [`MAX_STEPS_BYTES`]: past it the names go first, then the oldest steps.
pub fn digest(rows: &[StepRow]) -> String {
    digest_within(rows, MAX_STEPS_BYTES)
}

/// [`digest`] under a bound of `max_bytes`.
pub(super) fn digest_within(rows: &[StepRow], max_bytes: usize) -> String {
    let start = rows.len().saturating_sub(MAX_STEPS);
    let kept = &rows[start..];
    let named_from = kept.len().saturating_sub(NAMED_STEPS);
    let mut steps: Vec<Value> = kept
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let names: Vec<String> = if i >= named_from {
                row.files
                    .iter()
                    .filter_map(|file| safe_relative(file))
                    .take(MAX_NAMES_PER_STEP)
                    .collect()
            } else {
                Vec::new()
            };
            let at = chrono::DateTime::parse_from_rfc3339(&row.at)
                .ok()
                .map(|at| stamp(at.with_timezone(&chrono::Utc)));
            json!({
                "n": row.n.clamp(0, i64::from(u32::MAX)),
                "by": if ATTRIBUTIONS.contains(&row.attribution.as_str()) { row.attribution.as_str() } else { "tool" },
                "tool": row.tool_name.as_deref().and_then(safe_tool),
                "files": i64::try_from(row.files.len()).unwrap_or(i64::MAX).min(super::MAX_FILES),
                "names": names,
                "cost": row.cost_usd.and_then(usd),
                "at": at,
            })
        })
        .collect();
    let fits = |steps: &[Value]| {
        serde_json::to_string(steps).map_or(usize::MAX, |text| text.len()) <= max_bytes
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

/// What the run's chat says of it: `None` when it may have a mirror, a
/// reason when it may not. A run of a temporary chat (ADR-0083) never has
/// one, whatever becomes of the chat: the mark is kept on the run itself
/// (`code_runs.temporary`), set at its creation and whenever its chat is
/// seen temporary. A run of the app whose chat cannot be found has none
/// either (fails closed); a run of the code CLI has no chat.
async fn private(
    conn: &mut sqlx_sqlite::SqliteConnection,
    run_id: &str,
    run: &sqlx_sqlite::SqliteRow,
) -> Result<bool, AppError> {
    if run.get::<i64, _>("temporary") != 0 {
        return Ok(true);
    }
    let source: String = run.get("source");
    let session: Option<String> = run.get("session_id");
    let Some(session) = session.filter(|_| source == "app") else {
        return Ok(source == "app");
    };
    let chat = query(
        "SELECT ephemeral FROM agent_tasks WHERE hermes_session_id = ?1
         ORDER BY ephemeral DESC LIMIT 1",
    )
    .bind(&session)
    .fetch_optional(&mut *conn)
    .await
    .map_err(failed)?;
    match chat.map(|row| row.get::<i64, _>("ephemeral")) {
        Some(0) => Ok(false),
        Some(_) => {
            query("UPDATE code_runs SET temporary = 1 WHERE id = ?1")
                .bind(run_id)
                .execute(&mut *conn)
                .await
                .map_err(failed)?;
            Ok(true)
        }
        None => Ok(true),
    }
}

/// The columns compared before a mirror is rewritten: `updated_at` moves
/// only when one of them changed.
const COMPARED: &[&str] = &[
    "sandboxed",
    "team",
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

/// Rewrites the mirror of `run_id` from its rows, with `phase` when the
/// caller moves it. See the module's documentation for what is written when.
async fn write(
    pool: &SqlitePool,
    run_id: &str,
    phase: Option<Phase>,
    force: bool,
) -> Result<(), AppError> {
    let Some(id) = object_id(run_id) else {
        return Ok(());
    };
    // The team's queue is read before the write transaction opens: it reads
    // other tables, and the transaction holds the mirror's alone.
    let team = super::team_writer::digest_of_run(pool, run_id).await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
    let Some(run) = query(
        "SELECT folder, session_id, engine, mode, model, budget_usd, spent_usd, status,
                source, temporary, created_at, sandboxed FROM code_runs WHERE id = ?1",
    )
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(failed)?
    else {
        return Ok(());
    };
    if private(&mut tx, run_id, &run).await? {
        query("DELETE FROM code_run_mirrors WHERE id = ?1")
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        tx.commit().await.map_err(failed)?;
        return Ok(());
    }
    let existing =
        query("SELECT status, phase, ended_at, updated_at FROM code_run_mirrors WHERE id = ?1")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(failed)?;
    let status: String = run.get("status");
    let running = status == "running";
    let held = existing
        .as_ref()
        .and_then(|row| Phase::parse(&row.get::<String, _>("phase")));
    let phase = match (running, phase, held) {
        (false, _, _) => Phase::Ended,
        (true, Some(Phase::Ended), _) => return Ok(()),
        (true, Some(moved), _) => moved,
        (true, None, Some(Phase::Ended) | None) => Phase::Working,
        (true, None, Some(kept)) => kept,
    };
    let at = now();
    let moved = existing
        .as_ref()
        .is_none_or(|row| row.get::<String, _>("status") != status || held != Some(phase));
    // Neither the status nor the phase moved: the steps and the cost wait
    // for the interval, gathered into the next write.
    let recent = existing.as_ref().is_some_and(|row| {
        chrono::DateTime::parse_from_rfc3339(&row.get::<String, _>("updated_at")).is_ok_and(
            // A clock set back is not "recent": the mirror would wait for it.
            |then| {
                (0..MIN_INTERVAL_SECONDS)
                    .contains(&(at - then.with_timezone(&chrono::Utc)).num_seconds())
            },
        )
    });
    if !moved && recent && !force {
        return Ok(());
    }
    let ended_at: Option<String> = if running {
        None
    } else {
        existing
            .as_ref()
            .and_then(|row| row.get::<Option<String>, _>("ended_at"))
            .or_else(|| Some(stamp(at)))
    };
    let title = match run.get::<Option<String>, _>("session_id") {
        Some(session) => {
            query("SELECT title FROM agent_tasks WHERE hermes_session_id = ?1 LIMIT 1")
                .bind(session)
                .fetch_optional(&mut *tx)
                .await
                .map_err(failed)?
                .map(|row| safe_title(&row.get::<String, _>("title")))
                .unwrap_or_default()
        }
        None => String::new(),
    };
    let count: i64 = query("SELECT count(*) AS n FROM code_run_steps WHERE run_id = ?1")
        .bind(run_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(failed)?
        .get("n");
    let mut rows: Vec<StepRow> = query(
        "SELECT n, attribution, tool_name, files, cost_usd, created_at FROM code_run_steps
         WHERE run_id = ?1 ORDER BY n DESC LIMIT ?2",
    )
    .bind(run_id)
    .bind(i64::try_from(MAX_STEPS).unwrap_or(20))
    .fetch_all(&mut *tx)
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
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?
        .and_then(|row| row.get("device_id"))
        .filter(|device: &String| super::filters::safe_device(device));
    let spent = usd(run.get("spent_usd")).unwrap_or(0.0);
    let spent = (spent / COST_STEP_USD).round() * COST_STEP_USD;
    let spent = (spent * 100.0).round() / 100.0;
    let created_at = chrono::DateTime::parse_from_rfc3339(&run.get::<String, _>("created_at"))
        .map_or_else(|_| stamp(at), |c| stamp(c.with_timezone(&chrono::Utc)));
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
        // Auto is Build with a judge (lot C8.1): the mirror's closed list of
        // modes stays `build`/`plan`, so every phone, older ones included,
        // keeps reading the run (ADR-0130).
        ("mode", json!(mirrored_mode(&run.get::<String, _>("mode")))),
        (
            "model",
            json!(run
                .get::<Option<String>, _>("model")
                .as_deref()
                .and_then(safe_model)),
        ),
        (
            "budget_usd",
            json!(run.get::<Option<f64>, _>("budget_usd").and_then(usd)),
        ),
        ("spent_usd", json!(spent)),
        ("status", json!(status)),
        ("phase", json!(phase.as_str())),
        ("step_count", json!(count.clamp(0, MAX_STEP_COUNT))),
        ("steps", json!(digest(&rows))),
        ("created_at", json!(created_at)),
        ("updated_at", json!(stamp(at))),
        ("ended_at", json!(ended_at)),
        (
            "sandboxed",
            json!(run
                .get::<Option<i64>, _>("sandboxed")
                .map(|flag| i64::from(flag == 1))),
        ),
        ("team", json!(team)),
    ] {
        row.insert(column.to_string(), value);
    }
    debug_assert_eq!(row.len(), COLUMNS.len());
    // The writer passes its own row through the receiver's check. A row it
    // would refuse is written without what can be dropped (title, project,
    // names); one it still refuses is not written at all.
    if admit_row(&id, &row, None).is_err() {
        row.insert("title".into(), json!(""));
        row.insert("project".into(), json!(""));
        rows.iter_mut().for_each(|step| step.files.clear());
        row.insert("steps".into(), json!(digest(&rows)));
        row.insert("team".into(), Value::Null);
        if admit_row(&id, &row, None).is_err() {
            tracing::warn!("a run mirror was not written: it would not pass its own check");
            return Ok(());
        }
    }
    let changed = COMPARED
        .iter()
        .map(|c| format!("code_run_mirrors.{c} IS NOT excluded.{c}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let assignments = COLUMNS
        .iter()
        .filter(|c| **c != "id")
        .map(|c| format!("{c}=excluded.{c}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "INSERT INTO code_run_mirrors ({}) VALUES ({}) ON CONFLICT(id) DO UPDATE SET {assignments}
         WHERE code_run_mirrors.run_id = excluded.run_id AND ({changed})",
        COLUMNS.join(","),
        vec!["?"; COLUMNS.len()].join(","),
    );
    let mut q = query(&sql);
    for column in COLUMNS {
        q = match &row[*column] {
            Value::String(s) => q.bind(s.clone()),
            Value::Number(n) if n.is_i64() => q.bind(n.as_i64()),
            Value::Number(n) => q.bind(n.as_f64()),
            _ => q.bind(Option::<String>::None),
        };
    }
    let written = q.execute(&mut *tx).await.map_err(failed)?.rows_affected();
    tx.commit().await.map_err(failed)?;
    if written > 0 && (moved || force) {
        crate::account::poke();
    }
    Ok(())
}

/// Rewrites the mirror of `run_id` from its rows (every writer of
/// `code::runs` calls it). Its phase stays the one the events gave.
pub async fn refresh(pool: &SqlitePool, run_id: &str) -> Result<(), AppError> {
    write(pool, run_id, None, false).await
}

/// Moves a running run's mirror to `phase`, with the rest of its state. An
/// ended mirror stays ended (its run's status says so), and a phase it
/// already has moves nothing.
pub async fn set_phase(pool: &SqlitePool, run_id: &str, phase: Phase) -> Result<(), AppError> {
    write(pool, run_id, Some(phase), false).await
}

/// Writes the mirror of `run_id` now, whatever the interval says, and wakes
/// the pass: the run's turn ended (the app hears it from the window), and
/// what the interval held back must not wait for a change that may never
/// come (audit of C6.1, pass 2, B-b). Its phase stays as it is.
pub async fn flush(pool: &SqlitePool, run_id: &str) -> Result<(), AppError> {
    write(pool, run_id, None, true).await
}

type Sink = (String, tokio::sync::watch::Sender<Phase>);
static PHASES: std::sync::Mutex<Option<Sink>> = std::sync::Mutex::new(None);

/// Follows the phases of this process's run (the code CLI runs one): the
/// emitter hands each event to [`observe`], and one task writes the latest
/// phase. A watch keeps only the last value, so phases that come faster than
/// the database takes them coalesce instead of queueing.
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

/// The mode a mirror carries: an Auto run is mirrored as Build.
fn mirrored_mode(mode: &str) -> &str {
    if mode == "auto" {
        "build"
    } else {
        mode
    }
}
