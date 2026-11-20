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
    // The person's gesture on the card: the only maker of a rule (lot C8.1,
    // `code::auto::authority`).
    let gesture = crate::code::auto::authority::PersonGesture::desk_card();
    if let Some(card) = card_id {
        return super::session::keep(&card, &rules, &gesture).map_err(|message| {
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
    match keep(&dir.join(FILE_NAME), &rules, &gesture) {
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

/// What the marks hold (lot C3.5, fifth and sixth passes, D3, D1d): how
/// many conversations received a secret file's content (`None` when the
/// marks cannot be read), and whether values of secret files are kept.
/// While one lives, that runtime's requests that name no conversation (a
/// summary, a compression, reading an image) and any request carrying a
/// kept value go only to a model that runs in a TEE.
#[derive(serde::Serialize)]
pub struct SecretMarks {
    conversations: Option<usize>,
    values: bool,
}

fn marks_of(app: &tauri::AppHandle) -> SecretMarks {
    if !super::secret_sessions::dir_known() {
        if let Ok(dir) = crate::app_paths::app_data_dir(app) {
            super::secret_sessions::use_dir(&dir);
        }
    }
    SecretMarks {
        conversations: super::secret_sessions::count(),
        values: super::secret_values::any_kept(),
    }
}

#[tauri::command]
pub fn code_secret_marks(app: tauri::AppHandle) -> SecretMarks {
    marks_of(&app)
}

/// The person lifts the lock of one of the project's checks for this run
/// (lot C8.1, ADR-0141): the file a card offered, by its ticket. Its
/// edits then go on without asking; the app still writes them, as the
/// run's sandbox keeps the checks closed to every other way.
/// The card sends what it showed: its ticket, its session and its file;
/// Rust holds the offer to all three and to the session's run, and the card
/// then shows the file Rust names.
#[tauri::command]
pub async fn code_auto_unlock(
    app: tauri::AppHandle,
    ticket: String,
    session_id: String,
    file: String,
) -> Result<String, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let run = crate::code::runs::latest_for_session(&pool, &session_id).await?;
    unlock_by_card(
        &ticket,
        &session_id,
        &file,
        run.as_ref().map(|run| run.id.as_str()),
    )
}

/// [`code_auto_unlock`] once the session's run is read.
pub fn unlock_by_card(
    ticket: &str,
    session_id: &str,
    file: &str,
    run_of_session: Option<&str>,
) -> Result<String, AppError> {
    let offer = crate::code::auto::lock::redeem(ticket, session_id, file, run_of_session)
        .map_err(|why| {
            tracing::warn!(why, "an unlock of a check was refused");
            AppError::new(
                "code_auto_unlock_refused",
                "This card can no longer unlock its file. Answer it, and Sub Rosa asks again next time.",
            )
        })?;
    // The person's gesture on the card (`code::auto::authority`).
    let gesture = crate::code::auto::authority::PersonGesture::desk_card();
    crate::code::auto::authority::unlock(&offer.run_id, &offer.file, &gesture);
    Ok(offer.shown)
}

/// The person forgets those conversations and the values Sub Rosa served
/// (lot C3.5, sixth pass, D1d): they, the requests that name none, and any
/// request that carries a served value go to any model again. Copies
/// already written (in conversations, in files) may then be sent.
#[tauri::command]
pub fn code_secret_marks_forget(app: tauri::AppHandle) -> SecretMarks {
    let _ = marks_of(&app);
    super::secret_sessions::forget_all();
    super::secret_values::forget_all();
    marks_of(&app)
}
