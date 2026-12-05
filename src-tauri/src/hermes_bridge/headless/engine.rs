//! An external engine's process (lot C4.3, ADR-0128 addendum): Claude
//! Code's ACP adapter, started as a run like the CLI's runtime is.
//!
//! - Under the CLI's jail (`cli_sandbox_profile`), its home the engine's
//!   own (`<data>/code-cli/claude-code`, closed but for its state
//!   folders), the working folder granted, the network closed but for the
//!   run's egress proxy and the passthrough's port (ADR-0127).
//! - Entered in its run before the spawn (`spawn_in_run`), with a mark of
//!   its own, in a session of its own: the reaper ends the tree.
//! - Its environment a closed list (`close_the_environment`), plus the
//!   proxy's variables, the passthrough's grant (the run's token, never
//!   the key) and the variables that turn its own traffic off.
//!
//! Without the jail (another OS, or Seatbelt missing) it does not start:
//! nothing would hold its writes or its network.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::domain::types::AppError;

/// Claude Code's home under the data folder (the jail's tests).
#[cfg(test)]
pub(crate) fn engine_home(data_dir: &Path) -> PathBuf {
    engine_home_named(data_dir, CLAUDE_CODE)
}

/// The engines started here (lot C4.4): each has its home and its profile,
/// named after it. A closed list.
pub(crate) const CLAUDE_CODE: &str = "claude-code";
pub(crate) const OPENCODE: &str = "opencode";
pub(crate) const ENGINE_NAMES: &[&str] = &[CLAUDE_CODE, OPENCODE];

/// An engine's home under the data folder (`<data>/code-cli/<name>`).
pub(crate) fn engine_home_named(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join(super::CODE_CLI_DIR).join(name)
}

/// What the engine is started with.
pub(crate) struct EngineOptions<'a> {
    /// One of [`ENGINE_NAMES`]: its home and its profile's file.
    pub name: &'a str,
    pub data_dir: &'a Path,
    pub working_dir: &'a Path,
    /// The program (node) and its arguments (the adapter's entry).
    pub program: &'a Path,
    pub args: Vec<OsString>,
    pub egress: &'a crate::code::egress_proxy::RunProxy,
    /// The loopback port the engine reaches its model on: the passthrough
    /// (Claude Code) or the run's completion proxy (opencode).
    pub passthrough_port: u16,
    /// A loopback port the engine listens on itself and connects to (the
    /// local server `opencode acp` drives, lot C4.4), granted both ways.
    pub own_port: Option<u16>,
    /// The engine's own variables (the grant, the traffic switches, its
    /// config folder), set after the closed list.
    pub env: Vec<(String, String)>,
}

/// A running engine. Dropping it ends its tree.
pub(crate) struct EngineProcess {
    child: Option<Child>,
    mark: Option<String>,
    /// How it was launched: the project's hooks run under the same jail.
    pub launch: super::super::jailed_run::Launch,
}

impl EngineProcess {
    pub(crate) fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    pub(crate) fn jail_mark(&self) -> Option<&str> {
        self.mark.as_deref()
    }

    /// The engine's stdin and stdout, taken once.
    pub(crate) fn take_pipes(
        &mut self,
    ) -> Option<(std::process::ChildStdin, std::process::ChildStdout)> {
        let child = self.child.as_mut()?;
        Some((child.stdin.take()?, child.stdout.take()?))
    }

    /// The engine's stderr, taken once (when it was started with a pipe).
    pub(crate) fn take_stderr(&mut self) -> Option<std::process::ChildStderr> {
        self.child.as_mut()?.stderr.take()
    }

    /// Stops it and every process it started.
    pub(crate) fn shutdown(&mut self) {
        if let Some(mut child) = self.child.take() {
            super::super::kill_process_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for EngineProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the engine, or says why not. `stderr` receives its diagnostics.
pub(crate) fn start_engine(
    options: &EngineOptions<'_>,
    stderr: Stdio,
) -> Result<EngineProcess, AppError> {
    if !ENGINE_NAMES.contains(&options.name) {
        return Err(AppError::new(
            "code_engine_unknown",
            "This engine is not one Sub Rosa starts.",
        ));
    }
    let home = engine_home_named(options.data_dir, options.name);
    for dir in super::super::sandbox_profile::RUNTIME_STATE_DIRS {
        std::fs::create_dir_all(home.join(dir))
            .map_err(|error| AppError::new("code_engine_home_failed", error.to_string()))?;
    }
    let Some(profile) = write_engine_profile(options, &home) else {
        return Err(AppError::new(
            "code_engine_unjailed",
            "The external engine runs only under the macOS sandbox, which is not available here.",
        ));
    };
    let mark = super::super::jail_reaper::new_mark();
    let mut cmd = Command::new(super::super::SANDBOX_EXEC_PATH);
    cmd.args(super::super::jail_reaper::run_args(&mark))
        .arg("-f")
        .arg(&profile)
        .arg(options.program)
        .args(&options.args)
        .current_dir(home.join("workspace"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr);
    // The app's toolchain environment (ADR-0125): the PATH the engine's
    // commands find their programs in, their caches in its home.
    crate::code::toolchain::apply_runtime_env(&mut cmd, &home, Some(options.working_dir));
    // Git never runs a repository's hooks (the app's rule), whoever runs it.
    crate::code::git_env::apply(&mut cmd);
    for (name, value) in options.egress.env() {
        cmd.env(name, value);
    }
    for (name, value) in &options.env {
        cmd.env(name, value);
    }
    cmd.env(super::super::jail_reaper::JAIL_MARK_ENV, &mark);
    let jail_tmp = super::super::sandbox_profile::jail_tmp_named_for_env(
        &super::super::sandbox_profile::cli_jail_tmp_name(),
    );
    super::super::sandbox_profile::apply_jail_env(&mut cmd, jail_tmp.as_deref());
    // Claude Code keeps its shell's files in a temp folder of its own
    // (`/private/tmp/claude-<uid>` by default, which the jail refuses):
    // the jail's own.
    // Unless the run gave it one of its own (its configuration folder's).
    let has_own = options
        .env
        .iter()
        .any(|(name, _)| name == "CLAUDE_CODE_TMPDIR");
    if let (Some(tmp), false, true) = (&jail_tmp, has_own, options.name == CLAUDE_CODE) {
        cmd.env("CLAUDE_CODE_TMPDIR", tmp);
    }
    super::super::sandbox_profile::own_session(&mut cmd);
    // A closed list, then what the app set put back (ADR-0127 addendum).
    super::close_the_environment(&mut cmd);
    refuse_a_credential(&cmd)?;
    if options.name == OPENCODE {
        refuse_an_opencode_variable(&cmd)?;
    }
    spawn_engine(&mut cmd, mark)
}

/// Starts the engine's command `cmd` as the run `mark`: entered in its run
/// before the spawn (`spawn_in_run`), held for its stop (its job on
/// Windows, its group on macOS and Linux, `process_kill::spawn_held`), so
/// [`EngineProcess::shutdown`] takes whatever it started (lot X1, third
/// pass, B-E). The same on every system, where its start is not: only
/// macOS has the jail [`start_engine`] needs.
pub(crate) fn spawn_engine(cmd: &mut Command, mark: String) -> Result<EngineProcess, AppError> {
    let launch = super::super::jailed_run::Launch::of(cmd);
    let (child, run) = super::super::jail_reaper::spawn_in_run(Some(&mark), || {
        super::super::process_kill::spawn_held(cmd)
    })
    .map_err(|error| {
        AppError::new(
            "code_engine_start_failed",
            format!("Could not start the external engine. {error}"),
        )
    })?;
    if let Some(run) = run {
        run.led_by(child.id());
    }
    Ok(EngineProcess {
        child: Some(child),
        mark: Some(mark),
        launch,
    })
}

/// The command carries no provider credential of the person's: a name on
/// `NEVER_PASSED`, or a value that holds a provider key, refuses the start
/// (the engine is given the run's token, never the key).
fn refuse_a_credential(cmd: &Command) -> Result<(), AppError> {
    for (name, value) in cmd.get_envs() {
        let Some(value) = value else { continue };
        let named = crate::code::acp::settings::NEVER_PASSED
            .iter()
            .any(|never| std::ffi::OsStr::new(never) == name);
        let holds = value
            .to_str()
            .is_none_or(crate::child_env::holds_provider_key);
        if named || holds {
            return Err(AppError::new(
                "code_engine_credential",
                format!(
                    "The external engine was about to receive {}, a credential it must not hold, so it did not start.",
                    name.to_string_lossy()
                ),
            ));
        }
    }
    Ok(())
}

/// opencode's variables are a closed, exact list (lot C4.4): any other
/// `OPENCODE_*` or `OTEL_*` name (a stored login, another configuration,
/// a permission override, a telemetry exporter) refuses the start.
fn refuse_an_opencode_variable(cmd: &Command) -> Result<(), AppError> {
    for (name, value) in cmd.get_envs() {
        if value.is_none() {
            continue;
        }
        let name = name.to_string_lossy();
        if let Some(message) = crate::code::acp::opencode::variable_refusal(&name) {
            return Err(AppError::new("code_engine_variable", message));
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn write_engine_profile(options: &EngineOptions<'_>, home: &Path) -> Option<PathBuf> {
    if !super::sandbox_available() {
        return None;
    }
    let person_home = std::env::var_os("HOME").map(PathBuf::from)?;
    let jail_tmp = super::super::sandbox_profile::prepare_jail_tmp_named(
        &super::super::sandbox_profile::cli_jail_tmp_name(),
    )
    .ok()?;
    let mut loopback = vec![options.egress.port(), options.passthrough_port];
    let listen: Vec<u16> = options.own_port.into_iter().collect();
    loopback.extend(&listen);
    let mut profile = super::cli_sandbox_profile(
        &super::CliJail {
            home: &person_home,
            data_dir: options.data_dir,
            hermes_home: home,
            working_dir: options.working_dir,
            write_grant: true,
            jail_tmp: &jail_tmp,
            runtime_root: None,
        },
        &loopback,
        &listen,
    );
    // opencode's machine configuration is never read (lot C4.4): after
    // every grant, before the network section, which must stay last.
    if options.name == OPENCODE {
        profile.push_str(&crate::code::acp::opencode::managed_profile_section());
    }
    profile.push_str(&crate::code::egress_proxy::profile::network_section(
        &loopback,
    ));
    super::write_profile_file(
        &options
            .data_dir
            .join(super::CODE_CLI_DIR)
            .join(format!("{}-sandbox.sb", options.name)),
        &profile,
    )
}

#[cfg(not(target_os = "macos"))]
fn write_engine_profile(_options: &EngineOptions<'_>, _home: &Path) -> Option<PathBuf> {
    None
}

/// The profile an engine of `data_dir` on `working_dir` is jailed with,
/// as written (tests: what it allows and refuses).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn profile_for_tests(options: &EngineOptions<'_>) -> Option<String> {
    let path = write_engine_profile(options, &engine_home_named(options.data_dir, options.name))?;
    std::fs::read_to_string(path).ok()
}

#[cfg(all(test, target_os = "macos"))]
#[allow(clippy::unwrap_used)]
#[path = "engine_jail_tests.rs"]
mod jail_tests;

/// The engine's stop takes what it left (lot X1, third pass): not on macOS,
/// where its stop sweeps the jail's orphans (the reaper's own tests).
#[cfg(all(test, any(windows, target_os = "linux")))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "engine_spawn_tests.rs"]
mod spawn_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_command_with_a_provider_credential_does_not_start() {
        let mut cmd = Command::new("/usr/bin/true");
        cmd.env("ANTHROPIC_AUTH_TOKEN", "subrosa-run-token");
        assert!(refuse_a_credential(&cmd).is_ok());
        // Each name of the closed list of credentials (the audit's A3:
        // `CLAUDE_CODE_OAUTH_TOKEN` among them).
        for never in crate::code::acp::settings::NEVER_PASSED {
            let mut named = Command::new("/usr/bin/true");
            named.env(never, "anything");
            assert!(refuse_a_credential(&named).is_err(), "{never}");
        }
        assert_eq!(
            crate::code::acp::settings::NEVER_PASSED,
            &[
                "ANTHROPIC_API_KEY",
                "CLAUDE_CODE_OAUTH_TOKEN",
                "SUBROSA_DEV_API_KEY",
                "CARPE_DIEM_API_KEY"
            ]
        );
        let mut held = Command::new("/usr/bin/true");
        held.env("SOMETHING", "cdm_0123456789abcdef0123456789abcdef");
        assert!(refuse_a_credential(&held).is_err());
    }

    /// The audit's A4: the start itself refuses an `OPENCODE_*` variable
    /// off the list (the call site, not only the check), before any spawn;
    /// and the engine's profile refuses the machine's opencode
    /// configuration, before its network section, which stays last.
    #[cfg(target_os = "macos")]
    #[test]
    fn opencode_starts_without_a_variable_off_the_list_and_never_reads_the_machines_configuration()
    {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let work = root.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let egress =
            crate::code::egress_proxy::RunProxy::open(crate::code::egress_proxy::RunEgress {
                run_id: "engine-variable-test".into(),
                declared: Vec::new(),
                added: Vec::new(),
                pass_env: Vec::new(),
                secret_env: Vec::new(),
                ledger: Some(std::sync::Arc::new(
                    crate::code::egress_proxy::MemoryLedger::default(),
                )),
            })
            .unwrap();
        let options = |env: Vec<(String, String)>| EngineOptions {
            name: OPENCODE,
            data_dir: &data,
            working_dir: &work,
            program: std::path::Path::new("/usr/bin/false"),
            args: Vec::new(),
            egress: &egress,
            passthrough_port: 1,
            own_port: Some(2),
            env,
        };
        let refused = start_engine(
            &options(vec![("OPENCODE_PERMISSION".into(), "{}".into())]),
            Stdio::null(),
        );
        match refused {
            Err(error) => assert_eq!(error.code, "code_engine_variable"),
            Ok(_) => panic!("an engine started with OPENCODE_PERMISSION"),
        }
        if !super::super::sandbox_available() {
            return;
        }
        let profile = std::fs::read_to_string(
            write_engine_profile(&options(Vec::new()), &engine_home_named(&data, OPENCODE))
                .unwrap(),
        )
        .unwrap();
        let managed = profile
            .find("(subpath \"/Library/Application Support/opencode\")")
            .expect("the managed folder refused");
        let network = profile.rfind("(deny network-outbound").unwrap();
        assert!(managed < network);
        assert!(profile.contains("localhost:2"));
    }

    /// opencode's variables (lot C4.4): its switches and its configuration
    /// pass, any other `OPENCODE_*` or `OTEL_*` refuses the start.
    #[test]
    fn opencode_receives_its_closed_list_of_variables_only() {
        let mut fine = Command::new("/usr/bin/true");
        for (name, value) in crate::code::acp::opencode::TRAFFIC_OFF
            .iter()
            .chain(crate::code::acp::opencode::CONFIG_OFF)
        {
            fine.env(name, value);
        }
        fine.env("OPENCODE_CONFIG_CONTENT", "{}").env("HOME", "/x");
        assert!(refuse_an_opencode_variable(&fine).is_ok());
        for name in [
            "OPENCODE_PERMISSION",
            "OPENCODE_CONFIG",
            "OPENCODE_CONFIG_DIR",
            "OPENCODE_AUTH_CONTENT",
            "OPENCODE_API_KEY",
            "OPENCODE_MODELS_URL",
            "OPENCODE_ENABLE_EXA",
            "OTEL_EXPORTER_OTLP_ENDPOINT",
        ] {
            let mut cmd = Command::new("/usr/bin/true");
            cmd.env(name, "x");
            assert!(refuse_an_opencode_variable(&cmd).is_err(), "{name}");
        }
        // A removed variable is no variable.
        let mut removed = Command::new("/usr/bin/true");
        removed.env_remove("OPENCODE_PERMISSION");
        assert!(refuse_an_opencode_variable(&removed).is_ok());
    }
}
