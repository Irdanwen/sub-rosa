//! The code rules' Tauri command (lot C3.1): what "always" on a rule's
//! approval card keeps.

use crate::domain::types::AppError;

use super::{keep, Kept, FILE_NAME};

/// The person answered "always" on a rule's approval card: the rules the
/// card showed, as the person left them, go to their settings. A rule that
/// no longer matches the request it answers is refused, and nothing is
/// kept. The runtime was told "once": the next request a kept rule covers
/// is allowed by the rule itself, never by the runtime's own memory of an
/// answer.
/// With `card_id`, the answer was "this session": the rules (or, for a card
/// that proposes none, the request itself) are held for the session that
/// asked, in this process only ([`super::session`]).
#[tauri::command]
pub fn code_rules_keep(
    app: tauri::AppHandle,
    rules: Vec<Kept>,
    card_id: Option<String>,
) -> Result<usize, AppError> {
    if let Some(card) = card_id {
        return super::session::keep(&card, &rules).map_err(|message| {
            tracing::warn!(%message, "a rule's \"session\" was not kept");
            AppError::new(
                "code_rules_refused",
                "This answer cannot hold for the session, so Sub Rosa will ask again.",
            )
        });
    }
    if rules.is_empty() {
        return Err(AppError::new(
            "code_rules_empty",
            "There is no rule to keep for this request.",
        ));
    }
    let dir = crate::app_paths::app_data_dir(&app)
        .map_err(|error| AppError::new("code_rules_failed", error.to_string()))?;
    match keep(&dir.join(FILE_NAME), &rules) {
        Ok(kept) => Ok(kept.len()),
        Err(message) => {
            tracing::warn!(%message, "a rule's \"always\" was not kept");
            Err(AppError::new(
                "code_rules_refused",
                "This rule no longer matches the request it answers, or your settings could not be written, so it was not kept.",
            ))
        }
    }
}

/// How many conversations received a secret file's content (lot C3.5,
/// fifth pass, D3): while one of a runtime's lives, that runtime's requests
/// that name no conversation (a summary, a compression, reading an image)
/// go only to a model that runs in a TEE. `None` when the marks cannot be
/// read.
#[tauri::command]
pub fn code_secret_marks(app: tauri::AppHandle) -> Option<usize> {
    if !super::secret_sessions::dir_known() {
        if let Ok(dir) = crate::app_paths::app_data_dir(&app) {
            super::secret_sessions::use_dir(&dir);
        }
    }
    super::secret_sessions::count()
}

/// The person forgets those conversations: they, and the requests that
/// name none, go to any model again. The values Sub Rosa served stay
/// refused to a model outside a TEE (`secret_values`), in any request.
#[tauri::command]
pub fn code_secret_marks_forget(app: tauri::AppHandle) -> Option<usize> {
    if !super::secret_sessions::dir_known() {
        if let Ok(dir) = crate::app_paths::app_data_dir(&app) {
            super::secret_sessions::use_dir(&dir);
        }
    }
    super::secret_sessions::forget_all();
    super::secret_sessions::count()
}
