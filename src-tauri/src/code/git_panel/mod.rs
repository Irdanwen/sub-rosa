//! Code mode's git panel (lots C5.1 and C5.2 of the Code plan, ADR-0126
//! addendum 2026-11-15).
//!
//! The person's repository, seen and written by the app at their request:
//! the status, staging (whole files here, one hunk at a time from the
//! review, whose "Keep" may stage what it keeps), a commit with a message
//! the model proposes and the person edits, branches and the stash. Under
//! the jail the agent cannot write `.git` (lot C2.5), so in Sandboxed mode
//! this panel is the only way a run's work is committed: the app commits,
//! outside the jail, when the person clicks, never by itself.
//!
//! - [`git`]: every git command, through `repo_git::on_repository` (no
//!   hook unless asked for one commit, no filter, no fsmonitor, no
//!   attribute, `safe.bareRepository=explicit`, a ceiling above the
//!   working tree).
//! - [`gate`]: what keeps a commit back (the review's appeared repositories
//!   and files that run on the person's side, not reviewed yet).
//! - [`message`]: the proposed message, through the sidecar.

pub mod gate;
pub mod git;
pub mod message;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::code::repo_git::Hooks;
use crate::domain::types::AppError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRequest {
    pub session_id: String,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::new("code_git_failed", error.to_string()))?
}

/// The folder the chat works on in Code mode, as the app recorded it, still
/// passing the working-folder gate: never a path the request names.
async fn folder_of(app: &AppHandle, session_id: &str) -> Result<PathBuf, AppError> {
    let folder = crate::code_review::session_folder(app, session_id)
        .await?
        .ok_or_else(|| {
            AppError::new(
                "code_git_inactive",
                "Turn Code mode on for this chat to use the git panel.",
            )
        })?;
    let validated =
        crate::hermes_working_dir::validate_working_dir(app, &folder.to_string_lossy())?;
    if validated.path != folder {
        return Err(AppError::new(
            "code_git_folder_moved",
            "The working folder has moved since Code mode started. Turn Code mode off and on again.",
        ));
    }
    Ok(folder)
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    crate::app_paths::app_data_dir(app)
        .map_err(|error| AppError::new("code_git_failed", error.to_string()))
}

/// The repository of the chat's folder.
async fn repo_of(app: &AppHandle, session_id: &str) -> Result<git::Repo, AppError> {
    let folder = folder_of(app, session_id).await?;
    let data = data_dir(app)?;
    blocking(move || git::Repo::open(&folder, Some(&data))).await
}

/// What the panel shows: the repository's status, or why there is none.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelStatus {
    /// `None` when the folder is in no repository the app writes to.
    pub status: Option<git::Status>,
    /// `code_git_no_repository` or `code_git_unsafe_repository`.
    pub notice: Option<String>,
    /// The folder's place in its repository (`""` at the top).
    pub prefix: String,
    /// Whether a commit may go now (with the status, so the panel never
    /// shows one without the other).
    pub readiness: Option<Readiness>,
}

#[tauri::command]
pub async fn code_git_status(
    app: AppHandle,
    request: SessionRequest,
) -> Result<PanelStatus, AppError> {
    let repo = match repo_of(&app, &request.session_id).await {
        Ok(repo) => repo,
        Err(error)
            if matches!(
                error.code.as_str(),
                "code_git_no_repository" | "code_git_unsafe_repository"
            ) =>
        {
            return Ok(PanelStatus {
                status: None,
                notice: Some(error.code),
                prefix: String::new(),
                readiness: None,
            })
        }
        Err(error) => return Err(error),
    };
    let folder = folder_of(&app, &request.session_id).await?;
    let review = review_of(&app, &request.session_id).await?;
    let (blockers, mut hooks_blockers) = (gate::blockers(&review), gate::hooks_blockers(&review));
    if gate::run_stopped(
        crate::code::service::run_for(&request.session_id).as_deref(),
        gate::HOOKS_QUIET,
    )
    .is_err()
    {
        hooks_blockers.push(gate::Blocker {
            code: "run_active",
            paths: Vec::new(),
        });
    }
    let trust = crate::code::trust::runtime::app_store(&app);
    blocking(move || {
        let status = git::status(&repo)?;
        let readiness = Readiness {
            blockers,
            hooks_blockers,
            hooks_allowed: gate::hooks_allowed(&folder, trust.as_deref()).is_ok(),
            signs: git::signs(&repo),
        };
        Ok(PanelStatus {
            status: Some(status),
            notice: None,
            prefix: repo.prefix.clone(),
            readiness: Some(readiness),
        })
    })
    .await
}

/// Whether a commit may go now, and what the person may choose for it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    pub blockers: Vec<gate::Blocker>,
    /// What keeps back a commit with the person's hooks (every change of
    /// the run not reviewed, beside `blockers`).
    pub hooks_blockers: Vec<gate::Blocker>,
    /// The project is trusted as it is now: the person may run their hooks.
    pub hooks_allowed: bool,
    /// The repository signs its commits: the panel does not commit.
    pub signs: bool,
}

async fn review_of(
    app: &AppHandle,
    session_id: &str,
) -> Result<crate::code_review::CodeReviewChanges, AppError> {
    crate::code_review::code_review_changes(
        app.clone(),
        crate::code_review::CodeReviewRequest {
            session_id: session_id.to_string(),
            folder: None,
            path: None,
            follow: false,
            mode: None,
        },
    )
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageRequest {
    pub session_id: String,
    /// Relative to the repository's top, as the status lists them.
    pub paths: Vec<String>,
    pub staged: bool,
}

#[tauri::command]
pub async fn code_git_stage(app: AppHandle, request: StageRequest) -> Result<(), AppError> {
    let repo = repo_of(&app, &request.session_id).await?;
    blocking(move || git::stage(&repo, &request.paths, request.staged)).await
}

#[tauri::command]
pub async fn code_git_propose_message(
    app: AppHandle,
    request: SessionRequest,
) -> Result<String, AppError> {
    let repo = repo_of(&app, &request.session_id).await?;
    let (names, diff) = blocking(move || git::staged_diff(&repo, message::MAX_DIFF_BYTES)).await?;
    if names.is_empty() {
        return Err(AppError::new(
            "code_git_nothing_staged",
            "Nothing is staged. Stage a change first.",
        ));
    }
    message::propose(&names, &diff).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRequest {
    pub session_id: String,
    pub message: String,
    /// The person asked for their hooks on this commit (off by default).
    #[serde(default)]
    pub run_hooks: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Committed {
    pub commit: String,
}

/// Commits what is staged, once the review has nothing the person has not
/// looked at (`gate`), with their hooks only when they asked for them in a
/// project they trust.
#[tauri::command]
pub async fn code_git_commit(
    app: AppHandle,
    request: CommitRequest,
) -> Result<Committed, AppError> {
    let folder = folder_of(&app, &request.session_id).await?;
    let data = data_dir(&app)?;
    if request.run_hooks {
        return commit_with_their_hooks(app, request, folder, data).await;
    }
    let review = review_of(&app, &request.session_id).await?;
    if let Some(refused) = gate::refusal(&gate::blockers(&review)) {
        return Err(refused);
    }
    blocking(move || {
        let repo = git::Repo::open(&folder, Some(&data))?;
        git::commit(&repo, &request.message, Hooks::Off).map(|commit| Committed { commit })
    })
    .await
}

/// One commit with the person's hooks at a time.
static THEIR_HOOKS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A commit with the person's hooks: in one section that nothing else of
/// the panel enters, the run is stopped, the review empty and complete and
/// the project trusted, each read again right before the commit, between
/// two prints of the working tree (`git::commit_with_their_hooks`).
async fn commit_with_their_hooks(
    app: AppHandle,
    request: CommitRequest,
    folder: PathBuf,
    data: PathBuf,
) -> Result<Committed, AppError> {
    let _section = THEIR_HOOKS.lock().await;
    let handle = tokio::runtime::Handle::current();
    let trust = crate::code::trust::runtime::app_store(&app);
    let session = request.session_id.clone();
    blocking(move || {
        let repo = git::Repo::open(&folder, Some(&data))?;
        let recheck = || -> Result<(), AppError> {
            gate::run_stopped(
                crate::code::service::run_for(&session).as_deref(),
                gate::HOOKS_QUIET,
            )?;
            let review = handle.block_on(review_of(&app, &session))?;
            if let Some(refused) = gate::refusal(&gate::hooks_blockers(&review)) {
                return Err(refused);
            }
            gate::hooks_allowed(&folder, trust.as_deref())
        };
        git::commit_with_their_hooks(&repo, &request.message, recheck)
            .map(|commit| Committed { commit })
    })
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchRequest {
    pub session_id: String,
    pub name: String,
    /// Make the branch at the current commit and switch to it; otherwise
    /// switch to a branch the repository has.
    #[serde(default)]
    pub create: bool,
}

#[tauri::command]
pub async fn code_git_branch(app: AppHandle, request: BranchRequest) -> Result<(), AppError> {
    let repo = repo_of(&app, &request.session_id).await?;
    blocking(move || {
        if request.create {
            git::create_branch(&repo, &request.name, true)
        } else {
            git::switch_branch(&repo, &request.name)
        }
    })
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StashRequest {
    pub session_id: String,
    pub action: git::StashAction,
    /// `stash@{index}`, for every action but `push`.
    #[serde(default)]
    pub index: Option<u32>,
    #[serde(default)]
    pub message: String,
    /// `push` only: untracked files too.
    #[serde(default)]
    pub untracked: bool,
}

#[tauri::command]
pub async fn code_git_stash(app: AppHandle, request: StashRequest) -> Result<(), AppError> {
    let repo = repo_of(&app, &request.session_id).await?;
    blocking(move || match (request.action, request.index) {
        (git::StashAction::Push, _) => git::stash_push(&repo, &request.message, request.untracked),
        (action, Some(index)) => git::stash_act(&repo, index, action),
        (_, None) => Err(AppError::new(
            "code_git_stash_unknown",
            "This stash is no longer there. Refresh the panel.",
        )),
    })
    .await
}

/// Stages one hunk the review keeps (`code_review::hunks`), in the
/// repository around `folder`: `name` is relative to that folder.
pub fn stage_kept_hunk(folder: &Path, name: &str, patch: &str, mode: &str) -> Result<(), AppError> {
    let repo = git::Repo::open(folder, None)?;
    git::stage_patch(&repo, name, patch, mode)
}
