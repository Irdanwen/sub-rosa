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
/// With `rule_key`, the answer was "this session": the rules (or, for a card
/// that proposes none, the request itself) are held for the session that
/// asked, in this process only ([`super::session`]).
#[tauri::command]
pub fn code_rules_keep(
    app: tauri::AppHandle,
    rules: Vec<Kept>,
    rule_key: Option<String>,
) -> Result<usize, AppError> {
    if let Some(key) = rule_key {
        let key = key.strip_prefix("plugin_rule:").unwrap_or(&key);
        return super::session::keep(key, &rules).map_err(|message| {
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
