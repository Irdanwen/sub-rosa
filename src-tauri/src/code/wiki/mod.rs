//! The private code wiki (lot C8.3, idea 2 of the code plan, ADR-0144):
//! a working folder read into pages about its modules, its architecture
//! and how to do things in it, every sentence citing its file and line,
//! with an index that answers a question about the folder, for the agent
//! (`code_wiki_ask`, MCP `subrosa_code`) as for the person (the Code
//! mode's dock).
//!
//! - **Reading** ([`read`]): the long-form summary's map-reduce (ADR-0027)
//!   over files, on a model in Carpe Diem's TEE (`/v1`), fork-side:
//!   nothing in `june-api/`. The person starts it (it costs); an answer
//!   never does.
//! - **Index** ([`index`]): passages and the pages' sentences, ranked by
//!   keywords and by BGE-M3 vectors (the direct `/embeddings` call), fused
//!   by RRF (ADR-0046).
//! - **Fingerprints**: a file is cut, embedded or read again only when its
//!   hash changed; a stale wiki says so; every citation is checked against
//!   the file each time it is read ([`cite`]).
//! - **Never in it** ([`source`]): the secret files of lot C3.5, the
//!   council's list, and every path a `secret_file` rule marks.
//! - **On this device only** ([`store`]), sealed with a key of its own
//!   ([`key`]).
//! - **Untrusted** ([`ask`]): an answer is the repository's text, labelled
//!   `repo` (lot C8.1), never the person's word.

pub mod ask;
pub mod cite;
pub mod cli;
pub mod commands;
pub mod index;
pub mod key;
pub mod map;
pub mod model;
pub mod prompts;
pub mod read;
pub mod source;
pub mod store;

#[cfg(test)]
mod pass2_tests;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use serde::Serialize;
use serde_json::{json, Value};

use crate::domain::types::AppError;
use crate::redacted::Redacted;

use key::WikiKey;
use model::{Embedder, Reader};
use read::Snapshot;
use store::Wiki;

/// How long listing and reading a folder may take.
const WALK_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// What the wiki of this process works with.
pub struct Context {
    /// Where the wikis are kept (`<data>/code-wiki/`).
    pub data_dir: PathBuf,
    /// Whom the wiki reads for, asked of the process each time: the file of
    /// the person's rules (its `secret_file` marks) is the one this
    /// process's rules read, never a path the wiki knows (second pass, M1).
    pub person: Arc<dyn Fn() -> source::Person + Send + Sync>,
    pub key: Arc<dyn WikiKey>,
    pub reader: Arc<dyn Reader>,
    pub embedder: Option<Arc<dyn Embedder>>,
    /// Told what each call cost (the CLI's run budget meters it).
    pub on_cost: Option<Arc<dyn Fn(f64) + Send + Sync>>,
    /// The run an agent's question is charged to, and what it has left.
    pub meter: Arc<dyn Meter>,
}

/// Who asks. The person (the dock, the CLI's `wiki`): the spending is
/// their gesture, under [`PERSON_QUESTION_CAP_USD`]. The agent of the run
/// `run_id` (`code_wiki_ask`): the question is charged to that run, the
/// run named by the call's window ([`open_window`]), never guessed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker {
    Person,
    Agent { run_id: String },
}

/// The most one agent's question may cost, written: its vectors and its
/// answer (a reading is never the agent's, ADR-0144). Under it, what does
/// not fit is not embedded (the keywords still find it).
pub const AGENT_QUESTION_CAP_USD: f64 = 0.03;
/// The most the vectors of one of the person's questions may cost.
pub const PERSON_QUESTION_CAP_USD: f64 = 0.05;
/// What an answer is reserved before the vectors are bought: two tries at
/// the most a reply may write (`read::MAX_TOKENS`) and a full context, so
/// the cap holds.
pub const ANSWER_RESERVE_USD: f64 = 0.006;

/// The budget of the run a question is charged to.
pub trait Meter: Send + Sync {
    /// Holds up to `wanted` of run `run_id`'s budget, at least `floor`,
    /// atomically: `None` when the run has no guard or cannot pay.
    fn reserve(&self, run_id: &str, wanted: f64, floor: f64) -> Option<f64>;
    /// The question that held `held` cost `cost`.
    fn settle(&self, run_id: &str, held: f64, cost: f64);
}

/// The run guards' meter (lot C1.6): the guard of the run itself holds and
/// counts (an app run's spending; a CLI run's ledger, fed by `on_cost`,
/// which its guard reads).
pub struct GuardMeter;

impl Meter for GuardMeter {
    fn reserve(&self, run_id: &str, wanted: f64, floor: f64) -> Option<f64> {
        crate::code::guard::guard_of_run(run_id)?.try_reserve_side(wanted, floor)
    }
    fn settle(&self, run_id: &str, held: f64, cost: f64) {
        if let Some(guard) = crate::code::guard::guard_of_run(run_id) {
            guard.settle_side(held, cost);
        }
    }
}

/// An agent's question under way: the run of the session that made it, as
/// the runtime's plugin reported it through its own token.
struct Window {
    run_id: String,
    at: std::time::Instant,
}

/// Open windows, by the spawn the plugin's token names (read by the
/// service, never from the request) and the call: one runtime's call ids
/// never reach another's. Aged, and bounded per spawn, so a runtime that
/// fills its own bound blocks no other.
static WINDOWS: LazyLock<Mutex<HashMap<(String, String), Window>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const WINDOW_LIFE: std::time::Duration = std::time::Duration::from_secs(600);
/// Most windows one spawn holds open at once.
pub const MAX_WINDOWS_PER_SPAWN: usize = 32;

fn windows() -> std::sync::MutexGuard<'static, HashMap<(String, String), Window>> {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The plugin of `spawn` began the `code_wiki_ask` call `call_id` of run
/// `run_id`. Refused (false), never overwriting: a key already open, the
/// spawn's bound reached, a runtime that no longer runs.
pub async fn open_window(call_id: &str, run_id: &str, spawn: &str) -> bool {
    // The look at the runtime's process first, holding no lock.
    if call_id.is_empty() || spawn.is_empty() || !crate::code::service::spawn_alive(spawn).await {
        return false;
    }
    let mut open = windows();
    open.retain(|_, window| window.at.elapsed() < WINDOW_LIFE);
    let key = (spawn.to_string(), call_id.to_string());
    if open.contains_key(&key)
        || open.keys().filter(|(owner, _)| owner == spawn).count() >= MAX_WINDOWS_PER_SPAWN
    {
        return false;
    }
    open.insert(
        key,
        Window {
            run_id: run_id.to_string(),
            at: std::time::Instant::now(),
        },
    );
    true
}

/// The call `call_id` of `spawn` ended: its window goes.
pub fn close_window(call_id: &str, spawn: &str) {
    windows().remove(&(spawn.to_string(), call_id.to_string()));
}

/// Every window of `spawn` goes (its runtime ended).
pub fn close_spawn(spawn: &str) {
    windows().retain(|(owner, _), _| owner != spawn);
}

/// The run a question from `spawn`'s MCP server belongs to: the one run of
/// its open windows. None (refused) without a window, with windows of two
/// runs at once (it cannot be told which asked), or when the spawn's
/// runtime no longer runs (its windows are then closed): never a guess.
#[must_use]
pub async fn run_of_spawn(spawn: Option<&str>) -> Option<String> {
    let spawn = spawn?;
    // Looked at again when the question acts, holding no lock: a runtime
    // that ended since its window opened is refused.
    if !crate::code::service::spawn_alive(spawn).await {
        close_spawn(spawn);
        return None;
    }
    let open = windows();
    let mut runs = open
        .iter()
        .filter(|((owner, _), window)| owner == spawn && window.at.elapsed() < WINDOW_LIFE)
        .map(|(_, window)| window.run_id.clone());
    let first = runs.next()?;
    runs.all(|run| run == first).then_some(first)
}

static CONTEXT: LazyLock<RwLock<Option<Arc<Context>>>> = LazyLock::new(|| RwLock::new(None));

/// Makes `context` this process's.
pub fn install(context: Context) {
    *CONTEXT
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(context));
}

/// This process's context, if installed.
#[must_use]
pub fn installed() -> Option<Arc<Context>> {
    CONTEXT
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The process's person: the rules file its runtime's rules read.
fn process_person() -> Arc<dyn Fn() -> source::Person + Send + Sync> {
    Arc::new(source::Person::of_process)
}

/// The app's context: its data folder, its keychain key, the person's key
/// and base read at each call. Installed once. The person's rules are the
/// app's (`<data>/code-rules.json`, as a runtime's spawn names them), named
/// now if no runtime of this process named them yet.
pub fn install_app(data_dir: &Path) {
    if crate::code::rules::person_path().is_none() {
        crate::code::rules::use_person_dir(data_dir);
    }
    if installed().is_some() {
        return;
    }
    install(Context {
        data_dir: data_dir.to_path_buf(),
        person: process_person(),
        key: Arc::new(&key::APP),
        reader: Arc::new(model::CarpeReader {
            credentials: Box::new(crate::carpe_diem::settings::credentials),
            model: model::WIKI_MODEL.to_string(),
        }),
        embedder: Some(Arc::new(model::CarpeEmbedder {
            credentials: Box::new(crate::carpe_diem::settings::credentials),
        })),
        on_cost: None,
        meter: Arc::new(GuardMeter),
    });
}

/// The variable that makes the CLI's wiki die with its process (the
/// bench's runs): sealed with a key no keychain holds.
pub const EPHEMERAL_ENV: &str = "SUBROSA_CODE_WIKI_EPHEMERAL";

/// The CLI's context: its data folder, the run's key and base, `model`.
pub fn install_cli(data_dir: &Path, base: &str, key: &Redacted<String>, model: &str) {
    install(cli_context(data_dir, base, key, model));
}

/// The context [`install_cli`] installs.
#[must_use]
pub fn cli_context(data_dir: &Path, base: &str, key: &Redacted<String>, model: &str) -> Context {
    let credentials = move |pair: (String, Redacted<String>)| {
        move || {
            Some((
                pair.0.clone(),
                Redacted::new(pair.1.expose_str().to_string()),
            ))
        }
    };
    let pair = (
        base.to_string(),
        Redacted::new(key.expose_str().to_string()),
    );
    let sealing: Arc<dyn WikiKey> = if std::env::var_os(EPHEMERAL_ENV).is_some_and(|v| v == "1") {
        Arc::new(key::Held::random())
    } else {
        Arc::new(&key::CLI)
    };
    Context {
        data_dir: data_dir.to_path_buf(),
        person: process_person(),
        key: sealing,
        reader: Arc::new(model::CarpeReader {
            credentials: Box::new(credentials(pair.clone())),
            model: model.to_string(),
        }),
        embedder: Some(Arc::new(model::CarpeEmbedder {
            credentials: Box::new(credentials(pair)),
        })),
        // The CLI's budget is what its process ledger metered.
        on_cost: Some(Arc::new(|usd: f64| {
            if usd > 0.0 {
                crate::carpe_diem::cache_stats::record(crate::carpe_diem::cache_stats::TurnUsage {
                    prompt_tokens: 1,
                    cost_usdc_micro: (usd * 1_000_000.0).ceil() as u64,
                    cost_reported: true,
                    ..Default::default()
                });
            }
        })),
        meter: Arc::new(GuardMeter),
    }
}

impl WikiKey for &'static key::Keychain {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        (**self).key()
    }
    fn held(&self) -> Option<zeroize::Zeroizing<[u8; 32]>> {
        (**self).held()
    }
}

/// One wiki at a time per folder: two questions at once would each save
/// over the other.
static FOLDERS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn folder_lock(folder: &Path) -> Arc<tokio::sync::Mutex<()>> {
    FOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(folder.to_path_buf())
        .or_default()
        .clone()
}

fn unavailable() -> AppError {
    AppError::new(
        "code_wiki_unavailable",
        "The code wiki is not available here: no key, or no data folder.",
    )
}

fn no_rules() -> AppError {
    AppError::new(
        "code_wiki_no_rules",
        "The code wiki cannot tell which files your rules mark as secret here, so it reads nothing.",
    )
}

/// The folder's files the wiki takes for `person`, as text, and whether
/// the list was cut. Without the file of the person's rules, nothing: the
/// marks it holds are never guessed (fail closed).
pub fn snapshot(folder: &Path, person: &source::Person) -> Result<(Snapshot, bool), AppError> {
    let rules = person.rules.as_deref().ok_or_else(no_rules)?;
    let opened = crate::code::structure::walk::Folder::open(folder)?;
    let marks = source::Marks::read(Some(rules), folder);
    let mut names = source::OtherNames::new(folder, person.home.as_deref());
    let deadline = crate::code::structure::walk::Deadline::after(WALK_BUDGET);
    let (files, mut truncated) = source::list(&opened, &marks, &mut names, deadline);
    let mut out = Snapshot::new();
    for relative in files {
        if deadline.passed() {
            truncated = true;
            break;
        }
        if let Ok(Some(text)) = source::read(&opened, &relative, &marks, &names) {
            out.insert(source::name_of(&relative), text);
        }
    }
    Ok((out, truncated))
}

/// The snapshot of `folder` for the context's person.
fn snapshot_for(context: &Context, folder: &Path) -> Result<(Snapshot, bool), AppError> {
    snapshot(folder, &(context.person)())
}

fn canonical(folder: &Path) -> Result<PathBuf, AppError> {
    folder
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| AppError::new("code_wiki_no_folder", "That folder cannot be read."))
}

/// The key that seals the folder's wiki, asked once, before anything is
/// paid: a keychain that refuses it costs nothing (second pass, B2).
fn sealing(context: &Context) -> Result<key::Held, AppError> {
    Ok(key::Held::from_bytes(*context.key.key()?))
}

fn load_or_new(context: &Context, folder: &Path, key: &key::Held) -> Wiki {
    store::load(&context.data_dir, folder, key).unwrap_or_else(|| Wiki::new(folder))
}

fn save(context: &Context, folder: &Path, wiki: &Wiki, key: &key::Held) {
    if let Err(error) = store::save(&context.data_dir, folder, wiki, key) {
        eprintln!("code wiki: not saved: {}", error.code);
    }
}

fn charge(context: &Context, usd: f64) {
    if let Some(on_cost) = &context.on_cost {
        on_cost(usd);
    }
}

/// The index brought up to `snapshot`, embedded where it lacks vectors.
async fn indexed(
    context: &Context,
    wiki: &mut Wiki,
    snapshot: &Snapshot,
    limit: usize,
    max_usd: Option<f64>,
) -> f64 {
    read::update_index(wiki, snapshot);
    match &context.embedder {
        Some(embedder) => {
            read::embed_missing(wiki, embedder.as_ref(), limit, max_usd)
                .await
                .1
        }
        None => 0.0,
    }
}

/// What the person sees before reading: the wiki's state and what a
/// reading would read.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub wiki: ask::State,
    /// Files a reading would read, and their characters.
    pub to_read: usize,
    pub to_read_chars: usize,
    /// About what that reading would cost, in dollars.
    pub estimate_usd: f64,
    /// What reading this folder cost so far.
    pub spent_usd: f64,
    pub model: String,
}

/// The folder's wiki as it stands. It never reads or writes a keychain
/// (second pass, B3): with the key this process already holds, the wiki
/// itself, its citations checked; without, what the last kept reading
/// left beside it (`store::Manifest`: digests, no name, no text).
pub async fn status_with(context: &Context, folder: &Path) -> Result<Status, AppError> {
    let folder = canonical(folder)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let (snapshot, truncated) = snapshot_for(context, &folder)?;
    let (state, pending, spent_usd) = match context.key.held() {
        Some(bytes) => {
            let wiki = load_or_new(context, &folder, &key::Held::from_bytes(*bytes));
            let pending = read::to_read(&wiki, &snapshot);
            (
                ask::state_of(&wiki, &snapshot, truncated),
                pending,
                wiki.spent_usd,
            )
        }
        None => {
            let manifest = store::load_manifest(&context.data_dir, &folder).unwrap_or_default();
            let (state, pending) = ask::state_of_manifest(&manifest, &folder, &snapshot, truncated);
            (state, pending, manifest.spent_usd)
        }
    };
    let chars: usize = pending.iter().map(|(_, chars)| chars).sum();
    Ok(Status {
        wiki: state,
        to_read: pending.len(),
        to_read_chars: chars,
        estimate_usd: estimate(chars, pending.len()),
        spent_usd,
        model: context.reader.model(),
    })
}

/// Tokens a map pass writes, reasoning included, on average: measured on
/// the gate's readings of 2026-11-27 (ADR-0144, second pass, B6).
pub const ESTIMATE_OUT_TOKENS_PER_FILE: f64 = 900.0;

/// About what reading `chars` characters in `files` map passes costs: a
/// token per 3.5 characters in, [`ESTIMATE_OUT_TOKENS_PER_FILE`] out a
/// file (the model reasons before it writes, and its reasoning is billed
/// as output), at the wiki model's price doubled, plus the embeddings.
#[must_use]
pub fn estimate(chars: usize, files: usize) -> f64 {
    let tokens_in = chars as f64 / 3.5 + files as f64 * 350.0;
    let tokens_out = files as f64 * ESTIMATE_OUT_TOKENS_PER_FILE;
    (tokens_in * 0.088 + tokens_out * 0.297) * 2.0 / 1_000_000.0 + tokens_in * 0.165 / 1_000_000.0
}

/// Reads the folder into its wiki: what changed since the last reading.
pub async fn read_with(context: &Context, folder: &Path) -> Result<read::Reading, AppError> {
    let folder = canonical(folder)?;
    let key = sealing(context)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let (snapshot, _) = snapshot_for(context, &folder)?;
    let mut wiki = load_or_new(context, &folder, &key);
    let before = wiki.spent_usd;
    indexed(
        context,
        &mut wiki,
        &snapshot,
        read::MAX_EMBEDDED_PER_READ,
        None,
    )
    .await;
    save(context, &folder, &wiki, &key);
    let mut keep = |wiki: &Wiki| save(context, &folder, wiki, &key);
    let mut reading = read::read(&mut wiki, &snapshot, context.reader.clone(), &mut keep).await;
    // The new pages' sentences, embedded.
    indexed(
        context,
        &mut wiki,
        &snapshot,
        read::MAX_EMBEDDED_PER_READ,
        None,
    )
    .await;
    save(context, &folder, &wiki, &key);
    reading.cost_usd = wiki.spent_usd - before;
    charge(context, reading.cost_usd);
    Ok(reading)
}

fn outside_run() -> AppError {
    AppError::new(
        "code_structure_wiki_outside_run",
        "The agent's questions to the code wiki are answered only in a code run Sub Rosa follows.",
    )
}

fn spent_out() -> AppError {
    AppError::new(
        "code_wiki_budget",
        "This run's budget is spent: the wiki answers no more of its questions.",
    )
}

/// Answers `question` about `folder`, for `asker`. An agent's question is
/// charged to the folder's run and costs at most [`AGENT_QUESTION_CAP_USD`]
/// (or what the run has left): it is refused when the run cannot pay an
/// answer, and embeds only what fits.
pub async fn ask_with(
    context: &Context,
    folder: &Path,
    question: &str,
    options: ask::Options,
    asker: Asker,
) -> Result<ask::Answer, AppError> {
    let question = question.trim();
    if question.is_empty() {
        return Err(AppError::new(
            "code_wiki_no_question",
            "Ask a question about the repository.",
        ));
    }
    let folder = canonical(folder)?;
    // The key first: a keychain that refuses it costs nothing (B2).
    let key = sealing(context)?;
    // The agent's question holds its cost on its run's budget before any
    // paid work, atomically: questions asked together never share a
    // remainder. No run guard, or not enough left: refused.
    let held = match &asker {
        Asker::Person => None,
        Asker::Agent { run_id } => Some(
            context
                .meter
                .reserve(run_id, AGENT_QUESTION_CAP_USD, ANSWER_RESERVE_USD)
                .ok_or_else(spent_out)?,
        ),
    };
    let max_usd = Some(held.map_or(PERSON_QUESTION_CAP_USD, |held| held - ANSWER_RESERVE_USD));
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let worked = match snapshot_for(context, &folder) {
        Ok((snapshot, truncated)) => {
            let mut wiki = load_or_new(context, &folder, &key);
            let before = wiki.spent_usd;
            indexed(
                context,
                &mut wiki,
                &snapshot,
                read::MAX_EMBEDDED_PER_ASK,
                max_usd,
            )
            .await;
            let outcome = ask::answer(
                &mut wiki,
                &snapshot,
                truncated,
                question,
                context.reader.as_ref(),
                context.embedder.as_deref(),
                options,
            )
            .await;
            save(context, &folder, &wiki, &key);
            Ok((outcome, wiki.spent_usd - before))
        }
        Err(error) => Err(error),
    };
    let cost = worked.as_ref().map_or(0.0, |(_, cost)| *cost);
    // Always settled, a failure included: the cost first (the CLI's
    // ledger), then the hold given back on the run.
    charge(context, cost);
    if let (Asker::Agent { run_id }, Some(held)) = (&asker, held) {
        context.meter.settle(run_id, held, cost);
    }
    let (outcome, cost) = worked?;
    let mut answer = outcome.map_err(|_| {
        AppError::new(
            "code_wiki_no_answer",
            "The model did not answer. Try again in a moment.",
        )
    })?;
    answer.cost_usd = cost;
    Ok(answer)
}

/// Forgets the folder's wiki.
pub async fn forget_with(context: &Context, folder: &Path) -> Result<bool, AppError> {
    let folder = canonical(folder)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    store::forget(&context.data_dir, &folder)
}

/// Whether the repository map goes into the answers (ADR-0144's measure).
pub const REPO_MAP_IN_ANSWERS: bool = false;

/// The `/structure/wiki/ask` route of the code service, for the
/// `subrosa_code` MCP server: the folder is the token's, never one the
/// request names.
pub async fn route_ask(root: &Path, spawn: Option<&str>, raw: &[u8]) -> (u16, Value) {
    let Some(context) = installed() else {
        return (400, json!({"error": unavailable().message}));
    };
    route_ask_with(&context, root, spawn, raw).await
}

/// [`route_ask`] with `context`.
pub async fn route_ask_with(
    context: &Context,
    root: &Path,
    spawn: Option<&str>,
    raw: &[u8],
) -> (u16, Value) {
    #[derive(serde::Deserialize)]
    struct Body {
        question: String,
    }
    let Ok(body) = serde_json::from_slice::<Body>(raw) else {
        return (400, json!({"error": "bad request: a question is needed"}));
    };
    // Charged to the run whose session made this call, as its plugin
    // reported it; without one, refused (never a folder's last run).
    let Some(run_id) = run_of_spawn(spawn).await else {
        return (
            400,
            json!({"error": outside_run().message, "code": outside_run().code}),
        );
    };
    match ask_with(
        context,
        root,
        &body.question,
        ask::Options {
            repo_map: REPO_MAP_IN_ANSWERS,
        },
        Asker::Agent { run_id },
    )
    .await
    {
        Ok(answer) => (
            200,
            serde_json::to_value(&answer).unwrap_or_else(|_| json!({})),
        ),
        Err(error) => (400, json!({"error": error.message, "code": error.code})),
    }
}
