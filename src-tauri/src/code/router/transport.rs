//! What the oracle reaches the operator through: the live catalog and one
//! chat completion on the `/v1` rail (never `/router`). A trait, so every
//! rule above it is a test with a scripted operator.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use crate::code::auto::judge::{self, Failure, Reply};
use crate::redacted::Redacted;

use super::Candidate;

pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The longest an oracle answer is waited for.
pub const ORACLE_TIMEOUT: Duration = Duration::from_secs(80);
/// The wait to connect, shorter than the whole call: a connection that is
/// not made in this time was never made, so nothing was sent and nothing is
/// counted (the system's own limit, 30 to 75 s, no longer decides it).
pub const ORACLE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub trait Operator: Send + Sync + 'static {
    /// The text models served now; none when it cannot be read.
    fn catalog(&self) -> Boxed<'_, Option<Vec<Candidate>>>;
    /// One chat completion of `body`.
    fn chat(&self, body: serde_json::Value) -> Boxed<'_, Result<Reply, Failure>>;
}

type Credentials = dyn Fn() -> Option<(String, Redacted<String>)> + Send + Sync;

/// The operator, with the person's key and base read when it is asked.
pub struct CarpeOperator {
    credentials: Box<Credentials>,
}

impl CarpeOperator {
    #[must_use]
    pub fn new(credentials: Box<Credentials>) -> Self {
        Self { credentials }
    }
}

/// The client of every oracle call: the whole call is bounded by
/// [`ORACLE_TIMEOUT`] and the connection by the shorter
/// [`ORACLE_CONNECT_TIMEOUT`].
pub(super) fn oracle_client() -> Result<reqwest::Client, reqwest::Error> {
    crate::http_client::credentialed(ORACLE_TIMEOUT)
        .connect_timeout(ORACLE_CONNECT_TIMEOUT)
        .build()
}

impl Operator for CarpeOperator {
    fn catalog(&self) -> Boxed<'_, Option<Vec<Candidate>>> {
        Box::pin(async {
            let models =
                tokio::time::timeout(Duration::from_secs(8), crate::june_api::list_models("text"))
                    .await
                    .ok()?
                    .ok()?;
            Some(models.iter().map(Candidate::from_dto).collect())
        })
    }

    fn chat(&self, body: serde_json::Value) -> Boxed<'_, Result<Reply, Failure>> {
        Box::pin(async move {
            let Some((base, key)) = (self.credentials)() else {
                return Err(Failure::NoKey);
            };
            let Some(url) = judge::endpoint(&base) else {
                return Err(Failure::Unreachable);
            };
            let client = oracle_client().map_err(|_| Failure::Unreachable)?;
            let model = body["model"].as_str().unwrap_or_default().to_string();
            let request_bytes = body.to_string().len() as u64;
            let started = std::time::Instant::now();
            let sent = client
                .post(&url)
                .bearer_auth(key.expose_str())
                .json(&body)
                .send()
                .await;
            crate::egress_ledger::record(crate::egress_ledger::EgressEntry {
                at: chrono::Utc::now().to_rfc3339(),
                host: reqwest::Url::parse(&url)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_string))
                    .unwrap_or_default(),
                purpose: "code oracle".to_string(),
                method: "POST".to_string(),
                request_bytes,
                response_bytes: 0,
                status: sent.as_ref().ok().map(|r| r.status().as_u16()),
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                model: Some(model.clone()),
                note_id: None,
            });
            let response = sent.map_err(|error| send_failure(&error))?;
            let status = response.status();
            if !status.is_success() {
                let code = status.as_u16();
                let said = response.bytes().await.unwrap_or_default();
                let said = String::from_utf8_lossy(&said[..said.len().min(8192)]);
                return Err(judge::error_of(code, &said, &model));
            }
            let billed = judge::billed_micro(response.headers());
            let value: serde_json::Value = response.json().await.map_err(|error| {
                if error.is_timeout() {
                    Failure::Timeout
                } else {
                    Failure::Unreadable
                }
            })?;
            judge::reply_of(&judge::with_billed(value, billed)).ok_or(Failure::Unreadable)
        })
    }
}

/// What a request that did not come back says of the call: a connection
/// that was refused or never made, whether it failed at once or ran out of
/// time connecting (nothing was sent), is `Unreachable` and counts nothing;
/// a line that went quiet or was cut AFTER the request was sent is
/// `Timeout`, which counts the whole hold, because the operator may have
/// billed it (lot C8.6, the rule of C8.9; third pass: a connect timeout is
/// nothing sent).
pub(super) fn send_failure(error: &reqwest::Error) -> Failure {
    failure_of(error.is_connect(), error.is_timeout())
}

/// The reading of [`send_failure`], on what the error says (tests reach it
/// without making a network fail in a given way).
pub(super) fn failure_of(connect: bool, timeout: bool) -> Failure {
    match (connect, timeout) {
        // Never connected, refused or out of time: nothing was sent.
        (true, _) => Failure::Unreachable,
        // Connected, then quiet or cut: the request was sent.
        (false, _) => Failure::Timeout,
    }
}

static INSTALLED: LazyLock<RwLock<Option<Arc<dyn Operator>>>> = LazyLock::new(|| RwLock::new(None));

/// Installs the operator this process asks the oracle through.
pub fn install(operator: Arc<dyn Operator>) {
    *INSTALLED
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(operator);
}

/// The installed operator; the app's, built on first use, when none.
#[must_use]
pub fn installed() -> Arc<dyn Operator> {
    if let Some(operator) = INSTALLED
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return operator;
    }
    let operator: Arc<dyn Operator> = Arc::new(CarpeOperator::new(Box::new(
        crate::carpe_diem::settings::credentials,
    )));
    install(operator.clone());
    operator
}
