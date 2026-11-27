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
    /// Where the wikis are kept (`<data>/code-wiki/`) and the person's rules.
    pub data_dir: PathBuf,
    pub key: Arc<dyn WikiKey>,
    pub reader: Arc<dyn Reader>,
    pub embedder: Option<Arc<dyn Embedder>>,
    /// Told what each call cost (the CLI's run budget meters it).
    pub on_cost: Option<Arc<dyn Fn(f64) + Send + Sync>>,
    /// The run an agent's question is charged to, and what it has left.
    pub meter: Arc<dyn Meter>,
}

/// Who asks: the person (the dock, the CLI's `wiki`), whose gesture is the
/// spending, or the agent of a run (`code_wiki_ask`), whose question is
/// charged to its run and capped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    Person,
    Agent,
}

/// The most one agent's question may cost, written: its vectors and its
/// answer (a reading is never the agent's, ADR-0144). Under it, what does
/// not fit is not embedded (the keywords still find it).
pub const AGENT_QUESTION_CAP_USD: f64 = 0.03;
/// What an answer is reserved before the vectors are bought: two tries at
/// the most a reply may write (`read::MAX_TOKENS`) and a full context, so
/// the cap holds.
pub const ANSWER_RESERVE_USD: f64 = 0.006;

/// The budget of the run a folder's questions belong to.
pub trait Meter: Send + Sync {
    /// What the run of `folder` has left, when a run is known.
    fn remaining(&self, folder: &Path) -> Option<f64>;
    /// Counts `usd` to the run of `folder`.
    fn charge(&self, folder: &Path, usd: f64);
}

/// Folders and the run they belong to (the last bound wins): the app binds
/// a chat's run when its run bar or the dock asks, the CLI its own run.
static RUNS: LazyLock<Mutex<HashMap<PathBuf, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The run `run_id` works in `folder`: an agent's question there is its.
pub fn bind_run(folder: &Path, run_id: &str) {
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    RUNS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(folder, run_id.to_string());
}

fn run_of(folder: &Path) -> Option<String> {
    RUNS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(folder)
        .cloned()
}

/// The run guards' meter (lot C1.6): the guard of the folder's run counts
/// the cost (an app run's spending; a CLI run meters its ledger, fed by
/// `on_cost`) and says what is left of its budget.
pub struct GuardMeter;

impl Meter for GuardMeter {
    fn remaining(&self, folder: &Path) -> Option<f64> {
        let guard = crate::code::guard::guard_of_run(&run_of(folder)?)?;
        Some(guard.budget_usd()? - guard.spent_usd())
    }
    fn charge(&self, folder: &Path, usd: f64) {
        if let Some(guard) = run_of(folder).and_then(|run| crate::code::guard::guard_of_run(&run)) {
            guard.record_side_cost(usd);
        }
    }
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

/// The app's context: its data folder, its keychain key, the person's key
/// and base read at each call. Installed once.
pub fn install_app(data_dir: &Path) {
    if installed().is_some() {
        return;
    }
    install(Context {
        data_dir: data_dir.to_path_buf(),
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
    let credentials = move |pair: (String, Redacted<String>)| {
        move || Some((pair.0.clone(), Redacted::new(pair.1.expose_str().to_string())))
    };
    let pair = (base.to_string(), Redacted::new(key.expose_str().to_string()));
    let sealing: Arc<dyn WikiKey> = if std::env::var_os(EPHEMERAL_ENV).is_some_and(|v| v == "1") {
        Arc::new(key::Held::random())
    } else {
        Arc::new(&key::CLI)
    };
    install(Context {
        data_dir: data_dir.to_path_buf(),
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
    });
}

impl WikiKey for &'static key::Keychain {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        (**self).key()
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

/// The folder's files the wiki takes, as text, and whether the list was cut.
pub fn snapshot(folder: &Path, data_dir: &Path) -> Result<(Snapshot, bool), AppError> {
    let opened = crate::code::structure::walk::Folder::open(folder)?;
    let marks = source::Marks::read(Some(&data_dir.join(crate::code::rules::FILE_NAME)), folder);
    let deadline = crate::code::structure::walk::Deadline::after(WALK_BUDGET);
    let (files, mut truncated) = source::list(&opened, &marks, deadline);
    let mut out = Snapshot::new();
    for relative in files {
        if deadline.passed() {
            truncated = true;
            break;
        }
        if let Ok(Some(text)) = source::read(&opened, &relative, &marks) {
            out.insert(source::name_of(&relative), text);
        }
    }
    Ok((out, truncated))
}

fn canonical(folder: &Path) -> Result<PathBuf, AppError> {
    folder
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| AppError::new("code_wiki_no_folder", "That folder cannot be read."))
}

fn load_or_new(context: &Context, folder: &Path) -> Wiki {
    store::load(&context.data_dir, folder, context.key.as_ref()).unwrap_or_else(|| Wiki::new(folder))
}

fn save(context: &Context, folder: &Path, wiki: &Wiki) {
    if let Err(error) = store::save(&context.data_dir, folder, wiki, context.key.as_ref()) {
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

/// The folder's wiki as it stands.
pub async fn status_with(context: &Context, folder: &Path) -> Result<Status, AppError> {
    let folder = canonical(folder)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let (snapshot, truncated) = snapshot(&folder, &context.data_dir)?;
    let wiki = load_or_new(context, &folder);
    let pending = read::to_read(&wiki, &snapshot);
    let chars: usize = pending.iter().map(|(_, chars)| chars).sum();
    Ok(Status {
        wiki: ask::state_of(&wiki, &snapshot, truncated),
        to_read: pending.len(),
        to_read_chars: chars,
        estimate_usd: estimate(chars, pending.len()),
        spent_usd: wiki.spent_usd,
        model: context.reader.model(),
    })
}

/// About what reading `chars` characters in `files` map passes costs: a
/// token per 3.5 characters in, 400 tokens out a file, at the wiki
/// model's price doubled, plus the embeddings.
#[must_use]
pub fn estimate(chars: usize, files: usize) -> f64 {
    let tokens_in = chars as f64 / 3.5 + files as f64 * 350.0;
    let tokens_out = files as f64 * 400.0;
    (tokens_in * 0.088 + tokens_out * 0.297) * 2.0 / 1_000_000.0 + tokens_in * 0.165 / 1_000_000.0
}

/// Reads the folder into its wiki: what changed since the last reading.
pub async fn read_with(context: &Context, folder: &Path) -> Result<read::Reading, AppError> {
    let folder = canonical(folder)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let (snapshot, _) = snapshot(&folder, &context.data_dir)?;
    let mut wiki = load_or_new(context, &folder);
    let before = wiki.spent_usd;
    indexed(context, &mut wiki, &snapshot, read::MAX_EMBEDDED_PER_READ, None).await;
    save(context, &folder, &wiki);
    let mut keep = |wiki: &Wiki| save(context, &folder, wiki);
    let mut reading = read::read(&mut wiki, &snapshot, context.reader.clone(), &mut keep).await;
    // The new pages' sentences, embedded.
    indexed(context, &mut wiki, &snapshot, read::MAX_EMBEDDED_PER_READ, None).await;
    save(context, &folder, &wiki);
    reading.cost_usd = wiki.spent_usd - before;
    charge(context, reading.cost_usd);
    Ok(reading)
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
        return Err(AppError::new("code_wiki_no_question", "Ask a question about the repository."));
    }
    let folder = canonical(folder)?;
    let max_usd = match asker {
        Asker::Person => None,
        Asker::Agent => {
            let left = context
                .meter
                .remaining(&folder)
                .map_or(AGENT_QUESTION_CAP_USD, |left| left.min(AGENT_QUESTION_CAP_USD));
            if left < ANSWER_RESERVE_USD {
                return Err(spent_out());
            }
            Some(left - ANSWER_RESERVE_USD)
        }
    };
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let (snapshot, truncated) = snapshot(&folder, &context.data_dir)?;
    let mut wiki = load_or_new(context, &folder);
    let before = wiki.spent_usd;
    indexed(context, &mut wiki, &snapshot, read::MAX_EMBEDDED_PER_ASK, max_usd).await;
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
    save(context, &folder, &wiki);
    let cost = wiki.spent_usd - before;
    charge(context, cost);
    if asker == Asker::Agent {
        context.meter.charge(&folder, cost);
    }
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
pub async fn route_ask(root: &Path, raw: &[u8]) -> (u16, Value) {
    #[derive(serde::Deserialize)]
    struct Body {
        question: String,
    }
    let Ok(body) = serde_json::from_slice::<Body>(raw) else {
        return (400, json!({"error": "bad request: a question is needed"}));
    };
    let Some(context) = installed() else {
        return (400, json!({"error": unavailable().message}));
    };
    match ask_with(
        &context,
        root,
        &body.question,
        ask::Options {
            repo_map: REPO_MAP_IN_ANSWERS,
        },
        Asker::Agent,
    )
    .await
    {
        Ok(answer) => (200, serde_json::to_value(&answer).unwrap_or_else(|_| json!({}))),
        Err(error) => (400, json!({"error": error.message, "code": error.code})),
    }
}
