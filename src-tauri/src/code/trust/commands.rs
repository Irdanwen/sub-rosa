//! Project trust's Tauri commands (lot C3.2): the card's inventory, and the
//! person's answer. Desktop only.

use std::path::PathBuf;

use serde::Deserialize;

use crate::domain::types::AppError;

use super::{store, Choice, Status};

fn store_file(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    crate::app_paths::app_data_dir(app)
        .map(|dir| dir.join(store::FILE_NAME))
        .map_err(|error| AppError::new("code_project_trust_failed", error.to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTrustRequest {
    pub folder: String,
    /// The fingerprint the card showed (`code_project_trust_decide`).
    #[serde(default)]
    pub fingerprint: Option<String>,
    /// `trusted` or `read_only` (`code_project_trust_decide`).
    #[serde(default)]
    pub choice: Option<Choice>,
}

/// What the working folder brings, and where it stands. Read without
/// running anything.
#[tauri::command]
pub async fn code_project_trust_status(
    app: tauri::AppHandle,
    request: ProjectTrustRequest,
) -> Result<Status, AppError> {
    let root = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let file = store_file(&app)?;
    tokio::task::spawn_blocking(move || super::status_with(&root, Some(&file)))
        .await
        .map_err(|error| AppError::new("code_project_trust_failed", error.to_string()))
}

/// The person trusted the folder, or kept it read only, on the card that
/// showed `fingerprint`. Refused when the folder changed since.
#[tauri::command]
pub async fn code_project_trust_decide(
    app: tauri::AppHandle,
    request: ProjectTrustRequest,
) -> Result<Status, AppError> {
    let root = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let file = store_file(&app)?;
    let (Some(fingerprint), Some(choice)) = (request.fingerprint, request.choice) else {
        return Err(AppError::new(
            "code_project_trust_invalid",
            "Choose to trust this folder or to keep it read only.",
        ));
    };
    let decided =
        tokio::task::spawn_blocking(move || super::decide_with(&root, &file, &fingerprint, choice))
            .await
            .map_err(|error| AppError::new("code_project_trust_failed", error.to_string()))?;
    decided.map_err(|message| {
        tracing::warn!(%message, "a project trust answer was not kept");
        AppError::new(
            "code_project_trust_refused",
            "This folder changed since the card was shown, or it cannot be checked in full, so your answer was not kept. Look at the card again.",
        )
    })
}
