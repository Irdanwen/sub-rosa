//! The timeline in the app (ADR-0124): Code mode's run in a chat, kept live
//! in the code service while the chat is open, its steps written to the
//! database as they are recorded, and the two desktop commands that list
//! them and return the folder to one of them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::code::runs::{self, CodeRun, NewRun, Source};
use crate::code::service;
use crate::code::timeline::{self, Attribution, RewindReport, RunTimeline, Step, Store};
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

/// Writes the run's steps as they come, until the run closes.
fn persist_in_background(app: &AppHandle, run: Arc<RunTimeline>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let pool = match crate::commands::repositories(&app).await {
            Ok(repos) => repos.pool.clone(),
            Err(error) => {
                tracing::warn!(code = %error.code, "timeline steps not persisted");
                return;
            }
        };
        loop {
            for step in run.drain() {
                if let Err(error) = runs::put_step(&pool, &run.run_id, &step).await {
                    tracing::warn!(code = %error.code, "a timeline step was not saved");
                }
            }
            if run.is_closed() {
                break;
            }
            run.changed().await;
        }
    });
}

fn go_live(app: &AppHandle, session_id: &str, run: Arc<RunTimeline>) -> Arc<RunTimeline> {
    run.watch();
    service::register(session_id, run.clone());
    persist_in_background(app, run.clone());
    run
}

/// A new Code mode run in a chat: its row, its step 0 (the folder now), and
/// the service following the chat's session. Returns the run and step 0's
/// tree.
pub(crate) async fn start_app_run(
    app: &AppHandle,
    session_id: &str,
    folder: &Path,
) -> Result<(Arc<RunTimeline>, String), AppError> {
    let store = open_store(app, folder).await?;
    let pool = crate::commands::repositories(app).await?.pool.clone();
    let run_id = crate::code::cli::state::new_run_id();
    let model = crate::providers::generation_model();
    runs::create(
        &pool,
        &NewRun {
            id: &run_id,
            folder: &folder.to_string_lossy(),
            session_id: Some(session_id),
            engine: "hermes",
            mode: "build",
            model: Some(&model),
            budget_usd: None,
            source: Source::App,
        },
    )
    .await?;
    let id = run_id.clone();
    let run = Arc::new(blocking(move || RunTimeline::start(&id, store)).await?);
    let base = run
        .steps()
        .first()
        .map(|step| step.tree.clone())
        .ok_or_else(|| AppError::new("code_timeline_failed", "The run has no start."))?;
    Ok((go_live(app, session_id, run), base))
}

/// The chat's run, live again after the app restarted (or found live).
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
    let store = open_store(app, folder).await?;
    let pool = crate::commands::repositories(app).await?.pool.clone();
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
            rewound_to: None,
            cost_usd: None,
            at: chrono::Utc::now().to_rfc3339(),
        });
    }
    let id = run_id.to_string();
    let run = Arc::new(blocking(move || RunTimeline::with_steps(&id, store, steps)).await?);
    Ok(go_live(app, session_id, run))
}

/// Code mode is off: the service stops following the chat, the run is
/// marked stopped, its steps stay.
pub(crate) async fn stop_app_run(app: &AppHandle, session_id: &str, run_id: Option<&str>) {
    if let Some(run) = service::unregister(session_id) {
        let observed = run.clone();
        let _ = blocking(move || observed.observe()).await;
        run.close();
    }
    if let Some(run_id) = run_id {
        if let Ok(repos) = crate::commands::repositories(app).await {
            let _ = runs::set_status(&repos.pool, run_id, "stopped", None).await;
        }
    }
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
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeTimeline {
    pub run: Option<CodeRun>,
    pub steps: Vec<Step>,
    /// Whether the app follows the run right now.
    pub live: bool,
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
        });
    };
    let live = service::run_by_id(&run.id);
    let steps = match &live {
        Some(timeline) => timeline.steps(),
        None => {
            let pool = crate::commands::repositories(&app).await?.pool.clone();
            runs::steps(&pool, &run.id).await?
        }
    };
    Ok(CodeTimeline {
        live: live.is_some(),
        run: Some(run),
        steps,
    })
}

/// Returns the run's folder to a step (its files as that step left them,
/// except what the person changed by hand since). The return is a step too.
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
        return blocking(move || live.rewind(to)).await;
    }
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let steps = runs::steps(&pool, &run.id).await?;
    let store = open_store(&app, &validated.path).await?;
    let run_id = run.id.clone();
    let timeline =
        Arc::new(blocking(move || RunTimeline::with_steps(&run_id, store, steps)).await?);
    let rewinding = timeline.clone();
    let report = blocking(move || rewinding.rewind(to)).await?;
    for step in timeline.drain() {
        runs::put_step(&pool, &run.id, &step).await?;
    }
    Ok(report)
}
