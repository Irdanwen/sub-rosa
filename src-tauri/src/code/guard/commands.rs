//! The run's guards in the app (C1.6): the guard of a chat's Code mode run,
//! registered while the app follows the run, its budget (set by the person,
//! [`DEFAULT_APP_BUDGET_USD`] until then) and what it spent kept on the
//! run's row, its events sent to the window, and the full output of a call.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter as _};

use super::{output, Driver, Metering, RunGuard, DEFAULT_APP_BUDGET_USD, MAX_BUDGET_USD};
use crate::code::event::CodeEvent;
use crate::code::runs;
use crate::domain::types::AppError;

/// The event the window hears a guard on.
pub const GUARD_EVENT: &str = "subrosa://code-guard";

/// What the window hears: the chat, the run, its events since the last
/// time, and where its budget stands (its recent news included, for the
/// cards). The window acts on nothing: steering and stopping the turn are
/// the app's, here.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardNotice {
    pub session_id: String,
    pub run_id: String,
    pub events: Vec<CodeEvent>,
    pub status: GuardStatus,
}

/// What a guard has to say now, if anything, and what the turn needs:
/// stopping (the agent went on after it was refused), steering (the
/// budget was just reached).
pub(crate) struct Notice {
    pub notice: GuardNotice,
    pub stop: bool,
    pub steer: Option<String>,
}

pub(crate) fn notice_of(session_id: &str, guard: &RunGuard) -> Option<Notice> {
    let mut events = guard.drain();
    let stop = guard.take_stop();
    if stop {
        events.extend(guard.stop_drops_a_message());
    }
    if events.is_empty() && !stop {
        return None;
    }
    let steer = events
        .iter()
        .any(|event| matches!(event, CodeEvent::BudgetReached { .. }))
        .then(|| super::WRAP_UP_STEER.to_string());
    Some(Notice {
        notice: GuardNotice {
            session_id: session_id.to_string(),
            run_id: guard.run_id.clone(),
            events,
            status: status_of(guard),
        },
        stop,
        steer,
    })
}

/// One of the guard's recent news, numbered so a window can dismiss it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentEvent {
    pub id: u64,
    pub event: CodeEvent,
}

/// Where a chat's run stands against its guards.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardStatus {
    pub run_id: Option<String>,
    pub budget_usd: f64,
    pub spent_usd: f64,
    /// The budget is reached: the agent may call no tool.
    pub reached: bool,
    /// How the spending is known: measured, estimated, or not at all.
    pub metering: Metering,
    pub default_budget_usd: f64,
    /// The guard's recent news the window shows as cards, kept while the
    /// chat is not on screen.
    pub recent: Vec<RecentEvent>,
}

fn status_of(guard: &RunGuard) -> GuardStatus {
    GuardStatus {
        run_id: Some(guard.run_id.clone()),
        budget_usd: guard.budget_usd().unwrap_or(DEFAULT_APP_BUDGET_USD),
        spent_usd: super::round_usd(guard.spent_usd()),
        reached: guard.wrapping_up(),
        metering: guard.metering(),
        default_budget_usd: DEFAULT_APP_BUDGET_USD,
        recent: guard
            .recent()
            .into_iter()
            .map(|(id, event)| RecentEvent { id, event })
            .collect(),
    }
}

/// Sends a guard's events to the window and keeps what it spent on its row.
fn listen(app: &AppHandle) {
    let app = app.clone();
    super::set_listener(move |session_id, guard| {
        let Some(Notice {
            notice,
            stop,
            steer,
        }) = notice_of(session_id, guard)
        else {
            return;
        };
        // Whether or not the chat is on screen.
        super::act::act(&app, guard.session_candidates(session_id), steer, stop);
        let spent = notice
            .events
            .iter()
            .any(|event| matches!(event, CodeEvent::Usage { .. }));
        let _ = app.emit(GUARD_EVENT, notice);
        if spent {
            let app = app.clone();
            let run_id = guard.run_id.clone();
            let spent_usd = super::round_usd(guard.spent_usd());
            tauri::async_runtime::spawn(async move {
                if let Ok(repos) = crate::commands::repositories(&app).await {
                    if let Err(error) = runs::set_spent(&repos.pool, &run_id, spent_usd).await {
                        tracing::warn!(code = %error.code, "a run's spending was not saved");
                    }
                }
            });
        }
    });
}

/// Guards the chat's run while the app follows it: its budget and what it
/// spent come from its row.
pub(crate) async fn attach(app: &AppHandle, session_id: &str, run_id: &str) {
    listen(app);
    if super::guard_for(session_id).is_some_and(|guard| guard.run_id == run_id) {
        return;
    }
    let row = match crate::commands::repositories(app).await {
        Ok(repos) => runs::get(&repos.pool, run_id).await.ok().flatten(),
        Err(_) => None,
    };
    register_from_row(session_id, run_id, row.as_ref());
}

/// What `attach` registers, from the row it read: the guard of that row (its
/// budget and what it spent), under the chat's session.
pub(crate) fn register_from_row(session_id: &str, run_id: &str, row: Option<&runs::CodeRun>) {
    super::register(session_id, guard_of_row(run_id, row));
}

/// The guard of an app run from its row. An app run is created with no
/// budget of its own (`start_app_run`), and is guarded at the default one
/// until the person sets another: so it always has a ceiling, and the oracle
/// counts against it (lot C8.6, third pass).
pub(crate) fn guard_of_row(run_id: &str, row: Option<&runs::CodeRun>) -> Arc<RunGuard> {
    let (budget, spent) = row.map_or((None, 0.0), |row| (row.budget_usd, row.spent_usd));
    let budget = budget.unwrap_or(DEFAULT_APP_BUDGET_USD);
    Arc::new(RunGuard::new(run_id, Driver::App, Some(budget), spent))
}

/// Code mode is off for the chat: its run has no guard any more.
pub(crate) fn detach(session_id: &str) {
    super::unregister(session_id);
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunGuardRequest {
    pub session_id: String,
    #[serde(default)]
    pub budget_usd: Option<f64>,
}

async fn stored_status(app: &AppHandle, session_id: &str) -> Result<GuardStatus, AppError> {
    let pool = crate::commands::repositories(app).await?.pool.clone();
    let run = runs::latest_for_session(&pool, session_id).await?;
    Ok(GuardStatus {
        run_id: run.as_ref().map(|run| run.id.clone()),
        budget_usd: run
            .as_ref()
            .and_then(|run| run.budget_usd)
            .unwrap_or(DEFAULT_APP_BUDGET_USD),
        spent_usd: run.as_ref().map_or(0.0, |run| run.spent_usd),
        reached: run
            .as_ref()
            .is_some_and(|run| run.spent_usd >= run.budget_usd.unwrap_or(DEFAULT_APP_BUDGET_USD)),
        metering: Metering::Measured,
        default_budget_usd: DEFAULT_APP_BUDGET_USD,
        recent: Vec::new(),
    })
}

/// Where the chat's run stands against its guards.
#[tauri::command]
pub async fn code_run_guard(
    app: AppHandle,
    request: CodeRunGuardRequest,
) -> Result<GuardStatus, AppError> {
    match super::guard_for(&request.session_id) {
        Some(guard) => Ok(status_of(&guard)),
        None => stored_status(&app, &request.session_id).await,
    }
}

/// Sets the chat's run budget. A run under its new budget may call tools
/// again.
#[tauri::command]
pub async fn code_run_set_budget(
    app: AppHandle,
    request: CodeRunGuardRequest,
) -> Result<GuardStatus, AppError> {
    let budget = request
        .budget_usd
        .filter(|budget| budget.is_finite() && *budget > 0.0 && *budget <= MAX_BUDGET_USD)
        .ok_or_else(|| {
            AppError::new(
                "code_budget_invalid",
                "Enter a budget above $0 and at most $100.",
            )
        })?;
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let Some(run) = runs::latest_for_session(&pool, &request.session_id).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    runs::set_budget(&pool, &run.id, budget).await?;
    if let Some(guard) = super::guard_for(&request.session_id).filter(|g| g.run_id == run.id) {
        guard.set_budget(budget);
        // What changed (a budget reached at once) is said to the window.
        if let Some(Notice {
            notice,
            stop,
            steer,
        }) = notice_of(&request.session_id, &guard)
        {
            super::act::act(
                &app,
                guard.session_candidates(&request.session_id),
                steer,
                stop,
            );
            let _ = app.emit(GUARD_EVENT, notice);
        }
        return Ok(status_of(&guard));
    }
    stored_status(&app, &request.session_id).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeFullOutputRequest {
    pub tool_call_id: String,
}

/// The whole output the runtime kept for a call, at most 1 MB of it; `None`
/// when it kept none (or it was cleaned away since).
#[tauri::command]
pub async fn code_full_output(
    app: AppHandle,
    request: CodeFullOutputRequest,
) -> Result<Option<output::FullOutput>, AppError> {
    if request.tool_call_id.trim().is_empty() {
        return Err(AppError::new("code_output_invalid", "Name a tool call."));
    }
    let id = request.tool_call_id;
    let home = crate::hermes_bridge::resolve_june_hermes_home(&app)?;
    tokio::task::spawn_blocking(move || {
        let dir = output::runtime_temp_dir(&home);
        output::read_full_output(&dir, &id, output::MAX_SHOWN_BYTES)
    })
    .await
    .map_err(|error| AppError::new("code_output_failed", error.to_string()))
}
