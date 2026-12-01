//! The timeline in the app (ADR-0124): Code mode's run in a chat, followed
//! live in the code service from the chat's first message in Code mode
//! until it has been idle a while (or Code mode stops), its steps written to
//! the database as they are recorded, and the desktop commands that list
//! them, return the folder to one of them and say what the timeline weighs.
//!
//! A live run holds its folder's lock (`timeline::lock`), so the code CLI
//! cannot record or rewind the same folder meanwhile, and a rewind of a run
//! no process follows takes the lock for its length.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::code::runs::{self, CodeRun, NewRun, Source};
use crate::code::service;
use crate::code::timeline::{self, Attribution, RewindReport, RunTimeline, Step, Store, StoreSize};
use crate::domain::types::AppError;

fn data_dir(app: &AppHandle) -> Result<PathBuf, AppError> {
    crate::app_paths::app_data_dir(app)
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?
}

async fn open_store(app: &AppHandle, folder: &Path) -> Result<Store, AppError> {
    let root = timeline::store_root(&data_dir(app)?);
    let folder = folder.to_path_buf();
    blocking(move || Store::open(&root, &folder)).await
}

/// How long a live run stays followed once its turn has ended and the
/// runtime says nothing more about it (no call begins or ends). Past it the
/// app lets go (watcher, task, folder lock); the chat's next message in
/// Code mode follows it again from its rows.
const IDLE_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often a followed run is looked at for that.
const IDLE_CHECK: Duration = Duration::from_secs(60);
/// How long a run waits for its folder's lock (a maintenance pass holds it
/// for the length of a `gc`).
const LOCK_PATIENCE: Duration = Duration::from_secs(15);

/// A maintenance pass over every store (`timeline::maintain`), in the
/// background: the runs this process follows are never dropped.
fn maintain_in_background(app: &AppHandle) {
    let Ok(root) = data_dir(app).map(|dir| timeline::store_root(&dir)) else {
        return;
    };
    tauri::async_runtime::spawn_blocking(move || {
        crate::code::studio::sweep_kept_at_start(&root);
        if let Err(error) = timeline::maintain(&root, &service::live_run_ids()) {
            tracing::warn!(code = %error.code, "timeline: maintenance did not finish");
        }
    });
}

/// Writes the run's steps as they come, until the run closes, or until it
/// has been idle for [`IDLE_AFTER`], when the app stops following it.
fn persist_in_background(app: &AppHandle, session_id: &str, run: Arc<RunTimeline>) {
    let app = app.clone();
    let session_id = session_id.to_string();
    tauri::async_runtime::spawn(async move {
        let pool = match crate::commands::repositories(&app).await {
            Ok(repos) => repos.pool.clone(),
            Err(error) => {
                tracing::warn!(code = %error.code, "timeline steps not persisted");
                run.close();
                service::unregister_if(&session_id, &run);
                return;
            }
        };
        // The run's decisions (the rules', the hooks') enter its provenance
        // journal through this queue while the app follows it (lot C8.2,
        // second pass, M4); `seal_on_release` settles it.
        crate::code::provenance::journal::follow(pool.clone(), run.run_id.clone()).await;
        loop {
            for step in run.drain() {
                match runs::put_step(&pool, &run.run_id, &step).await {
                    // Its write enters the provenance journal (lot C8.2).
                    Ok(()) => {
                        crate::code::provenance::journal::record_step(&pool, &run, &step).await
                    }
                    Err(error) => {
                        tracing::warn!(code = %error.code, "a timeline step was not saved")
                    }
                }
            }
            if run.is_closed() {
                seal_on_release(&app, &pool, &run.run_id).await;
                break;
            }
            // Woken by a step, or once a minute to see whether the run has
            // gone quiet: a turn ended and nothing said for IDLE_AFTER.
            let woke = tokio::time::timeout(IDLE_CHECK, run.changed()).await;
            // Read off the async runtime: it takes the run's state, which a
            // snapshot or a rewind may hold for a while.
            let quiet = woke.is_err() && {
                let asked = run.clone();
                blocking(move || Ok(asked.is_idle(IDLE_AFTER)))
                    .await
                    .unwrap_or(false)
            };
            if quiet {
                // What changed meanwhile is recorded and written before the
                // run is let go, so following it again from its rows finds
                // every step.
                let observed = run.clone();
                let _ = blocking(move || observed.observe()).await;
                for step in run.drain() {
                    match runs::put_step(&pool, &run.run_id, &step).await {
                        Ok(()) => {
                            crate::code::provenance::journal::record_step(&pool, &run, &step).await;
                        }
                        Err(error) => {
                            tracing::warn!(code = %error.code, "a timeline step was not saved");
                        }
                    }
                }
                if service::unregister_if(&session_id, &run) {
                    run.close();
                }
            }
        }
    });
}

/// The app lets go of a run: its journal is closed by a `run_end`
/// checkpoint signed by the app's key (lot C8.2, ADR-0131).
async fn seal_on_release(app: &AppHandle, pool: &sqlx_sqlite::SqlitePool, run_id: &str) {
    if let Ok(dir) = data_dir(app) {
        crate::code::provenance::seal_app_run(pool, &dir, run_id).await;
    }
}

fn go_live(
    app: &AppHandle,
    session_id: &str,
    run: Arc<RunTimeline>,
) -> Result<Arc<RunTimeline>, AppError> {
    run.hold(LOCK_PATIENCE)?;
    run.watch();
    service::register(session_id, run.clone());
    persist_in_background(app, session_id, run.clone());
    Ok(run)
}

/// A new Code mode run in a chat: its row, its step 0 (the folder now), and
/// the service following the chat's session. Returns the run and step 0's
/// tree.
pub(crate) async fn start_app_run(
    app: &AppHandle,
    session_id: &str,
    folder: &Path,
    mode: crate::code::surface::modes::Mode,
) -> Result<(Arc<RunTimeline>, String), AppError> {
    // A data folder that takes no file lock cannot follow a run's journal:
    // the run is refused before anything starts (lot C8.2, finishing, D3).
    let pool = crate::commands::repositories(app).await?.pool.clone();
    crate::code::provenance::journal::require_locks(&pool).await?;
    maintain_in_background(app);
    let store = open_store(app, folder).await?;
    // The folder's lock is taken before step 0 is snapshotted and kept by
    // the run: no other process records the folder between the two.
    let probe = store.dir().to_path_buf();
    let held = blocking(move || timeline::lock::acquire_waiting(&probe, LOCK_PATIENCE)).await?;
    // The git repositories in the folder now: any other found later
    // appeared during the run (audit P2, counter-verification).
    crate::code::surface::repos::note_data_dir(&data_dir(app)?);
    let watched = folder.to_path_buf();
    blocking(move || {
        crate::code::surface::repos::begin(&watched);
        Ok(())
    })
    .await?;
    let run_id = crate::code::cli::state::new_run_id();
    let model = crate::providers::generation_model();
    runs::create(
        &pool,
        &NewRun {
            id: &run_id,
            folder: &folder.to_string_lossy(),
            session_id: Some(session_id),
            engine: "hermes",
            mode: mode.as_str(),
            model: Some(&model),
            budget_usd: None,
            source: Source::App,
        },
    )
    .await?;
    // The service knows the mode before the run is followed: a chat started
    // in Plan is in Plan from its first call.
    crate::code::surface::modes::remember(&run_id, mode);
    let id = run_id.clone();
    let started = blocking(move || {
        let run = RunTimeline::start(&id, store)?;
        run.adopt(held);
        Ok(Arc::new(run))
    })
    .await;
    let live = match started {
        Ok(run) => {
            let app = app.clone();
            let session_id = session_id.to_string();
            blocking(move || go_live(&app, &session_id, run)).await
        }
        Err(error) => Err(error),
    };
    let run = match live {
        Ok(run) => run,
        Err(error) => {
            // No `running` row is left behind a start that did not happen.
            let _ = runs::set_status(&pool, &run_id, "failed", None).await;
            return Err(error);
        }
    };
    crate::code::guard::commands::attach(app, session_id, &run_id).await;
    let base = run
        .steps()
        .first()
        .map(|step| step.tree.clone())
        .ok_or_else(|| AppError::new("code_timeline_failed", "The run has no start."))?;
    Ok((run, base))
}

/// The row of a run followed again, and what the process learns from it: its
/// mode (lot C2.5), and, as for a run just created, its author and the
/// database its oracle questions are counted in (lot C8.6, third pass). A run
/// that is no longer running is not followed.
pub(crate) async fn followed_row(
    pool: &sqlx_sqlite::SqlitePool,
    run_id: &str,
) -> Result<runs::CodeRun, AppError> {
    match runs::get(pool, run_id).await? {
        Some(row) if row.status == "running" => {
            crate::code::surface::modes::remember(
                run_id,
                crate::code::surface::modes::Mode::parse(&row.mode),
            );
            runs::adopt(pool, run_id, row.model.as_deref());
            Ok(row)
        }
        _ => Err(AppError::new(
            "code_timeline_not_running",
            "This run is over: Code mode stopped it.",
        )),
    }
}

/// The chat's run, followed again (after a restart, or after it was let go
/// for being idle), or found followed. A run that is no longer running (Code
/// mode stopped it) is not followed.
pub(crate) async fn ensure_live(
    app: &AppHandle,
    session_id: &str,
    run_id: &str,
    folder: &Path,
    base_tree: &str,
) -> Result<Arc<RunTimeline>, AppError> {
    if let Some(run) = service::run_for(session_id).filter(|run| run.run_id == run_id) {
        return Ok(run);
    }
    let pool = crate::commands::repositories(app).await?.pool.clone();
    crate::code::provenance::journal::require_locks(&pool).await?;
    followed_row(&pool, run_id).await?;
    let store = open_store(app, folder).await?;
    crate::code::surface::repos::note_data_dir(&data_dir(app)?);
    let watched = folder.to_path_buf();
    blocking(move || {
        crate::code::surface::repos::resume(&watched);
        Ok(())
    })
    .await?;
    let mut steps = runs::steps(&pool, run_id).await?;
    if steps.is_empty() {
        steps.push(Step {
            n: 0,
            attribution: Attribution::Start,
            tool_call_id: None,
            tool_name: None,
            args_digest: None,
            strategy: None,
            tree: base_tree.to_string(),
            before_tree: None,
            files: Vec::new(),
            uncertain: Vec::new(),
            rewound_to: None,
            cost_usd: None,
            at: chrono::Utc::now().to_rfc3339(),
        });
    }
    let id = run_id.to_string();
    let run = Arc::new(blocking(move || RunTimeline::with_steps(&id, store, steps)).await?);
    crate::code::guard::commands::attach(app, session_id, run_id).await;
    let app = app.clone();
    let session_id = session_id.to_string();
    blocking(move || go_live(&app, &session_id, run)).await
}

/// Code mode is off: the service stops following the chat, the run is
/// marked stopped, its steps stay.
pub(crate) async fn stop_app_run(app: &AppHandle, session_id: &str, run_id: Option<&str>) {
    crate::code::guard::commands::detach(session_id);
    // Its runtime of its own (lot C4.1b), through the reaper, its run's
    // proxy closed after it, its conversation given back to the shared home
    // and its own home removed (second pass, D2).
    crate::hermes_bridge::code_runtime::finish(app, session_id, run_id).await;
    if let Some(run) = service::unregister(session_id) {
        let observed = run.clone();
        let _ = blocking(move || {
            observed.close_orphans()?;
            service::forget_run_spawn(&observed.run_id);
            observed.observe()
        })
        .await;
        run.close();
    }
    if let Some(run_id) = run_id {
        if let Ok(repos) = crate::commands::repositories(app).await {
            let _ = runs::set_status(&repos.pool, run_id, "stopped", None).await;
        }
    }
    maintain_in_background(app);
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeTimelineRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub step: Option<u32>,
    /// Also undo what a background process changed, and what a call may not
    /// have changed: asked only after the person confirmed it.
    #[serde(default)]
    pub include_uncertain: bool,
    /// The id of a version a rewind kept aside (`code_timeline_restore_kept`).
    #[serde(default)]
    pub kept: Option<String>,
    /// The `.git` to remove (`code_timeline_discard_git`), relative to the
    /// run's folder.
    #[serde(default)]
    pub path: Option<String>,
    /// The id of a record of `discard-git` that cannot be read, to set
    /// aside (`code_timeline_set_aside_discard`).
    #[serde(default)]
    pub discard: Option<String>,
    /// The person's second confirmation for a `.git` that may predate the
    /// run (`code_timeline_discard_git`).
    #[serde(default)]
    pub unknown_origin: bool,
    /// Keep what a call changed in a nested repository whose branch or
    /// commit moved during that call (`code_timeline_restore`).
    #[serde(default)]
    pub keep_moved_repos: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeTimeline {
    pub run: Option<CodeRun>,
    pub steps: Vec<Step>,
    /// Whether the app follows the run right now.
    pub live: bool,
    /// While it is followed: why its steps are uncertain, by step number,
    /// and what its last snapshot could not record (kept in memory only).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub reasons: std::collections::BTreeMap<u32, Vec<crate::code::timeline::Uncertainty>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<crate::code::timeline::LeftOut>,
    /// How many more calls each empty, partial step stands for.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub repeats: std::collections::BTreeMap<u32, u32>,
}

async fn find_run(
    app: &AppHandle,
    request: &CodeTimelineRequest,
) -> Result<Option<CodeRun>, AppError> {
    let pool = crate::commands::repositories(app).await?.pool.clone();
    if let Some(run_id) = request.run_id.as_deref().filter(|id| !id.is_empty()) {
        return runs::get(&pool, run_id).await;
    }
    match request.session_id.as_deref().filter(|id| !id.is_empty()) {
        Some(session_id) => runs::latest_for_session(&pool, session_id).await,
        None => Err(AppError::new(
            "code_timeline_invalid",
            "Name a chat or a run.",
        )),
    }
}

/// The run's steps, live ones included.
#[tauri::command]
pub async fn code_timeline_list(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<CodeTimeline, AppError> {
    let Some(run) = find_run(&app, &request).await? else {
        return Ok(CodeTimeline {
            run: None,
            steps: Vec::new(),
            live: false,
            reasons: std::collections::BTreeMap::new(),
            left_out: Vec::new(),
            repeats: std::collections::BTreeMap::new(),
        });
    };
    let live = service::run_by_id(&run.id);
    // Read off the async runtime: the run's published view is never held
    // while git runs, but it is a lock all the same.
    let read = match live {
        Some(timeline) => Some(
            blocking(move || {
                Ok((
                    timeline.steps(),
                    timeline.reasons(),
                    timeline.left_out(),
                    timeline.repeats(),
                ))
            })
            .await?,
        ),
        None => None,
    };
    let Some((steps, reasons, left_out, repeats)) = read else {
        let pool = crate::commands::repositories(&app).await?.pool.clone();
        let steps = runs::steps(&pool, &run.id).await?;
        return Ok(CodeTimeline {
            live: false,
            reasons: std::collections::BTreeMap::new(),
            left_out: Vec::new(),
            repeats: std::collections::BTreeMap::new(),
            run: Some(run),
            steps,
        });
    };
    Ok(CodeTimeline {
        live: true,
        reasons,
        left_out,
        repeats,
        run: Some(run),
        steps,
    })
}

/// Puts back a version a rewind kept aside in the store (it found it where
/// it wrote, and nothing else held it) at its name, by the rewind's way:
/// what stands there is kept aside first. Desktop only; its surface comes
/// with the timeline panel (lot C2.3).
#[tauri::command]
pub async fn code_timeline_restore_kept(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<serde_json::Value, AppError> {
    let Some(id) = request.kept.clone().filter(|id| !id.is_empty()) else {
        return Err(AppError::new(
            "code_timeline_invalid",
            "Name the kept version to put back.",
        ));
    };
    let Some(run) = find_run(&app, &request).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &run.folder)?;
    // Followed live: under the run's state and its refusals (a call open).
    if let Some(live) = service::run_by_id(&run.id) {
        let (name, saved) = blocking(move || live.restore_kept(&id)).await?;
        return Ok(serde_json::json!({ "restored": name, "keptFromName": saved }));
    }
    let run_id = run.id.clone();
    let store = open_store(&app, &validated.path).await?.for_run(&run_id);
    let (name, saved) = blocking(move || {
        // Followed by this process: its lock is held already. By another:
        // refused once the patience runs out, never written behind it.
        let held = if timeline::lock::held_here(store.dir()) {
            None
        } else {
            Some(timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?)
        };
        let restored = store.restore_kept(&id);
        drop(held);
        restored
    })
    .await?;
    Ok(serde_json::json!({ "restored": name, "keptFromName": saved }))
}

/// Sets aside the records of stopped rewinds of the run's folder that
/// cannot be read, once the person kept or deleted what they set aside: the
/// folder's rewind works again, and those files are recorded as ordinary
/// files at the next snapshot. Desktop only; its surface comes with the
/// timeline panel (lot C2.3), like `code_timeline_restore_kept`.
#[tauri::command]
pub async fn code_timeline_set_aside_journal(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<serde_json::Value, AppError> {
    let Some(run) = find_run(&app, &request).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &run.folder)?;
    let moved = if let Some(live) = service::run_by_id(&run.id) {
        blocking(move || live.set_aside_journals()).await?
    } else {
        let store = open_store(&app, &validated.path).await?;
        blocking(move || {
            let held = if timeline::lock::held_here(store.dir()) {
                None
            } else {
                Some(timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?)
            };
            let moved = timeline::set_aside_journals(&store);
            drop(held);
            moved
        })
        .await?
    };
    Ok(serde_json::json!({
        "setAside": moved
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
    }))
}

/// Sets aside a record of `discard-git` that cannot be read (the id a step
/// names): the quarantine it covered is an ordinary folder at the next
/// snapshot, named once, and the folder's rewind takes away and puts back
/// again. Desktop only; its surface comes with the timeline panel (lot
/// C2.3), like `code_timeline_set_aside_journal`.
#[tauri::command]
pub async fn code_timeline_set_aside_discard(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<serde_json::Value, AppError> {
    let Some(id) = request.discard.clone() else {
        return Err(AppError::new(
            "code_timeline_discard_not_unreadable",
            "Name the record to set aside.",
        ));
    };
    let Some(run) = find_run(&app, &request).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &run.folder)?;
    let moved = if let Some(live) = service::run_by_id(&run.id) {
        blocking(move || live.set_aside_discard(&id)).await?
    } else {
        let store = open_store(&app, &validated.path).await?;
        blocking(move || {
            let held = if timeline::lock::held_here(store.dir()) {
                None
            } else {
                Some(timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?)
            };
            let moved = store.set_aside_discard(&id);
            drop(held);
            moved
        })
        .await?
    };
    Ok(serde_json::json!({
        "setAside": moved
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
    }))
}

/// Confirms that the repository at `.git` in the run's folder now, and each
/// nested repository's, are the person's (after one was moved, replaced,
/// or never verified): their identities are kept for the folder, and its
/// rewind works again. Desktop only; its surface comes with the timeline
/// panel (lot C2.3).
#[tauri::command]
pub async fn code_timeline_confirm_git(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<serde_json::Value, AppError> {
    let Some(run) = find_run(&app, &request).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &run.folder)?;
    let known = if let Some(live) = service::run_by_id(&run.id) {
        blocking(move || live.confirm_git()).await?
    } else {
        let store = open_store(&app, &validated.path).await?;
        blocking(move || {
            let held = if timeline::lock::held_here(store.dir()) {
                None
            } else {
                Some(timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?)
            };
            let known = store.confirm_git();
            drop(held);
            known
        })
        .await?
    };
    Ok(serde_json::json!({
        "confirmed": known.top.is_some(),
        "nested": known.nested.keys().collect::<Vec<_>>(),
    }))
}

/// Removes a `.git` that appeared during the work and is not the person's
/// (a rewind never removes one): archived with the run first, then taken
/// away. Refused for a repository of theirs. Asked only after the person
/// confirmed it. Desktop only; its surface comes with the timeline panel
/// (lot C2.3).
#[tauri::command]
pub async fn code_timeline_discard_git(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<serde_json::Value, AppError> {
    let Some(path) = request.path.clone() else {
        return Err(AppError::new(
            "code_timeline_not_a_git",
            "Name the .git folder to remove.",
        ));
    };
    let Some(run) = find_run(&app, &request).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &run.folder)?;
    let unknown_origin = request.unknown_origin;
    let discarded = if let Some(live) = service::run_by_id(&run.id) {
        blocking(move || live.discard_git(&path, unknown_origin)).await?
    } else {
        let store = open_store(&app, &validated.path).await?.for_run(&run.id);
        let run_id = run.id.clone();
        blocking(move || {
            let held = if timeline::lock::held_here(store.dir()) {
                None
            } else {
                Some(timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?)
            };
            let discarded = timeline::discard_git(&store, &run_id, &path, unknown_origin);
            drop(held);
            discarded
        })
        .await?
    };
    Ok(serde_json::json!({
        "discarded": discarded.path,
        "archive": discarded.archive,
        "whole": discarded.whole,
        "kept": discarded.kept,
        "elsewhere": discarded.elsewhere,
        "leftAt": discarded.left_at,
    }))
}

/// Returns the run's folder to a step (its files as that step left them,
/// except what the person changed by hand since, and, unless asked, what a
/// background process or an uncertain call changed). The return is a step
/// too. Refused while another process follows the folder.
#[tauri::command]
pub async fn code_timeline_restore(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<RewindReport, AppError> {
    let Some(to) = request.step else {
        return Err(AppError::new(
            "code_timeline_invalid",
            "Name the step to go back to.",
        ));
    };
    let Some(run) = find_run(&app, &request).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    // The folder still passes the working-folder gate.
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &run.folder)?;
    if let Some(live) = service::run_by_id(&run.id) {
        if validated.path != live.folder() {
            return Err(AppError::new(
                "code_timeline_folder_moved",
                "The working folder has moved since this run started.",
            ));
        }
        let include = request.include_uncertain;
        let keep_moved = request.keep_moved_repos;
        return blocking(move || live.rewind_with(to, include, keep_moved)).await;
    }
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let store = open_store(&app, &validated.path).await?;
    // No process of the app follows the run: another may (the code CLI),
    // and then the folder is its to change.
    let lock_dir = store.dir().to_path_buf();
    let lock = blocking(move || timeline::lock::acquire_waiting(&lock_dir, LOCK_PATIENCE)).await?;
    let steps = runs::steps(&pool, &run.id).await?;
    let run_id = run.id.clone();
    let timeline =
        Arc::new(blocking(move || RunTimeline::with_steps(&run_id, store, steps)).await?);
    let rewinding = timeline.clone();
    let include = request.include_uncertain;
    let keep_moved = request.keep_moved_repos;
    let report = blocking(move || rewinding.rewind_with(to, include, keep_moved)).await?;
    for step in timeline.drain() {
        runs::put_step(&pool, &run.id, &step).await?;
        crate::code::provenance::journal::record_step(&pool, &timeline, &step).await;
    }
    drop(lock);
    Ok(report)
}

/// The chat's turn ended or was interrupted (the gateway said so to the
/// window): every call of its session still open ends now, whether or not
/// the runtime's own end-of-turn report arrived (it is not sent for an
/// interrupted turn, nor for one with no answer).
#[tauri::command]
pub async fn code_timeline_turn_ended(
    app: AppHandle,
    request: CodeTimelineRequest,
) -> Result<(), AppError> {
    let Some(session_id) = request.session_id.filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    let Some(run) = service::run_for(&session_id) else {
        return Ok(());
    };
    let run_id = run.run_id.clone();
    blocking(move || run.end_turn(&session_id, true)).await?;
    // Its recording's next request opens the next turn (lot C8.8).
    crate::code::bundle::record::turn_ended(&run_id);
    // The run's mirror leaves now with what the interval held back (lot
    // C6.1): the phone sees the turn's last steps without waiting for a
    // change that may never come.
    if let Ok(repos) = crate::commands::repositories(&app).await {
        if let Err(error) = crate::code::mirror::flush(&repos.pool, &run_id).await {
            tracing::warn!(code = %error.code, "a run mirror was not written at a turn's end");
        }
    }
    Ok(())
}

/// What the timeline's stores weigh together, and the ceiling past which
/// the oldest runs' steps go (for Settings).
#[tauri::command]
pub async fn code_timeline_store_size(app: AppHandle) -> Result<StoreSize, AppError> {
    let root = timeline::store_root(&data_dir(&app)?);
    blocking(move || Ok(timeline::store_size(&root))).await
}
