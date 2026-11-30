//! The team's desktop commands (lots C7.1 and C7.2). Desktop only, said in
//! `tests/shared_commands.rs`: the phone sees the queue through the run's
//! sealed mirror (lot C7.6).

use std::path::PathBuf;

use tauri::{AppHandle, Manager};

use super::cards::{self, Author, Card, LogEntry, LogKind};
use super::orchestrator;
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

fn loop_error(why: impl std::fmt::Display) -> AppError {
    AppError::new("code_team_loop_failed", why.to_string())
}

/// Starts the loop of a mandate whose cards exist, on `composition`: the
/// quote is made, shown in the answer, and refused past the cards' budgets
/// unless `confirmed`. The first turn goes out at once.
#[tauri::command]
pub async fn code_team_loop_start(
    app: AppHandle,
    mandate_id: String,
    composition: String,
    confirmed: bool,
) -> Result<orchestrator::budget::Quote, AppError> {
    let roster = code_team_roster(app.clone(), composition.clone()).await?;
    let seats: Vec<orchestrator::ledger::SeatRow> = roster
        .seats
        .iter()
        .map(|seat| orchestrator::ledger::SeatRow {
            role: seat.role.clone(),
            model: seat.model.clone(),
        })
        .collect();
    let repos = crate::commands::repositories(&app).await?;
    let folder = repos
        .council_mandate(&mandate_id)
        .await
        .map_err(loop_error)?
        .and_then(|cycle| cycle.working_dir)
        .filter(|dir| !dir.trim().is_empty())
        .ok_or_else(|| loop_error("The mandate has no working folder."))?;
    let tree = std::fs::canonicalize(&folder)
        .map_err(loop_error)?
        .to_string_lossy()
        .into_owned();
    let brief = orchestrator::turns::brief_of(std::path::Path::new(&tree));
    let fx = orchestrator::effects::AppEffects::priced(app.clone()).await;
    let quote = orchestrator::drive::start(
        &repos.pool,
        &|model: &str| orchestrator::drive::Effects::price(&fx, model),
        &orchestrator::drive::Launch {
            mandate_id: &mandate_id,
            composition: &composition,
            seats: &seats,
            tree: &tree,
            brief: &brief,
            confirmed,
        },
    )
    .await?;
    tauri::async_runtime::spawn(orchestrator::surface::drive_then_announce(
        app,
        repos.pool.clone(),
        fx,
        mandate_id,
    ));
    Ok(quote)
}

/// The window reports a turn it made: the loop keeps it and goes on.
#[tauri::command]
pub async fn code_team_loop_report(
    app: AppHandle,
    report: orchestrator::turns::TurnReport,
) -> Result<(), AppError> {
    let repos = crate::commands::repositories(&app).await?;
    let fx = orchestrator::effects::AppEffects::priced(app.clone()).await;
    orchestrator::drive::report_turn(&repos.pool, &fx, &report).await?;
    Ok(())
}

/// What the pilot decides, or the person's answer given: `resume`,
/// `replan`, `ask` or `stop`.
#[tauri::command]
pub async fn code_team_loop_decide(
    app: AppHandle,
    mandate_id: String,
    action: String,
    task_id: Option<String>,
    text: Option<String>,
) -> Result<String, AppError> {
    let repos = crate::commands::repositories(&app).await?;
    let fx = orchestrator::effects::AppEffects::priced(app.clone()).await;
    let (task, text) = (task_id.unwrap_or_default(), text.unwrap_or_default());
    let drove = match action.as_str() {
        "resume" => orchestrator::drive::resume_after_answer(&repos.pool, &fx, &mandate_id).await?,
        "replan" => {
            let decision = orchestrator::drive::Decision::Replan {
                task_id: task,
                proposal: text,
            };
            orchestrator::drive::decide(&repos.pool, &fx, &mandate_id, decision).await?
        }
        "ask" => {
            let decision = orchestrator::drive::Decision::Ask {
                task_id: task,
                question: text,
            };
            orchestrator::drive::decide(&repos.pool, &fx, &mandate_id, decision).await?
        }
        "stop" => {
            orchestrator::drive::decide(
                &repos.pool,
                &fx,
                &mandate_id,
                orchestrator::drive::Decision::Stop,
            )
            .await?
        }
        _ => return Err(loop_error("Unknown decision.")),
    };
    Ok(format!("{drove:?}"))
}

/// The loop's rows, for the surface: its status, what it waits for, what
/// each role has spent against its cap, and every line.
#[tauri::command]
pub async fn code_team_loop_status(
    app: AppHandle,
    mandate_id: String,
) -> Result<serde_json::Value, AppError> {
    let repos = crate::commands::repositories(&app).await?;
    orchestrator::surface::view(&repos.pool, &mandate_id).await
}

/// The quote by role for a composition, before anything starts: what the
/// surface shows before it offers the start. Nothing is written or spent.
#[tauri::command]
pub async fn code_team_loop_quote(
    app: AppHandle,
    mandate_id: String,
    composition: String,
) -> Result<serde_json::Value, AppError> {
    let roster = code_team_roster(app.clone(), composition).await?;
    let seats: Vec<orchestrator::ledger::SeatRow> = roster
        .seats
        .iter()
        .map(|seat| orchestrator::ledger::SeatRow {
            role: seat.role.clone(),
            model: seat.model.clone(),
        })
        .collect();
    let repos = crate::commands::repositories(&app).await?;
    let fx = orchestrator::effects::AppEffects::priced(app.clone()).await;
    orchestrator::surface::preview(
        &repos.pool,
        &|model: &str| orchestrator::drive::Effects::price(&fx, model),
        &mandate_id,
        &seats,
    )
    .await
}

/// One line's text, read when a lane is opened: a model's reply and what
/// the app found, bounded.
#[tauri::command]
pub async fn code_team_loop_lane(
    app: AppHandle,
    line_id: String,
) -> Result<serde_json::Value, AppError> {
    let repos = crate::commands::repositories(&app).await?;
    orchestrator::surface::lane(&repos.pool, &line_id).await
}
