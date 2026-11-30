//! The `code_meeting_tasks` rows (migration 092, ADR-0146): proposed by a
//! model, accepted by the person's gesture, launched once.
//!
//! A row keeps no sentence of the meeting (second pass, M4): no spec, no
//! line set aside, no title. Prints, places and ids only; the spec the
//! person reads is held in the app's memory ([`super::held`]). A row goes
//! with its note (the trigger of migration 092).

use serde::Serialize;
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::spec::Passage;
use crate::code::auto::authority::PersonGesture;
use crate::domain::types::AppError;

/// Where a task stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// A model wrote it: nothing can start from it.
    Proposed,
    /// The person accepted it, by the print they read.
    Accepted,
    /// Bound to the run it started, once.
    Launched,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Accepted => "accepted",
            Self::Launched => "launched",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "accepted" => Self::Accepted,
            "launched" => Self::Launched,
            _ => Self::Proposed,
        }
    }
}

/// One task, as kept.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub note_id: String,
    pub folder: String,
    pub status: Status,
    /// The print of the spec the person accepted.
    #[serde(skip)]
    pub print: Option<String>,
    /// The random reference a pull request cites (never the note's id).
    #[serde(skip)]
    pub reference: String,
    /// The spec's prints, as [`super::prints::SpecPrints::to_column`] writes
    /// them (third pass, M-a): set at the acceptance.
    #[serde(skip)]
    pub spec_prints: Option<String>,
    pub passage: Passage,
    pub model: String,
    pub prompt_version: String,
    pub cost_usd: Option<f64>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub created_at: String,
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_meeting_failed", error.to_string())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn usize_of(value: Option<i64>) -> Option<usize> {
    value.and_then(|value| usize::try_from(value).ok())
}

fn i64_of(value: Option<usize>) -> Option<i64> {
    value.and_then(|value| i64::try_from(value).ok())
}

/// A new proposal: always `proposed`, whatever the model said.
pub struct NewTask<'a> {
    pub id: &'a str,
    pub note_id: &'a str,
    pub folder: &'a str,
    pub reference: &'a str,
    pub passage: Passage,
    pub model: &'a str,
    pub prompt_version: &'a str,
    pub cost_usd: Option<f64>,
}

pub async fn insert(pool: &SqlitePool, task: &NewTask<'_>) -> Result<(), AppError> {
    let now = now();
    query(
        "INSERT INTO code_meeting_tasks (id, note_id, folder, status, reference, from_turn, to_turn,
                                         from_ms, to_ms, model, prompt_version, cost_usd,
                                         created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
    )
    .bind(task.id)
    .bind(task.note_id)
    .bind(task.folder)
    .bind(Status::Proposed.as_str())
    .bind(task.reference)
    .bind(i64_of(task.passage.from_turn))
    .bind(i64_of(task.passage.to_turn))
    .bind(task.passage.from_ms)
    .bind(task.passage.to_ms)
    .bind(task.model)
    .bind(task.prompt_version)
    .bind(task.cost_usd)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(failed)?;
    Ok(())
}

fn task_of(row: &sqlx_sqlite::SqliteRow) -> Result<Task, AppError> {
    Ok(Task {
        id: row.try_get("id").map_err(failed)?,
        note_id: row.try_get("note_id").map_err(failed)?,
        folder: row.try_get("folder").map_err(failed)?,
        status: Status::parse(&row.try_get::<String, _>("status").map_err(failed)?),
        print: row.try_get("print").map_err(failed)?,
        reference: row.try_get("reference").map_err(failed)?,
        spec_prints: row.try_get("spec_prints").map_err(failed)?,
        passage: Passage {
            from_turn: usize_of(row.try_get("from_turn").map_err(failed)?),
            to_turn: usize_of(row.try_get("to_turn").map_err(failed)?),
            from_ms: row.try_get("from_ms").map_err(failed)?,
            to_ms: row.try_get("to_ms").map_err(failed)?,
        },
        model: row.try_get("model").map_err(failed)?,
        prompt_version: row.try_get("prompt_version").map_err(failed)?,
        cost_usd: row.try_get("cost_usd").map_err(failed)?,
        run_id: row.try_get("run_id").map_err(failed)?,
        session_id: row.try_get("session_id").map_err(failed)?,
        created_at: row.try_get("created_at").map_err(failed)?,
    })
}

pub async fn get(pool: &SqlitePool, id: &str) -> Result<Option<Task>, AppError> {
    query("SELECT * FROM code_meeting_tasks WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .as_ref()
        .map(task_of)
        .transpose()
}

/// The note's latest task.
pub async fn latest_for_note(pool: &SqlitePool, note_id: &str) -> Result<Option<Task>, AppError> {
    query(
        "SELECT * FROM code_meeting_tasks WHERE note_id = ?1
         ORDER BY created_at DESC, rowid DESC LIMIT 1",
    )
    .bind(note_id)
    .fetch_optional(pool)
    .await
    .map_err(failed)?
    .as_ref()
    .map(task_of)
    .transpose()
}

/// The task a chat's run was launched from, if any.
pub async fn launched_for_session(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<Task>, AppError> {
    query(
        "SELECT * FROM code_meeting_tasks WHERE session_id = ?1 AND status = 'launched'
         ORDER BY updated_at DESC, rowid DESC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .map_err(failed)?
    .as_ref()
    .map(task_of)
    .transpose()
}

/// The person accepted the spec whose print is `print` (the person's
/// gesture: only the window's command makes one). Refused once the task
/// was launched.
pub async fn accept(
    pool: &SqlitePool,
    id: &str,
    _by: &PersonGesture,
    print: &str,
    passage: Passage,
    spec_prints: &str,
) -> Result<(), AppError> {
    let changed = query(
        "UPDATE code_meeting_tasks
         SET status = 'accepted', print = ?2, from_turn = ?3, to_turn = ?4,
             from_ms = ?5, to_ms = ?6, updated_at = ?7, spec_prints = ?8
         WHERE id = ?1 AND status IN ('proposed', 'accepted')",
    )
    .bind(id)
    .bind(print)
    .bind(i64_of(passage.from_turn))
    .bind(i64_of(passage.to_turn))
    .bind(passage.from_ms)
    .bind(passage.to_ms)
    .bind(now())
    .bind(spec_prints)
    .execute(pool)
    .await
    .map_err(failed)?
    .rows_affected();
    if changed != 1 {
        return Err(AppError::new(
            "code_meeting_launched",
            "This task has already started a run. Propose a new spec to start another.",
        ));
    }
    Ok(())
}

/// Binds the accepted task, by the print the person accepted, to the run it
/// started: once, and only from `accepted`.
pub async fn launch(
    pool: &SqlitePool,
    id: &str,
    print: &str,
    run_id: &str,
    session_id: &str,
) -> Result<(), AppError> {
    let changed = query(
        "UPDATE code_meeting_tasks
         SET status = 'launched', run_id = ?3, session_id = ?4, updated_at = ?5
         WHERE id = ?1 AND status = 'accepted' AND print = ?2",
    )
    .bind(id)
    .bind(print)
    .bind(run_id)
    .bind(session_id)
    .bind(now())
    .execute(pool)
    .await
    .map_err(failed)?
    .rows_affected();
    if changed != 1 {
        return Err(AppError::new(
            "code_meeting_not_accepted",
            "Accept the spec as it is shown before starting a run from it.",
        ));
    }
    Ok(())
}

/// The note a pull request's `reference` cites, on this device only: the
/// reference is random and local, so no one without this row links it to
/// the note.
pub async fn note_of_reference(
    pool: &SqlitePool,
    reference: &str,
) -> Result<Option<String>, AppError> {
    let row = query("SELECT note_id FROM code_meeting_tasks WHERE reference = ?1")
        .bind(reference)
        .fetch_optional(pool)
        .await
        .map_err(failed)?;
    row.map(|row| row.try_get("note_id").map_err(failed))
        .transpose()
}

/// Whether the chat `session_id` was started for a meeting's task: its
/// task is launched on it, whatever run the chat is on now.
pub async fn is_meeting_chat(pool: &SqlitePool, session_id: &str) -> Result<bool, AppError> {
    Ok(query(
        "SELECT 1 FROM code_meeting_tasks WHERE session_id = ?1 AND status = 'launched' LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .map_err(failed)?
    .is_some())
}

/// A branch of the chat `source_session` (third pass, b2): when that chat
/// was started for a meeting's task, the branch `branch_session` gets the
/// same task's launched row (its note, folder, print, passage, reference
/// and the spec's prints; no run yet), so it inherits the origin: the same
/// runtime without the notes, the same rule for Auto, the same refusal
/// where no runtime of its own exists. Returns whether it did. A branch of
/// a branch inherits the same way.
pub async fn branch(
    pool: &SqlitePool,
    source_session: &str,
    branch_session: &str,
    new_id: &str,
) -> Result<bool, AppError> {
    let Some(source) = launched_for_session(pool, source_session).await? else {
        return Ok(false);
    };
    if is_meeting_chat(pool, branch_session).await? {
        return Ok(true);
    }
    let now = now();
    query(
        "INSERT INTO code_meeting_tasks (id, note_id, folder, status, reference, print, spec_prints,
                                         from_turn, to_turn, from_ms, to_ms, model, prompt_version,
                                         cost_usd, run_id, session_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'launched', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL, ?13,
                 ?14, ?14)",
    )
    .bind(new_id)
    .bind(&source.note_id)
    .bind(&source.folder)
    .bind(&source.reference)
    .bind(&source.print)
    .bind(&source.spec_prints)
    .bind(i64_of(source.passage.from_turn))
    .bind(i64_of(source.passage.to_turn))
    .bind(source.passage.from_ms)
    .bind(source.passage.to_ms)
    .bind(&source.model)
    .bind(&source.prompt_version)
    .bind(branch_session)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(failed)?;
    Ok(true)
}
