//! Task cards (lot C7.2, migration 087): the unit of a team's work.
//!
//! The lead, in Plan (its role reads only and writes the plan), splits the
//! mandate a council sitting issued into cards and ends its reply with
//! them, a fenced `subrosa-cards` block ([`parse_proposal`]). The app makes
//! the cards from that proposal and from the mandate's own row:
//!
//! - the person's request is copied word for word from
//!   `council_mandates.request`, in the transaction that makes the cards.
//!   A proposal cannot carry one: a field it does not know refuses it whole
//!   ([`NewCard`] holds no request), so nothing a model wrote stands for
//!   what the person asked;
//! - the questions the sitting put to the person, with their answers, open
//!   each card's log, word for word too;
//! - the rest (title, objective, interface, check kind, principal scope,
//!   budget) is the lead's, bounded and refused past its bounds rather than
//!   cut, since a cut nobody is told about reads as "it is all there".
//!
//! The log is appended to only: [`append`] adds a row at the next number,
//! no function here rewrites or removes one, and 087's triggers refuse it
//! to anything else that would. Each card carries its own budget.

use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use crate::domain::types::{AppError, CouncilQuestionDto};

/// The most cards one mandate splits into.
pub const MAX_CARDS: usize = 20;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_OBJECTIVE_CHARS: usize = 600;
pub const MAX_INTERFACE_CHARS: usize = 2000;
pub const MAX_SCOPE: usize = 32;
pub const MAX_SCOPE_CHARS: usize = 512;
pub const MAX_LOG_CHARS: usize = 8000;
/// The most a single card may be given, in US dollars.
pub const MAX_CARD_BUDGET_USD: f64 = 20.0;
/// The proposal's fence.
pub const FENCE: &str = "subrosa-cards";
/// The longest reply a proposal is read from, before any parsing.
pub const MAX_PROPOSAL_BYTES: usize = 256 * 1024;
/// What a sum of budgets may pass the run's by (rounding of dollars).
const BUDGET_EPSILON: f64 = 1e-9;
/// The mandate statuses a team may split: issued, not settled.
const SPLITTABLE: &[&str] = &["ready", "executing"];

/// How a task's checks prove it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    /// A new function or a bug fix: the checks fail on an assertion first.
    RedGreen,
    /// A refactor, a performance change, a migration: green before and after.
    GreenGreen,
    /// A screen or a document, judged on evidence.
    Proof,
    /// None, said in the quote.
    None,
}

impl CheckKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RedGreen => "red_green",
            Self::GreenGreen => "green_green",
            Self::Proof => "proof",
            Self::None => "none",
        }
    }
}

/// One card as the lead proposes it. No request: the app copies it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewCard {
    pub title: String,
    pub objective: String,
    #[serde(default)]
    pub interface: String,
    pub check_kind: CheckKind,
    #[serde(default)]
    pub scope: Vec<String>,
    pub budget_usd: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    cards: Vec<NewCard>,
}

/// Who writes a log row, a closed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    Person,
    Lead,
    Builder,
    CheckAuthor,
    Council,
    App,
}

impl Author {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Lead => "lead",
            Self::Builder => "builder",
            Self::CheckAuthor => "check_author",
            Self::Council => "council",
            Self::App => "app",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogKind {
    Question,
    Answer,
}

impl LogKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Answer => "answer",
        }
    }
}

/// One row of a card's log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub seq: i64,
    pub kind: String,
    pub author: String,
    pub text: String,
    pub answers: Option<i64>,
    pub created_at: String,
}

/// A card, as the database keeps it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: String,
    pub mandate_id: String,
    pub position: i64,
    pub request: String,
    pub request_sha256: String,
    pub title: String,
    pub objective: String,
    pub interface: String,
    pub check_kind: String,
    pub scope: Vec<String>,
    pub budget_usd: f64,
    pub spent_usd: f64,
    pub status: String,
    pub log: Vec<LogEntry>,
    pub created_at: String,
    pub updated_at: String,
}

fn storage(error: sqlx::error::Error) -> AppError {
    AppError::new("code_team_cards_failed", error.to_string())
}

/// The lead's proposal: the one fenced `subrosa-cards` block of `text`, or
/// `text` itself when it is the JSON object. Two blocks, none, a field
/// this app does not read, or a card past its bounds: refused.
pub fn parse_proposal(text: &str) -> Result<Vec<NewCard>, AppError> {
    if text.len() > MAX_PROPOSAL_BYTES {
        return Err(AppError::new(
            "code_team_proposal_invalid",
            "The lead's reply is too long to hold its cards.",
        ));
    }
    // Fences are whole lines: the opening exactly ```subrosa-cards, the
    // closing exactly ```. A fence inside a JSON string (an interface that
    // shows code) sits on the line of its string, never on its own.
    let mut blocks = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        match open.as_mut() {
            None if line.trim() == format!("```{FENCE}") && line.starts_with("```") => {
                open = Some(Vec::new());
            }
            None if line.trim_start().starts_with("```") && line.contains(FENCE) => {
                return Err(AppError::new(
                    "code_team_proposal_invalid",
                    "The lead's cards block is not fenced the way Sub Rosa reads it.",
                ));
            }
            None => {}
            Some(body) if line.trim() == "```" => {
                blocks.push(body.join("\n"));
                open = None;
            }
            Some(body) => body.push(line),
        }
    }
    if open.is_some() {
        return Err(AppError::new(
            "code_team_proposal_invalid",
            "The lead's cards block is not closed.",
        ));
    }
    let json = match blocks.as_slice() {
        [one] => one.clone(),
        [] if text.trim_start().starts_with('{') => text.to_string(),
        [] => {
            return Err(AppError::new(
                "code_team_proposal_invalid",
                "The lead's reply holds no cards block.",
            ))
        }
        _ => {
            return Err(AppError::new(
                "code_team_proposal_invalid",
                "The lead's reply holds more than one cards block.",
            ))
        }
    };
    let proposal: Proposal = serde_json::from_str(json.trim()).map_err(|error| {
        let mut refused = AppError::new(
            "code_team_proposal_invalid",
            "The lead's cards cannot be read.",
        );
        refused.details = Some(serde_json::json!({"error": error.to_string()}));
        refused
    })?;
    check_cards(&proposal.cards)?;
    Ok(proposal.cards)
}

/// Every bound of a proposal, refused at the first broken.
pub fn check_cards(cards: &[NewCard]) -> Result<(), AppError> {
    if cards.is_empty() || cards.len() > MAX_CARDS {
        return Err(AppError::new(
            "code_team_card_invalid",
            "A mandate splits into 1 to 20 cards.",
        ));
    }
    for card in cards {
        if card.title.trim().is_empty() {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card needs its title.",
            ));
        }
        if card.title.chars().count() > MAX_TITLE_CHARS {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card's title runs past 120 characters.",
            ));
        }
        if card.objective.trim().is_empty() {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card needs its objective.",
            ));
        }
        if card.objective.chars().count() > MAX_OBJECTIVE_CHARS {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card's objective runs past 600 characters.",
            ));
        }
        if card.interface.chars().count() > MAX_INTERFACE_CHARS {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card's interface runs past 2000 characters.",
            ));
        }
        if card.scope.len() > MAX_SCOPE {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card's scope names at most 32 paths.",
            ));
        }
        for path in &card.scope {
            let relative = std::path::Path::new(path);
            let escapes = relative.is_absolute()
                || relative
                    .components()
                    .any(|component| !matches!(component, std::path::Component::Normal(_)));
            if path.trim().is_empty()
                || path.chars().count() > MAX_SCOPE_CHARS
                || path.chars().any(char::is_control)
                || escapes
            {
                let mut refused = AppError::new(
                    "code_team_card_invalid",
                    "A card's scope names only paths of the project.",
                );
                refused.details = Some(serde_json::json!({"path": path}));
                return Err(refused);
            }
        }
        if !card.budget_usd.is_finite()
            || card.budget_usd <= 0.0
            || card.budget_usd > MAX_CARD_BUDGET_USD
        {
            return Err(AppError::new(
                "code_team_card_invalid",
                "A card's budget is more than $0 and at most $20.",
            ));
        }
    }
    Ok(())
}

/// What the cards of `cards` may cost together, against `remaining_usd`,
/// what the run has left: a sum past it is refused, never cut.
pub fn check_total(cards: &[NewCard], remaining_usd: f64) -> Result<(), AppError> {
    let total: f64 = cards.iter().map(|card| card.budget_usd).sum();
    if !remaining_usd.is_finite() || remaining_usd <= 0.0 || total > remaining_usd + BUDGET_EPSILON
    {
        let mut refused = AppError::new(
            "code_team_budget_exceeded",
            "These cards would cost more than the run has left of its budget.",
        );
        refused.details =
            Some(serde_json::json!({"totalUsd": total, "remainingUsd": remaining_usd}));
        return Err(refused);
    }
    Ok(())
}

/// What the run that executes `mandate_id` has left of its budget: the
/// code run of the mandate's session, its budget less what it spent. A
/// mandate with no session, no run or no budget has none to split.
pub async fn remaining_for_mandate(pool: &SqlitePool, mandate_id: &str) -> Result<f64, AppError> {
    let session: Option<String> = query("SELECT session_id FROM council_mandates WHERE id = ?")
        .bind(mandate_id)
        .fetch_optional(pool)
        .await
        .map_err(storage)?
        .ok_or_else(|| AppError::new("code_team_mandate_unknown", "There is no such mandate."))?
        .get("session_id");
    let run = match session.filter(|session| !session.is_empty()) {
        Some(session) => crate::code::runs::latest_for_session(pool, &session).await?,
        None => None,
    };
    match run.and_then(|run| run.budget_usd.map(|budget| budget - run.spent_usd)) {
        Some(remaining) => Ok(remaining),
        None => Err(AppError::new(
            "code_team_budget_unknown",
            "A team's cards need their run's budget: give the run a budget first.",
        )),
    }
}

fn sha256_hex(text: &str) -> String {
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Makes `mandate_id`'s cards from the lead's proposal, once: the request
/// and the sitting's questions copied from the mandate's row, word for word,
/// their budgets together within `remaining_usd` (what the run has left,
/// [`remaining_for_mandate`]).
pub async fn create(
    pool: &SqlitePool,
    mandate_id: &str,
    cards: &[NewCard],
    remaining_usd: f64,
) -> Result<Vec<Card>, AppError> {
    create_with(pool, mandate_id, cards, remaining_usd, false).await
}

/// Cards added after the first ones, at the pilot's decision to replan or
/// split (lot C7.5): the same copy of the request and the same bounds, at
/// the positions after the last. The mandate must already have cards.
pub async fn create_more(
    pool: &SqlitePool,
    mandate_id: &str,
    cards: &[NewCard],
    remaining_usd: f64,
) -> Result<Vec<Card>, AppError> {
    create_with(pool, mandate_id, cards, remaining_usd, true).await
}

async fn create_with(
    pool: &SqlitePool,
    mandate_id: &str,
    cards: &[NewCard],
    remaining_usd: f64,
    more: bool,
) -> Result<Vec<Card>, AppError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    create_in(&mut tx, mandate_id, cards, remaining_usd, more).await?;
    tx.commit().await.map_err(storage)?;
    list(pool, mandate_id).await
}

/// Cards added after the first ones, inside the caller's transaction: the
/// pilot's replan makes them, retires the card they replace and goes on in
/// that one transaction, so a cut leaves all of it or none.
pub async fn create_more_in(
    tx: &mut sqlx::transaction::Transaction<'_, sqlx_sqlite::Sqlite>,
    mandate_id: &str,
    cards: &[NewCard],
    remaining_usd: f64,
) -> Result<(), AppError> {
    create_in(tx, mandate_id, cards, remaining_usd, true).await
}

async fn create_in(
    tx: &mut sqlx::transaction::Transaction<'_, sqlx_sqlite::Sqlite>,
    mandate_id: &str,
    cards: &[NewCard],
    remaining_usd: f64,
    more: bool,
) -> Result<(), AppError> {
    check_cards(cards)?;
    check_total(cards, remaining_usd)?;
    let row = query(
        "SELECT request, status, mandate_json, questions_json FROM council_mandates WHERE id = ?",
    )
    .bind(mandate_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or_else(|| AppError::new("code_team_mandate_unknown", "There is no such mandate."))?;
    let status: String = row.get("status");
    let mandate: Option<String> = row.get("mandate_json");
    if mandate.is_none() || !SPLITTABLE.contains(&status.as_str()) {
        return Err(AppError::new(
            "code_team_mandate_not_issued",
            "A team splits a mandate the council issued, not one still being deliberated or already settled.",
        ));
    }
    let existing = query("SELECT 1 FROM code_team_tasks WHERE mandate_id = ? LIMIT 1")
        .bind(mandate_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?;
    if existing.is_some() != more {
        return Err(if more {
            AppError::new(
                "code_team_cards_missing",
                "A replan adds to the cards of a mandate that has some.",
            )
        } else {
            AppError::new(
                "code_team_cards_exist",
                "This mandate's cards are already made.",
            )
        });
    }
    let first: i64 = query(
        "SELECT COALESCE(MAX(position), -1) + 1 AS next FROM code_team_tasks WHERE mandate_id = ?",
    )
    .bind(mandate_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?
    .get("next");
    let request: String = row.get("request");
    let print = sha256_hex(&request);
    let questions: Vec<CouncilQuestionDto> = row
        .get::<Option<String>, _>("questions_json")
        .map(|json| serde_json::from_str(&json))
        .transpose()
        .map_err(|error| AppError::new("code_team_mandate_unreadable", error.to_string()))?
        .unwrap_or_default();
    let now = crate::db::repositories::timestamp();
    for (position, card) in cards.iter().enumerate() {
        let id = format!("task_{}", uuid::Uuid::new_v4().simple());
        let scope = serde_json::to_string(&card.scope)
            .map_err(|error| AppError::new("code_team_card_invalid", error.to_string()))?;
        query(
            "INSERT INTO code_team_tasks (id, mandate_id, position, request, request_sha256, title, objective, interface, check_kind, scope_json, budget_usd, created_at, updated_at)
             SELECT ?, id, ?, request, ?, ?, ?, ?, ?, ?, ?, ?, ? FROM council_mandates WHERE id = ?",
        )
        .bind(&id)
        .bind(first + i64::try_from(position).unwrap_or(i64::MAX))
        .bind(&print)
        .bind(&card.title)
        .bind(&card.objective)
        .bind(&card.interface)
        .bind(card.check_kind.as_str())
        .bind(&scope)
        .bind(card.budget_usd)
        .bind(&now)
        .bind(&now)
        .bind(mandate_id)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
        let mut seq = 0_i64;
        for question in &questions {
            seq += 1;
            let asked = seq;
            insert_log(
                tx,
                &id,
                seq,
                LogKind::Question,
                Author::Council,
                &question.question,
                None,
                &now,
            )
            .await?;
            if let Some(answer) = question
                .answer
                .as_deref()
                .filter(|answer| !answer.is_empty())
            {
                seq += 1;
                insert_log(
                    tx,
                    &id,
                    seq,
                    LogKind::Answer,
                    Author::Person,
                    answer,
                    Some(asked),
                    &now,
                )
                .await?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_log(
    tx: &mut sqlx::transaction::Transaction<'_, sqlx_sqlite::Sqlite>,
    task: &str,
    seq: i64,
    kind: LogKind,
    author: Author,
    text: &str,
    answers: Option<i64>,
    now: &str,
) -> Result<(), AppError> {
    query("INSERT INTO code_team_task_log (task_id, seq, kind, author, text, answers, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(task)
        .bind(seq)
        .bind(kind.as_str())
        .bind(author.as_str())
        .bind(text)
        .bind(answers)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    Ok(())
}

/// Appends one row to `task_id`'s log, at the next number. An answer names
/// a question of the same card not yet answered.
pub async fn append(
    pool: &SqlitePool,
    task_id: &str,
    kind: LogKind,
    author: Author,
    text: &str,
    answers: Option<i64>,
) -> Result<LogEntry, AppError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let entry = append_in(&mut tx, task_id, kind, author, text, answers).await?;
    tx.commit().await.map_err(storage)?;
    Ok(entry)
}

/// [`append`] inside the caller's transaction, which commits it.
pub async fn append_in(
    tx: &mut sqlx::transaction::Transaction<'_, sqlx_sqlite::Sqlite>,
    task_id: &str,
    kind: LogKind,
    author: Author,
    text: &str,
    answers: Option<i64>,
) -> Result<LogEntry, AppError> {
    if text.trim().is_empty() || text.chars().count() > MAX_LOG_CHARS {
        return Err(AppError::new(
            "code_team_log_invalid",
            "A log entry holds 1 to 8000 characters.",
        ));
    }
    let exists = query("SELECT 1 FROM code_team_tasks WHERE id = ?")
        .bind(task_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?;
    if exists.is_none() {
        return Err(AppError::new(
            "code_team_task_unknown",
            "There is no such task card.",
        ));
    }
    match (kind, answers) {
        (LogKind::Question, None) => {}
        (LogKind::Answer, Some(question)) => {
            let asked = query("SELECT 1 FROM code_team_task_log WHERE task_id = ? AND seq = ? AND kind = 'question'")
                .bind(task_id)
                .bind(question)
                .fetch_optional(&mut **tx)
                .await
                .map_err(storage)?;
            let answered =
                query("SELECT 1 FROM code_team_task_log WHERE task_id = ? AND answers = ?")
                    .bind(task_id)
                    .bind(question)
                    .fetch_optional(&mut **tx)
                    .await
                    .map_err(storage)?;
            if asked.is_none() || answered.is_some() {
                return Err(AppError::new(
                    "code_team_log_invalid",
                    "An answer answers a question of this card that has no answer yet.",
                ));
            }
        }
        _ => {
            return Err(AppError::new(
                "code_team_log_invalid",
                "A question answers nothing, and an answer names its question.",
            ))
        }
    }
    let next: i64 =
        query("SELECT COALESCE(MAX(seq), 0) + 1 AS next FROM code_team_task_log WHERE task_id = ?")
            .bind(task_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?
            .get("next");
    let now = crate::db::repositories::timestamp();
    insert_log(tx, task_id, next, kind, author, text, answers, &now).await?;
    Ok(LogEntry {
        seq: next,
        kind: kind.as_str().to_string(),
        author: author.as_str().to_string(),
        text: text.to_string(),
        answers,
        created_at: now,
    })
}

/// Adds `usd` to what `task_id` cost; returns what it spent and its budget.
pub async fn add_spend(pool: &SqlitePool, task_id: &str, usd: f64) -> Result<(f64, f64), AppError> {
    if !usd.is_finite() || usd < 0.0 {
        return Err(AppError::new(
            "code_team_spend_invalid",
            "A cost is a positive amount.",
        ));
    }
    let row = query(
        "UPDATE code_team_tasks SET spent_usd = spent_usd + ?, updated_at = ? WHERE id = ? RETURNING spent_usd, budget_usd",
    )
    .bind(usd)
    .bind(crate::db::repositories::timestamp())
    .bind(task_id)
    .fetch_optional(pool)
    .await
    .map_err(storage)?
    .ok_or_else(|| AppError::new("code_team_task_unknown", "There is no such task card."))?;
    Ok((row.get("spent_usd"), row.get("budget_usd")))
}

/// `mandate_id`'s cards in order, each with its log.
pub async fn list(pool: &SqlitePool, mandate_id: &str) -> Result<Vec<Card>, AppError> {
    let rows = query("SELECT * FROM code_team_tasks WHERE mandate_id = ? ORDER BY position")
        .bind(mandate_id)
        .fetch_all(pool)
        .await
        .map_err(storage)?;
    let mut cards = Vec::with_capacity(rows.len());
    for row in rows {
        let id: String = row.get("id");
        let log = query("SELECT * FROM code_team_task_log WHERE task_id = ? ORDER BY seq")
            .bind(&id)
            .fetch_all(pool)
            .await
            .map_err(storage)?
            .into_iter()
            .map(|entry| LogEntry {
                seq: entry.get("seq"),
                kind: entry.get("kind"),
                author: entry.get("author"),
                text: entry.get("text"),
                answers: entry.get("answers"),
                created_at: entry.get("created_at"),
            })
            .collect();
        cards.push(Card {
            id,
            mandate_id: row.get("mandate_id"),
            position: row.get("position"),
            request: row.get("request"),
            request_sha256: row.get("request_sha256"),
            title: row.get("title"),
            objective: row.get("objective"),
            interface: row.get("interface"),
            check_kind: row.get("check_kind"),
            scope: serde_json::from_str(&row.get::<String, _>("scope_json")).unwrap_or_default(),
            budget_usd: row.get("budget_usd"),
            spent_usd: row.get("spent_usd"),
            status: row.get("status"),
            log,
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        });
    }
    Ok(cards)
}

#[cfg(test)]
#[path = "cards_tests.rs"]
mod tests;
