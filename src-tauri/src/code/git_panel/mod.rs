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
//! - [`github`]: pull requests, their comments and checks, through the
//!   GitHub connector and its rules (lot C5.2).

pub mod baseline;
pub mod gate;
pub mod git;
pub mod github;
pub mod message;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::code::repo_git::Hooks;
use crate::domain::types::AppError;

/// Whether the panel's git is confined (git's Seatbelt profile, macOS).
pub const SANDBOXED: bool = cfg!(target_os = "macos");

/// Without a sandbox, a gesture that can make git start a program the
/// repository's configuration names (a merge driver on a stash put back,
/// a checkout's) asks the person to confirm it first.
fn unsandboxed_confirmation(confirmed: bool) -> Result<(), AppError> {
    if SANDBOXED || confirmed {
        return Ok(());
    }
    Err(AppError::new(
        "code_git_unsandboxed",
        "Without a sandbox on this system, git may run a program your repository's configuration names (a merge driver, a signature check). Confirm to go on.",
    ))
}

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
    /// Whether the panel's git runs under its profile, which starts no
    /// program a configuration names (macOS). Elsewhere nothing confines
    /// it, and the panel says so (audit of P5, D2).
    pub sandboxed: bool,
    /// Whether a commit may go now (with the status, so the panel never
    /// shows one without the other).
    pub readiness: Option<Readiness>,
    /// The branch's pull request side (lot C5.2).
    pub github: Option<GithubContext>,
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
                sandboxed: SANDBOXED,
                readiness: None,
                github: None,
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
    let pool = crate::connectors::pool(&app).await?;
    let connector = match github::connector(&pool).await {
        Ok(connector) if connector.enabled => "ready",
        Ok(_) => "off",
        Err(_) => "missing",
    };
    blocking(move || {
        let status = git::status(&repo)?;
        let readiness = Readiness {
            blockers,
            hooks_blockers,
            hooks_allowed: gate::hooks_allowed(&folder, trust.as_deref()).is_ok(),
            signs: git::signs(&repo),
        };
        let (_, repository, base, pushed) = remote_facts(&repo, status.branch.as_deref());
        let github = GithubContext {
            repository,
            branch: status.branch.clone(),
            base,
            pushed,
            ahead: status.ahead,
            connector,
        };
        Ok(PanelStatus {
            status: Some(status),
            notice: None,
            prefix: repo.prefix.clone(),
            sandboxed: SANDBOXED,
            readiness: Some(readiness),
            github: Some(github),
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
        let baseline = baseline::load(&data, &session)?;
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
        git::commit_with_their_hooks(&repo, &request.message, &baseline, recheck)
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
    /// Without a sandbox: the person confirmed the switch.
    #[serde(default)]
    pub confirmed: bool,
}

#[tauri::command]
pub async fn code_git_branch(app: AppHandle, request: BranchRequest) -> Result<(), AppError> {
    let repo = repo_of(&app, &request.session_id).await?;
    if !request.create {
        unsandboxed_confirmation(request.confirmed)?;
    }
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
    /// Without a sandbox: the person confirmed putting a stash back.
    #[serde(default)]
    pub confirmed: bool,
}

#[tauri::command]
pub async fn code_git_stash(app: AppHandle, request: StashRequest) -> Result<(), AppError> {
    if matches!(
        request.action,
        git::StashAction::Pop | git::StashAction::Apply
    ) {
        unsandboxed_confirmation(request.confirmed)?;
    }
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

/// The branch the pull request would come from, and the repository on
/// GitHub, as the person's git names them.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubContext {
    pub repository: Option<github::GithubRepo>,
    pub branch: Option<String>,
    /// The branch the remote's `HEAD` names, as a first base.
    pub base: Option<String>,
    /// The branch has a remote-tracking ref: it was pushed at least once.
    pub pushed: bool,
    /// Commits on the branch the remote has not seen yet.
    pub ahead: u32,
    /// `missing`, `off` or `ready`.
    pub connector: &'static str,
}

/// The remote the current branch follows (`origin` otherwise) and what it
/// says: `(remote, repository, base, pushed)`.
fn remote_facts(
    repo: &git::Repo,
    branch: Option<&str>,
) -> (String, Option<github::GithubRepo>, Option<String>, bool) {
    let remote = branch
        .and_then(|branch| git::config_value(repo, &format!("branch.{branch}.remote")))
        .filter(|remote| {
            !remote.is_empty()
                && remote
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        })
        .unwrap_or_else(|| "origin".to_string());
    let repository = git::config_value(repo, &format!("remote.{remote}.url"))
        .and_then(|url| github::parse_remote(&url));
    let base = git::symbolic_ref(repo, &format!("refs/remotes/{remote}/HEAD")).and_then(|full| {
        full.strip_prefix(&format!("refs/remotes/{remote}/"))
            .map(str::to_string)
    });
    let pushed =
        branch.is_some_and(|branch| git::has_ref(repo, &format!("refs/remotes/{remote}/{branch}")));
    (remote, repository, base, pushed)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRequest {
    pub session_id: String,
    pub action: github::Action,
    #[serde(default)]
    pub ask: github::Ask,
    /// The print of the call the person confirmed (`Outcome::Confirm`).
    #[serde(default)]
    pub confirmed: Option<String>,
}

#[tauri::command]
pub async fn code_github_act(
    app: AppHandle,
    request: GithubRequest,
) -> Result<github::Outcome, AppError> {
    let repo = repo_of(&app, &request.session_id).await?;
    let (repository, branch) = blocking(move || {
        let status = git::status(&repo)?;
        let (_, repository, _, _) = remote_facts(&repo, status.branch.as_deref());
        Ok((repository, status.branch))
    })
    .await?;
    let repository = repository.ok_or_else(|| {
        AppError::new(
            "code_github_no_remote",
            "This repository has no remote on github.com.",
        )
    })?;
    let pool = crate::connectors::pool(&app).await?;
    github::act(
        &pool,
        &repository,
        branch.as_deref(),
        request.action,
        &request.ask,
        request.confirmed.as_deref(),
    )
    .await
}

/// Stages one hunk the review keeps (`code_review::hunks`), in the
/// repository around `folder`: `name` is relative to that folder.
pub fn stage_kept_hunk(folder: &Path, name: &str, patch: &str, mode: &str) -> Result<(), AppError> {
    let repo = git::Repo::open(folder, None)?;
    git::stage_patch(&repo, name, patch, mode)
}
