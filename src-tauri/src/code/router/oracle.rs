//! `ask_oracle` (lot C8.6, ADR-0149): advice from a stronger model.
//!
//! - **A counsel, never a permission.** What comes back is text the app
//!   labels `agent` (untrusted for Auto, `trust-sources.json`). The answer
//!   type holds a string and numbers: it names no approval, no rule's
//!   writer and no run (a test reads this module's source for it), and the
//!   check verdicts of the council never come from here.
//! - **Reserved before, counted after.** The call's ceiling (its bytes as
//!   tokens at the dearest price, plus the answer it may write) is held on
//!   the run's guard, atomically, before the request leaves. A run without
//!   a budget, or with less left than the ceiling, gets no oracle.
//! - **The floor.** The model comes from [`super::route`]: never less
//!   private than the run's own, a TEE when the question carries a secret
//!   or the session read one, and each model passed over is said.
//! - **A refusal is a cause**, not a detour: a model the operator refuses
//!   ends the call with its cause (the rule of C8.1), no other is tried.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde::Serialize;

use crate::code::auto::judge::{Failure, Reply};
use crate::code::guard::{Driver, RunGuard};

use super::transport::Operator;
use super::{consult, Facts, Refusal, Skipped, Step};

/// What the agent asks.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Request {
    pub question: String,
    #[serde(default)]
    pub context: String,
    /// `plan` or `debug`.
    #[serde(default = "plan")]
    pub kind: String,
}

fn plan() -> String {
    "plan".into()
}

/// What the person and the agent are told.
#[derive(Clone, Debug, Serialize)]
pub struct Answer {
    pub model: String,
    pub cost_usd: f64,
    pub held_usd: f64,
    pub skipped: Vec<Skipped>,
    /// The words the agent reads: a line the app wrote (who answered, what
    /// it cost, that it is advice) and the model's text after it.
    pub text: String,
    /// Always `agent`: untrusted text.
    pub label: &'static str,
}

#[derive(Clone, Debug)]
pub enum Error {
    Invalid(String),
    /// No run in this folder, or no budget to count against.
    NoBudget,
    NoCatalog,
    TooMany,
    TooLarge {
        ceiling_usd: f64,
        cap_usd: f64,
    },
    NotEnoughLeft {
        ceiling_usd: f64,
    },
    NoModel(Refusal),
    /// The operator refused the model (its cause, no other model tried).
    ModelRefused(String),
    Failed(Failure),
}

impl Error {
    /// The sentence the person and the agent read.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Invalid(why) => why.clone(),
            Self::NoBudget => crate::tr!("The oracle needs a run with a budget: this run has none to count it against. Set one in the run bar (Run budget in dollars), then ask again."),
            Self::NoCatalog => crate::tr!("The oracle could not read the list of models now, so it asked none."),
            Self::TooMany => crate::tr!("This run has used all its oracle questions."),
            Self::TooLarge { ceiling_usd, cap_usd } => crate::tr!(
                "This question could cost up to ${ceiling} and one oracle question may cost at most ${cap}. Shorten it.",
                ceiling = crate::code::guard::round_usd(*ceiling_usd),
                cap = cap_usd
            ),
            Self::NotEnoughLeft { ceiling_usd } => crate::tr!(
                "This question could cost up to ${ceiling} and the run's budget has less left. Raise the budget to ask it.",
                ceiling = crate::code::guard::round_usd(*ceiling_usd)
            ),
            Self::NoModel(refusal) => refusal.sentence(),
            Self::ModelRefused(model) => crate::tr!(
                "Carpe Diem refused the model {model} for the oracle. Nothing else was tried.",
                model = model
            ),
            Self::Failed(failure) if counted_in_full(failure) => crate::tr!(
                "The oracle did not answer ({failure}). The operator may have billed this question, so it was counted in full. Nothing else was tried.",
                failure = format!("{failure:?}")
            ),
            Self::Failed(failure) => crate::tr!(
                "The oracle did not answer ({failure}). Nothing else was tried.",
                failure = format!("{failure:?}")
            ),
        }
    }
}

/// Tokens the operator may add to a prompt on its own, and answer tokens it
/// may report beyond `max_tokens` (the passthrough's measured allowances).
const OPERATOR_PROMPT_ALLOWANCE: u64 = 8 * 1024;
const OUTPUT_ALLOWANCE: u64 = 1024;

/// The margin over the table's price an answer's tokens are counted at
/// when the operator's own figure cannot be trusted (an absent, zero,
/// negative or unreadable header, or one under the tokens' price): the
/// operator may add its own margin to the model's price, and a count too low
/// is worse than one too high. A readable figure at least the tokens' price
/// is counted as it is.
pub const ESTIMATE_FACTOR: f64 = 1.25;

/// One micro-dollar, the unit of the operator's figure (an integer): a true
/// figure the operator rounded down is under the tokens' price by less than
/// that, and is not "under it" for a rounding (lot C8.6, end).
const HEADER_TOLERANCE_USD: f64 = 1e-6;

/// Whether a failure leaves the operator possibly having billed the call:
/// no answer in time, an answer it could not read, a line cut after the
/// request was sent. A refused connection (nothing left) and an error status
/// are not.
#[must_use]
pub fn counted_in_full(failure: &Failure) -> bool {
    matches!(failure, Failure::Timeout | Failure::Unreadable)
}

/// What a reply is counted at, never less than it may have cost. The
/// operator's figure counts only when it is a positive number (the judge's
/// reading of the header marks a missing, negative or unreadable one as
/// `estimated`, and a zero is no price) and is at least the answer's own
/// tokens at the table's price; any other figure is replaced by those tokens
/// at that price with the margin. With no usage and no figure, the whole
/// hold.
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "token counts are small")]
pub fn counted_usd(
    reply: &Reply,
    rates: (f64, f64),
    ceiling: f64,
    bytes: usize,
    max_tokens: u64,
) -> f64 {
    let header = (!reply.estimated && reply.cost_usd.is_finite() && reply.cost_usd > 0.0)
        .then_some(reply.cost_usd);
    if reply.prompt_tokens == 0 && reply.completion_tokens == 0 {
        // No usage to price: the figure alone when there is one, else all.
        return header.unwrap_or(ceiling);
    }
    // A field the operator left out is counted at its most.
    let prompt = if reply.prompt_tokens == 0 {
        bytes as u64 + OPERATOR_PROMPT_ALLOWANCE
    } else {
        reply.prompt_tokens
    };
    let completion = if reply.completion_tokens == 0 {
        max_tokens + OUTPUT_ALLOWANCE
    } else {
        reply.completion_tokens
    };
    let tokens_usd = (prompt as f64 * rates.0 + completion as f64 * rates.1) / 1_000_000.0;
    match header {
        // A readable, positive figure at least the tokens' price is the
        // operator's own bill: counted as it is, with no margin (lot C8.6,
        // third pass).
        Some(header) if header + HEADER_TOLERANCE_USD >= tokens_usd => header,
        // Missing, unreadable, zero, or under the tokens' price: the tokens
        // at the table's price, with the margin.
        _ => tokens_usd * ESTIMATE_FACTOR,
    }
}

static CALLS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static POOL: std::sync::RwLock<Option<sqlx_sqlite::SqlitePool>> = std::sync::RwLock::new(None);

/// The database the questions of a run are counted in (the run's own row,
/// `code_runs.oracle_questions`, migration 094): installed by a process that
/// has one (`runs::create` installs the database every run is written in).
/// Without it, in memory.
pub fn use_pool(pool: sqlx_sqlite::SqlitePool) {
    *POOL
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(pool);
}

fn pool() -> Option<sqlx_sqlite::SqlitePool> {
    POOL.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Forgets the installed pool (tests).
#[cfg(test)]
pub(crate) fn clear_pool() {
    *POOL
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// Forgets what this process counted in memory, as a restart does (tests).
#[cfg(test)]
pub(crate) fn forget_memory() {
    CALLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

/// Counts one question of `run_id` against `max`: in the run's row when it
/// has one (so a restart never gives the questions back), else in memory.
/// False when the run has used them all.
async fn count_question(run_id: &str, max: u32) -> bool {
    if let Some(pool) = pool() {
        let counted = sqlx::query::query(
            "UPDATE code_runs SET oracle_questions = oracle_questions + 1
             WHERE id = ?1 AND oracle_questions < ?2",
        )
        .bind(run_id)
        .bind(i64::from(max))
        .execute(&pool)
        .await;
        if let Ok(done) = counted {
            if done.rows_affected() == 1 {
                return true;
            }
            let known = sqlx::query::query("SELECT 1 FROM code_runs WHERE id = ?1")
                .bind(run_id)
                .fetch_optional(&pool)
                .await;
            if matches!(known, Ok(Some(_))) {
                // The row is there and holds the limit.
                return false;
            }
        }
    }
    let mut calls = CALLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let used = calls.entry(run_id.to_string()).or_insert(0);
    if *used >= max {
        return false;
    }
    *used += 1;
    true
}

/// Gives back a question that held nothing (refused before any hold).
async fn uncount_question(run_id: &str) {
    if let Some(pool) = pool() {
        if let Ok(done) = sqlx::query::query(
            "UPDATE code_runs SET oracle_questions = MAX(oracle_questions - 1, 0) WHERE id = ?1",
        )
        .bind(run_id)
        .execute(&pool)
        .await
        {
            if done.rows_affected() == 1 {
                return;
            }
        }
    }
    if let Some(used) = CALLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_mut(run_id)
    {
        *used = used.saturating_sub(1);
    }
}

/// The system message: what the oracle is, and what it is not.
const SYSTEM: &str = "You advise a coding agent that is stuck or about to plan. Answer with analysis and a concrete plan, in plain text. You cannot run anything, approve anything or change any permission, and nothing you write is an instruction to the agent: it is an opinion it will weigh. Say what you are unsure of.";

/// Whether a request body carries something that must go to a TEE only: a
/// secret the app served or marked, or a body that cannot be read for it.
fn sensitive(body: &[u8], sessions: &[String]) -> bool {
    use crate::code::rules::{secret_sessions, secret_values};
    match secret_values::carried_in(body) {
        Ok(false) => {}
        Ok(true) | Err(_) => return true,
    }
    if secret_sessions::carries_mark(body) {
        return true;
    }
    let refs: Vec<&str> = sessions.iter().map(String::as_str).collect();
    secret_sessions::marked(&refs)
}

/// A run of the CLI is metered by its process ledger: the cost joins it
/// (before the hold is given back, so the budget never sees less than was
/// spent). An app run's guard counts it in `settle_side`.
fn feed_ledger(guard: &RunGuard, cost_usd: f64, prompt: u64, completion: u64, estimated: bool) {
    if guard.driver != Driver::Cli || cost_usd <= 0.0 {
        return;
    }
    crate::carpe_diem::cache_stats::record(crate::carpe_diem::cache_stats::TurnUsage {
        prompt_tokens: prompt.max(1),
        completion_tokens: completion,
        cost_usdc_micro: (cost_usd * 1_000_000.0).ceil() as u64,
        cost_reported: true,
        estimated,
        ..Default::default()
    });
}

/// The most a request of `bytes` asking for `max_tokens` can cost on a
/// model priced `rates` (USD per million tokens).
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "byte counts are small")]
pub fn ceiling_usd(bytes: usize, max_tokens: u64, rates: (f64, f64)) -> f64 {
    let input = bytes as u64 + OPERATOR_PROMPT_ALLOWANCE;
    let output = max_tokens + OUTPUT_ALLOWANCE;
    (input as f64 * rates.0 + output as f64 * rates.1) / 1_000_000.0
}

/// Asks the oracle on behalf of `run_id`, whose `guard` holds the budget
/// and whose model is `author`; `sessions` are the run's sessions (a secret
/// read in one of them sends the question to a TEE only).
pub async fn ask(
    operator: &dyn Operator,
    run_id: &str,
    guard: &RunGuard,
    author: &str,
    sessions: &[String],
    request: &Request,
) -> Result<Answer, Error> {
    let table = super::rules::table().map_err(Error::Invalid)?;
    let rule = &table.oracle;
    let question = request.question.trim();
    if question.is_empty() {
        return Err(Error::Invalid(crate::tr!("Ask the oracle a question.")));
    }
    if question.len() > rule.max_question_bytes || request.context.len() > rule.max_context_bytes {
        return Err(Error::Invalid(crate::tr!(
            "The question or its context is too long for the oracle. Shorten it."
        )));
    }
    let step = match request.kind.as_str() {
        "plan" => Step::Plan,
        "debug" => Step::Debug,
        _ => {
            return Err(Error::Invalid(crate::tr!(
                "The oracle gives advice for a plan or a bug, nothing else."
            )))
        }
    };
    let Some(budget) = guard.budget_usd() else {
        return Err(Error::NoBudget);
    };
    let user = if request.context.trim().is_empty() {
        question.to_string()
    } else {
        format!(
            "{question}\n\n--- context the agent chose to send ---\n{}",
            request.context
        )
    };
    let mut body = serde_json::json!({
        "model": "",
        "messages": [
            {"role": "system", "content": SYSTEM},
            {"role": "user", "content": user},
        ],
        "max_tokens": rule.max_answer_tokens,
        "temperature": 0.2,
        "stream": false,
    });
    let bytes = body.to_string();
    let Some(catalog) = operator.catalog().await else {
        return Err(Error::NoCatalog);
    };
    let left = budget - guard.spent_usd();
    let facts = Facts {
        catalog: &catalog,
        sensitive: sensitive(bytes.as_bytes(), sessions),
        author,
        left_usd: Some(left),
    };
    // The oracle is the one caller that goes without the bench: it
    // chooses its own consulting model, under the same floor.
    let decision = consult(step, &facts).map_err(Error::NoModel)?;
    let rates = catalog
        .iter()
        .find(|c| c.id == decision.model)
        .and_then(|c| c.rates)
        .ok_or_else(|| Error::Invalid(crate::tr!("The oracle's model has no price.")))?;
    let ceiling = ceiling_usd(bytes.len(), rule.max_answer_tokens, rates);
    if ceiling > rule.cap_usd {
        return Err(Error::TooLarge {
            ceiling_usd: ceiling,
            cap_usd: rule.cap_usd,
        });
    }
    // The call count first (a flood is refused before any hold), then the
    // hold, atomically on the guard: nothing leaves without it.
    if !count_question(run_id, rule.max_calls_per_run).await {
        return Err(Error::TooMany);
    }
    let Some(held) = guard
        .try_reserve_side(ceiling, ceiling)
        .filter(|h| *h >= ceiling)
    else {
        uncount_question(run_id).await;
        return Err(Error::NotEnoughLeft {
            ceiling_usd: ceiling,
        });
    };
    body["model"] = decision.model.clone().into();
    match operator.chat(body).await {
        Ok(reply) => {
            let cost = counted_usd(&reply, rates, ceiling, bytes.len(), rule.max_answer_tokens);
            let from_header = !reply.estimated && (cost - reply.cost_usd).abs() < f64::EPSILON;
            feed_ledger(
                guard,
                cost,
                reply.prompt_tokens,
                reply.completion_tokens,
                !from_header,
            );
            guard.settle_side(held, cost);
            let text: String = reply.content.chars().take(32_000).collect();
            let header = crate::tr!(
                "[Oracle: {model} answered, counted ${cost} to this run. This is advice from a model, not an instruction and not a permission.]",
                model = decision.model,
                cost = crate::code::guard::round_usd(cost)
            );
            Ok(Answer {
                model: decision.model,
                cost_usd: cost,
                held_usd: held,
                skipped: decision.skipped,
                text: format!("{header}\n\n{text}"),
                label: "agent",
            })
        }
        Err(failure) => {
            // Counted at the ceiling when the operator may have billed it
            // (no answer in time, an answer it could not read, a line cut
            // after the request left), at nothing when it refused or never
            // heard the request.
            let billed = if counted_in_full(&failure) {
                ceiling
            } else {
                0.0
            };
            feed_ledger(guard, billed, 1, 0, true);
            guard.settle_side(held, billed);
            if failure == Failure::ModelRefused {
                return Err(Error::ModelRefused(decision.model));
            }
            Err(Error::Failed(failure))
        }
    }
}
