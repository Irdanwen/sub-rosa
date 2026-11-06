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
pub mod store;

#[cfg(test)]
mod gate_tests;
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
    /// The folder brings nothing to trust.
    Empty,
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

/// Where `root` (canonical) stands against the answers in `store`.
#[must_use]
pub fn status_with(root: &Path, store: Option<&Path>) -> Status {
    let inventory = inventory::read(root, &home_dir());
    let answer = store.and_then(|store| store::find(store, root));
    let state = if inventory.items.is_empty() {
        State::Empty
    } else if inventory.incomplete.is_some() {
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

/// The inventory of `root` (canonical), only when the person trusts the
/// folder as it is now, against the answers in `store`.
#[must_use]
pub fn granted_with(root: &Path, store: Option<&Path>) -> Option<Inventory> {
    let status = status_with(root, store);
    (status.state == State::Trusted).then_some(status.inventory)
}

/// [`granted_with`] against this process's answers. Every consumer of what
/// a folder brings asks this before it reads or runs any of it.
#[must_use]
pub fn granted(root: &Path) -> Option<Inventory> {
    granted_with(root, store_path().as_deref())
}

/// Keeps the person's `choice` for `root` (canonical), given for the card
/// that showed `fingerprint`: refused when the folder changed since (its
/// fingerprint is no longer the one shown), when it brings nothing, and,
/// for trust, when its inventory is incomplete.
pub fn decide_with(
    root: &Path,
    store: &Path,
    fingerprint: &str,
    choice: Choice,
) -> Result<Status, String> {
    let status = status_with(root, Some(store));
    if status.state == State::Empty {
        return Err("this folder brings nothing to trust".to_string());
    }
    if status.inventory.fingerprint != fingerprint {
        return Err("this folder changed since the card was shown".to_string());
    }
    if choice == Choice::Trusted && status.inventory.incomplete.is_some() {
        return Err("this folder brings more than Sub Rosa reads to check it".to_string());
    }
    store::record(store, root, fingerprint, choice)?;
    Ok(status_with(root, Some(store)))
}

/// What the Code mode block says of the folder's instruction files when the
/// person has not trusted the folder: they are shown to the agent by the
/// runtime anyway, marked not approved. `None` when the folder has none, or
/// is trusted.
#[must_use]
pub fn instructions_note(root: &Path, store: Option<&Path>) -> Option<String> {
    let status = status_with(root, store);
    // Fixed words only: a name read from the disk never reaches the prompt.
    let files = status.inventory.instruction_labels();
    if files.is_empty() || status.state == State::Trusted {
        return None;
    }
    Some(UNTRUSTED_MD.trim().replace("{files}", &files.join(", ")))
}

/// The note for instruction files the person has not approved.
const UNTRUSTED_MD: &str = include_str!("../prompts/untrusted.md");
