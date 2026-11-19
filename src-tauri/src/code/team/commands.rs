//! The team's desktop commands (lots C7.1 and C7.2). Desktop only, said in
//! `tests/shared_commands.rs`: the phone sees the queue through the run's
//! sealed mirror (lot C7.6).

use std::path::PathBuf;

use tauri::{AppHandle, Manager};

use super::cards::{self, Author, Card, LogEntry, LogKind};
use super::pins::{self, SETTINGS_FILE};
use super::roles::{Roles, Roster};
use crate::domain::types::AppError;

fn settings_path(app: &AppHandle) -> Result<PathBuf, AppError> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join(SETTINGS_FILE))
        .map_err(|error| AppError::new("code_team_settings_failed", error.to_string()))
}

/// The roles and the compositions, as the app ships them.
#[tauri::command]
pub fn code_team_roles() -> Result<Roles, AppError> {
    super::guard::roles().cloned()
}

/// The text models the operator serves now; empty when that cannot be read.
async fn catalog() -> Vec<String> {
    crate::june_api::list_models("text")
        .await
        .map(|models| models.into_iter().map(|model| model.id).collect())
        .unwrap_or_default()
}

/// A composition as it will run, the person's pins applied, checked
/// against the served catalog when it can be read.
#[tauri::command]
pub async fn code_team_roster(app: AppHandle, composition: String) -> Result<Roster, AppError> {
    let roles = super::guard::roles()?;
    let pins = pins::load(&settings_path(&app)?)?;
    roles.roster(&composition, &pins.of(&composition), &catalog().await)
}

/// Pins a seat of a composition to a model (cleared when `model` is
/// empty); a pin that breaks a family constraint is refused.
#[tauri::command]
pub async fn code_team_set_pin(
    app: AppHandle,
    composition: String,
    slot: String,
    model: String,
) -> Result<Roster, AppError> {
    let roles = super::guard::roles()?;
    let served = catalog().await;
    let (_, roster) = pins::set(
        roles,
        &settings_path(&app)?,
        &composition,
        &slot,
        &model,
        &served,
    )?;
    Ok(roster)
}

/// Makes a mandate's cards from the lead's reply (its `subrosa-cards`
/// block), the request copied from the mandate.
#[tauri::command]
pub async fn code_team_cards_create(
    app: AppHandle,
    mandate_id: String,
    proposal: String,
) -> Result<Vec<Card>, AppError> {
    let cards = cards::parse_proposal(&proposal)?;
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let remaining = cards::remaining_for_mandate(&pool, &mandate_id).await?;
    cards::create(&pool, &mandate_id, &cards, remaining).await
}

/// A mandate's cards, each with its log.
#[tauri::command]
pub async fn code_team_cards(app: AppHandle, mandate_id: String) -> Result<Vec<Card>, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    cards::list(&pool, &mandate_id).await
}

/// The person answers a question of a card: appended to its log.
#[tauri::command]
pub async fn code_team_card_answer(
    app: AppHandle,
    task_id: String,
    question: i64,
    text: String,
) -> Result<LogEntry, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    cards::append(
        &pool,
        &task_id,
        LogKind::Answer,
        Author::Person,
        &text,
        Some(question),
    )
    .await
}
