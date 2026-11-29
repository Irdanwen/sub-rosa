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

use crate::code::auto::judge::Failure;
use crate::code::guard::{Driver, RunGuard};

use super::transport::Operator;
use super::{route, Facts, Refusal, Skipped, Step};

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
            Self::NoBudget => crate::tr!("The oracle needs a run with a budget: this run has none to count it against."),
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

static CALLS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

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
    let decision = route(step, &facts).map_err(Error::NoModel)?;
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
    {
        let mut calls = CALLS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let used = calls.entry(run_id.to_string()).or_insert(0);
        if *used >= rule.max_calls_per_run {
            return Err(Error::TooMany);
        }
        *used += 1;
    }
    let Some(held) = guard
        .try_reserve_side(ceiling, ceiling)
        .filter(|h| *h >= ceiling)
    else {
        if let Some(used) = CALLS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_mut(run_id)
        {
            *used = used.saturating_sub(1);
        }
        return Err(Error::NotEnoughLeft {
            ceiling_usd: ceiling,
        });
    };
    body["model"] = decision.model.clone().into();
    match operator.chat(body).await {
        Ok(reply) => {
            let cost = if reply.cost_usd.is_finite() {
                reply.cost_usd.max(0.0)
            } else {
                ceiling
            };
            feed_ledger(
                guard,
                cost,
                reply.prompt_tokens,
                reply.completion_tokens,
                reply.estimated,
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
            // (no answer in time, an answer it could not read), at nothing
            // when it refused.
            let billed = match failure {
                Failure::Timeout | Failure::Unreadable => ceiling,
                _ => 0.0,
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
