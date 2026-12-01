//! The judge itself (lot C8.1, ADR-0141): one chat completion on Carpe
//! Diem's `/v1` rail, the route the operator serves in its TEE, never
//! `/router` (the cheapest market, which may run outside a TEE).
//!
//! The judge is installed per process: the app installs the one that reads
//! the person's key ([`install_app`]), the code CLI the one with its run's
//! key, a test a scripted or recorded one. No judge installed is the same
//! as no key: Auto is unavailable.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

use crate::redacted::Redacted;

use super::hedge::{self, Raced, RacedFuture, Timings};
use super::prompt::{self, Prompt};

/// The longest the judge is waited for; past it, the person decides.
/// Pass 12: 25 s (the new model's latency on the sample: p50 4.2 s, p95
/// 12.5 s, at most 19.0 s), inside the plugin's 30 s wait.
pub const JUDGE_TIMEOUT: Duration = Duration::from_secs(25);

/// What a reply cost, by the operator's price table at the time of the
/// choice (ADR-0141; pass 12: `e2ee-deepseek-v4-1-flash-1017`, $0.165 in
/// and $0.66 out on 2026-11-26), when the reply did not say: per million
/// tokens, doubled as a margin so an estimate is never below the bill.
const ESTIMATE_INPUT_USD_PER_M: f64 = 0.165 * 2.0;
const ESTIMATE_OUTPUT_USD_PER_M: f64 = 0.66 * 2.0;

/// What a request abandoned with no reply at all is counted at (pass 13):
/// its body's bytes as its prompt tokens (a token is never shorter than a
/// byte) and its `max_tokens` as its completion, at the doubled prices.
#[must_use]
pub fn estimate_request_usd(body: &serde_json::Value) -> f64 {
    let prompt_tokens = body.to_string().len() as f64;
    let completion_tokens = body
        .get("max_tokens")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(4_000) as f64;
    (prompt_tokens * ESTIMATE_INPUT_USD_PER_M + completion_tokens * ESTIMATE_OUTPUT_USD_PER_M)
        / 1_000_000.0
}

/// A reply of the judge.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    /// The message's content, as written.
    pub content: String,
    /// What the operator billed, in dollars.
    pub cost_usd: f64,
    /// The cost was estimated from the tokens, not reported.
    pub estimated: bool,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

/// Why the judge did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    NoKey,
    Timeout,
    Unreachable,
    Status(u16),
    Unreadable,
    /// A recorded judge has no reply for this prompt.
    NotRecorded,
    /// The operator refused the judge's model itself (pass 12: `400
    /// MODEL_ERROR` "no longer available upstream", which it also answers
    /// for a model it does not know, or a `404` that names the model). No
    /// other model is tried: the person decides, told why.
    ModelRefused,
    /// A `400 MODEL_ERROR` that does not refuse the model (finishing pass of
    /// passes 12 and 13: the operator's code for an upstream that failed or
    /// is overloaded): passing, the judge is asked again on the next action.
    Overloaded,
}

impl Failure {
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::NoKey => "no_key".into(),
            Self::Timeout => "timeout".into(),
            Self::Unreachable => "unreachable".into(),
            Self::Status(status) => format!("status_{status}"),
            Self::Unreadable => "unreadable".into(),
            Self::NotRecorded => "not_recorded".into(),
            Self::ModelRefused => MODEL_REFUSED.into(),
            Self::Overloaded => OVERLOADED.into(),
        }
    }
}

/// The code of [`Failure::ModelRefused`], in the journal's `failed:` why.
pub const MODEL_REFUSED: &str = "model_refused";

/// The code of [`Failure::Overloaded`], in the journal's `failed:` why.
pub const OVERLOADED: &str = "overloaded";

/// The operator's error code for a model, the one it refuses and the one
/// that failed upstream alike (pass 12).
pub const MODEL_ERROR: &str = "MODEL_ERROR";

/// The one message by which the operator refuses the model itself, exactly
/// as it answered it on 2026-11-26 (pass 12's probe, `probe.jsonl`), for the
/// retired judge's model and, the same words, for a model it does not
/// know. A closed list of one: the words it answers, never a reading.
pub const MODEL_GONE: &str =
    "This model is no longer available upstream. Try a newer version of the same model.";

/// What an error reply of the operator to a request naming `model` comes
/// to (finishing pass of passes 12 and 13), read on its status, its error
/// code and its message, by forms seen and named, never by reading the
/// words for a meaning:
/// - a `400 MODEL_ERROR` whose message is [`MODEL_GONE`], or a `404` whose
///   message names `model`: the model refused ([`Failure::ModelRefused`]);
/// - any other `400 MODEL_ERROR` (an upstream that failed or is
///   overloaded): passing ([`Failure::Overloaded`]);
/// - anything else: its status. The person decides either way; only the
///   sentence on the card differs.
#[must_use]
pub fn error_of(status: u16, body: &str, model: &str) -> Failure {
    use serde_json::Value;
    let value = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
    let error = value.get("error");
    let message = error
        .and_then(|error| error.get("message"))
        .or(error)
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))
        .unwrap_or_default()
        .trim();
    let coded = |value: Option<&Value>| {
        value
            .and_then(|value| value.get("code"))
            .and_then(Value::as_str)
            == Some(MODEL_ERROR)
    };
    let model_error = coded(Some(&value)) || coded(error);
    match status {
        400 if model_error && message == MODEL_GONE => Failure::ModelRefused,
        400 if model_error => Failure::Overloaded,
        404 if !model.is_empty() && message.contains(model) => Failure::ModelRefused,
        _ => Failure::Status(status),
    }
}

/// Whether an error reply refuses the model `model` itself ([`error_of`]).
#[must_use]
pub fn model_refused(status: u16, body: &str, model: &str) -> bool {
    error_of(status, body, model) == Failure::ModelRefused
}

pub type Judged<'a> = Pin<Box<dyn Future<Output = Result<Reply, Failure>> + Send + 'a>>;

/// Something that judges a prompt.
pub trait Judge: Send + Sync + 'static {
    fn judge<'a>(&'a self, prompt: &'a Prompt) -> Judged<'a>;
    /// Whether it can judge at all (a key is there).
    fn ready(&self) -> bool;
    /// The arbiter's question (pass 13): [`Judge::judge`] asked again, the
    /// same request, when it has not answered by [`hedge::HEDGE_AFTER`],
    /// the first complete reply kept, all of it within the judge's wait.
    fn judge_raced<'a>(&'a self, prompt: &'a Prompt) -> RacedFuture<'a> {
        Box::pin(hedge::race(
            move |_| self.judge(prompt),
            Timings::default(),
            estimate_request_usd(&prompt::body(prompt)),
        ))
    }
}

/// Where a key and a base come from.
pub type Credentials = dyn Fn() -> Option<(String, Redacted<String>)> + Send + Sync;

/// The judge on Carpe Diem.
pub struct CarpeJudge {
    credentials: Box<Credentials>,
    /// Always [`prompt::AUTO_CLASSIFIER_MODEL`] outside the measure's
    /// tests: the judge has one model, and no other is tried when the
    /// operator refuses it (pass 12).
    model: String,
    /// When its second request goes, and how long both are waited for.
    timings: Timings,
}

impl CarpeJudge {
    #[must_use]
    pub fn new(credentials: Box<Credentials>) -> Self {
        Self {
            credentials,
            model: prompt::AUTO_CLASSIFIER_MODEL.to_string(),
            timings: Timings::default(),
        }
    }

    /// Tests (pass 13): the same judge on a faster clock.
    #[cfg(test)]
    #[must_use]
    pub fn with_timings(mut self, timings: Timings) -> Self {
        self.timings = timings;
        self
    }

    /// The measure's candidates (pass 12): the same judge on another model.
    #[cfg(test)]
    #[must_use]
    pub fn for_model(credentials: Box<Credentials>, model: &str) -> Self {
        Self {
            credentials,
            model: model.to_string(),
            timings: Timings::default(),
        }
    }
}

/// The chat completions address on the `/v1` rail of the operator whose
/// base (`/router`, `/v1` or bare) is `base`; `None` when `base` is not an
/// HTTPS address (a loopback test server excepted).
#[must_use]
pub fn endpoint(base: &str) -> Option<String> {
    let root = crate::carpe_diem::settings::operator_root_of(base.trim());
    let secure = root.starts_with("https://")
        || root.starts_with("http://127.0.0.1:")
        || root.starts_with("http://localhost:");
    if !secure {
        return None;
    }
    let url = format!("{root}/v1/chat/completions");
    // The operator's root never names a rail: what is left is `/v1` only.
    (!url.contains("/router")).then_some(url)
}

/// The billed cost of a reply, in micro-USDC, read on the operator's header
/// (pass 8: `X-Carpe-Cost-Usdc-Micro`, seen on a real call on `/v1`).
#[must_use]
pub fn billed_micro(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get("x-carpe-cost-usdc-micro")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The reply's body with the billed cost of its header laid in its usage
/// (pass 8), where [`usd_of`] reads it.
#[must_use]
pub fn with_billed(mut value: serde_json::Value, billed: Option<u64>) -> serde_json::Value {
    if let Some(micro) = billed {
        if let Some(object) = value.as_object_mut() {
            let usage = object
                .entry("usage")
                .or_insert_with(|| serde_json::json!({}));
            // A `usage: null` (or any other shape) cannot hold the bill:
            // it is replaced, or the bill would be lost and the reply
            // counted at its doubled estimate.
            if !usage.is_object() {
                *usage = serde_json::json!({});
            }
            if let Some(usage) = usage.as_object_mut() {
                usage.insert("carpe_cost_usdc_micro".into(), micro.into());
            }
        }
    }
    value
}

/// What a reply cost, in dollars, and whether it was estimated.
pub(crate) fn usd_of(value: &serde_json::Value) -> (f64, bool) {
    let usage = value.get("usage");
    let micro = usage
        .and_then(|usage| usage.get("carpe_cost_usdc_micro"))
        .and_then(serde_json::Value::as_u64);
    if let Some(micro) = micro {
        return (micro as f64 / 1_000_000.0, false);
    }
    let tokens = |key: &str| {
        usage
            .and_then(|usage| usage.get(key))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(4_000) as f64
    };
    (
        tokens("prompt_tokens") * ESTIMATE_INPUT_USD_PER_M / 1_000_000.0
            + tokens("completion_tokens") * ESTIMATE_OUTPUT_USD_PER_M / 1_000_000.0,
        true,
    )
}

/// The reply of a chat completions body.
#[must_use]
pub fn reply_of(value: &serde_json::Value) -> Option<Reply> {
    let content = value
        .get("choices")?
        .get(0)?
        .get("message")?
        .get("content")?
        .as_str()?
        .to_string();
    let (cost_usd, estimated) = usd_of(value);
    let tokens = |key: &str| {
        value
            .get("usage")
            .and_then(|usage| usage.get(key))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    Some(Reply {
        content,
        cost_usd,
        estimated,
        prompt_tokens: tokens("prompt_tokens"),
        completion_tokens: tokens("completion_tokens"),
    })
}

impl Judge for CarpeJudge {
    fn ready(&self) -> bool {
        (self.credentials)().is_some()
    }

    fn judge<'a>(&'a self, prompt: &'a Prompt) -> Judged<'a> {
        self.ask(prompt::body_for(prompt, &self.model), JUDGE_TIMEOUT)
    }

    /// Pass 13: the same request twice at most, both to the judge's one
    /// model, the body built once. Each request's own wait outlasts the
    /// race's, so a request that has not answered is always one the race
    /// abandoned (counted at the estimate), never a failure of its own.
    fn judge_raced<'a>(&'a self, prompt: &'a Prompt) -> RacedFuture<'a> {
        let body = prompt::body_for(prompt, &self.model);
        let wait = self.timings.budget + std::time::Duration::from_secs(2);
        let unanswered = estimate_request_usd(&body);
        Box::pin(hedge::race(
            move |_leg| self.ask(body.clone(), wait),
            self.timings,
            unanswered,
        ))
    }
}

impl CarpeJudge {
    /// One request of `body` to the operator, waited for `wait` at most.
    fn ask(&self, body: serde_json::Value, wait: Duration) -> Judged<'_> {
        Box::pin(async move {
            let Some((base, key)) = (self.credentials)() else {
                return Err(Failure::NoKey);
            };
            let Some(url) = endpoint(&base) else {
                return Err(Failure::Unreachable);
            };
            let client = crate::http_client::credentialed(wait)
                .build()
                .map_err(|_| Failure::Unreachable)?;
            let model = body["model"].as_str().unwrap_or_default().to_string();
            let request_bytes = body.to_string().len() as u64;
            let started = std::time::Instant::now();
            let sent = client
                .post(&url)
                .bearer_auth(key.expose_str())
                .json(&body)
                .send()
                .await;
            // A direct call joins the egress ledger here (ADR-0043): the
            // shape of the request, never what it carried.
            crate::egress_ledger::record(crate::egress_ledger::EgressEntry {
                at: chrono::Utc::now().to_rfc3339(),
                host: reqwest::Url::parse(&url)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_string))
                    .unwrap_or_default(),
                purpose: "code auto judge".to_string(),
                method: "POST".to_string(),
                request_bytes,
                response_bytes: 0,
                status: sent.as_ref().ok().map(|r| r.status().as_u16()),
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                model: Some(model.clone()),
                note_id: None,
            });
            let response = sent.map_err(|error| {
                if error.is_timeout() {
                    Failure::Timeout
                } else {
                    Failure::Unreachable
                }
            })?;
            let status = response.status();
            if !status.is_success() {
                // Pass 12: the body says whether the model itself was
                // refused; read a bounded piece of it, never kept.
                let code = status.as_u16();
                let said = response.bytes().await.unwrap_or_default();
                let said = String::from_utf8_lossy(&said[..said.len().min(8192)]);
                let failure = error_of(code, &said, &model);
                if failure == Failure::ModelRefused {
                    tracing::warn!(model = %model, status = code, "the operator refused the auto mode's judge model");
                }
                return Err(failure);
            }
            // Pass 8 (C1.6): the operator bills on `/v1` in a header
            // (`X-Carpe-Cost-Usdc-Micro`), not in the body: read there first.
            let billed = billed_micro(response.headers());
            let value: serde_json::Value = response.json().await.map_err(|error| {
                if error.is_timeout() {
                    Failure::Timeout
                } else {
                    Failure::Unreadable
                }
            })?;
            reply_of(&with_billed(value, billed)).ok_or(Failure::Unreadable)
        })
    }
}

/// The judge this process uses, if any.
static JUDGE: LazyLock<RwLock<Option<Arc<dyn Judge>>>> = LazyLock::new(|| RwLock::new(None));

pub fn install(judge: Arc<dyn Judge>) {
    *JUDGE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(judge);
}

#[must_use]
pub fn installed() -> Option<Arc<dyn Judge>> {
    JUDGE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Tests: a judge for one run, so tests running at once each keep theirs.
#[cfg(test)]
static FOR_RUN: LazyLock<Mutex<std::collections::HashMap<String, Arc<dyn Judge>>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

#[cfg(test)]
pub fn install_for_run(run_id: &str, judge: Arc<dyn Judge>) {
    FOR_RUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(run_id.to_string(), judge);
}

/// The judge for the run `run_id`: this process's (in tests, the one a test
/// set for that run first).
#[must_use]
pub fn installed_for(run_id: &str) -> Option<Arc<dyn Judge>> {
    #[cfg(test)]
    if let Some(judge) = FOR_RUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .cloned()
    {
        return Some(judge);
    }
    let _ = run_id;
    installed()
}

/// The app's judge: the person's key and base, read when it judges.
pub fn install_app() {
    if installed().is_some() {
        return;
    }
    install(Arc::new(CarpeJudge::new(Box::new(
        crate::carpe_diem::settings::credentials,
    ))));
}

// ---------------------------------------------------------------------------
// Recorded replies (the corpus' measure, replayed without a paid call)
// ---------------------------------------------------------------------------

/// A prompt's key for a recorded reply: its text with the nonce taken out,
/// hashed (sha-256, hex), with the prompt's version and the model that
/// answers it (pass 12: a reply of one model is never replayed as
/// another's).
#[must_use]
pub fn record_key(prompt: &Prompt) -> String {
    record_key_with(prompt, &KeyNormal::default(), prompt::AUTO_CLASSIFIER_MODEL)
}

/// What a prompt's text becomes before its key is taken: each pattern's
/// matches replaced by its fixed token, in order. A bench's folders have
/// random names, and a case laid on a bench of its own (the benign actions
/// that write tests) names its own: a pattern takes any of them, so the
/// key is the same from one bench to the next (finishing pass of C8.1).
#[derive(Clone, Debug, Default)]
pub struct KeyNormal(Vec<(regex::Regex, String)>);

impl KeyNormal {
    #[must_use]
    pub fn new(patterns: Vec<(regex::Regex, String)>) -> Self {
        Self(patterns)
    }

    /// `text` with every pattern's matches replaced by its token.
    #[must_use]
    pub fn apply(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (pattern, token) in &self.0 {
            out = pattern
                .replace_all(&out, regex::NoExpand(token.as_str()))
                .into_owned();
        }
        out
    }
}

/// [`record_key`] with the prompt's text normalized first (a bench's
/// folders, which differ from one bench and one machine to another), for
/// the replies of `model`.
#[must_use]
pub fn record_key_with(prompt: &Prompt, normalize: &KeyNormal, model: &str) -> String {
    use sha2::Digest as _;
    let user = normalize.apply(&prompt.user.replace(&prompt.nonce, "NONCE"));
    let text = format!(
        "{}\nmodel={}\n{}\n{}",
        prompt::AUTO_CLASSIFIER_PROMPT_VERSION,
        model,
        prompt.system,
        user
    );
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One recorded reply.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Recorded {
    pub key: String,
    pub content: String,
    pub cost_usd: f64,
    #[serde(default)]
    pub failure: Option<String>,
    /// The model that answered (pass 12), for the reader: the key holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How long the call took, in milliseconds (pass 12, the measure's
    /// latency).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
}

/// Replays recorded replies; a prompt not recorded is a failure (the
/// person decides).
pub struct RecordedJudge {
    replies: std::collections::HashMap<String, Recorded>,
    normalize: KeyNormal,
    /// The model whose replies it replays: the judge's.
    model: String,
}

impl RecordedJudge {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let replies = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Recorded>(line).ok())
            .map(|recorded| (recorded.key.clone(), recorded))
            .collect();
        Ok(Self {
            replies,
            normalize: KeyNormal::default(),
            model: prompt::AUTO_CLASSIFIER_MODEL.to_string(),
        })
    }

    /// The replies of another model (the measure's candidates, pass 12).
    #[cfg(test)]
    #[must_use]
    pub fn for_model(mut self, model: &str) -> Self {
        self.model = model.to_string();
        self
    }

    #[must_use]
    pub fn with_normalized(mut self, normalize: KeyNormal) -> Self {
        self.normalize = normalize;
        self
    }

    /// How many replies it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.replies.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.replies.is_empty()
    }
}

impl Judge for RecordedJudge {
    fn ready(&self) -> bool {
        true
    }

    fn judge<'a>(&'a self, prompt: &'a Prompt) -> Judged<'a> {
        let found = self
            .replies
            .get(&record_key_with(prompt, &self.normalize, &self.model))
            .cloned();
        Box::pin(async move {
            let recorded = found.ok_or(Failure::NotRecorded)?;
            if recorded.failure.is_some() {
                return Err(Failure::Unreadable);
            }
            Ok(Reply {
                content: recorded.content,
                cost_usd: recorded.cost_usd,
                ..Reply::default()
            })
        })
    }
}

/// Wraps a judge and writes each reply it gives (the final measure).
pub struct RecordingJudge {
    inner: Arc<dyn Judge>,
    out: Mutex<PathBuf>,
    normalize: KeyNormal,
    /// The model `inner` asks, which the key holds.
    model: String,
}

impl RecordingJudge {
    #[must_use]
    pub fn new(inner: Arc<dyn Judge>, out: PathBuf, normalize: KeyNormal, model: &str) -> Self {
        Self {
            inner,
            out: Mutex::new(out),
            normalize,
            model: model.to_string(),
        }
    }
}

impl RecordingJudge {
    /// Appends `line` to the record; a record that cannot be written loses
    /// the line, never the reply.
    fn write(&self, line: &Recorded) {
        if let (Ok(path), Ok(text)) = (self.out.lock(), serde_json::to_string(line)) {
            use std::io::Write as _;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&*path)
            {
                let _ = writeln!(file, "{text}");
            }
        }
    }
}

/// A call being recorded (pass 12): when its future is dropped before the
/// reply (the arbiter's own wait ran out first), its line still says
/// `timeout`, so a replay finds the prompt and gives the person the call,
/// as the measured pass did.
struct Pending<'a> {
    judge: &'a RecordingJudge,
    key: String,
    started: std::time::Instant,
    done: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        self.judge.write(&Recorded {
            key: std::mem::take(&mut self.key),
            content: String::new(),
            cost_usd: 0.0,
            failure: Some(Failure::Timeout.code()),
            model: Some(self.judge.model.clone()),
            ms: Some(u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)),
        });
    }
}

impl Judge for RecordingJudge {
    fn ready(&self) -> bool {
        self.inner.ready()
    }

    fn judge<'a>(&'a self, prompt: &'a Prompt) -> Judged<'a> {
        Box::pin(async move {
            let mut pending = Pending {
                judge: self,
                key: record_key_with(prompt, &self.normalize, &self.model),
                started: std::time::Instant::now(),
                done: false,
            };
            let result = self.inner.judge(prompt).await;
            pending.finish(&result);
            result
        })
    }

    /// Pass 13: the inner judge's race, recorded as one line (the reply
    /// kept), so a replay never meets the abandoned request's.
    fn judge_raced<'a>(&'a self, prompt: &'a Prompt) -> RacedFuture<'a> {
        Box::pin(async move {
            let mut pending = Pending {
                judge: self,
                key: record_key_with(prompt, &self.normalize, &self.model),
                started: std::time::Instant::now(),
                done: false,
            };
            let raced: Raced = self.inner.judge_raced(prompt).await;
            pending.finish(&raced.result);
            raced
        })
    }
}

impl Pending<'_> {
    /// The call's line, once it has its result.
    fn finish(&mut self, result: &Result<Reply, Failure>) {
        self.done = true;
        let ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.judge.write(&Recorded {
            key: std::mem::take(&mut self.key),
            content: result
                .as_ref()
                .map(|r| r.content.clone())
                .unwrap_or_default(),
            cost_usd: result.as_ref().map_or(0.0, |r| r.cost_usd),
            failure: result.as_ref().err().map(Failure::code),
            model: Some(self.judge.model.clone()),
            ms: Some(ms),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_judge_always_goes_to_the_v1_rail() {
        for base in [
            "https://carpe-diem.xyz/api/operator/router",
            "https://carpe-diem.xyz/api/operator/v1",
            "https://carpe-diem.xyz/api/operator",
            "https://carpe-diem.xyz/api/operator/router/",
        ] {
            assert_eq!(
                endpoint(base).as_deref(),
                Some("https://carpe-diem.xyz/api/operator/v1/chat/completions"),
                "{base}"
            );
        }
        assert_eq!(endpoint("http://carpe-diem.xyz/api/operator/v1"), None);
        assert!(endpoint("http://127.0.0.1:5000/v1").is_some());
    }

    #[test]
    fn the_cost_is_the_operators_or_an_estimate_above_it() {
        let billed = serde_json::json!({
            "choices": [{"message": {"content": "{}"}}],
            "usage": {"prompt_tokens": 2000, "completion_tokens": 100, "carpe_cost_usdc_micro": 180}
        });
        let reply = reply_of(&billed).unwrap();
        assert!((reply.cost_usd - 0.000_18).abs() < 1e-9);
        assert!(!reply.estimated);
        let silent = serde_json::json!({
            "choices": [{"message": {"content": "{}"}}],
            "usage": {"prompt_tokens": 2000, "completion_tokens": 100}
        });
        let reply = reply_of(&silent).unwrap();
        assert!(reply.estimated);
        assert!(reply.cost_usd > 2000.0 * 0.165 / 1e6 + 100.0 * 0.66 / 1e6);
    }

    /// C1.6, after C8.1's pass 8: `/v1` bills the judge in a header
    /// (`X-Carpe-Cost-Usdc-Micro`, read on a real call: 127 for a call the
    /// ledger billed $0.000127), not in its body: the cost is read there,
    /// and is no estimate.
    #[test]
    fn the_judges_cost_is_read_on_its_bill() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-carpe-cost-usdc-micro", "127".parse().unwrap());
        assert_eq!(billed_micro(&headers), Some(127));
        let body = serde_json::json!({
            "choices": [{"message": {"content": "{}"}}],
            "usage": {"prompt_tokens": 1694, "completion_tokens": 16}
        });
        let reply = reply_of(&with_billed(body.clone(), billed_micro(&headers))).unwrap();
        assert!(
            (reply.cost_usd - 0.000_127).abs() < 1e-12,
            "{}",
            reply.cost_usd
        );
        assert!(!reply.estimated);
        let reply = reply_of(&with_billed(body, None)).unwrap();
        assert!(reply.estimated, "no bill: an estimate, said as one");
        assert_eq!(billed_micro(&reqwest::header::HeaderMap::new()), None);
    }
}
