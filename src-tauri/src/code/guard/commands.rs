//! The run's guards in the app (C1.6): the guard of a chat's Code mode run,
//! registered while the app follows the run, its budget (set by the person,
//! [`DEFAULT_APP_BUDGET_USD`] until then) and what it spent kept on the
//! run's row, its events sent to the window, and the full output of a call.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter as _};

use super::{output, Driver, RunGuard, DEFAULT_APP_BUDGET_USD, MAX_BUDGET_USD};
use crate::code::event::CodeEvent;
use crate::code::runs;
use crate::domain::types::AppError;

/// The event the window hears a guard on.
pub const GUARD_EVENT: &str = "subrosa://code-guard";

/// What the window hears: the chat, the run, its events since the last
/// time, and where its budget stands.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardNotice {
    pub session_id: String,
    pub run_id: String,
    pub events: Vec<CodeEvent>,
    pub status: GuardStatus,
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
    /// The operator publishes no price for the run's model.
    pub unpriced: bool,
    pub default_budget_usd: f64,
}

fn status_of(guard: &RunGuard) -> GuardStatus {
    GuardStatus {
        run_id: Some(guard.run_id.clone()),
        budget_usd: guard.budget_usd().unwrap_or(DEFAULT_APP_BUDGET_USD),
        spent_usd: super::round_usd(guard.spent_usd()),
        reached: guard.wrapping_up(),
        unpriced: guard.unpriced(),
        default_budget_usd: DEFAULT_APP_BUDGET_USD,
    }
}

/// Sends a guard's events to the window and keeps what it spent on its row.
fn listen(app: &AppHandle) {
    let app = app.clone();
    super::set_listener(move |session_id, guard| {
        let events = guard.drain();
        if events.is_empty() {
            return;
        }
        let spent = events
            .iter()
            .any(|event| matches!(event, CodeEvent::Usage { .. }));
        let notice = GuardNotice {
            session_id: session_id.to_string(),
            run_id: guard.run_id.clone(),
            events,
            status: status_of(guard),
        };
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
    let (budget, spent) = match crate::commands::repositories(app).await {
        Ok(repos) => match runs::get(&repos.pool, run_id).await {
            Ok(Some(row)) => (row.budget_usd, row.spent_usd),
            _ => (None, 0.0),
        },
        Err(_) => (None, 0.0),
    };
    let budget = budget.unwrap_or(DEFAULT_APP_BUDGET_USD);
    super::register(
        session_id,
        Arc::new(RunGuard::new(run_id, Driver::App, Some(budget), spent)),
    );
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
        unpriced: false,
        default_budget_usd: DEFAULT_APP_BUDGET_USD,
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
        let events = guard.drain();
        if !events.is_empty() {
            let _ = app.emit(
                GUARD_EVENT,
                GuardNotice {
                    session_id: request.session_id.clone(),
                    run_id: guard.run_id.clone(),
                    events,
                    status: status_of(&guard),
                },
            );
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
    request: CodeFullOutputRequest,
) -> Result<Option<output::FullOutput>, AppError> {
    if request.tool_call_id.trim().is_empty() {
        return Err(AppError::new("code_output_invalid", "Name a tool call."));
    }
    let id = request.tool_call_id;
    tokio::task::spawn_blocking(move || {
        output::read_full_output(&output::runtime_temp_dir(), &id, output::MAX_SHOWN_BYTES)
    })
    .await
    .map_err(|error| AppError::new("code_output_failed", error.to_string()))
}
