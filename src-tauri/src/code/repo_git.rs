//! Git on the person's repository, read only and never running what the
//! repository configures (ADR-0124, addendum of 2026-10-24).
//!
//! The working folder is writable by the agent, its `.git/config` included.
//! A git command the app runs there (`git -C <folder> ...`) reads that file,
//! and several settings in it name a program git starts: `core.fsmonitor`
//! (started whenever the index is read), a filter driver's `clean`,
//! `smudge` or `process` (started on a file the attributes route to it),
//! `core.sshCommand`, a hook; `diff.external` and a `textconv` start only
//! for a diff with its text, which the app never asks for (and its diffs
//! say `--no-ext-diff --no-textconv`). Run by the
//! app, any of them would execute the agent's program outside the write
//! jail. So every command aimed at the person's repository goes through
//! [`command`], which overrides each of those on the command line (where it
//! outranks every configuration file) and forbids every transport; the
//! filter drivers are overridden by name, after listing the ones the
//! configuration defines. Nothing is written to the repository: optional
//! locks are off, and the commands used are reads.
//!
//! Two flavours: [`command`] keeps the person's own global configuration
//! (the legacy review, whose ignore rules and line endings are theirs), and
//! [`isolated`] reads no global or system configuration at all (the shadow
//! store, which takes only the person's global ignore file, read here once,
//! [`global_excludes`]).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The settings that start a program, neutralized on the command line.
const NEUTRAL: &[&str] = &[
    "core.fsmonitor=false",
    "core.useBuiltinFSMonitor=false",
    "core.untrackedCache=false",
    "core.sshCommand=false",
    "core.pager=cat",
    "core.editor=false",
    "protocol.allow=never",
    "credential.helper=",
    "gpg.program=false",
    "submodule.recurse=false",
];

fn null_device() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}

/// The variables that could point git at another repository or another
/// program than the one the app means, removed from every command.
const SCRUBBED_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_EXTERNAL_DIFF",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_EXEC_PATH",
    "GIT_TEMPLATE_DIR",
];

/// A bare git with the scrubbed environment and the neutral settings.
fn base(global: bool) -> Command {
    let mut command = Command::new("git");
    for name in SCRUBBED_ENV {
        command.env_remove(name);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    if !global {
        command.env("GIT_CONFIG_GLOBAL", null_device());
    }
    for setting in NEUTRAL {
        command.arg("-c").arg(setting);
    }
    command
        .arg("-c")
        .arg(format!("core.hooksPath={}", null_device()));
    crate::win_console::hide_console(&mut command);
    command
}

/// The filter drivers the configuration seen from `folder` defines (the
/// repository's, plus the global one when `global`).
fn filter_drivers(folder: &Path, global: bool) -> Vec<String> {
    let Ok(output) = base(global)
        .arg("-C")
        .arg(folder)
        .args(["config", "--name-only", "--get-regexp", r"^filter\."])
        .output()
    else {
        return Vec::new();
    };
    let mut drivers: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|key| key.strip_prefix("filter."))
        .filter_map(|rest| rest.rsplit_once('.').map(|(name, _)| name.to_string()))
        .filter(|name| !name.is_empty() && !name.contains(['\n', '\0']))
        .collect();
    drivers.sort();
    drivers.dedup();
    drivers
}

fn with_drivers(mut command: Command, folder: &Path, global: bool) -> Command {
    for driver in filter_drivers(folder, global) {
        for key in ["clean", "smudge", "process"] {
            command.arg("-c").arg(format!("filter.{driver}.{key}="));
        }
        command
            .arg("-c")
            .arg(format!("filter.{driver}.required=false"));
    }
    command.arg("-C").arg(folder);
    command
}

/// `git -C <folder>` with the person's global configuration, every program
/// the configuration could start switched off.
#[must_use]
pub fn command(folder: &Path) -> Command {
    with_drivers(base(true), folder, true)
}

/// `git -C <folder>` without any global or system configuration, every
/// program the repository's configuration could start switched off.
#[must_use]
pub fn isolated(folder: &Path) -> Command {
    with_drivers(base(false), folder, false)
}

fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The person's global ignore file (`core.excludesFile`, or git's default
/// `$XDG_CONFIG_HOME/git/ignore`), read once, in their own configuration and
/// nothing else. `None` when there is none or it cannot be read.
#[must_use]
pub fn global_excludes() -> Option<String> {
    #[cfg(test)]
    {
        // Unit tests never read the developer's own file: a test names the
        // global configuration it means.
        let config = TEST_GLOBAL_CONFIG.with(|config| config.borrow().clone())?;
        excludes_from(Some(&config.0), Some(&config.1))
    }
    #[cfg(not(test))]
    {
        excludes_from(None, None)
    }
}

// The global configuration (and the XDG folder) unit tests stand in for
// the person's, per test thread.
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_GLOBAL_CONFIG: std::cell::RefCell<Option<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(None) };
}

fn excludes_from(global_config: Option<&Path>, xdg: Option<&Path>) -> Option<String> {
    const MAX_BYTES: u64 = 1024 * 1024;
    let mut query = base(true);
    if let Some(config) = global_config {
        query.env("GIT_CONFIG_GLOBAL", config);
    }
    let configured = query
        .args(["config", "--global", "--path", "--get", "core.excludesFile"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let path = configured.or_else(|| {
        let config = xdg
            .map(Path::to_path_buf)
            .or_else(|| {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
            })
            .or_else(|| home_dir().map(|home| home.join(".config")))?;
        Some(config.join("git").join("ignore"))
    })?;
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_global_ignore_file_is_the_configured_one_or_gits_default() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let xdg = base.join("xdg");
        std::fs::create_dir_all(xdg.join("git")).unwrap();
        std::fs::write(xdg.join("git/ignore"), ".idea/\n").unwrap();
        let empty = base.join("empty.gitconfig");
        std::fs::write(&empty, "").unwrap();
        // Nothing configured: git's default under the XDG folder.
        assert_eq!(
            excludes_from(Some(&empty), Some(&xdg)).as_deref(),
            Some(".idea/\n")
        );
        // Configured: that file.
        std::fs::write(base.join("mine.ignore"), ".env\n.venv/\n").unwrap();
        let config = base.join("mine.gitconfig");
        std::fs::write(
            &config,
            format!(
                "[core]\n\texcludesFile = {}\n",
                base.join("mine.ignore").display()
            ),
        )
        .unwrap();
        assert_eq!(
            excludes_from(Some(&config), Some(&xdg)).as_deref(),
            Some(".env\n.venv/\n")
        );
    }

    /// A repository whose configuration starts a program on every read
    /// (`core.fsmonitor`) and on every file it hashes (a clean filter): git
    /// run the plain way starts both, git run through this module neither.
    #[cfg(unix)]
    #[test]
    fn no_program_the_repository_configures_ever_runs() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir_all(&folder).unwrap();
        let plain = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap()
        };
        if !plain(&["init", "-q"]).status.success() {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain(&["add", "."]).status.success());
        assert!(plain(&["commit", "-qm", "start"]).status.success());
        let witness = dir.path().join("witness");
        let trap = dir.path().join("trap.sh");
        std::fs::write(
            &trap,
            format!("#!/bin/sh\necho ran >> '{}'\ncat\n", witness.display()),
        )
        .unwrap();
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
        let trap = trap.to_string_lossy().into_owned();
        assert!(plain(&["config", "core.fsmonitor", &trap]).status.success());
        assert!(plain(&["config", "filter.trap.clean", &trap])
            .status
            .success());
        assert!(plain(&["config", "filter.trap.smudge", &trap])
            .status
            .success());
        std::fs::write(folder.join(".gitattributes"), "*.txt filter=trap\n").unwrap();
        std::fs::write(folder.join("a.txt"), "changed\n").unwrap();

        // Through this module: reads, a diff, the ignored files, a filtered
        // read of a blob. Nothing runs.
        for flavour in [command as fn(&Path) -> Command, isolated] {
            for args in [
                &["rev-parse", "--show-toplevel"][..],
                &[
                    "ls-files",
                    "-z",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                ],
                &["diff", "--name-only", "-z", "--no-ext-diff", "HEAD", "--"],
                &["cat-file", "--filters", "HEAD:a.txt"],
            ] {
                let output = flavour(&folder).args(args).output().unwrap();
                assert!(output.status.success(), "{args:?}: {output:?}");
            }
        }
        assert!(!witness.exists(), "a program of the repository ran");

        // The trap is real: plain git starts it.
        let _ = plain(&["status", "--porcelain"]);
        assert!(
            witness.exists(),
            "the trap never fires: the test proves nothing"
        );
    }
}
