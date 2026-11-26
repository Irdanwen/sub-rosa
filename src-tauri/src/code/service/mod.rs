//! The code service (ADR-0124): a loopback HTTP endpoint the `subrosa_code`
//! plugin calls from inside the agent runtime.
//!
//! One per process, started the first time a runtime is spawned (by the app
//! or by the headless CLI), on `127.0.0.1` and a free port, behind random
//! bearer tokens: one per runtime spawned, handed over in a file
//! ([`apply_env`], called where every other runtime variable is set).
//!
//! It only observes: a route records what happened (a step began, a step
//! ended, a turn ended) against the run registered for the session, and
//! answers whether the session is tracked. No route restores, deletes or reads a file; a
//! rewind is a desktop command or a CLI subcommand, never a request from the
//! runtime. A request without the token, or one a browser sent (it carries an
//! `Origin`), is refused.
//!
//! The token never travels in an environment (a same-user `ps eww` reads a
//! process's initial environment). For each agent runtime it spawns (the
//! `hermes dashboard` process, which is the one that runs tools), the app
//! writes the address and a token issued for that spawn into a pipe the
//! runtime inherits (unix, ADR-0125 addendum): the descriptor's number is
//! in `SUBROSA_CODE_COORDS_FD`, the plugin reads it at load and closes it,
//! and no command the runtime starts holds it. Where no descriptor can be
//! handed (Windows), a file of its own, owner-only, under the runtime's
//! home (`subrosa-code/coords-<uuid>.json`), its path in
//! `SUBROSA_CODE_COORDS`, read and deleted by the plugin at load. Hermes
//! loads its plugins in whichever of its processes needs them, so every
//! spawn gets its own token, and a spawn that does not run tools gets none.
//! A file still there when the next runtime of the same home is spawned
//! belonged to a runtime that is gone: it is deleted and its token
//! revoked (ADR-0124 addendum). Each token is tied to its own spawn
//! (`SUBROSA_CODE_SPAWN`) and that spawn's working folder
//! ([`bind_spawn_folder`]); a run is served by the spawn of its first
//! beginning: a beginning, an end or a turn's end from another spawn is
//! refused, so a step, and the apply window of a structural rewrite, open
//! only from the plugin of the runtime that serves the run. A forged
//! observation from that runtime could only mis-attribute; with at most
//! [`MAX_OPEN_WINDOWS`] calls open and every call closed within the window
//! limit, it cannot hold the timeline either.
//!
//! Two ports: the plugins' (their tokens only) and the structural tools'
//! (folder tokens and ticket claims), each holding a bounded number of
//! connections from `accept` on, so a flood of one never delays the other.
//!
//! Later lots add their routes here; there is one service, not one per lot.
//! The structural routes (`/structure/*`, lots C1.3 and C1.5) live in
//! `code::structure`, with tokens of their own bound to one folder.
//! The run's guards' routes (`/guard/*`, lot C1.6) live in `code::guard`,
//! on the plugins' port and behind [`may_act`] like a step's. So does the
//! code rules' question (`/rules/decide`, lot C3.1, `code::rules`).

mod http;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;

pub use crate::code::timeline::MAX_OPEN_WINDOWS;
use crate::code::timeline::{CallBegin, CallEnd, RunTimeline};

/// The variable the runtime receives: the path of its coordinates file.
pub const COORDS_ENV: &str = "SUBROSA_CODE_COORDS";
/// The variables an earlier version handed the token in, never set any more
/// and removed from every spawn.
const OLD_ENV: &[&str] = &["SUBROSA_CODE_URL", "SUBROSA_CODE_TOKEN"];
/// Where a runtime's coordinates file is written, under its home.
pub const COORDS_DIR: &str = "subrosa-code";

/// The tokens handed to runtimes, with the file each was handed in.
/// A token handed to one runtime spawn: the spawn's id, and the file it was
/// handed in (none when it came through an inherited descriptor).
#[derive(Clone)]
struct Issued {
    spawn: String,
    file: Option<PathBuf>,
}

static ISSUED: LazyLock<Mutex<HashMap<String, Issued>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn issued() -> std::sync::MutexGuard<'static, HashMap<String, Issued>> {
    ISSUED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Where the service listens, and its token.
#[derive(Clone, Debug)]
pub struct Coordinates {
    /// The runtime plugins' port (steps, turns, the edit veto).
    pub port: u16,
    /// The structural tools' port (the MCP server's requests and claims):
    /// a flood there never delays a plugin.
    pub tools_port: u16,
    pub token: String,
}

impl Coordinates {
    /// The plugins' address, the one their coordinates file names.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The structural tools' address, handed to the MCP server.
    #[must_use]
    pub fn tools_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.tools_port)
    }
}

static SERVICE: OnceLock<Option<Coordinates>> = OnceLock::new();

/// Runs registered by the stored session id they follow.
static RUNS: LazyLock<Mutex<HashMap<String, Arc<RunTimeline>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn runs() -> std::sync::MutexGuard<'static, HashMap<String, Arc<RunTimeline>>> {
    RUNS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Follows `session_id`'s tool calls with `run` until [`unregister`]. A run
/// that followed the session before is closed.
pub fn register(session_id: &str, run: Arc<RunTimeline>) {
    // A run a test registers without a row is in Build unless the test said
    // otherwise. Never in the app: there the run's row tells the service
    // its mode (`runs::create`, `commands::ensure_live`), and a mode the
    // service does not know is Plan.
    #[cfg(test)]
    crate::code::surface::modes::remember_if_unknown(
        &run.run_id,
        crate::code::surface::modes::Mode::Build,
    );
    let previous = runs().insert(session_id.to_string(), run.clone());
    if let Some(previous) = previous.filter(|previous| !Arc::ptr_eq(previous, &run)) {
        previous.close();
    }
}

/// Stops following `session_id`; returns the run that followed it.
pub fn unregister(session_id: &str) -> Option<Arc<RunTimeline>> {
    runs().remove(session_id)
}

/// Stops following `session_id` when `run` is still the run that follows
/// it (an idle run let go, not its successor).
pub fn unregister_if(session_id: &str, run: &Arc<RunTimeline>) -> bool {
    let mut runs = runs();
    if runs
        .get(session_id)
        .is_some_and(|live| Arc::ptr_eq(live, run))
    {
        runs.remove(session_id);
        true
    } else {
        false
    }
}

/// The ids of the runs followed in this process.
pub fn live_run_ids() -> std::collections::BTreeSet<String> {
    runs().values().map(|run| run.run_id.clone()).collect()
}

/// The run following `session_id`, if any.
pub fn run_for(session_id: &str) -> Option<Arc<RunTimeline>> {
    runs().get(session_id).cloned()
}

/// The run with this id, whichever session it follows.
pub fn run_by_id(run_id: &str) -> Option<Arc<RunTimeline>> {
    runs().values().find(|run| run.run_id == run_id).cloned()
}

/// The stored sessions `run_id` follows in this process: where a turn from
/// the phone is handed, and what a stop interrupts (lot C6.3).
#[must_use]
pub fn sessions_of(run_id: &str) -> Vec<String> {
    let mut sessions: Vec<String> = runs()
        .iter()
        .filter(|(_, run)| run.run_id == run_id)
        .map(|(session, _)| session.clone())
        .collect();
    sessions.sort();
    sessions
}

/// The first session of `lineage` (the call's own, then its parents: a
/// delegated child, or a session compression rotated) that a run follows.
fn lookup(lineage: &[String]) -> Option<Arc<RunTimeline>> {
    let runs = runs();
    lineage
        .iter()
        .filter(|id| !id.is_empty())
        .find_map(|id| runs.get(id).cloned())
}

/// The service's coordinates, starting it the first time. `None` when it
/// could not start: the plugin then finds no service and every tool runs
/// untracked (the timeline fails open).
pub fn ensure_started() -> Option<&'static Coordinates> {
    SERVICE
        .get_or_init(|| match start() {
            Ok(coordinates) => Some(coordinates),
            Err(error) => {
                tracing::warn!(%error, "code service did not start");
                None
            }
        })
        .as_ref()
}

/// The runtime's commands that run tools: the dashboard (the app's and a
/// CLI run's gateway) and its ACP server (an editor's session, lot C8.7).
/// A closed list.
pub(crate) const RUNTIME_COMMANDS: &[&str] = &["dashboard", "acp"];

/// Whether a spawn is the agent runtime, the one process that runs tools
/// (`hermes dashboard` or `hermes acp`, sandboxed or not), rather than a
/// helper command. A runtime that is not recognized gets no coordinates,
/// and its plugin then runs every call untracked: an editor's session
/// without the code rules (the C8.7 walk found it).
fn runs_tools(command: &std::process::Command) -> bool {
    command
        .get_args()
        .any(|arg| RUNTIME_COMMANDS.iter().any(|known| arg == *known))
}

#[cfg(test)]
pub(crate) fn runs_tools_for_tests(command: &std::process::Command) -> bool {
    runs_tools(command)
}

/// Whether a spawn runs under the write jail: the app wraps the runtime in
/// `sandbox-exec` when it jails it, and only then (`hermes_bridge`,
/// `headless`).
fn runs_jailed(command: &std::process::Command) -> bool {
    command.get_program() == std::ffi::OsStr::new("/usr/bin/sandbox-exec")
}

/// How the runtime of the spawn a request's token was handed to was
/// launched, when the app launched it under the jail; none for the app's
/// own token, or a runtime outside the jail: then a folder's commands run
/// nowhere.
fn spawn_launch(
    request: &http::Request,
    own: &str,
) -> Option<crate::hermes_bridge::jailed_run::Launch> {
    let spawn = spawn_of(request, own).flatten()?;
    lock(&SPAWNS)
        .get(&spawn)
        .and_then(|known| known.launch.clone())
        .filter(|launch| launch.profile.is_some())
}

/// The jail and the folder of the spawn a request's token was handed to;
/// the app's own token is neither jailed nor bound.
fn spawn_facts(request: &http::Request, own: &str) -> (bool, Option<PathBuf>) {
    match spawn_of(request, own).flatten() {
        Some(spawn) => lock(&SPAWNS)
            .get(&spawn)
            .map(|known| (known.jailed, known.folder.clone()))
            .unwrap_or_default(),
        None => (false, None),
    }
}

/// The run's own temp folder, from the environment the app launched the
/// asking runtime with (lot C8.1, pass 4).
fn spawn_tmp(request: &http::Request, own: &str) -> Option<PathBuf> {
    let spawn = spawn_of(request, own).flatten()?;
    let launch = lock(&SPAWNS).get(&spawn)?.launch.clone()?;
    crate::code::auto::arbiter::run_workdir_of(&launch.envs)
}

/// The variable that names a spawn (not a secret: a token is needed too).
pub const SPAWN_ENV: &str = "SUBROSA_CODE_SPAWN";
/// The variable that names the inherited descriptor the token comes on.
pub const COORDS_FD_ENV: &str = "SUBROSA_CODE_COORDS_FD";

/// What the app knows of each runtime spawn: the folder it runs in, and the
/// process its plugin reported (from its first request: only that plugin
/// holds the spawn's token).
#[derive(Clone, Default)]
struct Spawn {
    folder: Option<PathBuf>,
    /// Whether the runtime was started under the write jail (its program
    /// is `sandbox-exec`): the code rules allow builds and tests there
    /// only (ADR-0126).
    jailed: bool,
    /// How the app launched the runtime (its jail profile, the environment
    /// it set): what a folder's hooks and commands are launched with, by
    /// the app, as runs of their own (lots C3.4 and C3.3, second pass).
    launch: Option<crate::hermes_bridge::jailed_run::Launch>,
    /// The runtime's process, as the app spawned it (`spawned`), and when
    /// that process started: a pid the system gave again to another
    /// process is not this runtime.
    pid: Option<u32>,
    started: Option<String>,
}

impl Spawn {
    /// Whether this spawn's runtime still runs. Unknown (never told of its
    /// process): taken as running, so its run is not taken from it.
    fn alive(&self) -> bool {
        let Some(pid) = self.pid else {
            return true;
        };
        crate::code::timeline::pid_alive(pid)
            && match (&self.started, process_started(pid)) {
                (Some(recorded), Some(now)) => *recorded == now,
                _ => true,
            }
    }
}

/// When process `pid` started, as the system says it (to tell a reused pid
/// from the process that had it).
fn process_started(pid: u32) -> Option<String> {
    #[cfg(unix)]
    {
        use std::io::Read as _;
        let mut child = std::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "lstart="])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        // Bounded: a `ps` that does not answer within 2 s answers nothing.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if std::time::Instant::now() < until => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        let mut out = String::new();
        child.stdout.take()?.read_to_string(&mut out).ok()?;
        let started = out.trim().to_string();
        (status.success() && !started.is_empty()).then_some(started)
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{CloseHandle, FILETIME};
        use windows::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: plain Win32 calls on a handle opened and closed here, the
        // times written into locals.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let (mut created, mut exited, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            let got = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
            let _ = CloseHandle(handle);
            got.ok()?;
            Some(format!(
                "{}:{}",
                created.dwHighDateTime, created.dwLowDateTime
            ))
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        None
    }
}

/// Spawns a runtime prepared by `apply_env`, and tells the service what
/// became of it: its process ([`spawned`]), or, when it did not start, the
/// app's copy of the pipe goes at once.
pub fn spawn(command: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    match command.spawn() {
        Ok(child) => {
            spawned(command, child.id());
            Ok(child)
        }
        Err(error) => {
            #[cfg(unix)]
            if let Some(spawn) = spawn_named(command) {
                lock(&PIPES).retain(|(_, kept, _)| *kept != spawn);
            }
            Err(error)
        }
    }
}

/// The spawn `apply_env` named on `command`.
fn spawn_named(command: &std::process::Command) -> Option<String> {
    command
        .get_envs()
        .find(|(key, _)| *key == SPAWN_ENV)
        .and_then(|(_, value)| value)
        .map(|value| value.to_string_lossy().into_owned())
}

/// Whether the app still holds the pipe of `spawn` (tests).
#[cfg(all(test, unix))]
pub(crate) fn holds_pipe(spawn: &str) -> bool {
    lock(&PIPES).iter().any(|(_, kept, _)| kept == spawn)
}

/// What the service knows of `spawn`'s process (tests).
#[cfg(test)]
pub(crate) fn spawn_process(spawn: &str) -> Option<(Option<u32>, Option<String>)> {
    lock(&SPAWNS)
        .get(spawn)
        .map(|known| (known.pid, known.started.clone()))
}

/// The runtime of the spawn the command was prepared for (by `apply_env`)
/// started as process `pid`: recorded with its start, and the app's copy
/// of the pipe it inherited is closed now that the child holds its own.
pub fn spawned(command: &std::process::Command, pid: u32) {
    let Some(spawn) = spawn_named(command) else {
        return;
    };
    record_spawn(&spawn, pid, process_started(pid));
    lock(&SPAWNS).entry(spawn.clone()).or_default().launch =
        Some(crate::hermes_bridge::jailed_run::Launch::of(command));
    #[cfg(unix)]
    lock(&PIPES).retain(|(_, kept, _)| *kept != spawn);
}

/// Records the process of `spawn` (and, for tests, a start of their choice).
pub(crate) fn record_spawn(spawn: &str, pid: u32, started: Option<String>) {
    let mut spawns = lock(&SPAWNS);
    let entry = spawns.entry(spawn.to_string()).or_default();
    entry.pid = Some(pid);
    entry.started = started;
}

/// The jail profile of the runtime that serves `run_id` (its spawn's
/// launch), if one serves it in this process.
#[must_use]
pub fn profile_of_run(run_id: &str) -> Option<PathBuf> {
    let spawn = lock(&RUN_SPAWNS).get(run_id).cloned()?;
    lock(&SPAWNS)
        .get(&spawn)
        .and_then(|known| known.launch.as_ref())
        .and_then(|launch| launch.profile.clone())
}

/// The clean verdict of the run `run_id` (lot C8.1, pass 3,
/// `code::auto::clean`), built in `work`, a folder of the app's the run
/// cannot write; kept for the window. Blocking: it runs the project's
/// tests.
#[must_use]
pub fn clean_verdict(
    run_id: &str,
    work: &std::path::Path,
    with_run_files: bool,
) -> crate::code::auto::clean::Verdict {
    use crate::code::auto::clean;
    let verdict = match (run_by_id(run_id), profile_of_run(run_id)) {
        (Some(timeline), Some(profile)) => clean::of_run(
            &timeline,
            &profile,
            work,
            with_run_files || crate::code::auto::authority::judges_with_run_files(run_id),
            clean::DEFAULT_DEADLINE,
        ),
        (None, _) => clean::Verdict::unverifiable_now("the run is not followed in this process"),
        (_, None) => clean::Verdict::unverifiable_now("the run's jail is not known"),
    };
    clean::remember(run_id, &verdict);
    verdict
}

/// A run's runtime is gone (its calls were closed as orphans): the next
/// beginning, from whichever spawn now serves it, claims it again.
pub fn forget_run_spawn(run_id: &str) {
    lock(&RUN_SPAWNS).remove(run_id);
}

static SPAWNS: LazyLock<Mutex<HashMap<String, Spawn>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// The spawn whose runtime serves each run, by run id: set by the run's
/// first beginning, kept until that runtime is gone.
static RUN_SPAWNS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock<T>(mutex: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ties `spawn` (named by [`SPAWN_ENV`] on the command `apply_env` just
/// prepared) to the folder it runs in.
pub fn bind_spawn_folder(spawn: &str, folder: &Path) {
    lock(&SPAWNS).entry(spawn.to_string()).or_default().folder = Some(folder.to_path_buf());
}

/// The spawn a request's token was handed to; `Some(None)` for the
/// service's own token (the app's, which may act for any run).
fn spawn_of(request: &http::Request, own: &str) -> Option<Option<String>> {
    use subtle::ConstantTimeEq as _;
    let given = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))?;
    if bool::from(given.as_bytes().ct_eq(own.as_bytes())) {
        return Some(None);
    }
    issued()
        .iter()
        .find(|(token, _)| bool::from(given.as_bytes().ct_eq(token.as_bytes())))
        .map(|(_, issued)| Some(issued.spawn.clone()))
}

/// What the tokens and the runs say before a runtime's process is looked at.
enum Verdict {
    Allowed,
    Refused,
    /// `run` is served by `serving`, whose runtime may be gone: looked at
    /// out of every lock, then `spawn` may take the run over.
    Ask {
        serving: String,
        known: Spawn,
        spawn: String,
    },
}

/// Whether a request carrying `request`'s token may act on `run` (begin or
/// end a step, end a turn): the service's own token; or the token of the
/// spawn that runs in the run's folder and serves the run. A run is served
/// by the spawn of its first beginning, until that runtime is gone; a
/// beginning (`begins`) may take over a run whose runtime is gone. Whether
/// it is gone is asked of the system (`ps`, bounded) with no lock held and
/// off the service's thread.
async fn may_act(request: &http::Request, own: &str, run: &RunTimeline, begins: bool) -> bool {
    may_act_on(request, own, &run.run_id, Some(run.folder()), begins).await
}

/// [`may_act`] for a run known by its id, and by its folder when it has
/// one: a run's guards (`code::guard`) follow a plan run, or a run whose
/// timeline did not start, that no [`RunTimeline`] carries. Without a
/// folder, the spawn's folder is not compared; the run is still served by
/// the one spawn that first acted on it.
async fn may_act_on(
    request: &http::Request,
    own: &str,
    run_id: &str,
    folder: Option<&Path>,
    begins: bool,
) -> bool {
    match verdict(request, own, run_id, folder, begins) {
        Verdict::Allowed => true,
        Verdict::Refused => false,
        Verdict::Ask {
            serving,
            known,
            spawn,
        } => {
            let alive = tokio::task::spawn_blocking(move || known.alive())
                .await
                .unwrap_or(true);
            if alive {
                return false;
            }
            take_over(run_id, &serving, spawn)
        }
    }
}

/// The run's spawn is still `serving` (nothing changed while its process
/// was looked at): `spawn` serves it now.
fn take_over(run_id: &str, serving: &str, spawn: String) -> bool {
    let mut runs = lock(&RUN_SPAWNS);
    if runs.get(run_id).map(String::as_str) != Some(serving) {
        return runs.get(run_id) == Some(&spawn);
    }
    runs.insert(run_id.to_string(), spawn);
    true
}

fn verdict(
    request: &http::Request,
    own: &str,
    run_id: &str,
    folder: Option<&Path>,
    begins: bool,
) -> Verdict {
    let Some(spawn) = spawn_of(request, own) else {
        return Verdict::Refused;
    };
    let Some(spawn) = spawn else {
        return Verdict::Allowed;
    };
    let folder = match folder.map(Path::canonicalize) {
        Some(Ok(folder)) => Some(folder),
        Some(Err(_)) => return Verdict::Refused,
        None => None,
    };
    let mut spawns = lock(&SPAWNS);
    let entry = spawns.entry(spawn.clone()).or_default();
    if folder.is_some() && entry.folder != folder {
        return Verdict::Refused;
    }
    let mut runs = lock(&RUN_SPAWNS);
    match runs.get(run_id) {
        Some(serving) if *serving == spawn => Verdict::Allowed,
        Some(serving) if begins => Verdict::Ask {
            serving: serving.clone(),
            known: spawns.get(serving).cloned().unwrap_or_default(),
            spawn,
        },
        Some(_) => Verdict::Refused,
        None if begins => {
            runs.insert(run_id.to_string(), spawn);
            Verdict::Allowed
        }
        // An end or a turn's end of a run no beginning claimed yet.
        None => Verdict::Allowed,
    }
}

/// Hands the service's coordinates to a runtime about to be spawned. On
/// unix, through a pipe the runtime inherits, its descriptor's number in
/// [`COORDS_FD_ENV`]: the plugin reads it at load and closes it, so the
/// token is never in a file, an environment or a command line, and the
/// commands the runtime starts (Python's `close_fds`, the default
/// everywhere in Hermes) never hold it. Elsewhere, in a file of its own
/// under `hermes_home`. The spawn is named in [`SPAWN_ENV`]. A helper
/// spawn gets nothing.
pub fn apply_env(command: &mut std::process::Command, hermes_home: &Path) {
    // Git uses a bare repository only when one is named, which the rules
    // ask about (ADR-0126, fourth addendum).
    crate::code::git_env::apply(command);
    // The person's lasting confirmations of checks, beside the home and
    // outside the jail (`code::checks::trust`).
    crate::code::checks::trust::use_home(hermes_home);
    // The person's code rules, beside them (`code::rules`).
    crate::code::rules::use_home(hermes_home);
    // The person's answers about a folder's trust, beside them
    // (`code::trust`, lot C3.2): the rules read a project's file through it.
    crate::code::trust::use_home(hermes_home);
    command
        .env_remove(COORDS_ENV)
        .env_remove(COORDS_FD_ENV)
        .env_remove(SPAWN_ENV);
    for name in OLD_ENV {
        command.env_remove(name);
    }
    if !runs_tools(command) {
        return;
    }
    let Some(coordinates) = ensure_started() else {
        return;
    };
    let spawn = uuid::Uuid::new_v4().simple().to_string();
    lock(&SPAWNS).entry(spawn.clone()).or_default().jailed = runs_jailed(command);
    #[cfg(unix)]
    let handed = hand_over_pipe(command, coordinates, &spawn).map(|()| None::<PathBuf>);
    #[cfg(not(unix))]
    let handed = hand_off_for(hermes_home, coordinates, &spawn).map(Some);
    #[cfg(unix)]
    let _ = hermes_home;
    match handed {
        Ok(file) => {
            if let Some(file) = file {
                command.env(COORDS_ENV, file);
            }
            command.env(SPAWN_ENV, &spawn);
        }
        Err(error) => tracing::warn!(%error, "code service: the runtime gets no coordinates"),
    }
}

/// The read ends handed to spawns, kept open in this process until the
/// spawn has forked (a minute is ample: `spawn` follows `apply_env`).
#[cfg(unix)]
static PIPES: LazyLock<Mutex<Vec<(std::time::Instant, String, std::os::fd::OwnedFd)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

#[cfg(unix)]
fn hand_over_pipe(
    command: &mut std::process::Command,
    coordinates: &Coordinates,
    spawn: &str,
) -> std::io::Result<()> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::process::CommandExt as _;
    let mut ends = [0; 2];
    // SAFETY: pipe into a buffer of two descriptors we own from here on.
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fresh descriptors nobody else owns.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    for end in [&read, &write] {
        // SAFETY: fcntl on a descriptor we own: close-on-exec, so no other
        // child of the app inherits either end. macOS has no `pipe2`: a
        // child another thread forks between `pipe` and this call gets both
        // ends without the flag, and keeps them past its own exec, for its
        // whole life (std's own pipes have the same window there). It could
        // read the line if it looked for an unknown descriptor; the app's
        // children (git, ps, its own helpers) never do. The plugin reads
        // one line, so a write end held open that way never blocks it.
        if unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    // Far above the descriptors a fresh process opens for itself, so a
    // number that leaked by mistake could not be taken for another.
    // SAFETY: fcntl on a descriptor we own; the copy is ours too.
    let high = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 200) };
    if high < 0 {
        return Err(std::io::Error::last_os_error());
    }
    drop(read);
    // SAFETY: a fresh descriptor nobody else owns.
    let read = unsafe { OwnedFd::from_raw_fd(high) };
    let token = random_token();
    // One line: the plugin reads to its end, not to the pipe's (another
    // child of the app that inherited the write end by a race could hold
    // the pipe open).
    let body = json!({"url": coordinates.url(), "token": token}).to_string() + "\n";
    // A pipe holds far more than this before a writer would block.
    std::io::Write::write_all(&mut std::fs::File::from(write), body.as_bytes())?;
    let number = read.as_raw_fd();
    // SAFETY: runs in the child between fork and exec; fcntl is
    // async-signal-safe and touches only that child's descriptor, which
    // then survives exec (its close-on-exec flag cleared).
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(number, libc::F_SETFD, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.env(COORDS_FD_ENV, number.to_string());
    let mut pipes = lock(&PIPES);
    // Closed by `spawned` once the child holds its copy; a spawn that never
    // happened leaves its end here a minute at most.
    pipes.retain(|(at, _, _)| at.elapsed() < std::time::Duration::from_secs(60));
    pipes.push((std::time::Instant::now(), spawn.to_string(), read));
    drop(pipes);
    issued().insert(
        token,
        Issued {
            spawn: spawn.to_string(),
            file: None,
        },
    );
    Ok(())
}

/// Writes a new coordinates file for one runtime of `hermes_home` (owner
/// only, created new), after deleting the ones an earlier runtime of that
/// home never took, whose tokens are revoked.
pub fn hand_off(hermes_home: &Path, coordinates: &Coordinates) -> std::io::Result<PathBuf> {
    hand_off_for(
        hermes_home,
        coordinates,
        &uuid::Uuid::new_v4().simple().to_string(),
    )
}

/// [`hand_off`] for the spawn `spawn` (where no descriptor can be handed).
pub fn hand_off_for(
    hermes_home: &Path,
    coordinates: &Coordinates,
    spawn: &str,
) -> std::io::Result<PathBuf> {
    use crate::code::confined::{Refusal, Root};
    let io = |refusal: Refusal| match refusal {
        Refusal::Io(error) => error,
        other => std::io::Error::other(other.to_string()),
    };
    // The home is the runtime's to write: the folder is opened by
    // descriptor, a link planted in its place is replaced by a real folder,
    // and everything below happens relative to that descriptor.
    let home = Root::open(hermes_home)?;
    let dir = home.own_folder(COORDS_DIR).map_err(io)?;
    dir.set_mode(0o700)?;
    let path = hermes_home.join(COORDS_DIR);
    let mut removed = std::collections::BTreeSet::new();
    for name in dir.names()? {
        if name.starts_with("coords-") && dir.remove_here(&name).is_ok() {
            removed.insert(name);
        }
    }
    // A file still there was never taken: its runtime is gone, and so is
    // the token in it.
    issued().retain(|_, issued| {
        let Some(file) = &issued.file else {
            return true;
        };
        let here = file.parent() == Some(path.as_path());
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        !(here && removed.contains(&name))
    });
    let token = random_token();
    let name = format!("coords-{}.json", uuid::Uuid::new_v4().simple());
    let body = json!({"url": coordinates.url(), "token": token}).to_string();
    let mut file = dir.create_new(&name).map_err(io)?;
    std::io::Write::write_all(&mut file, body.as_bytes())?;
    file.sync_all()?;
    let file_path = path.join(&name);
    issued().insert(
        token,
        Issued {
            spawn: spawn.to_string(),
            file: Some(file_path.clone()),
        },
    );
    Ok(file_path)
}

fn random_token() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Binds loopback only, then serves on a thread of its own with its own
/// small runtime, so neither the app's nor the CLI's runtime has to exist
/// first or outlive it.
fn start() -> std::io::Result<Coordinates> {
    let bind = || -> std::io::Result<(std::net::TcpListener, u16)> {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok((listener, port))
    };
    let (plugins, port) = bind()?;
    let (tools, tools_port) = bind()?;
    let coordinates = Coordinates {
        port,
        tools_port,
        token: random_token(),
    };
    let token = Arc::new(coordinates.token.clone());
    std::thread::Builder::new()
        .name("subrosa-code-service".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::warn!(%error, "code service runtime did not start");
                    return;
                }
            };
            runtime.block_on(async move {
                tokio::join!(
                    serve(plugins, token.clone(), Door::Plugins),
                    serve(tools, token, Door::Tools)
                );
            });
        })?;
    Ok(coordinates)
}

/// Which of the service's two ports a connection came in by.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Door {
    /// The runtime plugins: their tokens only.
    Plugins,
    /// The structural tools: folder tokens, and ticket claims.
    Tools,
}

/// Connections the plugins' port holds at once, from `accept` to the
/// answer; past it, connections wait in the kernel's backlog.
pub(crate) const PLUGIN_CONNECTIONS: usize = 16;
/// The same for the structural tools' port.
pub(crate) const MAX_CONNECTIONS: usize = 24;
/// Of the plugins' places, how many an approval's wait may hold at once
/// (lot C6.2): the others stay free for steps and questions.
static APPROVAL_WAITS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
/// Of those, ticket claims (the one route without a token): beyond it, a
/// claim is answered 503 at once and the MCP server tries again.
pub(crate) const CLAIM_PLACES: usize = 4;

async fn serve(listener: std::net::TcpListener, token: Arc<String>, door: Door) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let slots = Arc::new(tokio::sync::Semaphore::new(match door {
        Door::Plugins => PLUGIN_CONNECTIONS,
        Door::Tools => MAX_CONNECTIONS,
    }));
    // A pool of its own for the claims, so that claims that never send
    // their body cannot take the structural tools' places.
    let claims = Arc::new(tokio::sync::Semaphore::new(CLAIM_PLACES));
    loop {
        // A place before `accept`: past the bound, connections stay in the
        // kernel's backlog, and the process holds no descriptor for them.
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                let (token, claims) = (token.clone(), claims.clone());
                tokio::spawn(async move {
                    let _ = handle(stream, &token, door, &claims).await;
                    drop(slot);
                });
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
}

/// The service's own token (never handed out) or one issued to a runtime.
fn authorized(request: &http::Request, token: &str) -> bool {
    use subtle::ConstantTimeEq as _;
    let Some(given) = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return false;
    };
    let given = given.as_bytes();
    let mut ok: bool = given.ct_eq(token.as_bytes()).into();
    for issued in issued().keys() {
        ok |= bool::from(given.ct_eq(issued.as_bytes()));
    }
    ok
}

async fn refuse(stream: &mut TcpStream, error: http::ReadError) -> std::io::Result<()> {
    match error {
        http::ReadError::TooLarge => {
            http::write_json(stream, 413, &json!({"error": "too large"})).await
        }
        http::ReadError::Malformed(reason) => {
            http::write_json(stream, 400, &json!({"error": reason})).await
        }
        http::ReadError::Io => Ok(()),
    }
}

async fn handle(
    mut stream: TcpStream,
    token: &str,
    door: Door,
    claims: &tokio::sync::Semaphore,
) -> std::io::Result<()> {
    // The headers' deadline runs from `accept`: no wait comes before it.
    let mut request = match http::read_head(&mut stream).await {
        Ok(request) => request,
        Err(error) => return refuse(&mut stream, error).await,
    };
    // A page in a browser can reach a loopback port; it always says where
    // it comes from. The runtime's plugin never does.
    if request.header("origin").is_some() {
        return http::write_json(&mut stream, 403, &json!({"error": "forbidden"})).await;
    }
    // The token is checked on the headers, before any body is read.
    let plugin = authorized(&request, token);
    let mut _claim = None;
    let limit = match door {
        Door::Plugins if plugin => http::MAX_BODY_BYTES,
        Door::Tools
            if crate::code::structure::authorized(
                &request.path,
                request.header("authorization"),
            ) =>
        {
            http::MAX_BODY_BYTES
        }
        Door::Tools if crate::code::structure::open_route(&request.path) => {
            let Ok(place) = claims.try_acquire() else {
                return http::write_json(&mut stream, 503, &json!({"error": "busy, try again"}))
                    .await;
            };
            _claim = Some(place);
            http::MAX_UNAUTHENTICATED_BODY
        }
        _ => {
            return http::write_json(&mut stream, 401, &json!({"error": "unauthorized"})).await;
        }
    };
    if let Err(error) = http::read_body(&mut stream, &mut request, limit).await {
        return refuse(&mut stream, error).await;
    }
    // The structural routes have their own tokens too (`code::structure`).
    if let Some((status, body)) = crate::code::structure::route(
        &request.method,
        &request.path,
        &request.body,
        request.header("authorization"),
        plugin,
    )
    .await
    {
        return http::write_json(&mut stream, status, &body).await;
    }
    if !plugin || door != Door::Plugins {
        return http::write_json(&mut stream, 401, &json!({"error": "unauthorized"})).await;
    }
    let (status, body) = route(&request, token).await;
    http::write_json(&mut stream, status, &body).await
}

#[derive(Deserialize)]
struct Begin {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    tool_call_id: String,
    tool_name: String,
    #[serde(default)]
    args_digest: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    strategy: Option<String>,
    #[serde(default)]
    runtime_pid: Option<u32>,
    /// For a `structural_rewrite_apply` call, the id of the preview it
    /// applies: its step is opened for that rewrite only.
    #[serde(default)]
    rewrite_id: Option<String>,
}

#[derive(Deserialize)]
struct TurnEnd {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    /// The turn's user message and its final reply, bounded by the plugin:
    /// read only when a phone instruction holds the run (lot C6.3), as the
    /// intent it states. Never kept otherwise.
    #[serde(default)]
    user_message: Option<String>,
    #[serde(default)]
    reply: Option<String>,
}

/// Who a guard's question comes from (every `/guard/*` body names it).
#[derive(Deserialize)]
struct Asker {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
}

#[derive(Deserialize)]
struct Background {
    #[serde(default)]
    process_id: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
}

#[derive(Deserialize)]
struct End {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    tool_call_id: String,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    background: Option<Background>,
}

fn lineage_of(session_id: &str, lineage: &[String]) -> Vec<String> {
    let mut all = vec![session_id.to_string()];
    all.extend(lineage.iter().take(16).cloned());
    all
}

/// Hands a decision of the rules or the hooks to the run's provenance
/// journal: its action (an answer without one, `tracked: false`, decided
/// nothing), its rule's key, the folder's trust when the rules say it.
fn journal_decision(
    run_id: &str,
    judge: &'static str,
    answer: &serde_json::Value,
    tool: Option<String>,
    call_id: Option<String>,
) {
    let action = match answer.get("action").and_then(serde_json::Value::as_str) {
        Some("allow") => "allow",
        Some("deny") => "deny",
        Some("ask") => "ask",
        _ => return,
    };
    let trusted = (judge == "rules").then(|| {
        !answer
            .pointer("/card/offer_trust")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    });
    crate::code::provenance::journal::decided(
        run_id,
        crate::code::provenance::journal::Decision {
            judge,
            action,
            by: None,
            call_id,
            rule_key: answer
                .get("rule_key")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            tool,
            trusted,
            auto: None,
        },
    );
}

async fn route(request: &http::Request, own_token: &str) -> (u16, serde_json::Value) {
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/step/begin") => {
            let Ok(body) = serde_json::from_slice::<Begin>(&request.body) else {
                return (
                    400,
                    json!({"error": "a step begins with a session and a call"}),
                );
            };
            if body.tool_call_id.is_empty() {
                return (400, json!({"error": "the call has no id"}));
            }
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            // Only the plugin of the runtime that serves this run.
            if !may_act(request, own_token, &run, true).await {
                return (200, json!({"tracked": false, "reason": "another runtime"}));
            }
            let apply = body
                .rewrite_id
                .clone()
                .filter(|_| body.tool_name == crate::code::structure::mcp::APPLY_TOOL)
                .map(|id| (id, body.tool_call_id.clone(), run.clone()));
            let call = CallBegin {
                call_id: body.tool_call_id,
                tool_name: body.tool_name,
                session_id: body.session_id,
                runtime_pid: body.runtime_pid,
                args_digest: body.args_digest,
                paths: body.paths.into_iter().take(64).collect(),
                strategy: body.strategy,
            };
            let counted = run.clone();
            let opener = spawn_of(request, own_token).flatten();
            match tokio::task::spawn_blocking(move || run.begin(call)).await {
                Ok(Ok(tracked)) => {
                    if let Some((id, call_id, run)) = apply.filter(|_| tracked) {
                        crate::code::structure::open_apply(&id, run, &call_id, opener);
                    }
                    if !tracked && counted.open_calls() >= MAX_OPEN_WINDOWS {
                        return (200, json!({"tracked": false, "reason": "too many calls"}));
                    }
                    (200, json!({"tracked": tracked}))
                }
                Ok(Err(error)) => (500, json!({"error": error.message, "code": error.code})),
                Err(_) => (500, json!({"error": "the step was not recorded"})),
            }
        }
        ("POST", "/step/end") => {
            let Ok(body) = serde_json::from_slice::<End>(&request.body) else {
                return (
                    400,
                    json!({"error": "a step ends with a session and a call"}),
                );
            };
            // A call that ended has no apply window, whatever follows; only
            // its own runtime's plugin (or the app) closes it.
            if let Some(requester) = spawn_of(request, own_token) {
                crate::code::structure::close_apply(&body.tool_call_id, requester.as_deref());
            }
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            if !may_act(request, own_token, &run, false).await {
                return (200, json!({"tracked": false}));
            }
            let call = CallEnd {
                call_id: body.tool_call_id,
                tool_name: body.tool_name.filter(|name| !name.is_empty()),
                background: body.background.map(|b| (b.process_id, b.pid)),
            };
            match tokio::task::spawn_blocking(move || run.end(call)).await {
                Ok(Ok(step)) => (200, json!({"tracked": true, "step": step})),
                Ok(Err(error)) => (500, json!({"error": error.message, "code": error.code})),
                Err(_) => (500, json!({"error": "the step was not recorded"})),
            }
        }
        ("POST", "/turn/end") => {
            let Ok(body) = serde_json::from_slice::<TurnEnd>(&request.body) else {
                return (400, json!({"error": "a turn ends with a session"}));
            };
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            if !may_act(request, own_token, &run, false).await {
                return (200, json!({"tracked": false}));
            }
            // The run's own session, registered by the app or the CLI, or a
            // session found through its lineage (a delegated child): only
            // the first ends the run's turn.
            let own = run_for(&body.session_id).is_some_and(|own| Arc::ptr_eq(&own, &run));
            // A run held by a phone instruction (lot C6.3): the reply of the
            // held turn is its intent, published for the phone.
            if own {
                if let (Some(pool), Some(reply)) = (
                    crate::code::approvals::desk::installed(),
                    body.reply.as_deref(),
                ) {
                    if let Err(error) = crate::code::phone::desk::turn_ended(
                        &pool,
                        &run.run_id,
                        &body.session_id,
                        body.user_message.as_deref().unwrap_or_default(),
                        reply,
                        chrono::Utc::now(),
                    )
                    .await
                    {
                        tracing::warn!(code = %error.code, "code phone: the intent was not published");
                    }
                }
            }
            let session = body.session_id;
            match tokio::task::spawn_blocking(move || run.end_turn(&session, own)).await {
                Ok(Ok(())) => (200, json!({"tracked": true})),
                Ok(Err(error)) => (500, json!({"error": error.message, "code": error.code})),
                Err(_) => (500, json!({"error": "the turn was not recorded"})),
            }
        }
        // The project's checks and formatters (`code::checks`): read from
        // the run's folder, never run here.
        ("POST", route @ ("/checks/detect" | "/checks/format")) => {
            let Ok(body) = serde_json::from_slice::<crate::code::checks::Ask>(&request.body) else {
                return (400, json!({"error": "a question names its session"}));
            };
            let Some(run) = lookup(&lineage_of(&body.session_id, &body.lineage)) else {
                return (200, json!({"tracked": false}));
            };
            // The same spawn-bound tokens as a step: only the plugin of the
            // runtime that serves this run, in its folder.
            if !may_act(request, own_token, &run, false).await {
                return (200, json!({"tracked": false, "reason": "another runtime"}));
            }
            let route = route.to_string();
            match tokio::task::spawn_blocking(move || {
                crate::code::checks::answer(&route, run.folder(), &body)
            })
            .await
            {
                Ok(answer) => (200, answer),
                Err(_) => (500, json!({"error": "the folder was not read"})),
            }
        }
        // The run's guards (`code::guard`, lot C1.6): on the plugins' port
        // like every plugin route, and under the same spawn-bound tokens.
        // A call's check is its beginning (it may take over a run whose
        // runtime is gone); a usage or an output report is not.
        ("POST", path @ ("/guard/check" | "/guard/usage" | "/guard/output")) => {
            let Ok(asker) = serde_json::from_slice::<Asker>(&request.body) else {
                return (
                    400,
                    json!({"error": "a guard's question names its session"}),
                );
            };
            let lineage = lineage_of(&asker.session_id, &asker.lineage);
            let begins = path == "/guard/check";
            let allowed = match lookup(&lineage) {
                Some(run) => may_act(request, own_token, &run, begins).await,
                None => match crate::code::guard::run_following(&lineage) {
                    Some(run_id) => may_act_on(request, own_token, &run_id, None, begins).await,
                    // Nothing follows the session: the guard answers so.
                    None => true,
                },
            };
            if !allowed {
                return (
                    200,
                    json!({"tracked": false, "action": "allow", "reason": "another runtime"}),
                );
            }
            crate::code::guard::route(&request.method, path, &request.body)
                .await
                .unwrap_or_else(|| (404, json!({"error": "no such route"})))
        }
        // The code rules (`code::rules`, lot C3.1): on the plugins' port
        // and behind the same spawn-bound tokens as a guard's check, which
        // also comes right before a call. A runtime that may not act on
        // the run is answered "ask": the rules fail closed.
        ("POST", "/rules/decide") => {
            let Ok(ask) = serde_json::from_slice::<crate::code::rules::Ask>(&request.body) else {
                return (
                    400,
                    json!({"error": "a rule's question names its session and tool"}),
                );
            };
            // What an approval of this call would be bound to (lot C6.2).
            let binding = serde_json::from_slice::<crate::code::approvals::desk::routes::Binding>(
                &request.body,
            )
            .ok();
            let subject = binding.as_ref().and_then(|binding| {
                Some((
                    binding.tool_call_id.clone().filter(|id| !id.is_empty())?,
                    crate::code::approvals::Subject {
                        tool: ask.tool_name.clone(),
                        full_args_sha256: binding.args_sha256.clone().filter(|hash| {
                            hash.len() == 64
                                && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                        })?,
                        command: ask.command.clone(),
                        workdir: ask.workdir.clone(),
                        text: ask.text.clone(),
                        paths: ask.paths.clone(),
                        process_command: ask.process_command.clone(),
                    },
                ))
            });
            let asking_session = ask.session_id.clone();
            // The call an edit of a locked check would be served for (lot
            // C8.1): its id and the hash of its arguments.
            let serve_call = subject
                .as_ref()
                .map(|(id, subject)| (id.clone(), subject.full_args_sha256.clone()));
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let (allowed, folder, run_id) = match lookup(&lineage) {
                Some(run) => (
                    may_act(request, own_token, &run, true).await,
                    Some(run.folder().to_path_buf()),
                    run.run_id.clone(),
                ),
                None => match crate::code::guard::run_following(&lineage) {
                    Some(run_id) => (
                        may_act_on(request, own_token, &run_id, None, true).await,
                        None,
                        run_id,
                    ),
                    // No run follows the session: no code rule applies.
                    None => return (200, json!({"tracked": false})),
                },
            };
            // A run the auto mode's net paused answers first (lot C8.1).
            if let Some(mut held) = crate::code::auto::net::held_answer(&run_id) {
                held["mode"] = json!(crate::code::surface::modes::mode_of(&run_id).as_str());
                return (200, held);
            }
            // A run held by a phone instruction answers first (lot C6.3):
            // nothing changes before the person confirms its intent.
            if let Some(mut refused) = crate::code::phone::desk::hold_gate(&run_id, &ask.tool_name)
            {
                refused["mode"] = json!(crate::code::surface::modes::mode_of(&run_id).as_str());
                return (200, refused);
            }
            // Plan mode answers first (lot C2.5), before anything else: a
            // closed list of tools, whoever asks.
            let mode = crate::code::surface::modes::mode_of(&run_id);
            let call = crate::code::surface::modes::PlanCall {
                tool: &ask.tool_name,
                paths: &ask.paths,
                patch_mode: ask.patch_mode.as_deref(),
            };
            if let Some(mut refused) =
                crate::code::surface::modes::plan_gate(mode, &call, folder.as_deref())
            {
                refused["mode"] = json!(mode.as_str());
                return (200, refused);
            }
            if !allowed {
                // A runtime that may not act on the run: a tool no rule
                // speaks about is refused, a ruled one asked.
                let action = if ask.mode_only { "deny" } else { "ask" };
                return (
                    200,
                    json!({"tracked": true, "action": action, "reason": "another runtime", "mode": mode.as_str()}),
                );
            }
            let (jailed, spawn_folder) = spawn_facts(request, own_token);
            let root = folder.or(spawn_folder);
            let run_root = root.as_ref().map(|r| r.to_string_lossy().into_owned());
            // In Auto, the run's own temp folder is the project's for the
            // rules and the judge (lot C8.1, pass 4): the one the app gave
            // this runtime, never one the plugin names.
            let mut ask = ask;
            if mode == crate::code::surface::modes::Mode::Auto {
                ask.run_workdir = spawn_tmp(request, own_token);
                crate::code::auto::arbiter::note_run_workdir(&run_id, ask.run_workdir.as_deref());
            }
            // Auto's judge reads the run's folder for its availability (lot
            // C8.1): the same folder the rules judged in.
            let judged_folder = root.clone();
            let asked = ask.clone();
            // A tool no rule speaks about, asked for the mode alone.
            if ask.mode_only {
                return (
                    200,
                    json!({"tracked": true, "action": "allow", "mode": mode.as_str()}),
                );
            }
            // What the catalog says of the model that would read a secret
            // file (lot C3.5): asked only when the call reads one, from
            // this blocking task, on the runtime the route runs on.
            let handle = tokio::runtime::Handle::current();
            let journaled_tool = Some(ask.tool_name.clone());
            let journaled_call = subject.as_ref().map(|(call_id, _)| call_id.clone());
            match tokio::task::spawn_blocking(move || {
                let facts =
                    |model: &str| handle.block_on(crate::code::rules::secrets::model_facts(model));
                crate::code::rules::answer_with(&ask, root.as_deref(), jailed, &facts)
            })
            .await
            {
                Ok(mut answer) => {
                    // The rules' decision enters the run's provenance
                    // journal (lot C8.2, second pass, M4).
                    journal_decision(&run_id, "rules", &answer, journaled_tool, journaled_call);
                    answer["mode"] = json!(mode.as_str());
                    // A question the rules leave to the person, of a run in
                    // Auto, carries a ticket for the judge (lot C8.1,
                    // ADR-0141); every other answer stays as it is.
                    crate::code::auto::arbiter::apply_floor(
                        &mut answer,
                        mode,
                        &asked,
                        judged_folder.as_deref(),
                        &run_id,
                        serve_call
                            .as_ref()
                            .map(|(id, hash)| (id.as_str(), hash.as_str())),
                    );
                    crate::code::auto::arbiter::tighten(
                        &mut answer,
                        mode,
                        &asked,
                        judged_folder.as_deref(),
                    );
                    // Pass 10: a write the rules let through under the run's
                    // scratch folder is the app's to write, confined.
                    crate::code::auto::arbiter::serve_workdir(
                        &mut answer,
                        &asked,
                        &run_id,
                        serve_call
                            .as_ref()
                            .map(|(id, hash)| (id.as_str(), hash.as_str())),
                    );
                    crate::code::auto::arbiter::offer(
                        &mut answer,
                        mode,
                        &run_id,
                        &lineage,
                        judged_folder,
                    );
                    // A call the rules ask about may be answered from the
                    // phone once the runtime waits on it (lot C6.2): what
                    // was judged is remembered here, never taken from the
                    // runtime's approval.
                    if let (Some((call_id, subject)), Some("ask"), Some(rule_key)) = (
                        subject,
                        answer.get("action").and_then(serde_json::Value::as_str),
                        answer.get("rule_key").and_then(serde_json::Value::as_str),
                    ) {
                        if crate::code::approvals::desk::installed().is_some() {
                            crate::code::approvals::desk::remember(
                                crate::code::approvals::desk::Candidate {
                                    run_id: run_id.clone(),
                                    session_id: asking_session,
                                    call_id,
                                    rule_key: rule_key.to_string(),
                                    subject,
                                    root: run_root,
                                },
                            );
                        }
                    }
                    (200, answer)
                }
                Err(_) => (500, json!({"error": "the rules were not read"})),
            }
        }
        // The auto mode (lot C8.1, ADR-0141): the judge's answer for a
        // ticket the rules' answer carried, and the results the plugin
        // reports as the judge's context. Behind the same spawn-bound
        // tokens as a rule's question, for a run the asker may act on.
        ("POST", path @ ("/auto/judge" | "/auto/observe" | "/auto/serve" | "/auto/runtime")) => {
            #[derive(serde::Deserialize)]
            struct Judge {
                session_id: String,
                #[serde(default)]
                lineage: Vec<String>,
                ticket: String,
            }
            let (session_id, lineage) = if path == "/auto/serve" {
                match serde_json::from_slice::<crate::code::auto::lock::ServeWrite>(&request.body) {
                    Ok(asked) => (asked.session_id, Vec::new()),
                    Err(_) => return (400, json!({"error": "a write names its call"})),
                }
            } else if path == "/auto/runtime" {
                match serde_json::from_slice::<RuntimeApproval>(&request.body) {
                    Ok(asked) => (
                        asked.question.session_id.clone(),
                        asked.question.lineage.clone(),
                    ),
                    Err(_) => return (400, json!({"error": "an approval names its call"})),
                }
            } else if path == "/auto/judge" {
                match serde_json::from_slice::<Judge>(&request.body) {
                    Ok(asked) => (asked.session_id, asked.lineage),
                    Err(_) => return (400, json!({"error": "a judge's question names a ticket"})),
                }
            } else {
                match serde_json::from_slice::<crate::code::auto::Observed>(&request.body) {
                    Ok(seen) => (seen.session_id, seen.lineage),
                    Err(_) => return (400, json!({"error": "an observation names its session"})),
                }
            };
            let lineage = lineage_of(&session_id, &lineage);
            let (allowed, run_id, folder) = match lookup(&lineage) {
                Some(run) => (
                    may_act(request, own_token, &run, false).await,
                    run.run_id.clone(),
                    Some(run.folder().to_path_buf()),
                ),
                None => match crate::code::guard::run_following(&lineage) {
                    Some(run_id) => (
                        may_act_on(request, own_token, &run_id, None, false).await,
                        run_id,
                        spawn_facts(request, own_token).1,
                    ),
                    None => return (200, json!({"tracked": false, "action": "unknown"})),
                },
            };
            if !allowed {
                return (200, json!({"tracked": false, "action": "unknown"}));
            }
            if path == "/auto/serve" {
                // An approved edit of a locked check, written by the app
                // (lot C8.1): only the one the floor sent to the person.
                let (Ok(asked), Some(folder)) = (
                    serde_json::from_slice::<crate::code::auto::lock::ServeWrite>(&request.body),
                    folder,
                ) else {
                    return (200, json!({"error": "no folder"}));
                };
                // Pass 10: a write of the run's scratch folder, first.
                if let Some(served) = crate::code::auto::lock::serve_workdir_write(&run_id, &asked)
                {
                    return match served {
                        Ok(written) => (200, json!({"written": written})),
                        Err(error) => (200, json!({"error": error})),
                    };
                }
                return match crate::code::auto::lock::serve_write(&run_id, &folder, &asked) {
                    Ok(written) => (200, json!({"written": written})),
                    Err(error) => (200, json!({"error": error})),
                };
            }
            if path == "/auto/observe" {
                let mut answer = json!({"tracked": true});
                if let Ok(seen) =
                    serde_json::from_slice::<crate::code::auto::Observed>(&request.body)
                {
                    // The person's message coming back: what the app added
                    // to what they typed (an inclusion, a skill, the
                    // project's block) is the plugin's to scan and report as
                    // a piece of its own (pass 3, N1).
                    if let Some(rest) = crate::code::auto::observe(&run_id, &seen) {
                        answer["person"] = json!(true);
                        answer["rest"] = json!(rest
                            .chars()
                            .take(crate::code::auto::MAX_OBSERVED_CHARS)
                            .collect::<String>());
                    }
                }
                return (200, answer);
            }
            if path == "/auto/runtime" {
                // The runtime's own approval of a call the rules let
                // through, in Auto (pass 3): the judge answers it.
                let Ok(asked) = serde_json::from_slice::<RuntimeApproval>(&request.body) else {
                    return (400, json!({"error": "an approval names its call"}));
                };
                let verdict = crate::code::auto::arbiter::judge_runtime(
                    &run_id,
                    &lineage,
                    folder,
                    &asked.question,
                    &asked.description.chars().take(400).collect::<String>(),
                )
                .await;
                return (200, json!({"tracked": true, "verdict": verdict}));
            }
            let Ok(asked) = serde_json::from_slice::<Judge>(&request.body) else {
                return (400, json!({"error": "a judge's question names a ticket"}));
            };
            (
                200,
                crate::code::auto::arbiter::judge(&asked.ticket, &session_id, &lineage).await,
            )
        }
        // The sessions that received a secret's content (lot C3.5, third
        // and fourth passes, `code::rules::secret_sessions`): marked when a
        // call that may send one ran, and an approved `read_file` of a
        // secret served by the app. Whether a session is marked is read by
        // the provider proxy itself, never asked here. Behind the same
        // tokens as a rule's question.
        ("POST", path @ ("/rules/secret-read" | "/rules/serve")) => {
            #[derive(serde::Deserialize)]
            struct Secret {
                session_id: String,
                #[serde(default)]
                lineage: Vec<String>,
                #[serde(default)]
                path: Option<String>,
                /// The runtime's home, which the proxy holds marked.
                #[serde(default)]
                home: Option<String>,
            }
            let Ok(asked) = serde_json::from_slice::<Secret>(&request.body) else {
                return (
                    400,
                    json!({"error": "a secret's question names its session"}),
                );
            };
            let lineage = lineage_of(&asked.session_id, &asked.lineage);
            let (allowed, run_id) = match lookup(&lineage) {
                Some(run) => (
                    may_act(request, own_token, &run, false).await,
                    Some(run.run_id.clone()),
                ),
                None => match crate::code::guard::run_following(&lineage) {
                    Some(run_id) => (
                        may_act_on(request, own_token, &run_id, None, false).await,
                        Some(run_id),
                    ),
                    None => (false, None),
                },
            };
            if !allowed {
                return (200, json!({"tracked": false}));
            }
            // A Code mode run's home is the app's to say (lot C4.1b, fourth
            // pass, M-1): its mark is filed where its proxy reads it,
            // whatever home its plugin names.
            let asked = Secret {
                home: run_id
                    .as_deref()
                    .and_then(crate::hermes_bridge::code_runtime::home_of_run)
                    .or(asked.home),
                ..asked
            };
            match path {
                "/rules/secret-read" => {
                    crate::code::rules::secret_sessions::mark_in(
                        &asked.session_id,
                        asked.home.as_deref(),
                    );
                    let session = asked.session_id.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::code::rules::secret_values::remember_expected(&session);
                    })
                    .await;
                    (200, json!({"tracked": true, "marked": true}))
                }
                _ => {
                    let Some(file) = asked.path.filter(|p| std::path::Path::new(p).is_absolute())
                    else {
                        return (400, json!({"error": "a served read names its file"}));
                    };
                    let real = crate::code::rules::paths::real(std::path::Path::new(&file));
                    let home = asked.home;
                    match tokio::task::spawn_blocking(move || {
                        let sessions: Vec<&str> = lineage.iter().map(String::as_str).collect();
                        crate::code::rules::secret_sessions::serve(
                            &sessions,
                            &real,
                            home.as_deref(),
                        )
                    })
                    .await
                    {
                        Ok(Ok((content, truncated))) => (
                            200,
                            json!({"tracked": true, "content": content, "truncated": truncated}),
                        ),
                        Ok(Err(error)) => (200, json!({"tracked": true, "error": error})),
                        Err(_) => (500, json!({"error": "the file was not read"})),
                    }
                }
            }
        }
        ("POST", "/hooks/count") => {
            let Ok(ask) = serde_json::from_slice::<crate::code::ext::hooks::RunAsk>(&request.body)
            else {
                return (200, json!({"tracked": true, "hooks": 1}));
            };
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let Some(run) = lookup(&lineage) else {
                return (200, json!({"tracked": false}));
            };
            if !may_act(request, own_token, &run, true).await {
                // Another runtime: what it would run cannot be told; the
                // run's question refuses then.
                return (200, json!({"tracked": true, "hooks": 1}));
            }
            let root = run.folder().to_path_buf();
            match tokio::task::spawn_blocking(move || {
                crate::code::ext::hooks::count_answer(&ask, Some(&root))
            })
            .await
            {
                Ok(answer) => (200, answer),
                Err(_) => (200, json!({"tracked": true, "hooks": 1})),
            }
        }
        ("POST", "/hooks/run") => {
            let Ok(ask) = serde_json::from_slice::<crate::code::ext::hooks::RunAsk>(&request.body)
            else {
                return (
                    200,
                    json!({"action": "deny", "reason": "Sub Rosa could not read the project's hooks."}),
                );
            };
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let Some(run) = lookup(&lineage) else {
                // No run follows the session: no folder, nothing to run.
                return (200, json!({"tracked": false}));
            };
            if !may_act(request, own_token, &run, true).await {
                // Another runtime: its hooks cannot be told, and fail.
                return (
                    200,
                    json!({"tracked": true, "action": "deny", "reason": "Sub Rosa could not check this folder's hooks."}),
                );
            }
            let launch = spawn_launch(request, own_token);
            let root = run.folder().to_path_buf();
            let journaled_tool = ask.tool_name.clone();
            let run_id = run.run_id.clone();
            match tokio::task::spawn_blocking(move || {
                crate::code::ext::hooks::run_answer(&ask, Some(&root), launch.as_ref())
            })
            .await
            {
                Ok(answer) => {
                    // The hooks' decision enters the run's provenance
                    // journal (lot C8.2, second pass, M4).
                    journal_decision(&run_id, "hooks", &answer, journaled_tool, None);
                    (200, answer)
                }
                Err(_) => (
                    200,
                    json!({"tracked": true, "action": "deny", "reason": "Sub Rosa could not run this folder's hooks."}),
                ),
            }
        }
        // A refused turn's commands, thrown away unrun (audit of C3.4, N2).
        ("POST", "/commands/discard") => {
            let Ok(ask) =
                serde_json::from_slice::<crate::code::ext::commands::TakeAsk>(&request.body)
            else {
                return (400, json!({"error": "a turn's commands name its session"}));
            };
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let Some(run) = lookup(&lineage) else {
                return (200, json!({"discarded": 0}));
            };
            if !may_act(request, own_token, &run, true).await {
                return (200, json!({"discarded": 0}));
            }
            let root = run.folder().to_path_buf();
            let gone = crate::code::ext::commands::discard(&root, &ask.user_message);
            (200, json!({"discarded": gone}))
        }
        ("POST", "/commands/take") => {
            let Ok(ask) =
                serde_json::from_slice::<crate::code::ext::commands::TakeAsk>(&request.body)
            else {
                return (400, json!({"error": "a turn's commands name its session"}));
            };
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let Some(run) = lookup(&lineage) else {
                return (200, json!({"commands": []}));
            };
            if !may_act(request, own_token, &run, true).await {
                return (200, json!({"commands": []}));
            }
            let launch = spawn_launch(request, own_token);
            let jailed = launch.is_some();
            let root = run.folder().to_path_buf();
            let session = ask.session_id.clone();
            match tokio::task::spawn_blocking(move || {
                let canonical = root.canonicalize().ok();
                let granted = canonical.as_deref().and_then(crate::code::trust::granted);
                let rules = |line: &str| {
                    let question = crate::code::rules::Ask {
                        run_workdir: None,
                        session_id: session.clone(),
                        lineage: Vec::new(),
                        tool_name: "terminal".to_string(),
                        command: Some(line.to_string()),
                        workdir: None,
                        cwd: canonical
                            .as_ref()
                            .map(|root| root.to_string_lossy().into_owned()),
                        paths: Vec::new(),
                        paths_unread: false,
                        text: None,
                        path: None,
                        env_changed: Vec::new(),
                        env_unknown: false,
                        // No model is known here: a secret file is never read (lot C3.5);
                        // no mode either, the run's mode answers the assistant's calls.
                        patch_mode: None,
                        mode_only: false,
                        model: None,
                        target: None,
                        process_command: None,
                        edit_old: None,
                        edit_new: None,
                        edit_patch: None,
                        edit_old_len: None,
                        edit_new_len: None,
                        edit_patch_len: None,
                        edit_truncated: false,
                    };
                    crate::code::rules::answer(&question, canonical.as_deref(), jailed)
                        .get("action")
                        .and_then(serde_json::Value::as_str)
                        .and_then(crate::code::rules::Action::parse)
                        .unwrap_or(crate::code::rules::Action::Ask)
                };
                crate::code::ext::commands::take_and_run(
                    &root,
                    &ask.user_message,
                    launch.as_ref(),
                    granted.as_ref(),
                    &rules,
                )
            })
            .await
            {
                Ok(answer) => (200, answer),
                Err(_) => (500, json!({"error": "the commands were not read"})),
            }
        }
        // An approval answered from the phone (lot C6.2): the runtime waits
        // on a call the rules asked about, the plugin's wait for a decision
        // this desk accepted, and what the runtime did. Only in the app's
        // process (the desk): the code CLI keeps its standing policy.
        ("POST", "/approvals/open") => {
            use crate::code::approvals::desk;
            let Ok(ask) = serde_json::from_slice::<desk::routes::Open>(&request.body) else {
                return (
                    400,
                    json!({"error": "an approval names its session and call"}),
                );
            };
            let Some(pool) = desk::installed() else {
                return (200, json!({"supervised": false}));
            };
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let run_id = match lookup(&lineage) {
                Some(run) if may_act(request, own_token, &run, false).await => run.run_id.clone(),
                Some(_) => return (200, json!({"supervised": false})),
                None => match crate::code::guard::run_following(&lineage) {
                    Some(run_id) if may_act_on(request, own_token, &run_id, None, false).await => {
                        run_id
                    }
                    _ => return (200, json!({"supervised": false})),
                },
            };
            let key = ask.rule_key.strip_prefix("subrosa_rule:").unwrap_or("");
            if ask.tool_call_id.is_empty() || key.is_empty() {
                return (200, json!({"supervised": false}));
            }
            let home = std::env::var("HOME").ok();
            match desk::open(
                &pool,
                &run_id,
                &ask.session_id,
                &ask.tool_call_id,
                key,
                ask.runtime_timeout,
                home.as_deref(),
                chrono::Utc::now(),
            )
            .await
            {
                Ok(Some(desk::Opened::Phone(request_id))) => (
                    200,
                    json!({"supervised": true, "phone": true, "request_id": request_id}),
                ),
                // The phone is told, the desk answers: the plugin waits for
                // no decision, and reports the end so the request closes.
                Ok(Some(desk::Opened::DeskOnly(request_id))) => (
                    200,
                    json!({"supervised": true, "phone": false, "request_id": request_id}),
                ),
                Ok(None) => (200, json!({"supervised": false})),
                Err(error) => {
                    tracing::warn!(code = %error.code, "code approvals: a request did not open");
                    (200, json!({"supervised": false}))
                }
            }
        }
        ("POST", path @ ("/approvals/await" | "/approvals/close")) => {
            use crate::code::approvals::desk;
            let Some(pool) = desk::installed() else {
                return (200, json!({"open": false}));
            };
            let request_id = match path {
                "/approvals/await" => serde_json::from_slice::<desk::routes::Await>(&request.body)
                    .map(|ask| ask.request_id)
                    .ok(),
                _ => serde_json::from_slice::<desk::routes::Close>(&request.body)
                    .map(|ask| ask.request_id)
                    .ok(),
            };
            let Some(request_id) = request_id else {
                return (400, json!({"error": "an approval is named"}));
            };
            // Only the runtime that serves the request's run.
            let Ok(Some(run_id)) = desk::run_of(&pool, &request_id).await else {
                return (200, json!({"open": false}));
            };
            let allowed = match run_by_id(&run_id) {
                Some(run) => may_act(request, own_token, &run, false).await,
                None => may_act_on(request, own_token, &run_id, None, false).await,
            };
            if !allowed {
                return (200, json!({"open": false, "reason": "another runtime"}));
            }
            if path == "/approvals/await" {
                // A bounded number of waits at once: a plugin past it asks
                // again a moment later, never holding a place a step needs.
                let Ok(_place) = APPROVAL_WAITS.try_acquire() else {
                    return (200, json!({"open": true, "decision": null, "held": false}));
                };
                return (
                    200,
                    desk::await_decision(&pool, &request_id, desk::AWAIT_HOLD).await,
                );
            }
            let Ok(close) = serde_json::from_slice::<desk::routes::Close>(&request.body) else {
                return (400, json!({"error": "an approval is named"}));
            };
            match desk::close(
                &pool,
                &request_id,
                &close.choice,
                close.phone_decision.as_deref(),
                chrono::Utc::now(),
            )
            .await
            {
                Ok(()) => (200, json!({"closed": true})),
                Err(error) => (500, json!({"error": error.message, "code": error.code})),
            }
        }
        ("POST", "/session/followed") => {
            #[derive(Deserialize)]
            struct Followed {
                session_id: String,
            }
            let Ok(ask) = serde_json::from_slice::<Followed>(&request.body) else {
                return (400, json!({"error": "a session is named"}));
            };
            // The session itself, never a parent: the app's own record.
            let followed = !ask.session_id.is_empty() && run_for(&ask.session_id).is_some();
            (200, json!({"followed": followed}))
        }
        ("POST", "/agents/profile") => {
            #[derive(Deserialize)]
            struct ProfileAsk {
                session_id: String,
                #[serde(default)]
                lineage: Vec<String>,
                name: String,
            }
            let Ok(ask) = serde_json::from_slice::<ProfileAsk>(&request.body) else {
                return (
                    400,
                    json!({"error": "a profile's question names its session"}),
                );
            };
            let lineage = lineage_of(&ask.session_id, &ask.lineage);
            let folder = match lookup(&lineage) {
                Some(run) if may_act(request, own_token, &run, true).await => {
                    Some(run.folder().to_path_buf())
                }
                // No run, or another runtime's: the shipped profiles only.
                _ => None,
            };
            match tokio::task::spawn_blocking(move || {
                let granted = folder
                    .and_then(|folder| folder.canonicalize().ok())
                    .and_then(|root| crate::code::trust::granted(&root));
                crate::code::ext::agents::profile_answer(granted.as_ref(), &ask.name)
            })
            .await
            {
                Ok(answer) => (200, answer),
                Err(_) => (500, json!({"error": "the profile was not read"})),
            }
        }
        _ => (404, json!({"error": "no such route"})),
    }
}

/// A coordinates file for spawn `id` (one runtime, its plugin loaded
/// again by each test process), jailed or not, in `folder` (tests of the
/// plugins that ask the service).
#[cfg(test)]
pub(crate) fn coords_for_tests(
    home: &Path,
    folder: &Path,
    launch: Option<crate::hermes_bridge::jailed_run::Launch>,
    id: &str,
) -> PathBuf {
    let service = ensure_started().expect("the code service");
    let coords = hand_off_for(home, service, id).expect("coordinates");
    bind_spawn_folder(id, folder);
    let mut spawns = lock(&SPAWNS);
    let entry = spawns.entry(id.to_string()).or_default();
    entry.jailed = launch
        .as_ref()
        .is_some_and(|launch| launch.profile.is_some());
    entry.launch = launch;
    coords
}

/// The runtime's own approval of a call, in Auto (lot C8.1, pass 3): the
/// call's rules question as the plugin sent it, and the runtime's reason.
#[derive(serde::Deserialize)]
struct RuntimeApproval {
    question: crate::code::rules::Ask,
    #[serde(default)]
    description: String,
}

#[cfg(test)]
mod tests;
