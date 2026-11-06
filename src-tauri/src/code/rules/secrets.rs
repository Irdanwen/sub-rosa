//! Secret files (lot C3.5, ADR-0126 addendum of 2026-11-06): what the agent
//! of a code run may not read without asking, and may not read at all
//! unless the model that reads it runs in a TEE.
//!
//! - **Which files.** The one list, `path_confinement::SECRET_FILE_PATTERNS`
//!   and its credential folders (`.ssh`, `.aws`...), compared without case;
//!   the templates of an environment file (`.env.example`, `.env.sample`,
//!   `.env.template`) apart. Recognized by name: as the command writes it
//!   and as the disk resolves it (a link named `.env`, or a link to one).
//! - **Which reads.** A path a command reads (its role in the engine's one
//!   reading), a path whose use no line of roles describes (`base64 .env`,
//!   `tar cf x .env`, a project's program), an input redirection, the file
//!   tools that return content (`read_file`, `patch`'s diff, a content
//!   search), the files a recursive reader goes through (`grep -r`, `rg`,
//!   `git grep`, `tar c`, `zip -r`, `find -exec`...), a glob that names one,
//!   and a file named in quotes in code written in the call itself
//!   (`python -c "open('.env')"`, `execute_code`). A command that only
//!   names a file (`ls`, `stat`, `rm`, `mv`) does not read it.
//! - **The rules.** No rule means ask, and "always" is not offered; only a
//!   rule that names the tool `secret_file` answers it (never `*`); a
//!   project's rule never allows it, even once the project is trusted. The
//!   person's `allow secret_file ".env.test"` does.
//! - **The model.** Whatever the rules say, the content goes only to a
//!   model the catalog lists with TEE attestation, on Carpe Diem's V1
//!   endpoint: otherwise the read is refused, and the agent is told how
//!   to change model ([`refusal`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::schema::{self, Reading, Role};
use super::shell::Word;
use super::{glob, Action, Rule, RuleSet, Source};

/// The tool a rule about a secret file names.
pub const TOOL: &str = "secret_file";

/// The catalog's capability for a model served in a TEE with attestation
/// (Carpe Diem's `capabilities.supportsTeeAttestation`, passed through by
/// the backend as a capability name). `src/lib/model-privacy.ts` reads the
/// same name (`TEE_ATTESTATION_CAPABILITY`), held equal by a test.
pub const TEE_ATTESTATION_CAPABILITY: &str = "supportsTeeAttestation";

/// The most entries a recursive read is walked through before Sub Rosa
/// says it cannot tell.
pub const MAX_TREE_ENTRIES: usize = 20_000;

/// The most secret files one call names.
const MAX_NAMED: usize = 8;

/// The commands that name a file without returning its content, even when
/// the engine reads their operand as read.
const NAMES_ONLY: &[&str] = &[
    "ls",
    "tree",
    "stat",
    "file",
    "du",
    "df",
    "realpath",
    "readlink",
    "cd",
    "pushd",
    "test",
    "[",
    "find",
    "fd",
    "git ls-files",
    "git check-ignore",
    "git status",
    "git add",
];

/// The interpreters whose code an option gives (`python -c`, `node -e`).
const INTERPRETERS: &[&str] = &["python", "python3", "node"];

/// The last rule about the secret file `subject`: a rule that names the
/// tool `secret_file` (never `*`), a project's allow set aside.
#[must_use]
pub fn rule<'a>(set: &'a RuleSet, subject: &str, sandboxed: bool) -> Option<&'a Rule> {
    set.rules.iter().rev().find(|rule| {
        rule.tool == TOOL
            && !(rule.source == Source::Project && rule.action == Action::Allow)
            && (!rule.sandboxed || sandboxed)
            && glob::matches(&rule.pattern, subject)
    })
}

/// The file `real` as the rules and the card name it: relative to the
/// project inside it, else from the home folder (`~/...`) or absolute.
#[must_use]
pub fn subject(real: &Path, root: Option<&Path>, home: &Path) -> String {
    match root.and_then(|root| real.strip_prefix(root).ok()) {
        Some(relative) if !relative.as_os_str().is_empty() => {
            relative.to_string_lossy().into_owned()
        }
        _ => super::paths::shown(real, home)
            .to_string_lossy()
            .into_owned(),
    }
}

/// Whether the file at `real` (resolved), written `written` by the call,
/// is a secret: its resolved path (from the project when inside it), or
/// the name it was written with.
#[must_use]
pub fn is_secret(written: Option<&Path>, real: &Path, root: Option<&Path>) -> bool {
    let judged = root
        .and_then(|root| real.strip_prefix(root).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(real);
    crate::path_confinement::is_secret_to_read(judged)
        || written
            .and_then(Path::file_name)
            .is_some_and(|name| crate::path_confinement::is_secret_to_read(Path::new(name)))
}

/// What a walk of a folder found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tree {
    /// No secret file under it.
    Clean,
    /// The secret files under it (at most [`MAX_NAMED`]), as named.
    Holds(Vec<String>),
    /// More entries than [`MAX_TREE_ENTRIES`] before an answer.
    TooLarge,
}

/// Walks `dir` for secret files, links followed (a recursive reader may
/// follow them), each real folder once.
#[must_use]
pub fn scan(dir: &Path, root: Option<&Path>, home: &Path) -> Tree {
    let mut found = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut entries = 0usize;
    while let Some(folder) = stack.pop() {
        let Ok(real) = folder.canonicalize() else {
            continue;
        };
        if !seen.insert(real.clone()) {
            continue;
        }
        let Ok(listing) = std::fs::read_dir(&real) else {
            continue;
        };
        for entry in listing.flatten() {
            entries += 1;
            if entries > MAX_TREE_ENTRIES {
                return if found.is_empty() {
                    Tree::TooLarge
                } else {
                    Tree::Holds(found)
                };
            }
            let path = entry.path();
            let is_dir = std::fs::metadata(&path).is_ok_and(|meta| meta.is_dir());
            let resolved = super::paths::real(&path);
            if !is_dir && is_secret(Some(&path), &resolved, root) {
                let named = subject(&resolved, root, home);
                if !found.contains(&named) {
                    found.push(named);
                }
                if found.len() >= MAX_NAMED {
                    return Tree::Holds(found);
                }
            } else if is_dir {
                stack.push(path);
            }
        }
    }
    if found.is_empty() {
        Tree::Clean
    } else {
        Tree::Holds(found)
    }
}

/// The command words a schema names (`git grep`), or the program's name.
fn command_of(words: &[Word]) -> String {
    match schema::schema_for(words) {
        Some((schema, _)) => schema.command.to_string(),
        None => words
            .first()
            .and_then(Word::lit)
            .map(|name| name.rsplit('/').next().unwrap_or(name).to_string())
            .unwrap_or_default(),
    }
}

/// Whether the command only names its operands (`ls`, `stat`).
#[must_use]
pub fn names_only(words: &[Word]) -> bool {
    NAMES_ONLY.contains(&command_of(words).as_str())
}

/// Whether a path in this role may have its content read by the command:
/// a read, or any role no line describes (a command no schema reads, a
/// project's program, the words of a program run by another).
#[must_use]
pub fn may_read(words: &[Word], reading: &Reading, role: Role) -> bool {
    match role {
        Role::Read => !names_only(words),
        Role::Write | Role::Entry => {
            let program_path = words
                .first()
                .and_then(Word::lit)
                .is_some_and(|name| name.starts_with("./") || name.starts_with("../"));
            let program_mode = matches!(
                schema::schema_for(words),
                Some((schema, _)) if schema.mode == schema::Mode::Program
            );
            !reading.described || program_path || program_mode
        }
        Role::Pattern | Role::Text | Role::Value => false,
    }
}

/// A command that reads the content of every file under the folders it
/// names: `Some(true)` when it reads its folder without naming one
/// (`grep -r x`, `rg x`), `Some(false)` when it reads the folders it
/// names, `None` when it reads no folder's files.
#[must_use]
pub fn recursive(words: &[Word], reading: &Reading) -> Option<bool> {
    let option = |names: &[&str]| reading.options.iter().any(|o| names.contains(&o.as_str()));
    let lits: Vec<&str> = words.iter().skip(1).filter_map(Word::lit).collect();
    let reads_files = reading
        .args
        .iter()
        .any(|arg| arg.role == Role::Read && arg.text.is_none());
    match command_of(words).as_str() {
        "grep" | "egrep" | "fgrep" => {
            let by_value = reading.values.iter().any(|(option, value)| {
                matches!(option.as_str(), "-d" | "--directories")
                    && value.as_deref() == Some("recurse")
            });
            (option(&["-r", "-R", "--recursive", "--dereference-recursive"]) || by_value)
                .then_some(!reads_files)
        }
        "rg" if !option(&["--files", "--type-list"]) => Some(!reads_files),
        "rg" => None,
        "ag" | "ack" | "git grep" => Some(!reads_files),
        "diff" => option(&["-r", "--recursive"]).then_some(false),
        // GNU find starts from its folder when it names none.
        "find" if lits.iter().any(|w| {
            matches!(*w, "-exec" | "-execdir" | "-ok" | "-okdir")
        }) =>
        {
            Some(!reads_files)
        }
        "fd" if lits
            .iter()
            .any(|w| matches!(*w, "-x" | "-X" | "--exec" | "--exec-batch")) =>
        {
            Some(true)
        }
        // An archive made of what it names: `tar c`, `zip -r`, `7z a`.
        "tar" | "bsdtar" | "gtar" => lits
            .iter()
            .enumerate()
            .any(|(at, word)| {
                let cluster = |letters: &str| {
                    !letters.is_empty()
                        && letters.chars().all(|c| c.is_ascii_alphabetic())
                        && letters.contains('c')
                };
                *word == "--create"
                    || word.strip_prefix('-').is_some_and(|rest| !rest.starts_with('-') && cluster(rest))
                    // The old form: the first word, its letters without a dash (`czf`).
                    || (at == 0 && cluster(word))
            })
            .then_some(false),
        "zip" => lits
            .iter()
            .any(|word| {
                *word == "--recurse-paths"
                    || word
                        .strip_prefix('-')
                        .is_some_and(|rest| !rest.starts_with('-') && rest.contains(['r', 'R']))
            })
            .then_some(false),
        "7z" | "7za" | "7zz" => (lits.first() == Some(&"a")).then_some(false),
        _ => None,
    }
}

/// The secret files code written in a call names in quotes (`open('.env')`,
/// `Path.home() / ".ssh"`): each quoted string, and each of its words, read
/// as a path. A program that reads a secret without naming it
/// (`load_dotenv()`) is not seen.
#[must_use]
pub fn quoted(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let quote = chars[at];
        if matches!(quote, '\'' | '"' | '`') {
            if let Some(end) = chars[at + 1..].iter().position(|c| *c == quote) {
                let inner: String = chars[at + 1..at + 1 + end].iter().collect();
                for piece in std::iter::once(inner.as_str()).chain(inner.split_whitespace()) {
                    let piece = piece.trim();
                    if !piece.is_empty()
                        && piece.len() <= 512
                        && crate::path_confinement::is_secret_to_read(Path::new(piece))
                        && !found.iter().any(|f: &String| f == piece)
                    {
                        found.push(piece.to_string());
                    }
                }
                at += end + 2;
                continue;
            }
        }
        at += 1;
    }
    found.truncate(MAX_NAMED);
    found
}

/// The words that may hold code written in the line: every literal word of
/// an interpreter (`python -c CODE`, `node -e CODE`) or of a command no
/// schema reads (`ruby -e`, `perl -e`).
#[must_use]
pub fn code_words(words: &[Word], reading: &Reading) -> Vec<String> {
    if !reading.described || INTERPRETERS.contains(&command_of(words).as_str()) {
        return words
            .iter()
            .skip(1)
            .filter_map(Word::lit)
            .map(str::to_string)
            .collect();
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// The model that would read the content
// ---------------------------------------------------------------------------

/// Whether the model that would read a secret runs in a TEE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tee {
    /// Listed with TEE attestation, on the V1 endpoint.
    Confirmed,
    /// The catalog lists it without TEE attestation, or not at all.
    NotListed,
    /// The Router endpoint, which may serve a request outside Carpe
    /// Diem's confidential network.
    Router,
    /// The model or the catalog could not be read.
    Unknown,
}

/// What is known of the model that would read a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFacts {
    /// The model as the run names it, its reasoning alias taken off; empty
    /// when the runtime did not say.
    pub model: String,
    /// The catalog's name for it.
    pub name: Option<String>,
    pub tee: Tee,
    /// The models the catalog lists with TEE attestation that call tools
    /// (an agent cannot work without), as `name (id)`.
    pub tee_models: Vec<String>,
}

impl ModelFacts {
    /// Nothing known: no secret goes.
    #[must_use]
    pub fn unknown(model: &str) -> Self {
        Self {
            model: bare_model(model).to_string(),
            name: None,
            tee: Tee::Unknown,
            tee_models: Vec::new(),
        }
    }
}

/// A model id without the reasoning alias the app adds
/// (`kimi-k2-7-code@reasoning-effort=high`).
#[must_use]
pub fn bare_model(model: &str) -> &str {
    let model = model.trim();
    model.split_once('@').map_or(model, |(bare, _)| bare)
}

/// Whether a catalog entry runs in a TEE: listed with TEE attestation, or
/// with the end-to-end encrypted privacy (`model-privacy.ts`' `e2ee`).
#[must_use]
pub fn listed_in_tee(privacy: Option<&str>, capabilities: &[String]) -> bool {
    privacy.is_some_and(|privacy| privacy.trim().eq_ignore_ascii_case("e2ee"))
        || capabilities
            .iter()
            .any(|capability| capability.eq_ignore_ascii_case(TEE_ATTESTATION_CAPABILITY))
}

/// Whether a backend's base URL is Carpe Diem's Router endpoint.
#[must_use]
pub fn is_router(base_url: &str) -> bool {
    base_url.trim().trim_end_matches('/').ends_with("/router")
}

/// The facts about `model` from a text catalog read on the endpoint
/// `base_url` (`None`: no backend in this process).
#[must_use]
pub fn judge_catalog(
    model: &str,
    base_url: Option<&str>,
    catalog: Option<&[crate::june_api::ModelDto]>,
) -> ModelFacts {
    let mut facts = ModelFacts::unknown(model);
    let Some(catalog) = catalog else {
        return facts;
    };
    facts.tee_models = catalog
        .iter()
        .filter(|entry| listed_in_tee(entry.privacy.as_deref(), &entry.capabilities))
        .filter(|entry| {
            entry
                .capabilities
                .iter()
                .any(|c| c.eq_ignore_ascii_case("supportsFunctionCalling"))
        })
        .map(|entry| format!("{} ({})", entry.name, entry.id))
        .take(12)
        .collect();
    let Some(base_url) = base_url else {
        return facts;
    };
    if facts.model.is_empty() {
        return facts;
    }
    let entry = catalog.iter().find(|entry| entry.id == facts.model);
    facts.name = entry.map(|entry| entry.name.clone());
    facts.tee = if is_router(base_url) {
        Tee::Router
    } else if entry
        .is_some_and(|entry| listed_in_tee(entry.privacy.as_deref(), &entry.capabilities))
    {
        Tee::Confirmed
    } else {
        Tee::NotListed
    };
    facts
}

/// The base URL the backend of this process was started on (its inference
/// endpoint); `None` before any.
static BACKEND_BASE: Mutex<Option<String>> = Mutex::new(None);

/// Notes the base URL a backend is started on.
pub fn use_backend_base(base_url: &str) {
    *BACKEND_BASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(base_url.to_string());
}

fn backend_base() -> Option<String> {
    BACKEND_BASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The text catalog, read through this process's backend, kept a while.
static CATALOG: tokio::sync::Mutex<Option<(Instant, Vec<crate::june_api::ModelDto>)>> =
    tokio::sync::Mutex::const_new(None);
const CATALOG_MAX_AGE: Duration = Duration::from_secs(300);
/// Under the plugin's two seconds for a whole decision.
const CATALOG_TIMEOUT: Duration = Duration::from_millis(1200);

/// The facts about `model`, from the catalog this process's backend
/// serves. Without a backend, or when the catalog does not answer in
/// time, nothing is known and no secret goes.
pub async fn model_facts(model: &str) -> ModelFacts {
    let Some(base) = backend_base() else {
        return ModelFacts::unknown(model);
    };
    let mut slot = CATALOG.lock().await;
    let fresh = slot
        .as_ref()
        .filter(|(at, _)| at.elapsed() <= CATALOG_MAX_AGE)
        .map(|(_, catalog)| catalog.clone());
    let catalog = match fresh {
        Some(catalog) => Some(catalog),
        None => match tokio::time::timeout(CATALOG_TIMEOUT, crate::june_api::list_models("text"))
            .await
        {
            Ok(Ok(catalog)) => {
                *slot = Some((Instant::now(), catalog.clone()));
                Some(catalog)
            }
            _ => None,
        },
    };
    drop(slot);
    judge_catalog(model, Some(&base), catalog.as_deref())
}

/// What the agent is told when a secret would go to a model that is not
/// confirmed to run in a TEE: why, and how the person can change model.
#[must_use]
pub fn refusal(facts: &ModelFacts, secrets: &[String]) -> String {
    let files = secrets
        .iter()
        .take(3)
        .map(|file| format!("`{file}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let model = match (&facts.name, facts.model.is_empty()) {
        (Some(name), _) => format!("{name} ({})", facts.model),
        (None, false) => facts.model.clone(),
        (None, true) => "the model of this run".to_string(),
    };
    let why = match facts.tee {
        Tee::Router => format!(
            "this run uses Carpe Diem's Router endpoint, which may serve {model} outside Carpe Diem's confidential network"
        ),
        Tee::NotListed => format!(
            "Carpe Diem's catalog does not list {model} as running in a TEE with attestation"
        ),
        Tee::Unknown | Tee::Confirmed => format!(
            "Sub Rosa could not confirm that {model} runs in a TEE with attestation"
        ),
    };
    let models = if facts.tee_models.is_empty() {
        "a model the catalog lists with TEE attestation".to_string()
    } else {
        format!(
            "a model the catalog lists with TEE attestation, such as {}",
            facts.tee_models.join(", ")
        )
    };
    let endpoint = if facts.tee == Tee::Router {
        "choose the V1 endpoint in Settings, Carpe Diem, and "
    } else {
        ""
    };
    format!(
        "Sub Rosa refuses to read {files}: it may hold secrets, and its content would go to the model, but {why}. Do not read it another way. Tell the person that to let a code run read this file, they can {endpoint}pick {models}, then ask again."
    )
}
