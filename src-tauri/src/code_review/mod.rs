//! Code mode (ADR-0090): a chat that works on the code in its working folder
//! (ADR-0014), and a review of every file it changed, each one kept or
//! reverted by the person.
//!
//! The agent edits files the way it already can in a working folder: its own
//! file tools, or the Claude Code / Codex CLI the person installed, which the
//! runtime already drives. What this module adds is the record of where the
//! folder started, so the review can show what this chat changed, and only
//! that:
//!
//! - **In a git repository with a commit**, the start is the commit the folder
//!   was on, plus a copy of every file that already differed from it or was
//!   untracked. The diff is against that start, not against whatever HEAD is
//!   now, so a commit the agent makes does not hide its work, and work the
//!   person had in progress before the mode started is not offered for
//!   revert.
//! - **Elsewhere**, the start is a copy of the folder's files (rebuilt folders
//!   like `node_modules` skipped, 20 000 files at most).
//!
//! Since 2026-10-24 (ADR-0090 addendum, ADR-0124) a new start is the step 0
//! of a code run on the step timeline (`crate::code::timeline`): one tree of
//! the whole folder in a shadow git store, with no file copied and no limit
//! on the folder's size. The commands, the keep and the revert stay as they
//! were; a review recorded before (`review.json` version 1) keeps working on
//! its copies until Code mode is turned off.
//!
//! Reverting is the dangerous half, so it is narrow: only a file listed as
//! changed at the moment of the revert, named by a plain relative path, in
//! the folder (a link that leads out is refused), restored from a copy taken
//! at the start or removed if it did not exist. Keeping a change makes the
//! file's current state its new start. The record lives in the app's data
//! folder, never in the working folder, and stopping the mode removes it and
//! touches nothing else.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::domain::types::AppError;

pub(crate) mod branch;
mod hunks;
mod review;
#[cfg(test)]
mod stage_tests;
mod strings;
#[cfg(test)]
mod tests;
mod timeline_review;
#[cfg(test)]
mod timeline_tests;
mod tree;

pub use review::{ChangeStatus, FileChange};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeReviewRequest {
    pub session_id: String,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// The chat is about to send a message in Code mode: follow its run
    /// (a status read for display never does, so a chat merely opened costs
    /// no watcher).
    #[serde(default)]
    pub follow: bool,
    /// The mode a new run starts in: `build` (the default) or `plan`, for
    /// a chat started in Plan (audit P2, M-4). Anything else is refused.
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeReviewStatus {
    pub active: bool,
    pub folder: Option<String>,
    /// `git` or `snapshot`.
    pub base: Option<&'static str>,
    pub started_at: Option<String>,
    /// Why the folder's repository is not read, when one is there and the
    /// app refused it (`repo_git::Refusal::code`): the review then compares
    /// with a copy of the folder, and says so.
    pub repository_notice: Option<&'static str>,
    /// The chat asked is a fork of the chat whose Code mode this is: turning
    /// the mode off from it stops the run of its source (ADR-0153), which
    /// the window says before it asks.
    pub from_fork: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeReviewChanges {
    pub status: CodeReviewStatus,
    pub changes: Vec<FileChange>,
    /// The list was cut (too many files changed, or too many to walk).
    pub truncated: bool,
    /// The attributes files differ from the base commit (the review says
    /// so: which files are filtered is read from that commit only).
    pub attributes_changed: bool,
    /// What the snapshot of the folder now could not record, named.
    pub left_out: Vec<crate::code::timeline::LeftOut>,
    /// The person's global git configuration could not be read in full:
    /// files they ignore everywhere may be listed.
    pub global_config_unread: bool,
    /// Repositories nested in the folder: nothing inside them is compared.
    pub nested_repositories: Vec<String>,
    /// Git repositories that appeared in the folder during the run, by
    /// their content, not reviewed yet (`code::surface::repos`).
    pub appeared_repositories: Vec<crate::code::surface::repos::Appeared>,
    /// The folder could not be checked for them: the terminal stays closed.
    pub repositories_unchecked: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepRepositoryRequest {
    pub session_id: String,
    pub path: String,
    /// The identity the review showed: only that repository is kept.
    pub identity: String,
    /// The person confirmed, after being told what git does there.
    #[serde(default)]
    pub confirmed: bool,
}

const INACTIVE: CodeReviewStatus = CodeReviewStatus {
    active: false,
    folder: None,
    base: None,
    started_at: None,
    repository_notice: None,
    from_fork: false,
};

/// A review as recorded: on copies (version 1) or on the timeline.
enum Record {
    Legacy(review::Review),
    Timeline(timeline_review::Review),
}

fn status_of(record: &Record) -> CodeReviewStatus {
    let (folder, base, started_at) = match record {
        Record::Legacy(review) => (
            &review.folder,
            match review.base {
                review::Base::Git { .. } => "git",
                review::Base::Snapshot => "snapshot",
            },
            &review.started_at,
        ),
        Record::Timeline(review) => (
            &review.folder,
            if review.in_repository {
                "git"
            } else {
                "snapshot"
            },
            &review.started_at,
        ),
    };
    CodeReviewStatus {
        active: true,
        folder: Some(folder.to_string_lossy().into_owned()),
        base: Some(base),
        started_at: Some(started_at.clone()),
        repository_notice: crate::code::repo_git::refusal(folder)
            .map(crate::code::repo_git::Refusal::code),
        from_fork: false,
    }
}

fn folder_of(record: &Record) -> &std::path::Path {
    match record {
        Record::Legacy(review) => &review.folder,
        Record::Timeline(review) => &review.folder,
    }
}

/// The folder a chat works on in Code mode, as the app recorded it when the
/// mode started: what the folder's trust may be given for from that chat
/// (lot C3.2), never a path the runtime sends.
pub(crate) async fn session_folder(
    app: &AppHandle,
    session_id: &str,
) -> Result<Option<PathBuf>, AppError> {
    let store = store(app, session_id)?;
    let record = blocking(move || load_record(&store)).await?;
    Ok(record
        .as_ref()
        .map(|record| folder_of(record).to_path_buf()))
}

fn load_record(store: &std::path::Path) -> Result<Option<Record>, AppError> {
    let bytes = match std::fs::read(store.join("review.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(AppError::new("code_review_failed", error.to_string())),
    };
    let version = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|value| value.get("version").and_then(serde_json::Value::as_u64));
    if version == Some(u64::from(timeline_review::VERSION)) {
        return serde_json::from_slice(&bytes)
            .map(|review| Some(Record::Timeline(review)))
            .map_err(|error| AppError::new("code_review_failed", error.to_string()));
    }
    review::load(store).map(|review| review.map(Record::Legacy))
}

/// The timeline's store of a review's folder.
async fn timeline_store(
    app: &AppHandle,
    folder: &std::path::Path,
) -> Result<crate::code::timeline::Store, AppError> {
    let root = crate::code::timeline::store_root(
        &crate::app_paths::app_data_dir(app)
            .map_err(|error| AppError::new("code_review_failed", error.to_string()))?,
    );
    let folder = folder.to_path_buf();
    blocking(move || crate::code::timeline::Store::open(&root, &folder)).await
}

/// What a chat's Code mode record says, read from the app's data folder
/// alone (lot C4.1b, second pass): no Code mode, a run of the step
/// timeline, a review of before the timeline, or a record that cannot be
/// read (then nothing is routed on a guess).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CodeRecord {
    Off,
    Timeline { run_id: String, folder: PathBuf },
    Legacy,
    Unreadable,
}

/// The chat's Code mode record in `data_dir`.
pub(crate) fn record_in(data_dir: &std::path::Path, session_id: &str) -> CodeRecord {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return CodeRecord::Unreadable;
    }
    match load_record(&store_in(data_dir, session_id)) {
        Ok(None) => CodeRecord::Off,
        Ok(Some(Record::Timeline(review))) => CodeRecord::Timeline {
            run_id: review.run_id,
            folder: review.folder,
        },
        Ok(Some(Record::Legacy(_))) => CodeRecord::Legacy,
        Err(_) => CodeRecord::Unreadable,
    }
}

/// The chat's Code mode run, followed (lot C4.1b): its id and its folder,
/// when the chat is in Code mode on a run of the step timeline and the code
/// service follows it now. What a Code mode runtime of its own serves.
pub(crate) async fn followed_run(
    app: &AppHandle,
    session_id: &str,
) -> Result<Option<(String, PathBuf)>, AppError> {
    let store = store(app, session_id)?;
    let record = blocking(move || load_record(&store)).await?;
    let Some(Record::Timeline(review)) = record else {
        return Ok(None);
    };
    follow(app, &review).await;
    let followed = crate::code::service::run_for(&review.session_id)
        .is_some_and(|run| run.run_id == review.run_id);
    Ok(followed.then(|| (review.run_id.clone(), review.folder.clone())))
}

/// A timeline review's run, followed by the code service again: after a
/// restart, or after the app let it go for being idle, the chat's next
/// message in Code mode brings it back.
async fn follow(app: &AppHandle, review: &timeline_review::Review) {
    if let Err(error) = crate::code::commands::ensure_live(
        app,
        &review.session_id,
        &review.run_id,
        &review.folder,
        &review.base_tree,
    )
    .await
    {
        tracing::warn!(code = %error.code, "Code mode's run is not followed");
        return;
    }
    // The forks of the chat follow the same run (ADR-0153 addendum).
    if let Ok(data_dir) = crate::app_paths::app_data_dir(app) {
        for fork in branch::of_run(&data_dir, &review.session_id, &review.run_id) {
            crate::code::service::alias_branch(&fork, &review.session_id);
        }
    }
}

/// The chat whose Code mode serves `session_id` (itself, unless it is a fork).
fn fork_root(app: &AppHandle, session_id: &str) -> String {
    crate::app_paths::app_data_dir(app).map_or_else(
        |_| session_id.to_string(),
        |base| branch::root_of(&base, session_id),
    )
}

/// The session's store, named by a hash of its id so no id can name a path.
fn store(app: &AppHandle, session_id: &str) -> Result<PathBuf, AppError> {
    store_at(&data_dir(app)?, session_id)
}

/// The app's data folder, as the review's commands name it.
fn data_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    crate::app_paths::app_data_dir(app)
        .map_err(|error| AppError::new("code_review_failed", error.to_string()))
}

/// [`store`] on a data folder given: the folder is the one thing the app's
/// handle brings, so a test can run what follows it (X2, final, B-f).
fn store_at(base: &std::path::Path, session_id: &str) -> Result<PathBuf, AppError> {
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return Err(AppError::new(
            "code_review_invalid",
            "Code mode needs a chat.",
        ));
    }
    Ok(store_in(base, session_id))
}

/// A chat's Code mode record on a run, written as the app writes it
/// (tests of other modules: lot C4.1b, fourth pass).
#[cfg(test)]
pub(crate) fn write_timeline_record_for_tests(
    data_dir: &std::path::Path,
    session_id: &str,
    run_id: &str,
    folder: &std::path::Path,
) {
    let review = timeline_review::Review {
        version: timeline_review::VERSION,
        folder: folder.to_path_buf(),
        started_at: "2026-11-16T00:00:00Z".into(),
        session_id: session_id.into(),
        run_id: run_id.into(),
        base_tree: String::new(),
        in_repository: false,
    };
    if let Err(error) = timeline_review::save(&store_raw(data_dir, session_id), &review) {
        panic!("the record was not written: {error:?}");
    }
}

/// A chat's store. A fork of a chat in Code mode has none of its own: it is
/// the store of the chat it forks, while that chat is in Code mode on the run
/// the fork was made in (`branch`, ADR-0153 addendum).
fn store_in(base: &std::path::Path, session_id: &str) -> PathBuf {
    store_raw(base, &branch::root_of(base, session_id))
}

/// The store named by this very chat, whatever it forks.
fn store_raw(base: &std::path::Path, session_id: &str) -> PathBuf {
    let hash = tree::sha(session_id.as_bytes());
    base.join("code-review").join(&hash[..32])
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::new("code_review_failed", error.to_string()))?
}

/// The folder still passes the working-folder gate (it may have been moved,
/// or replaced by a link, since the mode started).
fn revalidate(app: &AppHandle, folder: &std::path::Path) -> Result<(), AppError> {
    let validated =
        crate::hermes_working_dir::validate_working_dir(app, &folder.to_string_lossy())?;
    if validated.path != folder {
        return Err(AppError::new(
            "code_review_folder_moved",
            "The working folder has moved since Code mode started. Turn Code mode off and on again.",
        ));
    }
    Ok(())
}

/// The mode a run starts in, from a closed list: Build when none is named,
/// Plan when asked. Auto and any other word are refused, never read as
/// Build.
pub(crate) fn start_mode(
    asked: Option<&str>,
) -> Result<crate::code::surface::modes::Mode, AppError> {
    use crate::code::surface::modes::Mode;
    match asked {
        None | Some("build") => Ok(Mode::Build),
        Some("plan") => Ok(Mode::Plan),
        Some(_) => Err(AppError::new(
            "code_mode_unknown",
            "A code run starts in Plan or Build.",
        )),
    }
}

/// What starting Code mode does on a chat that already has a record (ADR-0153
/// addendum). A fork shares its source's run, so the only way a fork can
/// start is on that run's own folder: it never stops, replaces or moves the
/// run, which the source chat alone changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartOnRecord {
    /// The same folder: the run goes on as it is.
    Keep,
    /// Another folder, asked from a fork: refused.
    RefuseFork,
    /// Another folder, asked from the chat itself: its run is replaced.
    Replace,
}

pub(crate) fn start_on_record(
    recorded_folder: &std::path::Path,
    asked_folder: &std::path::Path,
    asked_from_a_fork: bool,
) -> StartOnRecord {
    if recorded_folder == asked_folder {
        StartOnRecord::Keep
    } else if asked_from_a_fork {
        StartOnRecord::RefuseFork
    } else {
        StartOnRecord::Replace
    }
}

pub(crate) fn fork_folder_refusal() -> AppError {
    AppError::new(
        "code_branch_folder",
        "This branch works on its source chat's folder. Change the folder from that chat.",
    )
}

#[tauri::command]
pub async fn code_review_start(
    app: AppHandle,
    request: CodeReviewRequest,
) -> Result<CodeReviewStatus, AppError> {
    let store = store(&app, &request.session_id)?;
    let mode = start_mode(request.mode.as_deref())?;
    let folder = request.folder.unwrap_or_default();
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &folder)?;
    // A fork of a chat in Code mode is on its source's run: the same folder
    // keeps it, another is the source's to change (ADR-0153 addendum).
    let session_id = fork_root(&app, request.session_id.trim());
    let existing = {
        let store = store.clone();
        blocking(move || load_record(&store)).await?
    };
    if let Some(record) = existing {
        match start_on_record(
            folder_of(&record),
            &validated.path,
            session_id != request.session_id.trim(),
        ) {
            // Starting again on the same folder keeps the review as it is.
            StartOnRecord::Keep => {
                if let Record::Timeline(review) = &record {
                    follow(&app, review).await;
                }
                return Ok(status_of(&record));
            }
            StartOnRecord::RefuseFork => return Err(fork_folder_refusal()),
            StartOnRecord::Replace => stop_record(&app, &store, &session_id, record).await?,
        }
    }
    let (run, base) =
        crate::code::commands::start_app_run(&app, &session_id, &validated.path, mode).await?;
    let timeline = run.store().clone();
    let run_id = run.run_id.clone();
    let review =
        blocking(move || timeline_review::begin(&store, &timeline, &session_id, &run_id, &base))
            .await?;
    Ok(status_of(&Record::Timeline(review)))
}

async fn stop_record(
    app: &AppHandle,
    store: &std::path::Path,
    session_id: &str,
    record: Record,
) -> Result<(), AppError> {
    let store = store.to_path_buf();
    match record {
        Record::Legacy(_) => blocking(move || review::stop(&store)).await,
        Record::Timeline(review) => {
            // Second pass, D8: while Code mode stops, the chat's own runtime
            // is not started again, and its messages are refused, until the
            // conversation is back in the shared home and the record gone.
            let _stopping = crate::hermes_bridge::code_runtime::stopping(session_id);
            crate::code::commands::stop_app_run(app, session_id, Some(&review.run_id)).await;
            let timeline = timeline_store(app, &review.folder).await.ok();
            blocking(move || timeline_review::stop(&store, timeline.as_ref(), &review)).await
        }
    }
}

#[tauri::command]
pub async fn code_review_status(
    app: AppHandle,
    request: CodeReviewRequest,
) -> Result<CodeReviewStatus, AppError> {
    let base = data_dir(&app)?;
    let loaded = load_status(&base, &request.session_id).await?;
    if let (true, Some(Record::Timeline(review))) = (request.follow, &loaded.record) {
        follow(&app, review).await;
    }
    Ok(loaded.status)
}

/// What both commands that report a status read before anything else: the
/// chat's store, its record, and the status told from them.
struct Loaded {
    store: PathBuf,
    record: Option<Record>,
    status: CodeReviewStatus,
}

/// The store, the record and the status of a chat, on the app's data folder
/// GIVEN. It is the one place the two commands that report a status do it,
/// and a test runs it on a folder of its own (X2, final, B-f): the status is
/// told from the record that was read, for the chat that was asked.
async fn load_status(base: &std::path::Path, session_id: &str) -> Result<Loaded, AppError> {
    let store = store_at(base, session_id)?;
    let record = {
        let store = store.clone();
        blocking(move || load_record(&store)).await?
    };
    let status = told_fork_in(
        base,
        session_id,
        record.as_ref().map_or(INACTIVE, status_of),
    );
    Ok(Loaded {
        store,
        record,
        status,
    })
}

/// `status`, told whether the chat asked is a fork of the one whose Code
/// mode is on: a fork only when Code mode is on for it, and the folder says
/// the chat is one. Pure, so the status's `from_fork` is held by tests
/// (X2, pass 5, M-c).
pub(crate) fn told_fork_in(
    data_dir: &std::path::Path,
    session_id: &str,
    mut status: CodeReviewStatus,
) -> CodeReviewStatus {
    status.from_fork = status.active && from_fork_in(data_dir, session_id);
    status
}

/// [`is_fork`] on the app's data folder.
pub(crate) fn from_fork_in(data_dir: &std::path::Path, session_id: &str) -> bool {
    let asked = session_id.trim();
    branch::root_of(data_dir, asked) != asked
}

#[tauri::command]
pub async fn code_review_changes(
    app: AppHandle,
    request: CodeReviewRequest,
) -> Result<CodeReviewChanges, AppError> {
    let base = data_dir(&app)?;
    let Loaded {
        store,
        record: loaded,
        status,
    } = load_status(&base, &request.session_id).await?;
    let Some(record) = loaded else {
        return Ok(CodeReviewChanges {
            status: INACTIVE,
            changes: Vec::new(),
            truncated: false,
            attributes_changed: false,
            left_out: Vec::new(),
            global_config_unread: false,
            nested_repositories: Vec::new(),
            appeared_repositories: Vec::new(),
            repositories_unchecked: false,
        });
    };
    // The timeline's review compares the folder's own bytes: no attribute
    // decides anything there.
    let (changes, truncated, attributes_changed, left_out, nested_repositories) = match record {
        Record::Legacy(review) => {
            let (changes, cut, attributes) =
                blocking(move || review::changes_and_notice(&store, &review)).await?;
            (changes, cut, attributes, Vec::new(), Vec::new())
        }
        Record::Timeline(review) => {
            let timeline = timeline_store(&app, &review.folder).await?;
            let listed = blocking(move || timeline_review::changes(&timeline, &review)).await?;
            (
                listed.changes,
                listed.cut,
                false,
                listed.left_out,
                listed.nested,
            )
        }
    };
    let global_config_unread = !blocking(|| Ok(crate::code::repo_git::global_problems()))
        .await?
        .is_empty();
    // What runs on the person's side (merge of P2 and C3.2): `.envrc`, a
    // git hook, git's own folder, at the highest risk.
    let mut changes = changes;
    if let Some(folder) = status.folder.clone() {
        let facts =
            blocking(move || Ok(crate::code::trust::git_facts(std::path::Path::new(&folder))))
                .await?;
        mark_what_runs(&mut changes, &facts);
    }
    let (appeared_repositories, repositories_unchecked) = match status.folder.clone() {
        Some(folder) => {
            if let Ok(dir) = crate::app_paths::app_data_dir(&app) {
                crate::code::surface::repos::note_data_dir(&dir);
            }
            match blocking(move || {
                Ok(crate::code::surface::repos::appeared(std::path::Path::new(
                    &folder,
                )))
            })
            .await?
            {
                Ok(found) => (found, false),
                Err(_) => (Vec::new(), true),
            }
        }
        None => (Vec::new(), false),
    };
    Ok(CodeReviewChanges {
        status,
        changes,
        truncated,
        attributes_changed,
        left_out,
        global_config_unread,
        nested_repositories,
        appeared_repositories,
        repositories_unchecked,
    })
}

/// Marks each change that is code the person's side runs
/// (`code::trust::runs_outside`).
pub(crate) fn mark_what_runs(
    changes: &mut [review::FileChange],
    facts: &crate::code::trust::inventory::GitFacts,
) {
    for change in changes {
        change.runs = crate::code::trust::runs_outside(&change.path, facts);
    }
}

/// The person keeps a repository that appeared during the run, after the
/// review told them git runs what its configuration names there. Only one
/// the check names now, and only confirmed.
#[tauri::command]
pub async fn code_review_keep_repository(
    app: AppHandle,
    request: KeepRepositoryRequest,
) -> Result<(), AppError> {
    if !request.confirmed {
        return Err(AppError::new(
            "code_review_repository_unconfirmed",
            "Confirm that you keep this repository.",
        ));
    }
    let store = store(&app, &request.session_id)?;
    let record = blocking(move || load_record(&store)).await?;
    let Some(folder) = record.as_ref().and_then(|record| status_of(record).folder) else {
        return Err(AppError::new(
            "code_review_inactive",
            "Code mode is off for this chat.",
        ));
    };
    if let Ok(dir) = crate::app_paths::app_data_dir(&app) {
        crate::code::surface::repos::note_data_dir(&dir);
    }
    blocking(move || {
        let folder = std::path::PathBuf::from(folder);
        crate::code::surface::repos::keep(&folder, &request.path, &request.identity)
    })
    .await
}

#[derive(Clone, Copy)]
enum Act {
    Keep,
    Revert,
}

async fn with_review(
    app: &AppHandle,
    request: CodeReviewRequest,
    act: Act,
) -> Result<(), AppError> {
    let store = store(app, &request.session_id)?;
    let path = request.path.unwrap_or_default();
    let loaded = {
        let store = store.clone();
        blocking(move || load_record(&store)).await?
    };
    let Some(record) = loaded else {
        return Err(AppError::new(
            "code_review_inactive",
            "Code mode is off for this chat.",
        ));
    };
    revalidate(app, folder_of(&record))?;
    match record {
        Record::Legacy(mut review) => {
            blocking(move || match act {
                Act::Keep => review::keep(&store, &mut review, &path),
                Act::Revert => review::revert(&store, &review, &path),
            })
            .await
        }
        Record::Timeline(mut review) => {
            let timeline = timeline_store(app, &review.folder).await?;
            blocking(move || match act {
                Act::Keep => timeline_review::keep(&store, &timeline, &mut review, &path),
                Act::Revert => timeline_review::revert(&timeline, &review, &path),
            })
            .await
        }
    }
}

#[tauri::command]
pub async fn code_review_keep(app: AppHandle, request: CodeReviewRequest) -> Result<(), AppError> {
    with_review(&app, request, Act::Keep).await
}

#[tauri::command]
pub async fn code_review_revert(
    app: AppHandle,
    request: CodeReviewRequest,
) -> Result<(), AppError> {
    with_review(&app, request, Act::Revert).await
}

/// Keeps or reverts one hunk of a changed file (lot C2.2): the hunk is
/// named by its position and its text as the person read it, and refused
/// when the file has changed since. Only on a review recorded on the
/// timeline; a review on copies (version 1) keeps or reverts whole files.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeReviewHunkRequest {
    pub session_id: String,
    pub path: String,
    pub hunk: hunks::HunkRef,
    pub action: hunks::HunkAction,
    /// Also stage the kept hunk in the folder's repository (lot C5.1: the
    /// review serves as staging). Only with `keep`.
    #[serde(default)]
    pub stage: bool,
}

#[tauri::command]
pub async fn code_review_hunk(
    app: AppHandle,
    request: CodeReviewHunkRequest,
) -> Result<(), AppError> {
    let store = store(&app, &request.session_id)?;
    let loaded = {
        let store = store.clone();
        blocking(move || load_record(&store)).await?
    };
    let Some(record) = loaded else {
        return Err(AppError::new(
            "code_review_inactive",
            "Code mode is off for this chat.",
        ));
    };
    revalidate(&app, folder_of(&record))?;
    let Record::Timeline(mut review) = record else {
        return Err(AppError::new(
            "code_review_hunk_unsupported",
            "This review keeps or reverts whole files. Turn Code mode off and on again to review part by part.",
        ));
    };
    let timeline = timeline_store(&app, &review.folder).await?;
    // A reverted part is a gesture the learned rules read (lot C8.5).
    let reverted = (request.action == hunks::HunkAction::Revert).then(|| {
        (
            review.folder.clone(),
            review.run_id.clone(),
            request.path.clone(),
            request.hunk.text.clone(),
        )
    });
    blocking(move || {
        hunks::act_with(
            &store,
            &timeline,
            &mut review,
            &request.path,
            &request.hunk,
            request.action,
            request.stage,
        )
    })
    .await?;
    if let Some((folder, run_id, path, part)) = reverted {
        crate::code::learned::commands::note_revert(&app, &folder, &run_id, &path, &part);
    }
    Ok(())
}

#[tauri::command]
pub async fn code_review_stop(app: AppHandle, request: CodeReviewRequest) -> Result<(), AppError> {
    let store = store(&app, &request.session_id)?;
    let loaded = {
        let store = store.clone();
        blocking(move || load_record(&store)).await?
    };
    match loaded {
        Some(record) => {
            let session_id = fork_root(&app, request.session_id.trim());
            stop_record(&app, &store, &session_id, record).await
        }
        None => blocking(move || review::stop(&store)).await,
    }
}
