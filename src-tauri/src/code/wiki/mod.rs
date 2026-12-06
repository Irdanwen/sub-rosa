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
mod audit3_tests;
#[cfg(test)]
mod audit4_tests;
#[cfg(test)]
mod pass2_tests;
#[cfg(test)]
mod pass4_tests;
#[cfg(test)]
mod pass5_tests;
#[cfg(test)]
mod pass6_tests;
#[cfg(test)]
mod pass7_tests;
#[cfg(test)]
mod pass8_tests;
#[cfg(test)]
mod pass9_tests;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use serde::Serialize;
use serde_json::{json, Value};

use crate::domain::types::AppError;
use crate::redacted::Redacted;

use crate::code::rules::effective::{Scope, Unreadable};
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
    /// Where the rules of the folder at the given root are, as a run of
    /// this process reads them (`rules::effective::Scope`): the wiki asks
    /// its marks of the rules, never a file of its own (second pass, M1;
    /// fourth pass, M5).
    pub scope: Arc<dyn Fn(&Path) -> Scope + Send + Sync>,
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

/// The rules the app's runs read: those of its data folder, where every
/// code runtime's home sits (`code_runtime::home_path`), even before a
/// runtime was spawned.
#[must_use]
pub fn app_scope(data_dir: &Path) -> Arc<dyn Fn(&Path) -> Scope + Send + Sync> {
    let scope = Scope::of_dir(data_dir);
    Arc::new(move |_| scope.clone())
}

/// The rules the code CLI's runs read: those beside its runtime's home
/// (`<data>/code-cli/`), as its spawn names them, even before (or without)
/// a run.
#[must_use]
pub fn cli_scope(data_dir: &Path) -> Arc<dyn Fn(&Path) -> Scope + Send + Sync> {
    let scope = Scope::of_runtime_home(&crate::hermes_bridge::headless::code_hermes_home(data_dir));
    Arc::new(move |_| scope.clone())
}

/// The app's context: its data folder, its keychain key, the person's key
/// and base read at each call. Installed once. The person's rules and the
/// trust answers are the app's (`<data>/code-rules.json` and
/// `<data>/code-project-trust.json`, as a runtime's spawn names them).
pub fn install_app(data_dir: &Path) {
    if crate::code::rules::person_path().is_none() {
        crate::code::rules::use_person_dir(data_dir);
    }
    if installed().is_some() {
        return;
    }
    install(app_context(data_dir));
}

/// The context [`install_app`] installs.
#[must_use]
pub fn app_context(data_dir: &Path) -> Context {
    Context {
        data_dir: data_dir.to_path_buf(),
        scope: app_scope(data_dir),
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
    }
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
        scope: cli_scope(data_dir),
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
    fn account(&self) -> Option<&'static str> {
        (**self).account()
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

/// The wiki reads nothing: its marks cannot be told (no rules known here,
/// or a rules file that cannot be read, named with its line when known).
pub(crate) fn no_rules(refused: Option<&Unreadable>) -> AppError {
    let message = match refused {
        None => crate::tr!(
            "The code wiki cannot tell which files your rules mark as secret here, so it reads nothing."
        ),
        Some(refused) => {
            let file = refused.file.display().to_string();
            match (refused.whole_file, refused.line) {
                (true, Some(line)) => crate::tr!(
                    "The code wiki reads nothing: the rules file {file} cannot be read (line {line}), so which files it marks as secret is not known. Fix it, then try again.",
                    file = file,
                    line = line
                ),
                (true, None) => crate::tr!(
                    "The code wiki reads nothing: the rules file {file} cannot be read, so which files it marks as secret is not known. Fix it, then try again.",
                    file = file
                ),
                (false, _) => crate::tr!(
                    "The code wiki reads nothing: rule {rule} of {file} is set aside, so which files it marks as secret is not known. Fix it, then try again.",
                    rule = refused.rule,
                    file = file
                ),
            }
        }
    };
    AppError::new("code_wiki_no_rules", message)
}

/// What the wiki saw of a folder beside its files' text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The list was cut (too many files, or the walk ran out of time).
    pub truncated: bool,
    /// The files left out unread because they have more than one name.
    pub several_names: Vec<String>,
    /// The project's rules fell since the person trusted it (fifth pass,
    /// B19).
    pub project_rules_lapsed: bool,
    /// The files left out for their bytes: larger than the bound, not
    /// UTF-8, or holding a NUL (sixth pass, B25).
    pub not_text: Vec<String>,
    /// How many files the walk found the wiki would take: past
    /// [`source::MAX_FILES`], a reading and a question are refused before
    /// anything is paid (sixth pass, M9).
    pub found: usize,
}

impl Seen {
    /// The files found, when they are more than the wiki reads.
    #[must_use]
    pub fn too_many(&self) -> Option<usize> {
        (self.found > source::MAX_FILES).then_some(self.found)
    }
}

/// The folder's files the wiki takes in `scope`, as text, and what it saw
/// beside them. When the marks cannot be told (no rules known, a rules
/// file that cannot be read), nothing: they are never guessed (fail
/// closed).
pub fn snapshot(folder: &Path, scope: &Scope) -> Result<(Snapshot, Seen), AppError> {
    let marks = source::Marks::effective(scope, folder)?;
    let opened = crate::code::structure::walk::Folder::open(folder)?;
    let deadline = crate::code::structure::walk::Deadline::after(WALK_BUDGET);
    let (files, truncated, found) = source::list(&opened, &marks, deadline);
    let mut seen = Seen {
        truncated,
        several_names: Vec::new(),
        project_rules_lapsed: marks.project_rules_lapsed,
        not_text: Vec::new(),
        found,
    };
    let mut out = Snapshot::new();
    for relative in files {
        if deadline.passed() {
            seen.truncated = true;
            break;
        }
        match source::read(&opened, &relative, &marks) {
            Ok(source::Taken::Text(text)) => {
                out.insert(source::name_of(&relative), text);
            }
            Ok(source::Taken::SeveralNames) => seen.several_names.push(source::name_of(&relative)),
            Ok(source::Taken::NotText) => seen.not_text.push(source::name_of(&relative)),
            Ok(source::Taken::Skipped) | Err(_) => {}
        }
    }
    Ok((out, seen))
}

/// The snapshot of `folder` in the context's scope.
fn snapshot_for(context: &Context, folder: &Path) -> Result<(Snapshot, Seen), AppError> {
    snapshot(folder, &(context.scope)(folder))
}

/// The state's account of what the snapshot left out for a rule the person
/// may not expect: the files of several names, the project's rules fallen.
fn tell_names(state: &mut ask::State, seen: &Seen) {
    state.several_names_count = seen.several_names.len();
    state.several_names = seen.several_names.iter().take(20).cloned().collect();
    state.project_rules_lapsed = seen.project_rules_lapsed;
    state.not_text_count = seen.not_text.len();
    state.not_text = seen.not_text.iter().take(20).cloned().collect();
    state.too_many_files = seen.too_many().unwrap_or(0);
    state.max_files = source::MAX_FILES;
}

/// The same account on a reading (fifth pass, B19, B21).
fn tell_reading(reading: &mut read::Reading, seen: &Seen) {
    reading.several_names_count = seen.several_names.len();
    reading.several_names = seen.several_names.iter().take(20).cloned().collect();
    reading.project_rules_lapsed = seen.project_rules_lapsed;
    reading.not_text_count = seen.not_text.len();
    reading.not_text = seen.not_text.iter().take(20).cloned().collect();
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

fn unwritable(context: &Context, cause: &str) -> AppError {
    AppError::new(
        "code_wiki_store_unwritable",
        crate::tr!(
            "The code wiki cannot keep what it reads in {place} ({cause}), so it reads nothing and nothing is paid.",
            place = context.data_dir.join(store::DIR_NAME).display(),
            cause = cause
        ),
    )
}

/// What can be told before the folder's lock and before anything is paid
/// (sixth pass, M9): a folder of more files than the wiki reads is
/// refused, the count said; a file whose part would be larger than a part
/// holds is refused, named; a store that cannot be written (its folder a
/// file, a folder that refuses writing) is refused with the cause, by an
/// empty file made and renamed under a name of its own (fourth pass, B14;
/// fifth pass, M8). No byte is written to find out (B23).
fn admissible(
    context: &Context,
    folder: &Path,
    dir: &Path,
    snapshot: &Snapshot,
    seen: &Seen,
) -> Result<(), AppError> {
    if let Some(count) = seen.too_many() {
        return Err(AppError::new(
            "code_wiki_too_many_files",
            crate::tr!(
                "This folder has {count} files the code wiki would read, and it reads at most {max}, so it reads nothing and nothing is paid. Open one of its folders instead.",
                count = count,
                max = source::MAX_FILES
            ),
        ));
    }
    for (path, text) in snapshot {
        if store::chunk_bound(path, text) > store::MAX_CHUNK_BYTES {
            return Err(AppError::new(
                "code_wiki_too_large",
                crate::tr!(
                    "The file {file} would take more room in the code wiki than one of its parts holds ({max} MiB), so it reads nothing and nothing is paid. Mark it as a secret file to leave it out.",
                    file = path,
                    max = store::MAX_CHUNK_BYTES / (1024 * 1024)
                ),
            ));
        }
    }
    store::probe(dir, folder).map_err(|cause| unwritable(context, &cause))
}

/// What a piece of work on the wiki is expected to write, and the bound of
/// its largest file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Room {
    /// The room it needs at once on the store's disk.
    pub needed: u64,
    /// Its largest file, at its bound.
    pub largest: u64,
}

/// What a reading (`reading`) or a question of `wiki` over `snapshot` is
/// expected to write before its last save is done, the index already
/// brought up to `snapshot` (`read::update_index`, which said what it
/// `cut` again), and the bound of its largest file (seventh pass, B28).
///
/// The parts it may change: the files cut again, the ones to read, those
/// its vectors land in (at most `embed_limit` within `max_usd`, twice for
/// a reading, which embeds before and after its pages), and for a reading
/// the folders' pages and the architecture. Each file's part is counted as
/// it will be written: as it encodes now (`store::plain_sizes`), a vector
/// for each one the work embeds there, and for a file to read its page at
/// its expected size (`store::page_estimate`, the margin written there);
/// a derived page at its expected size, or as it encodes now and its new
/// vectors. Then the manifests, at their bound.
///
/// A reading is counted twice: a part is written beside the version it
/// replaces, which goes only once the manifest moves, and a reading writes
/// each part several times (its passages' vectors, its page, its
/// sentences' vectors), so at its last save every part it changed is on
/// disk twice. A question saves once: each part it changes is written
/// once, beside a version that was already there. Nothing is paid to know
/// it (sixth pass, B23).
pub(crate) fn room_for(
    wiki: &Wiki,
    snapshot: &Snapshot,
    cut: &[String],
    embed_limit: usize,
    max_usd: Option<f64>,
    reading: bool,
) -> Room {
    use std::collections::{BTreeMap, BTreeSet};
    let mut files: BTreeSet<&str> = BTreeSet::new();
    for path in cut {
        if let Some((path, _)) = snapshot.get_key_value(path) {
            files.insert(path);
        }
    }
    let mut to_read: BTreeSet<&str> = BTreeSet::new();
    if reading {
        for (path, _) in read::to_read(wiki, snapshot) {
            if let Some((path, _)) = snapshot.get_key_value(&path) {
                files.insert(path);
                to_read.insert(path);
            }
        }
    }
    let limit = if reading {
        embed_limit.saturating_mul(2)
    } else {
        embed_limit
    };
    let mut vectors: BTreeMap<String, u64> = BTreeMap::new();
    let mut derived: BTreeSet<&str> = BTreeSet::new();
    for (doc, _) in read::embedding_plan(wiki, snapshot, limit, max_usd) {
        match doc {
            index::Doc::Passage(i) => {
                if let Some((path, _)) = snapshot.get_key_value(&wiki.passages[i].path) {
                    files.insert(path);
                    *vectors.entry(store::chunk_of_file(path)).or_default() += 1;
                }
            }
            index::Doc::Claim(p, _) => {
                let page = &wiki.pages[p];
                match page
                    .id
                    .strip_prefix("file:")
                    .and_then(|path| snapshot.get_key_value(path))
                {
                    Some((path, _)) => {
                        files.insert(path);
                        *vectors.entry(store::chunk_of_file(path)).or_default() += 1;
                    }
                    None => {
                        derived.insert(&page.id);
                        *vectors.entry(page.id.clone()).or_default() += 1;
                    }
                }
            }
        }
    }
    let keys: BTreeSet<String> = files
        .iter()
        .map(|path| store::chunk_of_file(path))
        .chain(derived.iter().map(|id| (*id).to_string()))
        .collect();
    let now = store::plain_sizes(wiki, &keys);
    let grown = |key: &str| {
        now.get(key).copied().unwrap_or(0)
            + vectors.get(key).copied().unwrap_or(0) * (store::vector_bytes() + 8)
    };
    // Each part: what it is expected to take, and its bound.
    let mut parts: Vec<(String, u64, u64)> = files
        .iter()
        .map(|path| {
            let key = store::chunk_of_file(path);
            let page = if to_read.contains(path) {
                store::page_estimate(std::iter::once(*path))
            } else {
                0
            };
            let expected = store::sealed_size(grown(&key)) + page;
            (key, expected, store::chunk_bound(path, &snapshot[*path]))
        })
        .collect();
    if reading {
        let mut modules: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for (path, text) in snapshot {
            if read::needs_page(text) {
                modules.entry(read::module_of(path)).or_default().push(path);
            }
        }
        let all: Vec<&str> = modules.values().flatten().copied().collect();
        for (module, members) in &modules {
            if members.len() >= 2 {
                parts.push((
                    format!("module:{module}"),
                    store::page_estimate(members.iter().copied()),
                    store::page_bound(1, members.iter().copied()),
                ));
            }
        }
        if !all.is_empty() {
            parts.push((
                "architecture".to_string(),
                store::page_estimate(all.iter().copied()),
                store::page_bound(1, all.iter().copied()),
            ));
        }
    } else {
        for id in &derived {
            let sources = wiki
                .pages
                .iter()
                .find(|page| page.id == *id)
                .map(|page| page.sources.keys().map(String::as_str).collect::<Vec<_>>())
                .unwrap_or_default();
            parts.push((
                (*id).to_string(),
                store::sealed_size(grown(id)),
                store::page_bound(1, sources),
            ));
        }
    }
    let paths: u64 = snapshot.keys().map(|path| path.len() as u64).sum();
    // The manifests name every file's part and every derived page's.
    let derived_parts = parts.len() - files.len();
    let manifests = store::manifest_bound(snapshot.len() + derived_parts, paths);
    let times = if reading { 2 } else { 1 };
    #[cfg(test)]
    {
        ROOM_PARTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(wiki.folder.clone(), keys.clone());
        ROOM_COUNTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                wiki.folder.clone(),
                parts
                    .iter()
                    .map(|(key, expected, bound)| (key.clone(), (*expected, *bound)))
                    .collect(),
            );
    }
    Room {
        needed: margin(
            (parts.iter().map(|(_, expected, _)| expected).sum::<u64>() + manifests)
                .saturating_mul(times),
        ),
        largest: parts
            .iter()
            .map(|(_, _, bound)| *bound)
            .max()
            .unwrap_or(0)
            .max(manifests),
    }
}

/// The margin on the room asked, in percent of what the work is expected
/// to write (eighth pass, B33). Measured on the worst page the store takes
/// (64 sentences a page, 200 files, a reading): the expectation fell
/// 0.26 % over the store's real peak, the margin of a rounding. 12 % is
/// asked: the 10 % the pilot set as a floor, for the one term the room
/// guesses (a model's text, bounded at 8 bytes a token), and 2 % for the
/// blocks a disk rounds every file up to (1.3 % measured on the same case).
/// More would cost the person a refusal for room they have: on this
/// repository a first reading asks 2.6 times the wiki it leaves, and 12 %
/// keeps it under the three times its test holds. It is a ratchet: a test
/// holds it at 10 % or more and the worst case over the peak by that much.
pub const ROOM_MARGIN_PERCENT: u64 = 12;

/// `needed` and the margin of [`ROOM_MARGIN_PERCENT`].
fn margin(needed: u64) -> u64 {
    let more = u128::from(needed) * u128::from(ROOM_MARGIN_PERCENT) / 100;
    needed.saturating_add(u64::try_from(more).unwrap_or(u64::MAX))
}

/// Each part the last [`room_for`] of a folder counted, by key: what it
/// expected the part to take and the part's bound (seventh pass, B27, B28).
#[cfg(test)]
pub(crate) static ROOM_COUNTED: LazyLock<Mutex<HashMap<String, Counted>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// What a room counted for each part: what it expected, and its bound.
#[cfg(test)]
pub(crate) type Counted = std::collections::BTreeMap<String, (u64, u64)>;

/// The room the work needs, asked of the disk before anything is paid
/// (sixth pass, B23): the free space of the store's disk read
/// (`store::free_bytes`) against [`room_for`], and this process's largest
/// file (`RLIMIT_FSIZE`) against its largest file.
fn room(
    context: &Context,
    wiki: &Wiki,
    snapshot: &Snapshot,
    cut: &[String],
    embed_limit: usize,
    max_usd: Option<f64>,
    reading: bool,
) -> Result<(), AppError> {
    let needed = room_for(wiki, snapshot, cut, embed_limit, max_usd, reading);
    #[cfg(test)]
    store_room_seen(&context.data_dir, needed);
    let free = store::free_bytes(&context.data_dir).map_err(|cause| unwritable(context, &cause))?;
    if free < needed.needed {
        return Err(unwritable(
            context,
            &crate::tr!(
                "{needed} MiB needed, {free} MiB free",
                needed = needed.needed.div_ceil(1024 * 1024),
                free = free / (1024 * 1024)
            ),
        ));
    }
    let largest = store::largest_file_allowed();
    if largest < needed.largest {
        return Err(unwritable(
            context,
            &crate::tr!(
                "a file of {needed} bytes needed, at most {allowed} allowed",
                needed = needed.largest,
                allowed = largest
            ),
        ));
    }
    Ok(())
}

/// The parts each folder's last [`room_for`] counted, by key: what a test
/// holds against the parts the work wrote.
#[cfg(test)]
pub(crate) static ROOM_PARTS: LazyLock<Mutex<HashMap<String, std::collections::BTreeSet<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The last [`Room`] each test's store was asked for.
#[cfg(test)]
pub(crate) static ROOMS: LazyLock<Mutex<HashMap<PathBuf, Room>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(test)]
fn store_room_seen(data_dir: &Path, room: Room) {
    ROOMS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(data_dir.to_path_buf(), room);
}

/// The wiki a piece of work will save: kept, or new. A manifest of the
/// key's folder that does not open is refused before anything is paid,
/// and left as it is (seventh pass, M11).
fn load_for_writing(context: &Context, folder: &Path, key: &key::Held) -> Result<Wiki, AppError> {
    let bytes = key.key()?;
    match store::load_checked(&context.data_dir, folder, &bytes) {
        Ok(kept) => Ok(kept.unwrap_or_else(|| Wiki::new(folder))),
        Err(store::Unopened) => Err(store::unopened_error()),
    }
}

/// The longest a piece of work waits for another process that holds the
/// wiki (seventh pass, M10). A question takes about 4 s on the largest
/// repository measured (the sixth pass's measure); a reading takes minutes,
/// and a question waiting behind one is better refused, said, than left
/// hanging past a minute.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// What each test's store waits for, instead of [`LOCK_WAIT`].
#[cfg(test)]
pub(crate) static LOCK_WAITS: LazyLock<Mutex<HashMap<PathBuf, std::time::Duration>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock_wait(data_dir: &Path) -> std::time::Duration {
    #[cfg(test)]
    if let Some(wait) = LOCK_WAITS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(data_dir)
    {
        return *wait;
    }
    let _ = data_dir;
    LOCK_WAIT
}

/// Holds the wiki of `folder` in the key's folder `dir` for one writer:
/// taken before the manifest is read, given back once the last save is
/// written (when the file is dropped), between processes (`flock`,
/// `LockFileEx`) as `folder_lock` does within one. Another holder is
/// waited for, at most [`LOCK_WAIT`], then refused before anything is paid
/// (seventh pass, M10).
async fn hold_store(
    context: &Context,
    dir: &Path,
    folder: &Path,
) -> Result<crate::file_lock::Locked, AppError> {
    let started = std::time::Instant::now();
    let wait = lock_wait(&context.data_dir);
    loop {
        match store::try_lock(dir, folder) {
            Ok(Some(held)) => return Ok(held),
            Ok(None) if started.elapsed() < wait => {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            Ok(None) => return Err(busy_error(wait)),
            Err(cause) => return Err(unwritable(context, &cause)),
        }
    }
}

/// The refusal of a piece of work that waited for the wiki's lock in vain.
fn busy_error(wait: std::time::Duration) -> AppError {
    AppError::new(
        "code_wiki_busy",
        crate::tr!(
            "Another program on this device is writing this folder's code wiki, so this waited {seconds} s and stopped: nothing was read or paid. Try again once it is done.",
            seconds = wait.as_secs()
        ),
    )
}

/// Keeps the wiki; a failure is the person's to know (fifth pass, B18),
/// with its cause. The key's program is remembered beside, so `status`
/// finds its folder without the keychain (seventh pass, M11).
fn save(context: &Context, folder: &Path, wiki: &Wiki, key: &key::Held) -> Result<(), AppError> {
    let kept = store::save(&context.data_dir, folder, wiki, key);
    if kept.is_ok() {
        if let (Some(account), Ok(bytes)) = (context.key.account(), key.key()) {
            if let Err(error) = store::remember_owner(&context.data_dir, account, &bytes) {
                // Counted, never fatal: `status` without the key says less.
                eprintln!(
                    "code wiki: its folder could not be remembered ({})",
                    error.code
                );
            }
        }
    }
    kept.map(|_| ()).map_err(|error| {
        AppError::new(
            "code_wiki_not_kept",
            crate::tr!(
                "The code wiki could not keep what it read in {place} ({cause}), so the reading stopped there and nothing more is paid.",
                place = context.data_dir.join(store::DIR_NAME).display(),
                cause = error.message
            ),
        )
    })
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
            read::embed_missing(wiki, snapshot, embedder.as_ref(), limit, max_usd)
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
/// left beside it in its program's folder (`store::Manifest`: counts and
/// parts, no file, seventh pass, B29), so what changed since is not known
/// (`standing_unknown`). It takes no lock between processes: a manifest is
/// written whole and renamed in place (seventh pass, M10).
pub async fn status_with(context: &Context, folder: &Path) -> Result<Status, AppError> {
    let folder = canonical(folder)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    let (snapshot, seen) = snapshot_for(context, &folder)?;
    let dir = store::owner_dir(&context.data_dir, context.key.as_ref());
    // A forgetting of this folder's wiki that was cut short is finished
    // before it is looked at (ninth pass, B39); it never makes a folder.
    if let Some(dir) = &dir {
        let _ = store::finish_interrupted(dir, &folder);
    }
    let (mut state, pending, spent_usd) = match context.key.held() {
        Some(bytes) => {
            let (wiki, unopened) = match store::load_checked(&context.data_dir, &folder, &bytes) {
                Ok(kept) => (kept.unwrap_or_else(|| Wiki::new(&folder)), false),
                Err(store::Unopened) => (Wiki::new(&folder), true),
            };
            let pending = read::to_read(&wiki, &snapshot);
            let mut state = ask::state_of(&wiki, &snapshot, seen.truncated);
            state.unopened = unopened;
            (state, pending, wiki.spent_usd)
        }
        None => {
            let manifest = dir
                .as_deref()
                .and_then(|dir| store::load_manifest(dir, &folder));
            let (mut state, pending) =
                ask::state_of_manifest(manifest.as_ref(), &snapshot, seen.truncated);
            // A part gone or of another size is seen without the key.
            if let (Some(manifest), Some(dir)) = (&manifest, &dir) {
                let (parts, pages) = manifest.missing(dir);
                state.damaged_parts = parts;
                state.damaged_pages = pages;
                state.stale_count += pages;
            }
            (state, pending, manifest.map_or(0.0, |kept| kept.spent_usd))
        }
    };
    // An older wiki is said until this one is read; it is never removed.
    state.older_shape = !state.read && store::older_shape(&context.data_dir, &folder);
    let others = store::others_found(&context.data_dir, &folder, dir.as_deref());
    state.other_wikis = others.count;
    state.other_bytes = others.bytes;
    tell_names(&mut state, &seen);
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
    let (snapshot, seen) = snapshot_for(context, &folder)?;
    // Before anything is paid: the folder's count, each part's bound and a
    // store that can be written (B14, M8, M9); then, the wiki loaded and
    // its index brought up to the snapshot (both free), the room of what
    // the reading will write (B23). A reading it could not keep is never
    // paid.
    let dir = store::dir_of(&context.data_dir, &*key.key()?);
    admissible(context, &folder, &dir, &snapshot, &seen)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    // One writer between processes too, from before the manifest is read
    // to after the last save (M10).
    let _store = hold_store(context, &dir, &folder).await?;
    let mut wiki = load_for_writing(context, &folder, &key)?;
    let changes = read::update_index(&mut wiki, &snapshot);
    room(
        context,
        &wiki,
        &snapshot,
        &changes.cut,
        read::MAX_EMBEDDED_PER_READ,
        None,
        true,
    )?;
    let before = wiki.spent_usd;
    // What was paid is counted even when the reading stops on a save.
    let stopped = |wiki: &Wiki, error: AppError| {
        charge(context, wiki.spent_usd - before);
        error
    };
    indexed(
        context,
        &mut wiki,
        &snapshot,
        read::MAX_EMBEDDED_PER_READ,
        None,
    )
    .await;
    if let Err(error) = save(context, &folder, &wiki, &key) {
        return Err(stopped(&wiki, error));
    }
    let mut keep = |wiki: &Wiki| save(context, &folder, wiki, &key);
    let mut reading =
        match read::read(&mut wiki, &snapshot, context.reader.clone(), &mut keep).await {
            Ok(reading) => reading,
            Err(read::Stopped { error, .. }) => return Err(stopped(&wiki, error)),
        };
    // The new pages' sentences, embedded.
    indexed(
        context,
        &mut wiki,
        &snapshot,
        read::MAX_EMBEDDED_PER_READ,
        None,
    )
    .await;
    if let Err(error) = save(context, &folder, &wiki, &key) {
        return Err(stopped(&wiki, error));
    }
    reading.cost_usd = wiki.spent_usd - before;
    tell_reading(&mut reading, &seen);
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
    // The key first: a keychain that refuses it costs nothing (B2). The
    // store is tried once the snapshot is known, before anything is paid
    // (B14, B18).
    let key = sealing(context)?;
    let dir = store::dir_of(&context.data_dir, &*key.key()?);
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
    // The snapshot, then what can be told outside the folder's lock (the
    // count, the parts' bounds, a store that can be written: M8, M9), then
    // under it, the wiki loaded and indexed (free), the room of what the
    // question will write (B23): all before anything is paid.
    #[cfg(test)]
    let mut step = trace_start();
    let prepared = snapshot_for(context, &folder).and_then(|(snapshot, seen)| {
        #[cfg(test)]
        step("snapshot");
        admissible(context, &folder, &dir, &snapshot, &seen).map(|()| (snapshot, seen))
    });
    #[cfg(test)]
    step("admissible");
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    // One writer between processes too, from before the manifest is read
    // to after the save (M10).
    let store_held = match &prepared {
        Ok(_) => hold_store(context, &dir, &folder).await.map(Some),
        Err(_) => Ok(None),
    };
    let prepared = prepared.and_then(|found| store_held.map(|held| (found, held)));
    let prepared = prepared.and_then(|((snapshot, seen), held)| {
        let mut wiki = load_for_writing(context, &folder, &key)?;
        #[cfg(test)]
        step("load");
        let changes = read::update_index(&mut wiki, &snapshot);
        #[cfg(test)]
        step("update_index");
        room(
            context,
            &wiki,
            &snapshot,
            &changes.cut,
            read::MAX_EMBEDDED_PER_ASK,
            max_usd,
            false,
        )
        .map(|()| (snapshot, seen, wiki, held))
    });
    let worked = match prepared {
        Ok((snapshot, seen, mut wiki, _store)) => {
            let before = wiki.spent_usd;
            #[cfg(test)]
            step("room");
            indexed(
                context,
                &mut wiki,
                &snapshot,
                read::MAX_EMBEDDED_PER_ASK,
                max_usd,
            )
            .await;
            #[cfg(test)]
            step("indexed");
            let outcome = ask::answer(
                &mut wiki,
                &snapshot,
                seen.truncated,
                question,
                context.reader.as_ref(),
                context.embedder.as_deref(),
                options,
            )
            .await
            .map(|mut answer| {
                tell_names(&mut answer.wiki, &seen);
                let others = store::others_found(&context.data_dir, &folder, Some(&dir));
                answer.wiki.other_wikis = others.count;
                answer.wiki.other_bytes = others.bytes;
                answer.note = ask::note_of(&answer.wiki);
                answer
            });
            // An answer paid is given even when what it added could not be
            // kept; the note says so (fifth pass, B18).
            #[cfg(test)]
            step("answer");
            let kept = save(context, &folder, &wiki, &key);
            #[cfg(test)]
            step("save");
            let outcome = outcome.map(|mut answer| {
                if let Err(error) = &kept {
                    answer.kept = false;
                    answer.note.push_str(&format!(
                        " What this question added to the wiki could not be kept ({}): the next question pays for it again.",
                        error.code
                    ));
                }
                answer
            });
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

/// Under `SUBROSA_WIKI_TRACE`, each step of a question and its time, on
/// stderr (the measure of point 1, sixth pass).
#[cfg(test)]
fn trace_start() -> impl FnMut(&str) {
    let mut at = std::time::Instant::now();
    let on = std::env::var_os("SUBROSA_WIKI_TRACE").is_some();
    move |label: &str| {
        if on {
            eprintln!(
                "WIKI TRACE {label}: {:.0} ms",
                at.elapsed().as_secs_f64() * 1000.0
            );
        }
        at = std::time::Instant::now();
    }
}

/// Forgets the folder's wiki.
pub async fn forget_with(context: &Context, folder: &Path) -> Result<bool, AppError> {
    let folder = canonical(folder)?;
    // Its own folder only, found as `status` finds it, never by asking the
    // keychain (second pass, B3; seventh pass, M11): none, nothing kept.
    let Some(dir) = store::owner_dir(&context.data_dir, context.key.as_ref()) else {
        return Ok(false);
    };
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    // The store takes the wiki's lock inside the folder it opened, and
    // never makes a folder that is gone (ninth pass, B39). A wiki another
    // process is writing is waited for, as a reading waits (seventh pass,
    // M10).
    let started = std::time::Instant::now();
    let wait = lock_wait(&context.data_dir);
    loop {
        match store::forget(&dir, &folder)? {
            store::Forgetting::Forgot => return Ok(true),
            store::Forgetting::Nothing | store::Forgetting::Finished | store::Forgetting::Gone => {
                return Ok(false)
            }
            store::Forgetting::Linked => return Err(linked_error()),
            store::Forgetting::Busy if started.elapsed() < wait => {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            store::Forgetting::Busy => return Err(busy_error(wait)),
        }
    }
}

/// The refusal to forget what sits behind a link (ninth pass, B36).
fn linked_error() -> AppError {
    AppError::new(
        "code_wiki_linked",
        crate::tr!(
            "The folder of this key's wikis is a link, so nothing was forgotten: a link is never followed to remove files."
        ),
    )
}

/// The folder of the wikis of the key this program uses: the one it holds
/// the key of, or failing that the one its pointer names, if that folder is
/// there. Neither is an error: a program that does not know which wiki is
/// its own forgets none of the others (ninth pass, B37).
fn own_folder(context: &Context) -> Result<PathBuf, AppError> {
    // A key held names its folder whether or not it keeps a wiki yet; a
    // pointer does so only while the folder it names is there.
    let held = context.key.held().is_some();
    store::owner_dir(&context.data_dir, context.key.as_ref())
        .filter(|own| held || own.is_dir())
        .ok_or_else(|| {
            AppError::new(
                "code_wiki_owner_unknown",
                crate::tr!(
                    "This program does not know which of the wikis is its own, so nothing was forgotten. Read this folder or ask about it once, then ask again."
                ),
            )
        })
}

/// Forgets the wikis of this folder the other keys' folders keep (another
/// program's, or a key made again), never this key's own. The person's to
/// ask and to confirm, never done on its own (eighth pass, B32; ninth pass,
/// B40): `confirmed` says the person was shown how many and how much, and
/// said yes. Without it nothing is touched. It needs no keychain, as
/// [`status_with`] and [`forget_with`] need none, but it needs to know
/// which wiki is the program's own: with neither a key held nor a valid
/// pointer, none is forgotten (ninth pass, B37).
pub async fn forget_others_with(
    context: &Context,
    folder: &Path,
    confirmed: bool,
) -> Result<store::Others, AppError> {
    if !confirmed {
        return Err(AppError::new(
            "code_wiki_unconfirmed",
            crate::tr!(
                "Forgetting the other wikis of this folder needs your confirmation: nothing was forgotten."
            ),
        ));
    }
    let folder = canonical(folder)?;
    let own = own_folder(context)?;
    let lock = folder_lock(&folder);
    let _held = lock.lock().await;
    store::forget_others(&context.data_dir, &folder, &own)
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
