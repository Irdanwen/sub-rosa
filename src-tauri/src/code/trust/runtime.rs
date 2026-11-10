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
//!   repository's hooks (`post-index-change`), filters and drivers, from a
//!   configuration only git reads exactly as git does (continued values,
//!   subsections, a byte order mark, includes, submodules). So until the
//!   folder is trusted, git finds no repository at all for the runtime
//!   (`GIT_DIR=/dev/null`): `_git` returns nothing (the snapshot names no
//!   branch, and reads "clean"), and the agent's own git commands fail in
//!   that folder; the note tells the agent so.
//! - `tools/file_operations.py` (`_check_lint`, after every `write_file`
//!   and `patch`): `npx tsc --noEmit` for a `.ts` (the folder's own
//!   `node_modules/.bin/tsc`), `go vet` for a `.go`, `rustfmt --check` for
//!   a `.rs`, `node --check` for a `.js`. No setting turns it off, and the
//!   terminal's login snapshot puts the person's `PATH` back in front, so
//!   no shim of ours would be found first (measured). Until the trust: a
//!   `.ts` write asks (`code::rules`, the folder's linter named), and the
//!   toolchains are pinned so no version file of the folder picks the
//!   program (`RUSTUP_TOOLCHAIN`, `GOTOOLCHAIN=local`, asdf's file name).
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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use super::{State, Status};

/// Where git is pointed for a folder not trusted: no repository, so
/// nothing of one runs.
pub const UNTRUSTED_GIT_DIR: &str = "/dev/null";

/// The tool-versions file name asdf looks for, in a folder not trusted: one
/// no folder has, so no `path:` version of the folder picks a program.
pub const ASDF_FILE_NAME: &str = ".subrosa-no-tool-versions";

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
        apply_untrusted(command);
        // Every shell Hermes starts by `$SHELL` (its background processes,
        // `tools/process_registry.py`) runs the guard too (fifth audit, E1).
        command.env("SHELL", shell_wrapper(hermes_home));
    }
    SpawnTrust {
        trusted,
        fingerprint: Some(status.inventory.fingerprint.clone()),
    }
}

/// What a runtime gets in a folder not trusted, whatever the folder holds:
/// git finds no repository (nothing of one runs, its configuration never
/// read), and the toolchains a write's lint or a command finds are the
/// person's own, never a version a file of the folder names.
pub fn apply_untrusted(command: &mut Command) {
    for (name, value) in untrusted_env() {
        command.env(name, value);
    }
}

/// The variables of a runtime in a folder not trusted. Each closes, at its
/// source, a way a folder's file picks a program (in depth: the rules
/// already ask for what runs them; `sieve_tests` checks the rest):
///
/// - git finds no repository (`GIT_DIR`);
/// - the toolchains are the person's, whatever a version file says
///   (`RUSTUP_TOOLCHAIN`, `GOTOOLCHAIN`, asdf's file name);
/// - cargo runs no wrapper and the person's `rustc`, whatever
///   `.cargo/config.toml` names (`build.rustc-wrapper`, `build.rustc`:
///   `cargo tree`, `cargo metadata` run them);
/// - yarn ignores the folder's `yarnPath` (`.yarnrc`, `.yarnrc.yml`);
/// - pnpm ignores the folder's `.pnpmfile.cjs` (pnpm 10 and before read
///   `npm_config_*`, pnpm 11 `pnpm_config_*`; both measured), and never
///   switches to the version `packageManager` names;
/// - corepack ignores `packageManager` (it downloads and runs the version
///   named there otherwise, measured), refuses a URL there and never asks
///   to download a package manager.
///
/// Measured: the terminal's login shell keeps them.
#[must_use]
pub fn untrusted_env() -> Vec<(&'static str, String)> {
    vec![
        ("GIT_DIR", UNTRUSTED_GIT_DIR.to_string()),
        ("GOTOOLCHAIN", "local".to_string()),
        (
            "ASDF_DEFAULT_TOOL_VERSIONS_FILENAME",
            ASDF_FILE_NAME.to_string(),
        ),
        ("RUSTUP_TOOLCHAIN", default_rust_toolchain()),
        ("RUSTC_WRAPPER", String::new()),
        ("RUSTC_WORKSPACE_WRAPPER", String::new()),
        ("CARGO_BUILD_RUSTC_WRAPPER", String::new()),
        ("CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", String::new()),
        ("RUSTC", "rustc".to_string()),
        ("CARGO_BUILD_RUSTC", "rustc".to_string()),
        ("YARN_IGNORE_PATH", "1".to_string()),
        ("npm_config_ignore_pnpmfile", "true".to_string()),
        ("pnpm_config_ignore_pnpmfile", "true".to_string()),
        (
            "npm_config_manage_package_manager_versions",
            "false".to_string(),
        ),
        (
            "pnpm_config_manage_package_manager_versions",
            "false".to_string(),
        ),
        ("pnpm_config_pm_on_fail", "ignore".to_string()),
        ("COREPACK_ENABLE_PROJECT_SPEC", "0".to_string()),
        ("COREPACK_ENABLE_UNSAFE_CUSTOM_URLS", "0".to_string()),
        ("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0".to_string()),
    ]
}

/// The person's default Rust toolchain (rustup's `settings.toml`), or
/// `stable`: never what a `rust-toolchain.toml` of the folder names (a
/// `path` there would be a program of the folder).
#[must_use]
pub fn default_rust_toolchain() -> String {
    let home = std::env::var_os("RUSTUP_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup")));
    home.and_then(|home| std::fs::read_to_string(home.join("settings.toml")).ok())
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|table| table.get("default_toolchain")?.as_str().map(str::to_string))
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .unwrap_or_else(|| "stable".to_string())
}

/// What each runtime was started with, by its home (one runtime a home).
static SPAWNED: std::sync::LazyLock<Mutex<HashMap<PathBuf, SpawnTrust>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// The working folder's status read for a runtime about to start in a
/// home, kept for its config and its spawn (one read for both).
static PENDING: std::sync::LazyLock<Mutex<HashMap<PathBuf, (PathBuf, Status)>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock<T>(map: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    map.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Records what the runtime of `hermes_home` was started with.
pub fn remember(hermes_home: &Path, spawned: SpawnTrust) {
    lock(&SPAWNED).insert(hermes_home.to_path_buf(), spawned);
}

/// What the runtime of `hermes_home` was started with, if this process
/// started it.
#[must_use]
pub fn spawned(hermes_home: &Path) -> Option<SpawnTrust> {
    lock(&SPAWNED).get(hermes_home).cloned()
}

/// The person's answers about working folders, in the app's data folder.
#[must_use]
pub fn app_store(app: &tauri::AppHandle) -> Option<PathBuf> {
    crate::app_paths::app_data_dir(app)
        .ok()
        .map(|dir| dir.join(super::store::FILE_NAME))
}

/// The app's runtime about to start in `hermes_home` on `working_dir`:
/// reads the folder's trust once, for the config written next
/// ([`folder_trusted`]) and the spawn ([`prepare_app`]). Returns the folder.
pub fn checked(
    app: &tauri::AppHandle,
    hermes_home: &Path,
    requirement: &Option<Option<PathBuf>>,
) -> Option<PathBuf> {
    let working_dir = requirement.clone().flatten();
    let mut pending = lock(&PENDING);
    pending.remove(hermes_home);
    if let Some(dir) = &working_dir {
        let status = super::status_with(dir, app_store(app).as_deref());
        pending.insert(hermes_home.to_path_buf(), (dir.clone(), status));
    }
    working_dir
}

/// Whether the folder the runtime of `hermes_home` is about to start on is
/// trusted (no folder: nothing to hold back): the language servers wait
/// for it.
#[must_use]
pub fn folder_trusted(hermes_home: &Path) -> bool {
    lock(&PENDING)
        .get(hermes_home)
        .is_none_or(|(_, status)| status.state == State::Trusted)
}

/// The `lsp:` key of the app's runtime about to start in `hermes_home`:
/// the language servers run the project's code, so they wait for the
/// folder's trust.
#[must_use]
pub fn lsp_config_block(hermes_home: &Path) -> String {
    crate::code::toolchain::lsp_config_block(hermes_home, folder_trusted(hermes_home))
}

/// The file the terminal of a runtime in a folder not trusted sources last
/// when it takes its login snapshot, beside the code plugin
/// (`code::plugin::files`).
pub const PATH_GUARD_NAME: &str = "untrusted_path.sh";

/// Keeps only the absolute entries of `PATH` out of the folder (fourth
/// audit, D2). Hermes'
/// terminal builds its environment once per session from a login shell
/// (`tools/environments/base.py`, `init_session`: `bash -l`, then
/// `~/.profile`, `~/.bash_profile`, `~/.bashrc`, then `export -p`), and
/// every command and every linter after a write sources that snapshot. A
/// profile of the person's that puts `node_modules/.bin` or `.` on `PATH`
/// would make `node --check` the folder's own `node`: `compose_path` cleans
/// only the runtime's process, which the login shell does not inherit
/// from. Sourced after the profiles, this runs before the snapshot is
/// taken, so no command of the session sees a relative or empty entry.
pub const PATH_GUARD: &str = r#"# Sub Rosa (lot C3.2): sourced last when the terminal of a runtime in a
# folder the person has not trusted takes its login snapshot. An entry of
# PATH that is relative, empty or inside the folder finds a program of the
# folder: only absolute entries out of it are kept.
# The folder as given and as the disk resolves it (/tmp is /private/tmp).
__subrosa_given=${TERMINAL_CWD:-$PWD}
__subrosa_given=${__subrosa_given%/}
__subrosa_top=$(builtin cd -- "$__subrosa_given" 2>/dev/null && pwd -P)
__subrosa_top=${__subrosa_top:-$__subrosa_given}
__subrosa_kept=
__subrosa_rest=$PATH:
while [ -n "$__subrosa_rest" ]; do
  __subrosa_entry=${__subrosa_rest%%:*}
  __subrosa_rest=${__subrosa_rest#*:}
  case $__subrosa_entry in
    /*)
      # Resolved as far as it exists, the rest kept as written.
      __subrosa_probe=${__subrosa_entry%/}
      __subrosa_tail=
      __subrosa_real=
      while [ -n "$__subrosa_probe" ]; do
        __subrosa_real=$(builtin cd -- "$__subrosa_probe" 2>/dev/null && pwd -P) && break
        __subrosa_tail=/${__subrosa_probe##*/}$__subrosa_tail
        __subrosa_probe=${__subrosa_probe%/*}
      done
      __subrosa_real=${__subrosa_real%/}$__subrosa_tail
      case "$__subrosa_entry/|${__subrosa_real:-/}/" in
        "$__subrosa_given"/*|*"|$__subrosa_given"/*) ;;
        "$__subrosa_top"/*|*"|$__subrosa_top"/*) ;;
        *) __subrosa_kept=${__subrosa_kept:+$__subrosa_kept:}$__subrosa_entry ;;
      esac
      ;;
  esac
done
PATH=${__subrosa_kept:-/usr/bin:/bin:/usr/sbin:/sbin}
export PATH
unset __subrosa_given __subrosa_top __subrosa_kept __subrosa_rest __subrosa_entry __subrosa_real \
  __subrosa_probe __subrosa_tail
"#;

/// The `SHELL` of a runtime in a folder not trusted (fifth audit, E1).
/// Hermes starts its background processes and their pseudo-terminals as
/// `[$SHELL, "-lic", "set +m; <cmd>"]` (`tools/process_registry.py`,
/// `_find_shell`), with no snapshot and no `shell_init_files`: a profile's
/// `PATH` reached them unguarded. The wrapper runs the person's shell of the
/// same name (`/bin/zsh`, `/bin/bash`), whose start-up files run as usual,
/// and puts the guard first in the command it is given with `-c`, so it
/// runs after them and before the command. Hermes honours `$SHELL` only for
/// a name of the `sh` family, hence one wrapper per name. Without `-c` it
/// refuses: no launcher of the pinned runtime calls it so.
pub const SHELL_WRAPPER: &str = r#"#!/bin/sh
# Sub Rosa (lot C3.2): the SHELL of a runtime in a folder the person has
# not trusted. The person's shell of this name runs, its start-up files
# read as usual, then the PATH guard beside this file, then the command.
here=$(cd -P -- "$(dirname -- "$0")" && pwd -P) || exit 126
guard="$here/untrusted_path.sh"
real="/bin/${0##*/}"
[ -x "$real" ] || real=/bin/sh
case $guard in
  *"'"*) echo "Sub Rosa: the PATH guard's path cannot be quoted" >&2; exit 126 ;;
esac
[ -r "$guard" ] || { echo "Sub Rosa: the PATH guard is missing" >&2; exit 126; }
n=$#
want=0
found=0
for a do
  if [ "$found" = 0 ] && [ "$want" = 1 ]; then
    a=". '$guard'
$a"
    want=0
    found=1
  elif [ "$found" = 0 ]; then
    case $a in
      --*) ;;
      -*c*|+*c*) want=1 ;;
    esac
  fi
  set -- "$@" "$a"
done
shift "$n"
if [ "$found" = 0 ]; then
  echo "Sub Rosa: in a folder you have not trusted, this shell runs only a command given with -c" >&2
  exit 126
fi
exec "$real" "$@"
"#;

/// The wrapper names `SHELL` may carry (`SHELL_WRAPPER`, one file each).
pub const SHELL_WRAPPER_NAMES: &[&str] = &["bash", "zsh"];

/// The wrapper for the person's shell (`zsh` when theirs is, else `bash`,
/// which Hermes falls back to for any other shell), in `hermes_home`.
#[must_use]
pub fn shell_wrapper(hermes_home: &Path) -> PathBuf {
    let theirs = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .and_then(|shell| {
            shell
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
    let name = if theirs.as_deref() == Some("zsh") {
        "zsh"
    } else {
        "bash"
    };
    hermes_home
        .join("plugins")
        .join(crate::code::plugin::PLUGIN_NAME)
        .join(name)
}

/// The guard's path in `hermes_home`.
#[must_use]
pub fn path_guard(hermes_home: &Path) -> PathBuf {
    hermes_home
        .join("plugins")
        .join(crate::code::plugin::PLUGIN_NAME)
        .join(PATH_GUARD_NAME)
}

/// The `terminal:` key of a runtime's `config.yaml`: in a folder not
/// trusted, the files Hermes sources by itself before its login snapshot
/// (`auto_source_bashrc`, `tools/environments/local.py`), named, then the
/// guard. An explicit list replaces Hermes' own, so the person's files keep
/// their place. Trusted: nothing, Hermes' default.
#[must_use]
pub fn terminal_config_block(hermes_home: &Path, trusted: bool) -> String {
    if trusted {
        return String::new();
    }
    let guard =
        serde_json::to_string(&path_guard(hermes_home).to_string_lossy()).unwrap_or_default();
    format!(
        "terminal:\n  shell_init_files:\n    - \"~/.profile\"\n    - \"~/.bash_profile\"\n    - \"~/.bashrc\"\n    - {guard}\n"
    )
}

/// The app's runtime config for `hermes_home`, as the folder's trust
/// shapes it: the runtime's coding snapshot off, the language servers off
/// and the terminal's `PATH` guarded in a folder not trusted.
#[must_use]
pub fn shape_config(hermes_home: &Path, config: &str) -> String {
    shaped(config, hermes_home, folder_trusted(hermes_home))
}

/// [`shape_config`] for a trust already known (the CLI's).
#[must_use]
pub fn shaped(config: &str, hermes_home: &Path, trusted: bool) -> String {
    coding_context_for(config, trusted)
        + &crate::code::toolchain::lsp_config_block(hermes_home, trusted)
        + &terminal_config_block(hermes_home, trusted)
}

/// `config` with the runtime's coding context switched off in a folder not
/// trusted (`agent.coding_context: off`): its workspace snapshot would read
/// "Status: clean" from a git that finds no repository there, and its
/// coding brief points at git (third audit, C3). Trusted: as it was.
#[must_use]
pub fn coding_context_for(config: &str, trusted: bool) -> String {
    if trusted {
        return config.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut set = false;
    for line in config.lines() {
        if line.trim_start().starts_with("coding_context:") && line.starts_with("  ") {
            lines.push("  coding_context: off".to_string());
            set = true;
        } else {
            lines.push(line.to_string());
        }
    }
    let mut out = lines.join("\n");
    if config.ends_with('\n') {
        out.push('\n');
    }
    if !set {
        out = out.replacen("agent:\n", "agent:\n  coding_context: off\n", 1);
    }
    out
}

/// [`prepare_with`] for the app's runtime, with what [`checked`] read, and
/// remembered for [`holds`].
pub fn prepare_app(command: &mut Command, hermes_home: &Path) {
    let pending = lock(&PENDING).remove(hermes_home);
    let (dir, status) = match &pending {
        Some((dir, status)) => (Some(dir.as_path()), Some(status)),
        None => (None, None),
    };
    let spawned = prepare_with(command, hermes_home, dir, status);
    remember(hermes_home, spawned);
}

/// Whether the app's runtime of `hermes_home`, serving `working_dir`, was
/// started with the trust its folder has now; if not, it is started again.
#[must_use]
pub fn holds(
    app: &tauri::AppHandle,
    connection: &crate::hermes_bridge::HermesBridgeConnection,
) -> bool {
    let home = Path::new(&connection.hermes_home);
    let folder = connection.working_dir.as_deref().map(Path::new);
    still(spawned(home).as_ref(), folder, app_store(app).as_deref())
}

/// Whether the folder's trust is still what a runtime was started with:
/// a runtime started untrusted runs no git and no language server, one
/// started trusted would run what a changed folder now brings (a changed
/// fingerprint is not trusted any more). What an untrusted runtime gets
/// does not depend on the folder's content ([`apply_untrusted`]), so a
/// change that leaves the folder untrusted needs no new start. A runtime
/// this process did not record is taken as untrusted.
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
