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
//!   one-time ticket for that folder in its environment ([`apply_env`]);
//!   Hermes interpolates it into the server's environment
//!   (`${SUBROSA_CODE_MCP_TICKET}` in `config.yaml`), and the server trades it
//!   at its start (`POST /structure/claim`) for a token it keeps in memory.
//!   A ticket works once and only for a few minutes, so a command of the
//!   agent that reads it from its environment (or another runtime's, with
//!   `ps eww`) gets nothing it can use, and a token is never in a file, an
//!   environment or a command line. The folder of every request is the
//!   token's, never one the request names, so a runtime jailed to one folder
//!   cannot reach another's through the service. A runtime spawned without a
//!   working folder gets no ticket, and its server offers no tool.
//!
//! The service reads and writes outside the runtime's jail, so it confines
//! itself: plain paths under the folder, no link at any level, never `.git`,
//! never a credential file, `.gitignore` honoured (`walk`), and a rewrite is
//! applied only where a code run follows the folder (`search::apply`).

pub mod lang;
pub mod mcp;
pub mod parse;
pub mod search;
pub mod symbols;
pub mod walk;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::types::AppError;

/// The runtime's variables: the service's address and the ticket.
pub const URL_ENV: &str = "SUBROSA_CODE_MCP_URL";
pub const TICKET_ENV: &str = "SUBROSA_CODE_MCP_TICKET";
/// How long a ticket waits for its server. Hermes starts its MCP servers in
/// the background as the dashboard starts (`start_background_mcp_discovery`).
const TICKET_TTL: Duration = Duration::from_secs(5 * 60);
/// Most folder tokens kept: one per runtime spawned with a folder.
const MAX_TOKENS: usize = 64;

struct Ticket {
    root: PathBuf,
    at: Instant,
}

struct Grant {
    root: PathBuf,
    at: Instant,
}

static TICKETS: LazyLock<Mutex<HashMap<String, Ticket>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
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

/// A one-time ticket for `folder` (canonical).
pub fn issue_ticket(folder: &Path) -> String {
    let ticket = random();
    let mut tickets = lock(&TICKETS);
    tickets.retain(|_, kept| kept.at.elapsed() < TICKET_TTL);
    tickets.insert(
        ticket.clone(),
        Ticket {
            root: folder.to_path_buf(),
            at: Instant::now(),
        },
    );
    ticket
}

/// Trades a ticket for a token, once.
fn claim(ticket: &str) -> Option<(String, PathBuf)> {
    let root = {
        let mut tickets = lock(&TICKETS);
        let kept = tickets.remove(ticket)?;
        (kept.at.elapsed() < TICKET_TTL).then_some(kept.root)?
    };
    let token = random();
    let mut tokens = lock(&TOKENS);
    while tokens.len() >= MAX_TOKENS {
        let Some(oldest) = tokens
            .iter()
            .min_by_key(|(_, grant)| grant.at)
            .map(|(token, _)| token.clone())
        else {
            break;
        };
        tokens.remove(&oldest);
    }
    tokens.insert(
        token.clone(),
        Grant {
            root: root.clone(),
            at: Instant::now(),
        },
    );
    Some((token, root))
}

/// The folder a bearer token was granted.
fn folder_of(authorization: Option<&str>) -> Option<PathBuf> {
    use subtle::ConstantTimeEq as _;
    let given = authorization?.strip_prefix("Bearer ")?.as_bytes();
    let tokens = lock(&TOKENS);
    let mut found = None;
    for (token, grant) in tokens.iter() {
        if bool::from(given.ct_eq(token.as_bytes())) {
            found = Some(grant.root.clone());
        }
    }
    found
}

/// Whether the runtime spawned by `command` runs tools (the dashboard).
fn runs_tools(command: &std::process::Command) -> bool {
    command.get_args().any(|arg| arg == "dashboard")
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
    command
        .env(URL_ENV, coordinates.url())
        .env(TICKET_ENV, issue_ticket(&folder));
}

/// Whether a code run of this process follows `folder`.
fn followed(folder: &Path) -> bool {
    crate::code::service::live_run_ids()
        .iter()
        .filter_map(|id| crate::code::service::run_by_id(id))
        .any(|run| {
            !run.is_closed()
                && run
                    .folder()
                    .canonicalize()
                    .is_ok_and(|canonical| canonical == folder)
        })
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
                Some((token, root)) => (
                    200,
                    json!({"token": token, "folder": root.to_string_lossy()}),
                ),
                None => (
                    401,
                    json!({"error": "this ticket is unknown, used or expired"}),
                ),
            },
            Err(answer) => answer,
        });
    }
    let folder = folder_of(authorization);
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
    Some(match path {
        "/structure/search" => match body::<SearchBody>(raw) {
            Ok(r) => {
                blocking(move || {
                    search::search(
                        &root,
                        &r.pattern,
                        &r.language,
                        r.path_glob.as_deref(),
                        r.max_results,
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
                        &root,
                        &r.pattern,
                        &r.rewrite,
                        &r.language,
                        r.path_glob.as_deref(),
                    )
                })
                .await
            }
            Err(answer) => answer,
        },
        "/structure/rewrite/apply" => match body::<ApplyBody>(raw) {
            Ok(r) => blocking(move || search::apply(&root, &r.id, followed(&root))).await,
            Err(answer) => answer,
        },
        "/structure/symbols" => match body::<SymbolsBody>(raw) {
            Ok(r) => blocking(move || symbols::symbols(&root, &r.path)).await,
            Err(answer) => answer,
        },
        "/structure/find_symbol" => match body::<FindBody>(raw) {
            Ok(r) => {
                blocking(move || {
                    symbols::find_symbol(
                        &root,
                        &r.name,
                        r.language.as_deref(),
                        r.path_glob.as_deref(),
                    )
                })
                .await
            }
            Err(answer) => answer,
        },
        _ => (404, json!({"error": "no such route"})),
    })
}

#[cfg(test)]
mod tests;
