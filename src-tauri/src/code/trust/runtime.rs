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
        // `tools/process_registry.py`) runs the guard too (fifth audit, E1),
        // and the guard puts the shims first on the terminal's `PATH`, so a
        // shell a command starts by name runs it again (sixth audit, G1).
        command
            .env("SHELL", shell_wrapper(hermes_home))
            .env(SHIMS_ENV, shims_dir(hermes_home));
        // The runtime's own `PATH` starts with the terminal's `bash` and the
        // shims (seventh audit, L1): the terminal's login snapshot, and any
        // shell the runtime finds by its name, read their start-up files
        // from `/`.
        let current = command
            .get_envs()
            .find(|(key, _)| *key == "PATH")
            .map(|(_, value)| value.map(std::ffi::OsStr::to_os_string))
            .unwrap_or_else(|| std::env::var_os("PATH"));
        let mut entries = vec![terminal_dir(hermes_home), shims_dir(hermes_home)];
        entries.extend(current.iter().flat_map(std::env::split_paths));
        if let Ok(path) = std::env::join_paths(entries) {
            command.env("PATH", path);
        }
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
    // A file every non-interactive bash (each terminal command) or sh would
    // source first, before the snapshot: its functions and traps would act
    // after the guard (sixth audit, G2).
    for name in UNTRUSTED_UNSET {
        command.env_remove(name);
    }
}

/// The variables a runtime in a folder not trusted does not inherit.
pub const UNTRUSTED_UNSET: &[&str] = &["BASH_ENV", "ENV"];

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

/// The other runtimes a home serves at once, each by a key of its own, with
/// whether its folder was trusted (lot C4.1b): a Code mode runtime of its
/// own shares the sandboxed home, so its `config.yaml`, which the runtime
/// reads again whenever it changes. A home's config is shaped as trusted
/// only when every runtime it serves is: a folder not trusted holds back
/// all of them (its terminal's guarded `PATH`, no language server), never
/// the other way.
static ALSO_SERVING: std::sync::LazyLock<Mutex<HashMap<PathBuf, HashMap<String, bool>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// `key`'s runtime serves `hermes_home` too, on a folder `trusted` or not.
pub fn also_serving(hermes_home: &Path, key: &str, trusted: bool) {
    lock(&ALSO_SERVING)
        .entry(hermes_home.to_path_buf())
        .or_default()
        .insert(key.to_string(), trusted);
}

/// `key`'s runtime no longer serves `hermes_home`.
pub fn no_longer_serving(hermes_home: &Path, key: &str) {
    if let Some(keys) = lock(&ALSO_SERVING).get_mut(hermes_home) {
        keys.remove(key);
    }
}

/// Whether every other runtime of `hermes_home` serves a trusted folder.
#[must_use]
pub fn others_trusted(hermes_home: &Path) -> bool {
    lock(&ALSO_SERVING)
        .get(hermes_home)
        .is_none_or(|keys| keys.values().all(|trusted| *trusted))
}

/// Whether the home's config may be shaped as trusted right now: the
/// runtime about to start there (`folder_trusted`), or when none is about
/// to, the one running there as it was started; and every other runtime
/// the home serves (`others_trusted`).
#[must_use]
pub fn home_trusted(hermes_home: &Path) -> bool {
    let starting = lock(&PENDING).contains_key(hermes_home);
    let own = if starting {
        folder_trusted(hermes_home)
    } else {
        spawned(hermes_home).is_none_or(|spawn| spawn.trusted)
    };
    own && others_trusted(hermes_home)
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
///
/// Seventh pass (sixth audit, G1 and G2): the guard acted once, while a
/// shell the agent starts reads the profiles again, and a hook of theirs
/// (`chpwd`, a `cd` function) acts after it. So it now clears, first, what
/// the start-up files left to act (traps, hooks, functions, aliases,
/// `BASH_ENV`); puts the shims first (`SHELL_SHIM`), so a shell named on
/// `PATH` runs it again after its own start-up files; and leaves `PATH`
/// read-only, so a change fails rather than passes. The foreground keeps
/// it: the snapshot holds `declare -rx PATH`, no function and no alias.
pub const PATH_GUARD: &str = r#"# Sub Rosa (lot C3.2): sourced last when the terminal of a runtime in a
# folder the person has not trusted takes its login snapshot, and first in
# every command a shell of such a runtime runs (its shims). An entry of
# PATH that is relative, empty or inside the folder finds a program of the
# folder: only absolute entries out of it are kept.
# First, what the start-up files left to act after this point (sixth
# audit, G2): traps that run before each command (one that rewrote PATH
# would rewrite it during this very file), hooks on a change of folder or
# before a prompt (zsh's chpwd, precmd, preexec and their arrays, bash's
# PROMPT_COMMAND), functions and aliases that would take a program's name
# (a cd function), a command-not-found handler, the files a later shell
# sources (BASH_ENV, ENV), a trace prompt that runs code. All gone: from
# here a name is found only on the guarded PATH.
# The shell's own commands first, which a start-up file may have disabled
# (ninth audit, D9b): what follows, and the shim's return, use them; a
# shim checks they are back before it returns to the folder.
case ${ZSH_VERSION-} in
  ?*)
    \builtin enable . trap cd unset eval builtin command enable unalias unfunction whence exit echo typeset hash 2>/dev/null
    \builtin enable -r if then else elif fi for do done case esac while until select function time repeat 2>/dev/null
    eval 'trap - EXIT ZERR DEBUG 2>/dev/null
      unfunction -m "*" 2>/dev/null
      chpwd_functions=() precmd_functions=() preexec_functions=() periodic_functions=() zshexit_functions=() zshaddhistory_functions=()
      unalias -m "*" 2>/dev/null
      unalias -s -m "*" 2>/dev/null'
    ;;
  *)
    case ${BASH_VERSION-} in
      ?*)
        \builtin enable . trap cd unset eval builtin command enable unalias type exit alias declare echo compgen readonly hash 2>/dev/null
        eval 'trap - DEBUG RETURN ERR EXIT
          for __subrosa_f in $(compgen -A function); do unset -f "$__subrosa_f"; done
          unset __subrosa_f'
        ;;
    esac
    ;;
esac
unalias -a 2>/dev/null
unset BASH_ENV ENV PROMPT_COMMAND 2>/dev/null
PS4='+ '
# The folder as given and as the disk resolves it (/tmp is /private/tmp).
__subrosa_given=${TERMINAL_CWD:-${SUBROSA_ORIG_PWD:-$PWD}}
__subrosa_given=${__subrosa_given%/}
__subrosa_top=$(\cd -- "$__subrosa_given" 2>/dev/null && \pwd -P)
__subrosa_top=${__subrosa_top:-$__subrosa_given}
__subrosa_kept=
# Sub Rosa's shims first (seventh pass): a shell named on this PATH starts
# through them, and runs this guard again after its own start-up files.
__subrosa_rest=${SUBROSA_UNTRUSTED_SHIMS:+$SUBROSA_UNTRUSTED_SHIMS:}$PATH:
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
        __subrosa_real=$(\cd -- "$__subrosa_probe" 2>/dev/null && \pwd -P) && break
        __subrosa_tail=/${__subrosa_probe##*/}$__subrosa_tail
        __subrosa_probe=${__subrosa_probe%/*}
      done
      __subrosa_real=${__subrosa_real%/}$__subrosa_tail
      case "$__subrosa_entry/|${__subrosa_real:-/}/" in
        "$__subrosa_given"/*|*"|$__subrosa_given"/*) ;;
        "$__subrosa_top"/*|*"|$__subrosa_top"/*) ;;
        *)
          case ":$__subrosa_kept:" in
            *":$__subrosa_entry:"*) ;;
            *) __subrosa_kept=${__subrosa_kept:+$__subrosa_kept:}$__subrosa_entry ;;
          esac
          ;;
      esac
      ;;
  esac
done
# A PATH already read-only here was guarded already: it stays as it is.
if (PATH=$PATH) 2>/dev/null; then
  PATH=${__subrosa_kept:-/usr/bin:/bin:/usr/sbin:/sbin}
  export PATH
fi
unset __subrosa_given __subrosa_top __subrosa_kept __subrosa_rest __subrosa_entry __subrosa_real \
  __subrosa_probe __subrosa_tail
# Then read-only: a command, or anything left of the start-up files, that
# changes PATH fails instead of passing in silence.
hash -r 2>/dev/null
case ${ZSH_VERSION-} in
  ?*) eval 'typeset -r PATH path 2>/dev/null' ;;
  *) readonly PATH 2>/dev/null ;;
esac
# The guard never changes folder: whoever sent the shell to `/` brings it
# back, once the traps are gone at the top level (eighth audit, D8: bash
# puts a DEBUG trap back when a sourced file ends, so a return made here
# would let it fire from the folder).
"#;

/// Every parameter bash (3.2 and 5.x) and zsh (5.9) treat specially, by
/// their own documentation: bash(1) "Shell Variables" (Bourne Shell
/// Variables and Bash Variables, GNU Bash 5.3 manual; 3.2's are a subset)
/// and zshparam(1) "PARAMETERS SET BY THE SHELL" and "PARAMETERS USED BY THE
/// SHELL" (zsh 5.9), upper case only (a lower case name never passes the
/// form rule, `SHELL_PHASES`), and the three that choose the catalog a
/// `$"..."` string is translated from, whose translation then expands as a
/// double-quoted string (eleventh audit, D11b): `TEXTDOMAIN` and
/// `TEXTDOMAINDIR` (bash(1) QUOTING, "locale-specific translation") and
/// `LANGUAGE` (GNU gettext manual, "The LANGUAGE variable"). The second
/// shell never takes one of them from the start-up files, but `PATH`
/// (which the guard then cleans) and the locale (`LANG`, `LC_*`), only with
/// a value that names no path (no `/`, no `..`: bash 3.2 reads a catalog
/// from `/usr/share/locale/<value>`). Listed whole, closed: a name added to
/// a shell's documentation is added here.
pub const SHELL_SPECIAL_NAMES: &[&str] = &[
    "ARGC",
    "ARGV0",
    "BASH",
    "BASHOPTS",
    "BASHPID",
    "BASH_ALIASES",
    "BASH_ARGC",
    "BASH_ARGV",
    "BASH_ARGV0",
    "BASH_CMDS",
    "BASH_COMMAND",
    "BASH_COMPAT",
    "BASH_ENV",
    "BASH_EXECUTION_STRING",
    "BASH_LINENO",
    "BASH_LOADABLES_PATH",
    "BASH_MONOSECONDS",
    "BASH_REMATCH",
    "BASH_SOURCE",
    "BASH_SUBSHELL",
    "BASH_TRAPSIG",
    "BASH_VERSINFO",
    "BASH_VERSION",
    "BASH_XTRACEFD",
    "BAUD",
    "CDPATH",
    "CHILD_MAX",
    "COLUMNS",
    "COMPREPLY",
    "COMP_CWORD",
    "COMP_KEY",
    "COMP_LINE",
    "COMP_POINT",
    "COMP_TYPE",
    "COMP_WORDBREAKS",
    "COMP_WORDS",
    "COPROC",
    "CORRECT_IGNORE",
    "CORRECT_IGNORE_FILE",
    "CPUTYPE",
    "DIRSTACK",
    "DIRSTACKSIZE",
    "EGID",
    "EMACS",
    "ENV",
    "EPOCHREALTIME",
    "EPOCHSECONDS",
    "ERRNO",
    "EUID",
    "EXECIGNORE",
    "FCEDIT",
    "FIGNORE",
    "FPATH",
    "FUNCNAME",
    "FUNCNEST",
    "GID",
    "GLOBIGNORE",
    "GLOBSORT",
    "GROUPS",
    "HISTCHARS",
    "HISTCMD",
    "HISTCONTROL",
    "HISTFILE",
    "HISTFILESIZE",
    "HISTIGNORE",
    "HISTORY_IGNORE",
    "HISTSIZE",
    "HISTTIMEFORMAT",
    "HOME",
    "HOST",
    "HOSTFILE",
    "HOSTNAME",
    "HOSTTYPE",
    "IFS",
    "IGNOREEOF",
    "INPUTRC",
    "INSIDE_EMACS",
    "KEYBOARD_HACK",
    "KEYTIMEOUT",
    "LANGUAGE",
    "LINENO",
    "LINES",
    "LISTMAX",
    "LOGNAME",
    "MACHTYPE",
    "MAIL",
    "MAILCHECK",
    "MAILPATH",
    "MANPATH",
    "MAPFILE",
    "MATCH",
    "MBEGIN",
    "MEND",
    "MODULE_PATH",
    "NULLCMD",
    "OLDPWD",
    "OPTARG",
    "OPTERR",
    "OPTIND",
    "OSTYPE",
    "PIPESTATUS",
    "POSIXLY_CORRECT",
    "POSTEDIT",
    "PPID",
    "PROMPT",
    "PROMPT2",
    "PROMPT3",
    "PROMPT4",
    "PROMPT_COMMAND",
    "PROMPT_DIRTRIM",
    "PROMPT_EOL_MARK",
    "PS0",
    "PS1",
    "PS2",
    "PS3",
    "PS4",
    "PSVAR",
    "PWD",
    "RANDOM",
    "READLINE_ARGUMENT",
    "READLINE_LINE",
    "READLINE_MARK",
    "READLINE_POINT",
    "READNULLCMD",
    "REPLY",
    "REPORTMEMORY",
    "REPORTTIME",
    "RPROMPT",
    "RPROMPT2",
    "RPS1",
    "RPS2",
    "SAVEHIST",
    "SECONDS",
    "SHELL",
    "SHELLOPTS",
    "SHLVL",
    "SPROMPT",
    "SRANDOM",
    "STTY",
    "TERM",
    "TERMINFO",
    "TERMINFO_DIRS",
    "TEXTDOMAIN",
    "TEXTDOMAINDIR",
    "TIMEFMT",
    "TIMEFORMAT",
    "TMOUT",
    "TMPDIR",
    "TMPPREFIX",
    "TMPSUFFIX",
    "TRY_BLOCK_ERROR",
    "TRY_BLOCK_INTERRUPT",
    "TTY",
    "TTYIDLE",
    "UID",
    "USERNAME",
    "VENDOR",
    "WORDCHARS",
    "ZBEEP",
    "ZDOTDIR",
    "ZLE_LINE_ABORTED",
    "ZLE_REMOVE_SUFFIX_CHARS",
    "ZLE_RPROMPT_INDENT",
    "ZLE_SPACE_SUFFIX_CHARS",
    "ZSH_ARGZERO",
    "ZSH_EXECUTION_STRING",
    "ZSH_NAME",
    "ZSH_PATCHLEVEL",
    "ZSH_SCRIPT",
    "ZSH_SUBSHELL",
    "ZSH_VERSION",
    "_",
];

/// The prefixes of the names the second shell never takes from the start-up
/// files, whatever follows them (eleventh audit, D11c): Sub Rosa's own
/// (`SUBROSA_GUARD`, `SUBROSA_ORIG_PWD`, `SUBROSA_SHELL_COMMAND`,
/// `SUBROSA_PROFILE_ENV`, `SUBROSA_UNTRUSTED_SHIMS`, read by the second
/// shell and the guard) and the runtime's terminal (`TERMINAL_CWD`, read by
/// the guard, and the rest of Hermes' `TERMINAL_*` settings). Closed: every
/// upper case name the second shell or the guard reads is a special name,
/// `PATH`, or under one of these, which a test reads from their text.
pub const SHELL_RESERVED_PREFIXES: &[&str] = &["SUBROSA_", "TERMINAL_"];

/// The two shells a shim and the terminal's `bash` start for one command
/// that reads the person's start-up files (tenth audit, D10). The first reads
/// them, from `/`, and runs nothing but one pipeline of programs named by
/// their path: it prints its exported environment, base64 between two
/// marks on its output (`DUMP`; a login interactive bash closes any other
/// descriptor it is given, measured). Whatever the start-up files did to that shell (a disabled
/// `trap` or `type`, a function `enable`, a program of their own first on
/// `PATH` or in the hash table, an alias, a trap) stays in it: no check has
/// to be believed. The second is a shell started without any start-up file
/// (`--noprofile --norc`, `zsh -f`), whose own commands are its own; it
/// takes that environment back (`IMPORT`: only a name of the form
/// `[A-Z_][A-Z0-9_]*`, which closes zsh's lower case tied parameters
/// (`fpath`, `path`...) and every variant of case at once, then never one
/// of `SHELL_SPECIAL_NAMES`, nor one under `SHELL_RESERVED_PREFIXES`, nor
/// the runtime's own for a folder not trusted, nor a locale that names a
/// path, an exclusion list closed by the shells' documentation, since
/// an environment, being anyone's, cannot be listed), sources the
/// guard, comes back to the folder (`BACK`) and runs the command (`RUN`).
/// As `sh` variables, no single quote in them.
pub const SHELL_PHASES: &str = r#"# Sub Rosa (lot C3.2): the start-up files are read by a first shell that
# keeps nothing of them but their exported environment, printed by programs
# named by their path; the command runs in a second shell that read none.
DUMP="'/usr/bin/printf' '%s' 'SUBROSA-ENV:'; '/usr/bin/env' '-0' | '/usr/bin/base64'; '/usr/bin/printf' '%s' ':SUBROSA-ENV'"
IMPORT='case ${BASH_VERSION-} in ?*) set +o posix ;; esac
while IFS= read -r -d "" __subrosa_kv; do
  case ${__subrosa_kv%%=*} in
    *[!ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_]*|[0123456789]*|"") ;;
    @SPECIAL@) ;;
    @RESERVED@|@KEEP@) ;;
    LANG|LC_*)
      case ${__subrosa_kv#*=} in
        */*|*..*) ;;
        *) export "$__subrosa_kv" 2>/dev/null ;;
      esac
      ;;
    *) export "$__subrosa_kv" 2>/dev/null ;;
  esac
done < <(printf %s "$SUBROSA_PROFILE_ENV" | /usr/bin/base64 -d)
unset __subrosa_kv
'
BACK='\. "$SUBROSA_GUARD"
\cd -- "$SUBROSA_ORIG_PWD" || \exit 126
case ${ZSH_VERSION-} in ?*) OLDPWD=$PWD ;; *) \unset OLDPWD ;; esac
\unset SUBROSA_ORIG_PWD SUBROSA_PROFILE_ENV SUBROSA_GUARD
'
RUN='\eval "\\unset SUBROSA_SHELL_COMMAND
$SUBROSA_SHELL_COMMAND"
'
nl='
'
"#;

/// The shells of a runtime in a folder not trusted: its `SHELL` (fifth
/// audit, E1) and the first folder of its guarded `PATH` (sixth audit, G1),
/// one shim per name, the name written in it (never read from `$0`, which
/// `exec -a` sets).
///
/// Hermes starts its background processes as `[$SHELL, "-lic", "set +m;
/// <cmd>"]` (`tools/process_registry.py`, `_find_shell`), and the agent's
/// own commands start shells by name (`zsh -lic`, `bash -lc`, `env bash`,
/// `nohup zsh`, a script's `#!/usr/bin/env bash`): each such shell reads the
/// person's start-up files again, which may put the folder back on `PATH`.
/// A shim runs the guard on its own `PATH`, finds the real shell of its name
/// on it (never a shim), and then:
///
/// - with a command string (`-c`), the real shell reads its start-up files
///   as usual and the guard runs again after them, first in the command;
/// - without one (a script, standard input), no start-up file is read: bash
///   with `--noprofile --norc`, zsh with an empty `ZDOTDIR`, the others as
///   they are, and a login or interactive shell other than bash is refused
///   (its start-up files could not be skipped).
pub const SHELL_SHIM: &str = r#"#!/bin/sh
# Sub Rosa (lot C3.2): the shell named @NAME@ in a runtime whose folder the
# person has not trusted. The PATH guard runs here, then the real shell of
# this name found on the guarded PATH. With -c it reads its start-up files
# and runs the guard again after them, before the command; without -c it
# reads none.
name='@NAME@'
here=$(cd -P -- "$(dirname -- "$0")" 2>/dev/null && pwd -P) || exit 126
top=$(cd -P -- "$here/.." 2>/dev/null && pwd -P) || exit 126
guard="$top/untrusted_path.sh"
case $guard in
  *"'"*) echo "Sub Rosa: the PATH guard's path cannot be quoted" >&2; exit 126 ;;
esac
[ -r "$guard" ] || { echo "Sub Rosa: the PATH guard is missing" >&2; exit 126; }
SUBROSA_UNTRUSTED_SHIMS=$here
export SUBROSA_UNTRUSTED_SHIMS
. "$guard"
@PHASES@
real=
ifs_was=$IFS
IFS=:
set -f
for dir in $PATH; do
  case $dir in
    */plugins/subrosa_code/shims|*/plugins/subrosa_code/terminal) continue ;;
    /*) ;;
    *) continue ;;
  esac
  if [ -f "$dir/$name" ] && [ -x "$dir/$name" ]; then
    real=$dir/$name
    break
  fi
done
set +f
IFS=$ifs_was
[ -n "$real" ] || { echo "Sub Rosa: $name: command not found" >&2; exit 127; }
# The first shell: the caller's options (its `-l`, `-i`) and, as its
# command, the dump between its marks; its errors go to ours.
phase_one() {
  p1=$#
  j=0
  for a do
    j=$((j + 1))
    if [ "$j" -lt "$at" ]; then
      case $a in -|--) ;; *) set -- "$@" "$a" ;; esac
    fi
  done
  shift "$p1"
  "$real" "$@" -c "$DUMP" </dev/null
}
# The options as the shell reads them: -c anywhere among them makes the
# first word that is not an option the command string.
n=$#
state=opts
c=0
login=0
at=0
i=0
for a do
  i=$((i + 1))
  case $state in
    value) state=opts ;;
    end) at=$i; state=done ;;
    opts)
      case $a in
        -|--) state=end ;;
        --login|--interactive) login=1 ;;
        --rcfile|--init-file|--emulate) state=value ;;
        --*) ;;
        -o|+o|-O|+O) state=value ;;
        -*|+*)
          case $a in -*c*) c=1 ;; esac
          case $a in -*[li]*) login=1 ;; esac
          case $a in *[oO]) state=value ;; esac
          ;;
        *) at=$i; state=done ;;
      esac
      ;;
  esac
done
# Only bash, zsh and sh clear what their start-up files left (the guard):
# another login or interactive shell is refused.
case $name in
  bash|zsh|sh) ;;
  *)
    if [ "$login" = 1 ]; then
      echo "Sub Rosa: in a folder you have not trusted, $name runs neither as a login nor as an interactive shell" >&2
      exit 126
    fi
    ;;
esac
if [ "$c" = 1 ] && [ "$at" -gt 0 ]; then
  # Two shells (tenth audit, D10): the first reads the start-up files, from
  # `/`, and keeps nothing of them but its exported environment; the second
  # reads none, takes that environment back, sources the guard, comes back
  # to the folder and runs the command. The first is needed only by a shell
  # that reads start-up files: a login or interactive one, or zsh.
  kind=$name
  if [ "$name" = sh ]; then
    kind=$("$real" -c 'if [ -n "${ZSH_VERSION-}" ]; then echo zsh; elif [ -n "${BASH_VERSION-}" ]; then echo bash; fi' </dev/null 2>/dev/null)
  fi
  case $kind in
    bash) clean="--noprofile --norc" ;;
    zsh) clean="-f" ;;
    *) clean= ;;
  esac
  # From `/`, with nothing that names the folder (eleventh audit, D11a: a
  # `cd -` of the start-up files followed the `OLDPWD` the `cd /` left).
  orig=$PWD
  cd / || exit 126
  unset OLDPWD SUBROSA_ORIG_PWD SUBROSA_GUARD
  PWD=/
  export PWD
  SUBROSA_PROFILE_ENV=
  import=
  if { [ "$kind" = bash ] || [ "$kind" = zsh ]; } && { [ "$login" = 1 ] || [ "$kind" = zsh ]; }; then
    SUBROSA_PROFILE_ENV=$(phase_one "$@")
    SUBROSA_PROFILE_ENV=${SUBROSA_PROFILE_ENV#*SUBROSA-ENV:}
    SUBROSA_PROFILE_ENV=${SUBROSA_PROFILE_ENV%%:SUBROSA-ENV*}
    import=$IMPORT
    if [ "$name" = sh ]; then
      import="${import}case \${BASH_VERSION-} in ?*) set -o posix ;; esac$nl"
    fi
  fi
  SUBROSA_ORIG_PWD=$orig
  SUBROSA_GUARD=$guard
  export SUBROSA_ORIG_PWD SUBROSA_GUARD SUBROSA_PROFILE_ENV
  # The second shell: none of the caller's options that read start-up
  # files (`-l`, `-i`, `--login`, `--rcfile`...), the others kept.
  i=0
  value=
  for a do
    i=$((i + 1))
    if [ "$i" -lt "$at" ]; then
      if [ -n "$value" ]; then
        [ "$value" = keep ] && set -- "$@" "$a"
        value=
        continue
      fi
      case $a in
        -o|+o|-O|+O) set -- "$@" "$a"; value=keep ;;
        --rcfile|--init-file|--emulate) value=drop ;;
        -|--|--*) ;;
        -*|+*)
          kept=$(printf %s "$a" | tr -cd '+euxvnB-')
          case $kept in -?*|+?*) set -- "$@" "$kept" ;; esac
          # A cluster that ends with `o` takes the next word as its value.
          case $a in
            -*o) set -- "$@" -o; value=keep ;;
            +*o) set -- "$@" +o; value=keep ;;
            *[oO]) value=drop ;;
          esac
          ;;
      esac
    elif [ "$i" = "$at" ]; then
      SUBROSA_SHELL_COMMAND=$a
      export SUBROSA_SHELL_COMMAND
      set -- "$@" -c "$import$BACK$RUN"
    else
      set -- "$@" "$a"
    fi
  done
  shift "$n"
  exec "$real" $clean "$@"
fi
# No command string: a script or standard input, with no start-up file.
unset BASH_ENV ENV
if [ "$name" = bash ]; then
  exec "$real" --noprofile --norc "$@"
fi
if [ "$login" = 1 ]; then
  echo "Sub Rosa: in a folder you have not trusted, a login or interactive $name runs only a command given with -c" >&2
  exit 126
fi
if [ "$name" = zsh ]; then
  ZDOTDIR=$here
  export ZDOTDIR
fi
exec "$real" "$@"
"#;

/// The names a shim is written for: the shells Hermes honours as `SHELL`
/// (`bash zsh sh dash ksh mksh`) and the other POSIX shells the rules read
/// (`yash`). A shell of another kind (fish, csh, nu...) is asked for
/// (`code::rules`, `other_shell`); one named by a path, before the trust,
/// too (`shell_by_path`).
pub const SHELL_SHIM_NAMES: &[&str] = &["bash", "zsh", "sh", "dash", "ksh", "mksh", "yash"];

/// The `bash` the terminal of a runtime in a folder not trusted finds first
/// on the runtime's own `PATH` (Hermes' `_find_bash`, `shutil.which`, for
/// its login snapshot and every command): a login or interactive bash reads
/// its start-up files from `/` and not from the folder (seventh audit, L1).
/// Right after the guard, the last file the terminal sources
/// (`terminal_config_block`), it clears the traps at the top level and only
/// then comes back to the folder (eighth audit, D8); a login bash whose
/// command does not source the guard is refused. Any other bash runs as it
/// is: the snapshot's commands are not login shells and read no start-up
/// file.
pub const TERMINAL_BASH: &str = r#"#!/bin/sh
# Sub Rosa (lot C3.2): the bash the terminal of a runtime whose folder the
# person has not trusted finds first. A login or interactive bash reads its
# start-up files from /, not from the folder; the PATH guard, the last file
# the terminal sources, brings it back.
here=$(cd -P -- "$(dirname -- "$0")" 2>/dev/null && pwd -P) || exit 126
@PHASES@
real=
ifs_was=$IFS
IFS=:
set -f
for dir in $PATH; do
  case $dir in
    */plugins/subrosa_code/shims|*/plugins/subrosa_code/terminal|"$here") continue ;;
    /*) ;;
    *) continue ;;
  esac
  if [ -f "$dir/bash" ] && [ -x "$dir/bash" ]; then
    real=$dir/bash
    break
  fi
done
set +f
IFS=$ifs_was
[ -n "$real" ] || real=/bin/bash
# The options as bash reads them: -c anywhere among them makes the first
# word that is not an option the command string.
n=$#
state=opts
login=0
c=0
at=0
i=0
for a do
  i=$((i + 1))
  case $state in
    value) state=opts ;;
    end) at=$i; state=done ;;
    opts)
      case $a in
        --login|--interactive) login=1 ;;
        --rcfile|--init-file|-o|+o|-O|+O) state=value ;;
        --) state=end ;;
        --*) ;;
        -*|+*)
          case $a in -*c*) c=1 ;; esac
          case $a in -*[li]*) login=1 ;; esac
          ;;
        *) at=$i; state=done ;;
      esac
      ;;
  esac
done
if [ "$login" = 1 ]; then
  # Hermes' login snapshot: the files it sources (`shell_init_files`), the
  # PATH guard last, then its own script. Two shells (tenth audit, D10): the
  # first, a login bash, reads the start-up files and those files, from
  # `/`, and keeps nothing of them but its exported environment; the second
  # reads none, takes that environment back, sources the guard, comes back
  # to the folder and runs Hermes' script. A login bash given anything else
  # is refused.
  mark="/untrusted_path.sh' 2>/dev/null || true
"
  found=0
  i=0
  for a do
    i=$((i + 1))
    if [ "$c" = 1 ] && [ "$i" = "$at" ]; then
      case $a in
        *"$mark"*)
          head=${a%%"$mark"*}
          head=${head%"${head##*"$nl"}"}
          tail=${a#*"$mark"}
          found=1
          ;;
      esac
    fi
  done
  if [ "$found" = 0 ]; then
    echo "Sub Rosa: in a folder you have not trusted, a login bash runs only the terminal's snapshot" >&2
    exit 126
  fi
  # From `/`, with nothing that names the folder (eleventh audit, D11a).
  orig=$PWD
  cd / || exit 126
  unset OLDPWD SUBROSA_ORIG_PWD SUBROSA_GUARD
  PWD=/
  export PWD
  SUBROSA_PROFILE_ENV=$("$real" -l -c "$head$DUMP" </dev/null)
  SUBROSA_PROFILE_ENV=${SUBROSA_PROFILE_ENV#*SUBROSA-ENV:}
  SUBROSA_PROFILE_ENV=${SUBROSA_PROFILE_ENV%%:SUBROSA-ENV*}
  SUBROSA_ORIG_PWD=$orig
  SUBROSA_GUARD=$here/../untrusted_path.sh
  export SUBROSA_ORIG_PWD SUBROSA_GUARD SUBROSA_PROFILE_ENV
  exec "$real" --noprofile --norc -c "set +e$nl$IMPORT$BACK$tail"
fi
exec "$real" "$@"
"#;

/// The folder of the terminal's `bash`, beside the shims.
pub const TERMINAL_DIR: &str = "terminal";

/// The terminal's `bash` folder in `hermes_home`.
#[must_use]
pub fn terminal_dir(hermes_home: &Path) -> PathBuf {
    hermes_home
        .join("plugins")
        .join(crate::code::plugin::PLUGIN_NAME)
        .join(TERMINAL_DIR)
}

/// The folder of the shims, beside the plugin's files.
pub const SHIMS_DIR: &str = "shims";

/// The variable that names the shims to the guard (`PATH_GUARD`).
pub const SHIMS_ENV: &str = "SUBROSA_UNTRUSTED_SHIMS";

/// The shim for the shell `name`.
#[must_use]
pub fn shell_shim(name: &str) -> String {
    SHELL_SHIM
        .replace("@NAME@", name)
        .replace("@PHASES@\n", &shell_phases())
}

/// `SHELL_PHASES`, the runtime's own variables for a folder not trusted
/// (`untrusted_env`, `UNTRUSTED_UNSET`) among those the second shell never
/// takes from the start-up files.
fn shell_phases() -> String {
    let kept: Vec<&str> = untrusted_env()
        .iter()
        .map(|(name, _)| *name)
        .chain(UNTRUSTED_UNSET.iter().copied())
        .collect();
    SHELL_PHASES
        .replace("@KEEP@", &kept.join("|"))
        .replace("@SPECIAL@", &SHELL_SPECIAL_NAMES.join("|"))
        .replace(
            "@RESERVED@",
            &SHELL_RESERVED_PREFIXES
                .iter()
                .map(|prefix| format!("{prefix}*"))
                .collect::<Vec<_>>()
                .join("|"),
        )
}

/// The terminal's `bash` (`TERMINAL_BASH`), with its two shells.
#[must_use]
pub fn terminal_bash() -> String {
    TERMINAL_BASH.replace("@PHASES@\n", &shell_phases())
}

/// The shims' folder in `hermes_home`.
#[must_use]
pub fn shims_dir(hermes_home: &Path) -> PathBuf {
    hermes_home
        .join("plugins")
        .join(crate::code::plugin::PLUGIN_NAME)
        .join(SHIMS_DIR)
}

/// The `SHELL` for the person's shell (`zsh` when theirs is, else `bash`,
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
    shims_dir(hermes_home).join(name)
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
    shaped(config, hermes_home, home_trusted(hermes_home))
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
