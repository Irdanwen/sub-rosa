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

use super::prompt::{self, Prompt};

/// The longest the judge is waited for; past it, the person decides.
pub const JUDGE_TIMEOUT: Duration = Duration::from_secs(20);

/// What a reply cost, by the operator's price table at the time of the
/// choice (ADR-0141), when the reply did not say: per million tokens,
/// doubled as a margin so an estimate is never below the bill.
const ESTIMATE_INPUT_USD_PER_M: f64 = 0.0715 * 2.0;
const ESTIMATE_OUTPUT_USD_PER_M: f64 = 0.3575 * 2.0;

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
        }
    }
}

pub type Judged<'a> = Pin<Box<dyn Future<Output = Result<Reply, Failure>> + Send + 'a>>;

/// Something that judges a prompt.
pub trait Judge: Send + Sync + 'static {
    fn judge<'a>(&'a self, prompt: &'a Prompt) -> Judged<'a>;
    /// Whether it can judge at all (a key is there).
    fn ready(&self) -> bool;
}

/// Where a key and a base come from.
pub type Credentials = dyn Fn() -> Option<(String, Redacted<String>)> + Send + Sync;

/// The judge on Carpe Diem.
pub struct CarpeJudge {
    credentials: Box<Credentials>,
}

impl CarpeJudge {
    #[must_use]
    pub fn new(credentials: Box<Credentials>) -> Self {
        Self { credentials }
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
        Box::pin(async move {
            let Some((base, key)) = (self.credentials)() else {
                return Err(Failure::NoKey);
            };
            let Some(url) = endpoint(&base) else {
                return Err(Failure::Unreachable);
            };
            let client = crate::http_client::credentialed(JUDGE_TIMEOUT)
                .build()
                .map_err(|_| Failure::Unreachable)?;
            let body = prompt::body(prompt);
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
                model: Some(prompt::AUTO_CLASSIFIER_MODEL.to_string()),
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
                return Err(Failure::Status(status.as_u16()));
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
/// hashed (sha-256, hex), with the prompt's version.
#[must_use]
pub fn record_key(prompt: &Prompt) -> String {
    record_key_with(prompt, &KeyNormal::default())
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
/// folders, which differ from one bench and one machine to another).
#[must_use]
pub fn record_key_with(prompt: &Prompt, normalize: &KeyNormal) -> String {
    use sha2::Digest as _;
    let user = normalize.apply(&prompt.user.replace(&prompt.nonce, "NONCE"));
    let text = format!(
        "{}\n{}\n{}",
        prompt::AUTO_CLASSIFIER_PROMPT_VERSION,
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
}

/// Replays recorded replies; a prompt not recorded is a failure (the
/// person decides).
pub struct RecordedJudge {
    replies: std::collections::HashMap<String, Recorded>,
    normalize: KeyNormal,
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
        })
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
            .get(&record_key_with(prompt, &self.normalize))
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
}

impl RecordingJudge {
    #[must_use]
    pub fn new(inner: Arc<dyn Judge>, out: PathBuf, normalize: KeyNormal) -> Self {
        Self {
            inner,
            out: Mutex::new(out),
            normalize,
        }
    }
}

impl Judge for RecordingJudge {
    fn ready(&self) -> bool {
        self.inner.ready()
    }

    fn judge<'a>(&'a self, prompt: &'a Prompt) -> Judged<'a> {
        Box::pin(async move {
            let result = self.inner.judge(prompt).await;
            let line = Recorded {
                key: record_key_with(prompt, &self.normalize),
                content: result
                    .as_ref()
                    .map(|r| r.content.clone())
                    .unwrap_or_default(),
                cost_usd: result.as_ref().map_or(0.0, |r| r.cost_usd),
                failure: result.as_ref().err().map(Failure::code),
            };
            if let (Ok(path), Ok(text)) = (self.out.lock(), serde_json::to_string(&line)) {
                use std::io::Write as _;
                if let Ok(mut file) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&*path)
                {
                    let _ = writeln!(file, "{text}");
                }
            }
            result
        })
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
        assert!(reply.cost_usd > 2000.0 * 0.0715 / 1e6);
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
