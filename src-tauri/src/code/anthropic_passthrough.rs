//! The passthrough (lot C4.2, ADR-0128): a loopback `/v1/messages` route an
//! external engine (Claude Code, lot C4.3) points `ANTHROPIC_BASE_URL` at,
//! relayed to Carpe Diem with the person's `cdm_` key, called directly as
//! ADR-0008 does and never through the sidecar (ADR-0027: nothing in
//! `june-api/`).
//!
//! Every gate fails closed:
//!
//! - **Who.** A request names its run by the token [`open_run`] issued
//!   (`Authorization: Bearer` or `x-api-key`), compared in constant time;
//!   the run is read from the app's own registry, never from the request.
//!   No token, a wrong one, a closed run, or a browser (it sends `Origin`):
//!   refused before the body is read. The key never leaves this process:
//!   it is attached to the upstream request only, and never written to an
//!   answer or a log line.
//! - **What.** Only models of Carpe Diem's catalog whose type is `text` and
//!   whose price the operator publishes pass: a closed list read from the
//!   operator (`/v1/models` and `/pricing`), refreshed every
//!   [`CATALOG_FRESH`]. A model off the list is refused, not relayed; a
//!   catalog that cannot be read refuses every request.
//! - **How much.** The run's budget refuses a request once what was counted
//!   and what is in flight reach it; during a stream, the running estimate
//!   (`meter::Meter::running`) cuts the answer with an error frame the
//!   engine understands. A balance at or under the run's reserve refuses
//!   before the call; a balance that cannot be read refuses too.
//! - **Counting.** Each answer's usage is read as it passes
//!   (`message_start` and `message_delta`, the cache's reads and writes
//!   included) without holding the stream. An answer that was cut, carried
//!   an error frame or no usage is counted at its ceiling (every byte of
//!   the request a token at the dearest input price, plus what the operator
//!   adds, plus `max_tokens`), with a log line.
//!
//! `cache_control` passes as it came: the body is relayed byte for byte.
//! Each call is one row of the egress ledger (host, run, bytes, status,
//! model); its tokens are in the run's [`PassStats`] and in the log line.

mod meter;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use meter::Meter;
pub use meter::{Outcome, Rates, Unmetered, Usage};

use crate::redacted::Redacted;

/// The fast model an engine uses for its small requests (titles,
/// summaries), unless the run names another: Carpe Diem's cheapest Claude,
/// which speaks `/v1/messages` natively (measured 2026-11-14).
pub const DEFAULT_SMALL_FAST_MODEL: &str = "claude-haiku-5-5";
/// What a run keeps in reserve on the balance unless it names another: a
/// request is refused when the balance is at or under it. The lowest of the
/// low-balance thresholds offered in Settings (50 credits).
pub const DEFAULT_LOW_BALANCE_USD: f64 = 0.50;
/// The largest request relayed (Anthropic's own limit).
pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
/// Connections held at once, from `accept` to the end of the answer; past
/// it, they wait in the kernel's backlog.
pub const CONNECTIONS: usize = 16;
/// How long the operator's catalog and prices are trusted.
pub const CATALOG_FRESH: Duration = Duration::from_secs(15 * 60);
/// How long a balance reading is trusted without a fresher one.
pub const BALANCE_FRESH: Duration = Duration::from_secs(60);
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
const BODY_DEADLINE: Duration = Duration::from_secs(60);
const MAX_HEAD_BYTES: usize = 32 * 1024;
/// An answer may take long (a large reply, a slow model), never forever.
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const CATALOG_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ERROR_BODY: usize = 64 * 1024;
/// The `anthropic-version` sent when the engine sends none.
const ANTHROPIC_VERSION: &str = "2023-06-01";

// ---------------------------------------------------------------------------
// Refusals, in the Anthropic error shape
// ---------------------------------------------------------------------------

/// A request not relayed, or cut: the HTTP status, Anthropic's error type,
/// and the sentence the engine shows.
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
            "This run's token is missing or no longer valid.".into(),
        )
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
}

fn dollars(value: f64) -> String {
    format!("${value:.2}")
}

/// The upstream's own words, made safe to hand on: no key, no control
/// character, at most 300 characters.
fn sanitized(message: &str) -> String {
    let mut out = String::with_capacity(message.len().min(300));
    for word in message.split(' ') {
        if !out.is_empty() {
            out.push(' ');
        }
        if word.contains("cdm_") {
            out.push_str("[key]");
        } else {
            out.extend(word.chars().filter(|c| !c.is_control()));
        }
    }
    out.chars().take(300).collect()
}

/// An operator's error answer, in the shape the engine understands
/// (carpe-diem-errors: `{error, code}`; 402 adds the credits).
fn upstream_refusal(status: u16, body: &[u8], retry_after: Option<u64>) -> Refusal {
    let parsed = serde_json::from_slice::<serde_json::Value>(body).ok();
    let said = parsed
        .as_ref()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.as_str().or_else(|| error.get("message")?.as_str()))
        })
        .map(sanitized)
        .filter(|message| !message.is_empty());
    let mut refusal = match status {
        400 => Refusal::new(
            400,
            "invalid_request_error",
            said.unwrap_or_else(|| "The request was refused as written.".into()),
        ),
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
            said.unwrap_or_else(|| "Not found.".into()),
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
        503 => Refusal {
            status: 529,
            kind: "overloaded_error",
            ..Refusal::unavailable()
        },
        _ => Refusal::unavailable(),
    };
    if refusal.status == 429 || refusal.status == 529 {
        refusal.retry_after = retry_after;
    }
    refusal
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
    /// Answers counted at their ceiling (cut, no usage, an error frame).
    pub ceiling_counted: u64,
    /// Answers cut for the budget.
    pub cut_for_budget: u64,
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

/// One run the passthrough serves.
#[derive(Debug)]
pub struct PassRun {
    pub run_id: String,
    token: String,
    low_balance_usd: f64,
    state: Mutex<RunState>,
}

#[derive(Debug, Default)]
struct RunState {
    budget_usd: f64,
    spent_usd: f64,
    /// The running estimate of every answer under way, by request.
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

    /// A request may start only when the most it can cost (`ceiling_usd`)
    /// fits under the budget with what was counted and what every answer
    /// in flight has reserved. It reserves that ceiling, under the same
    /// lock, until it is settled: concurrent requests can never overspend
    /// together.
    fn begin(&self, ceiling_usd: f64) -> Result<u64, Refusal> {
        let mut state = self.lock();
        if !ceiling_usd.is_finite() || state.committed() + ceiling_usd > state.budget_usd {
            state.stats.refused += 1;
            return Err(Refusal::budget(state.budget_usd));
        }
        state.next_request += 1;
        let id = state.next_request;
        state.in_flight.insert(id, ceiling_usd);
        Ok(id)
    }

    /// A request refused after it began (balance, upstream): it costs
    /// nothing and holds no place.
    fn abandon(&self, id: u64, refused: bool) {
        let mut state = self.lock();
        state.in_flight.remove(&id);
        if refused {
            state.stats.refused += 1;
        }
    }

    /// The running estimate of request `id`. Its reservation never falls
    /// under its ceiling while the answer can still grow, and rises with an
    /// estimate above it (an answer longer than it said): whether the run
    /// is still within its budget with it.
    fn running(&self, id: u64, reserved_usd: f64) -> bool {
        let mut state = self.lock();
        state.in_flight.insert(id, reserved_usd);
        state.committed() <= state.budget_usd
    }

    /// Request `id` ended: what it cost is counted.
    fn settle(&self, id: u64, cost_usd: f64, usage: Option<Usage>, cut_for_budget: bool) {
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
        if cut_for_budget {
            stats.cut_for_budget += 1;
        }
    }

    fn budget_usd(&self) -> f64 {
        self.lock().budget_usd
    }

    /// What the run counted, and its cache measure.
    #[must_use]
    pub fn stats(&self) -> PassStats {
        let state = self.lock();
        PassStats {
            spent_usd: crate::code::guard::round_usd(state.spent_usd),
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
        Err(Refusal::new(
            400,
            "invalid_request_error",
            crate::tr!(
                "Choose a run budget above zero and at most {max}.",
                max = dollars(crate::code::guard::MAX_BUDGET_USD)
            ),
        ))
    }
}

// ---------------------------------------------------------------------------
// The service: its upstream, its catalog, its balance
// ---------------------------------------------------------------------------

/// Where the key and the operator's address come from.
#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// The app's settings and keychain, read for every request.
    Settings,
    /// A fixed operator root and key (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    Fixed { root: String, key: Redacted<String> },
}

/// The models the passthrough relays, with their prices.
pub type Catalog = HashMap<String, Rates>;

#[derive(Debug, Default)]
struct BalanceReading {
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
    runs: Mutex<HashMap<String, Arc<PassRun>>>,
    catalog: tokio::sync::Mutex<Option<(Instant, Arc<Catalog>)>>,
    balance: Mutex<BalanceReading>,
    /// Ids for answers under way across runs, for the balance.
    in_flight: Mutex<HashMap<u64, f64>>,
    next: AtomicU64,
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
        Arc::new(Self {
            source,
            client: crate::http_client::build(
                crate::http_client::credentialed(UPSTREAM_TIMEOUT),
                "code passthrough",
            ),
            runs: Mutex::new(HashMap::new()),
            catalog: tokio::sync::Mutex::new(None),
            balance: Mutex::new(BalanceReading::default()),
            in_flight: Mutex::new(HashMap::new()),
            next: AtomicU64::new(0),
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

    fn flights(&self) -> std::sync::MutexGuard<'_, HashMap<u64, f64>> {
        self.in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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

    /// The operator root (`…/api/operator`) and the key; a key that is not
    /// Carpe Diem's is refused.
    fn upstream(&self) -> Result<(String, Redacted<String>), Refusal> {
        let (root, key) = match &self.source {
            Source::Settings => {
                let (base, key) =
                    crate::carpe_diem::settings::credentials().ok_or_else(Refusal::no_key)?;
                (crate::carpe_diem::settings::operator_root_of(&base), key)
            }
            Source::Fixed { root, key } => (root.clone(), key.clone()),
        };
        if !key.expose_str().starts_with("cdm_") {
            return Err(Refusal::no_key());
        }
        Ok((root.trim_end_matches('/').to_string(), key))
    }

    /// The run a request's token names, if any (constant time over every
    /// run's token).
    fn run_for(&self, given: Option<&str>) -> Option<Arc<PassRun>> {
        use subtle::ConstantTimeEq as _;
        let given = given?.as_bytes();
        let mut found = None;
        for run in self.runs().values() {
            if bool::from(given.ct_eq(run.token.as_bytes())) {
                found = Some(run.clone());
            }
        }
        found
    }

    /// The closed list, read again past [`CATALOG_FRESH`]; an error when it
    /// cannot be read or comes back empty.
    async fn catalog(&self, root: &str) -> Result<Arc<Catalog>, Refusal> {
        let mut cached = self.catalog.lock().await;
        if let Some((at, catalog)) = cached.as_ref() {
            if at.elapsed() < CATALOG_FRESH {
                return Ok(catalog.clone());
            }
        }
        let models = self.get_json(root, "/v1/models", None).await;
        let pricing = self.get_json(root, "/pricing", None).await;
        let (Some(models), Some(pricing)) = (models, pricing) else {
            *cached = None;
            return Err(Refusal::catalog_unreadable());
        };
        let catalog = text_catalog(&models, &pricing);
        if catalog.is_empty() {
            *cached = None;
            return Err(Refusal::catalog_unreadable());
        }
        let catalog = Arc::new(catalog);
        *cached = Some((Instant::now(), catalog.clone()));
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
        record_egress(
            self,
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
    async fn check_balance(
        &self,
        root: &str,
        key: &Redacted<String>,
        floor_usd: f64,
    ) -> Result<(), Refusal> {
        let fresh = self
            .balance()
            .at
            .is_some_and(|at| at.elapsed() < BALANCE_FRESH);
        if !fresh {
            let read = match &self.source {
                Source::Settings => crate::carpe_diem::settings::carpe_diem_get_credits()
                    .await
                    .ok()
                    .map(|credits| credits.available_credits),
                Source::Fixed { .. } => self
                    .get_json(root, "/v1/credits", Some(key))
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
        // The sentence names the balance; the decision also takes away
        // every reservation in flight, this request's own included.
        let balance = reading.available_usd - reading.spent_since;
        let left = balance - in_flight;
        if left <= floor_usd {
            return Err(Refusal::new(
                402,
                "billing_error",
                crate::tr!(
                    "Your Carpe Diem balance is {balance}, at or under the {floor} this run keeps in reserve. Add credits, then try again.",
                    balance = dollars(balance.max(0.0)),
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
        let (root, _) = self.upstream()?;
        let catalog = self.catalog(&root).await?;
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
        let run = Arc::new(PassRun {
            run_id: open.run_id.clone(),
            token: token.clone(),
            low_balance_usd: low_balance,
            state: Mutex::new(RunState {
                budget_usd: budget,
                ..RunState::default()
            }),
        });
        self.runs().insert(open.run_id.clone(), run);
        Ok(Grant {
            run_id: open.run_id,
            base_url: format!("http://127.0.0.1:{port}"),
            token: Redacted::new(token),
            model: open.model,
            small_fast_model: small_fast,
        })
    }

    pub(crate) fn close_run(&self, run_id: &str) -> Option<PassStats> {
        self.runs().remove(run_id).map(|run| run.stats())
    }

    pub(crate) fn run(&self, run_id: &str) -> Option<Arc<PassRun>> {
        self.runs().get(run_id).cloned()
    }

    pub(crate) fn set_budget(&self, run_id: &str, budget_usd: f64) -> Result<(), Refusal> {
        let budget = valid_budget(budget_usd)?;
        let run = self.run(run_id).ok_or_else(Refusal::unauthorized)?;
        run.lock().budget_usd = budget;
        Ok(())
    }
}

/// The operator's text models that it prices: `/v1/models` entries whose
/// `carpe_diem_type` is `text`, with both prices finite and not negative.
fn text_catalog(models: &serde_json::Value, pricing: &serde_json::Value) -> Catalog {
    let entries = models
        .get("data")
        .and_then(serde_json::Value::as_array)
        .or_else(|| models.as_array());
    let text: std::collections::HashSet<&str> = entries
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry
                .get("carpe_diem_type")
                .and_then(serde_json::Value::as_str)
                == Some("text")
        })
        .filter_map(|entry| entry.get("id")?.as_str())
        .collect();
    let price = |entry: &serde_json::Value, name: &str| {
        entry
            .get(name)
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite() && *value >= 0.0)
    };
    pricing
        .get("models")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let model = entry.get("model")?.as_str()?;
            if !text.contains(model) {
                return None;
            }
            Some((
                model.to_string(),
                Rates {
                    input: price(entry, "inputPrice")?,
                    output: price(entry, "outputPrice")?,
                    cache_read: price(entry, "cacheInputPrice"),
                    cache_write: price(entry, "cacheWritePrice"),
                },
            ))
        })
        .collect()
}

fn random_token() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[allow(clippy::too_many_arguments)]
fn record_egress(
    service: &Service,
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
    service
        .recorded
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(entry.clone());
    #[cfg(not(test))]
    let _ = service;
    crate::egress_ledger::record(entry);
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

async fn write_refusal(stream: &mut TcpStream, refusal: &Refusal) -> std::io::Result<()> {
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
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}

async fn write_chunk(stream: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    stream
        .write_all(format!("{:x}\r\n", bytes.len()).as_bytes())
        .await?;
    stream.write_all(bytes).await?;
    stream.write_all(b"\r\n").await?;
    stream.flush().await
}

/// Serves the passthrough on `listener` until the process ends.
pub(crate) async fn serve(listener: std::net::TcpListener, service: Arc<Service>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let slots = Arc::new(tokio::sync::Semaphore::new(CONNECTIONS));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                let service = service.clone();
                tokio::spawn(async move {
                    let _ = handle(stream, &service).await;
                    drop(slot);
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

/// What a request asks for, read from its body.
struct Ask {
    model: String,
    max_tokens: u64,
}

fn read_ask(body: &[u8]) -> Result<Ask, Refusal> {
    let invalid = |message: &str| Refusal::new(400, "invalid_request_error", message.to_string());
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| invalid("The body is not JSON."))?;
    let model = value
        .get("model")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| invalid("model: a model is required."))?
        .to_string();
    let max_tokens = value
        .get("max_tokens")
        .and_then(serde_json::Value::as_u64)
        .filter(|max| *max > 0)
        .ok_or_else(|| invalid("max_tokens: a positive number is required."))?;
    Ok(Ask { model, max_tokens })
}

async fn handle(mut stream: TcpStream, service: &Service) -> std::io::Result<()> {
    let Ok(Some(mut head)) = tokio::time::timeout(HEAD_DEADLINE, read_head(&mut stream)).await
    else {
        return Ok(());
    };
    // A page in a browser can reach a loopback port; it always says where
    // it comes from. An engine never does.
    if head.header("origin").is_some() {
        return write_refusal(
            &mut stream,
            &Refusal::new(403, "permission_error", "Forbidden.".into()),
        )
        .await;
    }
    let Some(run) = service.run_for(head.token()) else {
        return write_refusal(&mut stream, &Refusal::unauthorized()).await;
    };
    let (path, query) = head
        .target
        .split_once('?')
        .map_or((head.target.as_str(), None), |(path, query)| {
            (path, Some(query))
        });
    if path != "/v1/messages" {
        return write_refusal(
            &mut stream,
            &Refusal::new(404, "not_found_error", "Not found.".into()),
        )
        .await;
    }
    if head.method != "POST" {
        return write_refusal(
            &mut stream,
            &Refusal::new(405, "invalid_request_error", "Use POST.".into()),
        )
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
        return write_refusal(
            &mut stream,
            &Refusal::new(
                411,
                "invalid_request_error",
                "A body needs its length.".into(),
            ),
        )
        .await;
    };
    if length > MAX_REQUEST_BYTES {
        return write_refusal(
            &mut stream,
            &Refusal::new(
                413,
                "request_too_large",
                crate::tr!("This request is too large to send. Shorten it, then try again."),
            ),
        )
        .await;
    }
    let Ok(Some(body)) =
        tokio::time::timeout(BODY_DEADLINE, read_body(&mut stream, &mut head, length)).await
    else {
        return Ok(());
    };
    match relay(&mut stream, service, &run, &head, query, body).await {
        Ok(()) => Ok(()),
        Err(refusal) => write_refusal(&mut stream, &refusal).await,
    }
}

/// Relays one request, or says why not. Every path that began a request
/// settles or abandons it.
async fn relay(
    stream: &mut TcpStream,
    service: &Service,
    run: &Arc<PassRun>,
    head: &Head,
    query: Option<String>,
    body: Vec<u8>,
) -> Result<(), Refusal> {
    let refused = |refusal: Refusal| {
        run.lock().stats.refused += 1;
        refusal
    };
    let ask = read_ask(&body)?;
    let (root, key) = service.upstream().map_err(refused)?;
    let catalog = service.catalog(&root).await.map_err(refused)?;
    let Some(rates) = catalog.get(&ask.model).copied() else {
        return Err(refused(Refusal::unknown_model(&ask.model)));
    };
    let request_bytes = body.len() as u64;
    // The most this request can cost: every answer, streamed or not, is
    // relayed only when it fits. `max_tokens` is never lowered to make it
    // fit (ADR-0128, addendum).
    let ceiling = rates.ceiling_usd(request_bytes, ask.max_tokens);
    let id = run.begin(ceiling)?;
    let flight = service.next.fetch_add(1, Ordering::Relaxed);
    service.flights().insert(flight, ceiling);
    let land = |service: &Service| {
        service.flights().remove(&flight);
    };
    if let Err(refusal) = service
        .check_balance(&root, &key, run.low_balance_usd)
        .await
    {
        land(service);
        run.abandon(id, true);
        return Err(refusal);
    }
    let started = Instant::now();
    let url = match &query {
        Some(query) => format!("{root}/v1/messages?{query}"),
        None => format!("{root}/v1/messages"),
    };
    let mut request = service
        .client
        .post(url)
        .bearer_auth(key.expose_str())
        .header("content-type", "application/json")
        .header(
            "anthropic-version",
            head.header("anthropic-version")
                .filter(|value| visible_ascii(value))
                .unwrap_or(ANTHROPIC_VERSION),
        );
    if let Some(beta) = head
        .header("anthropic-beta")
        .filter(|value| visible_ascii(value))
    {
        request = request.header("anthropic-beta", beta);
    }
    let purpose = format!("code run {}", run.run_id);
    let sent = request.body(body).send().await;
    let mut response = match sent {
        Ok(response) => response,
        Err(error) => {
            // Never connected: nothing was billed. Anything later may have
            // been: counted at the ceiling. The reservation goes only once
            // the cost is counted, so no check sees neither.
            if error.is_connect() {
                run.abandon(id, false);
            } else {
                settle_unmetered(service, run, id, &ask.model, ceiling, Unmetered::Cut, false);
            }
            land(service);
            record_egress(
                service,
                &root,
                purpose,
                "POST",
                request_bytes,
                0,
                None,
                started,
                Some(ask.model.clone()),
            );
            return Err(Refusal::unavailable());
        }
    };
    let status = response.status().as_u16();
    if let Some(credits) = response
        .headers()
        .get("x-carpe-available-credits")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|credits| credits.is_finite())
    {
        service.observe_balance(credits);
    }
    if !response.status().is_success() {
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        let mut answer = Vec::new();
        while let Ok(Some(chunk)) = response.chunk().await {
            answer.extend_from_slice(&chunk);
            if answer.len() > MAX_ERROR_BODY {
                break;
            }
        }
        land(service);
        // An operator's refusal is not billed (carpe-diem-errors).
        run.abandon(id, false);
        record_egress(
            service,
            &root,
            purpose,
            "POST",
            request_bytes,
            answer.len() as u64,
            Some(status),
            started,
            Some(ask.model.clone()),
        );
        return Err(upstream_refusal(status, &answer, retry_after));
    }
    let streamed = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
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
    let mut client_gone = stream.write_all(head_out.as_bytes()).await.is_err();
    let mut cut_for_budget = false;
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
        estimate = rates.cost_usd(meter.running(request_bytes));
        let reserved = ceiling.max(estimate);
        service.flights().insert(flight, reserved);
        if !run.running(id, reserved) {
            cut_for_budget = true;
            let frame = format!(
                "event: error\ndata: {}\n\n",
                Refusal::budget(run.budget_usd()).body()
            );
            let _ = write_chunk(stream, frame.as_bytes()).await;
            let _ = stream.write_all(b"0\r\n\r\n").await;
            break;
        }
        if write_chunk(stream, &chunk).await.is_err() {
            client_gone = true;
        }
        forwarded += chunk.len() as u64;
    }
    // A clean end of the chunked answer only when the upstream ended
    // cleanly: a broken upstream leaves the engine an answer it can tell
    // is incomplete.
    if !cut_for_budget && !client_gone && !upstream_broke {
        let _ = stream.write_all(b"0\r\n\r\n").await;
    }
    let _ = stream.flush().await;
    drop(response);
    record_egress(
        service,
        &root,
        purpose,
        "POST",
        request_bytes,
        forwarded,
        Some(status),
        started,
        Some(ask.model.clone()),
    );
    let outcome = if cut_for_budget || client_gone || upstream_broke {
        Outcome::Unmetered(Unmetered::Cut)
    } else {
        meter.outcome()
    };
    match outcome {
        Outcome::Metered(usage) => {
            let cost = rates.cost_usd(usage);
            service.balance().spent_since += cost;
            run.settle(id, cost, Some(usage), false);
            let line = format!(
                "code passthrough call: run {}, host {}, model {}, {request_bytes} bytes sent, {forwarded} received, tokens in {} out {} cache read {} cache written {}, ${cost:.6}",
                run.run_id,
                host_of(&root),
                ask.model,
                usage.input,
                usage.output,
                usage.cache_read,
                usage.cache_creation,
            );
            service.log(false, line);
        }
        Outcome::Unmetered(why) => {
            // Never under what the answer was seen to cost: an answer longer
            // than it said goes past its ceiling.
            let counted = ceiling.max(estimate);
            settle_unmetered(service, run, id, &ask.model, counted, why, cut_for_budget);
        }
    }
    // The reservation goes once the cost is counted.
    land(service);
    Ok(())
}

/// An answer whose usage is unknown: counted at its ceiling, said in the
/// log.
fn settle_unmetered(
    service: &Service,
    run: &PassRun,
    id: u64,
    model: &str,
    ceiling_usd: f64,
    why: Unmetered,
    cut_for_budget: bool,
) {
    service.balance().spent_since += ceiling_usd;
    run.settle(id, ceiling_usd, None, cut_for_budget);
    service.log(
        true,
        format!(
            "code passthrough: no usage for this answer ({}), counted at its ceiling: run {}, model {model}, ${ceiling_usd:.6}",
            why.as_str(),
            run.run_id,
        ),
    );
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
        .get_or_init(|| match start() {
            Ok(started) => Some(started),
            Err(error) => {
                tracing::warn!(%error, "code passthrough did not start");
                None
            }
        })
        .as_ref()
}

/// Binds loopback only, then serves on a thread of its own with its own
/// small runtime, as the code service does.
fn start() -> std::io::Result<(Arc<Service>, u16)> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let service = Service::new(Source::Settings);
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
/// list, its budget against the run's bounds. The grant carries the token
/// and the engine's variables.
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

/// Closes a run: its token is refused from now on. Its stats stay readable.
pub fn close_run(run_id: &str) -> Option<PassStats> {
    let stats = started()?.0.close_run(run_id)?;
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
