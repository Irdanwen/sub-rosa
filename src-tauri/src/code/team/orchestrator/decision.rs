//! The pilot's decision on a card the loop gave back (lot C7.5, pass 2, C1
//! to C5): a replan, a question for the person, or the end.
//!
//! A decision is ONE transaction, taken at its start, that begins by
//! claiming the wait it answers with a conditional write
//! (`WHERE status = 'waiting' AND waiting = ?`). Of two decisions made
//! together one claims it and the other finds the loop no longer waiting for
//! that: a stop is never undone by a replan in flight, a replan is never made
//! twice, and a cut anywhere inside leaves all of it or none (the cards made,
//! the card replaced, the loop running again, are one commit).
//!
//! What hands a card back after a question: the loop waits on
//! `answer:<card>`, the card stays paused. When the person's answer is
//! recorded, [`super::drive::resume_after_answer`] sets the loop running; the
//! plan reads the paused card and waits for the pilot again
//! (`decision:<card>`), now with the question and its answer in the card's
//! log. The pilot decides again: a replan, another question, or the end. A
//! question of the pilot never reopens the builder on its own.

use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::drive::{drive_held, exclusive, Drove, Effects};
use super::ledger;
use super::Status;
use crate::code::team::cards::{self, Author, LogKind};
use crate::domain::types::AppError;

/// The pilot's decision on a card the loop gave back.
pub enum Decision {
    /// New cards replace the card, a replan or a split.
    Replan {
        task_id: String,
        proposal: String,
    },
    /// A question for the person, put on the card's log.
    Ask {
        task_id: String,
        question: String,
    },
    Stop,
}

/// What a decision did, once committed.
pub(super) enum Applied {
    Stopped,
    Asked(String),
    Replanned,
}

fn not_waiting() -> AppError {
    AppError::new(
        "code_team_not_waiting",
        "The team is not waiting for a decision.",
    )
}

/// How strict a kind of check is: red then green, green then green, proof,
/// none. A word this build does not know is the strictest, so a card of a
/// later version is never replaced by a looser one.
fn strictness(kind: &str) -> u8 {
    match kind {
        "none" => 0,
        "proof" => 1,
        "green_green" => 2,
        _ => 3,
    }
}

/// Applies the pilot's decision. No reprise is given back: a card that used
/// its two is replaced by new cards, asked about, or the team stops.
pub async fn decide<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    mandate_id: &str,
    decision: Decision,
) -> Result<Drove, AppError> {
    let _alone = exclusive(mandate_id).await;
    let applied = ledger::retrying(|| apply(pool, mandate_id, &decision)).await?;
    Ok(match applied {
        Applied::Stopped => {
            super::drive::forget_roles_of(pool, mandate_id).await;
            Drove::Stopped("stopped".into())
        }
        Applied::Asked(task) => Drove::Waiting(format!("answer:{task}")),
        Applied::Replanned => drive_held(pool, fx, mandate_id).await,
    })
}

/// The one transaction of a decision.
pub(super) async fn apply(
    pool: &SqlitePool,
    mandate_id: &str,
    decision: &Decision,
) -> Result<Applied, AppError> {
    let mut tx = ledger::begin(pool).await?;
    let row = query("SELECT status, waiting, caps_json FROM code_team_loops WHERE mandate_id = ?")
        .bind(mandate_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(ledger::storage)?
        .ok_or_else(not_waiting)?;
    let waiting: String = row.get("waiting");
    if row.get::<String, _>("status") != Status::Waiting.as_str() {
        return Err(not_waiting());
    }
    let applied = match decision {
        Decision::Stop => {
            claim(&mut tx, mandate_id, &waiting, "stopped", "stopped").await?;
            ledger::close_lines_in(&mut tx, mandate_id).await?;
            Applied::Stopped
        }
        Decision::Ask { task_id, question } => {
            paused_card_of(&mut tx, mandate_id, task_id).await?;
            claim(
                &mut tx,
                mandate_id,
                &waiting,
                "waiting",
                &format!("answer:{task_id}"),
            )
            .await?;
            cards::append_in(
                &mut tx,
                task_id,
                LogKind::Question,
                Author::Lead,
                question,
                None,
            )
            .await?;
            Applied::Asked(task_id.clone())
        }
        Decision::Replan { task_id, proposal } => {
            let kind = paused_card_of(&mut tx, mandate_id, task_id).await?;
            let new = cards::parse_proposal(proposal)?;
            // A replacement is never weaker than what it replaces, nor than
            // the weakest the mandate held: the proposal is a model's text,
            // and a looser check would pass the work without the real gate.
            // The replaced card's strictness is at least the weakest the
            // mandate holds (the mandate's floor), so holding it holds both.
            let floor = strictness(&kind);
            if new
                .iter()
                .any(|fresh| strictness(fresh.check_kind.as_str()) < floor)
            {
                return Err(AppError::new(
                    "code_team_replan_weaker",
                    "A replacement card keeps a check at least as strict as the card it replaces.",
                ));
            }
            let caps: std::collections::BTreeMap<String, f64> =
                serde_json::from_str(&row.get::<String, _>("caps_json")).unwrap_or_default();
            let counted: f64 = query(
                "SELECT COALESCE(SUM(CASE WHEN state IN ('settled', 'answered') THEN cost_usd ELSE reserved_usd END), 0.0) AS counted
                 FROM code_team_lines WHERE mandate_id = ?",
            )
            .bind(mandate_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(ledger::storage)?
            .get("counted");
            let open: f64 = query(
                "SELECT COALESCE(SUM(budget_usd), 0.0) AS open FROM code_team_tasks
                 WHERE mandate_id = ? AND status NOT IN ('done', 'failed') AND id <> ?",
            )
            .bind(mandate_id)
            .bind(task_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(ledger::storage)?
            .get("open");
            let remaining = caps.values().sum::<f64>() - counted - open;
            claim(&mut tx, mandate_id, &waiting, "running", "").await?;
            cards::create_more_in(&mut tx, mandate_id, &new, remaining).await?;
            kill_point!("replan_after_create");
            query("UPDATE code_team_tasks SET status = 'failed', updated_at = ? WHERE id = ?")
                .bind(crate::db::repositories::timestamp())
                .bind(task_id)
                .execute(&mut *tx)
                .await
                .map_err(ledger::storage)?;
            kill_point!("replan_after_fail");
            Applied::Replanned
        }
    };
    tx.commit().await.map_err(ledger::storage)?;
    Ok(applied)
}

/// The card is of this mandate and paused: the kind of its check. A card of
/// another mandate, a missing one or one still at work is refused with the
/// same words, whichever the decision.
async fn paused_card_of(
    tx: &mut sqlx::transaction::Transaction<'static, sqlx_sqlite::Sqlite>,
    mandate_id: &str,
    task_id: &str,
) -> Result<String, AppError> {
    let card =
        query("SELECT status, check_kind FROM code_team_tasks WHERE id = ? AND mandate_id = ?")
            .bind(task_id)
            .bind(mandate_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(ledger::storage)?
            .ok_or_else(|| {
                AppError::new("code_team_task_unknown", "There is no such task card.")
            })?;
    if card.get::<String, _>("status") != "paused" {
        return Err(AppError::new(
            "code_team_not_paused",
            "Only a card the loop gave back is replaced.",
        ));
    }
    Ok(card.get("check_kind"))
}

/// Takes the wait this decision answers: the loop still waits for exactly
/// what it was read waiting for, and moves to `status` and `now_waiting`.
async fn claim(
    tx: &mut sqlx::transaction::Transaction<'static, sqlx_sqlite::Sqlite>,
    mandate_id: &str,
    waiting: &str,
    status: &str,
    now_waiting: &str,
) -> Result<(), AppError> {
    let done = query("UPDATE code_team_loops SET status = ?, waiting = ?, updated_at = ? WHERE mandate_id = ? AND status = 'waiting' AND waiting = ?")
        .bind(status)
        .bind(now_waiting)
        .bind(crate::db::repositories::timestamp())
        .bind(mandate_id)
        .bind(waiting)
        .execute(&mut **tx)
        .await
        .map_err(ledger::storage)?;
    if done.rows_affected() == 1 {
        Ok(())
    } else {
        Err(not_waiting())
    }
}
