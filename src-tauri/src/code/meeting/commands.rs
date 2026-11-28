//! The window's commands for a task born of a meeting (lot C8.4,
//! ADR-0146). The agent has no path to any of them: they are Tauri
//! commands the window invokes on the person's click, and the code
//! service the runtime reaches serves none.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::spec::Spec;
use super::store::Task;
use crate::code::auto::authority::PersonGesture;
use crate::domain::types::AppError;

/// A task as the window shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    #[serde(flatten)]
    pub task: Task,
    /// Whether the run would be under an OS sandbox here ("No sandbox"
    /// otherwise, Windows).
    pub sandboxed: bool,
}

fn view(task: Task) -> TaskView {
    TaskView {
        task,
        sandboxed: super::SANDBOXED,
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::new("code_meeting_failed", error.to_string()))
}

/// The folder, through the working-folder gate: canonical, never a path
/// the gate refuses.
fn folder_of(app: &AppHandle, raw: &str) -> Result<PathBuf, AppError> {
    Ok(crate::hermes_working_dir::validate_working_dir(app, raw)?.path)
}

async fn outline_of(folder: PathBuf) -> Result<Vec<String>, AppError> {
    blocking(move || super::outline::outline(&folder)).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposeRequest {
    pub note_id: String,
    pub folder: String,
}

/// Proposes a spec of the note's meeting for the folder: one paid call,
/// asked by the person's click, kept as a proposal nothing starts from.
#[tauri::command]
pub async fn code_meeting_propose(
    app: AppHandle,
    request: ProposeRequest,
) -> Result<TaskView, AppError> {
    let folder = folder_of(&app, &request.folder)?;
    let repos = crate::commands::repositories(&app).await?;
    let note = repos.get_note(&request.note_id).await?;
    let turns = crate::longform::turns_for_note(&repos, &request.note_id).await?;
    let outline = outline_of(folder.clone()).await?;
    let proposer = super::propose::CarpeProposer::app();
    super::propose_with(
        &repos.pool,
        proposer.as_ref(),
        &note.id,
        &note.title,
        &turns,
        &folder,
        &outline,
    )
    .await
    .map(view)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRequest {
    pub note_id: String,
}

/// The note's latest task, if any.
#[tauri::command]
pub async fn code_meeting_for_note(
    app: AppHandle,
    request: NoteRequest,
) -> Result<Option<TaskView>, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    Ok(super::store::latest_for_note(&pool, &request.note_id)
        .await?
        .map(view))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptRequest {
    pub task_id: String,
    pub spec: Spec,
}

/// The person accepts the spec as they read and edited it: their gesture,
/// a click on "Plan it in Code mode".
#[tauri::command]
pub async fn code_meeting_accept(
    app: AppHandle,
    request: AcceptRequest,
) -> Result<super::Accepted, AppError> {
    let repos = crate::commands::repositories(&app).await?;
    let task = super::store::get(&repos.pool, &request.task_id)
        .await?
        .ok_or_else(|| {
            AppError::new(
                "code_meeting_unknown",
                "This spec is no longer there. Propose a new one.",
            )
        })?;
    // The folder still passes the gate, and is still the one proposed on.
    let folder = folder_of(&app, &task.folder)?;
    if folder.to_string_lossy() != task.folder {
        return Err(AppError::new(
            "code_meeting_folder_moved",
            "The folder has moved since the spec was proposed. Propose a new one.",
        ));
    }
    let turns = crate::longform::turns_for_note(&repos, &task.note_id).await?;
    let outline = outline_of(folder).await?;
    let gesture = PersonGesture::desk_card();
    super::accept_with(
        &repos.pool,
        &gesture,
        &request.task_id,
        request.spec,
        &turns,
        &outline,
    )
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindRequest {
    pub task_id: String,
    pub session_id: String,
    pub print: String,
}

/// Binds the accepted task to the run its chat started, just before the
/// chat's first message goes: a refusal stops that message.
#[tauri::command]
pub async fn code_meeting_bind(app: AppHandle, request: BindRequest) -> Result<(), AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    super::bind_with(&pool, &request.task_id, &request.session_id, &request.print).await
}
