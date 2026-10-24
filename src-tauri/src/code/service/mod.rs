//! The code service (ADR-0124): a loopback HTTP endpoint the `subrosa_code`
//! plugin calls from inside the agent runtime.
//!
//! One per process, started the first time a runtime is spawned (by the app
//! or by the headless CLI), on `127.0.0.1` and a free port, behind random
//! bearer tokens: one per runtime spawned, handed over in a file
//! ([`apply_env`], called where every other runtime variable is set).
//!
//! It only observes: a route records what happened (a step began, a step
//! ended, a turn ended) against the run registered for the session, and
//! answers whether the session is tracked. No route restores, deletes or reads a file; a
//! rewind is a desktop command or a CLI subcommand, never a request from the
//! runtime. A request without the token, or one a browser sent (it carries an
//! `Origin`), is refused.
//!
//! The token never travels in an environment (a same-user `ps eww` reads a
//! process's initial environment). For each agent runtime it spawns (the
//! `hermes dashboard` process, which is the one that runs tools), the app
//! writes a file of its own, owner-only, under the runtime's home
//! (`subrosa-code/coords-<uuid>.json`: the address and a token issued for
//! that spawn), and the runtime's environment carries only the file's path
//! (`SUBROSA_CODE_COORDS`). The plugin reads the file when the runtime loads
//! it, before any tool runs, deletes it, and keeps the token in memory; the
//! agent's commands find neither the file nor the token. Hermes loads its
//! plugins in whichever of its processes needs them, so every spawn gets its
//! own file and its own token, and a spawn that does not run tools gets
//! none. A file still there when the next runtime of the same home is
//! spawned belonged to a runtime that is gone: it is deleted and its token
//! revoked (ADR-0124 addendum). A forged observation could only
//! mis-attribute; with at most [`MAX_OPEN_WINDOWS`] calls open and every
//! call closed within the window limit, it cannot hold the timeline either.
//!
//! Later lots add their routes here; there is one service, not one per lot.
//! The structural routes (`/structure/*`, lots C1.3 and C1.5) live in
//! `code::structure`, with tokens of their own bound to one folder.

mod http;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;

pub use crate::code::timeline::MAX_OPEN_WINDOWS;
use crate::code::timeline::{CallBegin, CallEnd, RunTimeline};

/// The variable the runtime receives: the path of its coordinates file.
pub const COORDS_ENV: &str = "SUBROSA_CODE_COORDS";
/// The variables an earlier version handed the token in, never set any more
/// and removed from every spawn.
const OLD_ENV: &[&str] = &["SUBROSA_CODE_URL", "SUBROSA_CODE_TOKEN"];
/// Where a runtime's coordinates file is written, under its home.
pub const COORDS_DIR: &str = "subrosa-code";

/// The tokens handed to runtimes, with the file each was handed in.
static ISSUED: LazyLock<Mutex<HashMap<String, PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn issued() -> std::sync::MutexGuard<'static, HashMap<String, PathBuf>> {
    ISSUED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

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

/// Whether a spawn is the agent runtime, the one process that runs tools
/// (`hermes dashboard`, sandboxed or not), rather than a helper command.
fn runs_tools(command: &std::process::Command) -> bool {
    command.get_args().any(|arg| arg == "dashboard")
}

/// Hands the service's coordinates to a runtime about to be spawned: a file
/// of its own under `hermes_home`, its path in the environment. A helper
/// spawn gets nothing.
pub fn apply_env(command: &mut std::process::Command, hermes_home: &Path) {
    command.env_remove(COORDS_ENV);
    for name in OLD_ENV {
        command.env_remove(name);
    }
    if !runs_tools(command) {
        return;
    }
    let Some(coordinates) = ensure_started() else {
        return;
    };
    match hand_off(hermes_home, coordinates) {
        Ok(path) => {
            command.env(COORDS_ENV, path);
        }
        Err(error) => tracing::warn!(%error, "code service: the runtime gets no coordinates"),
    }
}

/// Writes a new coordinates file for one runtime of `hermes_home` (owner
/// only, created new), after deleting the ones an earlier runtime of that
/// home never took, whose tokens are revoked.
pub fn hand_off(hermes_home: &Path, coordinates: &Coordinates) -> std::io::Result<PathBuf> {
    use crate::code::confined::{Refusal, Root};
    let io = |refusal: Refusal| match refusal {
        Refusal::Io(error) => error,
        other => std::io::Error::other(other.to_string()),
    };
    // The home is the runtime's to write: the folder is opened by
    // descriptor, a link planted in its place is replaced by a real folder,
    // and everything below happens relative to that descriptor.
    let home = Root::open(hermes_home)?;
    let dir = home.own_folder(COORDS_DIR).map_err(io)?;
    dir.set_mode(0o700)?;
    let path = hermes_home.join(COORDS_DIR);
    let mut removed = std::collections::BTreeSet::new();
    for name in dir.names()? {
        if name.starts_with("coords-") && dir.remove_here(&name).is_ok() {
            removed.insert(name);
        }
    }
    // A file still there was never taken: its runtime is gone, and so is
    // the token in it.
    issued().retain(|_, file| {
        let here = file.parent() == Some(path.as_path());
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        !(here && removed.contains(&name))
    });
    let token = random_token();
    let name = format!("coords-{}.json", uuid::Uuid::new_v4().simple());
    let body = json!({"url": coordinates.url(), "token": token}).to_string();
    let mut file = dir.create_new(&name).map_err(io)?;
    std::io::Write::write_all(&mut file, body.as_bytes())?;
    file.sync_all()?;
    let file_path = path.join(&name);
    issued().insert(token, file_path.clone());
    Ok(file_path)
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

/// Requests served at once with a folder token or a ticket (the structural
/// tools); the others wait for a place.
pub(crate) const MAX_CONNECTIONS: usize = 16;
/// Places only the runtime plugins' tokens take (a step's beginning and end,
/// a turn's end, the edit veto): the structural tools and requests without
/// a token can never hold them.
pub(crate) const PLUGIN_PLACES: usize = 8;
/// Connections reading their headers at once; each has `HEAD_DEADLINE`.
const MAX_HEADS: usize = 128;

/// The service's places, taken once a request's headers say who sent it.
pub(crate) struct Places {
    heads: tokio::sync::Semaphore,
    plugin: tokio::sync::Semaphore,
    shared: tokio::sync::Semaphore,
}

impl Places {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            heads: tokio::sync::Semaphore::new(MAX_HEADS),
            plugin: tokio::sync::Semaphore::new(PLUGIN_PLACES),
            shared: tokio::sync::Semaphore::new(MAX_CONNECTIONS),
        })
    }
}

async fn serve(listener: std::net::TcpListener, token: Arc<String>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let places = Places::new();
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                let (token, places) = (token.clone(), places.clone());
                tokio::spawn(async move {
                    let _ = handle(stream, &token, &places).await;
                });
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
}

/// The service's own token (never handed out) or one issued to a runtime.
fn authorized(request: &http::Request, token: &str) -> bool {
    use subtle::ConstantTimeEq as _;
    let Some(given) = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return false;
    };
    let given = given.as_bytes();
    let mut ok: bool = given.ct_eq(token.as_bytes()).into();
    for issued in issued().keys() {
        ok |= bool::from(given.ct_eq(issued.as_bytes()));
    }
    ok
}

async fn refuse(stream: &mut TcpStream, error: http::ReadError) -> std::io::Result<()> {
    match error {
        http::ReadError::TooLarge => {
            http::write_json(stream, 413, &json!({"error": "too large"})).await
        }
        http::ReadError::Malformed(reason) => {
            http::write_json(stream, 400, &json!({"error": reason})).await
        }
        http::ReadError::Io => Ok(()),
    }
}

async fn handle(mut stream: TcpStream, token: &str, places: &Places) -> std::io::Result<()> {
    let head = {
        let Ok(_reading) = places.heads.acquire().await else {
            return Ok(());
        };
        http::read_head(&mut stream).await
    };
    let mut request = match head {
        Ok(request) => request,
        Err(error) => return refuse(&mut stream, error).await,
    };
    // A page in a browser can reach a loopback port; it always says where
    // it comes from. The runtime's plugin never does.
    if request.header("origin").is_some() {
        return http::write_json(&mut stream, 403, &json!({"error": "forbidden"})).await;
    }
    let plugin = authorized(&request, token);
    // The token is checked on the headers, before any body is read: a
    // request without one reads at most a ticket's worth.
    // A place is taken only now, by who the headers say sent the request:
    // the plugins' own places, or the shared ones.
    let (limit, pool) = if plugin {
        (http::MAX_BODY_BYTES, &places.plugin)
    } else if crate::code::structure::authorized(&request.path, request.header("authorization")) {
        (http::MAX_BODY_BYTES, &places.shared)
    } else if crate::code::structure::open_route(&request.path) {
        (http::MAX_UNAUTHENTICATED_BODY, &places.shared)
    } else {
        return http::write_json(&mut stream, 401, &json!({"error": "unauthorized"})).await;
    };
    let Ok(_place) = pool.acquire().await else {
        return Ok(());
    };
    if let Err(error) = http::read_body(&mut stream, &mut request, limit).await {
        return refuse(&mut stream, error).await;
    }
    // The structural routes have their own tokens too (`code::structure`).
    if let Some((status, body)) = crate::code::structure::route(
        &request.method,
        &request.path,
        &request.body,
        request.header("authorization"),
        plugin,
    )
    .await
    {
        return http::write_json(&mut stream, status, &body).await;
    }
    if !plugin {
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
    /// For a `structural_rewrite_apply` call, the id of the preview it
    /// applies: its step is opened for that rewrite only.
    #[serde(default)]
    rewrite_id: Option<String>,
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
    tool_name: Option<String>,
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
            let apply = body
                .rewrite_id
                .clone()
                .filter(|_| body.tool_name == crate::code::structure::mcp::APPLY_TOOL)
                .map(|id| (id, body.tool_call_id.clone(), run.clone()));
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
                Ok(Ok(tracked)) => {
                    if let Some((id, call_id, run)) = apply.filter(|_| tracked) {
                        crate::code::structure::open_apply(&id, run, &call_id);
                    }
                    (200, json!({"tracked": tracked}))
                }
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
            crate::code::structure::close_apply(&body.tool_call_id);
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            let call = CallEnd {
                call_id: body.tool_call_id,
                tool_name: body.tool_name.filter(|name| !name.is_empty()),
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
            // The run's own session, registered by the app or the CLI, or a
            // session found through its lineage (a delegated child): only
            // the first ends the run's turn.
            let own = run_for(&body.session_id).is_some_and(|own| Arc::ptr_eq(&own, &run));
            let session = body.session_id;
            match tokio::task::spawn_blocking(move || run.end_turn(&session, own)).await {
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
