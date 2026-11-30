//! The installed runtime's own verdict on a project context file (lot C8.5,
//! fourth pass, ADR-0145: M1, M2, B4).
//!
//! A copy of an engine is not the engine. Before Sub Rosa writes a learned
//! rule, it asks the runtime that will load the file: its interpreter runs
//! `runtime_judge.py` over the runtime's own `agent/prompt_builder.py`,
//! which says which context file the runtime loads in the folder as it
//! stands (`.hermes.md`/`HERMES.md` up to the repository's root, then
//! `AGENTS.md`, then `CLAUDE.md`, then `.cursorrules`, first match wins),
//! and, for each file as it would be with the rule, what the same loaders
//! make of it: blocked whole by the runtime's injection scanner or not, and
//! whether the rule's line is in what they load (their cleaning and their
//! truncation included).
//!
//! The call is the narrowest one the app already makes of a program: the
//! git jail's profile on macOS (`repo_git_jail`: no network, no program but
//! the interpreter's own, file contents read only from the runtime, the
//! interpreter, the project up to its repository's root and a private work
//! folder, writes only there), killed with its process group past
//! [`JUDGE_LIMIT`] (`repo_git::output_within`), its homes fresh temporary
//! folders, its environment empty but for them. Elsewhere it runs as git
//! does there, without Seatbelt.
//!
//! No runtime, a call that fails, an answer off its shape or a call past
//! its limit: [`Unjudged`], and the caller writes nothing. The app's own
//! port of the scanner (`context_scan`) is at most a first filter in front
//! of this: it may refuse, it never decides alone that a file is safe.
//!
//! Fifth pass (E1, B5, B7): the runtime asked is the one the app launches,
//! found by the same resolution (`hermes_bridge::runtime_layout`), its
//! interpreter where that layout puts it ([`runtime_for`]), never deduced
//! here; why none is asked is said exactly ([`Unjudged`]); the judge's
//! address space is bounded ([`JUDGE_MEMORY`], `RLIMIT_AS` on Linux, which
//! macOS does not enforce: there the bound on the files read before the
//! call is the bound).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The script the runtime's interpreter runs.
pub const SCRIPT: &str = include_str!("runtime_judge.py");
/// How long the runtime is waited for.
pub const JUDGE_LIMIT: Duration = Duration::from_secs(20);
/// The most the answer may hold.
const MAX_ANSWER_BYTES: u64 = 1024 * 1024;
/// The judge's address space (`RLIMIT_AS`, Unix): a runtime that reads
/// more than this fails, it never takes the machine's memory.
pub const JUDGE_MEMORY: u64 = 1024 * 1024 * 1024;

/// The runtime that will load the file: its interpreter and its source
/// folder (the one that holds `agent/prompt_builder.py`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    pub python: PathBuf,
    pub source: PathBuf,
}

/// The runtime the app launches, asked as it is laid out
/// (`runtime_layout`), or exactly why it cannot be: none installed, a
/// command whose layout Sub Rosa does not know, an interpreter or a source
/// missing where the layout puts them (fifth pass, E1).
pub(crate) fn runtime_for(
    installed: Option<&crate::hermes_bridge::runtime_layout::Installed>,
) -> Result<Runtime, Unjudged> {
    let installed = installed.ok_or(Unjudged::NotInstalled)?;
    let layout = installed
        .layout
        .as_ref()
        .ok_or_else(|| Unjudged::UnknownCommand {
            command: installed.command.to_string_lossy().into_owned(),
        })?;
    if !layout.python.is_file() {
        return Err(Unjudged::NoInterpreter {
            path: layout.python.to_string_lossy().into_owned(),
        });
    }
    if !layout
        .source
        .join("agent")
        .join("prompt_builder.py")
        .is_file()
    {
        return Err(Unjudged::NoSource {
            path: layout.source.to_string_lossy().into_owned(),
        });
    }
    Ok(Runtime {
        python: layout.python.clone(),
        source: layout.source.clone(),
    })
}

/// The runtime to ask, or why there is none: what every caller passes.
pub type Asked<'a> = Result<&'a Runtime, &'a Unjudged>;

/// One file as it would be: its name in the folder, its text, and the
/// rule's line in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Probe {
    pub file: String,
    pub text: String,
    pub line: String,
}

/// What the runtime loads in the folder as it stands.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loaded {
    /// Which loader answered: 0 `.hermes.md`/`HERMES.md`, 1 `AGENTS.md`,
    /// 2 `CLAUDE.md`, 3 `.cursorrules`.
    pub loader: u8,
    /// The file, relative to the folder when inside it.
    pub file: String,
    pub blocked: bool,
    pub message: Option<String>,
}

/// What the runtime would load of one probe.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct After {
    pub file: Option<String>,
    pub blocked: bool,
    pub message: Option<String>,
    pub reads_line: bool,
}

/// The runtime's answer.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    pub now: Option<Loaded>,
    pub after: Vec<After>,
}

/// Why the runtime gave no verdict: nothing is written then, and the card
/// and the answer say which (fifth pass: said exactly, never a guess).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Unjudged {
    /// No runtime ships with this build, and none is installed in the data
    /// folder at the version it pins.
    NotInstalled,
    /// `JUNE_HERMES_COMMAND` names a command whose layout Sub Rosa does not
    /// know (a `hermes` on the `PATH`, a wrapper).
    UnknownCommand { command: String },
    /// The layout's interpreter is not there.
    NoInterpreter { path: String },
    /// The layout's source has no `agent/prompt_builder.py`.
    NoSource { path: String },
    /// It ran and failed, or answered off its shape (what it said is for
    /// the log, never the card).
    Failed {
        #[serde(skip)]
        said: String,
    },
    /// It did not answer within [`JUDGE_LIMIT`].
    TimedOut,
}

impl Unjudged {
    /// A failure, with what it said.
    #[must_use]
    pub fn failed(said: impl Into<String>) -> Self {
        Self::Failed { said: said.into() }
    }
}

#[cfg(test)]
thread_local! {
    /// A test's own limit for [`judge`] (fifth pass, B7: a runtime too
    /// slow is tested through `answer`, in seconds rather than twenty).
    static LIMIT_FOR_TESTS: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with [`judge`] waiting `limit` at most, on this thread.
#[cfg(test)]
pub(crate) fn within_for_tests<T>(limit: Duration, f: impl FnOnce() -> T) -> T {
    LIMIT_FOR_TESTS.with(|cell| cell.set(Some(limit)));
    let out = f();
    LIMIT_FOR_TESTS.with(|cell| cell.set(None));
    out
}

/// A private folder of this call, removed when dropped.
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The folder's repository root, as the runtime looks for it
/// (`_find_git_root`: the first ancestor holding `.git`).
#[cfg(target_os = "macos")]
fn git_root(folder: &Path) -> Option<PathBuf> {
    folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The command: the interpreter, under the git jail's profile on macOS.
fn command(
    runtime: &Runtime,
    folder: &Path,
    work: &Path,
    home: &Path,
    hermes_home: &Path,
) -> Result<std::process::Command, Unjudged> {
    // A test's Python over the runtime's code is homed in temporary folders
    // only (H1 of the second audit of C8.3): the guard says so, or nothing
    // starts.
    #[cfg(all(test, unix))]
    crate::code::test_runtime_python::command(&runtime.python, hermes_home, home)
        .map_err(Unjudged::failed)?;
    let script = work.join("runtime_judge.py");
    std::fs::write(&script, SCRIPT).map_err(|error| Unjudged::failed(error.to_string()))?;
    #[cfg(target_os = "macos")]
    let mut command = {
        let real = std::fs::canonicalize(&runtime.python)
            .map_err(|error| Unjudged::failed(error.to_string()))?;
        let prefix = real
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| Unjudged::failed("the interpreter has no prefix"))?
            .to_path_buf();
        let mut jail = crate::code::repo_git::Jail::none()
            .reading(&runtime.source)
            .reading(folder)
            .writing(work);
        if let Some(root) = git_root(folder) {
            jail = jail.reading(root);
        }
        let profile = crate::code::repo_git::profile_for(
            &jail,
            std::slice::from_ref(&prefix),
            std::slice::from_ref(&prefix),
        );
        let mut command = std::process::Command::new("/usr/bin/sandbox-exec");
        command.arg("-p").arg(profile).arg(&runtime.python);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let _ = folder;
        std::process::Command::new(&runtime.python)
    };
    command
        .arg("-B")
        .arg("-I")
        .arg(&script)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("HERMES_HOME", hermes_home)
        .env("TMPDIR", work.join("tmp"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONNOUSERSITE", "1")
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .current_dir(work);
    bound_memory(&mut command);
    Ok(command)
}

/// The judge's address space, at most [`JUDGE_MEMORY`] (fifth pass, B5):
/// set in the child before it starts, inherited by the interpreter.
/// Enforced on Linux; macOS accepts the limit and does not enforce it.
#[cfg(unix)]
fn bound_memory(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;
    let limit = libc::rlimit {
        rlim_cur: JUDGE_MEMORY as libc::rlim_t,
        rlim_max: JUDGE_MEMORY as libc::rlim_t,
    };
    // SAFETY: `setrlimit` is async-signal-safe, and the closure touches no
    // memory of the parent but a copied value.
    unsafe {
        command.pre_exec(move || {
            let _ = libc::setrlimit(libc::RLIMIT_AS, &limit);
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn bound_memory(_: &mut std::process::Command) {}

/// The runtime's verdict on `folder` and on each probe, in order; an
/// error for the runtime: none can be asked, and why.
pub fn judge(runtime: Asked<'_>, folder: &Path, probes: &[Probe]) -> Result<Verdict, Unjudged> {
    #[cfg(test)]
    let limit = LIMIT_FOR_TESTS
        .with(std::cell::Cell::get)
        .unwrap_or(JUDGE_LIMIT);
    #[cfg(not(test))]
    let limit = JUDGE_LIMIT;
    judge_within(runtime, folder, probes, limit)
}

/// [`judge`], waiting `limit` at most.
pub fn judge_within(
    runtime: Asked<'_>,
    folder: &Path,
    probes: &[Probe],
    limit: Duration,
) -> Result<Verdict, Unjudged> {
    let runtime = runtime.map_err(Clone::clone)?;
    if !runtime.python.is_file() {
        return Err(Unjudged::NoInterpreter {
            path: runtime.python.to_string_lossy().into_owned(),
        });
    }
    if !runtime
        .source
        .join("agent")
        .join("prompt_builder.py")
        .is_file()
    {
        return Err(Unjudged::NoSource {
            path: runtime.source.to_string_lossy().into_owned(),
        });
    }
    let folder =
        std::fs::canonicalize(folder).map_err(|error| Unjudged::failed(error.to_string()))?;
    let base = std::fs::canonicalize(std::env::temp_dir())
        .map_err(|error| Unjudged::failed(error.to_string()))?;
    let work = Work(base.join(format!(
        "subrosa-judge-{}",
        crate::code::egress_proxy::random_hex(8)
    )));
    let fail = |error: std::io::Error| Unjudged::failed(error.to_string());
    private_dir(&work.0).map_err(fail)?;
    let home = work.0.join("home");
    let hermes_home = home.join(".hermes");
    private_dir(&home).map_err(fail)?;
    private_dir(&hermes_home).map_err(fail)?;
    private_dir(&work.0.join("tmp")).map_err(fail)?;
    let probes_dir = work.0.join("probes");
    private_dir(&probes_dir).map_err(fail)?;
    let request = serde_json::json!({
        "runtime": runtime.source,
        "folder": folder,
        "work": probes_dir,
        "candidates": probes,
    });
    let mut command = command(runtime, &folder, &work.0, &home, &hermes_home)?;
    let output = crate::code::repo_git::output_within(
        &mut command,
        Some(request.to_string().as_bytes()),
        limit,
        MAX_ANSWER_BYTES,
    )
    .map_err(|error| {
        if error.kind() == std::io::ErrorKind::TimedOut {
            Unjudged::TimedOut
        } else {
            Unjudged::failed(error.to_string())
        }
    })?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let tail: String = said
            .chars()
            .rev()
            .take(400)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(Unjudged::failed(format!(
            "the runtime ended with {}: {tail}",
            output.status
        )));
    }
    let verdict: Verdict = serde_json::from_slice(&output.stdout)
        .map_err(|error| Unjudged::failed(format!("the runtime's answer: {error}")))?;
    if verdict.after.len() != probes.len() {
        return Err(Unjudged::failed(
            "the runtime answered for another number of files",
        ));
    }
    Ok(verdict)
}
