//! The window's one command for the code wiki (lot C8.3): the Code mode's
//! dock asks the state, starts a reading (the person's gesture, with its
//! estimate shown first), asks a question, or forgets the wiki.

use serde::Deserialize;
use tauri::{AppHandle, Manager};

use crate::domain::types::AppError;

/// What the dock asks.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", tag = "action")]
pub enum WikiRequest {
    Status { folder: String },
    Read { folder: String },
    Ask { folder: String, question: String },
    Forget { folder: String },
}

/// Answers the dock: the reply's shape follows the action (`Status`, a
/// reading, an answer, or whether a wiki was forgotten).
#[tauri::command]
pub async fn code_wiki(app: AppHandle, request: WikiRequest) -> Result<serde_json::Value, AppError> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| AppError::new("code_wiki_store", error.to_string()))?;
    super::install_app(&data_dir);
    let context = super::installed().ok_or_else(super::unavailable)?;
    let value = match request {
        WikiRequest::Status { folder } => {
            serde_json::to_value(super::status_with(&context, folder.as_ref()).await?)
        }
        WikiRequest::Read { folder } => {
            serde_json::to_value(super::read_with(&context, folder.as_ref()).await?)
        }
        WikiRequest::Ask { folder, question } => serde_json::to_value(
            super::ask_with(
                &context,
                folder.as_ref(),
                &question,
                super::ask::Options {
                    repo_map: super::REPO_MAP_IN_ANSWERS,
                },
            )
            .await?,
        ),
        WikiRequest::Forget { folder } => {
            serde_json::to_value(super::forget_with(&context, folder.as_ref()).await?)
        }
    };
    value.map_err(|error| AppError::new("code_wiki_store", error.to_string()))
}
