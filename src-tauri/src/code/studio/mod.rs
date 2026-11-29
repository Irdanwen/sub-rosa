//! The Studio at the service of a code run (lot C8.9, idea 12 of the code
//! plan, ADR-0148): the app being built needs an icon or an image; the run
//! asks the Studio for it with a quote, the person sees the price and says
//! yes or no, and the files land in the folder at the right sizes, inside
//! the step of the call that asked, as changes to review like any other.
//!
//! Two tools of the `subrosa_code` MCP server, the rewrite's shape
//! (`structural_rewrite`, then `structural_rewrite_apply`):
//!
//! - **`studio_asset_quote`** costs nothing and writes nothing: what was
//!   asked (an iOS app icon set or one image), where it goes, which model,
//!   its price from the operator's public table, the files it would write.
//!   A model the table does not price for that kind is refused, the
//!   cheapest of the kind named: never one chosen for the agent. A path
//!   that is not plain, inside `.git`, a credential or a secret file (both
//!   of the app's lists) is refused, for the place written and for an
//!   edit's picture alike; so is a description holding a key's shape.
//! - **`studio_asset_generate`** spends, and only on the person's
//!   gesture. Its step is opened by the runtime's plugin for the quote its
//!   arguments name (as an apply's is); the app then shows the quote on a
//!   card in the run bar (`subrosa://code-studio`) and waits for the
//!   window's Generate or Decline (`commands`), at most [`ANSWER_WAIT`].
//!   Generate makes the person's `PersonGesture` (a fifth maker of
//!   ADR-0141's closed list): the one value [`operator::make`] takes. The
//!   quote must fit the run's budget before the card, and is held of it
//!   under the guard's lock before sending (`try_reserve_side`, C8.3's
//!   hold): requests answered together never pass on one remainder. The
//!   hold settles at the cost (`settle_side`), whatever the picture
//!   became. The files are made by the app (`preset`) and written
//!   through the folder's descriptors, fenced from its git folders, only
//!   while the call is open (`RunTimeline::while_call_open`): the timeline
//!   records them in that step, the provenance journal with it, and the
//!   review lists them.
//!
//! **Nothing is replaced without being said** (second pass). The quote, the
//! card and the result list the files that already exist where the Studio
//! writes and would be replaced. The person's Generate covers that list: it
//! is read again when they answer, before anything is sent, and again at the
//! write; if it changed, nothing is sent or written and the same quote can
//! be asked again, with the new list on a new card.
//!
//! **What the Studio returns is untrusted for the agent.** The tool's
//! result is labelled `other` by name (`trust-sources.json`), and it holds
//! only what the app wrote: whether it was made, the files, the model and
//! the cost; never a word the operator returned (an error of its own goes
//! to the local log, the agent reads a code and a status). Nothing here can approve a
//! call or widen a permission: this module names no rule's writer, and the
//! only gesture it holds is the window's.
//!
//! A run of the CLI has no window to ask: its Studio tools refuse.

pub mod commands;
pub mod operator;
pub mod preset;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::code::auto::authority::PersonGesture;
use crate::code::guard::{Driver, RunGuard};
use crate::code::timeline::RunTimeline;

/// The two tools, as the runtime names them.
pub const QUOTE_TOOL: &str = "mcp__subrosa_code__studio_asset_quote";
pub const GENERATE_TOOL: &str = "mcp__subrosa_code__studio_asset_generate";
/// The event the window hears a run's Studio cards on.
pub const EVENT: &str = "subrosa://code-studio";
/// How long a quote waits for its generate.
const QUOTE_LIFE: Duration = Duration::from_secs(30 * 60);
/// How long a card waits for the person (the MCP server's call waits a
/// little longer: `subrosa_code_mcp.py`, `STUDIO_TIMEOUT_S`).
pub const ANSWER_WAIT: Duration = Duration::from_secs(8 * 60);
/// The most quotes kept at once; the oldest goes first.
const MAX_QUOTES: usize = 32;
/// The longest description sent.
pub const MAX_PROMPT_CHARS: usize = 2000;
/// The largest picture an edit sends (the operator's limit is 5 MB).
pub const MAX_SOURCE_BYTES: u64 = 5_000_000;

fn lock<T>(mutex: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn random() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A request the agent made, priced, waiting for its generate.
#[derive(Clone, Debug)]
struct Quote {
    root: PathBuf,
    plan: preset::Plan,
    prompt: String,
    model: String,
    price_usd: f64,
    /// The operator's catalog says the model's pictures carry its
    /// watermark (its `standard` tier).
    watermarked: bool,
    /// The watermark was seen on a picture of this kind of model (a
    /// generator); for an edit it is read from the catalog alone.
    watermark_measured: bool,
    /// An edit's picture, relative to the folder.
    source: Option<String>,
    at: Instant,
}

static QUOTES: LazyLock<Mutex<HashMap<String, Quote>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The open step of a `studio_asset_generate` call, for the quote its
/// arguments name.
struct Window {
    run: Arc<RunTimeline>,
    call_id: String,
    spawn: Option<String>,
    lineage: Vec<String>,
}

static WINDOWS: LazyLock<Mutex<HashMap<String, Window>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A `studio_asset_generate` call of a followed session began, for quote
/// `id` (the plugin read it from the call's arguments).
pub fn open_window(
    id: &str,
    run: Arc<RunTimeline>,
    call_id: &str,
    spawn: Option<String>,
    lineage: Vec<String>,
) {
    let mut windows = lock(&WINDOWS);
    windows.retain(|_, window| !window.run.is_closed());
    windows.insert(
        id.to_string(),
        Window {
            run,
            call_id: call_id.to_string(),
            spawn,
            lineage,
        },
    );
}

/// A call ended: its window is gone. Only the spawn that opened it (or the
/// app, `None`) closes it.
pub fn close_window(call_id: &str, spawn: Option<&str>) {
    lock(&WINDOWS).retain(|_, window| {
        window.call_id != call_id || (spawn.is_some() && window.spawn.as_deref() != spawn)
    });
}

/// What the window shows of a request that waits for the person.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: String,
    pub session_id: String,
    /// `ios_app_icon` or `image`.
    pub asset: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub model: String,
    pub price_usd: f64,
    /// Where it goes, relative to the folder.
    pub path: String,
    pub files: Vec<String>,
    /// The agent's description: shown framed, as words the person did not
    /// write.
    pub prompt: String,
    pub source: Option<String>,
    /// The model's pictures carry the operator's watermark: said before
    /// the person pays.
    pub watermarked: bool,
    /// The watermark was measured on this kind of model; else it is
    /// deduced from the operator's catalog.
    pub watermark_measured: bool,
    /// The files that exist now where this writes: Generate replaces them.
    pub replaces: Vec<String>,
    /// The run's jail holds (never on Windows: "No sandbox").
    pub sandboxed: bool,
}

/// How a request the person said yes to ended, for the window (the card is
/// gone by then): said in the app's words, never the operator's.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeKind {
    /// The files are written.
    Made,
    /// The operator refused: nothing written, nothing charged.
    Refused,
    /// The request left and the operator may have charged.
    Unconfirmed,
    /// The files it would replace changed after the person's answer.
    Changed,
    /// Anything else that wrote nothing.
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub id: String,
    pub session_id: String,
    pub kind: OutcomeKind,
    pub model: String,
    pub path: String,
    pub count: usize,
    pub cost_usd: f64,
    /// The files that were replaced (or would have been).
    pub replaces: Vec<String>,
    #[serde(skip)]
    at: Instant,
}

/// What the window reads for a run: the cards that wait and the latest
/// outcomes.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub cards: Vec<Card>,
    pub outcomes: Vec<Outcome>,
}

const MAX_OUTCOMES: usize = 8;
const OUTCOME_LIFE: Duration = Duration::from_secs(30 * 60);

static OUTCOMES: LazyLock<Mutex<Vec<Outcome>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn record(outcome: Outcome) {
    let session = outcome.session_id.clone();
    {
        let mut all = lock(&OUTCOMES);
        all.retain(|o| o.at.elapsed() < OUTCOME_LIFE);
        all.push(outcome);
        while all.iter().filter(|o| o.session_id == session).count() > MAX_OUTCOMES {
            if let Some(at) = all.iter().position(|o| o.session_id == session) {
                all.remove(at);
            }
        }
    }
    notify(&session);
}

/// The outcomes of `session_id`'s run, oldest first.
#[must_use]
pub fn outcomes_for(session_id: &str) -> Vec<Outcome> {
    lock(&OUTCOMES)
        .iter()
        .filter(|o| o.session_id == session_id && o.at.elapsed() < OUTCOME_LIFE)
        .cloned()
        .collect()
}

/// What the window reads of `session_id`'s run.
#[must_use]
pub fn snapshot_for(session_id: &str) -> Snapshot {
    Snapshot {
        cards: cards_for(session_id),
        outcomes: outcomes_for(session_id),
    }
}

/// The person's answer to a card.
#[derive(Debug)]
pub enum Answer {
    Generate(PersonGesture),
    Decline,
}

struct Waiting {
    card: Card,
    reply: tokio::sync::oneshot::Sender<Answer>,
}

static CARDS: LazyLock<Mutex<HashMap<String, Waiting>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

type Notifier = Box<dyn Fn(&str, &Snapshot) + Send + Sync>;
static NOTIFIER: OnceLock<Notifier> = OnceLock::new();

/// Who hears that a session's cards changed (the window, installed by its
/// first read). Set once.
pub fn set_notifier(notifier: impl Fn(&str, &Snapshot) + Send + Sync + 'static) {
    let _ = NOTIFIER.set(Box::new(notifier));
}

/// The cards waiting in `session_id`'s run, oldest first.
#[must_use]
pub fn cards_for(session_id: &str) -> Vec<Card> {
    let mut cards: Vec<Card> = lock(&CARDS)
        .values()
        .filter(|w| w.card.session_id == session_id)
        .map(|w| w.card.clone())
        .collect();
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    cards
}

fn notify(session_id: &str) {
    if let Some(notifier) = NOTIFIER.get() {
        notifier(session_id, &snapshot_for(session_id));
    }
}

/// Hands the person's answer to the card `id`; `false` when no card waits
/// under that id (answered already, expired, or never shown).
pub fn answer(id: &str, answer: Answer) -> bool {
    let Some(waiting) = lock(&CARDS).remove(id) else {
        return false;
    };
    let session = waiting.card.session_id.clone();
    let sent = waiting.reply.send(answer).is_ok();
    notify(&session);
    sent
}

#[cfg(test)]
static SHORT_WAITS: LazyLock<Mutex<std::collections::HashSet<String>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

/// Tests only: the card of quote `id` waits a second, not minutes.
#[cfg(test)]
pub fn short_wait_for_tests(id: &str) {
    lock(&SHORT_WAITS).insert(id.to_string());
}

/// How long the card of quote `id` waits for the person.
fn answer_wait(id: &str) -> Duration {
    #[cfg(test)]
    if lock(&SHORT_WAITS).contains(id) {
        return Duration::from_secs(1);
    }
    let _ = id;
    ANSWER_WAIT
}

/// A refusal said to the agent (never to the person: the window reads the
/// cards, not these).
fn refused(code: &str, message: impl Into<String>) -> (u16, Value) {
    (400, json!({"error": message.into(), "code": code}))
}

/// `written` as the folder names it: plain components, `/`-separated,
/// never `.git` (in any case), never a credential or a secret file.
fn plain_inside(root: &Path, written: &str, what: &str) -> Result<String, (u16, Value)> {
    let bad = || {
        refused(
            "code_studio_path",
            format!("The {what} must be a plain path inside the working folder, outside .git."),
        )
    };
    let written = written.trim();
    if written.is_empty()
        || written.len() > 1024
        || written.contains('\\')
        || written.chars().any(char::is_control)
    {
        return Err(bad());
    }
    let relative = Path::new(written);
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(bad());
        };
        let name = name.to_str().ok_or_else(bad)?;
        if name.eq_ignore_ascii_case(".git") || name.len() > 255 {
            return Err(bad());
        }
        parts.push(name.to_string());
    }
    if parts.is_empty() {
        return Err(bad());
    }
    let joined = parts.join("/");
    // Said as a secret first, when it is one: the agent learns why.
    if is_secret(root, &joined) {
        return Err(refused(
            "code_studio_secret",
            format!("The {what} is a secret file: nothing of it goes to the Studio, and the Studio writes nothing there."),
        ));
    }
    if !crate::code::structure::walk::allowed(relative) {
        return Err(bad());
    }
    Ok(joined)
}

/// Whether `relative` is a secret file by either of the app's lists (the
/// names it never sends, and C3.5's rule with its index).
fn is_secret(root: &Path, relative: &str) -> bool {
    crate::path_confinement::is_secret_file(Path::new(relative))
        || crate::code::rules::secret_index::secret_named_by(
            root,
            Path::new(relative),
            &person_home(),
        )
}

fn person_home() -> PathBuf {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name).map_or_else(PathBuf::new, PathBuf::from)
}

/// The files of `files` that exist now in `root` (whatever they are, a link
/// included: written over, a link is replaced). Read through descriptors,
/// never followed. Each is said before the person pays, and the same list
/// is read again when they answer and when the files are written.
fn existing(root: &Path, files: &[String]) -> Vec<String> {
    let Ok(folder) = crate::code::confined::Root::open(root) else {
        return Vec::new();
    };
    files
        .iter()
        .filter(|name| {
            // A name that cannot be reached (a link on the way) is not
            // replaced: the write is refused there.
            matches!(folder.kind(name), Ok(kind) if kind != crate::code::confined::Kind::Missing)
        })
        .cloned()
        .collect()
}

/// " It replaces 2 existing files: a, b." for the agent (each name a plain
/// path the agent itself gave, inside the folder).
fn files_said(verb: &str, files: &[String]) -> String {
    match files {
        [] => String::new(),
        [one] => format!(" It {verb} 1 existing file: {one}."),
        many => format!(
            " It {verb} {} existing files: {}.",
            many.len(),
            many.join(", ")
        ),
    }
}

/// Whether a description holds what the masker hides or a key's shape.
fn holds_a_secret(prompt: &str) -> bool {
    crate::code::meeting::spec::holds_a_secret(prompt)
        || crate::code::meeting::spec::mask_said(prompt) != prompt
}

/// An edit's picture, read through the folder's descriptors: its bytes and
/// media type, or why not.
fn read_source(root: &Path, relative: &str) -> Result<(Vec<u8>, &'static str), (u16, Value)> {
    let unreadable = || {
        refused(
            "code_studio_source",
            "The picture to start from must be a PNG, JPEG or WebP file of at most 5 MB in the working folder (never through a link).",
        )
    };
    let folder = crate::code::structure::walk::Folder::open(root).map_err(|_| unreadable())?;
    let bytes = match folder.root().read_file(relative, MAX_SOURCE_BYTES) {
        Ok(crate::code::confined::Read::Bytes(bytes)) => bytes,
        _ => return Err(unreadable()),
    };
    let mime = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => return Err(unreadable()),
    };
    image::load_from_memory(&bytes).map_err(|_| unreadable())?;
    Ok((bytes, mime))
}

/// `work` on the blocking pool, with its own copy of `root`: the code
/// service answers every runtime from one thread, which nothing here may
/// hold on the disk or the CPU.
async fn blocking<T: Send + 'static>(
    root: &Path,
    work: impl FnOnce(&Path) -> Result<T, (u16, Value)> + Send + 'static,
) -> Result<T, (u16, Value)> {
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || work(&root))
        .await
        .unwrap_or_else(|_| Err((500, json!({"error": "the request did not finish"}))))
}

#[derive(Deserialize)]
struct QuoteBody {
    asset: String,
    prompt: String,
    model: String,
    path: String,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Deserialize)]
struct GenerateBody {
    id: String,
}

fn body<T: for<'de> Deserialize<'de>>(raw: &[u8]) -> Result<T, (u16, Value)> {
    serde_json::from_slice(raw)
        .map_err(|error| refused("code_studio_bad_request", format!("bad request: {error}")))
}

/// The `/structure/studio/*` routes for the folder `root` of the caller's
/// token; `None` for any other path.
pub async fn route(path: &str, raw: &[u8], root: &Path) -> Option<(u16, Value)> {
    Some(match path {
        "/structure/studio/quote" => match body::<QuoteBody>(raw) {
            Ok(request) => quote(root, request).await,
            Err(answer) => answer,
        },
        "/structure/studio/generate" => match body::<GenerateBody>(raw) {
            Ok(request) => generate(root, &request.id).await,
            Err(answer) => answer,
        },
        _ => return None,
    })
}

async fn quote(root: &Path, request: QuoteBody) -> (u16, Value) {
    let prompt = request.prompt.trim().to_string();
    if prompt.chars().count() < 3 || prompt.chars().count() > MAX_PROMPT_CHARS {
        return refused(
            "code_studio_prompt",
            format!("Describe the picture in 3 to {MAX_PROMPT_CHARS} characters."),
        );
    }
    if holds_a_secret(&prompt) {
        return refused(
            "code_studio_secret",
            "The description holds what looks like a key, a token or a password: it is not sent to the Studio. Describe the picture without it.",
        );
    }
    // The disk is read off the code service's one thread (the index of
    // secrets walks the folder, a picture is decoded): every other run's
    // step waits on that thread.
    let checked = blocking(root, move |root| {
        let dest = plain_inside(root, &request.path, "place to write")?;
        let plan = preset::plan(&request.asset, &dest, request.width, request.height)
            .map_err(|message| refused("code_studio_asset", message))?;
        let source = match request
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(written) => {
                let relative = plain_inside(root, written, "picture to start from")?;
                read_source(root, &relative)?;
                Some(relative)
            }
            None => None,
        };
        let replaces = existing(root, &plan.files);
        Ok((plan, source, request.model, replaces))
    })
    .await;
    let (plan, source, model, replaces) = match checked {
        Ok(checked) => checked,
        Err(answer) => return answer,
    };
    let kind = if source.is_some() {
        operator::EDIT_KIND
    } else {
        operator::GENERATE_KIND
    };
    let operator = match operator::current() {
        Ok(operator) => operator,
        Err(message) => return refused("code_studio_no_operator", message),
    };
    let table = match operator::table(&operator).await {
        Ok(table) => table,
        Err(message) => {
            return refused(
                "code_studio_no_price",
                format!("The price cannot be read now, so nothing is offered: {message}."),
            )
        }
    };
    let model = model.trim().to_string();
    let price_usd = match operator::price_of(&table, &model, kind) {
        Ok(price) => price,
        Err(message) => return refused("code_studio_model", message),
    };
    let watermarked = operator::tier(&operator, &model).await.as_deref() == Some("standard");
    // Seen on a picture from nothing (the gate's run); never on an edit.
    let watermark_measured = source.is_none();
    let id = format!("studio_{}", random());
    let files = plan.files.clone();
    {
        let mut quotes = lock(&QUOTES);
        quotes.retain(|_, q| q.at.elapsed() < QUOTE_LIFE);
        while quotes.len() >= MAX_QUOTES {
            let Some(oldest) = quotes
                .iter()
                .min_by_key(|(_, q)| q.at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            quotes.remove(&oldest);
        }
        quotes.insert(
            id.clone(),
            Quote {
                root: root.to_path_buf(),
                plan,
                prompt,
                model: model.clone(),
                price_usd,
                watermarked,
                watermark_measured,
                source,
                at: Instant::now(),
            },
        );
    }
    (
        200,
        json!({
            "id": id,
            "model": model,
            "price_usd": price_usd,
            "watermarked": watermarked,
            "watermark_measured": watermark_measured,
            "files": files,
            "replaces": replaces,
            "message": format!(
                "This costs about ${price_usd:.4} with {model}, counted in the run's budget. Nothing is spent yet: studio_asset_generate with this id shows the person this price, and the picture is made only if they choose Generate. Tell them what you are asking for.{}{}",
                match (watermarked, watermark_measured) {
                    (false, _) => "",
                    (true, true) => " This model's pictures carry the operator's watermark: for an icon or an image the app ships, quote a premium model instead.",
                    (true, false) => " The operator's catalog lists this edit model as standard, whose pictures from nothing carry its watermark (deduced from the catalog, not measured on an edit).",
                },
                files_said("replaces", &replaces)
            ),
        }),
    )
}

/// The guard of the run a lineage belongs to, with its session.
fn guard_of(lineage: &[String]) -> Option<(String, Arc<RunGuard>)> {
    lineage.iter().find_map(|session| {
        crate::code::guard::guard_for(session).map(|guard| (session.clone(), guard))
    })
}

/// Whether `price` still fits what the run may spend.
fn fits(guard: &RunGuard, price: f64) -> bool {
    match guard.budget_usd() {
        Some(budget) => guard.spent_usd() + price <= budget + 1e-9,
        None => true,
    }
}

fn over_budget(guard: &RunGuard, price: f64) -> (u16, Value) {
    refused(
        "code_studio_budget",
        format!(
            "This costs about ${price:.4}, more than the run has left (${:.4} spent of ${:.2}). Nothing was asked of the person. Tell them: they can raise the run's budget.",
            guard.spent_usd(),
            guard.budget_usd().unwrap_or(0.0)
        ),
    )
}

async fn generate(root: &Path, id: &str) -> (u16, Value) {
    let quote = {
        let quotes = lock(&QUOTES);
        match quotes.get(id) {
            Some(q) if q.root == root && q.at.elapsed() < QUOTE_LIFE => q.clone(),
            _ => {
                return refused(
                    "code_studio_unknown",
                    "No quote with that id waits in this folder (they last 30 minutes). Ask studio_asset_quote again.",
                )
            }
        }
    };
    let window = lock(&WINDOWS).remove(id).filter(|window| {
        window
            .run
            .folder()
            .canonicalize()
            .is_ok_and(|canonical| canonical == root)
    });
    let Some(window) = window else {
        return refused(
            "code_studio_not_followed",
            "The Studio is asked only in Code mode, inside the step of its studio_asset_generate call, where what it writes is recorded and reviewed.",
        );
    };
    let Some((session, guard)) = guard_of(&window.lineage) else {
        return refused(
            "code_studio_not_followed",
            "The Studio is asked only in a Code mode run of the app.",
        );
    };
    if guard.driver != Driver::App {
        return refused(
            "code_studio_no_window",
            "A run of the command line has no window for the person to answer, so the Studio is not asked.",
        );
    }
    if !fits(&guard, quote.price_usd) {
        return over_budget(&guard, quote.price_usd);
    }
    // What the person's Generate covers: the files that exist right now.
    let replaces = {
        let (folder, files) = (quote.root.clone(), quote.plan.files.clone());
        match blocking(&folder, move |root| Ok(existing(root, &files))).await {
            Ok(replaces) => replaces,
            Err(answer) => return answer,
        }
    };
    // The quote is used once, whatever the person answers (but for a list
    // that changed under their answer: it can be asked again).
    lock(&QUOTES).remove(id);
    let (reply, wait) = tokio::sync::oneshot::channel();
    let card = Card {
        id: id.to_string(),
        session_id: session.clone(),
        asset: quote.plan.asset.name().to_string(),
        width: match quote.plan.asset {
            preset::Asset::Image { width, .. } => Some(width),
            preset::Asset::IosAppIcon => None,
        },
        height: match quote.plan.asset {
            preset::Asset::Image { height, .. } => Some(height),
            preset::Asset::IosAppIcon => None,
        },
        model: quote.model.clone(),
        price_usd: quote.price_usd,
        path: quote.plan.dest.clone(),
        files: quote.plan.files.clone(),
        prompt: quote.prompt.clone(),
        source: quote.source.clone(),
        watermarked: quote.watermarked,
        watermark_measured: quote.watermark_measured,
        replaces: replaces.clone(),
        sandboxed: !cfg!(windows),
    };
    lock(&CARDS).insert(id.to_string(), Waiting { card, reply });
    notify(&session);
    let answered = tokio::time::timeout(answer_wait(id), wait).await;
    if lock(&CARDS).remove(id).is_some() {
        notify(&session);
    }
    let gesture = match answered {
        Ok(Ok(Answer::Generate(gesture))) => gesture,
        Ok(Ok(Answer::Decline)) => {
            return (
                200,
                json!({"generated": false, "message": "The person declined: nothing was asked of the Studio and nothing was spent. Do not ask again for this asset unless they say so."}),
            )
        }
        _ => {
            return (
                200,
                json!({"generated": false, "message": "The person did not answer in time: nothing was asked of the Studio and nothing was spent."}),
            )
        }
    };
    // The gesture covered the list the card showed. Before anything is sent
    // (so before anything is charged), it is read again.
    let now = {
        let (folder, files) = (quote.root.clone(), quote.plan.files.clone());
        match blocking(&folder, move |root| Ok(existing(root, &files))).await {
            Ok(now) => now,
            Err(answer) => return answer,
        }
    };
    if now != replaces {
        lock(&QUOTES).insert(
            id.to_string(),
            Quote {
                at: Instant::now(),
                ..quote.clone()
            },
        );
        record(Outcome {
            id: id.to_string(),
            session_id: session.clone(),
            kind: OutcomeKind::Changed,
            model: quote.model.clone(),
            path: quote.plan.dest.clone(),
            count: quote.plan.files.len(),
            cost_usd: 0.0,
            replaces: now,
            at: Instant::now(),
        });
        return (
            200,
            json!({
                "generated": false,
                "replaces_changed": true,
                "cost_usd": 0.0,
                "message": "The files this would replace changed after the person chose Generate: nothing was sent, nothing was spent and nothing was written. Their yes covered the list they saw. Call studio_asset_generate with the same id again: they will see the new list.",
            }),
        );
    }
    made(&gesture, &window, &guard, &quote, &session, &replaces).await
}

/// The picture asked for, on the person's gesture, and its files written.
async fn made(
    gesture: &PersonGesture,
    window: &Window,
    guard: &RunGuard,
    quote: &Quote,
    session: &str,
    replaces: &[String],
) -> (u16, Value) {
    let ended = |kind: OutcomeKind, cost: f64, count: usize| {
        record(Outcome {
            id: format!("{}_done", window.call_id),
            session_id: session.to_string(),
            kind,
            model: quote.model.clone(),
            path: quote.plan.dest.clone(),
            count,
            cost_usd: cost,
            replaces: replaces.to_vec(),
            at: Instant::now(),
        });
    };
    let source = match quote.source.clone() {
        // Read again, and judged again: what is sent is what is there now.
        Some(relative) => {
            let read = blocking(&quote.root, move |root| {
                if is_secret(root, &relative) {
                    return Err(refused(
                        "code_studio_secret",
                        "The picture to start from is a secret file: nothing of it goes to the Studio.",
                    ));
                }
                read_source(root, &relative)
            })
            .await;
            match read {
                Ok(read) => Some(read),
                Err(answer) => return answer,
            }
        }
        None => None,
    };
    let operator = match operator::current() {
        Ok(operator) => operator,
        Err(message) => return refused("code_studio_no_operator", message),
    };
    let ask = operator::Ask {
        model: quote.model.clone(),
        prompt: quote.prompt.clone(),
        source,
        quoted_usd: quote.price_usd,
    };
    // The quote is held of the budget in one step under the guard's lock,
    // before anything is sent: requests answered together never pass on
    // the same remainder (the code wiki's hold, lot C8.3). Nothing can
    // return between the hold and its settling.
    let Some(held) = guard.try_reserve_side(quote.price_usd, quote.price_usd) else {
        return over_budget(guard, quote.price_usd);
    };
    let answer = operator::make(gesture, &operator, &ask).await;
    // Settled at what it cost, whatever the picture became: the operator's
    // figure counted (above the quote too), then the hold given back; a
    // request it did not charge costs nothing.
    guard.settle_side(held, answer.cost_usd);
    let cost = json!(answer.cost_usd);
    let picture = match answer.picture {
        Ok(picture) => picture,
        Err(message) => {
            let kind = if answer.maybe_billed {
                OutcomeKind::Unconfirmed
            } else if answer.cost_usd == 0.0 {
                OutcomeKind::Refused
            } else {
                OutcomeKind::Failed
            };
            ended(kind, answer.cost_usd, 0);
            return (
                200,
                json!({"generated": false, "message": message, "cost_usd": cost, "maybe_billed": answer.maybe_billed}),
            );
        }
    };
    // Made and written off the service's thread; written only while the
    // call is open, in its step.
    let (plan, run, call_id, covered) = (
        quote.plan.clone(),
        window.run.clone(),
        window.call_id.clone(),
        replaces.to_vec(),
    );
    let done = tokio::task::spawn_blocking(move || {
        let files = preset::render(&plan, &picture)?;
        let names: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
        let written = run.while_call_open(&call_id, || -> Result<(), String> {
            // The person's yes covered a list of files to replace: another
            // one is theirs to say again.
            if existing(run.folder(), &names) != covered {
                return Err(CHANGED.to_string());
            }
            let root = run
                .store()
                .fenced_root()
                .map_err(|error| error.to_string())?;
            for (name, bytes) in &files {
                root.write_file(name, bytes, crate::code::confined::Mode::Keep)
                    .map_err(|refusal| format!("{name}: {refusal}"))?;
            }
            Ok(())
        });
        Ok::<_, String>((names, written))
    })
    .await;
    let (names, written) = match done {
        Ok(Ok(done)) => done,
        Ok(Err(message)) => {
            ended(OutcomeKind::Failed, answer.cost_usd, 0);
            return (
                200,
                json!({"generated": false, "message": format!("The files could not be made: {message}. Nothing was written."), "cost_usd": cost}),
            );
        }
        Err(_) => {
            ended(OutcomeKind::Failed, answer.cost_usd, 0);
            return (
                200,
                json!({"generated": false, "message": "The files could not be made. Nothing was written.", "cost_usd": cost}),
            );
        }
    };
    match written {
        Some(Ok(())) => {
            ended(OutcomeKind::Made, answer.cost_usd, names.len());
            (
                200,
                json!({
                    "generated": true,
                    "model": quote.model,
                    "cost_usd": cost,
                    "cost_estimated": answer.estimated,
                    "files": names,
                    "replaced": replaces,
                    "message": format!("The files are in the folder, as changes the person reviews like any other.{} Reference them where the app needs them; do not describe what the picture shows unless you open it.", files_said("replaced", replaces)),
                }),
            )
        }
        Some(Err(message)) if message == CHANGED => {
            ended(OutcomeKind::Changed, answer.cost_usd, 0);
            (
                200,
                json!({"generated": false, "replaces_changed": true, "message": "The files this would replace changed while the picture was being made: nothing was written. The picture was paid for (counted in the run's budget); the person must say yes again to the new list.", "cost_usd": cost}),
            )
        }
        Some(Err(message)) => {
            ended(OutcomeKind::Failed, answer.cost_usd, 0);
            (
                200,
                json!({"generated": false, "message": format!("The files could not all be written ({message}); what was written is in this step, to review or undo."), "cost_usd": cost}),
            )
        }
        None => {
            ended(OutcomeKind::Failed, answer.cost_usd, 0);
            (
                200,
                json!({"generated": false, "message": "The step of this call closed before the files could be written: nothing was written.", "cost_usd": cost}),
            )
        }
    }
}

/// The write's refusal when the list of files to replace is not the one the
/// person's yes covered.
const CHANGED: &str = "the files to replace changed";

#[cfg(test)]
mod tests;
