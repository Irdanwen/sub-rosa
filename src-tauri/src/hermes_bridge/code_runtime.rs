//! A Code mode runtime of its own (lot C4.1b, ADR-0127 and ADR-0140
//! addenda 2026-11-15).
//!
//! The app's sandboxed runtime is one process for every chat, its profile
//! fixed at its spawn: it cannot carry one run's network list, and the run
//! card said "Network not filtered". A chat in Code mode now gets a runtime
//! process of its own, for as long as its run is followed:
//!
//! - launched by `spawn_in_run` with a mark of its own, under a profile of
//!   its own (the sandboxed runtime's jail over the same home, the run's
//!   folder, its own temp folder), which ends on the run's network: the
//!   kernel refuses every connection but the run's loopback ports;
//! - given its run's egress proxy (`RunProxy`, lot C4.1), whose ledger is
//!   the app's database, and an environment that is a closed list
//!   (`headless::close_the_environment_from`, the CLI's);
//! - with the runtime's three hosts closed as for the CLI: its update check
//!   answered by the app (`.update_check`), the model windows written in
//!   its own cache (`context_length_cache.yaml`, from the operator's
//!   catalog, the runtime's minimum otherwise), the scanner download off
//!   (`TIRITH_ENABLED=0`);
//! - stopped through the reaper (`kill_process_group`: what descends from
//!   it, shares its session or carries its mark) when Code mode stops, when
//!   its run changes, when it dies, and when the app quits.
//!
//! It shares the sandboxed home with the shared runtime: the conversation
//! is the same row of the same `state.db`, read and resumed by either. Its
//! `config.yaml` is the home's: written by the same code, and shaped as
//! trusted only when every runtime the home serves is on a trusted folder
//! (`code::trust::runtime::home_trusted`). The chats without Code mode keep
//! the shared runtime.
//!
//! At most [`MAX_CODE_RUNTIMES`] at once (measured cost: see ADR-0127,
//! addendum of 2026-11-15): past it, a chat's message in Code mode is
//! refused with a sentence saying which gesture frees one, never sent
//! through the shared runtime unfiltered.

#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use super::{HermesBridge, HermesBridgeConnection};
use crate::domain::types::AppError;

/// The most Code mode runtimes of their own at once.
pub(crate) const MAX_CODE_RUNTIMES: usize = 2;

/// The runtime's own minimum window (`MINIMUM_CONTEXT_LENGTH` of the
/// pinned runtime), written when the catalog does not say a model's.
const MIN_CONTEXT_LENGTH: i64 = 64_000;

/// The runtime's cache of model windows, under its home.
pub(crate) const CONTEXT_CACHE_FILE: &str = "context_length_cache.yaml";

/// The runtime's own cache of the third-party model catalog
/// (`openrouter.ai/api/v1/models`), under its home, read instead of asking
/// while its file is less than an hour old (its `_MODEL_CACHE_TTL`).
pub(crate) const METADATA_CACHE_FILE: &str = "cache/openrouter_model_metadata.json";

/// One live Code mode runtime.
struct CodeRuntime {
    run_id: String,
    folder: PathBuf,
    hermes_home: PathBuf,
    child: Child,
    connection: HermesBridgeConnection,
    egress: Option<crate::code::egress_proxy::RunProxy>,
}

static RUNTIMES: std::sync::LazyLock<Mutex<HashMap<String, CodeRuntime>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// One start at a time.
static STARTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn runtimes() -> std::sync::MutexGuard<'static, HashMap<String, CodeRuntime>> {
    RUNTIMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRuntimeRequest {
    pub session_id: String,
}

/// The chat's own runtime, or none: the chat is not in Code mode, its
/// conversation is not the sandboxed home's, or nothing jails on this
/// machine. Then the chat keeps the shared runtime (and the card says what
/// that runtime's network is).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRuntimeConnection {
    pub connection: Option<HermesBridgeConnection>,
    pub run_id: Option<String>,
}

const NONE: CodeRuntimeConnection = CodeRuntimeConnection {
    connection: None,
    run_id: None,
};

/// Ensures the runtime of a chat in Code mode, and says how to reach it.
#[tauri::command]
pub async fn code_runtime_connect(
    app: AppHandle,
    bridge: State<'_, HermesBridge>,
    request: CodeRuntimeRequest,
) -> Result<CodeRuntimeConnection, AppError> {
    connect(&app, &bridge, request.session_id.trim()).await
}

async fn connect(
    app: &AppHandle,
    bridge: &HermesBridge,
    session_id: &str,
) -> Result<CodeRuntimeConnection, AppError> {
    // Not a stored conversation's id (a draft, a temporary chat): nothing
    // of its own.
    if super::session_owner::valid_session_id(session_id).is_err() {
        return Ok(NONE);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, bridge);
        Ok(NONE)
    }
    #[cfg(target_os = "macos")]
    {
        if !super::sandbox_profile::jail_engages() {
            return Ok(NONE);
        }
        // The chat's run, followed; none when the chat is not in Code mode.
        let Some((run_id, folder)) = crate::code_review::followed_run(app, session_id).await?
        else {
            stop(session_id);
            return Ok(NONE);
        };
        // Only a conversation of the sandboxed home: an unrestricted chat
        // stays on its runtime, which nothing jails.
        let data_dir = crate::app_paths::app_data_dir(app)
            .map_err(|error| AppError::new("code_runtime_failed", error.to_string()))?;
        let shared_home = data_dir.join(super::home_split::SHARED_HOME);
        if super::session_owner::owner_of(&shared_home, session_id).await
            != super::session_owner::Owner::Sandboxed
        {
            return Ok(NONE);
        }
        let _start = STARTS.lock().await;
        if let Some(connection) = live(session_id, &run_id, &folder) {
            // Its catalog cache kept fresh while it is used (an hour old,
            // the runtime would ask a third party again).
            let home = PathBuf::from(&connection.hermes_home);
            let generation = crate::providers::generation_model();
            if let Err(error) = freshen_model_metadata(&home, &[(generation, None)]) {
                tracing::warn!(%error, "the runtime's catalog cache was not refreshed");
            }
            return Ok(CodeRuntimeConnection {
                connection: Some(connection),
                run_id: Some(run_id),
            });
        }
        stop(session_id);
        if runtimes().len() >= MAX_CODE_RUNTIMES {
            return Err(AppError::new(
                "code_runtime_limit",
                "Two chats in Code mode already run. Turn Code mode off in one of them, then send this message again.",
            ));
        }
        let connection = start(app, bridge, session_id, &run_id, &folder).await?;
        Ok(CodeRuntimeConnection {
            connection: Some(connection),
            run_id: Some(run_id),
        })
    }
}

/// The session's runtime when it still runs, for this run and folder.
fn live(session_id: &str, run_id: &str, folder: &Path) -> Option<HermesBridgeConnection> {
    let mut map = runtimes();
    let runtime = map.get_mut(session_id)?;
    let running = matches!(runtime.child.try_wait(), Ok(None));
    (running && runtime.run_id == run_id && runtime.folder == folder)
        .then(|| runtime.connection.clone())
}

/// Stops the chat's own runtime, if it has one, through the reaper; its
/// run's proxy closes after it (its last rows written).
pub(crate) fn stop(session_id: &str) {
    let removed = runtimes().remove(session_id);
    if let Some(runtime) = removed {
        end(session_id, runtime);
    }
}

/// Stops every Code mode runtime (the app quits).
pub(crate) fn stop_all() {
    let all: Vec<(String, CodeRuntime)> = runtimes().drain().collect();
    for (session_id, runtime) in all {
        end(&session_id, runtime);
    }
}

fn end(session_id: &str, mut runtime: CodeRuntime) {
    #[cfg(unix)]
    super::kill_process_group(runtime.child.id());
    let _ = runtime.child.kill();
    let _ = runtime.child.wait();
    crate::code::trust::runtime::no_longer_serving(&runtime.hermes_home, session_id);
    crate::code::service::forget_run_spawn(&runtime.run_id);
    if let Some(egress) = runtime.egress.take() {
        let lost = egress.close();
        if lost > 0 {
            tracing::warn!(lost, "a Code mode run's egress rows were lost");
        }
    }
}

/// A short, stable name of a session for its files (its profile, its temp
/// folder, its log): FNV-1a over the id, never the id itself.
fn short(session_id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in session_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08x}", hash & 0xffff_ffff)
}

/// The profile file and the temp folder of a session's runtime.
pub(crate) fn names(session_id: &str) -> (String, String) {
    let short = short(session_id);
    (
        format!("hermes-sandbox-code-{short}.sb"),
        format!("sr-jc{short}"),
    )
}

/// Writes the runtime's cache of model windows (`context_length_cache.yaml`,
/// the pinned runtime's own format, keyed `model@base_url`): each model of
/// `models`, and each of its reasoning-effort aliases (the desktop's way of
/// carrying an effort in the model name), at its window when the catalog
/// says one, the runtime's minimum otherwise. The runtime reads it before
/// asking anyone (its resolution order, step 1). The other entries of the
/// same `base_url` are kept, those of an earlier proxy port dropped.
pub(crate) fn write_context_cache(
    hermes_home: &Path,
    base_url: &str,
    models: &[(String, Option<i64>)],
) -> std::io::Result<()> {
    let path = hermes_home.join(CONTEXT_CACHE_FILE);
    let suffix = format!("@{base_url}");
    let mut entries = serde_json::Map::new();
    if let Some(kept) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("context_lengths").cloned())
        .and_then(|value| value.as_object().cloned())
    {
        for (key, value) in kept {
            if key.ends_with(&suffix) && value.as_i64().is_some_and(|tokens| tokens > 0) {
                entries.insert(key, value);
            }
        }
    }
    for (model, window) in models {
        let tokens = window
            .filter(|tokens| *tokens >= MIN_CONTEXT_LENGTH)
            .unwrap_or(MIN_CONTEXT_LENGTH);
        let mut names = vec![model.clone()];
        names.extend(
            super::provider_proxy::REASONING_EFFORTS
                .iter()
                .map(|effort| {
                    format!(
                        "{model}{}{effort}",
                        super::provider_proxy::REASONING_EFFORT_ALIAS_MARKER
                    )
                }),
        );
        for name in names {
            entries.insert(format!("{name}{suffix}"), serde_json::json!(tokens));
        }
    }
    // JSON is YAML: the runtime reads it with `yaml.safe_load`.
    let body = serde_json::json!({ "context_lengths": entries }).to_string();
    super::home_prep::write_owned(&path, &body)
}

/// Writes the runtime's catalog cache, dated now (lot C4.1b): each of
/// `models` with the operator's window (the runtime's minimum otherwise),
/// nothing else. The runtime then reads the file instead of asking
/// `openrouter.ai` for an hour; the app writes it again at every Code mode
/// message. Measured: without it the pinned runtime asks at every agent it
/// builds (`model_tools`'s tool-search gate looks the default model up with
/// no endpoint, which skips every cache but this one). What was there is
/// never read: the jail may write that folder, and the app reads nothing
/// of it back; it is replaced, never followed (`write_owned`). The runtime
/// prices the app's own provider without it.
pub(crate) fn freshen_model_metadata(
    hermes_home: &Path,
    models: &[(String, Option<i64>)],
) -> std::io::Result<()> {
    let path = hermes_home.join(METADATA_CACHE_FILE);
    let mut entries = serde_json::Map::new();
    for (model, window) in models {
        let tokens = window
            .filter(|tokens| *tokens >= MIN_CONTEXT_LENGTH)
            .unwrap_or(MIN_CONTEXT_LENGTH);
        entries.insert(
            model.clone(),
            serde_json::json!({
                "context_length": tokens,
                "max_completion_tokens": 4096,
                "name": model,
                "pricing": {}
            }),
        );
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    super::home_prep::write_owned(&path, &serde_json::Value::Object(entries).to_string())
}

/// The operator's text models and their windows, read through the app's
/// backend in 5 s at most; the generation model alone when they cannot be.
async fn catalog_windows(generation_model: &str) -> Vec<(String, Option<i64>)> {
    let listed = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        crate::june_api::list_models("text"),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let mut models: Vec<(String, Option<i64>)> = listed
        .into_iter()
        .map(|entry| (entry.id, entry.context_tokens))
        .collect();
    if !models.iter().any(|(id, _)| id == generation_model) {
        models.push((generation_model.to_string(), None));
    }
    models
}

/// Every loopback port a Code mode runtime may reach: the app's provider
/// proxy, its own dashboard, its run's proxy, the code service, the notes'
/// relay and the local MCP servers the person set. The same list opens
/// the jail's loopback and closes everything else at the profile's end.
pub(crate) fn loopback_ports(
    provider_proxy: u16,
    own: u16,
    egress: u16,
    others: &[u16],
) -> Vec<u16> {
    let mut ports = vec![provider_proxy, own, egress];
    ports.extend_from_slice(others);
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// The environment and arguments of a Code mode runtime's command, from
/// what the app set: its isolation, toolchain, run's proxy, folder trust,
/// session, mark and temp folder, then the closed list of `person` (the
/// environment the app runs in). Shared by the app and the measures of the
/// gate (`code_runtime_tests`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_command(
    cmd: &mut Command,
    hermes_home: &Path,
    folder: &Path,
    token: &str,
    egress_env: &[(String, String)],
    status: &crate::code::trust::Status,
    mark: &str,
    jail_tmp_for_env: Option<&Path>,
    person: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) {
    let hint = super::environment_hint_for_spawn(false, true, Some(folder));
    super::apply_isolated_hermes_env(cmd, hermes_home, token, hint.as_deref());
    crate::code::toolchain::apply_runtime_env(cmd, hermes_home, Some(folder));
    for (name, value) in egress_env {
        cmd.env(name, value);
    }
    // No scanner download at every session (ADR-0127 addendum), no `.pyc`
    // beside the app's runtime.
    cmd.env("TIRITH_ENABLED", "0")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    // Started in its home, given the folder by `TERMINAL_CWD`, git disarmed
    // in a folder not trusted. Not remembered as the home's spawn: that is
    // the shared runtime's record.
    let _ = crate::code::trust::runtime::prepare_with(cmd, hermes_home, Some(folder), Some(status));
    super::sandbox_profile::own_session(cmd);
    cmd.env(super::jail_reaper::JAIL_MARK_ENV, mark);
    super::sandbox_profile::apply_jail_env(cmd, jail_tmp_for_env);
    super::headless::close_the_environment_from(cmd, person);
}

/// Writes what the home needs (as the shared runtime's start does), opens
/// the run's proxy, writes the profile, spawns and waits for the runtime.
#[cfg(target_os = "macos")]
async fn start(
    app: &AppHandle,
    bridge: &HermesBridge,
    session_id: &str,
    run_id: &str,
    folder: &Path,
) -> Result<HermesBridgeConnection, AppError> {
    let failed = |error: String| AppError::new("code_runtime_failed", error);
    // The folder still passes the working-folder gate.
    let validated =
        crate::hermes_working_dir::validate_working_dir(app, &folder.to_string_lossy())?;
    if validated.path != folder {
        return Err(AppError::new(
            "code_review_folder_moved",
            "The working folder has moved since Code mode started. Turn Code mode off and on again.",
        ));
    }
    let data_dir = crate::app_paths::app_data_dir(app).map_err(|e| failed(e.to_string()))?;
    let start_guard = bridge.start_lock.lock().await;
    let hermes_home = super::home_split::home_for_mode(app, false)?;
    let command = super::resolve_hermes_command(app, &hermes_home)
        .await?
        .command;
    super::home_split::migrate_once(&hermes_home).await;
    std::fs::create_dir_all(hermes_home.join("workspace")).map_err(|e| failed(e.to_string()))?;
    // The folder's trust, read once for the config and the spawn; the home's
    // config is trusted only when every runtime of it is.
    let status = crate::code::trust::status_with(
        folder,
        crate::code::trust::runtime::app_store(app).as_deref(),
    );
    let trusted = status.state == crate::code::trust::State::Trusted;
    crate::code::trust::runtime::also_serving(&hermes_home, session_id, trusted);
    let prepared = prepare_home(app, bridge, &command, &hermes_home).await;
    let provider_proxy = match prepared {
        Ok(proxy) => proxy,
        Err(error) => {
            crate::code::trust::runtime::no_longer_serving(&hermes_home, session_id);
            return Err(error);
        }
    };
    let undo = |error: AppError| {
        crate::code::trust::runtime::no_longer_serving(&hermes_home, session_id);
        error
    };
    // The runtime's three hosts (ADR-0127 addendum), closed for this home.
    super::headless::write_update_check(&data_dir, &hermes_home);
    let base_url = format!("http://127.0.0.1:{}/v1", provider_proxy.port);
    let generation = crate::providers::generation_model();
    let windows = catalog_windows(&generation).await;
    if let Err(error) = write_context_cache(&hermes_home, &base_url, &windows) {
        tracing::warn!(%error, "the runtime's window cache was not written");
    }
    if let Err(error) = freshen_model_metadata(&hermes_home, &windows) {
        tracing::warn!(%error, "the runtime's catalog cache was not written");
    }
    // The run's proxy, its ledger the app's database.
    let pool = crate::commands::repositories(app)
        .await
        .map_err(undo)?
        .pool
        .clone();
    let egress = crate::code::egress_proxy::RunProxy::open(crate::code::egress_proxy::RunEgress {
        run_id: run_id.to_string(),
        ledger: Some(Arc::new(crate::code::egress_proxy::PoolLedger(pool))),
        ..Default::default()
    })
    .map_err(|refused| undo(failed(refused.0)))?;
    let port = super::pick_port().map_err(undo)?;
    let token = super::random_token();
    let mut others = super::sandbox_profile::local_mcp_ports(&hermes_home);
    others.extend(super::sandbox_profile::code_service_ports());
    others.extend(super::context_relay::port());
    let ports = loopback_ports(provider_proxy.port, port, egress.port(), &others);
    let (profile_name, jail_tmp_name) = names(session_id);
    let network = crate::code::egress_proxy::profile::network_section(&ports);
    let agent_cli_access = super::agent_cli_access_enabled(app);
    let Some(profile) = super::sandbox_profile::prepare_code(
        app,
        &hermes_home,
        agent_cli_access,
        folder,
        &ports,
        &[port],
        &profile_name,
        &jail_tmp_name,
        &network,
    ) else {
        // Fails closed: a Code mode runtime is jailed, or does not run.
        return Err(undo(AppError::new(
            "hermes_bridge_sandbox_required",
            "The macOS write jail could not be set up for this Code mode chat, so its runtime was not started.",
        )));
    };
    let port_string = port.to_string();
    let mark = super::jail_reaper::new_mark();
    let mut cmd = Command::new(super::SANDBOX_EXEC_PATH);
    cmd.args(super::jail_reaper::run_args(&mark))
        .arg("-f")
        .arg(&profile)
        .arg(&command)
        .args(super::dashboard_args(&port_string))
        .stdin(Stdio::null());
    match open_log(&hermes_home, session_id) {
        Some((out, err)) => {
            cmd.stdout(out).stderr(err);
        }
        None => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    prepare_command(
        &mut cmd,
        &hermes_home,
        folder,
        &token,
        &egress.env(),
        &status,
        &mark,
        super::sandbox_profile::jail_tmp_named_for_env(&jail_tmp_name).as_deref(),
        std::env::vars_os(),
    );
    // The run's next step is claimed by this runtime's plugin.
    crate::code::service::forget_run_spawn(run_id);
    let started = std::time::Instant::now();
    let (child, run) =
        super::jail_reaper::spawn_in_run(Some(&mark), || crate::code::service::spawn(&mut cmd))
            .map_err(|error| {
                undo(failed(format!(
                    "Could not start this Code mode chat's runtime. {error}"
                )))
            })?;
    if let Some(run) = run {
        run.led_by(child.id());
    }
    let pid = child.id();
    let connection = HermesBridgeConnection {
        base_url: format!("http://127.0.0.1:{port}"),
        ws_url: format!(
            "ws://127.0.0.1:{port}/api/ws?token={}",
            urlencoding::encode(&token)
        ),
        token: token.clone(),
        port,
        command,
        hermes_home: hermes_home.to_string_lossy().into_owned(),
        cwd: Some(folder.to_string_lossy().into_owned()),
        working_dir: Some(folder.to_string_lossy().into_owned()),
        provider_proxy_port: provider_proxy.port,
        pid,
        sandboxed: true,
        full_mode: false,
    };
    runtimes().insert(
        session_id.to_string(),
        CodeRuntime {
            run_id: run_id.to_string(),
            folder: folder.to_path_buf(),
            hermes_home: hermes_home.clone(),
            child,
            connection: connection.clone(),
            egress: Some(egress),
        },
    );
    drop(start_guard);
    if let Err(error) = super::wait_for_hermes(&connection.base_url, &token).await {
        stop(session_id);
        return Err(error);
    }
    tracing::info!(
        ms = started.elapsed().as_millis() as u64,
        "a Code mode runtime of its own is ready"
    );
    Ok(connection)
}

/// The home as the shared runtime's start writes it: the provider proxy,
/// the built-in servers, the config, the guard and the soul.
#[cfg(target_os = "macos")]
async fn prepare_home(
    app: &AppHandle,
    bridge: &HermesBridge,
    command: &str,
    hermes_home: &Path,
) -> Result<super::SharedProviderProxyInfo, AppError> {
    super::admin_once::sync_bundled_skills(command, hermes_home).await;
    let provider_proxy = super::ensure_provider_proxy(app, bridge).await?;
    let web = super::sync_june_web_mcp(app, command, provider_proxy.port, &provider_proxy.token)?;
    let context = super::sync_june_context_mcp(app, command, &web.coordinates_path)?;
    let media = super::sync_june_media_mcp(app, command, &web.coordinates_path)?;
    let studio = super::sync_june_studio_mcp(app, command, &web.coordinates_path)?;
    super::sync_hermes_config(
        hermes_home,
        provider_proxy.port,
        &provider_proxy.token,
        &super::external_skill_dirs(app),
        &context,
        &web,
        &media,
        &studio,
    )
    .await?;
    super::guard::install(app, hermes_home).await?;
    let user_memory = crate::personalization::soul_section_for_app(app).await;
    super::sync_june_soul(
        hermes_home,
        true,
        super::agent_cli_access_enabled(app),
        user_memory.as_deref(),
    )?;
    Ok(provider_proxy)
}

/// The runtime's own log, beside the shared runtime's, never over it.
fn open_log(hermes_home: &Path, session_id: &str) -> Option<(std::fs::File, std::fs::File)> {
    let dir = super::home_prep::app_log_dir(hermes_home);
    std::fs::create_dir_all(&dir).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join(format!("dashboard-code-{}.log", short(session_id))))
        .ok()?;
    let clone = file.try_clone().ok()?;
    Some((file, clone))
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "code_runtime_tests.rs"]
mod tests;
