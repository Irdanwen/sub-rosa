//! Project trust (lot C3.2, ADR-0126 addendum "project trust"): opening a
//! folder in Code mode gives no right to what the folder brings until the
//! person trusts it.
//!
//! - [`inventory`] lists what the folder brings that can run something or
//!   steer the agent (instructions, the project's code rules, hooks,
//!   commands, agents, skills, plugins, MCP servers, imports out of the
//!   folder, git's hooks and the settings that make git run a program),
//!   read by the confined reader without running anything, and hashes it
//!   into a fingerprint.
//! - [`store`] keeps the person's answer (trusted, or read only) for the
//!   folder and that fingerprint, in the app's data folder, outside the
//!   jail, never in the folder.
//! - [`granted`] is the one question every consumer asks: the inventory,
//!   only when the person trusts the folder as it is now. A changed
//!   fingerprint is a new question. The code rules read the project's file
//!   through it (`code::rules::RuleSet::assemble`), from the very bytes it
//!   hashed; the Code mode block marks the instruction files "not approved"
//!   until it answers; the project's commands (`!`cmd``, lot C3.3), hooks
//!   (C3.4) and MCP servers must ask it before they run anything.
//!
//! Reading the folder's code stays possible whatever the answer.

pub mod commands;
pub mod inventory;
pub mod runtime;
pub mod scripts;
pub mod store;

#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod launchers_tests;
#[cfg(test)]
mod runs_tests;
#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod shell_tests;
#[cfg(test)]
mod sieve_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

pub use inventory::{Inventory, Item, Kind};
pub use store::Choice;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn file() -> std::sync::MutexGuard<'static, Option<PathBuf>> {
    FILE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The answers this process reads, set at each runtime spawn (as
/// `code::rules::use_home`): the app's data folder for the app, the CLI's
/// own folder for the code CLI, which never writes it.
pub fn use_home(hermes_home: &Path) {
    if let Some(dir) = hermes_home.parent() {
        *file() = Some(dir.join(store::FILE_NAME));
    }
}

/// The answers' file for this process, if a runtime was spawned.
#[must_use]
pub fn store_path() -> Option<PathBuf> {
    file().clone()
}

/// The answers' file the code rules read for a run in `root`: this
/// process's; in tests, the one a test set for that folder
/// ([`use_store_for_tests`]), so a test trusts its own folder without
/// touching the process's answers.
#[must_use]
pub fn store_for(root: Option<&Path>) -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(store) = root
        .and_then(|root| root.canonicalize().ok())
        .and_then(|root| test_store(&root))
    {
        return Some(store);
    }
    let _ = root;
    store_path()
}

/// The person's home folder, where `~` points.
fn home_dir() -> PathBuf {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Where a folder stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Never answered.
    Unknown,
    /// Trusted as it is now.
    Trusted,
    /// Kept read only as it is now.
    ReadOnly,
    /// Answered for content that has changed since: asked again.
    Changed,
    /// More than Sub Rosa reads to check it: read only, and trust is not
    /// offered.
    Incomplete,
}

/// A folder's inventory and where it stands.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub folder: String,
    pub state: State,
    pub inventory: Inventory,
    /// When the standing answer was given.
    pub answered_at: Option<String>,
}

/// Where `root` (canonical) stands against the answers in `store`. A folder
/// that brings nothing is still answered for: trust also lets its code
/// (builds, tests, scripts) run under the jail without asking (second
/// pass, the jailed rules).
#[must_use]
pub fn status_with(root: &Path, store: Option<&Path>) -> Status {
    let inventory = inventory::read(root, &home_dir());
    let answer = store.and_then(|store| answer_for(root, store));
    let state = if inventory.incomplete.is_some() {
        State::Incomplete
    } else {
        match &answer {
            Some(record) if record.fingerprint == inventory.fingerprint => match record.choice {
                Choice::Trusted => State::Trusted,
                Choice::ReadOnly => State::ReadOnly,
            },
            Some(_) => State::Changed,
            None => State::Unknown,
        }
    };
    Status {
        folder: root.to_string_lossy().into_owned(),
        state,
        answered_at: answer.map(|record| record.at),
        inventory,
    }
}

/// The app's answers beside the CLI's (lot C8.7, second pass): the CLI's
/// file is `<data>/code-cli/code-project-trust.json`, the app's
/// `<data>/code-project-trust.json`. Both are outside every jail (the data
/// folder is closed to it, reads and writes, ADR-0140): the CLI reads the
/// person's answer wherever they gave it. `None` for any other file (the
/// app's own, a test's): it is read alone.
#[must_use]
pub fn app_store_beside(store: &Path) -> Option<PathBuf> {
    let dir = store.parent()?;
    if store.file_name()? != std::ffi::OsStr::new(store::FILE_NAME)
        || dir.file_name()? != std::ffi::OsStr::new(crate::hermes_bridge::headless::CODE_CLI_DIR)
    {
        return None;
    }
    Some(dir.parent()?.join(store::FILE_NAME))
}

/// How far ahead of this machine's clock an answer's date may be (a clock
/// a little off). Further, the date is not read (lot C8.7, third pass).
pub const FUTURE_TOLERANCE: chrono::Duration = chrono::Duration::minutes(5);

/// The person's answer for `root` in `store` and, for the CLI's, in the
/// app's beside it: the latest given wins; a tie, or a date that cannot be
/// read (or lies further ahead than [`FUTURE_TOLERANCE`]), keeps the one that
/// does not trust. A lone answer whose date cannot be read keeps the folder
/// read only. The answer still holds only for the fingerprint it was given
/// for.
fn answer_for(root: &Path, store: &Path) -> Option<store::Record> {
    let own = store::find(store, root);
    let app = app_store_beside(store).and_then(|app| store::find(&app, root));
    let now = chrono::Utc::now();
    match (own, app) {
        (Some(own), Some(app)) => Some(latest(own, app, now)),
        (Some(lone), None) | (None, Some(lone)) => Some(lone_answer(lone, now)),
        (None, None) => None,
    }
}

/// When an answer was given, when that can be read and is not ahead of
/// `now` by more than [`FUTURE_TOLERANCE`].
fn given_at(
    record: &store::Record,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(&record.at)
        .ok()
        .filter(|at| *at <= now + FUTURE_TOLERANCE)
}

fn lone_answer(record: store::Record, now: chrono::DateTime<chrono::Utc>) -> store::Record {
    if given_at(&record, now).is_some() {
        return record;
    }
    store::Record {
        choice: Choice::ReadOnly,
        ..record
    }
}

fn latest(a: store::Record, b: store::Record, now: chrono::DateTime<chrono::Utc>) -> store::Record {
    match (given_at(&a, now), given_at(&b, now)) {
        (Some(x), Some(y)) if x > y => a,
        (Some(x), Some(y)) if y > x => b,
        // A tie, or a date that cannot be read: the one that keeps the
        // folder read only.
        _ if a.choice == Choice::ReadOnly => a,
        _ if b.choice == Choice::ReadOnly => b,
        // Both trust: the one whose date reads, else either.
        (Some(_), None) => a,
        _ => b,
    }
}

/// Whether the person's standing answer for `root` (canonical) in `store`
/// trusted the folder, whatever it has become since: a folder trusted once
/// and changed since is one whose rules no longer count, which the code
/// wiki says (lot C8.3, fifth pass, B19).
#[must_use]
pub fn trusted_once(root: &Path, store: Option<&Path>) -> bool {
    store
        .and_then(|store| answer_for(root, store))
        .is_some_and(|record| record.choice == Choice::Trusted)
}

/// The inventory of `root` (canonical), only when the person trusts the
/// folder as it is now, against the answers in `store`. It carries the
/// bytes it hashed (`Inventory::bytes`, `Inventory::rules_bytes`): a
/// consumer reads those, never the disk again.
#[must_use]
pub fn granted_with(root: &Path, store: Option<&Path>) -> Option<Inventory> {
    let status = status_with(root, store);
    (status.state == State::Trusted).then_some(status.inventory)
}

/// [`granted_with`] against this process's answers. Every consumer of what
/// a folder brings asks this before it reads or runs any of it.
#[must_use]
pub fn granted(root: &Path) -> Option<Inventory> {
    #[cfg(test)]
    if let Some(store) = test_store(root) {
        return granted_with(root, Some(&store));
    }
    granted_with(root, store_path().as_deref())
}

/// The files at the top of a project that a tool of the person's runs on
/// its own, outside the jail: direnv's `.envrc`, at any depth, when the
/// person enters its folder (merge of P2 and C3.2). A closed, exact list,
/// compared as the volume compares names.
pub const RUNS_FILES: &[&str] = &[".envrc"];

/// The folders at the top of a project that hold git hooks by convention
/// (husky, a shared `.githooks`), which the person's git runs once a
/// `core.hooksPath` names them: taken as running code even before one
/// does. A closed, exact list; the folders a configuration names come from
/// the inventory ([`inventory::GitFacts::hook_folders`]).
pub const RUNS_FOLDERS: &[&str] = &[".husky", ".githooks"];

/// What git does in `root` as far as the inventory tells (its hook
/// folders, its settings that run a program); where git's hooks are is
/// unknown when the folder cannot be read.
#[must_use]
pub fn git_facts(root: &Path) -> inventory::GitFacts {
    match root.canonicalize() {
        Ok(root) => inventory::read(&root, &home_dir()).git,
        Err(_) => inventory::GitFacts {
            hooks_unknown: true,
            ..inventory::GitFacts::default()
        },
    }
}

/// Whether a change at `rel` (relative to the project, `/`-separated) is
/// code that runs on the person's side, outside the jail, without being a
/// program they start: a [`RUNS_FILES`] name at any depth, anything in a
/// git folder (`.git` at any depth: its configuration, its hooks), in a
/// [`RUNS_FOLDERS`] folder at the top, or in a folder a `core.hooksPath`
/// names. Fails closed: when where git's hooks are is unknown, every
/// change runs.
#[must_use]
pub fn runs_outside(rel: &str, git: &inventory::GitFacts) -> bool {
    if git.hooks_unknown {
        return true;
    }
    let fold = crate::path_confinement::fold_name;
    let parts: Vec<String> = rel
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .map(fold)
        .collect();
    let Some(last) = parts.last() else {
        return false;
    };
    if RUNS_FILES.iter().any(|name| *last == fold(name)) {
        return true;
    }
    if parts.iter().any(|part| *part == fold(".git")) {
        return true;
    }
    if RUNS_FOLDERS
        .iter()
        .any(|folder| parts.len() > 1 && parts[0] == fold(folder))
    {
        return true;
    }
    git.hook_folders.iter().any(|folder| {
        let folder: Vec<String> = folder
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(fold)
            .collect();
        !folder.is_empty() && parts.len() > folder.len() && parts[..folder.len()] == folder[..]
    })
}

/// The answers' file of a test's own folder: tests run side by side, and
/// this process's file is one for all of them.
#[cfg(test)]
static TEST_STORES: std::sync::LazyLock<Mutex<std::collections::HashMap<PathBuf, PathBuf>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Answers about `root` come from `store` in this process (tests).
#[cfg(test)]
pub(crate) fn use_store_for_tests(root: &Path, store: &Path) {
    TEST_STORES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(root.to_path_buf(), store.to_path_buf());
}

#[cfg(test)]
fn test_store(root: &Path) -> Option<PathBuf> {
    TEST_STORES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(root)
        .cloned()
}

/// Keeps the person's `choice` for `root` (canonical), given for the card
/// that showed `fingerprint`: refused when the folder changed since (its
/// fingerprint is no longer the one shown) and, for trust, when its
/// inventory is incomplete.
pub fn decide_with(
    root: &Path,
    store: &Path,
    fingerprint: &str,
    choice: Choice,
) -> Result<Status, String> {
    let status = status_with(root, Some(store));
    if status.inventory.fingerprint != fingerprint {
        return Err("this folder changed since the card was shown".to_string());
    }
    if choice == Choice::Trusted && status.inventory.incomplete.is_some() {
        return Err("this folder brings more than Sub Rosa reads to check it".to_string());
    }
    store::record(store, root, fingerprint, choice)?;
    Ok(status_with(root, Some(store)))
}

/// The fingerprint each session saw first, in this process: what the
/// runtime froze in its prompt at the session's start.
static SESSIONS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// What the Code mode block says of the folder's instruction files while
/// the person has not trusted the folder: the runtime shows them to the
/// agent anyway (at the top, above it up to the git root, and in its
/// subfolders as the agent reads them), marked not approved. Added in every
/// folder not trusted, with or without files at its top. For a `session`,
/// trust counts only if it covers what the session started with: the
/// runtime froze the files of that moment in the session's prompt. `None`
/// only when it does.
#[must_use]
pub fn instructions_note(
    root: &Path,
    store: Option<&Path>,
    session: Option<&str>,
) -> Option<String> {
    let status = status_with(root, store);
    let first = session.filter(|id| !id.is_empty()).map(|id| {
        let mut seen = SESSIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.entry(id.to_string())
            .or_insert_with(|| status.inventory.fingerprint.clone())
            .clone()
    });
    let covered = status.state == State::Trusted
        && first
            .as_deref()
            .is_none_or(|first| first == status.inventory.fingerprint);
    if covered {
        return None;
    }
    // Fixed words only: a name read from the disk never reaches the prompt.
    let files = status.inventory.instruction_labels();
    let mut note = note_for(&files);
    if status.state == State::Trusted {
        note.push_str(STARTED_BEFORE);
    }
    Some(note)
}

/// The folder an answer may be kept for: `received` only when it is the
/// project of the chat the person answers from (`project`, the app's record
/// of that chat's Code mode), compared as the disk resolves both (links,
/// `..`). A parent, the home, another project or no project at all is
/// refused (lot C3.2, fifth pass: the folder never comes from a card).
pub fn session_root(
    received: &Path,
    project: Option<&Path>,
) -> Result<PathBuf, crate::domain::types::AppError> {
    let refused = || {
        crate::domain::types::AppError::new(
            "code_project_trust_refused",
            "Only the folder this chat works on can be trusted from it.",
        )
    };
    let received = received.canonicalize().map_err(|_| refused())?;
    let project = project
        .and_then(|project| project.canonicalize().ok())
        .ok_or_else(refused)?;
    if received == project {
        Ok(received)
    } else {
        Err(refused())
    }
}

/// The note, for the fixed `labels` of the files found.
#[must_use]
pub fn note_for(labels: &[String]) -> String {
    let files = if labels.is_empty() {
        "none at its top".to_string()
    } else {
        labels.join(", ")
    };
    UNTRUSTED_MD.trim().replace("{files}", &files)
}

/// The note when it cannot be told whether the folder is trusted: added
/// anyway (a note too many costs nothing; one missing disarms the only
/// written protection).
#[must_use]
pub fn fallback_note() -> String {
    note_for(&[])
}

/// What the note adds when the folder was trusted after the session began.
const STARTED_BEFORE: &str = " This chat started before the user trusted the folder as it is now: the instruction files in your context are from that moment. The user can start a new chat to work with the approved ones.";

/// The note for instruction files the person has not approved.
const UNTRUSTED_MD: &str = include_str!("../prompts/untrusted.md");
