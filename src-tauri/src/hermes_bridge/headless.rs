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
//! The app's own spawn calls [`runtime_current`] and
//! [`write_sandbox_profile`] too, so the two paths cannot drift on the jail.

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

/// Builds the Seatbelt profile for a runtime whose home is `hermes_home` and
/// writes it to `profile_path`, which must sit outside every write root so the
/// jailed agent cannot rewrite the policy that governs it. `None` means "spawn
/// unsandboxed", which the caller reports.
#[cfg(target_os = "macos")]
pub(super) fn write_sandbox_profile(
    profile_path: &Path,
    runtime_dir: &Path,
    hermes_home: &Path,
    agent_cli_access: bool,
    working_dir: Option<&Path>,
) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let profile = super::build_sandbox_profile(
        &home,
        &super::sandbox_write_roots(hermes_home, runtime_dir),
        &super::sandbox_config_write_path(hermes_home),
        &super::sandbox_config_temp_prefix(hermes_home),
        agent_cli_access,
        working_dir,
    );
    write_profile_file(profile_path, &profile)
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
}

/// Takes the checks server's working folder away from a runtime that is not
/// offered the checks: the server then lists no tool.
fn offer_checks(cmd: &mut Command, offer: bool) {
    if !offer {
        cmd.env_remove(crate::code::toolchain::FOLDER_ENV);
    }
}

/// A running headless runtime. Dropping it reaps the whole process group.
pub(crate) struct HeadlessRuntime {
    child: Option<Child>,
    pub port: u16,
    pub token: String,
    pub sandboxed: bool,
}

impl HeadlessRuntime {
    /// The gateway socket's path and query, for `agent_browser::ws::connect`.
    pub(crate) fn gateway_path(&self) -> String {
        format!("/api/ws?token={}", urlencoding::encode(&self.token))
    }

    /// The runtime's pid, which is also its process group's id.
    pub(crate) fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Stops the runtime and every process it started.
    pub(crate) fn shutdown(&mut self) {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            super::kill_process_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for HeadlessRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// SIGKILL to the process group `pid` leads (a child spawned with
/// `process_group(0)`). Nothing where there are no process groups.
pub(crate) fn kill_group(pid: u32) {
    #[cfg(unix)]
    super::kill_process_group(pid);
    #[cfg(not(unix))]
    let _ = pid;
}

/// The Hermes home of the code CLI under `data_dir`.
pub(crate) fn code_hermes_home(data_dir: &Path) -> PathBuf {
    data_dir.join(CODE_CLI_DIR).join("hermes")
}

/// Writes the home's config, guard and soul, then spawns the dashboard (whose
/// `/api/ws` is the gateway) in the working folder and waits for it.
pub(crate) async fn start_runtime(
    options: HeadlessOptions<'_>,
) -> Result<HeadlessRuntime, AppError> {
    let hermes_home = code_hermes_home(options.data_dir);
    std::fs::create_dir_all(hermes_home.join("workspace"))
        .map_err(|error| AppError::new("hermes_bridge_home_failed", error.to_string()))?;
    let command = runtime_command(options.data_dir)?;
    // The code tools' server and the checks server (lot C1.5), beside the
    // CLI's profile and outside the home, in a folder the jail cannot
    // write, so a run cannot rewrite what its runtime spawns next time.
    let mcp_dir = options.data_dir.join(CODE_CLI_DIR).join("mcp");
    let python = super::hermes_python_command(&command.to_string_lossy());
    let code_mcp = crate::code::structure::mcp::write_script(&mcp_dir)
        .map(|script| crate::code::structure::mcp::entry(&python, &script))
        .map_err(|error| AppError::new("hermes_bridge_config_failed", error.to_string()))?;
    let checks_entry = crate::code::checks::mcp::install(&mcp_dir)
        .map(|script| crate::code::checks::mcp::entry(&python, &script))
        .map_err(|error| AppError::new("hermes_bridge_config_failed", error.to_string()))?;
    std::fs::write(
        hermes_home.join(super::HERMES_CONFIG_FILE),
        render_code_config(
            options.model,
            options.proxy_port,
            options.proxy_token,
            &code_mcp,
            &checks_entry,
        ) + &crate::code::toolchain::lsp_config_block(&hermes_home),
    )
    .map_err(|error| AppError::new("hermes_bridge_config_failed", error.to_string()))?;
    super::guard::install_headless(&hermes_home)?;

    let sandbox_profile = if sandbox_available() {
        write_sandbox_profile_for_cli(&options, &hermes_home)
    } else {
        None
    };
    let sandboxed = sandbox_profile.is_some();
    // A run without the folder grant (plan mode) is read-only only because of
    // the jail: if the profile could not be written, refuse to start rather
    // than spawn an agent that can write the folder after all.
    require_jail_for_read_only(options.write_grant, sandboxed)?;
    std::fs::write(
        hermes_home.join("SOUL.md"),
        render_code_soul(sandboxed, options.model, !options.write_grant),
    )
    .map_err(|error| AppError::new("hermes_bridge_soul_failed", error.to_string()))?;

    let port = super::pick_port()?;
    let token = super::random_token();
    let port_string = port.to_string();
    let hermes_args = [
        "dashboard",
        "--no-open",
        "--host",
        "127.0.0.1",
        "--port",
        port_string.as_str(),
    ];
    let mut cmd = match &sandbox_profile {
        Some(profile) => {
            let mut cmd = Command::new(super::SANDBOX_EXEC_PATH);
            cmd.arg("-f").arg(profile).arg(&command).args(hermes_args);
            cmd
        }
        None => {
            let mut cmd = Command::new(&command);
            cmd.args(hermes_args);
            cmd
        }
    };
    cmd.stdin(Stdio::null());
    match super::open_dashboard_log(&hermes_home) {
        Some((out, err)) => {
            cmd.stdout(out).stderr(err);
        }
        None => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let hint = environment_hint(sandboxed, options.write_grant, options.working_dir);
    super::apply_isolated_hermes_env(&mut cmd, &hermes_home, &token, hint.as_deref());
    // The app's toolchain environment (ADR-0125): same PATH, caches, target.
    crate::code::toolchain::apply_runtime_env(&mut cmd, &hermes_home, Some(options.working_dir));
    offer_checks(&mut cmd, options.offer_checks);
    // The app's venv is read-only to a code run (see `cli_sandbox_profile`):
    // no `.pyc` written beside its sources. And no desktop-only tool (the
    // in-app terminal reader) on a runtime no window drives.
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .env_remove("HERMES_DESKTOP");
    cmd.current_dir(options.working_dir);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    // The code service learns this runtime's process (ADR-0125 addendum).
    let child = crate::code::service::spawn(&mut cmd).map_err(|error| {
        AppError::new(
            "hermes_bridge_start_failed",
            format!("Could not start the agent runtime. {error}"),
        )
    })?;
    crate::code::toolchain::start_preinstall(
        &hermes_home,
        Some(options.working_dir),
        sandbox_profile
            .as_deref()
            .map(|profile| (Path::new(super::SANDBOX_EXEC_PATH), profile)),
    );
    let mut runtime = HeadlessRuntime {
        child: Some(child),
        port,
        token,
        sandboxed,
    };
    let base_url = format!("http://127.0.0.1:{port}");
    if let Err(error) = super::wait_for_hermes(&base_url, &runtime.token).await {
        runtime.shutdown();
        return Err(error);
    }
    Ok(runtime)
}

/// The CLI's profile sits in `<data>/code-cli/`, beside the home it governs
/// and outside it, so the jail cannot reach it.
#[cfg(target_os = "macos")]
fn write_sandbox_profile_for_cli(
    options: &HeadlessOptions<'_>,
    hermes_home: &Path,
) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let profile = cli_sandbox_profile(
        &home,
        &options.data_dir.join("hermes-runtime"),
        hermes_home,
        options.working_dir,
        options.write_grant,
    );
    write_profile_file(
        &options
            .data_dir
            .join(CODE_CLI_DIR)
            .join("hermes-sandbox.sb"),
        &profile,
    )
}

/// The app's profile, with two differences that only the CLI needs:
///
/// - The app's runtime folder (`<data>/hermes-runtime`, the venv the app
///   itself executes) is not a write root: a code run reads it and runs it,
///   and an injected instruction must not be able to change code the app will
///   run later. It is also denied by name at the end, so a data folder that
///   happens to sit under a temp root (`--data-dir /tmp/...`) does not
///   re-open it. `PYTHONDONTWRITEBYTECODE` keeps Python from trying to write
///   its `.pyc` files there.
/// - A run without the write grant ends on a deny of the folder itself. The
///   base profile re-grants the temp folders whatever the mode, so a folder
///   under `/private/tmp` or `$TMPDIR` would stay writable from them; in
///   SBPL the last rule that matches wins, so a deny written after every
///   grant takes the folder back. A write root strictly inside the folder
///   (the run's scratch, when the folder spans `$TMPDIR`) is granted again
///   after it, or the runtime could not start; one that is the folder itself
///   stays denied.
#[cfg(target_os = "macos")]
fn cli_sandbox_profile(
    home: &Path,
    runtime_dir: &Path,
    hermes_home: &Path,
    working_dir: &Path,
    write_grant: bool,
) -> String {
    let runtime = std::fs::canonicalize(runtime_dir).unwrap_or_else(|_| runtime_dir.to_path_buf());
    let roots: Vec<PathBuf> = super::sandbox_write_roots(hermes_home, runtime_dir)
        .into_iter()
        .filter(|root| root != &runtime)
        .collect();
    let mut profile = super::build_sandbox_profile(
        home,
        &roots,
        &super::sandbox_config_write_path(hermes_home),
        &super::sandbox_config_temp_prefix(hermes_home),
        false,
        write_grant.then_some(working_dir),
    );
    if !write_grant {
        profile
            .push_str("\n;; Read-only run (plan mode): the folder is denied after every grant\n");
        profile.push_str(";; above, temp folders included. The last matching rule wins.\n");
        profile.push_str(&format!(
            "(deny file-write* (subpath {}))\n",
            super::sbpl_quote(&working_dir.to_string_lossy())
        ));
        let inside: Vec<&PathBuf> = roots
            .iter()
            .filter(|root| root.starts_with(working_dir) && root.as_path() != working_dir)
            .collect();
        if !inside.is_empty() {
            profile.push_str("(allow file-write*\n");
            for root in inside {
                profile.push_str(&format!(
                    "  (subpath {})\n",
                    super::sbpl_quote(&root.to_string_lossy())
                ));
            }
            profile.push_str(")\n");
        }
    }
    // Last, so no grant above (the scratch re-granted inside a plan run's
    // folder included) can reach the venv.
    profile.push_str("\n;; The app's own runtime (its venv): read and run, never written.\n");
    profile.push_str(&format!(
        "(deny file-write* (subpath {}))\n",
        super::sbpl_quote(&runtime.to_string_lossy())
    ));
    // The step timeline's stores and git's views of the repository run git
    // outside the jail with the configuration they hold: never written by
    // the agent, even when a temporary root spans the data folder.
    if let Some(data) = runtime.parent() {
        profile.push_str(";; The code timeline's stores and git views: never written.\n");
        profile.push_str("(deny file-write*\n");
        for name in ["code-timeline", "code-git-views"] {
            profile.push_str(&format!(
                "  (subpath {})\n",
                super::sbpl_quote(&data.join(name).to_string_lossy())
            ));
        }
        profile.push_str(")\n");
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
    Ok(data)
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
    super::sandbox_write_roots(
        &data.join(CODE_CLI_DIR).join("hermes"),
        &data.join("hermes-runtime"),
    )
    .into_iter()
    .filter(|root| !root.starts_with(&data))
    .find(|root| data.starts_with(root))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn data_dir_jail_root(_data_dir: &Path) -> Option<PathBuf> {
    None
}

#[cfg(not(target_os = "macos"))]
fn write_sandbox_profile_for_cli(
    _options: &HeadlessOptions<'_>,
    _hermes_home: &Path,
) -> Option<PathBuf> {
    None
}

/// The app's config with the code run's toolsets and the coding posture,
/// and the code run's two MCP servers: the code tools' `code_mcp` and the
/// checks' `checks_entry`. Pure so the rendered YAML can be asserted.
fn render_code_config(
    model: &str,
    proxy_port: u16,
    proxy_token: &str,
    code_mcp: &str,
    checks_entry: &str,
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
    .replacen(super::RUNTIME_DISABLED_TOOLSETS, CODE_DISABLED_TOOLSETS, 1)
    .replacen("agent:\n", "agent:\n  coding_context: focus\n", 1);
    let config =
        crate::code::structure::mcp::with_server(&config, &format!("{code_mcp}{checks_entry}"));
    config + &super::guard::config_block(crate::protected_mode::restrictions().memory_off)
}

/// The app's identity paragraph, then what a code run is, then the sandbox
/// section when the jail is on, then the code notes for `model`'s family,
/// which end on when to stop. A run's model never changes (`--resume` keeps
/// it), so unlike the app's chats the notes can live in `SOUL.md`.
fn render_code_soul(sandboxed: bool, model: &str, plan: bool) -> String {
    let identity = super::JUNE_SOUL_MD
        .split("\n\n")
        .next()
        .unwrap_or(super::JUNE_SOUL_MD);
    let sandbox = if sandboxed {
        super::JUNE_SOUL_SANDBOX_MD
    } else {
        ""
    };
    let code = crate::code::prompts::code_block(model, crate::code::prompts::Surface::Cli { plan });
    format!("{identity}\n{CODE_SOUL_MD}{sandbox}\n{code}\n")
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

/// The provider proxy of a headless run. Dropping it stops the listener.
pub(crate) struct HeadlessProxy {
    pub port: u16,
    pub token: String,
    _shutdown: oneshot::Sender<()>,
}

/// Starts a loopback proxy that advertises `model` and forwards chat
/// completions to the sidecar, through the same code as the app's proxy.
pub(crate) async fn start_provider_proxy(model: String) -> Result<HeadlessProxy, AppError> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| AppError::new("june_provider_proxy_failed", error.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|error| AppError::new("june_provider_proxy_failed", error.to_string()))?
        .port();
    let token = super::random_token();
    let (shutdown, mut shutdown_rx) = oneshot::channel::<()>();
    let shared = Arc::new((token.clone(), model));
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, &shared.0, &shared.1).await;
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
        _shutdown: shutdown,
    })
}

async fn handle_connection(
    mut stream: tokio::net::TcpStream,
    token: &str,
    model: &str,
) -> io::Result<()> {
    let request = match super::read_http_request(&mut stream).await {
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
                super::provider_models_body(model.to_string(), None),
            )
            .await
        }
        ("POST", "/v1/chat/completions") => {
            super::provider_proxy::forward_chat_completions(&mut stream, &request.body, None).await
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
mod tests {
    use super::*;

    /// A run not offered the checks gives the checks server no working
    /// folder, so the server lists no tool.
    #[test]
    fn a_run_not_offered_the_checks_hides_the_folder_from_their_server() {
        let folder = crate::code::toolchain::FOLDER_ENV;
        let value = |cmd: &Command| {
            cmd.get_envs()
                .find(|(key, _)| *key == folder)
                .map(|(_, value)| value.is_some())
        };
        let mut offered = Command::new("/usr/bin/true");
        offered.env(folder, "/work");
        offer_checks(&mut offered, true);
        assert_eq!(value(&offered), Some(true));
        let mut denied = Command::new("/usr/bin/true");
        denied.env(folder, "/work");
        offer_checks(&mut denied, false);
        assert_eq!(value(&denied), Some(false));
    }

    #[test]
    fn the_code_config_keeps_the_app_config_and_narrows_the_toolsets() {
        let checks = crate::code::checks::mcp::entry(
            "/runtime/venv/bin/python3",
            Path::new("/data/code-cli/mcp/subrosa_checks_mcp.py"),
        );
        let entry = crate::code::structure::mcp::entry(
            "/venv/bin/python3",
            Path::new("/data/code-cli/mcp/subrosa_code_mcp.py"),
        );
        let config = render_code_config("kimi-k2-7-code", 4321, "tok", &entry, &checks);
        let parsed: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
        assert_eq!(parsed["model"]["default"], "kimi-k2-7-code");
        assert_eq!(parsed["model"]["base_url"], "http://127.0.0.1:4321/v1");
        assert_eq!(parsed["agent"]["coding_context"], "focus");
        assert_eq!(parsed["agent"]["max_turns"], 200);
        let disabled = parsed["agent"]["disabled_toolsets"].as_sequence().unwrap();
        assert!(disabled.iter().any(|t| t == "clarify"));
        assert!(disabled.iter().any(|t| t == "delegation"));
        assert!(disabled.iter().any(|t| t == "browser"));
        assert_eq!(parsed["approvals"]["mode"], "manual");
        assert_eq!(parsed["display"]["busy_input_mode"], "queue");
        let plugins = parsed["plugins"]["enabled"].as_sequence().unwrap();
        assert!(plugins.iter().any(|p| p == "subrosa_guard"));
        // The code timeline's plugin, and the runtime's own checkpoints
        // held off so the timeline is the one record (ADR-0124).
        assert!(plugins.iter().any(|p| p == "subrosa_code"));
        assert_eq!(parsed["checkpoints"]["enabled"], false);
        // No MCP server of the app (they read the app's database): only the
        // code tools' (lot C1.5) and the checks server, which passes the
        // toolchain environment through.
        let servers = parsed["mcp_servers"].as_mapping().unwrap();
        assert_eq!(servers.len(), 2);
        assert_eq!(
            parsed["mcp_servers"]["subrosa_code"]["command"],
            "/venv/bin/python3"
        );
        let checks = &parsed["mcp_servers"]["subrosa_checks"];
        assert_eq!(checks["command"], "/runtime/venv/bin/python3");
        assert_eq!(
            checks["args"][0],
            "/data/code-cli/mcp/subrosa_checks_mcp.py"
        );
        assert_eq!(checks["env"]["CARGO_TARGET_DIR"], "${CARGO_TARGET_DIR}");
        assert_eq!(checks["env"]["npm_config_cache"], "${npm_config_cache}");
        assert!(!config.contains("june_context"));
    }

    #[test]
    fn the_code_soul_says_sub_rosa_and_mentions_the_jail_only_when_on() {
        let jailed = render_code_soul(true, "kimi-k2-7-code", false);
        assert!(jailed.starts_with("You are Sub Rosa"));
        assert!(jailed.contains("code run started from the command line"));
        assert!(jailed.contains("Seatbelt"));
        assert!(!render_code_soul(false, "kimi-k2-7-code", false).contains("Seatbelt"));
    }

    #[test]
    fn the_code_soul_carries_the_model_familys_notes_and_ends_on_the_stop_rule() {
        let kimi = render_code_soul(true, "kimi-k2-7-code", false);
        assert!(kimi.contains(crate::code::prompts::CODE_PROMPT_VERSION));
        assert!(kimi.contains("family kimi, edits replace"));
        let done = kimi.find("## When you are done").unwrap();
        assert!(kimi.find("Seatbelt").unwrap() < done);
        // Not a chat: no review panel, and none of the app's long-task note.
        assert!(!kimi.contains("Code mode is on"));
        assert!(!kimi.contains("notify_on_complete"));
        let gpt = render_code_soul(true, "openai-gpt-55", false);
        assert!(gpt.contains("family gpt, edits v4a"));
        assert!(gpt.contains("*** Begin Patch"));
        let plan = render_code_soul(true, "kimi-k2-7-code", true);
        assert!(plan.contains("This is a plan run"));
        assert!(!plan.contains("## Editing files"));
    }

    #[test]
    fn a_plan_run_is_told_its_folder_is_read_only() {
        let dir = Path::new("/work/repo");
        let plan = environment_hint(true, false, dir).unwrap();
        assert!(plan.contains("/work/repo"));
        assert!(plan.contains("read-only"));
        let build = environment_hint(true, true, dir).unwrap();
        assert!(build.contains("allows writes inside it"));
    }

    #[test]
    fn a_runtime_is_current_only_with_the_pinned_commit_and_patches() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!runtime_current(dir.path()));
        std::fs::write(
            dir.path().join("runtime.json"),
            format!(
                r#"{{"commit":"{}","patches":"{}"}}"#,
                super::super::HERMES_AGENT_INSTALL_COMMIT,
                super::super::HERMES_MANAGED_PATCHES
            ),
        )
        .unwrap();
        assert!(runtime_current(dir.path()));
        std::fs::write(
            dir.path().join("runtime.json"),
            r#"{"commit":"0000","patches":"cron-shadow"}"#,
        )
        .unwrap();
        assert!(!runtime_current(dir.path()));
    }

    #[test]
    fn a_missing_runtime_says_how_to_get_one() {
        let dir = tempfile::tempdir().unwrap();
        if std::env::var_os(super::super::JUNE_HERMES_COMMAND_ENV).is_some() {
            return;
        }
        let error = runtime_command(dir.path()).unwrap_err();
        assert_eq!(error.code, "hermes_runtime_missing");
        assert!(error.message.contains("Open Sub Rosa once"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_cli_profile_grants_the_folder_only_to_a_build_run_and_never_the_apps_runtime() {
        let data = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let home = code_hermes_home(data.path());
        let runtime = data.path().join("hermes-runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        let work_dir = work.path().canonicalize().unwrap();
        for write_grant in [true, false] {
            let options = HeadlessOptions {
                data_dir: data.path(),
                working_dir: &work_dir,
                write_grant,
                model: "m",
                proxy_port: 1,
                proxy_token: "t",
                offer_checks: true,
            };
            let path = write_sandbox_profile_for_cli(&options, &home).unwrap();
            assert!(
                !path.starts_with(&home),
                "the profile must sit outside the jail"
            );
            let profile = std::fs::read_to_string(path).unwrap();
            let runtime = runtime.canonicalize().unwrap();
            assert!(
                !profile.contains(&format!("  (subpath \"{}\")\n", runtime.display())),
                "the app's venv is never a write root of a code run"
            );
            assert!(profile.contains(&format!(
                "(deny file-write* (subpath \"{}\"))",
                runtime.display()
            )));
            let denied = profile.contains(&format!(
                "(deny file-write* (subpath \"{}\"))",
                work_dir.display()
            ));
            assert_eq!(denied, !write_grant);
        }
    }

    /// The write jail, run for real: a plan run cannot write its folder even
    /// when the folder sits under `$TMPDIR` (a write root of the base
    /// profile), a build run can, and neither can write the app's venv.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_plan_run_really_cannot_write_its_folder_even_under_the_temp_dir() {
        if !Path::new(super::super::SANDBOX_EXEC_PATH).exists() {
            eprintln!("sandbox-exec is not available; skipped");
            return;
        }
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let data = tempfile::tempdir().unwrap();
        // tempdir() is under $TMPDIR, the case the audit found writable.
        let work = tempfile::tempdir().unwrap();
        let work_dir = work.path().canonicalize().unwrap();
        let hermes_home = code_hermes_home(data.path());
        std::fs::create_dir_all(&hermes_home).unwrap();
        let runtime = data.path().join("hermes-runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        let try_write = |write_grant: bool, target: &Path| -> bool {
            let profile =
                cli_sandbox_profile(&home, &runtime, &hermes_home, &work_dir, write_grant);
            let profile_path = data.path().join(format!("p-{write_grant}.sb"));
            std::fs::write(&profile_path, profile).unwrap();
            let _ = std::fs::remove_file(target);
            let status = std::process::Command::new(super::super::SANDBOX_EXEC_PATH)
                .arg("-f")
                .arg(&profile_path)
                .arg("/bin/sh")
                .arg("-c")
                .arg(format!("echo x > '{}'", target.display()))
                .stderr(Stdio::null())
                .status()
                .unwrap();
            status.success() && target.exists()
        };
        let in_folder = work_dir.join("f");
        assert!(!try_write(false, &in_folder), "plan run wrote its folder");
        assert!(
            try_write(true, &in_folder),
            "build run could not write its folder"
        );
        let in_runtime = runtime.canonicalize().unwrap().join("injected.py");
        assert!(
            !try_write(true, &in_runtime),
            "a code run wrote the app's venv"
        );
        // The run's own scratch stays writable in plan mode.
        let scratch = hermes_home.canonicalize().unwrap().join("scratch");
        assert!(
            try_write(false, &scratch),
            "plan run could not write its home"
        );
        // The timeline's stores and git's views, even under $TMPDIR, never.
        for name in ["code-timeline", "code-git-views"] {
            let dir = data.path().canonicalize().unwrap().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            assert!(
                !try_write(true, &dir.join("config")),
                "a code run wrote {name}"
            );
        }
    }

    /// A data folder under a write root of the jail (`/tmp`, `$TMPDIR`) is
    /// refused by the CLI; one elsewhere is not.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_data_folder_under_a_jail_root_is_named() {
        let under = tempfile::tempdir().unwrap();
        assert!(data_dir_jail_root(under.path()).is_some());
        // Not made yet, and named through the `/tmp` link: still under the
        // jail's `/private/tmp`.
        assert!(data_dir_jail_root(Path::new("/tmp/subrosa-not-made-yet/data")).is_some());
        let not_made = under.path().join("not").join("made");
        assert!(data_dir_jail_root(&not_made).is_some());
        let elsewhere = tempfile::Builder::new()
            .prefix("data-")
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        assert_eq!(data_dir_jail_root(elsewhere.path()), None);
    }

    #[test]
    fn a_path_is_resolved_as_far_as_it_exists() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        assert_eq!(
            resolve_as_far_as_it_exists(&dir.path().join("a/b")),
            Some(base.join("a/b"))
        );
        assert_eq!(
            resolve_as_far_as_it_exists(Path::new("relative-data")),
            Some(
                std::env::current_dir()
                    .unwrap()
                    .canonicalize()
                    .unwrap()
                    .join("relative-data")
            )
        );
        assert_eq!(
            resolve_as_far_as_it_exists(&dir.path().join("gone/../x")),
            None
        );
    }

    /// The working folder is the agent's to write: a data folder in it, or
    /// equal to it, is refused, made yet or not, named relatively or not.
    #[test]
    fn a_data_folder_in_the_working_folder_is_refused() {
        let outside = tempfile::Builder::new()
            .prefix("data-")
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        let working = outside.path().join("work");
        std::fs::create_dir_all(&working).unwrap();
        for data in [
            working.clone(),
            working.join("data"),
            working.join("not/made/yet"),
            working.join("./data"),
        ] {
            assert!(
                checked_data_dir(&data, Some(&working)).is_err(),
                "{} was accepted",
                data.display()
            );
        }
        let beside = outside.path().join("data");
        assert_eq!(
            checked_data_dir(&beside, Some(&working)).unwrap(),
            outside.path().canonicalize().unwrap().join("data")
        );
        assert!(checked_data_dir(&outside.path().join("gone/../x"), Some(&working)).is_err());
    }

    #[test]
    fn a_read_only_run_is_never_started_without_the_jail() {
        assert!(require_jail_for_read_only(true, false).is_ok());
        assert!(require_jail_for_read_only(true, true).is_ok());
        assert!(require_jail_for_read_only(false, true).is_ok());
        let refused = require_jail_for_read_only(false, false).unwrap_err();
        assert_eq!(refused.code, "hermes_bridge_sandbox_required");
    }
}
