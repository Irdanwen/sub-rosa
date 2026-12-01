//! The window's one command for the code wiki (lot C8.3): the Code mode's
//! dock asks the state, starts a reading (the person's gesture, with its
//! estimate shown first), asks a question, forgets the wiki, or forgets the other keys' wikis of the folder.
//!
//! The window never names a folder: it names its chat, and the folder is
//! the one the chat's code run was granted, validated again as every
//! command of the mode validates it (`hermes_working_dir`), so no request
//! reads a folder the person did not open in Code mode.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use tauri::AppHandle;

use crate::domain::types::AppError;

/// What the dock does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WikiAction {
    Status,
    Read,
    Ask,
    Forget,
    ForgetOthers,
}

/// What the dock asks: an action on the wiki of its chat's run's folder.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WikiRequest {
    pub action: WikiAction,
    pub session_id: String,
    #[serde(default)]
    pub question: Option<String>,
    /// The person said yes to forgetting the other wikis, once told how
    /// many and how much (ninth pass, B40). Only `forget_others` reads it,
    /// and without it nothing is forgotten.
    #[serde(default)]
    pub confirmed: bool,
}

/// The folder a run was granted, validated as the mode's commands validate
/// it: absolute, a folder, not a whole disk, not a guarded system folder,
/// not the app's own data.
pub fn granted(run_folder: &str, app_data_dir: Option<&Path>) -> Result<PathBuf, AppError> {
    crate::hermes_working_dir::validate_working_dir_at(run_folder, app_data_dir)
        .map(|valid| valid.path)
}

/// Answers the dock: the reply's shape follows the action (`Status`, a
/// reading, an answer, or whether a wiki was forgotten).
#[tauri::command]
pub async fn code_wiki(
    app: AppHandle,
    request: WikiRequest,
) -> Result<serde_json::Value, AppError> {
    let data_dir = crate::app_paths::app_data_dir(&app)
        .map_err(|error| AppError::new("code_wiki_store", error.to_string()))?;
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let Some(run) = crate::code::runs::latest_for_session(&pool, &request.session_id).await? else {
        return Err(AppError::new(
            "code_wiki_no_run",
            "This chat has no code run.",
        ));
    };
    let folder = granted(&run.folder, Some(&data_dir))?;
    super::install_app(&data_dir);
    let context = super::installed().ok_or_else(super::unavailable)?;
    dispatch(&context, &folder, &request).await
}

/// What the dock's request does to the folder's wiki, the folder already
/// granted (the command above, and the tests, call it).
pub(super) async fn dispatch(
    context: &super::Context,
    folder: &Path,
    request: &WikiRequest,
) -> Result<serde_json::Value, AppError> {
    let value = match request.action {
        WikiAction::Status => serde_json::to_value(super::status_with(context, folder).await?),
        WikiAction::Read => serde_json::to_value(super::read_with(context, folder).await?),
        WikiAction::Ask => serde_json::to_value(
            super::ask_with(
                context,
                folder,
                request.question.as_deref().unwrap_or_default(),
                super::ask::Options {
                    repo_map: super::REPO_MAP_IN_ANSWERS,
                },
                super::Asker::Person,
            )
            .await?,
        ),
        WikiAction::Forget => serde_json::to_value(super::forget_with(context, folder).await?),
        WikiAction::ForgetOthers => serde_json::to_value(
            super::forget_others_with(context, folder, request.confirmed).await?,
        ),
    };
    value.map_err(|error| AppError::new("code_wiki_store", error.to_string()))
}
