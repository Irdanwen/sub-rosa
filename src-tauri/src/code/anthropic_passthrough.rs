//! The passthrough (lot C4.2, ADR-0128): a loopback `/v1/messages` route an
//! external engine (Claude Code, lot C4.3) points `ANTHROPIC_BASE_URL` at,
//! relayed to Carpe Diem with the person's `cdm_` key, called directly as
//! ADR-0008 does and never through the sidecar (ADR-0027: nothing in
//! `june-api/`).
//!
//! Every gate fails closed:
//!
//! - **Who.** A connection says who it is within [`HEAD_DEADLINE`], before
//!   it takes one of the [`CONNECTIONS`] places; the waiting room before
//!   that is bounded too ([`WAITING_CONNECTIONS`]), and a full room makes
//!   way for a newcomer by closing the connection that has waited longest
//!   without sending its head, never one that has. A request names its run
//!   by the token [`open_run`] issued (`Authorization: Bearer` or
//!   `x-api-key`), compared in constant time; the run is read from the
//!   app's own registry, never from the request. No token, a wrong one, a
//!   closed run, a browser (`Origin`), or a `Host` other than this port's:
//!   refused before the body is read. The key, read once per run, is
//!   attached to the upstream request only; no answer carries the
//!   operator's words, so the key cannot go back in any spelling.
//! - **What.** The body is reduced to a closed list (`body::filter`):
//!   nothing the operator bills outside tokens passes, so a request's
//!   ceiling is meant to be a maximum. Only text models of Carpe Diem's catalog
//!   with published prices and limits pass, compared exactly; `max_tokens`
//!   above the model's output limit is refused. A catalog that cannot be
//!   read refuses every request.
//! - **How much.** A request reserves its ceiling under the run's lock and
//!   against the balance before it is relayed; the reservation never falls
//!   while the answer can grow, and is released once the real cost is
//!   counted. During a stream the running estimate cuts an answer that goes
//!   past its ceiling and the budget, with an error frame the engine reads.
//! - **Counting.** Each answer's usage is read as it passes, cache reads and
//!   writes included; what is counted is the larger of that usage priced
//!   and the operator's `x-carpe-cost-usdc-micro` when it sends one. An
//!   answer cut, with an error frame, no usage, an absurd one or an
//!   unreadable cost header counts its ceiling (or what was announced and
//!   seen, if more), with a log line. A price that changes during a run
//!   counts at the higher of the two.
//!
//! Each call is one row of the egress ledger (host, run, bytes, status,
//! model); its tokens are in the run's [`PassStats`] and in the log line.

mod body;
mod meter;
mod room;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use meter::Meter;
pub use meter::{Outcome, Rates, Unmetered, Usage};
use room::{Room, Seat};

use crate::redacted::Redacted;

/// The fast model an engine uses for its small requests (titles,
/// summaries), unless the run names another: Carpe Diem's cheapest Claude,
/// which speaks `/v1/messages` natively (measured 2026-11-14).
pub const DEFAULT_SMALL_FAST_MODEL: &str = "claude-haiku-5-5";
/// What a run keeps in reserve on the balance unless it names another: a
/// request is refused when the balance would fall to it. The lowest of the
/// low-balance thresholds offered in Settings (50 credits).
pub const DEFAULT_LOW_BALANCE_USD: f64 = 0.50;
/// The largest request relayed (Anthropic's own limit).
pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
/// Authenticated connections held at once, from the token to the end of
/// the answer; past it, an authenticated request waits for a place.
pub const CONNECTIONS: usize = 16;
/// Connections still sending their head, held at once; past it, the one
/// that has waited longest is closed to make way. Each waits at most
/// [`HEAD_DEADLINE`].
pub const WAITING_CONNECTIONS: usize = 64;
/// How long the operator's catalog and prices are trusted; never past the
/// next 00:00 UTC, when the operator's multiplier changes.
pub const CATALOG_FRESH: Duration = Duration::from_secs(15 * 60);
/// How long a balance reading is trusted without a fresher one.
pub const BALANCE_FRESH: Duration = Duration::from_secs(60);
/// A connection that has not sent its head within this is closed.
pub const HEAD_DEADLINE: Duration = Duration::from_secs(2);
/// A client that does not take a chunk within this is cut.
pub const WRITE_DEADLINE: Duration = Duration::from_secs(30);
const BODY_DEADLINE: Duration = Duration::from_secs(60);
const MAX_HEAD_BYTES: usize = 32 * 1024;
/// An answer may take long (a large reply, a slow model), never forever.
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const CATALOG_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ERROR_BODY: usize = 64 * 1024;
/// How long closing a run waits for its answers under way to be counted.
const CLOSE_WAIT: Duration = Duration::from_secs(10);
/// The `anthropic-version` sent when the engine sends none.
const ANTHROPIC_VERSION: &str = "2023-06-01";

// ---------------------------------------------------------------------------
// Refusals, in the Anthropic error shape, every sentence the app's own
// ---------------------------------------------------------------------------

/// A request not relayed, or cut: the HTTP status, Anthropic's error type,
/// and the sentence the engine shows. Never the operator's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub message: String,
    /// Seconds before trying again, from the operator.
    pub retry_after: Option<u64>,
}

impl Refusal {
    fn new(status: u16, kind: &'static str, message: String) -> Self {
        Self {
            status,
            kind,
            message,
            retry_after: None,
        }
    }

    fn body(&self) -> serde_json::Value {
        json!({"type": "error", "error": {"type": self.kind, "message": self.message}})
    }

    fn unauthorized() -> Self {
        Self::new(
            401,
            "authentication_error",
            crate::tr!("This run's token is missing or no longer valid."),
        )
    }

    fn forbidden() -> Self {
        Self::new(
            403,
            "permission_error",
            crate::tr!("This address only answers the engine of a run on this computer."),
        )
    }

    fn not_found() -> Self {
        Self::new(
            404,
            "not_found_error",
            crate::tr!("This address does not exist."),
        )
    }

    fn invalid(message: String) -> Self {
        Self::new(400, "invalid_request_error", message)
    }

    fn budget(budget_usd: f64) -> Self {
        Self::new(
            402,
            "billing_error",
            crate::tr!(
                "This run has reached its budget of {budget}. Raise the run budget to continue.",
                budget = dollars(budget_usd)
            ),
        )
    }

    fn closed() -> Self {
        Self::new(403, "permission_error", crate::tr!("This run has ended."))
    }

    fn catalog_unreadable() -> Self {
        Self::new(
            529,
            "overloaded_error",
            crate::tr!(
                "The list of Carpe Diem's models could not be read, so nothing was sent. Try again in a moment."
            ),
        )
    }

    fn unknown_model(model: &str) -> Self {
        Self::new(
            404,
            "not_found_error",
            crate::tr!(
                "The model {model} is not one this run may use. Choose a text model from Carpe Diem's catalog.",
                model = model
            ),
        )
    }

    fn no_key() -> Self {
        Self::new(
            403,
            "permission_error",
            crate::tr!("No Carpe Diem key is stored yet. Add yours in Settings, then try again."),
        )
    }

    fn unavailable() -> Self {
        Self::new(
            500,
            "api_error",
            crate::tr!("Carpe Diem could not answer this request. Try again in a moment."),
        )
    }

    fn of(rejection: body::Rejection) -> Self {
        Self::invalid(match rejection {
            body::Rejection::NotJson => crate::tr!("The request body is not valid JSON."),
            body::Rejection::NoModel => crate::tr!("This request needs a model."),
            body::Rejection::NoMaxTokens => {
                crate::tr!("This request needs a positive max_tokens.")
            }
            body::Rejection::ExternalSource => crate::tr!(
                "This request reads a document or an image from an address, which this run cannot count. Attach it instead."
            ),
            body::Rejection::UnreadableMedia => crate::tr!(
                "This request carries an image or a document whose size this run cannot read, so it cannot count it. Attach a PNG, JPEG, GIF, WebP or PDF instead."
            ),
            body::Rejection::Pdf => crate::tr!(
                "PDFs do not pass through the external engine. Convert the PDF to text."
            ),
            body::Rejection::UnknownBlock => crate::tr!(
                "This request carries a kind of content this run cannot count. Send text, images and PDF documents only."
            ),
        })
    }

    /// A request whose most it can cost does not fit what the budget has
    /// left: nothing was spent on it, and the sentence says so.
    fn ceiling(ceiling_usd: f64, left_usd: f64) -> Self {
        Self::new(
            402,
            "billing_error",
            crate::tr!(
                "This request may cost up to {cost}, more than what is left of this run's budget ({left}). Raise the run budget.",
                cost = precise_dollars(ceiling_usd),
                left = precise_dollars(left_usd.max(0.0))
            ),
        )
    }
}

fn dollars(value: f64) -> String {
    format!("${value:.2}")
}

/// Dollars with the cents that tell two small amounts apart.
fn precise_dollars(value: f64) -> String {
    if value < 1.0 {
        format!("${value:.4}")
    } else {
        format!("${value:.2}")
    }
}

/// An operator's error status, as the engine reads it: always a sentence
/// the app wrote. The operator's body is never handed on, so the key cannot
/// go back in it, in any spelling. The fatal ones (402, 403, 410, 451) are
/// never a status the engine retries.
fn upstream_refusal(status: u16, retry_after: Option<u64>) -> Refusal {
    let mut refusal = match status {
        401 | 403 => Refusal::new(
            403,
            "permission_error",
            crate::tr!(
                "Carpe Diem refused the app's key. Check your key in Settings, then try again."
            ),
        ),
        402 => Refusal::new(
            402,
            "billing_error",
            crate::tr!(
                "Your Carpe Diem balance is too low for this request. Add credits, then try again."
            ),
        ),
        404 => Refusal::new(
            404,
            "not_found_error",
            crate::tr!("Carpe Diem does not know this model or this address."),
        ),
        410 => Refusal::new(
            403,
            "permission_error",
            crate::tr!("Carpe Diem can no longer serve this request."),
        ),
        413 => Refusal::new(
            413,
            "request_too_large",
            crate::tr!("This request is too large to send. Shorten it, then try again."),
        ),
        429 => Refusal::new(
            429,
            "rate_limit_error",
            crate::tr!(
                "Carpe Diem is receiving too many requests right now. Try again in a moment."
            ),
        ),
        451 => Refusal::new(
            403,
            "permission_error",
            crate::tr!(
                "Carpe Diem is not available from the country your connection comes from. Nothing was sent."
            ),
        ),
        503 => Refusal {
            status: 529,
            kind: "overloaded_error",
            ..Refusal::unavailable()
        },
        500..=599 => Refusal::unavailable(),
        // 400 and every other refusal: not retried.
        _ => Refusal::invalid(crate::tr!(
            "Carpe Diem refused this request as it was written."
        )),
    };
    if refusal.status == 429 || refusal.status == 529 {
        refusal.retry_after = retry_after;
    }
    refusal
}

/// What of an operator's error body reaches the local log: its `code`, if
/// it is a plain code, never its words.
fn logged_code(body: &[u8]) -> String {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value.get("code")?.as_str().map(str::to_string))
        .filter(|code| {
            !code.is_empty()
                && code.len() <= 40
                && code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        })
        .unwrap_or_else(|| "-".into())
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

/// What a run asks of the passthrough when it opens.
#[derive(Clone, Debug)]
pub struct OpenRun {
    pub run_id: String,
    /// The engine's main model.
    pub model: String,
    /// The engine's fast model (`ANTHROPIC_SMALL_FAST_MODEL`);
    /// [`DEFAULT_SMALL_FAST_MODEL`] when none.
    pub small_fast_model: Option<String>,
    /// The run budget, in dollars; the app's default when none.
    pub budget_usd: Option<f64>,
    /// The balance kept in reserve; [`DEFAULT_LOW_BALANCE_USD`] when none.
    pub low_balance_usd: Option<f64>,
}

/// What an engine is handed to reach the passthrough.
#[derive(Debug)]
pub struct Grant {
    pub run_id: String,
    pub base_url: String,
    pub token: Redacted<String>,
    pub model: String,
    pub small_fast_model: String,
    /// The main model's `max_completion_tokens` (lot C4.3: Claude Code's
    /// `CLAUDE_CODE_MAX_OUTPUT_TOKENS`, ADR-0128 third addendum).
    pub max_output: u64,
}

impl Grant {
    /// The variables the engine is started with (C4.3): its base, its run
    /// token, and its models, every alias it may fall back on included, so
    /// that it never asks for a model the passthrough refuses.
    #[must_use]
    pub fn engine_env(&self) -> Vec<(&'static str, String)> {
        vec![
            ("ANTHROPIC_BASE_URL", self.base_url.clone()),
            ("ANTHROPIC_AUTH_TOKEN", self.token.expose_str().to_string()),
            ("ANTHROPIC_MODEL", self.model.clone()),
            ("ANTHROPIC_DEFAULT_OPUS_MODEL", self.model.clone()),
            ("ANTHROPIC_DEFAULT_SONNET_MODEL", self.model.clone()),
            ("ANTHROPIC_SMALL_FAST_MODEL", self.small_fast_model.clone()),
            (
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                self.small_fast_model.clone(),
            ),
        ]
    }
}

/// What the passthrough counted for one run: its cache measure included.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PassStats {
    /// Requests relayed.
    pub requests: u64,
    /// Requests refused before the call (budget, balance, model, catalog).
    pub refused: u64,
    /// Answers counted at their ceiling (cut, no usage, an error frame, an
    /// absurd usage).
    pub ceiling_counted: u64,
    /// Answers cut for the budget or because the run closed.
    pub cut_for_budget: u64,
    /// Answers the operator sent no cost header for: counted from their
    /// usage alone.
    pub cost_unreported: u64,
    /// Of the refused, those whose most they could cost did not fit what
    /// the budget had left, nothing spent on them.
    pub ceiling_refused: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub spent_usd: f64,
    pub budget_usd: f64,
}

impl PassStats {
    /// Share of input tokens read from the cache, 0.0 to 1.0; `None`
    /// before any input was counted.
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "a ratio of token counts does not need u64 precision"
    )]
    pub fn hit_ratio(&self) -> Option<f64> {
        let all = self
            .input_tokens
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_creation_tokens);
        (all > 0).then(|| self.cache_read_tokens as f64 / all as f64)
    }
}

/// The operator root (`…/api/operator`) and the key a run reaches it with,
/// read once when the run opens.
#[derive(Clone, Debug)]
struct Credential {
    root: String,
    key: Redacted<String>,
}

/// One run the passthrough serves.
#[derive(Debug)]
pub struct PassRun {
    pub run_id: String,
    token: Redacted<String>,
    credential: Credential,
    low_balance_usd: f64,
    closed: AtomicBool,
    /// The dearest price seen for each model since the run opened.
    prices: Mutex<HashMap<String, Rates>>,
    state: Mutex<RunState>,
}

#[derive(Debug, Default)]
struct RunState {
    budget_usd: f64,
    spent_usd: f64,
    /// What every answer under way holds, by request.
    in_flight: HashMap<u64, f64>,
    next_request: u64,
    stats: PassStats,
}

impl RunState {
    fn committed(&self) -> f64 {
        self.spent_usd + self.in_flight.values().sum::<f64>()
    }
}

impl PassRun {
    fn lock(&self) -> std::sync::MutexGuard<'_, RunState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn refuse(&self) {
        self.lock().stats.refused += 1;
    }

    /// `model`'s price for this request: the dearer of today's line and
    /// every line seen since the run opened.
    fn price(&self, model: &str, current: Rates) -> Rates {
        let mut prices = self
            .prices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rates = prices
            .get(model)
            .map_or(current, |seen| seen.dearer(current));
        prices.insert(model.to_string(), rates);
        rates
    }

    /// A request may start only when the most it can cost (`ceiling_usd`)
    /// fits within the budget with what was counted and what every answer
    /// in flight holds. It reserves that ceiling, under the same lock,
    /// until it is settled: concurrent requests can never overspend
    /// together.
    fn begin(&self, ceiling_usd: f64) -> Result<u64, Refusal> {
        let mut state = self.lock();
        if self.is_closed() {
            state.stats.refused += 1;
            return Err(Refusal::closed());
        }
        let committed = state.committed();
        if committed >= state.budget_usd {
            state.stats.refused += 1;
            return Err(Refusal::budget(state.budget_usd));
        }
        // Under the budget, but this request's most does not fit what is
        // left: a refusal of its own, counted apart, its sentence true.
        if !ceiling_usd.is_finite() || committed + ceiling_usd > state.budget_usd {
            state.stats.refused += 1;
            state.stats.ceiling_refused += 1;
            return Err(Refusal::ceiling(ceiling_usd, state.budget_usd - committed));
        }
        state.next_request += 1;
        let id = state.next_request;
        state.in_flight.insert(id, ceiling_usd);
        Ok(id)
    }

    /// A request refused after it began (balance, upstream): it costs
    /// nothing and holds nothing.
    fn abandon(&self, id: u64, refused: bool) {
        let mut state = self.lock();
        state.in_flight.remove(&id);
        if refused {
            state.stats.refused += 1;
        }
    }

    /// What request `id` holds now. It never falls under its ceiling while
    /// the answer can still grow, and rises with an estimate above it (an
    /// answer longer than it said): whether the run is still within its
    /// budget with it.
    fn running(&self, id: u64, reserved_usd: f64) -> bool {
        let mut state = self.lock();
        state.in_flight.insert(id, reserved_usd);
        state.committed() <= state.budget_usd
    }

    /// Request `id` ended: what it cost is counted.
    fn settle(&self, id: u64, cost_usd: f64, usage: Option<Usage>, cut: bool, unreported: bool) {
        let mut state = self.lock();
        state.in_flight.remove(&id);
        state.spent_usd += cost_usd;
        let stats = &mut state.stats;
        stats.requests += 1;
        match usage {
            Some(usage) => {
                stats.input_tokens = stats.input_tokens.saturating_add(usage.input);
                stats.output_tokens = stats.output_tokens.saturating_add(usage.output);
                stats.cache_read_tokens = stats.cache_read_tokens.saturating_add(usage.cache_read);
                stats.cache_creation_tokens = stats
                    .cache_creation_tokens
                    .saturating_add(usage.cache_creation);
            }
            None => stats.ceiling_counted += 1,
        }
        if cut {
            stats.cut_for_budget += 1;
        }
        if unreported {
            stats.cost_unreported += 1;
        }
    }

    fn budget_usd(&self) -> f64 {
        self.lock().budget_usd
    }

    fn in_flight(&self) -> usize {
        self.lock().in_flight.len()
    }

    /// What the run counted, and its cache measure. Anything still held by
    /// an answer under way counts as spent: a figure that is low is never
    /// shown.
    #[must_use]
    pub fn stats(&self) -> PassStats {
        let state = self.lock();
        PassStats {
            spent_usd: crate::code::guard::round_usd(state.committed()),
            budget_usd: state.budget_usd,
            ..state.stats
        }
    }
}

/// A budget the run accepts: above zero, at most the CLI's ceiling.
fn valid_budget(budget_usd: f64) -> Result<f64, Refusal> {
    if budget_usd.is_finite()
        && budget_usd > 0.0
        && budget_usd <= crate::code::guard::MAX_BUDGET_USD
    {
        Ok(budget_usd)
    } else {
        Err(Refusal::invalid(crate::tr!(
            "Choose a run budget above zero and at most {max}.",
            max = dollars(crate::code::guard::MAX_BUDGET_USD)
        )))
    }
}

// ---------------------------------------------------------------------------
// The catalog
// ---------------------------------------------------------------------------

/// A model the passthrough relays: its prices and its limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Model {
    pub rates: Rates,
    /// The most output it gives (`max_completion_tokens`).
    pub max_output: u64,
    /// Its context (`context_length`).
    pub context: u64,
}

impl Model {
    /// The most any request to this model can cost: its whole context at
    /// the dearest input price, its whole output.
    #[must_use]
    pub fn most_usd(&self) -> f64 {
        self.rates.ceiling_usd(self.context, self.max_output, true)
    }

    /// A usage held to what this model can produce: a running estimate
    /// built on an impossible announcement stays bounded.
    #[must_use]
    pub fn clamp(&self, usage: Usage) -> Usage {
        let input_limit = self
            .context
            .saturating_add(meter::OPERATOR_PROMPT_ALLOWANCE);
        Usage {
            input: usage.input.min(input_limit),
            output: usage
                .output
                .min(self.max_output.saturating_add(meter::OUTPUT_ALLOWANCE)),
            cache_read: usage.cache_read.min(input_limit),
            cache_creation: usage.cache_creation.min(input_limit),
            cache_creation_1h: usage.cache_creation_1h.min(input_limit),
        }
    }

    /// Whether an announced usage is one this model can produce.
    #[must_use]
    pub fn possible(&self, usage: Usage) -> bool {
        usage.output <= self.max_output.saturating_add(meter::OUTPUT_ALLOWANCE)
            && usage.all_input()
                <= self
                    .context
                    .saturating_add(meter::OPERATOR_PROMPT_ALLOWANCE)
    }
}

/// The models the passthrough relays.
pub type Catalog = HashMap<String, Model>;

/// The operator's text models with both prices and both limits: `/v1/models`
/// entries whose `carpe_diem_type` is `text`, priced in `/pricing` with
/// finite prices that are not negative. Two price rows for one model keep
/// the dearer, field by field.
fn text_catalog(models: &serde_json::Value, pricing: &serde_json::Value) -> Catalog {
    let entries = models
        .get("data")
        .and_then(serde_json::Value::as_array)
        .or_else(|| models.as_array());
    let limit = |entry: &serde_json::Value, name: &str| {
        entry
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .filter(|value| *value > 0)
    };
    let text: HashMap<&str, (u64, u64)> = entries
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry
                .get("carpe_diem_type")
                .and_then(serde_json::Value::as_str)
                == Some("text")
        })
        .filter_map(|entry| {
            Some((
                entry.get("id")?.as_str()?,
                (
                    limit(entry, "max_completion_tokens")?,
                    limit(entry, "context_length")?,
                ),
            ))
        })
        .collect();
    let price = |entry: &serde_json::Value, name: &str| {
        entry
            .get(name)
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite() && *value >= 0.0)
    };
    let mut catalog = Catalog::new();
    for entry in pricing
        .get("models")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(model) = entry.get("model").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(&(max_output, context)) = text.get(model) else {
            continue;
        };
        let (Some(input), Some(output)) = (price(entry, "inputPrice"), price(entry, "outputPrice"))
        else {
            continue;
        };
        let rates = Rates {
            input,
            output,
            cache_read: price(entry, "cacheInputPrice"),
            cache_write: price(entry, "cacheWritePrice"),
        };
        let rates = catalog
            .get(model)
            .map_or(rates, |seen| seen.rates.dearer(rates));
        catalog.insert(
            model.to_string(),
            Model {
                rates,
                max_output,
                context,
            },
        );
    }
    catalog
}

/// Whether a catalog read at `read_at` (on the UTC day `read_day`) is still
/// trusted at `now` (on `today`): within [`CATALOG_FRESH`], and never past
/// the 00:00 UTC that changes the operator's multiplier.
fn catalog_fresh(
    read_at: Instant,
    read_day: chrono::NaiveDate,
    now: Instant,
    today: chrono::NaiveDate,
) -> bool {
    now.saturating_duration_since(read_at) < CATALOG_FRESH && read_day == today
}

struct CachedCatalog {
    root: String,
    read_at: Instant,
    read_day: chrono::NaiveDate,
    catalog: Arc<Catalog>,
}

// ---------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------

/// Where the key and the operator's address come from.
#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// The app's settings and keychain, read when a run opens.
    Settings,
    /// A fixed operator root and key: the code CLI's (lot C4.3, which has
    /// no app settings to read), and the tests'.
    Fixed { root: String, key: Redacted<String> },
}

#[derive(Debug, Default)]
struct BalanceReading {
    /// What the operator last reported.
    available_usd: f64,
    at: Option<Instant>,
    /// Counted since the reading, by every run.
    spent_since: f64,
}

/// The passthrough: one per process in the app ([`open_run`]), one per
/// test.
pub(crate) struct Service {
    source: Source,
    client: reqwest::Client,
    write_deadline: Duration,
    runs: Mutex<HashMap<String, Arc<PassRun>>>,
    catalog: tokio::sync::Mutex<Option<CachedCatalog>>,
    balance: Mutex<BalanceReading>,
    /// What every answer under way holds, across runs, for the balance.
    in_flight: Mutex<HashMap<u64, f64>>,
    next: AtomicU64,
    /// Days added to today's date (tests: a midnight without waiting).
    #[cfg(test)]
    pub(crate) days_ahead: std::sync::atomic::AtomicI64,
    /// The egress rows this service wrote (tests: the ledger's buffer is
    /// shared by every test of the process).
    #[cfg(test)]
    pub(crate) recorded: Mutex<Vec<crate::egress_ledger::EgressEntry>>,
    /// The log lines this service wrote (tests: the log's subscriber is
    /// per thread, its call sites shared by every test of the process).
    #[cfg(test)]
    pub(crate) logged: Mutex<Vec<String>>,
}

impl Service {
    pub(crate) fn new(source: Source) -> Arc<Self> {
        Self::with_write_deadline(source, WRITE_DEADLINE)
    }

    pub(crate) fn with_write_deadline(source: Source, write_deadline: Duration) -> Arc<Self> {
        Arc::new(Self {
            source,
            client: crate::http_client::build(
                crate::http_client::credentialed(UPSTREAM_TIMEOUT),
                "code passthrough",
            ),
            write_deadline,
            runs: Mutex::new(HashMap::new()),
            catalog: tokio::sync::Mutex::new(None),
            balance: Mutex::new(BalanceReading::default()),
            in_flight: Mutex::new(HashMap::new()),
            next: AtomicU64::new(0),
            #[cfg(test)]
            days_ahead: std::sync::atomic::AtomicI64::new(0),
            #[cfg(test)]
            recorded: Mutex::new(Vec::new()),
            #[cfg(test)]
            logged: Mutex::new(Vec::new()),
        })
    }

    fn runs(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<PassRun>>> {
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn balance(&self) -> std::sync::MutexGuard<'_, BalanceReading> {
        self.balance
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn flights(&self) -> std::sync::MutexGuard<'_, HashMap<u64, f64>> {
        self.in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Today's date in UTC, the day the operator's multiplier holds.
    fn today(&self) -> chrono::NaiveDate {
        let today = chrono::Utc::now().date_naive();
        #[cfg(test)]
        let today = today + chrono::Duration::days(self.days_ahead.load(Ordering::SeqCst));
        today
    }

    /// One line of the log: what a call counted, never a header or a body.
    /// Built here as a whole so a test reads exactly what is logged.
    fn log(&self, warn: bool, line: String) {
        if warn {
            tracing::warn!("{line}");
        } else {
            tracing::info!("{line}");
        }
        #[cfg(test)]
        self.logged
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line);
    }

    /// The operator root and the key, read once when a run opens (the
    /// keychain off this service's thread); a key that is not Carpe Diem's
    /// is refused.
    async fn credential(&self) -> Result<Credential, Refusal> {
        let (root, key) = match &self.source {
            Source::Settings => {
                let (base, key) =
                    tokio::task::spawn_blocking(crate::carpe_diem::settings::credentials)
                        .await
                        .ok()
                        .flatten()
                        .ok_or_else(Refusal::no_key)?;
                (crate::carpe_diem::settings::operator_root_of(&base), key)
            }
            Source::Fixed { root, key } => (root.clone(), key.clone()),
        };
        if !key.expose_str().starts_with("cdm_") {
            return Err(Refusal::no_key());
        }
        Ok(Credential {
            root: root.trim_end_matches('/').to_string(),
            key,
        })
    }

    /// The run a request's token names, if any and open (constant time over
    /// every run's token).
    fn run_for(&self, given: Option<&str>) -> Option<Arc<PassRun>> {
        use subtle::ConstantTimeEq as _;
        let given = given?.as_bytes();
        let mut found = None;
        for run in self.runs().values() {
            if bool::from(given.ct_eq(run.token.expose_str().as_bytes())) {
                found = Some(run.clone());
            }
        }
        found.filter(|run| !run.is_closed())
    }

    /// The closed list for `root`, read again past its freshness or when
    /// `refresh` asks; an error when it cannot be read or comes back empty.
    async fn catalog(&self, root: &str, refresh: bool) -> Result<Arc<Catalog>, Refusal> {
        let mut cached = self.catalog.lock().await;
        let today = self.today();
        if let Some(entry) = cached.as_ref() {
            if !refresh
                && entry.root == root
                && catalog_fresh(entry.read_at, entry.read_day, Instant::now(), today)
            {
                return Ok(entry.catalog.clone());
            }
        }
        *cached = None;
        let models = self.get_json(root, "/v1/models", None).await;
        let pricing = self.get_json(root, "/pricing", None).await;
        let (Some(models), Some(pricing)) = (models, pricing) else {
            return Err(Refusal::catalog_unreadable());
        };
        let catalog = text_catalog(&models, &pricing);
        if catalog.is_empty() {
            return Err(Refusal::catalog_unreadable());
        }
        let catalog = Arc::new(catalog);
        *cached = Some(CachedCatalog {
            root: root.to_string(),
            read_at: Instant::now(),
            read_day: today,
            catalog: catalog.clone(),
        });
        Ok(catalog)
    }

    /// A GET on the operator, one egress row; `None` on any failure.
    async fn get_json(
        &self,
        root: &str,
        path: &str,
        key: Option<&Redacted<String>>,
    ) -> Option<serde_json::Value> {
        let started = Instant::now();
        let mut request = self
            .client
            .get(format!("{root}{path}"))
            .timeout(CATALOG_TIMEOUT);
        if let Some(key) = key {
            request = request.bearer_auth(key.expose_str());
        }
        let sent = request.send().await;
        let status = sent
            .as_ref()
            .ok()
            .map(|response| response.status().as_u16());
        let body = match sent {
            Ok(response) if response.status().is_success() => response.bytes().await.ok(),
            _ => None,
        };
        self.record_egress(
            root,
            crate::egress_ledger::purpose_for_path(path),
            "GET",
            0,
            body.as_ref().map_or(0, |b| b.len() as u64),
            status,
            started,
            None,
        );
        serde_json::from_slice(&body?).ok()
    }

    /// The balance stays above `floor_usd` after what was counted since the
    /// last reading and every reservation in flight, this request's own
    /// included (it is reserved before the check); read again past
    /// [`BALANCE_FRESH`]. Unreadable: refused.
    async fn check_balance(&self, credential: &Credential, floor_usd: f64) -> Result<(), Refusal> {
        let fresh = self
            .balance()
            .at
            .is_some_and(|at| at.elapsed() < BALANCE_FRESH);
        if !fresh {
            let read = match &self.source {
                // The app's rail-aware reading, on the app's runtime: it
                // reads the keychain, which must not block this thread.
                Source::Settings => tauri::async_runtime::spawn(async {
                    crate::carpe_diem::settings::carpe_diem_get_credits()
                        .await
                        .ok()
                        .map(|credits| credits.available_credits)
                })
                .await
                .ok()
                .flatten(),
                Source::Fixed { .. } => self
                    .get_json(&credential.root, "/v1/credits", Some(&credential.key))
                    .await
                    .and_then(|value| value.get("availableCredits")?.as_f64()),
            };
            match read.filter(|credits| credits.is_finite()) {
                Some(credits) => self.observe_balance(credits),
                None => {
                    return Err(Refusal::new(
                        529,
                        "overloaded_error",
                        crate::tr!(
                            "Your Carpe Diem balance could not be read, so nothing was sent. Try again in a moment."
                        ),
                    ))
                }
            }
        }
        let in_flight: f64 = self.flights().values().sum();
        let reading = self.balance();
        let left = reading.available_usd - reading.spent_since - in_flight;
        if left <= floor_usd {
            // The sentence names what the operator reported, which is
            // true; the decision also takes away what was counted since
            // and what is under way.
            return Err(Refusal::new(
                402,
                "billing_error",
                crate::tr!(
                    "Carpe Diem last reported your balance at {balance}. With what was counted since and what is under way, it would fall to the {floor} this run keeps in reserve. Add credits, then try again.",
                    balance = dollars(reading.available_usd.max(0.0)),
                    floor = dollars(floor_usd)
                ),
            ));
        }
        Ok(())
    }

    /// A balance reading, in credits (100 credits = $1).
    fn observe_balance(&self, credits: f64) {
        let mut reading = self.balance();
        reading.available_usd = credits / 100.0;
        reading.at = Some(Instant::now());
        reading.spent_since = 0.0;
    }

    pub(crate) async fn open_run(&self, port: u16, open: OpenRun) -> Result<Grant, Refusal> {
        if self.runs().contains_key(&open.run_id) {
            return Err(Refusal::invalid(crate::tr!("This run is already open.")));
        }
        let credential = self.credential().await?;
        // A run opens on prices read now, never on a cached table.
        let catalog = self.catalog(&credential.root, true).await?;
        let small_fast = open
            .small_fast_model
            .clone()
            .unwrap_or_else(|| DEFAULT_SMALL_FAST_MODEL.to_string());
        for model in [&open.model, &small_fast] {
            if !catalog.contains_key(model.as_str()) {
                return Err(Refusal::unknown_model(model));
            }
        }
        let budget = valid_budget(
            open.budget_usd
                .unwrap_or(crate::code::guard::DEFAULT_APP_BUDGET_USD),
        )?;
        let low_balance = open
            .low_balance_usd
            .filter(|floor| floor.is_finite() && *floor >= 0.0)
            .unwrap_or(DEFAULT_LOW_BALANCE_USD);
        let token = random_token();
        let prices = catalog
            .iter()
            .map(|(name, model)| (name.clone(), model.rates))
            .collect();
        let run = Arc::new(PassRun {
            run_id: open.run_id.clone(),
            token: Redacted::new(token.clone()),
            credential,
            low_balance_usd: low_balance,
            closed: AtomicBool::new(false),
            prices: Mutex::new(prices),
            state: Mutex::new(RunState {
                budget_usd: budget,
                ..RunState::default()
            }),
        });
        let mut runs = self.runs();
        if runs.contains_key(&open.run_id) {
            return Err(Refusal::invalid(crate::tr!("This run is already open.")));
        }
        runs.insert(open.run_id.clone(), run);
        let max_output = catalog
            .get(open.model.as_str())
            .map_or(0, |model| model.max_output);
        Ok(Grant {
            run_id: open.run_id,
            base_url: format!("http://127.0.0.1:{port}"),
            token: Redacted::new(token),
            model: open.model,
            small_fast_model: small_fast,
            max_output,
        })
    }

    /// Closes a run: its token is refused from now on, its answers under way
    /// are cut at their next chunk and counted, and its stats are returned
    /// once they are (what an answer still holds after [`CLOSE_WAIT`]
    /// counts as spent).
    pub(crate) async fn close_run(&self, run_id: &str) -> Option<PassStats> {
        let run = self.run(run_id)?;
        run.closed.store(true, Ordering::SeqCst);
        let until = Instant::now() + CLOSE_WAIT;
        while run.in_flight() > 0 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.runs().remove(run_id);
        Some(run.stats())
    }

    pub(crate) fn run(&self, run_id: &str) -> Option<Arc<PassRun>> {
        self.runs().get(run_id).cloned()
    }

    pub(crate) fn set_budget(&self, run_id: &str, budget_usd: f64) -> Result<(), Refusal> {
        let budget = valid_budget(budget_usd)?;
        let run = self
            .run(run_id)
            .filter(|run| !run.is_closed())
            .ok_or_else(Refusal::unauthorized)?;
        run.lock().budget_usd = budget;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn record_egress(
        &self,
        root: &str,
        purpose: String,
        method: &str,
        request_bytes: u64,
        response_bytes: u64,
        status: Option<u16>,
        started: Instant,
        model: Option<String>,
    ) {
        let entry = crate::egress_ledger::EgressEntry {
            at: chrono::Utc::now().to_rfc3339(),
            host: host_of(root),
            purpose,
            method: method.to_string(),
            request_bytes,
            response_bytes,
            status,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            model,
            note_id: None,
        };
        #[cfg(test)]
        self.recorded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(entry.clone());
        crate::egress_ledger::record(entry);
    }
}

fn random_token() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn host_of(root: &str) -> String {
    reqwest::Url::parse(root)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| "(unconfigured)".to_string())
}

// ---------------------------------------------------------------------------
// The loopback route
// ---------------------------------------------------------------------------

struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    /// What came after the head in the same reads.
    rest: Vec<u8>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The token, from `x-api-key` or `Authorization: Bearer`.
    fn token(&self) -> Option<&str> {
        self.header("x-api-key").or_else(|| {
            self.header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
        })
    }
}

/// Whether `host` names this port on this computer, as an engine sent to
/// `127.0.0.1:<port>` names it (DNS rebinding sends another name).
fn host_is_ours(host: Option<&str>, port: u16) -> bool {
    host.is_some_and(|host| {
        host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
    })
}

async fn read_head(stream: &mut TcpStream) -> Option<Head> {
    let mut buffer = Vec::with_capacity(4096);
    let end = loop {
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(index) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break index;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return None;
        }
    };
    let head = std::str::from_utf8(&buffer[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':')?;
        headers.push((name.trim().to_string(), value.trim().to_string()));
    }
    Some(Head {
        method,
        target,
        headers,
        rest: buffer[end + 4..].to_vec(),
    })
}

async fn read_body(stream: &mut TcpStream, head: &mut Head, length: usize) -> Option<Vec<u8>> {
    let mut body = std::mem::take(&mut head.rest);
    while body.len() < length {
        let mut chunk = vec![0u8; (length - body.len()).min(64 * 1024)];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    Some(body)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        529 => "Overloaded",
        _ => "Internal Server Error",
    }
}

/// A connection the service holds: every write bounded by its deadline.
struct Client<'a> {
    stream: &'a mut TcpStream,
    deadline: Duration,
}

impl Client<'_> {
    async fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match tokio::time::timeout(self.deadline, async {
            self.stream.write_all(bytes).await?;
            self.stream.flush().await
        })
        .await
        {
            Ok(result) => result,
            Err(_) => Err(std::io::ErrorKind::TimedOut.into()),
        }
    }

    async fn chunk(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut framed = format!("{:x}\r\n", bytes.len()).into_bytes();
        framed.extend_from_slice(bytes);
        framed.extend_from_slice(b"\r\n");
        self.write(&framed).await
    }

    async fn refusal(&mut self, refusal: &Refusal) -> std::io::Result<()> {
        let body = refusal.body().to_string();
        let retry = refusal
            .retry_after
            .map(|seconds| format!("retry-after: {seconds}\r\n"))
            .unwrap_or_default();
        let head = format!(
            "HTTP/1.1 {} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{retry}cache-control: no-store\r\nconnection: close\r\n\r\n",
            refusal.status,
            reason(refusal.status),
            body.len()
        );
        self.write(format!("{head}{body}").as_bytes()).await
    }
}

/// Serves the passthrough on `listener` until the process ends.
pub(crate) async fn serve(listener: std::net::TcpListener, service: Arc<Service>) {
    let Ok(port) = listener.local_addr().map(|address| address.port()) else {
        return;
    };
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let room = Arc::new(Room::default());
    let places = Arc::new(tokio::sync::Semaphore::new(CONNECTIONS));
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                // Before it says who it is, a connection holds only a seat
                // in the waiting room, for [`HEAD_DEADLINE`] at most; a full
                // room closes the one that has waited longest.
                let seat = room.enter();
                let (service, places) = (service.clone(), places.clone());
                tokio::spawn(async move {
                    let _ = handle(stream, &service, port, seat, places).await;
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn handle(
    mut stream: TcpStream,
    service: &Service,
    port: u16,
    seat: Seat,
    places: Arc<tokio::sync::Semaphore>,
) -> std::io::Result<()> {
    let evicted = seat.evicted.clone();
    let head = tokio::select! {
        // A head that came wins over an eviction that came with it.
        biased;
        head = tokio::time::timeout(HEAD_DEADLINE, read_head(&mut stream)) => head,
        () = evicted.notified() => return Ok(()),
    };
    // The head is read: the connection leaves the room, and can no longer
    // be evicted, whatever it said.
    drop(seat);
    let Ok(Some(mut head)) = head else {
        return Ok(());
    };
    let deadline = service.write_deadline;
    // A page in a browser can reach a loopback port: it always says where
    // it comes from, and a rebound name is not this port's. An engine
    // sends neither.
    if head.header("origin").is_some() || !host_is_ours(head.header("host"), port) {
        return Client {
            stream: &mut stream,
            deadline,
        }
        .refusal(&Refusal::forbidden())
        .await;
    }
    let Some(run) = service.run_for(head.token()) else {
        return Client {
            stream: &mut stream,
            deadline,
        }
        .refusal(&Refusal::unauthorized())
        .await;
    };
    // Authenticated: a place is taken.
    let Ok(_place) = places.acquire_owned().await else {
        return Ok(());
    };
    let mut client = Client {
        stream: &mut stream,
        deadline,
    };
    let (path, query) = head
        .target
        .split_once('?')
        .map_or((head.target.as_str(), None), |(path, query)| {
            (path, Some(query))
        });
    if path != "/v1/messages" {
        return client.refusal(&Refusal::not_found()).await;
    }
    if head.method != "POST" {
        return client
            .refusal(&Refusal::new(
                405,
                "invalid_request_error",
                crate::tr!("Send this request with POST."),
            ))
            .await;
    }
    // Only Anthropic's own query reaches the operator.
    let query = query
        .filter(|query| *query == "beta=true")
        .map(str::to_string);
    let Some(length) = head
        .header("content-length")
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return client
            .refusal(&Refusal::new(
                411,
                "invalid_request_error",
                crate::tr!("This request needs its length."),
            ))
            .await;
    };
    if length > MAX_REQUEST_BYTES {
        return client
            .refusal(&Refusal::new(
                413,
                "request_too_large",
                crate::tr!("This request is too large to send. Shorten it, then try again."),
            ))
            .await;
    }
    let body = tokio::time::timeout(
        BODY_DEADLINE,
        read_body(&mut *client.stream, &mut head, length),
    )
    .await;
    let Ok(Some(body)) = body else {
        return Ok(());
    };
    match relay(&mut client, service, &run, &head, query, &body).await {
        Ok(()) => Ok(()),
        Err(refusal) => client.refusal(&refusal).await,
    }
}

/// How one answer's cost is decided, from what was seen.
struct Seen {
    outcome: Outcome,
    /// The usage the answer announced, when it did (a cut on the last
    /// frames).
    announced: Option<Usage>,
    estimate_usd: f64,
    /// The operator's own cost header: absent, read, or unreadable.
    header: Option<Result<f64, ()>>,
}

/// What an answer counts, and with which usage: the larger of its usage
/// priced and the operator's cost; what was announced and seen when it was
/// cut; its ceiling when nothing can be trusted. Never past what the model
/// can cost at all, which no usage the model can produce exceeds.
fn decide(
    model: &Model,
    rates: Rates,
    ceiling: f64,
    seen: &Seen,
) -> (f64, Option<Usage>, Option<Unmetered>) {
    let header = match seen.header {
        Some(Err(())) => {
            return (
                ceiling.max(seen.estimate_usd),
                None,
                Some(Unmetered::CostUnreadable),
            )
        }
        Some(Ok(cost)) if cost > model.most_usd() => {
            return (
                ceiling.max(seen.estimate_usd),
                None,
                Some(Unmetered::Absurd),
            );
        }
        Some(Ok(cost)) => Some(cost),
        None => None,
    };
    let floor = header.unwrap_or(0.0);
    match seen.outcome {
        Outcome::Metered(usage) if model.possible(usage) => {
            (rates.cost_usd(usage).max(floor), Some(usage), None)
        }
        Outcome::Metered(_) => (
            ceiling.max(seen.estimate_usd).max(floor),
            None,
            Some(Unmetered::Absurd),
        ),
        Outcome::Unmetered(why) => {
            let lost = match seen.announced.filter(|usage| model.possible(*usage)) {
                // What was announced, and what was seen past it.
                Some(usage) => rates.cost_usd(usage).max(seen.estimate_usd),
                None => ceiling.max(seen.estimate_usd),
            };
            (lost.max(floor), None, Some(why))
        }
    }
}

/// Relays one request, or says why not. Every path that began a request
/// settles or abandons it.
async fn relay(
    client: &mut Client<'_>,
    service: &Service,
    run: &Arc<PassRun>,
    head: &Head,
    query: Option<String>,
    raw: &[u8],
) -> Result<(), Refusal> {
    let refused = |refusal: Refusal| {
        run.refuse();
        refusal
    };
    let filtered = body::filter(raw).map_err(|rejection| refused(Refusal::of(rejection)))?;
    let credential = &run.credential;
    let catalog = service
        .catalog(&credential.root, false)
        .await
        .map_err(refused)?;
    let Some(model) = catalog.get(&filtered.model).copied() else {
        return Err(refused(Refusal::unknown_model(&filtered.model)));
    };
    if filtered.max_tokens > model.max_output {
        return Err(refused(Refusal::invalid(crate::tr!(
            "This request asks for more output than {model} can give ({max} tokens at most).",
            model = filtered.model,
            max = model.max_output
        ))));
    }
    let rates = run.price(&filtered.model, model.rates);
    let (beta, dropped_betas) = body::betas(head.header("anthropic-beta"));
    if !filtered.removed.is_empty() || !dropped_betas.is_empty() {
        service.log(
            false,
            format!(
                "code passthrough: run {}, not relayed: fields {:?}, beta flags {:?}",
                run.run_id, filtered.removed, dropped_betas
            ),
        );
    }
    let request_bytes = filtered.body.len() as u64;
    // The most this request can cost: every answer, streamed or not, is
    // relayed only when it fits. `max_tokens` is never lowered to make it
    // fit (ADR-0128, addendum).
    // Its input bounded by its bytes, each image and PDF at the larger of
    // its bytes and its worst case.
    let ceiling = rates.ceiling_usd(
        filtered.input_bound,
        filtered.max_tokens,
        filtered.long_cache,
    );
    let id = run.begin(ceiling)?;
    let flight = service.next.fetch_add(1, Ordering::Relaxed);
    service.flights().insert(flight, ceiling);
    let land = |service: &Service| {
        service.flights().remove(&flight);
    };
    if let Err(refusal) = service.check_balance(credential, run.low_balance_usd).await {
        land(service);
        run.abandon(id, true);
        return Err(refusal);
    }
    let started = Instant::now();
    let root = &credential.root;
    let url = match &query {
        Some(query) => format!("{root}/v1/messages?{query}"),
        None => format!("{root}/v1/messages"),
    };
    let mut request = service
        .client
        .post(url)
        .bearer_auth(credential.key.expose_str())
        .header("content-type", "application/json")
        .header(
            "anthropic-version",
            head.header("anthropic-version")
                .filter(|value| visible_ascii(value))
                .unwrap_or(ANTHROPIC_VERSION),
        );
    if let Some(beta) = beta {
        request = request.header("anthropic-beta", beta);
    }
    let purpose = format!("code run {}", run.run_id);
    let sent = request.body(filtered.body).send().await;
    let mut response = match sent {
        Ok(response) => response,
        Err(error) => {
            // Never connected: nothing was billed. Anything later may have
            // been: counted at the ceiling. The reservation goes only once
            // the cost is counted, so no check sees neither.
            if error.is_connect() {
                run.abandon(id, false);
            } else {
                let seen = Seen {
                    outcome: Outcome::Unmetered(Unmetered::Cut),
                    announced: None,
                    estimate_usd: 0.0,
                    header: None,
                };
                settle(
                    service,
                    run,
                    id,
                    &filtered.model,
                    &model,
                    rates,
                    ceiling,
                    &seen,
                    false,
                    request_bytes,
                    0,
                );
            }
            land(service);
            service.record_egress(
                root,
                purpose,
                "POST",
                request_bytes,
                0,
                None,
                started,
                Some(filtered.model.clone()),
            );
            return Err(Refusal::unavailable());
        }
    };
    let status = response.status().as_u16();
    let header_value = |name: &str| {
        response
            .headers()
            .get(name)
            .map(|value| value.to_str().map(str::trim).unwrap_or("").to_string())
    };
    if let Some(credits) = header_value("x-carpe-available-credits")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|credits| credits.is_finite())
    {
        service.observe_balance(credits);
    }
    let cost_header = header_value("x-carpe-cost-usdc-micro").map(|value| {
        value
            .parse::<u64>()
            .map(|micro| micro as f64 / 1_000_000.0)
            .map_err(|_| ())
    });
    if !response.status().is_success() {
        let retry_after = header_value("retry-after").and_then(|value| value.parse::<u64>().ok());
        let mut answer = Vec::new();
        while let Ok(Some(chunk)) = response.chunk().await {
            answer.extend_from_slice(&chunk);
            if answer.len() > MAX_ERROR_BODY {
                break;
            }
        }
        // An operator's refusal is not billed (carpe-diem-errors). Its words
        // stay here: the log keeps its code, the engine gets the app's
        // sentence.
        run.abandon(id, false);
        land(service);
        service.log(
            true,
            format!(
                "code passthrough: run {}, Carpe Diem answered {status} ({}, {} bytes)",
                run.run_id,
                logged_code(&answer),
                answer.len()
            ),
        );
        service.record_egress(
            root,
            purpose,
            "POST",
            request_bytes,
            answer.len() as u64,
            Some(status),
            started,
            Some(filtered.model.clone()),
        );
        return Err(upstream_refusal(status, retry_after));
    }
    let streamed =
        header_value("content-type").is_some_and(|value| value.starts_with("text/event-stream"));
    let content_type = if streamed {
        "text/event-stream"
    } else {
        "application/json"
    };
    let head_out = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ntransfer-encoding: chunked\r\ncache-control: no-store\r\nconnection: close\r\n\r\n"
    );
    let mut meter = Meter::new(streamed);
    let mut forwarded: u64 = 0;
    let mut client_gone = client.write(head_out.as_bytes()).await.is_err();
    let mut cut = false;
    let mut upstream_broke = false;
    let mut estimate = 0.0_f64;
    while !client_gone {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(_) => {
                upstream_broke = true;
                break;
            }
        };
        meter.feed(&chunk);
        estimate = rates.cost_usd(model.clamp(meter.running(request_bytes)));
        let reserved = ceiling.max(estimate);
        service.flights().insert(flight, reserved);
        let within = run.running(id, reserved);
        // An answer that said it was over is billed whole: it is handed on,
        // and the next request is refused instead.
        let ended = meter.stopped();
        if !ended && (run.is_closed() || !within) {
            cut = true;
            let refusal = if run.is_closed() {
                Refusal::closed()
            } else {
                Refusal::budget(run.budget_usd())
            };
            let frame = format!("event: error\ndata: {}\n\n", refusal.body());
            let _ = client.chunk(frame.as_bytes()).await;
            let _ = client.write(b"0\r\n\r\n").await;
            break;
        }
        if client.chunk(&chunk).await.is_err() {
            client_gone = true;
        }
        forwarded += chunk.len() as u64;
    }
    // A clean end of the chunked answer only when the upstream ended
    // cleanly: a broken upstream leaves the engine an answer it can tell
    // is incomplete.
    if !cut && !client_gone && !upstream_broke {
        let _ = client.write(b"0\r\n\r\n").await;
    }
    drop(response);
    service.record_egress(
        root,
        purpose,
        "POST",
        request_bytes,
        forwarded,
        Some(status),
        started,
        Some(filtered.model.clone()),
    );
    let announced = meter.announced();
    let outcome = if cut || client_gone || upstream_broke {
        Outcome::Unmetered(Unmetered::Cut)
    } else {
        meter.outcome()
    };
    let seen = Seen {
        outcome,
        announced,
        estimate_usd: estimate,
        header: cost_header,
    };
    settle(
        service,
        run,
        id,
        &filtered.model,
        &model,
        rates,
        ceiling,
        &seen,
        cut,
        request_bytes,
        forwarded,
    );
    // The reservation goes once the cost is counted.
    land(service);
    Ok(())
}

/// Counts an answer, and says so in the log.
#[allow(clippy::too_many_arguments)]
fn settle(
    service: &Service,
    run: &PassRun,
    id: u64,
    model_name: &str,
    model: &Model,
    rates: Rates,
    ceiling: f64,
    seen: &Seen,
    cut: bool,
    request_bytes: u64,
    forwarded: u64,
) {
    let (cost, usage, why) = decide(model, rates, ceiling, seen);
    let unreported = seen.header.is_none();
    service.balance().spent_since += cost;
    run.settle(id, cost, usage, cut, unreported);
    let cost_note = if unreported { ", no cost header" } else { "" };
    match (usage, why) {
        (Some(usage), _) => service.log(
            false,
            format!(
                "code passthrough call: run {}, host {}, model {model_name}, {request_bytes} bytes sent, {forwarded} received, tokens in {} out {} cache read {} cache written {}, ${cost:.6}{cost_note}",
                run.run_id,
                host_of(&run.credential.root),
                usage.input,
                usage.output,
                usage.cache_read,
                usage.cache_creation,
            ),
        ),
        (None, why) => service.log(
            true,
            format!(
                "code passthrough: no usage to trust for this answer ({}), counted at its ceiling or what was seen: run {}, model {model_name}, ${cost:.6}{cost_note}",
                why.map_or("unknown", Unmetered::as_str),
                run.run_id,
            ),
        ),
    }
}

fn visible_ascii(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| (0x20..0x7f).contains(&byte))
}

// ---------------------------------------------------------------------------
// The app's passthrough
// ---------------------------------------------------------------------------

static SERVICE: OnceLock<Option<(Arc<Service>, u16)>> = OnceLock::new();

/// Runs opened by the app, for the stats a closed run leaves.
static CLOSED: LazyLock<Mutex<HashMap<String, PassStats>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn started() -> Option<&'static (Arc<Service>, u16)> {
    SERVICE
        .get_or_init(|| started_from(Source::Settings))
        .as_ref()
}

fn started_from(source: Source) -> Option<(Arc<Service>, u16)> {
    match start(source) {
        Ok(started) => Some(started),
        Err(error) => {
            tracing::warn!(%error, "code passthrough did not start");
            None
        }
    }
}

/// The code CLI's passthrough (lot C4.3): the operator root and the key
/// the CLI resolved (its environment or the keychain), held here and never
/// handed to the engine. Refused once the process's passthrough is
/// started, whatever its source: one process, one passthrough.
pub fn start_with_key(root: &str, key: Redacted<String>) -> Result<u16, String> {
    let mut made = false;
    let started = SERVICE.get_or_init(|| {
        made = true;
        started_from(Source::Fixed {
            root: root.trim_end_matches('/').to_string(),
            key,
        })
    });
    match (made, started) {
        (true, Some((_, port))) => Ok(*port),
        (true, None) => Err("the passthrough could not bind a local port".into()),
        (false, _) => Err("this process's passthrough was already started".into()),
    }
}

/// The port of this process's passthrough, if it runs.
#[must_use]
pub fn port() -> Option<u16> {
    SERVICE
        .get()
        .and_then(Option::as_ref)
        .map(|(_, port)| *port)
}

/// Binds loopback only, then serves on a thread of its own with its own
/// small runtime, as the code service does.
fn start(source: Source) -> std::io::Result<(Arc<Service>, u16)> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let service = Service::new(source);
    let serving = service.clone();
    std::thread::Builder::new()
        .name("subrosa-code-passthrough".into())
        .spawn(move || {
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(serve(listener, serving)),
                Err(error) => tracing::warn!(%error, "code passthrough runtime did not start"),
            }
        })?;
    Ok((service, port))
}

/// Opens a run on the passthrough: its models checked against the closed
/// list (read again now), its budget against the run's bounds. The grant
/// carries the token and the engine's variables.
pub async fn open_run(open: OpenRun) -> Result<Grant, Refusal> {
    let Some((service, port)) = started() else {
        return Err(Refusal::new(
            500,
            "api_error",
            crate::tr!(
                "Sub Rosa could not open the address the engine sends its requests to. Restart the app, then try again."
            ),
        ));
    };
    service.open_run(*port, open).await
}

/// Closes a run, where the run ends (C4.3: when the engine's session ends,
/// whatever ends it): its token is refused from now on, its answers under
/// way are cut and counted, and its stats stay readable.
pub async fn close_run(run_id: &str) -> Option<PassStats> {
    let stats = started()?.0.close_run(run_id).await?;
    CLOSED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(run_id.to_string(), stats);
    Some(stats)
}

/// A new budget for a run (the run bar's setting, lot C2.5).
pub fn set_budget(run_id: &str, budget_usd: f64) -> Result<(), Refusal> {
    match started() {
        Some((service, _)) => service.set_budget(run_id, budget_usd),
        None => Err(Refusal::unauthorized()),
    }
}

/// What the passthrough counted for a run, open or closed: its spending
/// and its cache measure.
#[must_use]
pub fn cache_stats(run_id: &str) -> Option<PassStats> {
    started()
        .and_then(|(service, _)| service.run(run_id))
        .map(|run| run.stats())
        .or_else(|| {
            CLOSED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(run_id)
                .copied()
        })
}
