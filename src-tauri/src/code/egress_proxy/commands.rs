//! The run's network card (lot C4.1): what the run may open, what it
//! opened, what was refused, and "Allow for this run".

use serde::Deserialize;
use tauri::AppHandle;

use super::RunNetwork;
use crate::domain::types::AppError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunNetworkRequest {
    pub session_id: String,
    /// For "Allow for this run": the host to allow.
    pub host: Option<String>,
}

/// The run a chat follows now, else its latest stored run.
async fn run_of(app: &AppHandle, session_id: &str) -> Result<Option<String>, AppError> {
    if let Some(run) = crate::code::service::run_for(session_id) {
        return Ok(Some(run.run_id.clone()));
    }
    let pool = crate::commands::repositories(app).await?.pool.clone();
    Ok(crate::code::runs::latest_for_session(&pool, session_id)
        .await?
        .map(|run| run.id))
}

/// The network of `run_id` as this process knows it: its proxy's when one
/// lives here; otherwise the run shares the network of the app's runtime,
/// jailed or not.
pub(crate) fn network_of(run_id: Option<String>) -> RunNetwork {
    if let Some(state) = run_id.as_deref().and_then(super::live) {
        return state.network();
    }
    let state = if crate::hermes_bridge::headless::sandbox_available() {
        "unfiltered"
    } else {
        "noSandbox"
    };
    RunNetwork {
        run_id,
        state,
        hosts: Vec::new(),
        opened: Vec::new(),
        refusals: Vec::new(),
    }
}

/// The chat's run's network.
#[tauri::command]
pub async fn code_run_network(
    app: AppHandle,
    request: CodeRunNetworkRequest,
) -> Result<RunNetwork, AppError> {
    Ok(network_of(run_of(&app, &request.session_id).await?))
}

/// Allows a host for the chat's run only, never beyond it.
#[tauri::command]
pub async fn code_run_allow_host(
    app: AppHandle,
    request: CodeRunNetworkRequest,
) -> Result<RunNetwork, AppError> {
    let host = request.host.unwrap_or_default();
    let run_id = run_of(&app, &request.session_id).await?;
    let Some(state) = run_id.as_deref().and_then(super::live) else {
        return Err(AppError::new(
            "code_egress_unfiltered",
            "This run has no network filter of its own, so there is nothing to allow.",
        ));
    };
    allow(&state, &host)?;
    Ok(state.network())
}

/// Adds `host` to the run's list, or says why it cannot be.
pub(crate) fn allow(state: &super::RunState, host: &str) -> Result<String, AppError> {
    let added = super::lock(&state.list).add(host);
    added.map_err(|reason| match reason {
        "wildcard" => AppError::new(
            "code_egress_wildcard",
            "Enter one exact host name: a wildcard cannot be allowed for a run.",
        ),
        "ip-literal" => AppError::new(
            "code_egress_address",
            "Enter a host name, not an address: an address cannot be allowed for a run.",
        ),
        "malformed" => AppError::new(
            "code_egress_malformed",
            "Enter a host name, such as registry.npmjs.org.",
        ),
        _ => AppError::new(
            "code_egress_reserved",
            "This name stays refused: it points at this machine or its local network.",
        ),
    })
}
