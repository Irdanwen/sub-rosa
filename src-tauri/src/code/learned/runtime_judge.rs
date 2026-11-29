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

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The script the runtime's interpreter runs.
pub const SCRIPT: &str = include_str!("runtime_judge.py");
/// How long the runtime is waited for.
pub const JUDGE_LIMIT: Duration = Duration::from_secs(20);
/// The most the answer may hold.
const MAX_ANSWER_BYTES: u64 = 1024 * 1024;

/// The runtime that will load the file: its interpreter and its source
/// folder (the one that holds `agent/prompt_builder.py`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    pub python: PathBuf,
    pub source: PathBuf,
}

impl Runtime {
    /// The runtime of a `hermes` command the app runs
    /// (`<source>/venv/bin/hermes`), its interpreter beside it.
    #[must_use]
    pub fn of_command(command: &Path) -> Option<Self> {
        let bin = command.parent()?;
        let source = bin.parent()?.parent()?.to_path_buf();
        let python = ["python3", "python", "python.exe"]
            .iter()
            .map(|name| bin.join(name))
            .find(|path| path.exists())?;
        Some(Self { python, source })
    }
}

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

/// Why the runtime gave no verdict: nothing is written then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unjudged {
    /// No runtime is installed, or not where it should be.
    Absent,
    /// It ran and failed, or answered off its shape.
    Failed(String),
    /// It did not answer within [`JUDGE_LIMIT`].
    TimedOut,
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
        .map_err(Unjudged::Failed)?;
    let script = work.join("runtime_judge.py");
    std::fs::write(&script, SCRIPT).map_err(|error| Unjudged::Failed(error.to_string()))?;
    #[cfg(target_os = "macos")]
    let mut command = {
        let real = std::fs::canonicalize(&runtime.python)
            .map_err(|error| Unjudged::Failed(error.to_string()))?;
        let prefix = real
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| Unjudged::Failed("the interpreter has no prefix".into()))?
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
    Ok(command)
}

/// The runtime's verdict on `folder` and on each probe, in order; `None`
/// for the runtime: none is installed.
pub fn judge(
    runtime: Option<&Runtime>,
    folder: &Path,
    probes: &[Probe],
) -> Result<Verdict, Unjudged> {
    judge_within(runtime, folder, probes, JUDGE_LIMIT)
}

/// [`judge`], waiting `limit` at most.
pub fn judge_within(
    runtime: Option<&Runtime>,
    folder: &Path,
    probes: &[Probe],
    limit: Duration,
) -> Result<Verdict, Unjudged> {
    let runtime = runtime.ok_or(Unjudged::Absent)?;
    if !runtime.python.is_file()
        || !runtime
            .source
            .join("agent")
            .join("prompt_builder.py")
            .is_file()
    {
        return Err(Unjudged::Absent);
    }
    let folder =
        std::fs::canonicalize(folder).map_err(|error| Unjudged::Failed(error.to_string()))?;
    let base = std::fs::canonicalize(std::env::temp_dir())
        .map_err(|error| Unjudged::Failed(error.to_string()))?;
    let work = Work(base.join(format!(
        "subrosa-judge-{}",
        crate::code::egress_proxy::random_hex(8)
    )));
    let fail = |error: std::io::Error| Unjudged::Failed(error.to_string());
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
            Unjudged::Failed(error.to_string())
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
        return Err(Unjudged::Failed(format!(
            "the runtime ended with {}: {tail}",
            output.status
        )));
    }
    let verdict: Verdict = serde_json::from_slice(&output.stdout)
        .map_err(|error| Unjudged::Failed(format!("the runtime's answer: {error}")))?;
    if verdict.after.len() != probes.len() {
        return Err(Unjudged::Failed(
            "the runtime answered for another number of files".into(),
        ));
    }
    Ok(verdict)
}
