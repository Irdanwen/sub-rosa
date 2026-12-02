//! The window's commands for a task born of a meeting (lot C8.4,
//! ADR-0146). The agent has no path to any of them: they are Tauri
//! commands the window invokes on the person's click, and the code
//! service the runtime reaches serves none.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::spec::{Admitted, Block, Spec, Why};
use super::store::Task;
use crate::code::auto::authority::PersonGesture;
use crate::domain::types::AppError;

/// Why a line was set aside, without its text.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub block: Block,
    pub why: Why,
}

/// A task as the window shows it: the row (no sentence of the meeting) and
/// the spec this process holds for it, if it still does.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    #[serde(flatten)]
    pub task: Task,
    pub set_aside: Vec<Reason>,
    pub proposal: Option<Admitted>,
    /// Whether a run born of a meeting can start here (a runtime of its own,
    /// jailed, without the notes): false under Windows and Linux.
    pub own_runtime: bool,
}

pub(super) fn view(task: Task) -> TaskView {
    let proposal = super::held::of(&task.id);
    TaskView {
        set_aside: proposal
            .iter()
            .flat_map(|held| &held.set_aside)
            .map(|aside| Reason {
                block: aside.block,
                why: aside.why,
            })
            .collect(),
        proposal,
        task,
        own_runtime: super::own_runtime_here(),
    }
}

/// What the note's panel opens on: its latest task, and whether a run born
/// of a meeting can start here, said before any spec (second pass, B4).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteView {
    pub task: Option<TaskView>,
    pub own_runtime: bool,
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
    if !super::own_runtime_here() {
        return Err(no_own_runtime());
    }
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
    .map(|proposal| view(proposal.task))
}

/// The refusal where a run born of a meeting has no runtime of its own.
pub(crate) fn no_own_runtime() -> AppError {
    AppError::new(
        "code_meeting_shared_runtime",
        "This chat started from a meeting, and on this computer chats in Code mode share the runtime that can read your notes. A run from a meeting reads only its spec, so this message was not sent.",
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRequest {
    pub note_id: String,
}

/// The note's latest task, if any, and whether a run can start here.
#[tauri::command]
pub async fn code_meeting_for_note(
    app: AppHandle,
    request: NoteRequest,
) -> Result<NoteView, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    Ok(NoteView {
        task: super::store::latest_for_note(&pool, &request.note_id)
            .await?
            .map(view),
        own_runtime: super::own_runtime_here(),
    })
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
    let session_id = request.session_id.clone();
    super::bind_guarded(
        &pool,
        &request.task_id,
        &request.session_id,
        &request.print,
        move || crate::hermes_bridge::code_runtime::runs_for(&session_id),
    )
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchedRequest {
    pub source_session_id: String,
    /// The branch the runtime made: named when the window tells the app of
    /// it, absent for the check made BEFORE the runtime makes one.
    #[serde(default)]
    pub branch_session_id: Option<String>,
    /// The call is the check made before the runtime makes a branch
    /// (`may_branch_check`). Said, never inferred from a missing branch: a
    /// serialiser that drops an empty field would otherwise turn the
    /// recording of a branch into a check that records nothing (X2, pass 4).
    #[serde(default)]
    pub check_only: bool,
}

/// What a request asks for: the check before a branch, or the recording of
/// one. A request that is neither (no branch and no check) or both is
/// refused, so a lost field never passes for the other call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Branched<'a> {
    Check,
    Record(&'a str),
}

pub(crate) fn branched_kind(request: &BranchedRequest) -> Result<Branched<'_>, AppError> {
    match (request.check_only, request.branch_session_id.as_deref()) {
        (true, None) => Ok(Branched::Check),
        (false, Some(branch)) if !branch.is_empty() => Ok(Branched::Record(branch)),
        _ => Err(AppError::new(
            "code_branch_failed",
            "The branch was not opened: Sub Rosa could not keep it with its Code mode run. Your conversation is unchanged. Try again in a moment.",
        )),
    }
}

/// Asked before the runtime makes a branch of `source_session_id` (the call
/// of `code_meeting_branched` that names no branch yet): whether Sub Rosa can
/// keep it with its run (the limit of 16 per run) and, for a chat born of a
/// meeting, whether it has a runtime of its own to follow. A refusal is a
/// sentence for the person, and nothing was made yet, so no session is left
/// behind. Every other chat is allowed.
async fn may_branch_check(app: &AppHandle, source_session_id: &str) -> Result<(), AppError> {
    may_branch_with(
        &crate::hermes_bridge::code_runtime::Plain(app),
        source_session_id,
    )
    .await
}

/// [`may_branch_check`] on the app's parts (a test gives its own).
pub(crate) async fn may_branch_with<P: crate::hermes_bridge::code_runtime::AppParts>(
    parts: &P,
    source_session_id: &str,
) -> Result<(), AppError> {
    crate::hermes_bridge::session_owner::valid_session_id(source_session_id)?;
    let data_dir = parts
        .data_dir()
        .map_err(|error| AppError::new("code_branch_failed", error.message))?;
    let pool = parts.pool().await?;
    let meeting = super::store::is_meeting_chat(&pool, source_session_id).await?;
    crate::code_review::branch::may_branch(
        &data_dir,
        source_session_id,
        meeting,
        parts.own_runtime_possible(),
    )
}

/// The window made `branch_session_id` a branch of `source_session_id`
/// (third pass, b2), before it opens it: a branch of a meeting's chat
/// inherits its origin. A branch of any other chat changes nothing.
#[tauri::command]
pub async fn code_meeting_branched(
    app: AppHandle,
    request: BranchedRequest,
) -> Result<(), AppError> {
    let branch_session_id = match branched_kind(&request)? {
        Branched::Check => return may_branch_check(&app, &request.source_session_id).await,
        Branched::Record(branch) => branch,
    };
    crate::hermes_bridge::session_owner::valid_session_id(branch_session_id)?;
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    super::branched_with(&pool, &request.source_session_id, branch_session_id).await?;
    // A fork of a chat in Code mode follows that chat's run (ADR-0153
    // addendum): its next messages go to the runtime that holds it.
    let data_dir = crate::app_paths::app_data_dir(&app)
        .map_err(|error| AppError::new("code_branch_failed", error.to_string()))?;
    if crate::code_review::branch::adopt(&data_dir, &request.source_session_id, branch_session_id)?
    {
        let source = crate::code_review::branch::root_of(&data_dir, branch_session_id);
        crate::code::service::alias_branch(branch_session_id, &source);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod branched_tests {
    use super::*;

    fn request(check_only: bool, branch: Option<&str>) -> BranchedRequest {
        BranchedRequest {
            source_session_id: "20261202_090000_bk0001".into(),
            branch_session_id: branch.map(str::to_string),
            check_only,
        }
    }

    /// The check and the recording are told apart by what the window SAYS: a
    /// recording that lost its branch (a serialiser that drops an empty
    /// field, a renamed one) is refused, never a check that records nothing.
    #[test]
    fn a_request_is_a_check_or_a_recording_and_never_the_other_by_loss() {
        assert_eq!(
            branched_kind(&request(true, None)).unwrap(),
            Branched::Check
        );
        assert_eq!(
            branched_kind(&request(false, Some("20261202_090000_bk0002"))).unwrap(),
            Branched::Record("20261202_090000_bk0002")
        );
        for lost in [
            request(false, None),
            request(false, Some("")),
            request(true, Some("20261202_090000_bk0002")),
        ] {
            assert_eq!(
                branched_kind(&lost).unwrap_err().code,
                "code_branch_failed",
                "{lost:?}"
            );
        }
    }

    /// What the window sends: `checkOnly` for the check, `branchSessionId`
    /// for the recording, and a recording without its branch is refused
    /// from the JSON itself.
    #[test]
    fn the_requests_of_the_window_are_read_as_they_are_sent() {
        let check: BranchedRequest =
            serde_json::from_str(r#"{"sourceSessionId":"s","checkOnly":true}"#).unwrap();
        assert_eq!(branched_kind(&check).unwrap(), Branched::Check);
        let record: BranchedRequest =
            serde_json::from_str(r#"{"sourceSessionId":"s","branchSessionId":"b"}"#).unwrap();
        assert_eq!(branched_kind(&record).unwrap(), Branched::Record("b"));
        let lost: BranchedRequest = serde_json::from_str(r#"{"sourceSessionId":"s"}"#).unwrap();
        assert!(branched_kind(&lost).is_err());
        let null: BranchedRequest =
            serde_json::from_str(r#"{"sourceSessionId":"s","branchSessionId":null}"#).unwrap();
        assert!(branched_kind(&null).is_err());
    }
}
