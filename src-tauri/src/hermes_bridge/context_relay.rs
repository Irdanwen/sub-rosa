//! The notes' MCP server reached through the app's loopback (lot C4.1b,
//! ADR-0140 addendum 2026-11-15).
//!
//! The jail no longer reads the app's data folder, `notes.sqlite3` among
//! it (`sandbox_profile::push_app_data`). The `june_context` server reads
//! that database, and it used to run inside the jail as a child of the
//! runtime, so every command of the agent inherited its right to read it.
//! A profile cannot be narrowed from inside the jail (measured on macOS
//! 26: `sandbox_apply` from a jailed process is refused) and could not
//! widen it anyway, so the server now runs OUTSIDE the jail, started by
//! the app under a profile of its own (`hermes-context-mcp.sb`: the notes'
//! database read only, the server's script and interpreter, the provider
//! proxy's port, nothing written), and the jailed runtime reaches it
//! through a relay on the loopback:
//!
//! - inside the jail, `june_context_relay.py` (the runtime's MCP command)
//!   connects to the relay's port and says `<token> june_context`;
//! - the app checks the token (compared in constant time), and the server
//!   named from a closed list of one, then starts what IT decided for that
//!   name (`Launch`: the interpreter, the script, the database, the memory
//!   switches, the proxy's coordinates), and carries bytes both ways;
//! - when either side ends, the server's whole group is stopped (its pid,
//!   which the app spawned in a session of its own), and the connection is
//!   closed. At most [`MAX_LIVE`] connections at once.
//!
//! What it does NOT do: tell the runtime from its commands. They share one
//! sandbox; the token sits in the runtime's `config.yaml`, which the
//! runtime must read and so its commands can. A command of the agent may
//! therefore ask the server what the agent's own tools ask it (search the
//! notes, read one, search the memories), as it could already through the
//! provider proxy's note routes. It cannot read the database's file: not
//! its other tables, not the app's settings, not the other files of the
//! app's data folder.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The one server the relay serves (a closed list of one).
pub(super) const SERVER: &str = super::JUNE_CONTEXT_MCP_SERVER_NAME;
/// The jail's side, written beside the built-in servers' scripts.
pub(super) const SCRIPT_NAME: &str = "june_context_relay.py";
pub(super) const SCRIPT: &str = include_str!("../hermes/june_context_relay.py");
/// The variable the jail's side reads its token from.
pub(super) const TOKEN_ENV: &str = "SUBROSA_CONTEXT_RELAY_TOKEN";
/// The server's own profile, in the app's data folder (never the jail's to
/// write).
pub(super) const PROFILE_FILE: &str = "hermes-context-mcp.sb";
/// The most connections served at once (a runtime opens one per start).
pub(super) const MAX_LIVE: usize = 8;
/// The greeting's longest line, and how long it is waited for.
const HELLO_MAX: usize = 256;
const HELLO_WAIT: Duration = Duration::from_secs(5);

/// What the app runs for the server: decided by the app, never named by
/// the jail. Always under its own profile: without one, nothing runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) profile: PathBuf,
    pub(crate) python: PathBuf,
    pub(crate) args: Vec<String>,
}

/// The relay's coordinates, as the runtime's config names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) port: u16,
    pub(crate) token: String,
    pub(crate) script: PathBuf,
}

/// A relay on the loopback: its port, its token, what it runs.
pub(crate) struct Relay {
    port: u16,
    token: String,
    launch: Arc<Mutex<Option<Launch>>>,
    #[cfg_attr(not(test), allow(dead_code))]
    live: Arc<AtomicUsize>,
}

impl Relay {
    /// Binds `127.0.0.1` on a free port and serves on a thread of its own.
    pub(crate) fn start() -> std::io::Result<Relay> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = super::random_token();
        let launch: Arc<Mutex<Option<Launch>>> = Arc::new(Mutex::new(None));
        let live = Arc::new(AtomicUsize::new(0));
        let (served_token, served_launch, served_live) =
            (token.clone(), launch.clone(), live.clone());
        std::thread::Builder::new()
            .name("context-relay".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    // Counted from `accept` on, the greeting included.
                    if served_live.fetch_add(1, Ordering::SeqCst) >= MAX_LIVE {
                        served_live.fetch_sub(1, Ordering::SeqCst);
                        let _ = stream.shutdown(Shutdown::Both);
                        continue;
                    }
                    let (token, launch, live) = (
                        served_token.clone(),
                        served_launch.clone(),
                        served_live.clone(),
                    );
                    let spawned = std::thread::Builder::new()
                        .name("context-relay-conn".into())
                        .spawn(move || {
                            let current = lock(&launch).clone();
                            serve(stream, &token, current.as_ref());
                            live.fetch_sub(1, Ordering::SeqCst);
                        });
                    if spawned.is_err() {
                        served_live.fetch_sub(1, Ordering::SeqCst);
                    }
                }
            })?;
        Ok(Relay {
            port,
            token,
            launch,
            live,
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// What the next connection runs (the app's latest config write).
    pub(crate) fn set_launch(&self, launch: Launch) {
        *lock(&self.launch) = Some(launch);
    }

    /// Connections served now (tests).
    #[cfg(test)]
    pub(crate) fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The app's relay, started on first use; none when it cannot bind.
pub(super) fn app_relay() -> Option<&'static Relay> {
    static RELAY: OnceLock<Option<Relay>> = OnceLock::new();
    RELAY
        .get_or_init(|| match Relay::start() {
            Ok(relay) => Some(relay),
            Err(error) => {
                tracing::warn!(%error, "the notes' relay did not start");
                None
            }
        })
        .as_ref()
}

/// The app's relay's port when it runs, for a jail's loopback list.
pub(super) fn port() -> Option<u16> {
    #[cfg(target_os = "macos")]
    if super::sandbox_profile::jail_engages() {
        return app_relay().map(Relay::port);
    }
    None
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= usize::from(*a ^ *b);
    }
    diff == 0
}

/// The greeting, read byte by byte up to its end of line: `Some(())`
/// only for the relay's own token and a server of the closed list.
fn greeting(stream: &mut TcpStream, token: &str) -> Option<()> {
    stream.set_read_timeout(Some(HELLO_WAIT)).ok()?;
    let mut line = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
        if line.len() > HELLO_MAX {
            return None;
        }
    }
    stream.set_read_timeout(None).ok()?;
    let text = std::str::from_utf8(&line).ok()?;
    let (given, server) = text.split_once(' ')?;
    (constant_time_eq(given.as_bytes(), token.as_bytes()) && server == SERVER).then_some(())
}

/// One connection: the greeting, then the server the app decided, bytes
/// both ways until either side ends, then the server's group stopped.
fn serve(mut stream: TcpStream, token: &str, launch: Option<&Launch>) {
    if greeting(&mut stream, token).is_none() {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    let Some(launch) = launch else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    let mut command = command_for(launch);
    let Ok(mut child) = command.spawn() else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        stop(&mut child);
        return;
    };
    let Ok(mut from_jail) = stream.try_clone() else {
        stop(&mut child);
        return;
    };
    let upward = std::thread::spawn(move || {
        let _ = std::io::copy(&mut from_jail, &mut stdin);
        // The jail's side is done: the server reads its end.
        drop(stdin);
    });
    let mut to_jail = stream;
    let mut buffer = [0u8; 16 * 1024];
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if to_jail.write_all(&buffer[..read]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = to_jail.shutdown(Shutdown::Both);
    stop(&mut child);
    let _ = upward.join();
}

/// Stops the server's group by its own pid (spawned in a session of its
/// own, so its pid is its group), then the child itself, and reaps it.
fn stop(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: killpg(2) on the group this function's caller spawned and
        // has not reaped yet: the pid cannot have been given to another.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The server's command: under its own profile, from nothing but the
/// closed list of the app's environment.
fn command_for(launch: &Launch) -> Command {
    let mut command = Command::new(super::SANDBOX_EXEC_PATH);
    command
        .arg("-f")
        .arg(&launch.profile)
        .arg(&launch.python)
        .args(&launch.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::child_env::closed(&mut command);
    command
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    super::sandbox_profile::own_session(&mut command);
    command
}

/// The server's profile (`hermes-context-mcp.sb`): reads open but for the
/// app's data folder, of which only the notes' database (and its side
/// files), the built-in servers' scripts and coordinates, and the runtime's
/// interpreter; no write but the devices; no connection but the provider
/// proxy's port and the system log; never a credential store.
#[cfg(target_os = "macos")]
pub(crate) fn server_profile(
    home: &Path,
    app_data: &Path,
    database: &Path,
    mcp_dir: &Path,
    runtime_dir: &Path,
    proxy_port: u16,
) -> String {
    use super::sandbox_profile::sbpl_quote;
    let quote = |path: &Path| sbpl_quote(&path.to_string_lossy());
    let mut out = String::from("(version 1)\n");
    out.push_str(";; Sub Rosa's notes server (lot C4.1b), generated by the app, do not edit.\n");
    out.push_str("(allow default)\n");
    out.push_str("(deny file-write*)\n");
    out.push_str("(allow file-write*\n  (literal \"/dev/null\")\n  (literal \"/dev/dtracehelper\")\n  (regex #\"^/dev/fd/[0-9]+$\")\n)\n");
    out.push_str(&format!(
        "(deny file-read* file-write* (subpath {}))\n",
        quote(app_data)
    ));
    out.push_str(&format!(
        "(allow file-read-metadata (literal {}))\n",
        quote(app_data)
    ));
    out.push_str("(allow file-read*\n");
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = database.as_os_str().to_os_string();
        name.push(suffix);
        out.push_str(&format!("  (literal {})\n", quote(Path::new(&name))));
    }
    out.push_str(&format!("  (subpath {})\n", quote(mcp_dir)));
    out.push_str(&format!("  (subpath {})\n", quote(runtime_dir)));
    out.push_str(")\n");
    out.push_str("(deny file-read*\n");
    super::sandbox_profile::push_secret_stores(&mut out, home);
    out.push_str(")\n");
    out.push_str("(deny network-outbound)\n");
    out.push_str(&format!(
        "(allow network-outbound (remote ip \"localhost:{proxy_port}\"))\n"
    ));
    out.push_str(
        "(allow network-outbound (remote unix-socket (path-literal \"/private/var/run/syslog\")))\n",
    );
    out.push_str("(deny network-bind)\n(deny process-exec (literal \"/bin/launchctl\"))\n");
    out
}

/// The arguments the app's config gave the server in the jail, as a list:
/// the script, the database, the memory switches (`context_mcp_args`, the
/// one source), the proxy's coordinates.
pub(super) fn server_args(config: &super::builtin_mcp::JuneContextMcpConfig) -> Vec<String> {
    let mut args = vec![
        config.script_path.to_string_lossy().into_owned(),
        config.database_path.to_string_lossy().into_owned(),
    ];
    for line in crate::memory::past_chats::context_mcp_args(config.memory_enabled).lines() {
        let item = line.trim().trim_start_matches("- ").trim_matches('"');
        if !item.is_empty() {
            args.push(item.to_string());
        }
    }
    args.push(format!(
        "--proxy={}",
        config.coordinates_path.to_string_lossy()
    ));
    args
}

/// `config` for the runtime of `hermes_home`: for the sandboxed home where
/// the jail engages, the server through the app's relay (its script and
/// profile written, what it runs set); anywhere else, as it is. When the
/// relay cannot be had, the server stays in the jail, where it cannot read
/// the database: the notes' tools fail, nothing is opened.
pub(super) fn for_home(
    hermes_home: &Path,
    config: &super::builtin_mcp::JuneContextMcpConfig,
) -> super::builtin_mcp::JuneContextMcpConfig {
    let mut relayed = config.clone();
    #[cfg(target_os = "macos")]
    if super::sandbox_profile::jail_engages()
        && super::home_split::sandboxed_home(hermes_home) == hermes_home
    {
        match prepare(hermes_home, config) {
            Ok(entry) => relayed.relay = Some(entry),
            Err(error) => tracing::warn!(%error, "the notes' relay was not prepared"),
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = hermes_home;
    relayed
}

#[cfg(target_os = "macos")]
fn prepare(
    hermes_home: &Path,
    config: &super::builtin_mcp::JuneContextMcpConfig,
) -> std::io::Result<Entry> {
    let proxy_port = proxy_port_of(&config.coordinates_path)
        .ok_or_else(|| std::io::Error::other("no provider proxy coordinates"))?;
    let relay = app_relay().ok_or_else(|| std::io::Error::other("no relay"))?;
    let app_data = hermes_home
        .parent()
        .ok_or_else(|| std::io::Error::other("no data folder"))?;
    let canonical =
        |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mcp_dir = config
        .script_path
        .parent()
        .ok_or_else(|| std::io::Error::other("no script folder"))?;
    let script = mcp_dir.join(SCRIPT_NAME);
    std::fs::write(&script, SCRIPT)?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::other("no HOME"))?;
    let profile = server_profile(
        &home,
        &canonical(app_data),
        &canonical(&config.database_path),
        &canonical(mcp_dir),
        &canonical(&app_data.join("hermes-runtime")),
        proxy_port,
    );
    let profile_path = app_data.join(PROFILE_FILE);
    std::fs::write(&profile_path, profile)?;
    relay.set_launch(Launch {
        profile: profile_path,
        python: PathBuf::from(&config.command),
        args: server_args(config),
    });
    Ok(Entry {
        port: relay.port(),
        token: relay.token().to_string(),
        script,
    })
}

/// The provider proxy's port, from the coordinates file the app wrote
/// (`{"base_url": "http://127.0.0.1:<port>/v1", ...}`).
fn proxy_port_of(coordinates: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(coordinates).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let url = reqwest::Url::parse(value.get("base_url")?.as_str()?).ok()?;
    (url.host_str() == Some("127.0.0.1")).then_some(())?;
    url.port()
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "context_relay_tests.rs"]
mod tests;
