//! `subrosa-code acp`: Sub Rosa as an ACP agent for an editor (lot C8.7,
//! ADR-0142, docs/code/acp-engine.md).
//!
//! An editor (Zed, a JetBrains IDE) starts this command and speaks the
//! Agent Client Protocol to it on stdio. Each `session/new` starts a
//! process of its own (`__acp-session`, [`session`]) with the environment
//! of a CLI run around the runtime's own ACP server: the runtime's ACP
//! server shares `os.environ` between its sessions, so no two sessions
//! ever share one. The facade ([`facade`]) relays each session's lines to
//! that session alone, reads the folder's trust from the CLI's answers,
//! keeps auto mode off, and answers an approval itself, out loud, before
//! the runtime would refuse it in silence. What the engine decides is
//! [`policy`], pure.
//!
//! `subrosa-code trust` is where a folder is approved from a terminal: an
//! approval never comes through ACP.

pub(super) mod args;
mod facade;
pub(crate) mod policy;
mod session;
mod spend;

// Unix: its fake sessions run in process groups (lot X1).
#[cfg(test)]
#[cfg(unix)]
mod facade_tests;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) use session::backend_record;

use self::args::{AcpArgs, SessionArgs, TrustArgs};
use super::run::{default_data_dir, EXIT_COMPLETED, EXIT_FAILED, EXIT_USAGE};
use crate::hermes_bridge::headless;

/// How long a session's process gets to stop on its own once its input
/// closed, before its group is stopped by its pid.
const STOP_GRACE: Duration = Duration::from_secs(60);

fn data_dir_of(given: Option<&Path>) -> Result<PathBuf, String> {
    let data_dir = given
        .map(Path::to_path_buf)
        .or_else(default_data_dir)
        .ok_or("The app's data folder cannot be found here; pass --data-dir.")?;
    headless::checked_data_dir(&data_dir, None)
}

fn runtime() -> Option<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| eprintln!("The async runtime could not start: {error}"))
        .ok()
}

/// `subrosa-code acp`. Its stdout is the protocol's: everything else goes
/// to stderr.
pub(super) fn serve_main(args: &AcpArgs) -> i32 {
    // Not yet on Windows (ADR-0142 addendum): no jail, no network filter,
    // and the session's process is started and stopped the Unix way.
    if cfg!(not(unix)) {
        eprintln!("Sub Rosa as an editor's agent is not available on Windows yet.");
        return EXIT_FAILED;
    }
    let data_dir = match data_dir_of(args.data_dir.as_deref()) {
        Ok(data_dir) => data_dir,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    if let Some(config_dir) = super::run::default_config_dir() {
        crate::i18n::load_from_config_dir(&config_dir);
    }
    // Before the async runtime starts any thread (`take_env_key`): a dev
    // key, handed to each session's process alone.
    let key = super::run::take_env_key();
    // What sessions that died left behind (B5): only what no process holds.
    for id in session::sweep_leftovers(&data_dir) {
        eprintln!("Removed what the ended editor session {id} left behind.");
    }
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("This program's own path cannot be read.");
        return EXIT_FAILED;
    };
    let spawner = ProcessSpawner {
        exe,
        data_dir: data_dir.clone(),
        model: args.model.clone(),
        budget_usd: args.budget_usd,
        key,
    };
    let config = facade::Config {
        data_dir,
        sandboxed: headless::sandbox_available(),
        approval_deadline: policy::APPROVAL_DEADLINE,
        handshake: policy::HANDSHAKE,
        cancel_grace: facade::CANCEL_GRACE,
    };
    let Some(runtime) = runtime() else {
        return EXIT_FAILED;
    };
    runtime.block_on(facade::run(
        std::io::stdin(),
        std::io::stdout(),
        &spawner,
        &config,
    ))
}

/// `__acp-session`.
pub(super) fn session_main(args: SessionArgs) -> i32 {
    let key = super::run::take_env_key();
    if let Some(config_dir) = super::run::default_config_dir() {
        crate::i18n::load_from_config_dir(&config_dir);
    }
    let Some(runtime) = runtime() else {
        return EXIT_FAILED;
    };
    runtime.block_on(session::run(args, key))
}

/// `subrosa-code trust <folder>`: shows where the folder stands, and with
/// `--fingerprint` keeps the person's answer for exactly that content in
/// the CLI's answers (the file `run` and `acp` read).
pub(super) fn trust_main(args: &TrustArgs) -> i32 {
    let data_dir = match data_dir_of(args.data_dir.as_deref()) {
        Ok(data_dir) => data_dir,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    let dir = match crate::hermes_working_dir::validate_working_dir_at(
        &args.dir.to_string_lossy(),
        Some(&data_dir),
    ) {
        Ok(valid) => valid.path,
        Err(error) => {
            eprintln!("{}", error.message);
            return EXIT_USAGE;
        }
    };
    let store = facade::cli_trust_store(&data_dir);
    let status = match &args.fingerprint {
        None => crate::code::trust::status_with(&dir, Some(&store)),
        Some(fingerprint) => {
            let choice = if args.read_only {
                crate::code::trust::Choice::ReadOnly
            } else {
                crate::code::trust::Choice::Trusted
            };
            if let Some(parent) = store.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match crate::code::trust::decide_with(&dir, &store, fingerprint, choice) {
                Ok(status) => status,
                Err(message) => {
                    eprintln!("The folder was not answered for: {message}.");
                    return EXIT_FAILED;
                }
            }
        }
    };
    let line = serde_json::json!({
        "folder": status.folder,
        "state": status.state,
        "fingerprint": status.inventory.fingerprint,
        "brings": status.inventory.instruction_labels(),
        "incomplete": status.inventory.incomplete.is_some(),
    });
    let _ = writeln!(std::io::stdout().lock(), "{line}");
    if args.fingerprint.is_none() && status.state != crate::code::trust::State::Trusted {
        eprintln!(
            "To trust this folder as it is now, run: subrosa-code trust {} --fingerprint {}",
            dir.display(),
            status.inventory.fingerprint
        );
    }
    EXIT_COMPLETED
}

/// Starts each session as this program's `__acp-session`, in a process
/// group of its own, its diagnostics in its own log.
struct ProcessSpawner {
    exe: PathBuf,
    data_dir: PathBuf,
    model: String,
    budget_usd: f64,
    /// The dev key the facade was given (`SUBROSA_DEV_API_KEY`), if any.
    key: Option<crate::redacted::Redacted<String>>,
}

impl facade::Spawner for ProcessSpawner {
    fn spawn(&self, spec: &facade::SessionSpec) -> Result<facade::Spawned, String> {
        let mut command = Command::new(&self.exe);
        command
            .arg(args::SESSION_COMMAND)
            .arg("--id")
            .arg(&spec.id)
            .arg("--dir")
            .arg(&spec.dir)
            .arg("--model")
            .arg(&self.model)
            .arg("--budget")
            .arg(self.budget_usd.to_string())
            .arg("--data-dir")
            .arg(&self.data_dir)
            .arg("--spent")
            .arg(spec.spent_usd.to_string());
        if spec.read_only {
            command.arg("--read-only");
        }
        // Nothing credential-shaped from the editor's environment: the
        // session reads its key from Sub Rosa's own store.
        crate::child_env::scrub(&mut command);
        if let Some(key) = &self.key {
            command.env(super::run::KEY_ENV, key.expose_str());
        }
        // Its log is opened by the session's process itself, once it holds
        // its lock (N8): a sweep of another facade never meets it before.
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("The session's process could not start: {error}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The session's process has no pipes.".into());
        };
        Ok(facade::Spawned {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            process: Box::new(ChildProcess(Some(child))),
        })
    }
}

/// A session's process: stopped by its exact pid, never by a pattern.
pub(crate) struct ChildProcess(pub Option<Child>);

impl facade::SessionProcess for ChildProcess {
    fn pid(&self) -> Option<u32> {
        self.0.as_ref().map(Child::id)
    }

    fn stop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let deadline = Instant::now() + STOP_GRACE;
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if matches!(child.try_wait(), Ok(None)) {
            // Its own group, which it leads (`process_group(0)`): the
            // exact id it was started with, never a pattern, never the
            // reaper (its jail has its own watch).
            #[cfg(unix)]
            if let Ok(group) = libc::pid_t::try_from(child.id()) {
                if group > 1 {
                    // SAFETY: killpg(2) on the group this process created.
                    unsafe {
                        libc::killpg(group, libc::SIGKILL);
                    }
                }
            }
            let _ = child.kill();
        }
        let _ = child.wait();
    }
}
