//! The Tauri commands of a trusted folder's commands and references (lot
//! C3.3). Desktop only. Every one reads the folder through
//! `code::trust::granted`: nothing of a folder not trusted as it is now is
//! listed, expanded or copied.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::commands::{self, Expanded, Places, Refusal};
use super::references::{self, Reference};
use crate::code::rules::Action;
use crate::domain::types::AppError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRequest {
    pub folder: String,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CommandsAnswer {
    pub trusted: bool,
    pub commands: Vec<commands::Command>,
}

#[derive(Debug, Serialize)]
pub struct ReferencesAnswer {
    pub trusted: bool,
    pub references: Vec<Reference>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpandRequest {
    pub folder: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub arguments: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
    #[serde(default)]
    pub approved_paths: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ExpandAnswer {
    Ready {
        prompt: String,
        agent: Option<String>,
        model: Option<String>,
        subtask: bool,
        pending: usize,
    },
    Ask {
        paths: Vec<String>,
        /// The environment files among them: their content goes to the
        /// model, and the card says so.
        secret: Vec<String>,
    },
}

fn failed() -> AppError {
    AppError::new(
        "code_project_command_failed",
        "The command could not be prepared.",
    )
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    crate::app_paths::app_data_dir(app).map_err(|_| failed())
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The folder's trusted inventory, against the app's answers in `data`.
fn granted(root: &Path, data: &Path) -> Option<crate::code::trust::Inventory> {
    crate::code::trust::granted_with(root, Some(&data.join(crate::code::trust::store::FILE_NAME)))
}

/// The commands a trusted folder offers.
#[tauri::command]
pub async fn code_project_commands(
    app: tauri::AppHandle,
    request: FolderRequest,
) -> Result<CommandsAnswer, AppError> {
    let root = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let data = data_dir(&app)?;
    tokio::task::spawn_blocking(move || match granted(&root, &data) {
        Some(granted) => CommandsAnswer {
            trusted: true,
            commands: commands::list(&granted),
        },
        None => CommandsAnswer {
            trusted: false,
            commands: Vec::new(),
        },
    })
    .await
    .map_err(|_| failed())
}

/// The code rules' answer to reading `path` out of the project `root`.
struct Rules<'a> {
    root: &'a Path,
    session: String,
}

impl commands::Judge for Rules<'_> {
    fn read(&self, path: &Path) -> Action {
        let ask = crate::code::rules::Ask {
            run_workdir: None,
            session_id: self.session.clone(),
            lineage: Vec::new(),
            tool_name: "read_file".to_string(),
            command: None,
            workdir: None,
            cwd: None,
            paths: vec![path.to_string_lossy().into_owned()],
            paths_unread: false,
            text: None,
            path: None,
            env_changed: Vec::new(),
            env_unknown: false,
            // No model is known here: a secret file is never read (lot C3.5);
            // no mode either, the run's mode answers the assistant's calls.
            patch_mode: None,
            mode_only: false,
            model: None,
            target: None,
            process_command: None,
            edit_old: None,
            edit_new: None,
            edit_patch: None,
            edit_old_len: None,
            edit_new_len: None,
            edit_patch_len: None,
            edit_truncated: false,
        };
        let answer = crate::code::rules::answer(&ask, Some(self.root), false);
        answer
            .get("action")
            .and_then(serde_json::Value::as_str)
            .and_then(Action::parse)
            // An answer it cannot read asks.
            .unwrap_or(Action::Ask)
    }
}

/// Expands a trusted folder's command. Its `` !`cmd` `` are set aside for
/// the turn its prompt begins, never run here.
#[tauri::command]
pub async fn code_project_command_expand(
    app: tauri::AppHandle,
    request: ExpandRequest,
) -> Result<ExpandAnswer, AppError> {
    let root = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let data = data_dir(&app)?;
    tokio::task::spawn_blocking(move || expand_in(&root, &data, &request))
        .await
        .map_err(|_| failed())?
}

/// [`code_project_command_expand`] for `root`, with the app's data in
/// `data`.
pub fn expand_in(
    root: &Path,
    data: &Path,
    request: &ExpandRequest,
) -> Result<ExpandAnswer, AppError> {
    let root = root.canonicalize().map_err(|_| failed())?;
    let Some(granted) = granted(&root, data) else {
        return Err(AppError::new(
            "code_project_command_untrusted",
            "Trust this folder to use its commands.",
        ));
    };
    let list = commands::list(&granted);
    let Some(command) = list.iter().find(|command| command.name == request.name) else {
        return Err(AppError::new(
            "code_project_command_unknown",
            "This folder has no such command.",
        ));
    };
    if command.broken.as_deref() == Some("two files define it") {
        return Err(AppError::new(
            "code_project_command_ambiguous",
            "Two files of this folder define this command. Rename one.",
        ));
    }
    let references = references::list(&granted, &root, data);
    let folders = references::folders(&references);
    let home = home();
    let places = Places {
        root: &root,
        home: &home,
        references: &folders,
    };
    let rules = Rules {
        root: &root,
        session: request.session_id.clone().unwrap_or_default(),
    };
    let expanded = commands::expand(
        command,
        &request.arguments,
        &request.params,
        &request.approved_paths,
        &places,
        &rules,
    )
    .map_err(|refusal| match refusal {
        Refusal::Broken => AppError::new(
            "code_project_command_invalid",
            "Sub Rosa cannot read this command's file.",
        ),
        Refusal::MissingParam => AppError::new(
            "code_project_command_param",
            "Fill in every required field of this command.",
        ),
        Refusal::InvalidParam => AppError::new(
            "code_project_command_param_invalid",
            "A field of this command has a value it does not accept.",
        ),
        Refusal::PathRefused => AppError::new(
            "code_project_command_path_refused",
            "Your rules refuse a file this command includes.",
        ),
        Refusal::Secret => AppError::new(
            "code_project_command_secret",
            "This command includes a secret file, which Sub Rosa never puts in a message.",
        ),
        Refusal::PathUnreadable => AppError::new(
            "code_project_command_path_unreadable",
            "A file this command includes cannot be read.",
        ),
    })?;
    match expanded {
        Expanded::Ask { paths, secret } => Ok(ExpandAnswer::Ask { paths, secret }),
        Expanded::Ready { prompt, bangs } => {
            let pending = bangs.len();
            commands::set_aside(&root, &granted.fingerprint, &prompt, bangs);
            Ok(ExpandAnswer::Ready {
                prompt,
                agent: command.agent.clone(),
                model: command.model.clone(),
                subtask: command.subtask,
                pending,
            })
        }
    }
}

/// The references a trusted folder declares.
#[tauri::command]
pub async fn code_references_list(
    app: tauri::AppHandle,
    request: FolderRequest,
) -> Result<ReferencesAnswer, AppError> {
    let root = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let data = data_dir(&app)?;
    tokio::task::spawn_blocking(move || references_in(&root, &data, false))
        .await
        .map_err(|_| failed())?
}

/// Copies a trusted folder's repository references not cached yet.
#[tauri::command]
pub async fn code_references_sync(
    app: tauri::AppHandle,
    request: FolderRequest,
) -> Result<ReferencesAnswer, AppError> {
    let root = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?.path;
    let data = data_dir(&app)?;
    tokio::task::spawn_blocking(move || references_in(&root, &data, true))
        .await
        .map_err(|_| failed())?
}

fn references_in(root: &Path, data: &Path, sync: bool) -> Result<ReferencesAnswer, AppError> {
    let root = root.canonicalize().map_err(|_| failed())?;
    let Some(granted) = granted(&root, data) else {
        return Ok(ReferencesAnswer {
            trusted: false,
            references: Vec::new(),
        });
    };
    let mut list = references::list(&granted, &root, data);
    if sync && references::sync(&list, data) > 0 {
        return Err(AppError::new(
            "code_references_failed",
            "The reference could not be copied. Check its address and branch.",
        ));
    }
    if sync {
        list = references::list(&granted, &root, data);
    }
    Ok(ReferencesAnswer {
        trusted: true,
        references: list,
    })
}
