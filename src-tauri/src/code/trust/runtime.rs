//! The runtime's start in a working folder, by the folder's trust (lot C3.2,
//! second pass, ADR-0126 addendum).
//!
//! The runtime runs things by itself as a session starts on the folder,
//! before any card, rule or answer. Read in the pinned source (Hermes 0.19,
//! `3ef6bbd2`):
//!
//! - `agent/coding_context.py` (`build_coding_workspace_block`, from
//!   `agent/system_prompt.py`): `git status --porcelain=2 --branch`,
//!   `git rev-parse` and `git log` in the working folder, at every session's
//!   start, outside the tools and so outside the rules. Git then runs the
//!   repository's hooks (`post-index-change`), filters and drivers:
//!   disarmed by the environment here until the folder is trusted
//!   (`code::git_env::apply_untrusted`).
//! - `tools/env_probe.py` (`agent.environment_probe`, on by default):
//!   `python3 -m pip --version` with the process's own folder first on
//!   `sys.path`: a `pip/` there runs. The probe is switched off in every
//!   rendered `config.yaml`, and the process no longer starts in the
//!   working folder: it starts in its home's `workspace/` and is given the
//!   folder by `TERMINAL_CWD`, the way the pinned runtime carries a
//!   configured working folder (`agent/runtime_cwd.py`: the session's cwd,
//!   the terminal's, the file tools' base and the context files all read
//!   it).
//! - `agent/lsp` (language servers, started on an edit to give its
//!   diagnostics): a language server runs the project's code (build
//!   scripts, procedural macros, a `tsconfig`'s plugins). Off until the
//!   folder is trusted (`lsp.enabled: false` in the rendered config).
//! - `hermes_cli/plugins.py`: a folder's `.hermes/plugins/` is loaded only
//!   with `HERMES_ENABLE_PROJECT_PLUGINS`, never inherited here.
//! - Read only, running nothing: the context files (`AGENTS.md`, `.hermes.md`
//!   up to the git root, `.cursorrules`, `.cursor/rules`), the subfolders'
//!   hints (`agent/subdirectory_hints.py`, inside the working folder), the
//!   project facts (`detect_project_facts`: manifests read, not run).
//!
//! What the process inherits is fixed at its start, so the runtime of a
//! mode is started again when the folder's trust is no longer what it was
//! started with (`hermes_bridge`, the working folder's requirement).

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

use super::{State, Status};

/// Where git is pointed for a folder whose inventory is incomplete: no
/// repository, so nothing of one runs.
pub const UNREADABLE_GIT_DIR: &str = "/dev/null";

/// The variable that would let the runtime load a folder's own plugins.
pub const PROJECT_PLUGINS_ENV: &str = "HERMES_ENABLE_PROJECT_PLUGINS";

/// What a runtime was started with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnTrust {
    /// The working folder was trusted as it was then (no folder: `true`,
    /// there is nothing to hold back).
    pub trusted: bool,
    /// The folder's fingerprint then.
    pub fingerprint: Option<String>,
}

/// Prepares a runtime spawn: it starts in its home's `workspace/`, is
/// given `working_dir` by `TERMINAL_CWD`, never loads a folder's plugins,
/// and, in a folder not trusted against `store`, runs git disarmed.
pub fn prepare(
    command: &mut Command,
    hermes_home: &Path,
    working_dir: Option<&Path>,
    store: Option<&Path>,
) -> SpawnTrust {
    let status = working_dir.map(|dir| super::status_with(dir, store));
    prepare_with(command, hermes_home, working_dir, status.as_ref())
}

/// [`prepare`] with the folder's status already read (the same one the
/// configuration was written for).
pub fn prepare_with(
    command: &mut Command,
    hermes_home: &Path,
    working_dir: Option<&Path>,
    status: Option<&Status>,
) -> SpawnTrust {
    let workspace = hermes_home.join("workspace");
    let _ = std::fs::create_dir_all(&workspace);
    command
        .current_dir(&workspace)
        .env_remove(PROJECT_PLUGINS_ENV);
    let (Some(dir), Some(status)) = (working_dir, status) else {
        command.env_remove("TERMINAL_CWD");
        return SpawnTrust {
            trusted: true,
            fingerprint: None,
        };
    };
    command.env("TERMINAL_CWD", dir);
    let trusted = status.state == State::Trusted;
    if !trusted {
        crate::code::git_env::apply_untrusted(
            command,
            &status.inventory.git.settings,
            status.inventory.git.object_format.as_deref(),
        );
        // An inventory that could not be read in full (an `include` git
        // follows, a file too large...) may name drivers no key here
        // disarms: git finds no repository at all, failing closed. The
        // runtime's snapshot is then empty, and the agent's own git
        // commands fail in that folder until it is trusted, which it
        // cannot be: such a folder is read only.
        if status.inventory.incomplete.is_some() {
            command.env("GIT_DIR", UNREADABLE_GIT_DIR);
        }
    }
    SpawnTrust {
        trusted,
        fingerprint: Some(status.inventory.fingerprint.clone()),
    }
}

/// What each runtime process was started with, by its pid.
static SPAWNED: std::sync::LazyLock<Mutex<HashMap<u32, SpawnTrust>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

fn spawned_map() -> std::sync::MutexGuard<'static, HashMap<u32, SpawnTrust>> {
    SPAWNED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Records what the runtime `pid` was started with.
pub fn remember(pid: u32, spawned: SpawnTrust) {
    spawned_map().insert(pid, spawned);
}

/// What the runtime `pid` was started with, if this process started it.
#[must_use]
pub fn spawned(pid: u32) -> Option<SpawnTrust> {
    spawned_map().get(&pid).cloned()
}

/// Whether the folder's trust is still what a runtime was started with:
/// a runtime started untrusted keeps git disarmed and its language servers
/// off, one started trusted would run what a changed folder now brings. A
/// runtime this process did not record is taken as untrusted.
#[must_use]
pub fn still(
    spawned: Option<&SpawnTrust>,
    working_dir: Option<&Path>,
    store: Option<&Path>,
) -> bool {
    let Some(dir) = working_dir else {
        return true;
    };
    let was = spawned.is_some_and(|spawned| spawned.trusted);
    (super::status_with(dir, store).state == State::Trusted) == was
}
