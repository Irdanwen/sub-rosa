//! `june-api` sidecar manager — the core of the Sub Rosa fork.
//!
//! June already resolves the backend URL and bearer token from process env at
//! runtime (`JUNE_API_URL`, `OS_JUNE_LOCAL_DEV*`). This module turns the
//! Carpe Diem settings into a locally running `june-api` and points the client
//! at it, entirely at runtime:
//!
//! 1. read the base URL + API key from [`super::settings`];
//! 2. pick a free TCP port and generate a random bearer token;
//! 3. `set_var` the client-facing env (URL + local-dev bearer) in-process,
//!    which the June client reads on its next request (values are not cached);
//! 4. run `june-api` in local mode with the Carpe Diem upstream config —
//!    **desktop**: spawned as a child process with `JUNE__…` env for the port
//!    and the mode, and the two credentials written to its stdin;
//!    **mobile (iOS)**: subprocesses are forbidden, so the same server runs
//!    in-process on a Tokio task via the `june-embed` crate;
//! 5. poll `/livez` until ready, tracking status for the UI.
//!
//! The sidecar restarts when the key/URL change and is stopped on app exit.

use serde::Serialize;
#[cfg(desktop)]
use std::path::PathBuf;
#[cfg(desktop)]
use std::process::{Child, Command, Stdio};
use std::{
    net::TcpListener,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};

use super::local_session;
use super::settings;

/// Handle to the running backend. Killing it stops the backend: on desktop we
/// kill the child process, on mobile we resolve the in-process server's
/// graceful-shutdown future by dropping/sending on the oneshot.
#[cfg(desktop)]
type Backend = Child;
#[cfg(mobile)]
type Backend = tokio::sync::oneshot::Sender<()>;

/// Serializes a whole (re)start so two rapid settings changes can't spawn two
/// backends and orphan one. `spawn_sidecar` has no `.await`, so holding a plain
/// mutex across it is safe; restarts are infrequent and brief.
fn restart_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Local-dev user id handed to `june-api` (must start with `usr_`).
pub(crate) const LOCAL_USER_ID: &str = "usr_local";
/// App handle for the request-side guard (`ensure_ready_for_request`), set at
/// `setup`. Same global-handle pattern as `agent_hud`.
static APP: OnceLock<AppHandle> = OnceLock::new();

/// The app handle, for work that learns of a change far from any command
/// (the account noticing this device was signed out elsewhere).
pub(crate) fn app_handle() -> Option<AppHandle> {
    APP.get().cloned()
}

/// Where the running backend's pid is recorded, so a backend that outlives a
/// crashed app is found at the next launch (see `orphan`).
#[cfg(desktop)]
static ORPHAN_RECORD: OnceLock<PathBuf> = OnceLock::new();
/// How long a request-side heal waits for the restarted backend to report
/// Ready before letting the request proceed (and fail) as before. The
/// in-process server binds in well under a second; this only pads for the
/// health-check poll cadence.
#[cfg(mobile)]
const REQUEST_HEAL_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a desktop request waits for a sidecar that is still starting.
/// Bounded well under the health-check timeout: this only covers the boot
/// window, and a request that waits longer than this is better off failing.
#[cfg(desktop)]
const REQUEST_START_TIMEOUT: Duration = Duration::from_secs(20);
/// Emitted to the frontend whenever the sidecar status changes.
pub const SIDECAR_STATUS_EVENT: &str = "carpe-diem://sidecar-status";
/// How long to wait for `/livez` before declaring the sidecar failed. Generous
/// in debug because the fallback `cargo run` path may compile `june-api` first.
#[cfg(debug_assertions)]
pub(crate) const HEALTH_TIMEOUT: Duration = Duration::from_secs(150);
#[cfg(not(debug_assertions))]
pub(crate) const HEALTH_TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SidecarStatus {
    /// No API key yet — the app should show onboarding.
    Unconfigured,
    /// Spawned, waiting for `/livez`.
    Starting,
    /// Healthy and serving on the loopback port.
    Ready,
    /// Spawn or health check failed.
    Failed,
}

struct Process {
    child: Option<Backend>,
    port: u16,
    status: SidecarStatus,
    message: Option<String>,
    /// Bumped on every (re)start so a stale health check can't overwrite the
    /// status of a newer sidecar.
    generation: u64,
}

impl Default for Process {
    fn default() -> Self {
        Self {
            child: None,
            port: 0,
            status: SidecarStatus::Unconfigured,
            message: None,
            generation: 0,
        }
    }
}

/// Managed Tauri state wrapping the running sidecar process.
pub struct SidecarState(Mutex<Process>);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarStatusDto {
    pub status: SidecarStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub has_api_key: bool,
}

/// Registers state and starts the sidecar (if a key is configured) at app boot.
pub fn setup(app: &mut tauri::App) {
    app.manage(SidecarState(Mutex::new(Process::default())));
    let _ = APP.set(app.handle().clone());
    // Per build: a debug run beside the installed app keeps its own record.
    #[cfg(desktop)]
    if let Ok(dir) = crate::app_paths::app_local_data_dir(app.handle()) {
        let _ = ORPHAN_RECORD.set(dir.join(super::orphan::RECORD_FILE));
    }
    let handle = app.handle().clone();
    // Spawn off the setup thread: starting the backend must not block the UI.
    tauri::async_runtime::spawn(async move {
        // The backend a crashed run left behind goes first: it still holds
        // the key and a port. Terminating it can wait up to a second.
        #[cfg(desktop)]
        if let Some(path) = ORPHAN_RECORD.get().cloned() {
            let _ = tauri::async_runtime::spawn_blocking(move || super::orphan::reap(&path)).await;
        }
        start_or_mark_unconfigured(&handle);
    });
}

/// Restart the sidecar after the Carpe Diem settings change. Runs in the
/// background so the triggering IPC command returns promptly.
pub fn on_settings_changed(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        start_or_mark_unconfigured(&app);
    });
}

/// Kill the child on app exit.
pub fn shutdown(app: &AppHandle) {
    stop_child(app);
}

/// Mobile resume hook: iOS can reclaim the loopback listener while the app
/// is suspended, leaving `JUNE_API_URL` pointing at a dead port ("error
/// sending request" on the next call). On foreground, probe `/livez` and
/// restart the embedded server if it stopped answering.
#[cfg(mobile)]
pub fn ensure_alive(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let port = app
            .try_state::<SidecarState>()
            .and_then(|state| state.0.lock().ok().map(|process| process.port))
            .unwrap_or(0);
        if port != 0 && !probe(port).await {
            on_settings_changed(&app);
        }
    });
}

/// Request-side guard (mobile): make sure the embedded backend answers before
/// a June API call goes out. `ensure_alive` heals asynchronously on resume,
/// so a request fired right after foregrounding can race the restart and hit
/// the dead port anyway; probing (and healing) here closes that window.
/// Best-effort by design: on Failed/Unconfigured or timeout the request
/// proceeds and surfaces its own error, exactly as it would have without
/// this guard.
#[cfg(mobile)]
pub async fn ensure_ready_for_request() {
    let Some(app) = APP.get() else { return };
    match sidecar_snapshot(app) {
        None | Some((SidecarStatus::Unconfigured, _)) => return,
        // A restart is already underway (resume hook or a concurrent
        // request); just wait for it below.
        Some((SidecarStatus::Starting, _)) => {}
        Some((SidecarStatus::Ready, port)) if port != 0 && probe(port).await => return,
        // Ready-but-dead (iOS reclaimed the listener) or Failed: restart.
        Some(_) => on_settings_changed(app),
    }
    let started = Instant::now();
    while started.elapsed() < REQUEST_HEAL_TIMEOUT {
        tokio::time::sleep(Duration::from_millis(200)).await;
        match sidecar_snapshot(app) {
            Some((SidecarStatus::Starting, _)) => {}
            // The restart just triggered may not have flipped the status to
            // Starting yet, so a Ready here can be stale — trust it only once
            // the port actually answers.
            Some((SidecarStatus::Ready, port)) => {
                if port != 0 && probe(port).await {
                    return;
                }
            }
            // Failed, Unconfigured, or lost state: the request should go out
            // now and fail on its own terms.
            _ => return,
        }
    }
}

/// Request-side guard (desktop): the sidecar is spawned off the setup thread,
/// so the first request of a session can run before the backend URL is
/// published and fail with `backend_not_ready` on a perfectly healthy app.
/// Wait, bounded, for the URL to appear.
///
/// Readiness is asked of `june_api::backend_url_published`, the same resolver
/// the request itself will use. Asking anything else is how this guard broke:
/// it used to read `JUNE_API_URL` from the environment, and when the session
/// moved into process memory the variable stopped being written, so the check
/// was false forever and every request slept the full timeout before going
/// out. `src-tauri/tests/backend_readiness_guard.rs` keeps it that way.
///
/// Nothing is healed here, unlike the mobile twin: a desktop child process
/// keeps its listener for the life of the app, so the only gap to close is
/// the boot window. Returns immediately when there is nothing to wait for -
/// no key stored, or a sidecar that already failed.
#[cfg(desktop)]
pub async fn ensure_ready_for_request() {
    if crate::june_api::backend_url_published() || !settings::is_configured() {
        return;
    }
    let started = Instant::now();
    while started.elapsed() < REQUEST_START_TIMEOUT {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if crate::june_api::backend_url_published() {
            return;
        }
        // A failed spawn will never publish a URL; let the request fail now
        // instead of holding it for the full timeout.
        if let Some(app) = APP.get() {
            if matches!(sidecar_snapshot(app), Some((SidecarStatus::Failed, _))) {
                return;
            }
        }
    }
}

/// One line for the diagnostics bundle: state, port and the last message,
/// never the token.
pub fn status_for_diagnostics(app: &AppHandle) -> Option<String> {
    app.try_state::<SidecarState>().and_then(|state| {
        state.0.lock().ok().map(|process| {
            format!(
                "status={:?} port={} generation={} message={}",
                process.status,
                process.port,
                process.generation,
                process.message.as_deref().unwrap_or("-")
            )
        })
    })
}

fn sidecar_snapshot(app: &AppHandle) -> Option<(SidecarStatus, u16)> {
    app.try_state::<SidecarState>().and_then(|state| {
        state
            .0
            .lock()
            .ok()
            .map(|process| (process.status, process.port))
    })
}

/// One `/livez` probe against the loopback backend. Short timeout: a live
/// in-process server answers in single-digit milliseconds. The headless code
/// CLI waits on its desktop backend with it too.
pub(crate) async fn probe(port: u16) -> bool {
    let Ok(client) = crate::http_client::loopback(Duration::from_secs(2)).build() else {
        return false;
    };
    let url = format!("http://127.0.0.1:{port}/livez");
    matches!(
        client.get(&url).send().await,
        Ok(response) if response.status().is_success()
    )
}

#[tauri::command]
pub fn carpe_diem_sidecar_status(state: State<'_, SidecarState>) -> SidecarStatusDto {
    let has_api_key = settings::is_configured();
    match state.0.lock() {
        Ok(process) => SidecarStatusDto {
            status: process.status,
            port: (process.port != 0).then_some(process.port),
            message: process.message.clone(),
            has_api_key,
        },
        Err(_) => SidecarStatusDto {
            status: SidecarStatus::Failed,
            port: None,
            message: Some("Sidecar state was poisoned.".to_string()),
            has_api_key,
        },
    }
}

/// Manually (re)start the sidecar — used by the "retry" affordance in the UI.
#[tauri::command]
pub fn carpe_diem_restart_sidecar(app: AppHandle) {
    on_settings_changed(&app);
}

// --- internals -------------------------------------------------------------

fn start_or_mark_unconfigured(app: &AppHandle) {
    // One restart at a time: guards against two concurrent settings changes
    // each spawning a backend and orphaning one (and racing the process env).
    let _guard = restart_lock()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if !settings::is_configured() {
        stop_child(app);
        set_status(app, SidecarStatus::Unconfigured, None, None);
        return;
    }
    spawn_sidecar(app);
}

fn spawn_sidecar(app: &AppHandle) {
    stop_child(app);

    let Some((base_url, key)) = settings::credentials() else {
        set_status(app, SidecarStatus::Unconfigured, None, None);
        return;
    };

    let port = match free_port() {
        Ok(port) => port,
        Err(error) => {
            set_status(
                app,
                SidecarStatus::Failed,
                None,
                Some(format!("Couldn't reserve a local port: {error}")),
            );
            return;
        }
    };
    // 256 bits of CSPRNG, hex. A UUIDv4 carries 122 and would be plenty against
    // guessing a loopback bearer, but a session token is not a UUID: it has no
    // structure worth reading, and matching the convention for local tokens
    // costs nothing.
    let token = local_session::new_bearer_token();

    match start_backend(app, port, &token, &base_url, key.expose_str()) {
        Ok(backend) => {
            // Only after a successful start do we point the June client at the
            // new backend. june_api_url() / access_token() read this on every
            // request and cache nothing, so it takes effect for the next call.
            // Published here (not before spawn) so a failed spawn never leaves
            // the client aimed at a dead port. `start_or_mark_unconfigured`
            // holds the restart lock, so these writes are never concurrent.
            //
            // In process memory, deliberately, and NOT in the environment: the
            // environment is copied into every child, so a token written there
            // would be handed to the Hermes runtime and the Swift helpers, none
            // of which need it (see `local_session`).
            local_session::publish(local_session::LocalSession {
                api_url: format!("http://127.0.0.1:{port}"),
                bearer_token: crate::redacted::Redacted::new(token.clone()),
                user_id: LOCAL_USER_ID.to_string(),
            });
            #[cfg(desktop)]
            if let Some(path) = ORPHAN_RECORD.get() {
                super::orphan::remember(path, backend.id());
            }
            let generation = store_child(app, backend, port);
            set_status(app, SidecarStatus::Starting, Some(port), None);
            spawn_health_check(app.clone(), port, generation);
        }
        Err(error) => {
            set_status(
                app,
                SidecarStatus::Failed,
                Some(port),
                Some(format!("Couldn't start the local backend: {error}")),
            );
        }
    }
}

/// Desktop backend: spawn the `june-api` binary as a child process.
#[cfg(desktop)]
fn start_backend(
    app: &AppHandle,
    port: u16,
    token: &str,
    base_url: &str,
    key: &str,
) -> std::io::Result<Backend> {
    spawn_with_secrets(build_command(app, port, token, base_url, key), token, key)
}

/// Spawns a backend command built by [`configure_backend`] and hands it the
/// two credentials. Without an app handle, so the headless code CLI starts its
/// backend the same way (ADR-0123).
#[cfg(desktop)]
pub(crate) fn spawn_with_secrets(
    mut command: Command,
    token: &str,
    key: &str,
) -> std::io::Result<Backend> {
    use std::io::Write;
    // Held for its stop (a group of its own on macOS and Linux, its job on
    // Windows): the only processes a group stop reaches (lot X1).
    let mut child = crate::hermes_bridge::process_kill::spawn_held(&mut command)?;
    // Hand the credentials over on the pipe and close it: the backend reads
    // to EOF before it binds. A child that cannot take them is a child that
    // will not start, which is the failure the caller already handles.
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        return Err(std::io::Error::other(
            "the backend's stdin was not a pipe; credentials could not be delivered",
        ));
    };
    if let Err(error) = stdin.write_all(stdin_secrets(token, key).as_bytes()) {
        let _ = child.kill();
        return Err(error);
    }
    drop(stdin);
    Ok(child)
}

/// Mobile backend: run the same server in-process (`june-embed`) on a Tokio
/// task. The returned oneshot sender is the kill switch — dropping it (or
/// sending on it) resolves the server's graceful-shutdown future.
#[cfg(mobile)]
fn start_backend(
    app: &AppHandle,
    port: u16,
    token: &str,
    base_url: &str,
    key: &str,
) -> std::io::Result<Backend> {
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let options = june_embed::EmbedOptions {
        port,
        bearer_token: token.to_string(),
        user_id: LOCAL_USER_ID.to_string(),
        upstream_base_url: base_url.to_string(),
        upstream_api_key: key.to_string(),
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Resolve on either an explicit stop or the sender being dropped by a
        // restart — both mean "this backend generation is done".
        let shutdown = async move {
            let _ = shutdown_rx.await;
        };
        if let Err(error) = june_embed::serve(options, shutdown).await {
            // Bind/config errors surface here (there is no spawn error on the
            // in-process path). The health-check timeout would eventually flag
            // it, but reporting now gives the UI a real message immediately.
            set_status(
                &app,
                SidecarStatus::Failed,
                Some(port),
                Some(format!("Couldn't start the local backend: {error}")),
            );
        }
    });
    Ok(shutdown_tx)
}

/// The JSON body budget for the local sidecar. The catalog default (512 KiB in
/// `config.toml`) sizes a public deployment; this one listens on loopback for a
/// single client, and that client sends whole conversations — a long agent
/// thread, or a vision turn carrying a base64 image, runs past 512 KiB and used
/// to come back as an unexplained `413 Failed to buffer the request body`
/// mid-task. Matches the iOS in-process server, which already raises it for the
/// same reason (`june-embed`), so both shells accept the same turn.
#[cfg(desktop)]
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;

/// The sidecar's own log, next to the app's other logs.
///
/// It is the only component that sees what the operator actually answered: it
/// classifies every upstream response, and a status that is neither 402 nor
/// 429/503 becomes one opaque `502 upstream_provider_failed` by the time the
/// agent runtime reports it. The detail behind that - the real status, the
/// body size, the model - is logged here (`june_providers` at info) and was
/// then thrown away: a `Command` inherits the app's own stdout, which is
/// nowhere at all when the app was launched from the Finder.
///
/// So a provider failure was undiagnosable after the fact, which is exactly
/// when anyone looks. Now it survives.
#[cfg(desktop)]
const SIDECAR_LOG_FILE: &str = "june-api.log";

/// Truncate rather than grow without end. One run of a long agent session is a
/// few hundred KB of JSON lines; this keeps roughly the last few sessions,
/// which is the window anyone debugging a failure cares about.
#[cfg(desktop)]
const SIDECAR_LOG_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Point the child's stdout and stderr at that log.
///
/// Best-effort throughout: a log that cannot be opened must never stop the
/// backend from starting. Failing here would trade a diagnosable app for one
/// that does not run.
#[cfg(desktop)]
fn attach_sidecar_log(app: &AppHandle, command: &mut Command) {
    let Ok(dir) = app.path().app_log_dir() else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(SIDECAR_LOG_FILE);
    // A restart past the cap starts the file over, every other restart adds
    // to it; the policy lives in one place with the dictation log's.
    let Ok(out) = crate::app_paths::open_capped_log(&path, SIDECAR_LOG_MAX_BYTES) else {
        return;
    };
    let Ok(err) = out.try_clone() else {
        return;
    };
    command.stdout(Stdio::from(out)).stderr(Stdio::from(err));
}

/// Common `JUNE__…` env for the child: local mode + Carpe Diem upstream.
#[cfg(desktop)]
fn apply_june_api_env(
    app: &AppHandle,
    command: &mut Command,
    port: u16,
    token: &str,
    base_url: &str,
    key: &str,
) {
    attach_sidecar_log(app, command);
    let _ = (token, key);
    configure_backend(command, port, base_url);
}

/// The backend's environment, without an app handle (the headless code CLI
/// uses it too, ADR-0123).
#[cfg(desktop)]
pub(crate) fn configure_backend(command: &mut Command, port: u16, base_url: &str) {
    // The endpoint the backend serves on: the code rules read a secret file
    // only for a model that runs in a TEE, on the V1 endpoint (lot C3.5).
    crate::code::rules::secrets::use_backend_base(base_url);
    configure_backend_env(command, port, base_url);
}

/// [`configure_backend`] without telling the code rules which endpoint the
/// process's backend is on: a backend a team's turn starts for itself in the
/// app (lot C7.6, pass 2) is not the process's, and must not change what the
/// rules believe of it.
#[cfg(desktop)]
pub(crate) fn configure_backend_env(command: &mut Command, port: u16, base_url: &str) {
    // The environment names the port and the mode. The two credentials, the
    // session bearer and the upstream key, are written to the child's stdin
    // by `spawn_with_secrets` (`JUNE_SECRETS_ON_STDIN`): a process's
    // environment is readable by any other process of the same user with
    // `ps eww`, a pipe is not. `tests/sidecar_secrets_on_stdin.rs` keeps them
    // off `.env`.
    command
        .env("JUNE__SERVER__HOST", "127.0.0.1")
        .env("JUNE__SERVER__PORT", port.to_string())
        .env("JUNE__SERVER__MAX_JSON_BYTES", MAX_JSON_BYTES.to_string())
        .env("JUNE__LOCAL_DEV__ENABLED", "true")
        .env("JUNE__LOCAL_DEV__USER_ID", LOCAL_USER_ID)
        .env("JUNE__UPSTREAMS__VENICE__BASE_URL", base_url)
        .env(SECRETS_ON_STDIN_ENV, "1")
        .stdin(Stdio::piped());
    // Both build_command variants funnel through here — keeps the june-api
    // child from opening a terminal window on Windows.
    crate::win_console::hide_console(command);
}

/// The variable that tells the backend to read `key=value` secrets from its
/// stdin until EOF. Mirrors `june_config::SECRETS_ON_STDIN_ENV`; the name does
/// not start with `JUNE__`, so the backend's env provider never treats it as
/// a config key.
#[cfg(desktop)]
const SECRETS_ON_STDIN_ENV: &str = "JUNE_SECRETS_ON_STDIN";

/// The lines the backend reads on stdin. One config path per line; the
/// values never contain a newline (a bearer is base64url, a key is `cdm_`
/// plus base62), and the backend refuses a line it cannot parse rather than
/// starting without a credential.
#[cfg(desktop)]
fn stdin_secrets(token: &str, key: &str) -> String {
    format!("local_dev.bearer_token={token}\nupstreams.venice.api_key={key}\n")
}

#[cfg(desktop)]
fn build_command(app: &AppHandle, port: u16, token: &str, base_url: &str, key: &str) -> Command {
    let mut command = backend_program(bundled_sidecar_cwd(app));
    apply_june_api_env(app, &mut command, port, token, base_url, key);
    command
}

/// The backend program of this build and the folder it runs in, without an
/// app handle (the headless code CLI starts the same one, ADR-0123).
#[cfg(all(desktop, debug_assertions))]
pub(crate) fn backend_program(_resource_dir: Option<PathBuf>) -> Command {
    let api_dir = dev_june_api_dir();
    let prebuilt = api_dir.join("target/debug/june");
    let mut command = if prebuilt.exists() {
        let mut command = Command::new(prebuilt);
        command.arg("serve");
        command
    } else {
        // First run without a prebuilt binary: cargo compiles then serves.
        let mut command = Command::new("cargo");
        command.args(["run", "-p", "june", "--", "serve"]);
        command
    };
    // CWD = june-api so Figment finds `config.toml` (pricing fallback catalog).
    command.current_dir(&api_dir);
    command
}

#[cfg(all(desktop, not(debug_assertions)))]
pub(crate) fn backend_program(resource_dir: Option<PathBuf>) -> Command {
    // Release: run the bundled `june-api` sidecar shipped next to the app
    // binary (declared as `externalBin`; see Phase 5). CWD is set to the
    // resource dir so the bundled `config.toml` is found.
    let mut command = Command::new(bundled_sidecar_path());
    command.arg("serve");
    if let Some(dir) = resource_dir {
        command.current_dir(dir);
    }
    command
}

#[cfg(all(desktop, debug_assertions))]
fn dev_june_api_dir() -> PathBuf {
    // <repo>/src-tauri -> <repo>/june-api
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|repo| repo.join("june-api"))
        .unwrap_or_else(|| PathBuf::from("june-api"))
}

#[cfg(all(desktop, not(debug_assertions)))]
fn bundled_sidecar_path() -> PathBuf {
    // Tauri places `externalBin` next to the main executable. The plain name
    // (without the target-triple suffix) is what ships inside the bundle.
    let name = if cfg!(windows) {
        "june-api.exe"
    } else {
        "june-api"
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

#[cfg(desktop)]
fn bundled_sidecar_cwd(app: &AppHandle) -> Option<PathBuf> {
    // Bundled `config.toml` lives under the resource dir (see Phase 5).
    app.path().resource_dir().ok()
}

pub(crate) fn free_port() -> std::io::Result<u16> {
    // Bind to port 0, read the assigned port, then drop the listener. A small
    // race exists before the child binds, but the child binds immediately.
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    Ok(port)
}

fn spawn_health_check(app: AppHandle, port: u16, generation: u64) {
    tauri::async_runtime::spawn(async move {
        let client = crate::http_client::loopback(Duration::from_secs(3))
            .build()
            .ok();
        let url = format!("http://127.0.0.1:{port}/livez");
        let started = Instant::now();
        loop {
            if is_stale(&app, generation) {
                return;
            }
            if let Some(client) = &client {
                if let Ok(response) = client.get(&url).send().await {
                    if response.status().is_success() {
                        if !is_stale(&app, generation) {
                            set_status(&app, SidecarStatus::Ready, Some(port), None);
                        }
                        return;
                    }
                }
            }
            if started.elapsed() > HEALTH_TIMEOUT {
                if !is_stale(&app, generation) {
                    set_status(
                        &app,
                        SidecarStatus::Failed,
                        Some(port),
                        Some("The local backend didn't become ready in time.".to_string()),
                    );
                }
                return;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    });
}

/// Stop a backend handle: kill + reap the child process on desktop, resolve
/// the in-process server's shutdown future on mobile.
#[cfg(desktop)]
fn kill_backend(mut backend: Backend) {
    let pid = backend.id();
    let _ = backend.kill();
    let _ = backend.wait();
    if let Some(path) = ORPHAN_RECORD.get() {
        super::orphan::forget(path, pid);
    }
}

#[cfg(mobile)]
fn kill_backend(backend: Backend) {
    // Sending (or just dropping the sender) resolves the graceful-shutdown
    // future inside `june_embed::serve`.
    let _ = backend.send(());
}

fn store_child(app: &AppHandle, child: Backend, port: u16) -> u64 {
    if let Some(state) = app.try_state::<SidecarState>() {
        if let Ok(mut process) = state.0.lock() {
            process.generation += 1;
            // Reap any backend we're replacing (should be None after
            // stop_child; this guards the belt-and-suspenders case of a
            // leftover handle).
            if let Some(previous) = process.child.take() {
                kill_backend(previous);
            }
            process.child = Some(child);
            process.port = port;
            process.status = SidecarStatus::Starting;
            process.message = None;
            return process.generation;
        }
    }
    0
}

fn stop_child(app: &AppHandle) {
    // The session goes first: a request made between the kill and the next
    // publish must fail closed rather than aim at a port that is gone, or at
    // one the OS has since handed to something else.
    local_session::clear();
    if let Some(state) = app.try_state::<SidecarState>() {
        if let Ok(mut process) = state.0.lock() {
            // Bump generation so any in-flight health check for the old child
            // becomes stale and won't report Ready after we've killed it.
            process.generation += 1;
            if let Some(child) = process.child.take() {
                kill_backend(child);
            }
        }
    }
}

fn is_stale(app: &AppHandle, generation: u64) -> bool {
    app.try_state::<SidecarState>()
        .and_then(|state| {
            state
                .0
                .lock()
                .ok()
                .map(|process| process.generation != generation)
        })
        .unwrap_or(true)
}

fn set_status(app: &AppHandle, status: SidecarStatus, port: Option<u16>, message: Option<String>) {
    if let Some(state) = app.try_state::<SidecarState>() {
        if let Ok(mut process) = state.0.lock() {
            process.status = status;
            if let Some(port) = port {
                process.port = port;
            }
            process.message = message.clone();
        }
    }
    let _ = app.emit(
        SIDECAR_STATUS_EVENT,
        SidecarStatusDto {
            status,
            port,
            message,
            has_api_key: settings::is_configured(),
        },
    );
}
