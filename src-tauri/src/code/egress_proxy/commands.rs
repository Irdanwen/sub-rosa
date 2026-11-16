//! The run's network card (lot C4.1): what the run may open, what it
//! opened, what was refused, and "Allow for this run".
//!
//! Its state is read from what is true of the session, never from what the
//! machine could do (ADR-0127 addendum, D9): a run with a proxy of its own
//! in this process is `filtered`; a session the app runs in its sandboxed
//! runtime, on a machine that jails, is `unfiltered` (the jail bounds what
//! it writes, not where it connects); anything else, the unrestricted
//! runtime and a session whose home is not known included, is `noSandbox`.

use serde::Deserialize;
use tauri::AppHandle;

use super::RunNetwork;
use crate::domain::types::AppError;
use crate::hermes_bridge::session_owner::{self, Owner};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunNetworkRequest {
    pub session_id: String,
    /// For "Allow for this run": the run the card shows, and the host.
    pub run_id: Option<String>,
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

/// The runtime the session runs in, as the app recorded it: the sandboxed
/// one only when the record says so (an unknown session is the shared
/// home's, `session_owner::owner_of`).
async fn jailed_session(app: &AppHandle, session_id: &str) -> bool {
    let Ok(data_dir) = crate::app_paths::app_data_dir(app) else {
        return false;
    };
    if session_owner::valid_session_id(session_id).is_err() {
        return false;
    }
    let shared_home = data_dir.join(Owner::Shared.dir_name());
    session_owner::owner_of(&shared_home, session_id).await == Owner::Sandboxed
}

/// The network of `run_id`: its proxy's when one lives here; otherwise the
/// session's runtime decides, `jailed` saying it runs in the sandboxed one.
pub(crate) fn network_of(run_id: Option<String>, jailed: bool) -> RunNetwork {
    if let Some(state) = run_id.as_deref().and_then(super::live) {
        return state.network();
    }
    // Lot C4.1b, second pass (audit D4): a chat in Code mode in the
    // sandboxed home runs in its own runtime or not at all, so its run's
    // network is filtered whenever anything runs, even before its proxy
    // opens; the shared runtime, unfiltered, is never its way out.
    let state = if jailed && crate::hermes_bridge::headless::sandbox_available() {
        if run_id.is_some() {
            "filtered"
        } else {
            "unfiltered"
        }
    } else {
        "noSandbox"
    };
    RunNetwork {
        run_id,
        state,
        hosts: Vec::new(),
        opened: Vec::new(),
        refusals: Vec::new(),
        ledger_unavailable: false,
        lost: 0,
    }
}

/// The chat's run's network.
#[tauri::command]
pub async fn code_run_network(
    app: AppHandle,
    request: CodeRunNetworkRequest,
) -> Result<RunNetwork, AppError> {
    let run_id = run_of(&app, &request.session_id).await?;
    let jailed = jailed_session(&app, &request.session_id).await;
    Ok(network_of(run_id, jailed))
}

/// Allows a host for the run the card shows, only while it is still the
/// chat's run, never beyond it.
#[tauri::command]
pub async fn code_run_allow_host(
    app: AppHandle,
    request: CodeRunNetworkRequest,
) -> Result<RunNetwork, AppError> {
    let host = request.host.unwrap_or_default();
    let current = run_of(&app, &request.session_id).await?;
    if request.run_id.is_none() || request.run_id != current {
        return Err(AppError::new(
            "code_egress_other_run",
            "This card shows a run that is no longer the chat's run, so nothing was allowed.",
        ));
    }
    let Some(state) = current.as_deref().and_then(super::live) else {
        let jailed = jailed_session(&app, &request.session_id).await;
        if jailed && crate::hermes_bridge::headless::sandbox_available() {
            return Err(AppError::new(
                "code_egress_not_started",
                "This run's network filter opens with its next message. Send a message in Code mode, then allow the host.",
            ));
        }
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
