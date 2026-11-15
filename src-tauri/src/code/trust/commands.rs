//! Project trust's Tauri commands (lot C3.2): the card's inventory, and the
//! person's answer. Desktop only.

use std::path::{Path, PathBuf};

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
    /// The chat whose project the answer is for (`code_project_trust_decide`):
    /// the folder must be that chat's Code mode folder.
    #[serde(default)]
    pub session_id: Option<String>,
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
/// showed `fingerprint`, from chat `session_id`. Refused when the folder is
/// not that chat's Code mode folder, or changed since.
#[tauri::command]
pub async fn code_project_trust_decide(
    app: tauri::AppHandle,
    request: ProjectTrustRequest,
) -> Result<Status, AppError> {
    let received = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let file = store_file(&app)?;
    let (Some(fingerprint), Some(choice)) = (request.fingerprint, request.choice) else {
        return Err(AppError::new(
            "code_project_trust_invalid",
            "Choose to trust this folder or to keep it read only.",
        ));
    };
    // The app's own record of that chat's Code mode, never a path a card
    // carried.
    let session = request.session_id.unwrap_or_default();
    let project = if session.trim().is_empty() {
        None
    } else {
        crate::code_review::session_folder(&app, &session).await?
    };
    let data = crate::app_paths::app_data_dir(&app).ok();
    tokio::task::spawn_blocking(move || {
        let status = decide_in_session(&received, project.as_deref(), &file, &fingerprint, choice)?;
        // The person trusts the project as it is: its state now is the git
        // panel's reference for their hooks (`git_panel::baseline`, audit
        // of P5), an explicit act of theirs.
        if status.state == super::State::Trusted {
            if let Some(data) = data {
                crate::code::git_panel::baseline::record(&data, Path::new(&status.folder));
            }
        }
        Ok(status)
    })
    .await
    .map_err(|error| AppError::new("code_project_trust_failed", error.to_string()))?
}

/// The answer kept for `received` only when it is `project`, the folder of
/// the chat it comes from (`super::session_root`), and only for the content
/// the card showed.
pub fn decide_in_session(
    received: &Path,
    project: Option<&Path>,
    file: &Path,
    fingerprint: &str,
    choice: Choice,
) -> Result<Status, AppError> {
    let root = super::session_root(received, project)?;
    super::decide_with(&root, file, fingerprint, choice).map_err(|message| {
        tracing::warn!(%message, "a project trust answer was not kept");
        AppError::new(
            "code_project_trust_refused",
            "This folder changed since the card was shown, or it cannot be checked in full, so your answer was not kept. Look at the card again.",
        )
    })
}
