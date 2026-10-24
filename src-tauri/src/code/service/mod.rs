//! The code service (ADR-0124): a loopback HTTP endpoint the `subrosa_code`
//! plugin calls from inside the agent runtime.
//!
//! One per process, started the first time a runtime is spawned (by the app
//! or by the headless CLI), on `127.0.0.1` and a free port, behind a random
//! bearer token. Both reach the runtime through its environment
//! ([`apply_env`], called where every other runtime variable is set), and
//! nothing else knows them.
//!
//! It only observes: a route records what happened (a step began, a step
//! ended, a turn ended) against the run registered for the session, and
//! answers whether the session is tracked. No route restores, deletes or reads a file; a
//! rewind is a desktop command or a CLI subcommand, never a request from the
//! runtime. A request without the token, or one a browser sent (it carries an
//! `Origin`), is refused.
//!
//! The token reaches the runtime in its environment, and the plugin takes
//! both variables out of the runtime's own environment when it loads, so
//! the commands the agent runs (which inherit that environment at the time
//! they start) never see them (ADR-0124 addendum). A forged observation
//! could only mis-attribute; with at most [`MAX_OPEN_WINDOWS`] calls open
//! and every call closed within the window limit, it cannot hold the
//! timeline either.
//!
//! Later lots add their routes here; there is one service, not one per lot.

mod http;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;

pub use crate::code::timeline::MAX_OPEN_WINDOWS;
use crate::code::timeline::{CallBegin, CallEnd, RunTimeline};

/// The variables the runtime receives.
pub const URL_ENV: &str = "SUBROSA_CODE_URL";
pub const TOKEN_ENV: &str = "SUBROSA_CODE_TOKEN";

/// Where the service listens, and its token.
#[derive(Clone, Debug)]
pub struct Coordinates {
    pub port: u16,
    pub token: String,
}

impl Coordinates {
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

static SERVICE: OnceLock<Option<Coordinates>> = OnceLock::new();

/// Runs registered by the stored session id they follow.
static RUNS: LazyLock<Mutex<HashMap<String, Arc<RunTimeline>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn runs() -> std::sync::MutexGuard<'static, HashMap<String, Arc<RunTimeline>>> {
    RUNS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Follows `session_id`'s tool calls with `run` until [`unregister`]. A run
/// that followed the session before is closed.
pub fn register(session_id: &str, run: Arc<RunTimeline>) {
    let previous = runs().insert(session_id.to_string(), run.clone());
    if let Some(previous) = previous.filter(|previous| !Arc::ptr_eq(previous, &run)) {
        previous.close();
    }
}

/// Stops following `session_id`; returns the run that followed it.
pub fn unregister(session_id: &str) -> Option<Arc<RunTimeline>> {
    runs().remove(session_id)
}

/// Stops following `session_id` when `run` is still the run that follows
/// it (an idle run let go, not its successor).
pub fn unregister_if(session_id: &str, run: &Arc<RunTimeline>) -> bool {
    let mut runs = runs();
    if runs
        .get(session_id)
        .is_some_and(|live| Arc::ptr_eq(live, run))
    {
        runs.remove(session_id);
        true
    } else {
        false
    }
}

/// The ids of the runs followed in this process.
pub fn live_run_ids() -> std::collections::BTreeSet<String> {
    runs().values().map(|run| run.run_id.clone()).collect()
}

/// The run following `session_id`, if any.
pub fn run_for(session_id: &str) -> Option<Arc<RunTimeline>> {
    runs().get(session_id).cloned()
}

/// The run with this id, whichever session it follows.
pub fn run_by_id(run_id: &str) -> Option<Arc<RunTimeline>> {
    runs().values().find(|run| run.run_id == run_id).cloned()
}

/// The first session of `lineage` (the call's own, then its parents: a
/// delegated child, or a session compression rotated) that a run follows.
fn lookup(lineage: &[String]) -> Option<Arc<RunTimeline>> {
    let runs = runs();
    lineage
        .iter()
        .filter(|id| !id.is_empty())
        .find_map(|id| runs.get(id).cloned())
}

/// The service's coordinates, starting it the first time. `None` when it
/// could not start: the plugin then finds no service and every tool runs
/// untracked (the timeline fails open).
pub fn ensure_started() -> Option<&'static Coordinates> {
    SERVICE
        .get_or_init(|| match start() {
            Ok(coordinates) => Some(coordinates),
            Err(error) => {
                tracing::warn!(%error, "code service did not start");
                None
            }
        })
        .as_ref()
}

/// Hands the service's coordinates to a runtime about to be spawned.
pub fn apply_env(command: &mut std::process::Command) {
    match ensure_started() {
        Some(coordinates) => {
            command
                .env(URL_ENV, coordinates.url())
                .env(TOKEN_ENV, &coordinates.token);
        }
        None => {
            command.env_remove(URL_ENV).env_remove(TOKEN_ENV);
        }
    }
}

fn random_token() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Binds loopback only, then serves on a thread of its own with its own
/// small runtime, so neither the app's nor the CLI's runtime has to exist
/// first or outlive it.
fn start() -> std::io::Result<Coordinates> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let coordinates = Coordinates {
        port,
        token: random_token(),
    };
    let token = Arc::new(coordinates.token.clone());
    std::thread::Builder::new()
        .name("subrosa-code-service".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::warn!(%error, "code service runtime did not start");
                    return;
                }
            };
            runtime.block_on(serve(listener, token));
        })?;
    Ok(coordinates)
}

async fn serve(listener: std::net::TcpListener, token: Arc<String>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                let token = token.clone();
                tokio::spawn(async move {
                    let _ = handle(stream, &token).await;
                });
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
}

fn authorized(request: &http::Request, token: &str) -> bool {
    use subtle::ConstantTimeEq as _;
    let Some(given) = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return false;
    };
    given.as_bytes().ct_eq(token.as_bytes()).into()
}

async fn handle(mut stream: TcpStream, token: &str) -> std::io::Result<()> {
    let request = match http::read_request(&mut stream).await {
        Ok(request) => request,
        Err(http::ReadError::TooLarge) => {
            return http::write_json(&mut stream, 413, &json!({"error": "too large"})).await;
        }
        Err(http::ReadError::Malformed(reason)) => {
            return http::write_json(&mut stream, 400, &json!({"error": reason})).await;
        }
        Err(http::ReadError::Io) => return Ok(()),
    };
    // A page in a browser can reach a loopback port; it always says where
    // it comes from. The runtime's plugin never does.
    if request.header("origin").is_some() {
        return http::write_json(&mut stream, 403, &json!({"error": "forbidden"})).await;
    }
    if !authorized(&request, token) {
        return http::write_json(&mut stream, 401, &json!({"error": "unauthorized"})).await;
    }
    let (status, body) = route(&request).await;
    http::write_json(&mut stream, status, &body).await
}

#[derive(Deserialize)]
struct Begin {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    tool_call_id: String,
    tool_name: String,
    #[serde(default)]
    args_digest: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    strategy: Option<String>,
    #[serde(default)]
    runtime_pid: Option<u32>,
}

#[derive(Deserialize)]
struct TurnEnd {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
}

#[derive(Deserialize)]
struct Background {
    #[serde(default)]
    process_id: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
}

#[derive(Deserialize)]
struct End {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    tool_call_id: String,
    #[serde(default)]
    background: Option<Background>,
}

fn lineage_of(session_id: &str, lineage: &[String]) -> Vec<String> {
    let mut all = vec![session_id.to_string()];
    all.extend(lineage.iter().take(16).cloned());
    all
}

async fn route(request: &http::Request) -> (u16, serde_json::Value) {
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/step/begin") => {
            let Ok(body) = serde_json::from_slice::<Begin>(&request.body) else {
                return (
                    400,
                    json!({"error": "a step begins with a session and a call"}),
                );
            };
            if body.tool_call_id.is_empty() {
                return (400, json!({"error": "the call has no id"}));
            }
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            let call = CallBegin {
                call_id: body.tool_call_id,
                tool_name: body.tool_name,
                session_id: body.session_id,
                runtime_pid: body.runtime_pid,
                args_digest: body.args_digest,
                paths: body.paths.into_iter().take(64).collect(),
                strategy: body.strategy,
            };
            match tokio::task::spawn_blocking(move || run.begin(call)).await {
                Ok(Ok(tracked)) => (200, json!({"tracked": tracked})),
                Ok(Err(error)) => (500, json!({"error": error.message, "code": error.code})),
                Err(_) => (500, json!({"error": "the step was not recorded"})),
            }
        }
        ("POST", "/step/end") => {
            let Ok(body) = serde_json::from_slice::<End>(&request.body) else {
                return (
                    400,
                    json!({"error": "a step ends with a session and a call"}),
                );
            };
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            let call = CallEnd {
                call_id: body.tool_call_id,
                background: body.background.map(|b| (b.process_id, b.pid)),
            };
            match tokio::task::spawn_blocking(move || run.end(call)).await {
                Ok(Ok(step)) => (200, json!({"tracked": true, "step": step})),
                Ok(Err(error)) => (500, json!({"error": error.message, "code": error.code})),
                Err(_) => (500, json!({"error": "the step was not recorded"})),
            }
        }
        ("POST", "/turn/end") => {
            let Ok(body) = serde_json::from_slice::<TurnEnd>(&request.body) else {
                return (400, json!({"error": "a turn ends with a session"}));
            };
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            let session = body.session_id;
            match tokio::task::spawn_blocking(move || run.end_turn(&session)).await {
                Ok(Ok(())) => (200, json!({"tracked": true})),
                Ok(Err(error)) => (500, json!({"error": error.message, "code": error.code})),
                Err(_) => (500, json!({"error": "the turn was not recorded"})),
            }
        }
        _ => (404, json!({"error": "no such route"})),
    }
}

#[cfg(test)]
mod tests;
