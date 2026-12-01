//! Answering the pilot from the phone (lot C7.6, pass 2).
//!
//! A team's loop that asks the person waits on `answer:<card>`. The phone
//! reads the question in its mirror's digest (`ask`: the card's number, the
//! question's number, a text) and may answer it with a **phone turn** of its
//! own tool, [`super::ANSWER`], on the pattern of C6.3 and no other channel:
//! the same row, the same ECDSA signature by the approval key, a nonce and
//! an expiry, judged by this desk in `approvals::desk::settle`.
//!
//! What this desk takes from the gesture is its text and the two numbers of
//! its `call_id`. Everything else it reads from ITS OWN rows
//! ([`target`]): the run is this desk's, the loop of that run's mandate
//! waits on `answer:<that card>`, the question is the card's last and has no
//! answer yet. A gesture for another card, another question, a question
//! already answered (at the desk or by another phone) or a loop that goes on
//! is refused, and nothing advances.
//!
//! An accepted gesture does what the desk's own answer does and nothing
//! more: [`give`] records the answer on the card's log (`cards::append`,
//! author the person), then [`drive::resume_after_answer`] with its own
//! guards (a loop that waits on that answer, one conditional write). The
//! phone is told what became of it by an outcome row ([`super::OUTCOMES`]).

use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::{SqliteConnection, SqlitePool};

use super::desk::publish_outcome;
use crate::code::approvals::Refusal;
use crate::code::team::cards::{self, Author, LogKind};
use crate::code::team::orchestrator::drive::{self, Effects};
use crate::domain::types::AppError;

/// What this desk's loop says the gesture answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub mandate_id: String,
    pub task_id: String,
}

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_phone_failed", error.to_string())
}

/// The question `question` of the card at position `card` of the loop that
/// works for `run_id`, if the loop waits for exactly that answer. `Err` is
/// the refusal: the loop does not wait on that card (`NotOpen`), the
/// question is not the card's last (`CallMismatch`), it was answered
/// already (`NotOpen`), or the run has more than one such loop
/// (`RunMismatch`, never guessed).
pub(crate) async fn target(
    conn: &mut SqliteConnection,
    run_id: &str,
    card: i64,
    question: i64,
) -> Result<Result<Target, Refusal>, AppError> {
    let rows = query(
        "SELECT l.mandate_id, t.id AS task_id
         FROM code_runs r
         JOIN council_mandates cm ON cm.session_id = r.session_id
         JOIN code_team_loops l ON l.mandate_id = cm.id
         JOIN code_team_tasks t ON t.mandate_id = l.mandate_id AND t.position = ?2 - 1
         WHERE r.id = ?1
           AND r.id = (SELECT r2.id FROM code_runs r2 WHERE r2.session_id = cm.session_id
                       ORDER BY r2.created_at DESC, r2.id DESC LIMIT 1)
           AND l.status = 'waiting' AND l.waiting = 'answer:' || t.id",
    )
    .bind(run_id)
    .bind(card)
    .fetch_all(&mut *conn)
    .await
    .map_err(failed)?;
    let found = match rows.as_slice() {
        [] => return Ok(Err(Refusal::NotOpen)),
        [one] => Target {
            mandate_id: one.get("mandate_id"),
            task_id: one.get("task_id"),
        },
        _ => return Ok(Err(Refusal::RunMismatch)),
    };
    let last: Option<i64> = query(
        "SELECT MAX(seq) AS seq FROM code_team_task_log WHERE task_id = ?1 AND kind = 'question'",
    )
    .bind(&found.task_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(failed)?
    .get("seq");
    if last != Some(question) {
        return Ok(Err(Refusal::CallMismatch));
    }
    let answered = query("SELECT 1 FROM code_team_task_log WHERE task_id = ?1 AND answers = ?2")
        .bind(&found.task_id)
        .bind(question)
        .fetch_optional(&mut *conn)
        .await
        .map_err(failed)?
        .is_some();
    if answered {
        return Ok(Err(Refusal::NotOpen));
    }
    Ok(Ok(found))
}

/// The word the phone is told when its gesture was refused.
#[must_use]
pub(crate) fn refused_word(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::NotOpen | Refusal::RunMismatch | Refusal::CallMismatch => "not_answered:closed",
        _ => "not_answered:refused",
    }
}

/// An accepted answer: kept on the card, the phone told, the loop resumed.
/// The loop's resumption is [`drive::resume_after_answer`] itself, with its
/// own guards; an answer that cannot be kept (the question was answered
/// between the judgment and here) resumes nothing.
pub(crate) async fn give<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    run_id: &str,
    turn_id: &str,
    target: &Target,
    question: i64,
    text: &str,
) -> Option<drive::Drove> {
    let kept = cards::append(
        pool,
        &target.task_id,
        LogKind::Answer,
        Author::Person,
        text,
        Some(question),
    )
    .await;
    if let Err(error) = kept {
        tracing::warn!(code = %error.code, "code phone: an answer to the pilot was not kept");
        let word = if error.code == "code_team_log_invalid" {
            "not_answered:closed"
        } else {
            "not_answered:failed"
        };
        publish_outcome(pool, run_id, turn_id, word).await;
        return None;
    }
    publish_outcome(pool, run_id, turn_id, "answered").await;
    let drove = match drive::resume_after_answer(pool, fx, &target.mandate_id).await {
        Ok(drove) => Some(drove),
        Err(error) => {
            // The desk answered it first, or the loop went on: nothing to do.
            tracing::debug!(code = %error.code, "code phone: the loop was not resumed by the phone's answer");
            None
        }
    };
    let _ = crate::code::mirror::refresh_team(pool, &target.mandate_id).await;
    drove
}
