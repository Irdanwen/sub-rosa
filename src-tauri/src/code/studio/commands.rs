//! The window's side of a run's Studio cards (lot C8.9, ADR-0148): it
//! reads the cards waiting in a chat's run, and answers one. Generate is
//! the person's gesture (ADR-0141's closed list of makers): the one place
//! a Studio request may spend.

use serde::Deserialize;
use tauri::{AppHandle, Emitter as _};

use crate::code::auto::authority::PersonGesture;
use crate::domain::types::AppError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardsRequest {
    pub session_id: String,
}

/// The Studio cards waiting in the run of `session_id`, and how its latest
/// requests ended; the window hears
/// later changes on [`super::EVENT`].
#[tauri::command]
pub async fn code_studio_requests(
    app: AppHandle,
    request: CardsRequest,
) -> Result<super::Snapshot, AppError> {
    super::set_notifier(move |session_id, snapshot| {
        let _ = app.emit(
            super::EVENT,
            serde_json::json!({"sessionId": session_id, "cards": snapshot.cards, "outcomes": snapshot.outcomes}),
        );
    });
    Ok(super::snapshot_for(&request.session_id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerRequest {
    pub id: String,
    pub generate: bool,
}

/// The person's click on a card: Generate or Decline.
#[tauri::command]
pub async fn code_studio_answer(request: AnswerRequest) -> Result<(), AppError> {
    let answer = if request.generate {
        super::Answer::Generate(PersonGesture::desk_card())
    } else {
        super::Answer::Decline
    };
    if super::answer(&request.id, answer) {
        Ok(())
    } else {
        Err(AppError::new(
            "code_studio_gone",
            "This request is no longer waiting: the run stopped asking or asked again.",
        ))
    }
}
