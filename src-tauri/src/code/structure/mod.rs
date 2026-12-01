//! The structural side of the code service (lots C1.3 and C1.5,
//! ADR-0125 addendum): parsing, search, rewrite and definitions over a
//! working folder, with tree-sitter grammars and ast-grep's matcher.
//!
//! Two callers, two kinds of access:
//!
//! - **The `subrosa_code` plugin** asks `POST /structure/parse` before a
//!   `write_file` or a `patch` runs (the veto): pure computation on the text
//!   it sends, no file read. Its own token (`code::service`) is enough.
//! - **The `subrosa_code` MCP server** (`hermes/subrosa_code_mcp.py`) reads
//!   and rewrites files, so its access is bound to one folder: the working
//!   folder of the runtime it was started by. That runtime is spawned with a
//!   ticket for that folder in its environment ([`apply_env`]); Hermes
//!   interpolates it into the server's environment
//!   (`${SUBROSA_CODE_MCP_TICKET}` in `config.yaml`), and the server trades it
//!   (`POST /structure/claim`) for a token it keeps in memory. A server the
//!   runtime starts again claims again: the last claim wins, and the token
//!   the ticket bought before is revoked. The folder of every request is the
//!   token's, never one the request names. A runtime spawned without a
//!   working folder gets no ticket, and its server offers no tool.
//!
//! A ticket can be read by the agent's own commands (its environment) and,
//! with `ps eww`, by another runtime's: claiming it gives the structural
//! tools on that runtime's folder, which reads nothing the jail does not let
//! a runtime read already (reads are open in the jail, credential files are
//! refused here too), and writes only inside the open step of the
//! `structural_rewrite_apply` call that asked for that very rewrite
//! (`search::apply`, [`open_apply`]), which only a session a code run
//! follows can open.
//!
//! The service reads and writes outside the runtime's jail, so every byte
//! goes through the folder's descriptors (`walk::Folder`, `code::confined`):
//! never through a link, never `.git`, never a credential file, `.gitignore`
//! honoured.

pub mod git_view;
pub mod lang;
pub mod mcp;
pub mod parse;
pub mod search;
pub mod symbols;
pub mod walk;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::code::timeline::RunTimeline;
use crate::domain::types::AppError;

/// The runtime's variables: the service's address and the ticket.
pub const URL_ENV: &str = "SUBROSA_CODE_MCP_URL";
pub const TICKET_ENV: &str = "SUBROSA_CODE_MCP_TICKET";
/// Most tickets kept: one per runtime spawned with a folder. The oldest
/// goes first, with its token.
const MAX_TICKETS: usize = 64;

struct Ticket {
    root: PathBuf,
    /// The runtime spawn the ticket was issued for (`code::service`'s name;
    /// lots C8.6 and C8.3): who an MCP call of this ticket's token is, as the
    /// app knows it, never as a request says. The tools that charge a run
    /// need it.
    spawn: Option<String>,
    /// The token its last claim bought.
    token: Option<String>,
    at: Instant,
}

/// What a token was granted: the folder, and the spawn it was handed to.
#[derive(Clone, Debug)]
pub struct Grant {
    pub root: PathBuf,
    pub spawn: Option<String>,
}

static TICKETS: LazyLock<Mutex<HashMap<String, Ticket>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Live tokens and what they were granted.
static TOKENS: LazyLock<Mutex<HashMap<String, Grant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock<T>(mutex: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn random() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A ticket for `folder` (canonical), for one runtime.
pub fn issue_ticket(folder: &Path) -> String {
    issue_ticket_for(folder, None)
}

/// A ticket for `folder`, for the runtime spawn `spawn`.
pub fn issue_ticket_for(folder: &Path, spawn: Option<String>) -> String {
    let ticket = random();
    let mut tickets = lock(&TICKETS);
    while tickets.len() >= MAX_TICKETS {
        let Some(oldest) = tickets
            .iter()
            .min_by_key(|(_, kept)| kept.at)
            .map(|(ticket, _)| ticket.clone())
        else {
            break;
        };
        if let Some(token) = tickets.remove(&oldest).and_then(|kept| kept.token) {
            lock(&TOKENS).remove(&token);
        }
    }
    tickets.insert(
        ticket.clone(),
        Ticket {
            root: folder.to_path_buf(),
            spawn,
            token: None,
            at: Instant::now(),
        },
    );
    ticket
}

/// Trades a ticket for a token; the token an earlier claim of the same
/// ticket bought is revoked (the last claim wins).
fn claim(ticket: &str) -> Option<(String, PathBuf)> {
    let mut tickets = lock(&TICKETS);
    let kept = tickets.get_mut(ticket)?;
    let token = random();
    let mut tokens = lock(&TOKENS);
    if let Some(previous) = kept.token.replace(token.clone()) {
        tokens.remove(&previous);
    }
    tokens.insert(
        token.clone(),
        Grant {
            root: kept.root.clone(),
            spawn: kept.spawn.clone(),
        },
    );
    Some((token, kept.root.clone()))
}

/// The runtime spawn a bearer token was bought for, when its ticket named
/// one (a token the folder check has already accepted).
#[must_use]
pub fn spawn_of_token(authorization: Option<&str>) -> Option<String> {
    grant_of(authorization)?.spawn
}

/// What a bearer token was granted.
fn grant_of(authorization: Option<&str>) -> Option<Grant> {
    use subtle::ConstantTimeEq as _;
    let given = authorization?.strip_prefix("Bearer ")?.as_bytes();
    let tokens = lock(&TOKENS);
    let mut found = None;
    for (token, grant) in tokens.iter() {
        if bool::from(given.ct_eq(token.as_bytes())) {
            found = Some(grant.clone());
        }
    }
    found
}

/// The folder a bearer token was granted.
fn folder_of(authorization: Option<&str>) -> Option<PathBuf> {
    grant_of(authorization).map(|grant| grant.root)
}

/// Whether a request to `path` carries a folder token: checked on the
/// headers, before the body is read.
#[must_use]
pub fn authorized(path: &str, authorization: Option<&str>) -> bool {
    path.starts_with("/structure/") && folder_of(authorization).is_some()
}

/// The one route a request without a token may reach (its body is a
/// ticket, read with a small bound).
#[must_use]
pub fn open_route(path: &str) -> bool {
    path == "/structure/claim"
}

/// Whether the runtime spawned by `command` runs tools: the dashboard or
/// the ACP server (lot C8.7), the code service's one closed list.
fn runs_tools(command: &std::process::Command) -> bool {
    command.get_args().any(|arg| {
        crate::code::service::RUNTIME_COMMANDS
            .iter()
            .any(|known| arg == *known)
    })
}

#[cfg(test)]
pub(crate) fn runs_tools_for_tests(command: &std::process::Command) -> bool {
    runs_tools(command)
}

/// Hands a runtime about to be spawned in `working_dir` a ticket for that
/// folder and the service's address; a spawn without a folder, or one
/// that is not the agent runtime, gets neither (and loses any it inherited).
pub fn apply_env(command: &mut std::process::Command, working_dir: Option<&Path>) {
    command.env_remove(URL_ENV).env_remove(TICKET_ENV);
    if !runs_tools(command) {
        return;
    }
    let Some(folder) = working_dir.and_then(|dir| dir.canonicalize().ok()) else {
        return;
    };
    let Some(coordinates) = crate::code::service::ensure_started() else {
        return;
    };
    // This spawn (named just before, by the code service) runs in this
    // folder: its plugin's token acts only on runs of it.
    let spawn = command
        .get_envs()
        .find(|(key, _)| *key == crate::code::service::SPAWN_ENV)
        .and_then(|(_, value)| value)
        .map(|value| value.to_string_lossy().into_owned());
    if let Some(spawn) = &spawn {
        crate::code::service::bind_spawn_folder(spawn, &folder);
    }
    command
        .env(URL_ENV, coordinates.tools_url())
        .env(TICKET_ENV, issue_ticket_for(&folder, spawn));
}

/// The open step of a `structural_rewrite_apply` call: the run that
/// follows it, and the call, by the id of the rewrite the call applies.
pub struct ApplyWindow {
    pub run: Arc<RunTimeline>,
    pub call_id: String,
    /// The spawn whose plugin opened it (`None`: the app itself).
    pub spawn: Option<String>,
}

static APPLY_WINDOWS: LazyLock<Mutex<HashMap<String, ApplyWindow>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A `structural_rewrite_apply` call of a followed session began: its step
/// is open for rewrite `id` (the plugin read it from the call's arguments).
pub fn open_apply(id: &str, run: Arc<RunTimeline>, call_id: &str, spawn: Option<String>) {
    let mut windows = lock(&APPLY_WINDOWS);
    windows.retain(|_, window| !window.run.is_closed());
    windows.insert(
        id.to_string(),
        ApplyWindow {
            run,
            call_id: call_id.to_string(),
            spawn,
        },
    );
}

/// A call ended: its window, if it had one, is gone. `spawn` is the
/// requester's (`None`: the app), and only the spawn that opened a window
/// (or the app) closes it.
pub fn close_apply(call_id: &str, spawn: Option<&str>) {
    lock(&APPLY_WINDOWS).retain(|_, window| {
        window.call_id != call_id || (spawn.is_some() && window.spawn.as_deref() != spawn)
    });
}

/// The window opened for rewrite `id`, taken: a window serves one apply.
pub(crate) fn take_apply(id: &str) -> Option<ApplyWindow> {
    lock(&APPLY_WINDOWS).remove(id)
}

#[derive(Deserialize)]
struct ParseFile {
    path: String,
    #[serde(default)]
    before: Option<String>,
    after: String,
}

#[derive(Deserialize)]
struct ParseBody {
    files: Vec<ParseFile>,
}

#[derive(Deserialize)]
struct ClaimBody {
    ticket: String,
}

#[derive(Deserialize)]
struct SearchBody {
    pattern: String,
    language: String,
    #[serde(default)]
    path_glob: Option<String>,
    #[serde(default)]
    max_results: Option<usize>,
}

#[derive(Deserialize)]
struct RewriteBody {
    pattern: String,
    rewrite: String,
    language: String,
    #[serde(default)]
    path_glob: Option<String>,
}

#[derive(Deserialize)]
struct ApplyBody {
    id: String,
}

#[derive(Deserialize)]
struct SymbolsBody {
    path: String,
}

#[derive(Deserialize)]
struct FindBody {
    name: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    path_glob: Option<String>,
}

fn failure(error: &AppError) -> (u16, Value) {
    (400, json!({"error": error.message, "code": error.code}))
}

fn body<T: for<'de> Deserialize<'de>>(raw: &[u8]) -> Result<T, (u16, Value)> {
    serde_json::from_slice(raw)
        .map_err(|error| (400, json!({"error": format!("bad request: {error}")})))
}

async fn blocking(work: impl FnOnce() -> Result<Value, AppError> + Send + 'static) -> (u16, Value) {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => (200, value),
        Ok(Err(error)) => failure(&error),
        Err(_) => (500, json!({"error": "the request did not finish"})),
    }
}

/// The `/structure/*` routes; `None` for any other path. `plugin` says the
/// request carries the service's or a runtime plugin's token.
pub async fn route(
    method: &str,
    path: &str,
    raw: &[u8],
    authorization: Option<&str>,
    plugin: bool,
) -> Option<(u16, Value)> {
    if !path.starts_with("/structure/") {
        return None;
    }
    if method != "POST" {
        return Some((404, json!({"error": "no such route"})));
    }
    if path == "/structure/claim" {
        return Some(match body::<ClaimBody>(raw) {
            Ok(request) => match claim(&request.ticket) {
                // `wiki`: whether this process answers the code wiki's
                // questions (lot C8.3, second pass, B7): its server offers
                // `code_wiki_ask` only then (an ACP session has no wiki).
                Some((token, root)) => (
                    200,
                    json!({
                        "token": token,
                        "folder": root.to_string_lossy(),
                        "wiki": crate::code::wiki::installed().is_some(),
                    }),
                ),
                None => (401, json!({"error": "this ticket is unknown"})),
            },
            Err(answer) => answer,
        });
    }
    let grant = grant_of(authorization);
    let folder = grant.as_ref().map(|grant| grant.root.clone());
    if path == "/structure/parse" {
        if !(plugin || folder.is_some()) {
            return Some((401, json!({"error": "unauthorized"})));
        }
        let request = match body::<ParseBody>(raw) {
            Ok(request) => request,
            Err(answer) => return Some(answer),
        };
        return Some(
            blocking(move || {
                let verdicts: Vec<_> = request
                    .files
                    .iter()
                    .take(64)
                    .map(|file| parse::verdict(&file.path, file.before.as_deref(), &file.after))
                    .collect();
                Ok(json!({"files": verdicts}))
            })
            .await,
        );
    }
    let Some(root) = folder else {
        return Some((401, json!({"error": "unauthorized"})));
    };
    // The Studio's two routes (lot C8.9): a quote, and a generate that waits
    // for the person.
    if let Some(answer) = crate::code::studio::route(path, raw, &root).await {
        return Some(answer);
    }
    // The code wiki (lot C8.3): a question about the token's folder.
    if path == "/structure/wiki/ask" {
        let spawn = grant.and_then(|grant| grant.spawn);
        return Some(crate::code::wiki::route_ask(&root, spawn.as_deref(), raw).await);
    }
    let deadline = walk::Deadline::after(walk::REQUEST_BUDGET);
    Some(match path {
        "/structure/search" => match body::<SearchBody>(raw) {
            Ok(r) => {
                blocking(move || {
                    search::search(
                        &walk::Folder::open(&root)?,
                        &r.pattern,
                        &r.language,
                        r.path_glob.as_deref(),
                        r.max_results,
                        deadline,
                    )
                })
                .await
            }
            Err(answer) => answer,
        },
        "/structure/rewrite" => match body::<RewriteBody>(raw) {
            Ok(r) => {
                blocking(move || {
                    search::rewrite(
                        &walk::Folder::open(&root)?,
                        &r.pattern,
                        &r.rewrite,
                        &r.language,
                        r.path_glob.as_deref(),
                        deadline,
                    )
                })
                .await
            }
            Err(answer) => answer,
        },
        "/structure/rewrite/apply" => match body::<ApplyBody>(raw) {
            Ok(r) => blocking(move || search::apply(&walk::Folder::open(&root)?, &r.id)).await,
            Err(answer) => answer,
        },
        "/structure/git" => match body::<git_view::GitRead>(raw) {
            Ok(r) => blocking(move || git_view::read(&root, &r)).await,
            Err(answer) => answer,
        },
        "/structure/symbols" => match body::<SymbolsBody>(raw) {
            Ok(r) => blocking(move || symbols::symbols(&walk::Folder::open(&root)?, &r.path)).await,
            Err(answer) => answer,
        },
        "/structure/find_symbol" => match body::<FindBody>(raw) {
            Ok(r) => {
                blocking(move || {
                    symbols::find_symbol(
                        &walk::Folder::open(&root)?,
                        &r.name,
                        r.language.as_deref(),
                        r.path_glob.as_deref(),
                        deadline,
                    )
                })
                .await
            }
            Err(answer) => answer,
        },
        // The oracle (lot C8.6): advice charged to the run of this folder.
        "/structure/oracle" => {
            crate::code::router::service_route::ask(spawn_of_token(authorization), raw).await
        }
        _ => (404, json!({"error": "no such route"})),
    })
}

#[cfg(test)]
mod bounds_tests;
#[cfg(test)]
mod git_view_audit6_tests;
#[cfg(test)]
mod git_view_tests;
#[cfg(test)]
mod tests;
