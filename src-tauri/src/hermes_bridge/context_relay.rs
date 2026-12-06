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
//! - the app checks the token (compared in constant time with each it
//!   issued) and the server named from a closed list of one, then starts
//!   what IT decided for that token (`Launch`: the interpreter, the script,
//!   the database, the memory switches, and for the shared runtime the
//!   proxy's coordinates), and carries bytes both ways;
//! - when either side ends, the server's whole group is stopped (its pid,
//!   which the app spawned in a session of its own), and the connection is
//!   closed.
//!
//! Second pass (audit D3, D5, D6, D7):
//! - a token per runtime: the shared runtime's is replaced at each of its
//!   config writes, a Code mode runtime's is its own, revoked at its end;
//! - a Code mode runtime's server runs `--scope=read-only`: the closed list
//!   of read tools (notes, a note, dictations, project files, memories),
//!   never a write, the calendar, health, finances or the other
//!   conversations, and no proxy coordinates at all;
//! - a waiting room: a connection has [`HELLO_WAIT`] to greet, at most
//!   [`MAX_PENDING`] wait at once and the oldest is closed to make room;
//!   one token holds at most [`MAX_PER_TOKEN`] servers, so what a runtime's
//!   commands hold never takes another runtime's place;
//! - the server's own profile is narrower than the jail that drives it
//!   (`server_profile`).
//!
//! Third pass (audit M2, B1, B4):
//! - a Code mode runtime's relay is its own (`read_only_for` → [`OwnRelay`]):
//!   its own listener and waiting room, closed with it; its jail's network
//!   names that port alone, so a flood from another jail never evicts its
//!   greeting;
//! - a token's first connection (its runtime's, made at its launch) keeps
//!   its place while it lives; anything else with the token holds
//!   [`MAX_SHARED_PER_TOKEN`] places at most;
//! - the server signals nothing but its own sandbox (`(deny signal)` then
//!   `(allow signal (target same-sandbox))`).
//!
//! What it does NOT do: tell a runtime from its commands. They share one
//! sandbox; the token sits in the runtime's `config.yaml`, which the
//! runtime must read and so its commands can. A command may therefore ask
//! the server what its runtime's tools ask it: for the shared runtime, as
//! before; for a Code mode runtime, the read tools alone. It cannot read
//! the database's file: not its other tables, not the app's settings, not
//! the other files of the app's data folder.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
/// The most connections still in their greeting at once: past it, the
/// oldest is closed to make room (second pass, D6), so connections held
/// without a word never keep a runtime out.
pub(super) const MAX_PENDING: usize = 8;
/// The most connections one token serves at once: a runtime opens one per
/// start; what its commands hold with the same token never takes another
/// runtime's place (each runtime has its own token, and a Code mode
/// runtime its own listener: third pass, M2).
pub(super) const MAX_PER_TOKEN: usize = 3;
/// Of those, what anything but the token's first connection may hold
/// (third pass, B1): the first is the runtime's own, made when it starts
/// (its MCP discovery runs at launch, before any turn, so before any
/// command), and it keeps its place for as long as it lives.
pub(super) const MAX_SHARED_PER_TOKEN: usize = MAX_PER_TOKEN - 1;
/// The greeting's longest line, and how long it is waited for.
const HELLO_MAX: usize = 256;
pub(super) const HELLO_WAIT: Duration = Duration::from_millis(500);

/// What the app runs for the server: decided by the app, never named by
/// the jail. Always under its own profile: without one, nothing runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) profile: PathBuf,
    pub(crate) python: PathBuf,
    pub(crate) args: Vec<String>,
}

/// The relay's coordinates, as a runtime's config names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) port: u16,
    pub(crate) token: String,
    pub(crate) script: PathBuf,
}

/// The connections the relay holds.
#[derive(Default)]
struct Held {
    next: u64,
    /// Still in their greeting, oldest first, each with a way to close it.
    pending: std::collections::VecDeque<(u64, TcpStream)>,
    /// Served, by token.
    served: HashMap<String, Share>,
}

/// What one token holds: its reserved place (the connection holding it)
/// and the others.
#[derive(Default)]
struct Share {
    reserved: Option<u64>,
    shared: usize,
}

impl Share {
    /// Admits connection `id`: the reserved place when it is free, else a
    /// shared one under [`MAX_SHARED_PER_TOKEN`].
    fn admit(&mut self, id: u64) -> bool {
        if self.reserved.is_none() {
            self.reserved = Some(id);
            return true;
        }
        if self.shared < MAX_SHARED_PER_TOKEN {
            self.shared += 1;
            return true;
        }
        false
    }

    /// Connection `id` ended; whether nothing is held any more.
    fn release(&mut self, id: u64) -> bool {
        if self.reserved == Some(id) {
            self.reserved = None;
        } else {
            self.shared = self.shared.saturating_sub(1);
        }
        self.reserved.is_none() && self.shared == 0
    }

    #[cfg(test)]
    fn total(&self) -> usize {
        usize::from(self.reserved.is_some()) + self.shared
    }
}

/// A relay on the loopback: its port, the tokens it knows and what each
/// runs, the connections it holds.
pub(crate) struct Relay {
    port: u16,
    tokens: Arc<Mutex<HashMap<String, Launch>>>,
    #[cfg_attr(not(test), allow(dead_code))]
    held: Arc<Mutex<Held>>,
    /// Set when the relay is dropped: its listener stops.
    closed: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Relay {
    /// The listener stops and every token is forgotten; connections served
    /// end with their jail's side.
    fn drop(&mut self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        lock(&self.tokens).clear();
        // Wakes the listener, which sees it is closed.
        let _ = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
            Duration::from_millis(200),
        );
    }
}

impl Relay {
    /// Binds `127.0.0.1` on a free port and serves on a thread of its own.
    pub(crate) fn start() -> std::io::Result<Relay> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let tokens: Arc<Mutex<HashMap<String, Launch>>> = Arc::new(Mutex::new(HashMap::new()));
        let held: Arc<Mutex<Held>> = Arc::new(Mutex::new(Held::default()));
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (served_tokens, served_held, stop) = (tokens.clone(), held.clone(), closed.clone());
        std::thread::Builder::new()
            .name("context-relay".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    let Ok(closer) = stream.try_clone() else {
                        continue;
                    };
                    let id = {
                        let mut held = lock(&served_held);
                        held.next += 1;
                        let id = held.next;
                        held.pending.push_back((id, closer));
                        // The oldest silent connection makes room.
                        while held.pending.len() > MAX_PENDING {
                            if let Some((_, oldest)) = held.pending.pop_front() {
                                let _ = oldest.shutdown(Shutdown::Both);
                            }
                        }
                        id
                    };
                    let (tokens, held) = (served_tokens.clone(), served_held.clone());
                    let spawned = std::thread::Builder::new()
                        .name("context-relay-conn".into())
                        .spawn(move || serve(stream, id, &tokens, &held));
                    if spawned.is_err() {
                        lock(&served_held).pending.retain(|(kept, _)| *kept != id);
                    }
                }
            })?;
        Ok(Relay {
            port,
            tokens,
            held,
            closed,
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// A new token for one runtime, which runs `launch`.
    pub(crate) fn register(&self, launch: Launch) -> String {
        let token = super::random_token();
        lock(&self.tokens).insert(token.clone(), launch);
        token
    }

    /// The token no longer opens anything (its runtime is gone).
    pub(crate) fn revoke(&self, token: &str) {
        lock(&self.tokens).remove(token);
    }

    /// Connections served now, and still in their greeting (tests).
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        let held = lock(&self.held);
        (
            held.served.values().map(Share::total).sum(),
            held.pending.len(),
        )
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

/// The greeting, read byte by byte up to its end of line within
/// [`HELLO_WAIT`]: the token it names, when it names the one server of the
/// closed list. The token is compared with each known one in constant time.
fn greeting(
    stream: &mut TcpStream,
    tokens: &Mutex<HashMap<String, Launch>>,
) -> Option<(String, Launch)> {
    let until = std::time::Instant::now() + HELLO_WAIT;
    let mut line = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    loop {
        let left = until.checked_duration_since(std::time::Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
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
    if server != SERVER {
        return None;
    }
    let tokens = lock(tokens);
    let mut found = None;
    for (token, launch) in tokens.iter() {
        if constant_time_eq(given.as_bytes(), token.as_bytes()) {
            found = Some((token.clone(), launch.clone()));
        }
    }
    found
}

/// One connection: the greeting, then the server its token runs, bytes
/// both ways until either side ends, then the server's group stopped.
fn serve(
    mut stream: TcpStream,
    id: u64,
    tokens: &Mutex<HashMap<String, Launch>>,
    held: &Mutex<Held>,
) {
    let greeted = greeting(&mut stream, tokens);
    // Out of the waiting room, whatever the greeting was; a token past its
    // share of connections is refused.
    let admitted = {
        let mut held = lock(held);
        held.pending.retain(|(kept, _)| *kept != id);
        match greeted {
            Some((token, launch)) => held
                .served
                .entry(token.clone())
                .or_default()
                .admit(id)
                .then_some((token, launch)),
            None => None,
        }
    };
    let Some((token, launch)) = admitted else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    relay_bytes(stream, &launch);
    let mut held = lock(held);
    if held
        .served
        .get_mut(&token)
        .is_some_and(|share| share.release(id))
    {
        held.served.remove(&token);
    }
}

/// The server `launch` names, its standard streams joined to `stream`.
fn relay_bytes(stream: TcpStream, launch: &Launch) {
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
        .stderr(Stdio::null())
        // Its profile refuses the person's home, where the app's working
        // folder may be.
        .current_dir("/");
    crate::child_env::closed(&mut command);
    command
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    super::sandbox_profile::own_session(&mut command);
    command
}

/// What the server's profile is given.
#[cfg(target_os = "macos")]
pub(crate) struct ServerJail<'a> {
    /// The person's home directory: closed but for what follows.
    pub(crate) home: &'a Path,
    pub(crate) app_data: &'a Path,
    pub(crate) database: &'a Path,
    pub(crate) mcp_dir: &'a Path,
    pub(crate) runtime_dir: &'a Path,
    /// The interpreter, the one program it may run.
    pub(crate) python: &'a Path,
    /// The provider proxy's port; none for a read-only server.
    pub(crate) proxy_port: Option<u16>,
}

/// The server's profile (second pass, D7): narrower than the jail that
/// drives it. Nothing of the person's home is read but the notes' database
/// and its side files, the secret conversations' list beside it (for
/// `search_past_chats`, D5), the servers' scripts, the runtime and the
/// interpreter's own installation; the system's files stay readable for
/// the interpreter to start. It writes nothing but devices, runs the
/// interpreter alone, reaches the measured system services only, signals
/// no other process, and connects to the provider proxy's port alone (none
/// for a read-only server) and the system log.
#[cfg(target_os = "macos")]
pub(crate) fn server_profile(jail: &ServerJail<'_>) -> String {
    use super::sandbox_profile::sbpl_quote;
    let quote = |path: &Path| sbpl_quote(&path.to_string_lossy());
    let canonical =
        |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let python = canonical(jail.python);
    // The interpreter's installation: `<root>/bin/python3.x`.
    let python_root = python
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| python.clone());
    let mut out = String::from("(version 1)\n");
    out.push_str(";; Sub Rosa's notes server (lot C4.1b), generated by the app, do not edit.\n");
    out.push_str("(allow default)\n");
    out.push_str("(deny file-write*)\n");
    out.push_str("(allow file-write*\n  (literal \"/dev/null\")\n  (literal \"/dev/dtracehelper\")\n  (regex #\"^/dev/fd/[0-9]+$\")\n)\n");
    // The person's home, the app's data and every build's data: closed,
    // then the closed list.
    out.push_str(&format!(
        "(deny file-read* (subpath {}))\n",
        quote(&canonical(jail.home))
    ));
    out.push_str(&format!(
        "(deny file-read* (subpath {}))\n",
        quote(jail.app_data)
    ));
    out.push_str(&format!(
        "(deny file-read* (regex #\"{}\"))\n",
        super::sandbox_profile::every_builds_data(&canonical(jail.home))
    ));
    out.push_str("(allow file-read*\n");
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = jail.database.as_os_str().to_os_string();
        name.push(suffix);
        out.push_str(&format!("  (literal {})\n", quote(Path::new(&name))));
    }
    if let Some(dir) = jail.database.parent() {
        out.push_str(&format!(
            "  (literal {})\n",
            quote(&dir.join(crate::code::rules::secret_sessions::FILE_NAME))
        ));
    }
    out.push_str(&format!("  (subpath {})\n", quote(jail.mcp_dir)));
    out.push_str(&format!("  (subpath {})\n", quote(jail.runtime_dir)));
    out.push_str(&format!("  (subpath {})\n", quote(&python_root)));
    out.push_str(")\n");
    // A `realpath` stats the folders on the way, never lists them.
    out.push_str("(allow file-read-metadata)\n");
    out.push_str("(deny file-read*\n");
    super::sandbox_profile::push_secret_stores(&mut out, jail.home);
    out.push_str(")\n");
    // The interpreter alone runs.
    out.push_str("(deny process-exec)\n");
    out.push_str(&format!(
        "(allow process-exec (literal {}) (literal {}))\n",
        quote(jail.python),
        quote(&python)
    ));
    out.push_str("(deny signal)\n(allow signal (target same-sandbox))\n");
    out.push_str("(deny mach-lookup)\n(allow mach-lookup\n");
    for name in super::sandbox_profile::ALLOWED_MACH_SERVICES {
        out.push_str(&format!("  (global-name {})\n", sbpl_quote(name)));
    }
    out.push_str(")\n");
    out.push_str("(deny network-outbound)\n");
    if let Some(port) = jail.proxy_port {
        out.push_str(&format!(
            "(allow network-outbound (remote ip \"localhost:{port}\"))\n"
        ));
    }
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
    // Changed only where the jail engages (macOS).
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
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

/// The shared runtime's token now: a new one at each of its config writes,
/// the one before it revoked.
static SHARED_TOKEN: Mutex<Option<String>> = Mutex::new(None);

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
    let mcp_dir = config
        .script_path
        .parent()
        .ok_or_else(|| std::io::Error::other("no script folder"))?;
    let script = mcp_dir.join(SCRIPT_NAME);
    std::fs::write(&script, SCRIPT)?;
    let profile_path = write_server_profile(
        app_data,
        &config.database_path,
        mcp_dir,
        Path::new(&config.command),
        Some(proxy_port),
        PROFILE_FILE,
    )?;
    let token = relay.register(Launch {
        profile: profile_path,
        python: PathBuf::from(&config.command),
        args: server_args(config),
    });
    if let Some(old) = lock(&SHARED_TOKEN).replace(token.clone()) {
        relay.revoke(&old);
    }
    Ok(Entry {
        port: relay.port(),
        token,
        script,
    })
}

/// The read-only server's profile file (no proxy port).
pub(super) const READ_ONLY_PROFILE_FILE: &str = "hermes-context-mcp-read-only.sb";

/// A Code mode runtime's own relay: its listener, closed when dropped, and
/// the coordinates its config names.
pub(crate) struct OwnRelay {
    /// Held for its listener, which closes when this is dropped.
    pub(crate) _relay: Relay,
    pub(crate) entry: Entry,
}

/// The notes' server for a Code mode runtime of its own (second pass, D3;
/// third pass, M2): a listener and a token of its own, the relay's script
/// in `script_dir` (inside its home), and a server with the closed list of
/// read tools only (`--scope=read-only`, no proxy coordinates: no write,
/// no calendar, no other conversation). What another jail sends to its own
/// listener never reaches this one; dropped at the runtime's end.
#[cfg(target_os = "macos")]
pub(super) fn read_only_for(
    app_data: &Path,
    database: &Path,
    script_dir: &Path,
    python: &Path,
    memory_enabled: bool,
) -> std::io::Result<OwnRelay> {
    let relay = Relay::start()?;
    let mcp_dir = app_data.join(super::JUNE_CONTEXT_MCP_DIR_NAME);
    std::fs::create_dir_all(&mcp_dir)?;
    let server_script = mcp_dir.join(super::JUNE_CONTEXT_MCP_SCRIPT_NAME);
    std::fs::write(&server_script, super::JUNE_CONTEXT_MCP_SCRIPT)?;
    std::fs::create_dir_all(script_dir)?;
    let script = script_dir.join(SCRIPT_NAME);
    super::home_prep::write_owned(&script, SCRIPT)?;
    let profile = write_server_profile(
        app_data,
        database,
        &mcp_dir,
        python,
        None,
        READ_ONLY_PROFILE_FILE,
    )?;
    let mut args = vec![
        server_script.to_string_lossy().into_owned(),
        database.to_string_lossy().into_owned(),
        "--scope=read-only".to_string(),
    ];
    if !memory_enabled {
        args.push("--memory=off".to_string());
    }
    let token = relay.register(Launch {
        profile,
        python: python.to_path_buf(),
        args,
    });
    let entry = Entry {
        port: relay.port(),
        token,
        script,
    };
    Ok(OwnRelay {
        _relay: relay,
        entry,
    })
}

#[cfg(target_os = "macos")]
fn write_server_profile(
    app_data: &Path,
    database: &Path,
    mcp_dir: &Path,
    python: &Path,
    proxy_port: Option<u16>,
    file_name: &str,
) -> std::io::Result<PathBuf> {
    let canonical =
        |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::other("no HOME"))?;
    let runtime_dir = canonical(&app_data.join("hermes-runtime"));
    if !super::sandbox_profile::runtime_dir_admissible(&canonical(&home), &runtime_dir) {
        return Err(std::io::Error::other(
            "the runtime's folder is not a runtime's",
        ));
    }
    let profile = server_profile(&ServerJail {
        home: &home,
        app_data: &canonical(app_data),
        database: &canonical(database),
        mcp_dir: &canonical(mcp_dir),
        runtime_dir: &runtime_dir,
        python,
        proxy_port,
    });
    let path = app_data.join(file_name);
    std::fs::write(&path, profile)?;
    Ok(path)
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
