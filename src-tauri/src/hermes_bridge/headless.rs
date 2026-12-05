//! The agent runtime without the app (ADR-0123).
//!
//! The headless code CLI (`subrosa-code`, `crate::code::cli`) runs Hermes the
//! way the app does, minus a window and an `AppHandle`: the same installed
//! runtime, the same rendered config, the same guard plugin, the same Seatbelt
//! profile, the same isolated environment, and a provider proxy that forwards
//! chat completions through the same code as the app's. What the app reads
//! from its handle (data folder, runtime folder) arrives here as paths.
//!
//! Two things differ on purpose:
//! - The CLI has its own Hermes home (`<data>/code-cli/hermes`): the app
//!   rewrites its `config.yaml` with its own proxy port at every spawn, and a
//!   second writer there would point one runtime at the other's proxy.
//! - The proxy serves only the model listing and chat completions. The notes,
//!   memories, media and connector routes read the app's database through
//!   its handle; a code run has no use for them, and the CLI registers none of
//!   the MCP servers that call them.
//!
//! The app's own spawn calls [`runtime_current`] too. Both jail their
//! runtime with the one profile, `sandbox_profile::build_sandbox_profile`
//! (ADR-0140): the CLI's grants are its own home, its working folder (a
//! build run only) and its ports, so the two paths cannot drift on the jail.

use std::{
    io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
};

use tokio::sync::oneshot;

use crate::domain::types::AppError;

/// Where the CLI keeps what is its own, under the data folder.
pub(crate) const CODE_CLI_DIR: &str = "code-cli";

/// An external engine's process, started as a run (lot C4.3).
pub(crate) mod engine;

/// An editor's session as the runtime's own ACP server (lot C8.7).
pub(crate) mod acp;
/// What an external engine's proxy lets through (lot C4.4).
mod gate;
pub(crate) use gate::EngineGate;
// A code run's recording or replay of its completions (lot C8.8).
mod tap;
#[cfg(target_os = "macos")]
use acp::acp_tmp_section;
pub(crate) use acp::{
    acp_home, acp_id_admissible, AcpLaunch, ACP_HOME_PREFIX, ACP_JAIL_TMP_PARENT,
};
use acp::{acp_jail_tmp_name, check_acp_launch};
use tap::forward_recorded;
pub(crate) use tap::Tap;

/// Toolsets a code run has no use for. Hermes' `coding_context: focus` already
/// narrows the schema in a code workspace; this list covers a folder that is
/// not one yet, and the toolsets that need a person (clarify) or the app
/// (memory, cron, messaging).
///
/// `delegation` is off too, for now (ADR-0123): a delegated subagent's work
/// can outlive the turn that started it, and the CLI stops everything on the
/// turn's last frame, so a subagent would be killed mid-task with nothing said.
/// The Code surface exposes subagents with their own lifecycle (plan P3,
/// C3.3); the app's chat keeps delegation.
const CODE_DISABLED_TOOLSETS: &str = "  disabled_toolsets: [browser, clarify, delegation, memory, session_search, cronjob, image_gen, video_gen, video, tts, computer_use, homeassistant, spotify, kanban, discord, discord_admin, x_search]\n";

/// [`CODE_DISABLED_TOOLSETS`] for a run under the jail (lot C8.1, pass 7):
/// `code_execution` too, whose sandbox binds its socket in `/tmp`, which the
/// jail closes: it could only end in EPERM.
fn code_disabled_toolsets(jailed: bool) -> String {
    if jailed {
        CODE_DISABLED_TOOLSETS.replacen(", x_search]", ", x_search, code_execution]", 1)
    } else {
        CODE_DISABLED_TOOLSETS.to_string()
    }
}

/// What the model is told of `execute_code` under the jail (pass 7).
pub(crate) const NO_EXECUTE_CODE_HINT: &str =
    "The execute_code tool is not available in this sandbox: run scripts with the terminal tool.";

/// What a code run's SOUL.md says after the identity paragraph. The code
/// notes themselves (style by model family, edit format, when to stop) come
/// from `crate::code::prompts`, the source the app's Code mode reads too.
const CODE_SOUL_MD: &str = r#"
This session is a code run started from the command line. No one watches it live and no one can answer a question in the middle of it: work from the request and the folder, make reasonable choices on your own, and say in your final answer what you chose and why.
"#;

/// The plan-mode line appended to the environment notes.
const PLAN_MODE_HINT: &str = "This is a plan run: the working folder is read-only for this session, and the write-jail denies writes inside it. Read the code, then answer with a step-by-step plan; do not try to change files.";

/// Whether the installed runtime under `runtime_dir` is the pinned commit with
/// the fork's patches (`runtime.json`, written by the installer).
pub(super) fn runtime_current(runtime_dir: &Path) -> bool {
    let Ok(metadata) = std::fs::read_to_string(runtime_dir.join("runtime.json")) else {
        return false;
    };
    metadata.contains(&format!(
        r#""commit":"{}""#,
        super::HERMES_AGENT_INSTALL_COMMIT
    )) && metadata.contains(&format!(r#""patches":"{}""#, super::HERMES_MANAGED_PATCHES))
}

/// Writes a rendered profile where `sandbox-exec -f` will read it.
#[cfg(target_os = "macos")]
fn write_profile_file(profile_path: &Path, profile: &str) -> Option<PathBuf> {
    if std::fs::create_dir_all(profile_path.parent()?).is_err() {
        return None;
    }
    match std::fs::write(profile_path, profile) {
        Ok(()) => Some(profile_path.to_path_buf()),
        Err(error) => {
            eprintln!("Could not write Hermes sandbox profile, spawning unsandboxed: {error}");
            None
        }
    }
}

/// Whether a sandboxed spawn engages the jail on this machine: macOS, with
/// `sandbox-exec`, and the escape hatch not set.
pub(crate) fn sandbox_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        !super::env_flag_enabled(super::JUNE_HERMES_DISABLE_SANDBOX_ENV)
            && Path::new(super::SANDBOX_EXEC_PATH).exists()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// The runtime the app installed under `data_dir`, or the developer override.
/// The CLI never installs one: a missing or stale runtime is an error that
/// says how to get one.
pub(crate) fn runtime_command(data_dir: &Path) -> Result<PathBuf, AppError> {
    if let Ok(command) = std::env::var(super::JUNE_HERMES_COMMAND_ENV) {
        let command = command.trim();
        if !command.is_empty() {
            return Ok(PathBuf::from(command));
        }
    }
    let runtime_dir = data_dir.join("hermes-runtime");
    let command = super::hermes_venv_command(&runtime_dir.join("hermes-agent").join("venv"));
    if command.exists() && runtime_current(&runtime_dir) {
        return Ok(command);
    }
    Err(AppError::new(
        "hermes_runtime_missing",
        format!(
            "The agent runtime is not installed in {}, or it is not the version this build pins. Open Sub Rosa once so it installs it, or point --data-dir at the app's data folder.",
            data_dir.display()
        ),
    ))
}

/// The runtime the app would run now, as it stands: the developer's
/// override, the bundled runtime, or the managed one when it is the pinned
/// version, with its layout (`runtime_layout::installed_at`). Never
/// installs nor updates anything. `resolve_hermes_command` launches it, and
/// the learned rules ask it (lot C8.5, fifth pass, E1: one resolution for
/// both, so the runtime asked is the runtime launched).
pub(crate) fn installed_hermes_runtime(
    app: &tauri::AppHandle,
) -> Option<super::runtime_layout::Installed> {
    use tauri::Manager as _;
    let command = std::env::var(super::JUNE_HERMES_COMMAND_ENV).ok();
    let resources = app.path().resource_dir().ok();
    let data = crate::app_paths::app_data_dir(app).ok();
    super::runtime_layout::installed_at(command.as_deref(), resources.as_deref(), data.as_deref())
}

/// The agent runtime this build pins: its commit and its patches (a code
/// bundle's print of the environment, lot C8.8).
pub(crate) fn runtime_pin() -> String {
    format!(
        "hermes {} patches {}",
        super::HERMES_AGENT_INSTALL_COMMIT,
        super::HERMES_MANAGED_PATCHES
    )
}

/// A read-only run (no write grant) must be jailed: the jail is what keeps
/// the folder read-only.
fn require_jail_for_read_only(write_grant: bool, sandboxed: bool) -> Result<(), AppError> {
    if write_grant || sandboxed {
        return Ok(());
    }
    Err(AppError::new(
        "hermes_bridge_sandbox_required",
        "This run must keep the folder read-only, and the macOS write jail could not be set up, so it was not started.",
    ))
}

/// What a headless runtime is started with.
pub(crate) struct HeadlessOptions<'a> {
    pub data_dir: &'a Path,
    /// Validated and canonical (`hermes_working_dir::validate_working_dir_at`).
    pub working_dir: &'a Path,
    /// `false` for a plan run: the folder is not granted to the jail.
    pub write_grant: bool,
    pub model: &'a str,
    pub proxy_port: u16,
    pub proxy_token: &'a str,
    /// Whether the folder's checks are offered (`run_checks`): not to a run
    /// that refuses every approval, where a refused check is the policy's
    /// answer and not the person's (`--approvals deny`).
    pub offer_checks: bool,
    /// `--trust-folder`: the person running the CLI trusts the folder as
    /// it is now (project trust): the answer is kept before the runtime
    /// starts, so it starts as for a trusted folder.
    pub trust_folder: bool,
    /// The run's egress proxy (lot C4.1, ADR-0127): a jailed runtime
    /// reaches the network through it alone. Required under the jail
    /// outside tests: a jailed run without one does not start.
    pub egress: Option<&'a crate::code::egress_proxy::RunProxy>,
    /// The project's checks locked by the jail (lot C8.1: a run in Auto).
    pub lock_checks: bool,
    /// The model's context window when the operator's catalog says it
    /// (lot C4.1, addendum): written to the runtime's config so it never
    /// asks a third party for it.
    pub context_length: Option<i64>,
    /// The run may wait on the phone (lot C6.4): its process holds the
    /// approvals desk and the desk has an accepted key. Its runtime then
    /// waits as a supervised run's waits (`HERMES_APPROVALS_SUPERVISED`).
    pub supervised: bool,
    /// An editor's session (lot C8.7, ADR-0142): the runtime is started as
    /// an ACP server on its pipes, in a home and a jail temp folder of its
    /// own, rather than as the dashboard in the CLI's home.
    pub acp: Option<AcpLaunch<'a>>,
    /// The runtime is a team's (lot C7.6, pass 2): its command is marked
    /// before it starts, so every session it has without a role gets the
    /// strictest, and the session the app opens for a role is bound to that
    /// role (`code::team::guard`). A runtime that cannot be marked does not
    /// start.
    pub team: bool,
    /// The runtime the app resolved (its bundled one, or the managed one at
    /// the pin), when it is not the one the command line reads under the
    /// data folder (lot C7.6, pass 2: the app as shipped carries Hermes in
    /// its bundle, and a team's turn runs on what a chat in Code mode runs
    /// on).
    pub runtime: Option<RuntimeChoice>,
}

/// A runtime the app resolved: the command it launches and the folder that
/// holds `hermes-agent` (the jail reads it, the update check is read from
/// it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuntimeChoice {
    pub command: PathBuf,
    pub root: PathBuf,
}

/// The runtime the app would run now, as a [`RuntimeChoice`]: what
/// `resolve_hermes_command` launches before it installs anything. `None`
/// when the app has none (nothing is ever installed here).
pub(crate) fn runtime_choice(app: &tauri::AppHandle) -> Option<RuntimeChoice> {
    let installed = installed_hermes_runtime(app)?;
    let layout = installed.layout?;
    let root = layout.source.parent()?.to_path_buf();
    Some(RuntimeChoice {
        command: installed.command,
        root,
    })
}

/// Takes the checks server's working folder away from a runtime that is not
/// offered the checks: the server then lists no tool.
fn offer_checks(cmd: &mut Command, offer: bool) {
    if !offer {
        cmd.env_remove(crate::code::toolchain::FOLDER_ENV);
    }
}

/// The code service's name for the spawn `cmd` was prepared for, or the
/// refusal of a code runtime that has none (L248): without coordinates its
/// plugin could run no rule and record no step, so it does not start.
fn followed_spawn(cmd: &Command) -> Result<String, AppError> {
    crate::code::service::spawn_named(cmd).ok_or_else(|| {
        AppError::new(
            "code_rules_not_armed",
            crate::code::service::unarmed_reason(),
        )
    })
}

/// A running headless runtime. Dropping it reaps the whole process group.
pub(crate) struct HeadlessRuntime {
    child: Option<Child>,
    /// An ACP runtime's stdin and stdout (lot C8.7), taken once.
    pipes: Option<(std::process::ChildStdin, std::process::ChildStdout)>,
    pub port: u16,
    pub token: String,
    pub sandboxed: bool,
    /// The jail mark its processes carry, when it is jailed.
    mark: Option<String>,
    /// The code service's name for this spawn: its plugin presents itself
    /// under it (`service::await_armed`).
    spawn: String,
    /// The app's data folder, where a jailed run's kept tool outputs are
    /// copied before its folders go (L307).
    data_dir: PathBuf,
    /// Whether this runtime is a team's (`HeadlessOptions::team`): the team's
    /// guard knows it by `spawn`.
    team: bool,
}

impl HeadlessRuntime {
    /// The code service's name for this runtime's spawn (L248).
    pub(crate) fn spawn_name(&self) -> &str {
        &self.spawn
    }

    /// The spawn the team's guard knows this runtime by, when it is a team's.
    pub(crate) fn team_spawn(&self) -> Option<&str> {
        self.team.then_some(self.spawn.as_str())
    }

    /// The gateway socket's path and query, for `agent_browser::ws::connect`.
    pub(crate) fn gateway_path(&self) -> String {
        format!("/api/ws?token={}", urlencoding::encode(&self.token))
    }

    /// The jail mark its processes carry, when it is jailed: recorded by the
    /// CLI, so a crashed run's leftovers are found at the next run.
    pub(crate) fn jail_mark(&self) -> Option<&str> {
        self.mark.as_deref()
    }

    /// An ACP runtime's stdin and stdout (lot C8.7), taken once.
    pub(crate) fn take_pipes(
        &mut self,
    ) -> Option<(std::process::ChildStdin, std::process::ChildStdout)> {
        self.pipes.take()
    }

    /// The runtime's pid, which is also its process group's id.
    pub(crate) fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Tests only: registers the runtime's session with the reaper's test
    /// barrier (`jail_reaper_gate`), as a test that started it itself, so
    /// the reaper may stop what runs in it at shutdown.
    #[cfg(all(test, unix))]
    pub(crate) fn test_owns_its_session(&self) {
        if let Some(pid) = self.pid() {
            super::jail_reaper_gate::created_session(pid);
        }
    }

    /// Tests only, right before `shutdown`: also registers with the
    /// barrier the session and the group of every process descending from
    /// the runtime (its MCP servers may start their own), all of them the
    /// test's own runtime started. One started after this call is still
    /// refused by the barrier, and fails the test.
    #[cfg(all(test, unix))]
    pub(crate) fn test_owns_its_tree(&self) {
        let Some(leader) = self.pid() else {
            return;
        };
        super::jail_reaper_gate::created_session(leader);
        let Ok(listed) = Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid="])
            .output()
        else {
            return;
        };
        let pairs: Vec<(u32, u32)> = String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
            })
            .collect();
        let mut tree = vec![leader];
        let mut index = 0;
        while index < tree.len() {
            let parent = tree[index];
            tree.extend(
                pairs
                    .iter()
                    .filter(|(_, ppid)| *ppid == parent)
                    .map(|(pid, _)| *pid),
            );
            index += 1;
        }
        for &pid in &tree {
            super::jail_reaper_gate::created_process(pid);
            // SAFETY: getsid(2) and getpgid(2) only read.
            let (session, group) = unsafe {
                (
                    libc::getsid(pid as libc::pid_t),
                    libc::getpgid(pid as libc::pid_t),
                )
            };
            // Only a session or a group the tree leads itself: never the
            // test's own (a child left in it would otherwise open the
            // terminal's processes to the reaper).
            for id in [session, group] {
                if id > 1 && tree.contains(&(id as u32)) {
                    super::jail_reaper_gate::created_session(id as u32);
                }
            }
        }
    }

    /// Stops the runtime and every process it started.
    pub(crate) fn shutdown(&mut self) {
        if let Some(mut child) = self.child.take() {
            super::kill_process_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
            // The run's temp and scratch folders go with it (lot C8.1, pass
            // 5), the proxy token its shell snapshot holds included.
            if self.sandboxed {
                // What the run kept in files is the person's to read after
                // it: copied out of the folder that is about to go (L307).
                let name = super::sandbox_profile::cli_jail_tmp_name();
                let tmp = super::sandbox_profile::runs_root_real().join(&name);
                // Said with `writeln!`, never `eprintln!`: a closed error
                // stream must not panic in a drop.
                for sentence in
                    crate::code::guard::output_keep::keep(&tmp, &self.data_dir).sentences()
                {
                    use std::io::Write as _;
                    let _ = writeln!(std::io::stderr(), "{sentence}");
                }
                super::sandbox_profile::remove_run_folders(
                    &super::sandbox_profile::cli_jail_tmp_name(),
                );
            }
        }
    }
}

impl Drop for HeadlessRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// Tests only: the marks a sweep was asked for, on this thread.
#[cfg(test)]
thread_local! {
    pub(crate) static REAPED_MARKS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// What the jail of a CLI runtime of an earlier run left behind, by its
/// mark (`jail_reaper::reap_an_earlier_run`, the belt's floor its birth).
pub(crate) fn reap_an_earlier_run(mark: &str) {
    #[cfg(test)]
    REAPED_MARKS.with(|marks| marks.borrow_mut().push(mark.to_string()));
    #[cfg(unix)]
    super::jail_reaper::reap_an_earlier_run(Some(mark));
    #[cfg(not(unix))]
    let _ = mark;
}

/// Where a CLI run keeps the marks of its jail's failed sweeps (its records'
/// folder), for the next run to sweep again before its runtime starts.
pub(crate) fn keep_failed_marks_in(dir: &std::path::Path) {
    #[cfg(target_os = "macos")]
    super::jail_reaper::keep_failed_marks_in(dir);
    #[cfg(not(target_os = "macos"))]
    let _ = dir;
}

/// From now on, the jail's sweeps of this process take only their own
/// run's orphans (an editor session's process and its watch, lot C8.7).
pub(crate) fn take_only_own_runs() {
    super::jail_reaper::take_only_own_runs();
}

/// The reaper's decision for an orphan of the jail (pure, for the tests
/// of an editor session's sweep).
#[cfg(test)]
pub(crate) fn owns_orphan_for_tests(own: bool, own_only: bool, other_live: bool) -> bool {
    super::jail_reaper::owns_orphan(own, own_only, || other_live)
}

/// SIGKILL to the process group `pid` leads (a child spawned with
/// `process_group(0)`); on Windows, the tree it leads (lot X1).
pub(crate) fn kill_group(pid: u32) {
    super::kill_process_group(pid);
}

/// The Hermes home of the code CLI under `data_dir`.
pub(crate) fn code_hermes_home(data_dir: &Path) -> PathBuf {
    data_dir.join(CODE_CLI_DIR).join("hermes")
}

/// The runtime's smallest context window (`MINIMUM_CONTEXT_LENGTH` of the
/// pinned runtime's `agent/model_metadata.py`).
const MIN_CONTEXT_LENGTH: i64 = 64_000;

/// The mark a runtime's command carries when its environment is the closed
/// list: the folder's commands it runs are given that list too
/// (`jailed_run::Launch`). Read on the app's own command, never in the jail.
pub(crate) const ENV_CLOSED_MARK: &str = "SUBROSA_ENV_CLOSED";

/// What of the person's environment the runtime itself needs beyond the
/// closed list, named one by one: the shell its terminal opens.
const RUNTIME_NEEDS: &[&str] = &["SHELL"];

/// Makes `cmd`'s environment a closed list (ADR-0127 addendum, D8): the
/// person's environment is cleared, `child_env::closed` gives who they are,
/// their locale, terminal and temp folder, `RUNTIME_NEEDS` add what the
/// runtime needs, and everything the app itself set on `cmd` (its home, the
/// toolchain's `PATH`, the run's proxy and the person's declared variables)
/// is put back. Nothing else enters, whatever its name.
fn close_the_environment(cmd: &mut Command) {
    close_the_environment_from(cmd, std::env::vars_os());
}

/// The same, `person` being the environment the run would inherit.
pub(crate) fn close_the_environment_from(
    cmd: &mut Command,
    person: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) {
    let set: Vec<(std::ffi::OsString, std::ffi::OsString)> = cmd
        .get_envs()
        .filter_map(|(name, value)| value.map(|value| (name.to_os_string(), value.to_os_string())))
        .collect();
    let person: Vec<(std::ffi::OsString, std::ffi::OsString)> = person.collect();
    cmd.env_clear();
    for (name, value) in crate::child_env::closed_from(person.iter().cloned()) {
        cmd.env(name, value);
    }
    for need in RUNTIME_NEEDS {
        let found = person
            .iter()
            .find(|(name, _)| name == std::ffi::OsStr::new(need))
            .and_then(|(_, value)| value.to_str())
            .filter(|value| !crate::child_env::holds_provider_key(value));
        if let Some(value) = found {
            cmd.env(need, value);
        }
    }
    for (name, value) in set {
        cmd.env(name, value);
    }
    cmd.env(ENV_CLOSED_MARK, "1");
}

/// The pinned runtime's version, read from its source (`__version__` in
/// `hermes_cli/__init__.py`).
fn runtime_version(data_dir: &Path, root: Option<&Path>) -> Option<String> {
    // The app's install (or the runtime the app resolved), else the bundle
    // the developer override names (`<bundle>/bin/hermes`, the runtime of a
    // server, lot C6.4).
    let source = std::fs::read_to_string(
        root.map_or_else(|| data_dir.join("hermes-runtime"), Path::to_path_buf)
            .join("hermes-agent/hermes_cli/__init__.py"),
    )
    .ok()
    .or_else(|| {
        let command = std::env::var_os(super::JUNE_HERMES_COMMAND_ENV)?;
        let bundle = Path::new(&command).parent()?.parent()?;
        std::fs::read_to_string(bundle.join("hermes-agent/hermes_cli/__init__.py")).ok()
    })?;
    let line = source
        .lines()
        .find(|line| line.trim_start().starts_with("__version__"))?;
    let version = line.split('"').nth(1)?;
    (!version.is_empty() && version.len() < 32).then(|| version.to_string())
}

/// Writes `$HERMES_HOME/.update_check` as the runtime writes it after a
/// check that found it up to date, dated now: the runtime reads it instead
/// of asking PyPI. Without the version, nothing is written (the runtime then
/// asks, the proxy refuses, and the ledger shows it).
pub(super) fn write_update_check(data_dir: &Path, hermes_home: &Path) {
    write_update_check_of(data_dir, None, hermes_home);
}

/// [`write_update_check`] for the runtime at `root` when it is not the one
/// under the data folder.
fn write_update_check_of(data_dir: &Path, root: Option<&Path>, hermes_home: &Path) {
    let Some(version) = runtime_version(data_dir, root) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .unwrap_or_default();
    let body = serde_json::json!({ "ts": now, "behind": 0, "rev": null, "ver": version });
    let _ = super::home_prep::write_owned(&hermes_home.join(".update_check"), &body.to_string());
}

/// Writes the home's config, guard and soul, then spawns the dashboard (whose
/// `/api/ws` is the gateway) in the working folder and waits for it.
pub(crate) async fn start_runtime(
    options: HeadlessOptions<'_>,
) -> Result<HeadlessRuntime, AppError> {
    if let Some(acp) = &options.acp {
        check_acp_launch(options.data_dir, acp)?;
    }
    let hermes_home = options.acp.as_ref().map_or_else(
        || code_hermes_home(options.data_dir),
        |acp| acp.home.to_path_buf(),
    );
    std::fs::create_dir_all(hermes_home.join("workspace"))
        .map_err(|error| AppError::new("hermes_bridge_home_failed", error.to_string()))?;
    let command = match &options.runtime {
        Some(runtime) => runtime.command.clone(),
        None => runtime_command(options.data_dir)?,
    };
    // The code tools' server and the checks server (lot C1.5), beside the
    // CLI's profile and outside the home, in a folder the jail cannot
    // write, so a run cannot rewrite what its runtime spawns next time.
    let mcp_dir = options.data_dir.join(CODE_CLI_DIR).join("mcp");
    let python = super::hermes_python_command(&command.to_string_lossy());
    let code_mcp = crate::code::structure::mcp::write_script(&mcp_dir)
        .map(|script| crate::code::structure::mcp::entry(&python, &script))
        .map_err(|error| AppError::new("hermes_bridge_config_failed", error.to_string()))?;
    // The folder's trust, asked before anything is written (lot C3.2): it
    // decides the language servers and how git runs for this runtime. The
    // CLI keeps its answers beside its home, and writes one only for
    // `--trust-folder`.
    // The CLI's own answers, whichever home the runtime has (an editor
    // session's is beside the CLI's, lot C8.7).
    let trust_store = code_hermes_home(options.data_dir)
        .parent()
        .map(|dir| dir.join(crate::code::trust::store::FILE_NAME));
    if options.trust_folder {
        let store = trust_store.as_deref().ok_or_else(|| {
            AppError::new("hermes_bridge_home_failed", "The CLI's folder is unknown.")
        })?;
        let status = crate::code::trust::status_with(options.working_dir, Some(store));
        crate::code::trust::decide_with(
            options.working_dir,
            store,
            &status.inventory.fingerprint,
            crate::code::trust::Choice::Trusted,
        )
        .map_err(|message| {
            AppError::new(
                "code_project_trust_refused",
                format!("The folder cannot be trusted: {message}."),
            )
        })?;
    }
    let folder_status =
        crate::code::trust::status_with(options.working_dir, trust_store.as_deref());
    let folder_trusted = folder_status.state == crate::code::trust::State::Trusted;
    let checks_entry = crate::code::checks::mcp::install(&mcp_dir)
        .map(|script| crate::code::checks::mcp::entry(&python, &script))
        .map_err(|error| AppError::new("hermes_bridge_config_failed", error.to_string()))?;
    // Written new, never through what is in its place (ADR-0140): the home
    // was the jail's to write before, so a link may wait there.
    super::home_prep::write_owned(
        &hermes_home.join("config.yaml"),
        &crate::code::trust::runtime::shaped(
            &super::provider_proxy::with_home_header(
                &render_code_config(
                    options.model,
                    options.context_length,
                    options.proxy_port,
                    options.proxy_token,
                    &code_mcp,
                    &checks_entry,
                    options.supervised,
                    sandbox_available(),
                ),
                &hermes_home,
            ),
            &hermes_home,
            folder_trusted,
        ),
    )
    .map_err(|error| AppError::new("hermes_bridge_config_failed", error.to_string()))?;
    super::guard::install_headless(&hermes_home)?;
    // The home's folders, its `.env` and no sticky profile, as the app's.
    super::home_prep::prepare(&hermes_home)?;
    // A fresh update check, so the runtime never asks PyPI (ADR-0127
    // addendum): it reads this file instead for six hours, and a run's
    // runtime lives less.
    write_update_check_of(
        options.data_dir,
        options
            .runtime
            .as_ref()
            .map(|runtime| runtime.root.as_path()),
        &hermes_home,
    );

    // Picked before the profile: the jail may listen on it and nothing else.
    let port = super::pick_port()?;
    // Third pass (B3): a runtime folder that is not a runtime's (a link to
    // a data folder) is never opened to the jail: no start.
    #[cfg(target_os = "macos")]
    if sandbox_available() {
        let runtime = options.runtime.as_ref().map_or_else(
            || options.data_dir.join("hermes-runtime"),
            |runtime| runtime.root.clone(),
        );
        let runtime = std::fs::canonicalize(&runtime).unwrap_or(runtime);
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        if !super::sandbox_profile::runtime_dir_admissible(&home, &runtime) {
            return Err(AppError::new(
                "code_runtime_folder_refused",
                "The runtime's folder is not a runtime's, so the run did not start.",
            ));
        }
    }
    let sandbox_profile = if sandbox_available() {
        write_sandbox_profile_for_cli(&options, &hermes_home, port)
    } else {
        None
    };
    let sandboxed = sandbox_profile.is_some();
    // A jailed run's network is its proxy's (lot C4.1): none, no start.
    if sandboxed && options.egress.is_none() && !cfg!(test) {
        return Err(AppError::new(
            "code_egress_missing",
            "The run's network filter is not open, so the run did not start.",
        ));
    }
    // A run without the folder grant (plan mode) is read-only only because of
    // the jail: if the profile could not be written, refuse to start rather
    // than spawn an agent that can write the folder after all.
    require_jail_for_read_only(options.write_grant, sandboxed)?;
    super::home_prep::write_owned(
        &hermes_home.join("SOUL.md"),
        &render_code_soul(
            sandboxed,
            options.model,
            !options.write_grant,
            // The note on a folder not trusted, as the app's Code mode gives
            // it (fourth pass: the CLI's runs had none).
            (!folder_trusted)
                .then(|| cli_note(&folder_status.inventory.instruction_labels()))
                .as_deref(),
        ),
    )
    .map_err(|error| AppError::new("hermes_bridge_soul_failed", error.to_string()))?;

    let token = super::random_token();
    let port_string = port.to_string();
    let hermes_args: Vec<&str> = if options.acp.is_some() {
        acp::runtime_args().to_vec()
    } else {
        super::dashboard_args(&port_string).to_vec()
    };
    // Its profile names its run (ADR-0140, eleventh pass).
    let jail_mark = sandboxed.then(super::jail_reaper::new_mark);
    let mut cmd = match (&sandbox_profile, &jail_mark) {
        (Some(profile), Some(mark)) => {
            let mut cmd = Command::new(super::SANDBOX_EXEC_PATH);
            cmd.args(super::jail_reaper::run_args(mark))
                .arg("-f")
                .arg(profile)
                .arg(&command)
                .args(hermes_args);
            cmd
        }
        _ => {
            let mut cmd = Command::new(&command);
            cmd.args(hermes_args);
            cmd
        }
    };
    match (
        super::open_dashboard_log(&hermes_home),
        options.acp.is_some(),
    ) {
        // An ACP runtime speaks on its pipes; its diagnostics go to the log.
        (log, true) => {
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
            cmd.stderr(log.map_or_else(Stdio::null, |(_, err)| Stdio::from(err)));
        }
        (Some((out, err)), false) => {
            cmd.stdin(Stdio::null()).stdout(out).stderr(err);
        }
        (None, false) => {
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
    }
    let hint = environment_hint(sandboxed, options.write_grant, options.working_dir);
    // The run's own scratch folder (lot C8.1, pass 5), when it is jailed and
    // may write.
    let workdir = (sandboxed && options.write_grant)
        .then(|| {
            super::sandbox_profile::jail_tmp_named_for_env(
                &super::sandbox_profile::cli_jail_tmp_name(),
            )
            .and_then(|tmp| super::sandbox_profile::run_workdir_for(&tmp))
        })
        .flatten();
    let hint = if sandboxed && options.write_grant {
        super::sandbox_profile::with_workdir_hint(hint, workdir.as_deref())
    } else {
        hint
    };
    // Pass 8: the runtime's verification nudge names the same folder (the
    // code plugin wraps it), never the runtime's TMPDIR.
    if let Some(workdir) = &workdir {
        cmd.env("SUBROSA_RUN_WORKDIR", workdir);
    }
    // Pass 7: under the jail, `execute_code` is withdrawn, and said. Pass 8:
    // said on the same condition the configuration withdraws it on
    // (`sandbox_available()`), so it is never withdrawn unsaid.
    let hint = if sandbox_available() {
        Some(match hint {
            Some(hint) => format!("{hint} {NO_EXECUTE_CODE_HINT}"),
            None => NO_EXECUTE_CODE_HINT.to_string(),
        })
    } else {
        hint
    };
    super::apply_isolated_hermes_env(&mut cmd, &hermes_home, &token, hint.as_deref());
    // A team's runtime is marked AFTER the service named its spawn
    // (`apply_env`, just above), and before anything is judged by it: a
    // runtime the guard cannot know does not start (lot C7.6, pass 2).
    let team = team_mark(options.team, &mut cmd)?.is_some();
    // The app's toolchain environment (ADR-0125): same PATH, caches, target.
    crate::code::toolchain::apply_runtime_env(&mut cmd, &hermes_home, Some(options.working_dir));
    // The run's proxy for every protocol, and each masked credential's
    // stand-in in place of its value (lot C4.1): after the isolation above,
    // which removed the person's own proxy variables.
    if let Some(egress) = options.egress {
        for (name, value) in egress.env() {
            cmd.env(name, value);
        }
    }
    offer_checks(&mut cmd, options.offer_checks);
    // The app's venv is read-only to a code run (see `cli_sandbox_profile`):
    // no `.pyc` written beside its sources. And no desktop-only tool (the
    // in-app terminal reader) on a runtime no window drives.
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .env_remove("HERMES_DESKTOP");
    // Started in its home, given the folder by `TERMINAL_CWD`, git disarmed
    // in a folder not trusted (lot C3.2, `code::trust::runtime`).
    let spawned = crate::code::trust::runtime::prepare_with(
        &mut cmd,
        &hermes_home,
        Some(options.working_dir),
        Some(&folder_status),
    );
    // Its own session, as the app's runtime: the jail cannot signal the CLI
    // or join its group, and the whole tree goes at shutdown.
    super::sandbox_profile::own_session(&mut cmd);
    // What the jail starts carries its mark, inherits no way to the
    // person's agents and has its own temp folder (ADR-0140, D5 and M1).
    if let Some(mark) = &jail_mark {
        cmd.env(super::jail_reaper::JAIL_MARK_ENV, mark);
        super::sandbox_profile::apply_jail_env(
            &mut cmd,
            super::sandbox_profile::jail_tmp_named_for_env(&jail_tmp_name(&options)).as_deref(),
        );
    }
    // No scanner download at every session (`tirith`, from GitHub): the
    // code rules already judge each command (ADR-0127 addendum).
    cmd.env("TIRITH_ENABLED", "0");
    // A jailed run's environment is a closed list (ADR-0127 addendum, D8).
    if options.egress.is_some() {
        close_the_environment(&mut cmd);
    }
    // A code runtime with no coordinates cannot be followed: its plugin
    // would run no rule and record no step. It does not start (L248).
    let spawn_name = followed_spawn(&cmd)?;
    // The code service learns this runtime's process (ADR-0125 addendum);
    // its run is entered before the spawn (ADR-0140, twelfth pass).
    let (mut child, run) = super::jail_reaper::spawn_in_run(jail_mark.as_deref(), || {
        crate::code::service::spawn(&mut cmd)
    })
    .map_err(|error| {
        AppError::new(
            "hermes_bridge_start_failed",
            format!("Could not start the agent runtime. {error}"),
        )
    })?;
    // `shutdown` reaps what carries the mark with the group.
    if let Some(run) = run {
        run.led_by(child.id());
    }
    crate::code::trust::runtime::remember(&hermes_home, spawned);
    crate::code::toolchain::start_preinstall(&hermes_home, Some(options.working_dir), sandboxed);
    let pipes = match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => Some((stdin, stdout)),
        _ => None,
    };
    let mut runtime = HeadlessRuntime {
        child: Some(child),
        pipes,
        port,
        token,
        sandboxed,
        mark: jail_mark,
        spawn: spawn_name,
        data_dir: options.data_dir.to_path_buf(),
        team,
    };
    // An ACP runtime is ready when it answers `initialize` on its pipes,
    // which its session's process asks.
    if options.acp.is_some() {
        return Ok(runtime);
    }
    let base_url = format!("http://127.0.0.1:{port}");
    if let Err(error) = super::wait_for_hermes(&base_url, &runtime.token).await {
        runtime.shutdown();
        return Err(error);
    }
    // The dashboard answers once its plugins are discovered: a runtime whose
    // code plugin did not load (Hermes logs it and goes on) would run every
    // tool unruled, so it does not stay (L248).
    if let Err(reason) =
        crate::code::service::require_armed(&runtime.spawn, crate::code::service::ARMED_WAIT).await
    {
        runtime.shutdown();
        return Err(AppError::new("code_rules_not_armed", reason));
    }
    Ok(runtime)
}

/// The CLI's profile sits in `<data>/code-cli/`, beside the home it governs
/// and outside it, so the jail cannot reach it.
#[cfg(target_os = "macos")]
fn write_sandbox_profile_for_cli(
    options: &HeadlessOptions<'_>,
    hermes_home: &Path,
    port: u16,
) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    // An editor session's own temp folder, under their parent in the app's
    // root of runs (lots C8.7 and C8.1); a run of the CLI's own temp and
    // scratch folders, emptied at its start (lot C8.1, pass 5): never
    // another run's.
    let jail_tmp = if options.acp.is_some() {
        super::sandbox_profile::create_private_dir(
            &super::sandbox_profile::runs_root_real().join(ACP_JAIL_TMP_PARENT),
        )
        .ok()?;
        super::sandbox_profile::prepare_jail_tmp_named(&jail_tmp_name(options)).ok()?
    } else {
        super::sandbox_profile::fresh_run_folders(&jail_tmp_name(options)).ok()?
    };
    let mut loopback = vec![options.proxy_port, port];
    loopback.extend(super::sandbox_profile::code_service_ports());
    loopback.extend(
        options
            .egress
            .map(crate::code::egress_proxy::RunProxy::port),
    );
    let mut profile = cli_sandbox_profile(
        &CliJail {
            home: &home,
            data_dir: options.data_dir,
            hermes_home,
            working_dir: options.working_dir,
            write_grant: options.write_grant,
            jail_tmp: &jail_tmp,
            runtime_root: options
                .runtime
                .as_ref()
                .map(|runtime| runtime.root.as_path()),
        },
        &loopback,
        &[port],
    );
    // An editor session reads no other session's temp folder (lot C8.7):
    // their parent is closed, its own reopened after.
    if options.acp.is_some() {
        profile.push_str(&acp_tmp_section(&jail_tmp));
    }
    // Last (lot C4.1): nothing outside the machine but through the run's
    // proxy, the run's loopback ports alone allowed again.
    if options.egress.is_some() {
        profile.push_str(&crate::code::egress_proxy::profile::network_section(
            &loopback,
        ));
    }
    // Lot C8.1: a run in Auto has what acts outside it locked, and its
    // dependency folders lent read-only, after all.
    if options.lock_checks {
        profile.push_str(&crate::code::auto::lock::outside_section(
            options.working_dir,
        ));
    }
    let file = options.acp.as_ref().map_or_else(
        || "hermes-sandbox.sb".to_string(),
        |acp| format!("{ACP_HOME_PREFIX}{}.sb", acp.id),
    );
    write_profile_file(&options.data_dir.join(CODE_CLI_DIR).join(file), &profile)
}

/// The jail temp folder's name of a run: the CLI's, or an editor
/// session's own (lot C8.7).
fn jail_tmp_name(options: &HeadlessOptions<'_>) -> String {
    options
        .acp
        .as_ref()
        .map_or_else(super::sandbox_profile::cli_jail_tmp_name, |acp| {
            acp_jail_tmp_name(acp.id)
        })
}

/// The CLI's profile for a build run of `data_dir` on `working_dir` with
/// the run's egress proxy (provider proxy port 1, runtime port 4242), as
/// written to disk, and the loopback ports it should name (lot C4.1's
/// order test).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn cli_profile_with_egress_for_tests(
    data_dir: &Path,
    working_dir: &Path,
    egress: &crate::code::egress_proxy::RunProxy,
) -> Option<(String, Vec<u16>)> {
    cli_profile_for_tests(data_dir, working_dir, egress, false)
}

/// [`cli_profile_with_egress_for_tests`], the project's checks locked when
/// `lock_checks` (a run in Auto: the audit's probe of C8.1, pass 2).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn cli_profile_for_tests(
    data_dir: &Path,
    working_dir: &Path,
    egress: &crate::code::egress_proxy::RunProxy,
    lock_checks: bool,
) -> Option<(String, Vec<u16>)> {
    let options = HeadlessOptions {
        data_dir,
        working_dir,
        write_grant: true,
        model: "m",
        proxy_port: 1,
        proxy_token: "t",
        offer_checks: true,
        trust_folder: false,
        egress: Some(egress),
        lock_checks,
        context_length: None,
        supervised: false,
        acp: None,
        team: false,
        runtime: None,
    };
    let path = write_sandbox_profile_for_cli(&options, &code_hermes_home(data_dir), 4242)?;
    let mut ports = vec![1, 4242, egress.port()];
    ports.extend(super::sandbox_profile::code_service_ports());
    Some((std::fs::read_to_string(path).ok()?, ports))
}

/// The CLI's jail for a runtime of `data_dir` on `working_dir` (write
/// granted, the `loopback` ports open), as a profile's text: what the
/// trust's sieve runs each command under (`code::trust::sieve_tests`).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn cli_jail_profile_for_tests(
    data_dir: &Path,
    working_dir: &Path,
    loopback: &[u16],
) -> Option<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    // The CLI's own run folders (pass 5): this test thread's run.
    let jail_tmp = super::sandbox_profile::prepare_jail_tmp_named(
        &super::sandbox_profile::cli_jail_tmp_name(),
    )
    .ok()?;
    let hermes_home = code_hermes_home(data_dir);
    Some(cli_sandbox_profile(
        &CliJail {
            home: &home,
            data_dir,
            hermes_home: &hermes_home,
            working_dir,
            write_grant: true,
            jail_tmp: &jail_tmp,
            runtime_root: None,
        },
        loopback,
        &[],
    ))
}

/// Who a checks' jail is for (pass 3 of C7.3/C7.4, the separation).
#[derive(Clone, Copy, Debug)]
pub(crate) enum ChecksRole<'a> {
    /// A runner the project's code shares (Cargo, vitest, jest), or a
    /// test of the jail itself.
    Shared,
    /// The runner of separated checks: it reads its own folder (`mirror`:
    /// the checks and the `package.json` files on their way up), never
    /// anything of the project's tree, not even a name or a size (pass 4,
    /// D6), and never the project's own folder. It writes its pipe, never
    /// the project's.
    Runner {
        checks: &'a [String],
        mirror: &'a Path,
    },
    /// The project's own process: it writes only its own folder (`aux/p`)
    /// and its pipe, reads neither the checks nor the runner's folder, and
    /// signals no other process.
    Project { server: &'a Path, mirror: &'a Path },
}

/// The jail a team's adopted checks run in (lot C7.4): the CLI's profile
/// over `run_dir`, a disposable folder of the app's holding the exported
/// tree and the run's own temp folder `jail_tmp` (inside it), no loopback
/// port, and the data folder closed as for every jail (lot C4.1b), the
/// checks' store with it. `run_dir` must sit outside the data folder: the
/// profile's trailing denies would take it back.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn checks_jail_profile(
    data_dir: &Path,
    run_dir: &Path,
    jail_tmp: &Path,
) -> Option<String> {
    checks_jail_profile_for(data_dir, run_dir, jail_tmp, ChecksRole::Shared)
}

/// [`checks_jail_profile`] for one side of the separation.
#[cfg(target_os = "macos")]
pub(crate) fn checks_jail_profile_for(
    data_dir: &Path,
    run_dir: &Path,
    jail_tmp: &Path,
    role: ChecksRole<'_>,
) -> Option<String> {
    use super::sandbox_profile::{sbpl_quote, sbpl_regex_escape};
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let hermes_home = code_hermes_home(data_dir);
    let mut profile = cli_sandbox_profile(
        &CliJail {
            home: &home,
            data_dir,
            hermes_home: &hermes_home,
            working_dir: run_dir,
            write_grant: true,
            jail_tmp,
            runtime_root: None,
        },
        &[],
        &[],
    );
    let run_dir = std::fs::canonicalize(run_dir).unwrap_or_else(|_| run_dir.to_path_buf());
    let tree = run_dir.join("tree");
    let aux = run_dir.join("aux");
    let quoted = |path: &Path| sbpl_quote(&path.to_string_lossy());
    // Pass 3 (N4): the CLI's profile reopens the runtime's state (its
    // cache, workspace, sessions, `state.db`) and the shared temp folders
    // after closing the data folder. A check, and the code it runs, write
    // only the run's own folder (`aux/`: its home, its temp folder, Cargo's
    // target), and Cargo's lock file in the tree; nothing else, the
    // runtime's state included. Last: the last matching rule wins.
    profile.push_str("\n;; A check writes only the run's own folder (C7.3/C7.4, pass 3).\n");
    profile.push_str(&format!(
        "(deny file-write* (require-not (subpath {})))\n",
        quoted(&aux)
    ));
    profile.push_str(
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/tty\"))\n",
    );
    // The exported tree, read-only (pass 2 of C7.3/C7.4): a check, and the
    // builder's code it runs, write only the run's own folders, never the
    // tree they are judged on. Cargo writes one file there, a crate's
    // `Cargo.lock`.
    profile.push_str("\n;; The exported tree: read, never written (C7.3/C7.4, pass 2).\n");
    profile.push_str(&format!("(deny file-write* (subpath {}))\n", quoted(&tree)));
    if matches!(role, ChecksRole::Shared) {
        profile.push_str(&format!(
            "(allow file-write* (regex #\"^{}/(.+/)?Cargo\\.lock$\"))\n",
            sbpl_regex_escape(&tree.to_string_lossy())
        ));
    }
    let project_dir = aux.join("p");
    // Each pipe in a folder of its own, which neither side may create a
    // file in; only its writer writes the pipe, only its reader reads it
    // (pass 4, D6).
    let [(up_dir, up), (down_dir, down)] = crate::council::checks::exec::PIPES;
    let (up_dir, down_dir) = (aux.join(up_dir), aux.join(down_dir));
    let (up, down) = (up_dir.join(up), down_dir.join(down));
    let profiles = [run_dir.join("jail.sb"), run_dir.join("project.sb")];
    // The two temporary folders (pass 5), siblings under `aux/t`, which
    // neither side may change: the runner's (closed to the project) and the
    // project's work folder (both read and write it: a check's `tmp_path`).
    let temporary = aux.join("t");
    let work = aux.join(crate::council::checks::exec::PROJECT_WORK);
    let siblings = format!(
        "(deny file-write* (regex #\"^{}(/[^/]*)?$\"))\n",
        sbpl_regex_escape(&temporary.to_string_lossy())
    );
    let pipes_rules = |writes: &Path, reads: &Path| {
        format!(
            "(deny file-read* file-write* (subpath {}) (subpath {}))\n(allow file-read-metadata (literal {}) (literal {}))\n(allow file-write-data (literal {}))\n(allow file-read-data (literal {}))\n",
            quoted(&up_dir),
            quoted(&down_dir),
            quoted(writes),
            quoted(reads),
            quoted(writes),
            quoted(reads)
        )
    };
    match role {
        ChecksRole::Shared => {}
        ChecksRole::Runner { checks, mirror } => {
            let mirror = std::fs::canonicalize(mirror).unwrap_or_else(|_| mirror.to_path_buf());
            profile.push_str(
                "\n;; The checks' runner reads its own folder: the checks, never the project (passes 3 and 4).\n",
            );
            // Nothing of the tree: neither its files, nor their names, nor
            // their sizes.
            profile.push_str(&format!("(deny file-read* (subpath {}))\n", quoted(&tree)));
            profile.push_str(&format!(
                "(deny file-read* (subpath {}))\n",
                quoted(&mirror)
            ));
            profile.push_str(&format!(
                "(allow file-read* (literal {}) (regex #\"^{}/(.+/)?package\\.json$\") (subpath {})",
                quoted(&mirror),
                sbpl_regex_escape(&mirror.to_string_lossy()),
                quoted(&mirror.join("node_modules"))
            ));
            for check in checks {
                let file = mirror.join(check);
                profile.push_str(&format!(" (literal {})", quoted(&file)));
                let mut parent = file.parent();
                while let Some(dir) = parent {
                    if !dir.starts_with(&mirror) || dir == mirror {
                        break;
                    }
                    profile.push_str(&format!(" (literal {})", quoted(dir)));
                    parent = dir.parent();
                }
            }
            profile.push_str(")\n");
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath {}))\n",
                quoted(&project_dir)
            ));
            profile.push_str(&pipes_rules(&up, &down));
            profile.push_str(&siblings);
            // Pass 9 (B4): nor the run's folder by its names, nor the two
            // profiles.
            profile.push_str(&format!(
                "(deny file-read-data (literal {}))\n(deny file-read* (literal {}) (literal {}))\n",
                quoted(&run_dir),
                quoted(&profiles[0]),
                quoted(&profiles[1])
            ));
        }
        ChecksRole::Project { server, mirror } => {
            let mirror = std::fs::canonicalize(mirror).unwrap_or_else(|_| mirror.to_path_buf());
            profile.push_str(
                "\n;; The project's own process (passes 3 and 4): its folder, its pipe, nothing else.\n",
            );
            profile.push_str(&format!(
                "(deny file-write* (require-not (subpath {})))\n",
                quoted(&project_dir)
            ));
            profile.push_str(
                "(allow file-write* (literal \"/dev/null\") (literal \"/dev/dtracehelper\"))\n",
            );
            profile.push_str(&format!(
                "(deny file-read* (subpath {}) (subpath {}) (literal {}) (literal {}))\n",
                quoted(&aux),
                quoted(&mirror),
                quoted(&profiles[0]),
                quoted(&profiles[1])
            ));
            profile.push_str(&format!(
                "(allow file-read-metadata (literal {}) (literal {}))\n(allow file-read* (subpath {}) (subpath {}) (literal {}))\n(allow file-write* (subpath {}))\n",
                quoted(&aux),
                quoted(&temporary),
                quoted(&project_dir),
                quoted(&work),
                sbpl_quote(&server.to_string_lossy()),
                quoted(&work)
            ));
            profile.push_str(&pipes_rules(&down, &up));
            profile.push_str(&siblings);
            // Pass 9 (B4): nor the run's folder by its names.
            profile.push_str(&format!(
                "(deny file-read-data (literal {}))\n",
                quoted(&run_dir)
            ));
            profile.push_str("(deny signal)\n(allow signal (target self))\n");
        }
    }
    // The run's network (lot C4.1), with no port at all: a check, and the
    // builder's code it runs, reach nothing outside the machine and nothing
    // on it either (pass 2 of C7.3/C7.4). Last: the last matching rule wins.
    profile.push_str(&crate::code::egress_proxy::profile::network_section(&[]));
    Some(profile)
}

/// Off macOS there is no jail: no profile, and nothing runs.
#[cfg(not(target_os = "macos"))]
pub(crate) fn checks_jail_profile_for(
    _data_dir: &Path,
    _run_dir: &Path,
    _jail_tmp: &Path,
    _role: ChecksRole<'_>,
) -> Option<String> {
    None
}

/// Off macOS there is no jail: no profile, and nothing runs.
#[cfg(all(test, not(target_os = "macos")))]
pub(crate) fn checks_jail_profile(
    _data_dir: &Path,
    _run_dir: &Path,
    _jail_tmp: &Path,
) -> Option<String> {
    None
}

/// The run's scratch folder (`sr-wc…`) of the jail
/// [`cli_jail_profile_for_tests`] gives this test thread, made (lot C8.1,
/// pass 10).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn cli_run_workdir_for_tests() -> Option<PathBuf> {
    let jail_tmp = super::sandbox_profile::prepare_jail_tmp_named(
        &super::sandbox_profile::cli_jail_tmp_name(),
    )
    .ok()?;
    super::sandbox_profile::run_workdir_for(&jail_tmp)?
        .canonicalize()
        .ok()
}

/// A runtime home made as the app makes it before a start (its folders,
/// its `.env`), for the trust's sieve.
#[cfg(all(test, unix))]
pub(crate) fn prepare_home_for_tests(hermes_home: &Path) -> Result<(), AppError> {
    super::home_prep::prepare(hermes_home)?;
    super::home_prep::write_owned(&hermes_home.join("SOUL.md"), "You are Sub Rosa.\n")
        .map_err(|error| AppError::new("hermes_bridge_soul_failed", error.to_string()))
}

/// The jail's temp folder as a jailed runtime of the CLI gets it in
/// `TMPDIR`, for the trust's sieve and the project's hooks: this test
/// thread's run folder, the one [`cli_jail_profile_for_tests`] opens (lot
/// C8.1, pass 5: every other run's `sr-j…` folder, the shared `sr-jail`
/// among them, is closed to a CLI run's jail; merge of C8.1).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn jail_tmp_for_tests() -> Option<PathBuf> {
    super::sandbox_profile::jail_tmp_named_for_env(&super::sandbox_profile::cli_jail_tmp_name())
}

/// Where a run of the CLI is jailed.
#[cfg(target_os = "macos")]
struct CliJail<'a> {
    home: &'a Path,
    data_dir: &'a Path,
    hermes_home: &'a Path,
    working_dir: &'a Path,
    write_grant: bool,
    jail_tmp: &'a Path,
    /// The folder of the runtime the run starts when it is not the managed
    /// one under the data folder (the app's bundled runtime, lot C7.6).
    runtime_root: Option<&'a Path>,
}

/// The app's sandboxed profile (ADR-0140) over the CLI's home, with what
/// only the CLI needs:
///
/// - The whole data folder is closed (`closed_homes`): the app's runtime
///   (the venv the app itself executes), its two homes, the step timeline's
///   stores and git's views of the repository (git runs there outside the
///   jail with the configuration they hold), the CLI's own profile and MCP
///   scripts. Only the CLI home's working state is reopened, after it.
/// - A run without the write grant ends on a deny of the folder itself. The
///   profile re-grants the jail's temp folder whatever the mode, so a folder
///   that spans it would stay writable from there; in SBPL the last rule
///   that matches wins, so a deny written after every grant takes the folder
///   back. The jail's temp folder strictly inside the folder is granted
///   again after it, or the runtime could not start.
#[cfg(target_os = "macos")]
fn cli_sandbox_profile(jail: &CliJail<'_>, loopback_ports: &[u16], listen_ports: &[u16]) -> String {
    let canonical =
        |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let data = canonical(jail.data_dir);
    let hermes_home = canonical(jail.hermes_home);
    // Canonical too: Seatbelt judges the real path, and a runtime reached
    // by a link (the real-runtime tests link the installed one) would
    // otherwise fall under the rule that closes every build's data. The
    // link itself stays readable: the command is started by its path.
    let runtime_link = jail
        .runtime_root
        .map_or_else(|| data.join("hermes-runtime"), Path::to_path_buf);
    let runtime = canonical(&runtime_link);
    let working_dir = canonical(jail.working_dir);
    let jail_tmp = canonical(jail.jail_tmp);
    let temp_roots = super::sandbox_profile::jail_write_temp_roots(Some(&jail_tmp));
    // Lot C4.1b: the data folder closed to reads too, but for the CLI's
    // home, the runtime it runs and its MCP scripts.
    let mut reads = super::sandbox_profile::data_reads(
        &data,
        &hermes_home,
        &runtime,
        Some(&data.join(CODE_CLI_DIR).join("mcp")),
        None,
        None,
    );
    if runtime_link != runtime {
        reads.push(runtime_link);
    }
    let closed = [data.clone()];
    let mut profile =
        super::sandbox_profile::build_sandbox_profile(&super::sandbox_profile::SandboxGrants {
            home: jail.home,
            hermes_home: &hermes_home,
            runtime_dir: &runtime,
            closed_homes: &closed,
            temp_roots: &temp_roots,
            agent_cli_access: false,
            working_dir: jail.write_grant.then_some(working_dir.as_path()),
            result_dir: None,
            jail_tmp: Some(&jail_tmp),
            loopback_ports,
            listen_ports,
            app_data: Some(&data),
            data_reads: &reads,
        });
    if jail.write_grant {
        // Lot C7.3/C7.4, pass 2: the project's dependency folders stay as
        // they were at step 0 for the whole run (their print is compared at
        // the control), so the checks may use them.
        profile.push_str(&super::sandbox_profile::dependency_folders_read_only(
            &working_dir,
        ));
    }
    if !jail.write_grant {
        profile
            .push_str("\n;; Read-only run (plan mode): the folder is denied after every grant\n");
        profile.push_str(";; above, temp folders included. The last matching rule wins.\n");
        profile.push_str(&format!(
            "(deny file-write* (subpath {}))\n",
            super::sandbox_profile::sbpl_quote(&working_dir.to_string_lossy())
        ));
        let inside: Vec<&PathBuf> = temp_roots
            .iter()
            .filter(|root| root.starts_with(&working_dir) && root.as_path() != working_dir)
            .collect();
        if !inside.is_empty() {
            profile.push_str("(allow file-write*\n");
            for root in inside {
                profile.push_str(&format!(
                    "  (subpath {})\n",
                    super::sandbox_profile::sbpl_quote(&root.to_string_lossy())
                ));
            }
            profile.push_str(")\n");
            // Its own name stays the app's, as the profile's last rule says.
            profile.push_str(&format!(
                "(deny file-write* (literal {}))\n",
                super::sandbox_profile::sbpl_quote(&jail_tmp.to_string_lossy())
            ));
        }
    }
    profile
}

/// A path made absolute (against the current folder) and resolved as far
/// as it exists: its deepest existing ancestor canonicalized, the rest added
/// back. `/tmp/new` is `/private/tmp/new` before it is made, `data` is
/// `<current folder>/data`. `None` when nothing resolves (a `..` past what
/// exists, a current folder that is gone): the caller refuses.
#[must_use]
pub(crate) fn resolve_as_far_as_it_exists(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut rest = Vec::new();
    let mut existing = absolute.as_path();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(existing) {
            let mut resolved = canonical;
            for part in rest.iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        match existing.components().next_back()? {
            std::path::Component::Normal(name) => rest.push(name.to_os_string()),
            std::path::Component::CurDir => {}
            // A `..` over a folder that does not exist yet means nothing
            // that can be checked.
            _ => return None,
        }
        existing = existing.parent()?;
    }
}

/// The data folder a run may keep its step timeline in, resolved, or why
/// not: under a write root of the jail (`/tmp`, `$TMPDIR`), in the working
/// folder or equal to it (both the agent's to write, so the timeline's
/// stores would be the agent's to rewrite), or not resolvable at all.
pub(crate) fn checked_data_dir(
    data_dir: &Path,
    working_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let Some(data) = resolve_as_far_as_it_exists(data_dir) else {
        return Err(format!(
            "The data folder {} cannot be resolved. Pass an absolute --data-dir.",
            data_dir.display()
        ));
    };
    if let Some(root) = data_dir_jail_root(&data) {
        return Err(format!(
            "The data folder {} is inside {}, a folder the agent's jail can write: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.",
            data.display(),
            root.display()
        ));
    }
    if let Some(working) = working_dir.and_then(resolve_as_far_as_it_exists) {
        if data.starts_with(&working) {
            return Err(format!(
                "The data folder {} is inside the working folder {}, which the agent writes: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.",
                data.display(),
                working.display()
            ));
        }
    }
    // Plain, never verbatim (`\\?\C:\...`, what `canonicalize` answers under
    // Windows): every store and view under it is named to git as its
    // `GIT_DIR`, and Git for Windows answers "not a git repository" to a
    // verbatim one (measured on the PC, `merge/mpr2/wprobe.log`). Unchanged
    // elsewhere, and where a path is too long or holds a name only the
    // verbatim form can spell, `dunce` keeps it.
    Ok(crate::code::repo_git::plain_path(&data))
}

/// The write root of the jail a data folder lies under, if any (a
/// `--data-dir` under `/tmp` or `$TMPDIR`): the CLI refuses it, since the
/// timeline's stores would then be the agent's to rewrite. `data_dir` is
/// resolved first (`resolve_as_far_as_it_exists`); one that does not
/// resolve is named under the root folder, so it is refused.
#[cfg(target_os = "macos")]
pub(crate) fn data_dir_jail_root(data_dir: &Path) -> Option<PathBuf> {
    let Some(data) = resolve_as_far_as_it_exists(data_dir) else {
        return Some(PathBuf::from("/"));
    };
    shared_temp_roots()
        .into_iter()
        .filter(|root| !root.starts_with(&data))
        .find(|root| data.starts_with(root))
}

/// The temp folders other programs share, canonical. The jail writes only
/// its own folder in one of them (ADR-0140, H1), but a data folder in any
/// of them is refused all the same: other programs may write there.
#[cfg(target_os = "macos")]
fn shared_temp_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/private/tmp"),
        PathBuf::from("/private/var/tmp"),
    ];
    if let Some(tmpdir) = std::env::var_os("TMPDIR").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(tmpdir));
    }
    let mut canonical: Vec<PathBuf> = Vec::with_capacity(roots.len());
    for root in roots {
        let resolved = std::fs::canonicalize(&root).unwrap_or(root);
        if !canonical.contains(&resolved) {
            canonical.push(resolved);
        }
    }
    canonical
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn data_dir_jail_root(_data_dir: &Path) -> Option<PathBuf> {
    None
}

#[cfg(not(target_os = "macos"))]
fn write_sandbox_profile_for_cli(
    _options: &HeadlessOptions<'_>,
    _hermes_home: &Path,
    _port: u16,
) -> Option<PathBuf> {
    None
}

/// The app's config with the code run's toolsets and the coding posture,
/// and the code run's two MCP servers: the code tools' `code_mcp` and the
/// checks' `checks_entry`. Pure so the rendered YAML can be asserted.
fn render_code_config(
    model: &str,
    context_length: Option<i64>,
    proxy_port: u16,
    proxy_token: &str,
    code_mcp: &str,
    checks_entry: &str,
    supervised: bool,
    jailed: bool,
) -> String {
    let base_url = format!("http://127.0.0.1:{proxy_port}/v1");
    let config = super::render_hermes_config(
        model,
        &base_url,
        proxy_token,
        // The sandboxed cron toolsets alone: the app's MCP servers are not
        // registered in this home (the code tools' server is, below).
        &super::CRON_SANDBOXED_TOOLSETS.join(", "),
        &[],
        None,
        None,
        None,
        None,
        None,
    )
    .replacen(
        super::RUNTIME_DISABLED_TOOLSETS,
        &code_disabled_toolsets(jailed),
        1,
    )
    .replacen("agent:\n", "agent:\n  coding_context: focus\n", 1)
    // The window, so the runtime never looks it up at a third party
    // (`openrouter.ai`, ADR-0127 addendum): the catalog's, else the
    // runtime's own minimum (64,000), which only makes it compress sooner.
    .replacen(
        "model:\n  default:",
        &format!(
            "model:\n  context_length: {}\n  default:",
            context_length
                .filter(|tokens| *tokens >= MIN_CONTEXT_LENGTH)
                .unwrap_or(MIN_CONTEXT_LENGTH)
        ),
        1,
    );
    // Lot C6.4: a run of the service that the phone may answer waits as
    // long as a supervised run of the app (C6.2, pass 2); every other keeps
    // the runtime's own wait.
    let config = if supervised {
        config.replacen(
            crate::code::approvals::HERMES_APPROVALS,
            crate::code::approvals::HERMES_APPROVALS_SUPERVISED,
            1,
        )
    } else {
        config
    };
    let config =
        crate::code::structure::mcp::with_server(&config, &format!("{code_mcp}{checks_entry}"));
    config + &super::guard::config_block(crate::protected_mode::restrictions().memory_off)
}

/// The app's identity paragraph, then what a code run is, then the sandbox
/// section when the jail is on, then the code notes for `model`'s family,
/// which end on when to stop. A run's model never changes (`--resume` keeps
/// it), so unlike the app's chats the notes can live in `SOUL.md`.
fn render_code_soul(sandboxed: bool, model: &str, plan: bool, untrusted: Option<&str>) -> String {
    let identity = super::JUNE_SOUL_MD
        .split("\n\n")
        .next()
        .unwrap_or(super::JUNE_SOUL_MD);
    let sandbox = if sandboxed {
        super::JUNE_SOUL_SANDBOX_MD
    } else {
        ""
    };
    let mut code =
        crate::code::prompts::code_block(model, crate::code::prompts::Surface::Cli { plan });
    if let Some(note) = untrusted {
        code = crate::code::prompts::with_note(&code, note);
    }
    format!("{identity}\n{CODE_SOUL_MD}{sandbox}\n{code}\n")
}

/// The note on a folder not trusted, for the CLI: the person trusts it with
/// `--trust-folder`, not from the app's Code mode bar.
fn cli_note(labels: &[String]) -> String {
    crate::code::trust::note_for(labels).replace(
        "The user can trust the folder from the Code mode bar.",
        "The user can trust the folder by running the command again with --trust-folder.",
    )
}

fn environment_hint(sandboxed: bool, write_grant: bool, working_dir: &Path) -> Option<String> {
    if write_grant {
        return super::environment_hint_for_spawn(false, sandboxed, Some(working_dir));
    }
    Some(format!(
        "Working folder for this session: {}. It is your current directory. {PLAN_MODE_HINT}",
        working_dir.display()
    ))
}

pub(crate) use super::provider_proxy::RunScope;

/// What a run's completion proxy relays (lot C4.1b, third pass, M1).
#[path = "completion_fields.rs"]
pub(crate) mod completion_fields;

/// Marks the command of a team's runtime as a team's (lot C7.6, pass 2), and
/// returns its spawn; a command that is not a team's is left as it is. A
/// runtime the guard cannot know does not start (pass 3: a function of its
/// own, so that the refusal is a test).
///
/// # Errors
///
/// A team's command the service did not prepare: it has no spawn to mark.
pub(crate) fn team_mark(
    team: bool,
    cmd: &mut std::process::Command,
) -> Result<Option<String>, AppError> {
    if !team {
        return Ok(None);
    }
    match crate::code::team::guard::mark_team_command(cmd) {
        Some(spawn) => Ok(Some(spawn)),
        None => Err(AppError::new(
            "code_team_guard_unbound",
            "The team's guard could not be set on its runtime, so the run did not start.",
        )),
    }
}

/// The provider proxy of a headless run. Dropping it stops the listener.
pub(crate) struct HeadlessProxy {
    pub port: u16,
    pub token: String,
    /// The chat completions this proxy forwarded: a run that meters its
    /// cost on the process's ledger (`cache_stats`) compares it to what the
    /// ledger counted, to know whether anything else of the process was
    /// metered meanwhile (lot C7.6, pass 2).
    pub completions: Arc<std::sync::atomic::AtomicU64>,
    _shutdown: oneshot::Sender<()>,
}

/// Starts a loopback proxy that advertises `model` and forwards chat
/// completions to the sidecar, through the same code as the app's proxy.
#[cfg(test)]
pub(crate) async fn start_provider_proxy(model: String) -> Result<HeadlessProxy, AppError> {
    start_provider_proxy_with_window(model, None).await
}

/// The same, announcing the model's context window in its `/v1/models`
/// when it is known (ADR-0127 addendum: the runtime then never asks a
/// third party for it). A run's proxies are started with their scope
/// (`start_completion_proxy`); this one, without, serves the tests.
#[cfg(test)]
pub(crate) async fn start_provider_proxy_with_window(
    model: String,
    context_length: Option<i64>,
) -> Result<HeadlessProxy, AppError> {
    start_completion_proxy(None, model, context_length, None).await
}

/// A Code mode runtime's own proxy in the app (lot C4.1b, second pass,
/// audit D3): its own port and token, the model listing and chat
/// completions alone (the app's conversation rules and project memory
/// applied as on the app's proxy), every other route refused: no notes,
/// calendar, health, finances, web or media.
pub(crate) async fn start_provider_proxy_for_app(
    app: tauri::AppHandle,
    model: String,
    context_length: Option<i64>,
    run: super::provider_proxy::RunScope,
    recorder: Arc<crate::code::bundle::record::Recorder>,
) -> Result<HeadlessProxy, AppError> {
    start_tapped_completion_proxy(
        Some(app),
        model,
        context_length,
        Some(run),
        Some(Tap::Record(recorder)),
    )
    .await
}

/// A completion proxy; `run` the one home and conversation it serves, when
/// it serves one (its secret marks are then read for them alone, whatever a
/// request says: fourth pass, M-1).
pub(crate) async fn start_completion_proxy(
    app: Option<tauri::AppHandle>,
    model: String,
    context_length: Option<i64>,
    run: Option<super::provider_proxy::RunScope>,
) -> Result<HeadlessProxy, AppError> {
    start_gated_completion_proxy(app, model, context_length, run, None).await
}

/// The same, an external engine's (lot C4.4): `gate` its closed lists.
pub(crate) async fn start_gated_completion_proxy(
    app: Option<tauri::AppHandle>,
    model: String,
    context_length: Option<i64>,
    run: Option<super::provider_proxy::RunScope>,
    gate: Option<Arc<EngineGate>>,
) -> Result<HeadlessProxy, AppError> {
    start_proxy(app, model, context_length, run, gate, None).await
}

/// [`start_completion_proxy`] with a [`Tap`].
pub(crate) async fn start_tapped_completion_proxy(
    app: Option<tauri::AppHandle>,
    model: String,
    context_length: Option<i64>,
    run: Option<super::provider_proxy::RunScope>,
    tap: Option<Tap>,
) -> Result<HeadlessProxy, AppError> {
    start_proxy(app, model, context_length, run, None, tap).await
}

/// A run's completion proxy that sends its requests to a backend of the
/// run's own (not the process's published one): a team's turn made in the
/// app, metered on the rail that reports each completion's cost (lot C7.6,
/// pass 2).
pub(crate) async fn start_backed_completion_proxy(
    model: String,
    context_length: Option<i64>,
    run: Option<super::provider_proxy::RunScope>,
    tap: Option<Tap>,
    backend: Option<crate::carpe_diem::local_session::LocalSession>,
    ledger: Option<crate::carpe_diem::cache_stats::RunLedger>,
) -> Result<HeadlessProxy, AppError> {
    start_proxy_on(None, model, context_length, run, None, tap, backend, ledger).await
}

async fn start_proxy(
    app: Option<tauri::AppHandle>,
    model: String,
    context_length: Option<i64>,
    run: Option<super::provider_proxy::RunScope>,
    gate: Option<Arc<EngineGate>>,
    tap: Option<Tap>,
) -> Result<HeadlessProxy, AppError> {
    start_proxy_on(app, model, context_length, run, gate, tap, None, None).await
}

/// What a proxy counts and where it sends.
struct Own {
    backend: Option<crate::carpe_diem::local_session::LocalSession>,
    completions: Arc<std::sync::atomic::AtomicU64>,
    /// The run's own ledger: what its completions cost, counted apart from
    /// what the rest of the app spends meanwhile (lot C7.6, pass 3, D3).
    ledger: Option<crate::carpe_diem::cache_stats::RunLedger>,
}

#[allow(clippy::too_many_arguments)]
async fn start_proxy_on(
    app: Option<tauri::AppHandle>,
    model: String,
    context_length: Option<i64>,
    run: Option<super::provider_proxy::RunScope>,
    gate: Option<Arc<EngineGate>>,
    tap: Option<Tap>,
    backend: Option<crate::carpe_diem::local_session::LocalSession>,
    ledger: Option<crate::carpe_diem::cache_stats::RunLedger>,
) -> Result<HeadlessProxy, AppError> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| AppError::new("june_provider_proxy_failed", error.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|error| AppError::new("june_provider_proxy_failed", error.to_string()))?
        .port();
    let token = super::random_token();
    let (shutdown, mut shutdown_rx) = oneshot::channel::<()>();
    let completions = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let shared = Arc::new((
        token.clone(),
        model,
        context_length,
        app,
        run,
        gate,
        tap,
        Own {
            backend,
            completions: completions.clone(),
            ledger,
        },
    ));
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            let _ = handle_connection(
                                stream,
                                &shared.0,
                                &shared.1,
                                shared.2,
                                shared.3.as_ref(),
                                shared.4.as_ref(),
                                shared.5.as_deref(),
                                shared.6.as_ref(),
                                &shared.7,
                            )
                            .await;
                        });
                    }
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
                },
            }
        }
    });
    Ok(HeadlessProxy {
        port,
        token,
        completions,
        _shutdown: shutdown,
    })
}

#[allow(clippy::too_many_arguments)]
async fn handle_connection(
    mut stream: tokio::net::TcpStream,
    token: &str,
    model: &str,
    context_length: Option<i64>,
    app: Option<&tauri::AppHandle>,
    run: Option<&super::provider_proxy::RunScope>,
    gate: Option<&EngineGate>,
    tap: Option<&Tap>,
    own: &Own,
) -> io::Result<()> {
    let mut request = match super::read_http_request(&mut stream).await {
        Ok(request) => request,
        Err(error) => {
            return super::write_json_response(
                &mut stream,
                400,
                serde_json::json!({ "error": { "message": error.to_string() } }),
            )
            .await;
        }
    };
    if !super::provider_proxy_authorized(&request, token) {
        return super::write_json_response(
            &mut stream,
            401,
            serde_json::json!({ "error": { "message": "Unauthorized" } }),
        )
        .await;
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/v1/models") => {
            super::write_json_response(
                &mut stream,
                200,
                super::provider_models_body(model.to_string(), context_length),
            )
            .await
        }
        ("POST", "/v1/chat/completions") => {
            // A closed list of fields (third pass, M1): nothing that has the
            // provider search, read a page or run a tool of its own.
            match completion_fields::filter(&request.body) {
                Ok(body) => request.body = body,
                Err(message) => {
                    return super::write_json_response(
                        &mut stream,
                        400,
                        serde_json::json!({ "error": { "message": message, "code": "subrosa_field_refused" } }),
                    )
                    .await;
                }
            }
            // An external engine's closed lists (lot C4.4): judged on what
            // would be sent, before anything is.
            if let Some(gate) = gate {
                let refusal = if gate.closed() {
                    Some("This run's engine was stopped: its proxy sends nothing more.".to_string())
                } else {
                    gate.judge(&request.body).err()
                };
                if let Some(message) = refusal {
                    eprintln!("Completion proxy: refused, {message}");
                    gate.refuse();
                    return super::write_json_response(
                        &mut stream,
                        403,
                        serde_json::json!({ "error": { "message": message, "code": "subrosa_engine_refused" } }),
                    )
                    .await;
                }
            }
            own.completions
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let forward = async {
                match tap {
                    // A replay answers from the bundle: nothing leaves.
                    Some(Tap::Play(player)) => {
                        let (status, content_type, body) = player.answer(&request.body);
                        super::write_raw_response(&mut stream, status, &content_type, &body).await
                    }
                    Some(Tap::Record(recorder)) => {
                        forward_recorded(&mut stream, &request, app, run, recorder).await
                    }
                    None => {
                        super::provider_proxy::forward_chat_completions(
                            &mut stream,
                            &request,
                            app,
                            run,
                        )
                        .await
                    }
                }
            };
            // A run with a backend of its own sends to it, and to nothing
            // else: the process's published one is neither read nor changed.
            let forward = async {
                match &own.ledger {
                    Some(ledger) => {
                        crate::carpe_diem::cache_stats::scoped(ledger.clone(), forward).await
                    }
                    None => forward.await,
                }
            };
            match &own.backend {
                Some(backend) => {
                    crate::carpe_diem::local_session::scoped(backend.clone(), forward).await
                }
                None => forward.await,
            }
        }
        _ => {
            super::write_json_response(
                &mut stream,
                404,
                serde_json::json!({ "error": { "message": "This route is not available in a code run." } }),
            )
            .await
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
