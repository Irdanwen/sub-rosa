//! A Code mode runtime of its own, in a home of its own (lot C4.1b,
//! ADR-0127 and ADR-0140 addenda 2026-11-15, second pass).
//!
//! A chat in Code mode gets a runtime process of its own, for as long as
//! its run is followed:
//!
//! - **its own home** (`<data>/hermes-code-<run id>`, named by its run):
//!   its own `config.yaml` rendered for it alone, its own `state.db` that
//!   holds its conversation and nothing else, its own sessions, caches,
//!   skills and soul. Its jail opens that home and nothing else of the
//!   app's data: never the sandboxed home (every other conversation), the
//!   shared home, another run's home or the shared proxy's coordinates;
//! - **its conversation taken in and given back by the app**, each time by
//!   the runtime's own export and import (`subrosa_admin.py`), each run in
//!   a jail: out of the sandboxed home under that home's reader, into its
//!   own under its own reader, and back the same way when Code mode stops;
//!   the webview reads the conversation from it meanwhile (`route_for`);
//! - **its own tokens**: a completion proxy of its own (the model listing
//!   and chat completions, nothing else: `headless::start_provider_proxy_for_app`),
//!   and a token of its own to the notes' relay, which runs the read tools
//!   alone (`context_relay::read_only_for`);
//! - launched by `spawn_in_run` with a mark of its own, under a profile
//!   that ends on its run's network, with its run's egress proxy and a
//!   closed environment, the runtime's three hosts closed (its update check
//!   and its two model caches written by the app in its home, the scanner
//!   off);
//! - stopped by the reaper (`kill_process_group`) when Code mode stops,
//!   when its run changes, when it dies, and when the app quits.
//!
//! Third pass (counter-audit H1, M3, M4, B2): what comes back from the
//! run's home is admitted against the app's own record of what it gave
//! (`code_handoff`), never over a conversation that moved outside Code
//! mode; the secret mark follows the conversation; a stop holds the start
//! lock for its whole length; every home left behind is handed back.
//!
//! Routing fails closed (audit D4, `decide`): a chat in Code mode whose run
//! is not followed, whose record or home cannot be read, or whose Code mode
//! is stopping, is refused with a sentence, never sent to the shared
//! runtime. At most [`MAX_CODE_RUNTIMES`] at once; a dead one frees its
//! place (`admits`).

#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use super::{HermesBridge, HermesBridgeConnection};
use crate::domain::types::AppError;

/// The most Code mode runtimes of their own at once.
pub(crate) const MAX_CODE_RUNTIMES: usize = 2;

/// The most homes of Code mode runs kept on disk: past it, the caches of
/// the oldest whose runtime is not running are emptied (they are rebuilt).
pub(crate) const MAX_KEPT_HOMES: usize = 6;

/// The runtime's own minimum window (`MINIMUM_CONTEXT_LENGTH` of the
/// pinned runtime), written when the catalog does not say a model's.
const MIN_CONTEXT_LENGTH: i64 = 64_000;

/// The runtime's cache of model windows, under its home.
pub(crate) const CONTEXT_CACHE_FILE: &str = "context_length_cache.yaml";

/// The runtime's own cache of the third-party model catalog
/// (`openrouter.ai/api/v1/models`), under its home, read instead of asking
/// while its file is less than an hour old (its `_MODEL_CACHE_TTL`).
pub(crate) const METADATA_CACHE_FILE: &str = "cache/openrouter_model_metadata.json";

/// The prefix of a Code mode run's own home, in the app's data folder.
pub(crate) const HOME_PREFIX: &str = "hermes-code-";

/// The folder of its home where the app writes the scripts its MCP servers
/// run (not a state folder: read-only to its jail).
const SCRIPTS_DIR: &str = "subrosa-mcp";

/// The app's mark that the conversation was taken into the home (a file at
/// its top, which the jail cannot write).
const IMPORTED_MARK: &str = ".subrosa-imported";

/// What a run's conversation may bring back (third pass, H1, M4).
#[path = "code_handoff.rs"]
pub(crate) mod code_handoff;
#[path = "code_runtime_seam.rs"]
mod seam;
use self::seam::{give_back_via, take_in_via, GiveBackParts, Seam};

/// One live Code mode runtime.
struct CodeRuntime {
    run_id: String,
    folder: PathBuf,
    home: PathBuf,
    child: Child,
    connection: HermesBridgeConnection,
    egress: Option<crate::code::egress_proxy::RunProxy>,
    /// Its completion proxy: stopped when dropped.
    _completion: super::headless::HeadlessProxy,
    /// Its own notes' relay (third pass, M2): a listener of its own, closed
    /// with it.
    relay: Option<super::context_relay::OwnRelay>,
    /// Its jail's mark: what of it outlives its leader is swept by it.
    mark: String,
    /// Its jail locks the project's checks (lot C8.1: a run in Auto).
    locked: bool,
}

static RUNTIMES: std::sync::LazyLock<Mutex<HashMap<String, CodeRuntime>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// The chats whose Code mode is stopping (audit D8).
static STOPPING: std::sync::LazyLock<Mutex<HashSet<String>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashSet::new()));

/// One start at a time.
static STARTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn lock<T>(mutex: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRuntimeRequest {
    pub session_id: String,
}

/// The chat's own runtime, or none: the chat is not in Code mode, its
/// conversation is the unrestricted runtime's, or nothing jails on this
/// machine. Then the chat keeps the runtime of its mode. Anything else is
/// an error: the message is not sent.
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

/// Where a chat's messages go (audit D4): the runtime of its mode, its own
/// runtime, or nowhere, with why. Pure, so each way it fails closed is
/// tested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// No Code mode, an unrestricted conversation, or no jail here.
    ModeRuntime,
    /// Its own runtime, on this run and folder.
    Own { run_id: String, folder: PathBuf },
    /// Refused, by its code (`refusal` says it).
    Refuse(&'static str),
}

/// Whose conversation it is, as far as the app can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Home {
    Sandboxed,
    Unrestricted,
    Unknown,
}

pub(crate) const REFUSED_UNREADABLE: &str = "code_runtime_record_unreadable";
pub(crate) const REFUSED_LEGACY: &str = "code_runtime_legacy";
pub(crate) const REFUSED_STOPPING: &str = "code_runtime_stopping";
pub(crate) const REFUSED_UNFOLLOWED: &str = "code_runtime_unfollowed";
pub(crate) const REFUSED_UNKNOWN_HOME: &str = "code_runtime_home_unknown";
pub(crate) const REFUSED_MEETING_SHARED: &str = "code_meeting_shared_runtime";

/// Whether a Code mode chat can have a runtime of its own here: jailed,
/// with the servers chosen for it alone. Only macOS's jail gives one.
#[must_use]
pub(crate) fn possible() -> bool {
    cfg!(target_os = "macos") && super::sandbox_profile::jail_engages()
}

/// The lock every start of a runtime of its own holds for all its length
/// (lot C8.4, third pass, b1): a meeting's binding takes it too, so it
/// reads whether the chat's runtime runs, and the task's row, with no start
/// in progress.
pub(crate) async fn start_lock() -> tokio::sync::MutexGuard<'static, ()> {
    STARTS.lock().await
}

/// Whether the chat `session_id` has a runtime of its own running now.
#[must_use]
pub(crate) fn runs_for(session_id: &str) -> bool {
    lock(&RUNTIMES)
        .get_mut(session_id)
        .is_some_and(|runtime| matches!(runtime.child.try_wait(), Ok(None)))
}

/// Whether a runtime of its own reads the person's notes and memory: never
/// for a chat born of a meeting, whose one input is the spec the person
/// read (lot C8.4, second pass, M1).
#[must_use]
pub(crate) fn reads_the_person(meeting_chat: bool) -> bool {
    !meeting_chat
}

/// The servers a runtime of its own is offered: the code tools, the
/// checks, and the notes' read tools through its own relay when it reads
/// the person (`notes`).
#[must_use]
pub(crate) fn offered_servers(code_mcp: &str, checks: &str, notes: Option<&str>) -> String {
    format!("{code_mcp}{checks}{}", notes.unwrap_or_default())
}

/// A chat born of a meeting never goes to the runtime of its mode, which
/// reads the notes (lot C8.4, second pass, M1): refused there.
#[must_use]
pub(crate) fn meeting_route(route: Route, meeting_chat: bool) -> Route {
    match route {
        Route::ModeRuntime if meeting_chat => Route::Refuse(REFUSED_MEETING_SHARED),
        other => other,
    }
}

/// The sentence of each refusal of [`decide`].
fn refusal(code: &'static str) -> AppError {
    match code {
        REFUSED_UNREADABLE => AppError::new(
            "code_runtime_record_unreadable",
            "Code mode's record of this chat cannot be read, so this message was not sent. Turn Code mode off and on again.",
        ),
        REFUSED_LEGACY => AppError::new(
            "code_runtime_legacy",
            "This chat's Code mode started before its runs had their own runtime. Turn Code mode off and on again to send this message.",
        ),
        REFUSED_STOPPING => AppError::new(
            "code_runtime_stopping",
            "Code mode is stopping for this chat. Send this message again in a moment.",
        ),
        REFUSED_MEETING_SHARED => crate::code::meeting::commands::no_own_runtime(),
        REFUSED_UNFOLLOWED => AppError::new(
            "code_runtime_unfollowed",
            "Code mode's run of this chat could not be followed, so this message was not sent. Turn Code mode off and on again.",
        ),
        _ => AppError::new(
            "code_runtime_home_unknown",
            "Sub Rosa cannot tell where this chat is kept, so this Code mode message was not sent. Try again in a moment.",
        ),
    }
}

/// The route for a chat: its Code mode record, whether its run is followed
/// now, whose conversation it is, whether its Code mode is stopping, and
/// whether a jail engages here.
pub(crate) fn decide(
    record: &crate::code_review::CodeRecord,
    followed: bool,
    home: Home,
    stopping: bool,
    jail: bool,
) -> Route {
    use crate::code_review::CodeRecord;
    let refuse = Route::Refuse;
    match record {
        CodeRecord::Off => Route::ModeRuntime,
        CodeRecord::Unreadable => refuse(REFUSED_UNREADABLE),
        _ if stopping => refuse(REFUSED_STOPPING),
        // Nothing jails here: there is no filter to give (ADR-0127, point 8).
        _ if !jail => Route::ModeRuntime,
        CodeRecord::Legacy => refuse(REFUSED_LEGACY),
        CodeRecord::Timeline { run_id, folder } => match (followed, home) {
            (false, _) => refuse(REFUSED_UNFOLLOWED),
            (true, Home::Unrestricted) => Route::ModeRuntime,
            (true, Home::Unknown) => refuse(REFUSED_UNKNOWN_HOME),
            (true, Home::Sandboxed) => Route::Own {
                run_id: run_id.clone(),
                folder: folder.clone(),
            },
        },
    }
}

/// The sandbox mark of a Code mode run whose runtime this process just
/// spawned (lot C6.4): `Some(true)` only when the command that was spawned
/// is `sandbox-exec -f <profile>` with the profile a file that is there, so
/// Seatbelt applied that profile; anything else is undecided (`None`, the
/// mark stays absent and the phone says its device did not say). Read from
/// the launch itself, never from the platform.
pub(crate) fn launch_mark(
    program: &std::ffi::OsStr,
    args: &[std::ffi::OsString],
    spawned: bool,
) -> Option<bool> {
    if !spawned || program != std::ffi::OsStr::new(super::SANDBOX_EXEC_PATH) {
        return None;
    }
    let profile = args
        .iter()
        .position(|arg| arg == "-f")
        .and_then(|at| args.get(at + 1))?;
    std::path::Path::new(profile).is_file().then_some(true)
}

/// The sandbox mark of a Code mode run that works in the chat's shared
/// runtime (the mode's runtime, lot C6.4): `Some(false)` when that runtime
/// is known unrestricted (no jail engages on this machine, or the chat's
/// home is the unrestricted one, Full mode), `None` for anything else.
pub(crate) fn mode_runtime_mark(
    record: &crate::code_review::CodeRecord,
    jail: bool,
    followed: bool,
    home: Home,
) -> Option<bool> {
    let crate::code_review::CodeRecord::Timeline { .. } = record else {
        return None;
    };
    if !jail || (followed && home == Home::Unrestricted) {
        Some(false)
    } else {
        None
    }
}

/// Writes `mark` on the run's row and its mirror at once; `None` writes
/// nothing (the mark stays absent). Best effort for the app: a failure is
/// logged and leaves the mark absent, which the phone reads as unknown.
pub(crate) async fn write_mark(pool: &sqlx_sqlite::SqlitePool, run_id: &str, mark: Option<bool>) {
    let Some(mark) = mark else { return };
    if let Err(error) = crate::code::runs::set_sandboxed(pool, run_id, mark).await {
        tracing::warn!(code = %error.code, "a Code mode run's sandbox mark was not written");
    }
}

/// A stored chat's id. A run's id is a [`RunId`]: both are strings, so the
/// compiler would let one stand for the other, and a swap would only show
/// in what a person's chat does (X2, pass 4, M-a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SessionId<'a>(pub(crate) &'a str);

/// A Code mode run's id (see [`SessionId`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunId<'a>(pub(crate) &'a str);

/// The three homes a hand over names, which are all paths: the shared
/// sandboxed home the conversation leaves, the run's home it enters, and
/// the reader the run's home is read under. One value, so they cannot be
/// given in another order.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Homes<'a> {
    pub(crate) sandboxed: &'a Path,
    pub(crate) home: &'a Path,
    pub(crate) reader: &'a Path,
}

impl Homes<'_> {
    /// The table of both homes' readers, the one way a hand over or a give
    /// back builds it (X2, pass 5, B-a): the sandboxed home's reader is made
    /// FOR the sandboxed home (`read_sandboxed` is given that path and no
    /// other), the run's reader is the one the homes carry.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn readers(
        &self,
        read_sandboxed: impl FnOnce(&Path) -> Result<PathBuf, AppError>,
    ) -> Result<Vec<(PathBuf, PathBuf)>, AppError> {
        Ok(readers_of(self, read_sandboxed(self.sandboxed)?))
    }
}

/// Each home with the reader it is read under: the sandboxed home under
/// its own reader, the run's under the run's, never the other way.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn readers_of(homes: &Homes<'_>, sandboxed_reader: PathBuf) -> Vec<(PathBuf, PathBuf)> {
    vec![
        (homes.sandboxed.to_path_buf(), sandboxed_reader),
        (homes.home.to_path_buf(), homes.reader.to_path_buf()),
    ]
}

/// The reader a home is read under, in a table [`readers_of`] made; none
/// for a home it does not name (never run without one).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn reader_for<'a>(readers: &'a [(PathBuf, PathBuf)], home: &Path) -> Option<&'a PathBuf> {
    readers
        .iter()
        .find(|(known, _)| known == home)
        .map(|(_, reader)| reader)
}

async fn record_mark<P: AppParts>(parts: &P, run_id: RunId<'_>, mark: Option<bool>) {
    if mark.is_none() {
        return;
    }
    match parts.pool().await {
        Ok(pool) => write_mark(&pool, run_id.0, mark).await,
        Err(error) => {
            tracing::warn!(code = %error.code, "a Code mode run's sandbox mark was not written");
        }
    }
}

/// Whether one more runtime may start, `running` being how many still run
/// (a dead one does not count: audit D12).
pub(crate) fn admits(running: usize) -> bool {
    running < MAX_CODE_RUNTIMES
}

/// Whether a chat's runtime may start with `chats` running and `team` held
/// by a team's turns: the two count together (lot C7.6, pass 2).
pub(crate) fn chat_admits(chats: usize, team: usize) -> bool {
    admits(chats + team)
}

/// The most runtimes a team's turns hold at once (lot C7.6, pass 2): one
/// place is always left to a chat in Code mode, so a team never starves the
/// chat the person has open, and the two together never pass
/// [`MAX_CODE_RUNTIMES`].
pub(crate) const MAX_TEAM_RUNTIMES: usize = MAX_CODE_RUNTIMES - 1;

/// A test that holds or counts the runtime places holds this first: the
/// places are the process's, and two such tests would see one another's.
#[cfg(test)]
pub(crate) static TEST_PLACES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The runtimes of the team's turns running now: counted with the chats'.
static TEAM_PLACES: Mutex<usize> = Mutex::new(0);

/// How many runtimes a team's turns hold now.
#[must_use]
pub(crate) fn team_runtimes() -> usize {
    *lock(&TEAM_PLACES)
}

/// Whether a team's turn may have a runtime now: the team holds fewer than
/// [`MAX_TEAM_RUNTIMES`], and with the chats' own the total is under
/// [`MAX_CODE_RUNTIMES`].
#[must_use]
pub(crate) fn team_admits(chats: usize, team: usize) -> bool {
    team < MAX_TEAM_RUNTIMES && admits(chats + team)
}

/// The chats' runtimes that still run (a dead one frees its place, D12).
fn chats_running() -> usize {
    let mut map = lock(&RUNTIMES);
    map.values_mut()
        .filter_map(|runtime| matches!(runtime.child.try_wait(), Ok(None)).then_some(()))
        .count()
}

/// The runtimes that hold the places now: `(chats, team)`. What the surface
/// says when a team's turn waits for a place (lot C7.6, pass 3).
#[must_use]
pub(crate) fn places() -> (usize, usize) {
    (chats_running(), team_runtimes())
}

/// Whether a chat's runtime may start now: the chats' own and the team's
/// turns are counted together. The refusal is what the person is told.
///
/// # Errors
///
/// No place is free: the chats hold them, or a team's turn holds one.
pub(crate) fn chat_start_admitted() -> Result<(), AppError> {
    let team = team_runtimes();
    if chat_admits(lock(&RUNTIMES).len(), team) {
        return Ok(());
    }
    Err(if team > 0 {
        AppError::new(
            "code_runtime_limit",
            "A team's turn holds a place that this chat needs. Wait for the turn to end, or turn Code mode off in the other chat, then send this message again.",
        )
    } else {
        AppError::new(
            "code_runtime_limit",
            "Two chats in Code mode already run. Turn Code mode off in one of them, then send this message again.",
        )
    })
}

/// Whether a team's turn would have a place right now (read, not taken).
#[must_use]
pub(crate) fn team_has_place() -> bool {
    team_admits(chats_running(), team_runtimes())
}

/// A place a team's turn holds, given back when it drops.
pub(crate) struct TeamPlace;

impl Drop for TeamPlace {
    fn drop(&mut self) {
        let mut places = lock(&TEAM_PLACES);
        *places = places.saturating_sub(1);
    }
}

/// Takes a place for a team's turn, under the same lock a chat's start
/// holds, so the two never both take the last one. `None`: no place now.
pub(crate) async fn take_team_place() -> Option<TeamPlace> {
    let _starts = start_lock().await;
    purge_dead();
    let chats = chats_running();
    let mut places = lock(&TEAM_PLACES);
    if !team_admits(chats, *places) {
        return None;
    }
    *places += 1;
    Some(TeamPlace)
}

/// Marks a chat's Code mode as stopping until the guard drops.
pub(crate) fn stopping(session_id: &str) -> StoppingGuard {
    lock(&STOPPING).insert(session_id.to_string());
    StoppingGuard(session_id.to_string())
}

/// While it lives, the chat's Code mode is stopping.
pub(crate) struct StoppingGuard(String);

impl Drop for StoppingGuard {
    fn drop(&mut self) {
        lock(&STOPPING).remove(&self.0);
    }
}

fn is_stopping(session_id: &str) -> bool {
    lock(&STOPPING).contains(session_id)
}

/// What the app's own answers are made of, and nothing else: the four
/// things only the running app has (its data folder, its database, the
/// run its code service follows, a runtime to spawn) and whether a runtime
/// of its own can exist here. [`Live`] is the only real one, one line each
/// and typed so they cannot be swapped; [`AppEnv`] holds all the logic on
/// top of them, so a test runs it on parts of its own (a real database in a
/// folder of its own) instead of a window's handle, which cannot be made
/// outside a running app (`AppHandle` is the real runtime's, in some forty
/// signatures).
pub(crate) trait AppParts {
    fn data_dir(&self) -> Result<PathBuf, AppError>;
    async fn pool(&self) -> Result<sqlx_sqlite::SqlitePool, AppError>;
    /// Whether a Code mode chat can have a runtime of its own here.
    fn own_runtime_possible(&self) -> bool;
}

/// The parts only a runtime's connection asks for.
pub(crate) trait RunParts: AppParts {
    async fn followed_run(
        &self,
        session: SessionId<'_>,
    ) -> Result<Option<(String, PathBuf)>, AppError>;
    /// Starts the chat's own runtime, where the platform has one (`None`
    /// where it has not).
    async fn start_runtime(
        &self,
        session: SessionId<'_>,
        run: RunId<'_>,
        folder: &Path,
    ) -> Result<Option<HermesBridgeConnection>, AppError>;
}

/// What `connect` needs from the running app: the parts that cannot exist
/// in a test. The app's own implementation is [`AppEnv`] on [`Live`]; a test
/// stands in with a fake that says what it was asked.
trait ConnectEnv {
    fn data_dir(&self) -> Result<PathBuf, AppError>;
    /// Whether a jail engages here.
    fn jail(&self) -> bool;
    /// The run `session_id` follows now, with its folder.
    async fn followed_run(
        &self,
        session: SessionId<'_>,
    ) -> Result<Option<(String, PathBuf)>, AppError>;
    async fn home_of(&self, data_dir: &Path, session: SessionId<'_>) -> Home;
    async fn is_meeting_chat(&self, session: SessionId<'_>) -> Result<bool, AppError>;
    async fn record_mark(&self, run: RunId<'_>, mark: Option<bool>);
    /// Starts the chat's own runtime, where the platform has one (`None`
    /// where it has not).
    async fn start(
        &self,
        session: SessionId<'_>,
        run: RunId<'_>,
        folder: &Path,
    ) -> Result<Option<HermesBridgeConnection>, AppError>;
}

/// The running app's own parts, for what needs no runtime.
pub(crate) struct Plain<'a>(pub(crate) &'a AppHandle);

impl AppParts for Plain<'_> {
    fn data_dir(&self) -> Result<PathBuf, AppError> {
        crate::app_paths::app_data_dir(self.0)
            .map_err(|error| AppError::new("code_runtime_failed", error.to_string()))
    }

    async fn pool(&self) -> Result<sqlx_sqlite::SqlitePool, AppError> {
        Ok(crate::commands::repositories(self.0).await?.pool.clone())
    }

    fn own_runtime_possible(&self) -> bool {
        possible()
    }
}

/// The running app's own parts, with the bridge a runtime is started from.
pub(crate) struct Live<'a> {
    pub(crate) app: &'a AppHandle,
    pub(crate) bridge: &'a HermesBridge,
}

impl AppParts for Live<'_> {
    fn data_dir(&self) -> Result<PathBuf, AppError> {
        Plain(self.app).data_dir()
    }

    async fn pool(&self) -> Result<sqlx_sqlite::SqlitePool, AppError> {
        Plain(self.app).pool().await
    }

    fn own_runtime_possible(&self) -> bool {
        Plain(self.app).own_runtime_possible()
    }
}

impl RunParts for Live<'_> {
    async fn followed_run(
        &self,
        session: SessionId<'_>,
    ) -> Result<Option<(String, PathBuf)>, AppError> {
        crate::code_review::followed_run(self.app, session.0).await
    }

    async fn start_runtime(
        &self,
        session: SessionId<'_>,
        run: RunId<'_>,
        folder: &Path,
    ) -> Result<Option<HermesBridgeConnection>, AppError> {
        #[cfg(target_os = "macos")]
        {
            start(self.app, self.bridge, session, run, folder)
                .await
                .map(Some)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (self.bridge, session, run, folder);
            Ok(None)
        }
    }
}

/// The app's answers to `connect`: its logic, on the parts it is given.
pub(crate) struct AppEnv<P> {
    pub(crate) parts: P,
}

impl<P: RunParts> ConnectEnv for AppEnv<P> {
    fn data_dir(&self) -> Result<PathBuf, AppError> {
        self.parts.data_dir()
    }

    fn jail(&self) -> bool {
        cfg!(target_os = "macos") && super::sandbox_profile::jail_engages()
    }

    async fn followed_run(
        &self,
        session: SessionId<'_>,
    ) -> Result<Option<(String, PathBuf)>, AppError> {
        self.parts.followed_run(session).await
    }

    async fn home_of(&self, data_dir: &Path, session: SessionId<'_>) -> Home {
        home_of(data_dir, session.0).await
    }

    async fn is_meeting_chat(&self, session: SessionId<'_>) -> Result<bool, AppError> {
        let pool = self.parts.pool().await?;
        crate::code::meeting::store::is_meeting_chat(&pool, session.0).await
    }

    async fn record_mark(&self, run: RunId<'_>, mark: Option<bool>) {
        record_mark(&self.parts, run, mark).await;
    }

    async fn start(
        &self,
        session: SessionId<'_>,
        run: RunId<'_>,
        folder: &Path,
    ) -> Result<Option<HermesBridgeConnection>, AppError> {
        self.parts.start_runtime(session, run, folder).await
    }
}

async fn connect(
    app: &AppHandle,
    bridge: &HermesBridge,
    session_id: &str,
) -> Result<CodeRuntimeConnection, AppError> {
    connect_with(
        &AppEnv {
            parts: Live { app, bridge },
        },
        session_id,
    )
    .await
}

/// The chat that serves `session_id` and the Code mode record read for it: a
/// fork of a chat in Code mode is served by its source's runtime, which holds
/// it in its run's home (ADR-0153 addendum), so every later question of a
/// connection is about the source. Pure: it reads the app's own files.
pub(crate) fn served_by(
    data_dir: &Path,
    session_id: &str,
) -> (String, crate::code_review::CodeRecord) {
    let source = crate::code_review::branch::root_of(data_dir, session_id);
    let record = crate::code_review::record_in(data_dir, &source);
    (source, record)
}

async fn connect_with<E: ConnectEnv>(
    env: &E,
    session_id: &str,
) -> Result<CodeRuntimeConnection, AppError> {
    // Not a stored conversation's id (a draft, a temporary chat): nothing
    // of its own.
    if super::session_owner::valid_session_id(session_id).is_err() {
        return Ok(NONE);
    }
    let data_dir = env.data_dir()?;
    let (source, record) = served_by(&data_dir, session_id);
    let session_id = source.as_str();
    let jail = env.jail();
    let stopping = is_stopping(session_id);
    // Followed (and its home told) only when it matters.
    let (followed, home) = match &record {
        crate::code_review::CodeRecord::Timeline { run_id, .. } if jail && !stopping => {
            let followed = env
                .followed_run(SessionId(session_id))
                .await?
                .is_some_and(|(followed, _)| followed == *run_id);
            (
                followed,
                env.home_of(&data_dir, SessionId(session_id)).await,
            )
        }
        _ => (false, Home::Unknown),
    };
    let route = decide(&record, followed, home, stopping, jail);
    let route = if matches!(route, Route::ModeRuntime) {
        let meeting = env.is_meeting_chat(SessionId(session_id)).await?;
        meeting_route(route, meeting)
    } else {
        route
    };
    match route {
        Route::ModeRuntime => {
            // A Code mode run in the shared runtime: its mark, when that
            // runtime is known unrestricted (lot C6.4).
            if let crate::code_review::CodeRecord::Timeline { run_id, .. } = &record {
                env.record_mark(
                    RunId(run_id),
                    mode_runtime_mark(&record, jail, followed, home),
                )
                .await;
            }
            if matches!(record, crate::code_review::CodeRecord::Off) {
                // Code mode is off: no runtime of its own is left running.
                let removed = lock(&RUNTIMES).remove(session_id);
                if let Some(runtime) = removed {
                    let _ = tokio::task::spawn_blocking(move || end(runtime)).await;
                }
            }
            Ok(NONE)
        }
        Route::Refuse(code) => Err(refusal(code)),
        Route::Own { run_id, folder } => {
            let _start = STARTS.lock().await;
            // Third pass (M4): what was read before the lock is read again
            // under it. A stop takes the same lock for all its length, so
            // a chat whose Code mode stopped meanwhile is told so here.
            still_wanted(data_dir.clone(), session_id, run_id.clone(), folder.clone())?;
            if let Some(connection) = live(session_id, &run_id, &folder) {
                return Ok(CodeRuntimeConnection {
                    connection: Some(connection),
                    run_id: Some(run_id),
                });
            }
            // Its own earlier runtime (another run, or dead): stopped, its
            // home kept for its run.
            let removed = lock(&RUNTIMES).remove(session_id);
            if let Some(runtime) = removed {
                let _ = tokio::task::spawn_blocking(move || end(runtime)).await;
            }
            // A dead runtime frees its place (D12).
            purge_dead();
            chat_start_admitted()?;
            Ok(
                match env
                    .start(SessionId(session_id), RunId(&run_id), &folder)
                    .await?
                {
                    Some(connection) => CodeRuntimeConnection {
                        connection: Some(connection),
                        run_id: Some(run_id),
                    },
                    None => NONE,
                },
            )
        }
    }
}

/// Whose conversation it is: the home the app recorded, else the shared
/// home's database (the unrestricted runtime's) if it has it, else the
/// sandboxed home; a database that cannot be read tells nothing.
async fn home_of(data_dir: &Path, session_id: &str) -> Home {
    let any_home = data_dir.join(super::home_split::SANDBOXED_HOME);
    if let Some(owner) = super::session_owner::recorded(&any_home)
        .get(session_id)
        .copied()
    {
        return match owner {
            super::session_owner::Owner::Sandboxed => Home::Sandboxed,
            super::session_owner::Owner::Shared => Home::Unrestricted,
        };
    }
    match super::session_owner::shared_has(&any_home, session_id).await {
        Some(true) => Home::Unrestricted,
        Some(false) => Home::Sandboxed,
        None => Home::Unknown,
    }
}

/// Removes the runtimes whose process has ended, stopping what is left of
/// them.
fn purge_dead() {
    let dead: Vec<CodeRuntime> = {
        let mut map = lock(&RUNTIMES);
        let gone: Vec<String> = map
            .iter_mut()
            .filter_map(|(session, runtime)| {
                (!matches!(runtime.child.try_wait(), Ok(None))).then(|| session.clone())
            })
            .collect();
        gone.iter()
            .filter_map(|session| map.remove(session))
            .collect()
    };
    for runtime in dead {
        end(runtime);
    }
}

/// The session's runtime when it still runs, for this run and folder.
fn live(session_id: &str, run_id: &str, folder: &Path) -> Option<HermesBridgeConnection> {
    let mut map = lock(&RUNTIMES);
    let runtime = map.get_mut(session_id)?;
    let running = matches!(runtime.child.try_wait(), Ok(None));
    // A run switched into Auto, or out of it, starts again with its checks
    // locked, or no longer (lot C8.1): the jail is fixed at the start.
    let locked =
        crate::code::surface::modes::mode_of(run_id) == crate::code::surface::modes::Mode::Auto;
    (running && runtime.run_id == run_id && runtime.folder == folder && runtime.locked == locked)
        .then(|| runtime.connection.clone())
}

/// Stops a runtime through the reaper; its run's proxy closes after it,
/// its relay token and completion proxy with it. Its home is left as it is.
fn end(mut runtime: CodeRuntime) {
    // A leader still running (not reaped): its group and what it started,
    // through the reaper. A leader already gone (reaped): never its pid
    // again, which the system may have given to another process; what its
    // jail left is swept by its mark alone.
    if matches!(runtime.child.try_wait(), Ok(None)) {
        super::kill_process_group(runtime.child.id());
        let _ = runtime.child.kill();
        let _ = runtime.child.wait();
    } else if !runtime.mark.is_empty() {
        #[cfg(unix)]
        let _ = super::jail_reaper::reap_mark(&runtime.mark);
    }
    crate::code::service::forget_run_spawn(&runtime.run_id);
    // Its relay's listener closes; its token opens nothing any more.
    drop(runtime.relay.take());
    if let Some(egress) = runtime.egress.take() {
        let lost = egress.close();
        if lost > 0 {
            tracing::warn!(lost, "a Code mode run's egress rows were lost");
        }
    }
}

/// Stops every Code mode runtime (the app quits). Their homes stay: their
/// runs are still Code mode's, and the next start takes them up again.
pub(crate) fn stop_all() {
    let all: Vec<CodeRuntime> = lock(&RUNTIMES)
        .drain()
        .map(|(_, runtime)| runtime)
        .collect();
    for runtime in all {
        end(runtime);
    }
}

/// Code mode stops for the chat (or its run changes): its runtime stopped,
/// its conversation given back to the sandboxed home, its own home removed
/// once that is done. A conversation that cannot be given back keeps its
/// home (said in the log); the sweep tries again (`sweep_homes`).
pub(crate) async fn finish(app: &AppHandle, session_id: &str, run_id: Option<&str>) {
    // Third pass (M4): the whole stop under the start lock, so no start
    // runs beside it and none is left half made.
    let _start = stop_under_lock(session_id).await;
    let (Some(run_id), Ok(data_dir)) = (run_id, crate::app_paths::app_data_dir(app)) else {
        return;
    };
    #[cfg(target_os = "macos")]
    if let Some(home) = home_path(&data_dir, run_id) {
        hand_back(app, &data_dir, &home, RunId(run_id), SessionId(session_id)).await;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (data_dir, session_id, run_id);
}

/// The chat's runtime removed and stopped, once no start runs: the start
/// lock taken first and handed back, for the caller to hold to the end of
/// its stop.
async fn stop_under_lock(session_id: &str) -> tokio::sync::MutexGuard<'static, ()> {
    let start = STARTS.lock().await;
    let removed = lock(&RUNTIMES).remove(session_id);
    if let Some(runtime) = removed {
        let _ = tokio::task::spawn_blocking(move || end(runtime)).await;
    }
    start
}

/// Read again under the start lock (third pass, M4; its test, fourth
/// pass): the chat's Code mode is not stopping, and its record still names
/// this run and folder; otherwise the start is refused.
fn still_wanted(
    data_dir: PathBuf,
    session_id: &str,
    run_id: String,
    folder: PathBuf,
) -> Result<(), AppError> {
    if is_stopping(session_id) {
        return Err(refusal(REFUSED_STOPPING));
    }
    if !still_its_run(&data_dir, session_id, &run_id, &folder) {
        return Err(refusal(REFUSED_STOPPING));
    }
    Ok(())
}

/// The home of the live Code mode runtime of `run_id`, as the app made it
/// (fourth pass, M-1): a secret mark of its run is filed there, whatever
/// home its plugin names.
pub(crate) fn home_of_run(run_id: &str) -> Option<String> {
    lock(&RUNTIMES)
        .values()
        .find(|runtime| runtime.run_id == run_id)
        .map(|runtime| runtime.home.to_string_lossy().into_owned())
        .or_else(|| lock(&RUN_HOMES).get(run_id).cloned())
}

/// The homes of runs whose runtime is not one of [`RUNTIMES`] (the code
/// CLI's), filed by the process that starts them.
static RUN_HOMES: std::sync::LazyLock<Mutex<HashMap<String, String>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Files the home of a run the code CLI starts, before its runtime runs.
pub(crate) fn file_run_home(run_id: &str, home: &Path) {
    lock(&RUN_HOMES).insert(run_id.to_string(), home.to_string_lossy().into_owned());
}

/// Whether the chat's record still names this run and folder, read now.
fn still_its_run(data_dir: &Path, session_id: &str, run_id: &str, folder: &Path) -> bool {
    matches!(
        crate::code_review::record_in(data_dir, session_id),
        crate::code_review::CodeRecord::Timeline { run_id: now, folder: there }
            if now == run_id && there == folder
    )
}

/// Registers a runtime just started, unless its chat's Code mode is
/// stopping or its record moved on meanwhile (third pass, M4): then the
/// runtime comes back to be stopped, never registered.
fn register(session_id: &str, runtime: CodeRuntime, wanted: bool) -> Result<(), Box<CodeRuntime>> {
    let mut map = lock(&RUNTIMES);
    if !wanted || is_stopping(session_id) {
        return Err(Box::new(runtime));
    }
    map.insert(session_id.to_string(), runtime);
    Ok(())
}

/// The home of a Code mode run, when its id is one the app makes
/// (`run_` and hexadecimal digits): never a path a record could name.
pub(crate) fn home_path(data_dir: &Path, run_id: &str) -> Option<PathBuf> {
    let valid = run_id.len() <= 64
        && run_id
            .strip_prefix("run_")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit()));
    valid.then(|| data_dir.join(format!("{HOME_PREFIX}{run_id}")))
}

/// Removes a home, never through a link in its place.
fn remove_home(home: &Path) {
    match std::fs::symlink_metadata(home) {
        Ok(meta) if meta.is_dir() => {
            if let Err(error) = std::fs::remove_dir_all(home) {
                tracing::warn!(%error, "a Code mode run's home was not removed");
            }
        }
        Ok(_) => {
            let _ = std::fs::remove_file(home);
        }
        Err(_) => {}
    }
}

/// How a chat's conversation is read while it lives in its run's home (the
/// webview reads it there: `home_split::api_json`).
pub(crate) enum CodeRoute {
    /// Through its runtime, which runs.
    Live(HermesBridgeConnection),
    /// Through a one-off reader of its home, under that home's reader.
    Home { home: PathBuf, reader: PathBuf },
}

/// Where a chat's conversation is while Code mode runs it: `None` when it
/// is in the sandboxed home (no Code mode, or not taken in yet).
pub(crate) fn route_for(data_dir: &Path, session_id: &str) -> Option<CodeRoute> {
    // A fork is read where its source is: the run's home holds both.
    let source = crate::code_review::branch::root_of(data_dir, session_id);
    let session_id = source.as_str();
    if let Some(runtime) = lock(&RUNTIMES).get_mut(session_id) {
        if matches!(runtime.child.try_wait(), Ok(None)) {
            return Some(CodeRoute::Live(runtime.connection.clone()));
        }
    }
    let crate::code_review::CodeRecord::Timeline { run_id, .. } =
        crate::code_review::record_in(data_dir, session_id)
    else {
        return None;
    };
    let home = home_path(data_dir, &run_id)?;
    let reader = data_dir.join(reader_file(session_id));
    (home.join(IMPORTED_MARK).is_file() && reader.is_file())
        .then_some(CodeRoute::Home { home, reader })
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

/// The profile file a one-off reader of a session's home runs under.
fn reader_file(session_id: &str) -> String {
    format!("hermes-sandbox-code-reader-{}.sb", short(session_id))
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
/// of it back; it is replaced, never followed (`write_owned`). Second
/// pass: it is the run's own home's, never another chat's (audit D11).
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

/// Every loopback port a Code mode runtime may reach: its own completion
/// proxy, its own dashboard, its run's proxy, the code service and the
/// notes' relay. The same list opens the jail's loopback and closes
/// everything else at the profile's end. Never the app's shared provider
/// proxy (audit D3).
pub(crate) fn loopback_ports(completion: u16, own: u16, egress: u16, others: &[u16]) -> Vec<u16> {
    let mut ports = vec![completion, own, egress];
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
    let hint = super::sandbox_profile::with_workdir_hint(
        super::environment_hint_for_spawn(false, true, Some(folder)),
        jail_tmp_for_env
            .and_then(super::sandbox_profile::run_workdir_for)
            .as_deref(),
    );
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
    // in a folder not trusted. Its home is its own: its trust is its own.
    let spawned =
        crate::code::trust::runtime::prepare_with(cmd, hermes_home, Some(folder), Some(status));
    crate::code::trust::runtime::remember(hermes_home, spawned);
    super::sandbox_profile::own_session(cmd);
    cmd.env(super::jail_reaper::JAIL_MARK_ENV, mark);
    super::sandbox_profile::apply_jail_env(cmd, jail_tmp_for_env);
    super::headless::close_the_environment_from(cmd, person);
}

/// The `config.yaml` of a Code mode run's own home: the app's runtime
/// config over its own completion proxy, with no server of the app but the
/// code tools, the checks and the notes' read tools through the relay;
/// shaped by its folder's trust alone, its own home named on its requests.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_config(
    hermes_home: &Path,
    model: &str,
    completion_port: u16,
    completion_token: &str,
    supports_vision: Option<bool>,
    servers: &str,
    trusted: bool,
    memory_off: bool,
    supervised: bool,
) -> String {
    let base_url = format!("http://127.0.0.1:{completion_port}/v1");
    let config = super::render_hermes_config(
        model,
        &base_url,
        completion_token,
        &super::CRON_SANDBOXED_TOOLSETS.join(", "),
        &[],
        supports_vision,
        None,
        None,
        None,
        None,
    );
    // Lot C6.2, pass 2: only a supervised run's runtime waits long enough
    // for a locked phone; every other keeps the runtime's own wait.
    let config = if supervised {
        config.replacen(
            crate::code::approvals::HERMES_APPROVALS,
            crate::code::approvals::HERMES_APPROVALS_SUPERVISED,
            1,
        )
    } else {
        config
    };
    let config = crate::code::structure::mcp::with_server(&config, servers);
    let config = super::provider_proxy::with_home_header(&config, hermes_home);
    crate::code::trust::runtime::shaped(&config, hermes_home, trusted)
        + &super::guard::config_block(memory_off)
}

/// Whether a run started now may be answered from a phone: this desk has
/// accepted an approval key and the account synchronises (lot C6.2).
async fn supervisable(app: &AppHandle) -> bool {
    match crate::commands::repositories(app).await {
        Ok(repos) => crate::code::approvals::desk::supervisable(&repos.pool).await,
        Err(_) => false,
    }
}

/// A started runtime is kept only when it answers and its code plugin
/// presented itself (L248). The dashboard answers once its plugins are
/// discovered, and Hermes logs a plugin that fails to load and goes on: a
/// runtime without ours would run every tool unruled and unrecorded, so one
/// that does not answer, or answers unruled, is ended before the chat can
/// use it, and the person is told why.
#[cfg(target_os = "macos")]
async fn ready_and_ruled(
    session_id: &str,
    connection: &HermesBridgeConnection,
    spawn: &str,
    limit: std::time::Duration,
) -> Result<(), AppError> {
    let refusal = match super::wait_for_hermes(&connection.base_url, &connection.token).await {
        Err(error) => error,
        Ok(()) => match crate::code::service::require_armed(spawn, limit).await {
            Ok(()) => return Ok(()),
            Err(reason) => AppError::new("code_runtime_failed", reason),
        },
    };
    let removed = lock(&RUNTIMES).remove(session_id);
    if let Some(runtime) = removed {
        let _ = tokio::task::spawn_blocking(move || end(runtime)).await;
    }
    Err(refusal)
}

/// Writes what the home needs, takes the conversation in, opens the run's
/// proxies, writes the profile, spawns and waits for the runtime.
#[cfg(target_os = "macos")]
async fn start(
    app: &AppHandle,
    bridge: &HermesBridge,
    session: SessionId<'_>,
    run: RunId<'_>,
    folder: &Path,
) -> Result<HermesBridgeConnection, AppError> {
    let (session_id, run_id) = (session.0, run.0);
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
    let home = home_path(&data_dir, run_id)
        .ok_or_else(|| failed("the run's id is not one the app makes".into()))?;
    // The code wiki answers this runtime's agent: installed before its
    // tools server claims its token, which offers `code_wiki_ask` only
    // where the wiki is (lot C8.3, second pass, B7).
    crate::code::wiki::install_app(&data_dir);
    sweep_homes(app, &data_dir, Some(&home)).await;
    let sandboxed = super::home_split::home_for_mode(app, false)?;
    let command = super::resolve_hermes_command(app, &sandboxed)
        .await?
        .command;
    let python = PathBuf::from(super::hermes_python_command(&command));
    super::sandbox_profile::create_private_dir(&home).map_err(|e| failed(e.to_string()))?;
    super::home_prep::prepare(&home)?;
    super::admin_once::sync_bundled_skills(&command, &home).await;
    // Its scripts, in a folder of its home the jail cannot write.
    let scripts = home.join(SCRIPTS_DIR);
    std::fs::create_dir_all(&scripts).map_err(|e| failed(e.to_string()))?;
    let code_mcp = crate::code::structure::mcp::write_script(&scripts)
        .map(|script| crate::code::structure::mcp::entry(&python.to_string_lossy(), &script))
        .map_err(|e| failed(e.to_string()))?;
    let checks = crate::code::checks::mcp::install(&scripts)
        .map(|script| crate::code::checks::mcp::entry(&python.to_string_lossy(), &script))
        .map_err(|e| failed(e.to_string()))?;
    // The notes' read tools, through a relay token of its own.
    let database = crate::app_paths::AppPaths::from_data_dir(data_dir.clone())
        .map_err(|e| failed(e.to_string()))?
        .database_path;
    let memory_enabled = crate::memory::settings().enabled;
    // A chat born of a meeting reads its spec alone (lot C8.4, second pass,
    // M1): no notes' server, no user memory. Read from the row, before any
    // server is opened; a row that cannot be read counts as one.
    let pool = crate::commands::repositories(app).await?.pool.clone();
    let meeting = crate::code::meeting::chat_reads_its_spec_only(&pool, session_id).await;
    if meeting {
        crate::code::auto::from_meeting(run_id);
        crate::code::auto::meeting_spec(
            run_id,
            crate::code::meeting::spec_prints_for_session(&pool, session_id).await,
        );
    }
    let reads_the_person = reads_the_person(meeting);
    // Its own listener (third pass, M2): what another jail sends to its
    // own never reaches this one; closed when the runtime ends, or when
    // this start fails (dropped).
    let own_relay = if reads_the_person {
        Some(
            super::context_relay::read_only_for(
                &data_dir,
                &database,
                &scripts,
                &python,
                memory_enabled,
            )
            .map_err(|e| failed(e.to_string()))?,
        )
    } else {
        None
    };
    let relayed = own_relay.as_ref().map(|own| {
        super::builtin_mcp::render_relayed_context_entry(
            &super::builtin_mcp::JuneContextMcpConfig {
                command: python.to_string_lossy().into_owned(),
                script_path: own.entry.script.clone(),
                database_path: PathBuf::new(),
                memory_enabled,
                coordinates_path: PathBuf::new(),
                relay: Some(own.entry.clone()),
            },
            &own.entry,
        )
    });
    // Its own completion proxy (audit D3): the listing and completions only.
    let generation = crate::providers::generation_model();
    let windows = catalog_windows(&generation).await;
    let window = windows
        .iter()
        .find(|(id, _)| *id == generation)
        .and_then(|(_, window)| *window);
    // Each completion recorded, so the run can be shared as a bundle (lot
    // C8.8, ADR-0143); the webview's end of a turn opens the next one.
    let recorder = Arc::new(crate::code::bundle::record::Recorder::new(
        &data_dir, run_id, folder,
    ));
    crate::code::bundle::record::register(run_id, &recorder);
    let completion = super::headless::start_provider_proxy_for_app(
        app.clone(),
        generation.clone(),
        window,
        super::provider_proxy::RunScope {
            home: home.to_string_lossy().into_owned(),
            sessions: vec![session_id.to_string()],
        },
        recorder,
    )
    .await?;
    let status = crate::code::trust::status_with(
        folder,
        crate::code::trust::runtime::app_store(app).as_deref(),
    );
    let trusted = status.state == crate::code::trust::State::Trusted;
    // What a bundle of this run says of its environment (lot C8.8): a
    // person answers its questions in the app.
    crate::code::bundle::environment::save_facts(
        &data_dir,
        run_id,
        &crate::code::bundle::environment::RunFacts {
            approvals: "person".into(),
            trusted,
            rules: crate::code::bundle::environment::rules_print_at(
                crate::code::rules::person_path().as_deref(),
            ),
            sandbox: if super::headless::sandbox_available() {
                "seatbelt"
            } else {
                "none"
            }
            .into(),
            context_length: window,
        },
    );
    let config = render_config(
        &home,
        &generation,
        completion.port,
        &completion.token,
        crate::providers::generation_model_supports_vision().await,
        &offered_servers(&code_mcp, &checks, relayed.as_deref()),
        trusted,
        crate::protected_mode::restrictions().memory_off,
        supervisable(app).await,
    );
    super::home_prep::write_owned(&home.join("config.yaml"), &config)
        .map_err(|e| failed(e.to_string()))?;
    super::guard::install(app, &home).await?;
    let user_memory = if reads_the_person {
        crate::personalization::soul_section_for_app(app).await
    } else {
        None
    };
    super::sync_june_soul(
        &home,
        true,
        super::agent_cli_access_enabled(app),
        user_memory.as_deref(),
    )?;
    // The runtime's three hosts (ADR-0127 addendum), closed for this home.
    super::headless::write_update_check(&data_dir, &home);
    let base_url = format!("http://127.0.0.1:{}/v1", completion.port);
    if let Err(error) = write_context_cache(&home, &base_url, &windows) {
        tracing::warn!(%error, "the runtime's window cache was not written");
    }
    if let Err(error) = freshen_model_metadata(&home, &windows) {
        tracing::warn!(%error, "the runtime's catalog cache was not written");
    }
    // Its reader, then the conversation taken in (once per home).
    let reader = super::sandbox_profile::prepare_code_reader(app, &home, &reader_file(session_id))
        .ok_or_else(|| {
            AppError::new(
                "hermes_bridge_sandbox_required",
                "The macOS write jail could not be set up for this Code mode chat, so its runtime was not started.",
            )
        })?;
    if !home.join(IMPORTED_MARK).is_file() {
        let homes = Homes {
            sandboxed: &sandboxed,
            home: &home,
            reader: &reader,
        };
        take_in(app, &data_dir, &homes, &python, run, session).await?;
    }
    // The conversation's secret mark, in this home too, before its first
    // request (third pass, M3): its side requests (a compression on
    // resuming a long conversation) are held as its turns are.
    if let Some(handoff) = code_handoff::load(&data_dir, run_id) {
        code_handoff::carry_marks(handoff.given.keys().map(String::as_str), &home);
    }
    // The run's proxy, its ledger the app's database.
    let egress = crate::code::egress_proxy::RunProxy::open(crate::code::egress_proxy::RunEgress {
        run_id: run_id.to_string(),
        ledger: Some(Arc::new(crate::code::egress_proxy::PoolLedger(pool))),
        ..Default::default()
    })
    .map_err(|refused| failed(refused.0))?;
    let port = super::pick_port()?;
    let token = super::random_token();
    let mut others = super::sandbox_profile::code_service_ports();
    if let Some(own) = &own_relay {
        others.push(own.entry.port);
    }
    let ports = loopback_ports(completion.port, port, egress.port(), &others);
    let (profile_name, jail_tmp_name) = names(session_id);
    // A run in Auto: the project's checks locked by its jail, after its
    // network (lot C8.1, ADR-0141).
    let locked =
        crate::code::surface::modes::mode_of(run_id) == crate::code::surface::modes::Mode::Auto;
    let mut network = crate::code::egress_proxy::profile::network_section(&ports);
    if locked {
        // What the lock finds is the run's (its hard links, which keep Auto
        // off; the lent dependency folders' print and the files the
        // person's repository tracks, the clean verdict's base: pass 3).
        crate::code::auto::lock::open_run_in(run_id, folder, Some(&data_dir));
        network.push_str(&crate::code::auto::lock::outside_section(folder));
    }
    let Some(profile) = super::sandbox_profile::prepare_code(
        app,
        &home,
        super::agent_cli_access_enabled(app),
        folder,
        &ports,
        &[port],
        &profile_name,
        &jail_tmp_name,
        &network,
    ) else {
        // Fails closed: a Code mode runtime is jailed, or does not run.
        return Err(AppError::new(
            "hermes_bridge_sandbox_required",
            "The macOS write jail could not be set up for this Code mode chat, so its runtime was not started.",
        ));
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
    match open_log(&home) {
        Some((out, err)) => {
            cmd.stdout(out).stderr(err);
        }
        None => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    prepare_command(
        &mut cmd,
        &home,
        folder,
        &token,
        &egress.env(),
        &status,
        &mark,
        super::sandbox_profile::jail_tmp_named_for_env(&jail_tmp_name).as_deref(),
        std::env::vars_os(),
    );
    // A Code mode chat's runtime with no coordinates cannot be followed:
    // its plugin would run no rule and record no step. It does not start,
    // and the person is told why (L248).
    if let Some(reason) = crate::code::service::refusal_unarmed(&cmd) {
        return Err(failed(reason));
    }
    let spawn_name = crate::code::service::spawn_named(&cmd).unwrap_or_default();
    // The run's next step is claimed by this runtime's plugin.
    crate::code::service::forget_run_spawn(run_id);
    let started = std::time::Instant::now();
    let start_guard = bridge.start_lock.lock().await;
    let (child, run) =
        super::jail_reaper::spawn_in_run(Some(&mark), || crate::code::service::spawn(&mut cmd))
            .map_err(|error| {
                failed(format!(
                    "Could not start this Code mode chat's runtime. {error}"
                ))
            })?;
    drop(start_guard);
    if let Some(run) = run {
        run.led_by(child.id());
    }
    // Its sandbox mark, from the command that was spawned (lot C6.4).
    let launched: Vec<std::ffi::OsString> = cmd.get_args().map(ToOwned::to_owned).collect();
    record_mark(
        &Live { app, bridge },
        RunId(run_id),
        launch_mark(cmd.get_program(), &launched, true),
    )
    .await;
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
        hermes_home: home.to_string_lossy().into_owned(),
        cwd: Some(folder.to_string_lossy().into_owned()),
        working_dir: Some(folder.to_string_lossy().into_owned()),
        provider_proxy_port: completion.port,
        pid,
        sandboxed: true,
        full_mode: false,
    };
    let runtime = CodeRuntime {
        run_id: run_id.to_string(),
        folder: folder.to_path_buf(),
        home: home.clone(),
        child,
        connection: connection.clone(),
        egress: Some(egress),
        _completion: completion,
        relay: own_relay,
        mark: mark.clone(),
        locked,
    };
    crate::code::auto::lock::mark_locked(run_id, locked);
    // Read again just before it is registered (third pass, M4): a stop
    // that came while it started finds it stopped, never left running.
    let wanted = still_its_run(&data_dir, session_id, run_id, folder);
    if let Err(runtime) = register(session_id, runtime, wanted) {
        let _ = tokio::task::spawn_blocking(move || end(*runtime)).await;
        return Err(refusal(REFUSED_STOPPING));
    }
    ready_and_ruled(
        session_id,
        &connection,
        &spawn_name,
        crate::code::service::ARMED_WAIT,
    )
    .await?;
    tracing::info!(
        ms = started.elapsed().as_millis() as u64,
        "a Code mode runtime of its own is ready"
    );
    Ok(connection)
}

/// The admin script on a home, each home under its own reader: the
/// sandboxed home's, and the run's (`readers`), never without one.
#[cfg(target_os = "macos")]
fn admin_with(
    python: &Path,
    readers: &[(PathBuf, PathBuf)],
    home: &Path,
    request: serde_json::Value,
) -> Result<(u16, serde_json::Value), AppError> {
    let reader = reader_for(readers, home).ok_or_else(|| {
        AppError::new(
            "code_runtime_conversation_failed",
            "This chat's conversation could not be moved for Code mode.",
        )
    })?;
    let answer = super::admin_once::run_blocking_in(
        &python.to_string_lossy(),
        home,
        &request,
        Some(reader),
    )?;
    let status = answer.status();
    Ok((status, answer.into_body()))
}

/// The sandboxed home's reader, written fresh.
#[cfg(target_os = "macos")]
fn sandboxed_reader(app: &AppHandle, sandboxed: &Path) -> Result<PathBuf, AppError> {
    super::sandbox_profile::prepare_reader(app, sandboxed);
    super::home_split::reader_jail(sandboxed, true)?.ok_or_else(|| {
        AppError::new(
            "hermes_sandboxed_reader_unavailable",
            "The sandboxed conversations cannot be read until the assistant starts once.",
        )
    })
}

/// Both homes' readers for a hand over or a give back: the only place the
/// app asks for the sandboxed home's reader.
#[cfg(target_os = "macos")]
fn readers_on(app: &AppHandle, homes: &Homes<'_>) -> Result<Vec<(PathBuf, PathBuf)>, AppError> {
    homes.readers(|sandboxed| sandboxed_reader(app, sandboxed))
}

/// The conversation, out of the sandboxed home and into the run's home,
/// by the runtime's own export and import, each under its home's reader;
/// what was given recorded outside every jail (third pass, H1), then the
/// app's mark that it is there.
#[cfg(target_os = "macos")]
async fn take_in(
    app: &AppHandle,
    data_dir: &Path,
    homes: &Homes<'_>,
    python: &Path,
    run: RunId<'_>,
    session: SessionId<'_>,
) -> Result<(), AppError> {
    take_in_via(&Seam::of(app), data_dir, homes, python, run, session).await
}

/// The runtime's admin script on a home, as the hand over calls it.
type Admin = Arc<
    dyn Fn(&Path, serde_json::Value) -> Result<(u16, serde_json::Value), AppError> + Send + Sync,
>;

/// The hand over of a conversation into a run's home, with the admin script
/// given (the app's own reads each home under its reader; a test's answers
/// from memory): the chat and the forks the app recorded for the run go in
/// together, what was given is recorded outside every jail, then the app's
/// mark that it is there.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn take_in_core(
    admin: Admin,
    data_dir: &Path,
    homes: &Homes<'_>,
    run: RunId<'_>,
    session: SessionId<'_>,
) -> Result<(), AppError> {
    let (run_id, session_id, home) = (run.0, session.0, homes.home);
    let (sandboxed_home, run_home, session) = (
        homes.sandboxed.to_path_buf(),
        home.to_path_buf(),
        session_id.to_string(),
    );
    // The forks of this run go in with it (ADR-0153 addendum).
    let forks = crate::code_review::branch::of_run(data_dir, session_id, run_id);
    let handoff = tokio::task::spawn_blocking(move || {
        code_handoff::take_in_with_branches(
            &|home, request| admin(home, request),
            &sandboxed_home,
            &run_home,
            &session,
            &forks,
        )
    })
    .await
    .map_err(|error| AppError::new("code_runtime_failed", error.to_string()))??;
    code_handoff::save(data_dir, run_id, &handoff)
        .map_err(|error| AppError::new("code_runtime_failed", error.to_string()))?;
    super::home_prep::write_owned(&home.join(IMPORTED_MARK), session_id)
        .map_err(|error| AppError::new("code_runtime_failed", error.to_string()))
}

/// The conversation, out of the run's home and back into the sandboxed
/// home, admitted against the record of its take in
/// (`code_handoff::give_back_with`). `Ok(None)` when nothing was taken in.
#[cfg(target_os = "macos")]
async fn give_back(
    app: &AppHandle,
    data_dir: &Path,
    home: &Path,
    run: RunId<'_>,
    session: SessionId<'_>,
) -> Result<Option<code_handoff::Returned>, AppError> {
    let session_id = session.0;
    let prepare = || async {
        let sandboxed = super::home_split::home_for_mode(app, false)?;
        let command = super::resolve_hermes_command(app, &sandboxed)
            .await?
            .command;
        let python = PathBuf::from(super::hermes_python_command(&command));
        let reader =
            super::sandbox_profile::prepare_code_reader(app, home, &reader_file(session_id))
                .ok_or_else(|| {
                    AppError::new(
                        "hermes_bridge_sandbox_required",
                        "The macOS write jail could not be set up for this Code mode chat.",
                    )
                })?;
        Ok(GiveBackParts {
            sandboxed,
            python,
            reader,
        })
    };
    give_back_via(&Seam::of(app), prepare, data_dir, home, run, session).await
}

/// The give back of a run's conversation, with the admin script given (see
/// [`take_in_core`]): the chat and the forks the app recorded for the run
/// come back together.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn give_back_core(
    admin: Admin,
    data_dir: &Path,
    homes: &Homes<'_>,
    run: RunId<'_>,
    session: SessionId<'_>,
) -> Result<code_handoff::Returned, AppError> {
    let (run_id, session_id) = (run.0, session.0);
    let (sandboxed, home) = (homes.sandboxed, homes.home);
    // No record of what was given (a home from before this pass, a record
    // lost): nothing is taken back, the run's conversation is archived.
    let handoff = code_handoff::load(data_dir, run_id)
        .filter(|handoff| handoff.session_id == session_id)
        .unwrap_or_else(|| code_handoff::Handoff {
            session_id: session_id.to_string(),
            given: Default::default(),
            revision: String::new(),
        });
    let (sandboxed_home, run_home, kept_handoff) =
        (sandboxed.to_path_buf(), home.to_path_buf(), handoff.clone());
    let forks = crate::code_review::branch::of_run(data_dir, session_id, run_id);
    let returned = tokio::task::spawn_blocking(move || {
        code_handoff::give_back_with_branches(
            &|home, request| admin(home, request),
            &sandboxed_home,
            &run_home,
            &kept_handoff,
            &forks,
        )
    })
    .await
    .map_err(|error| AppError::new("code_runtime_failed", error.to_string()))??;
    // The secret mark follows the conversation back (M3).
    let mut sessions: Vec<String> = handoff.given.keys().cloned().collect();
    if let code_handoff::Returned::Imported { ids } = &returned {
        sessions.extend(ids.iter().cloned());
    }
    code_handoff::carry_marks(sessions.iter().map(String::as_str), sandboxed);
    let _ = std::fs::remove_file(data_dir.join(reader_file(session_id)));
    Ok(returned)
}

/// Gives a run's conversation back and removes its home; what was not
/// taken back is archived and said (third pass, H1 and M4); a give back
/// that could not run keeps the home for the next sweep.
#[cfg(target_os = "macos")]
async fn hand_back(
    app: &AppHandle,
    data_dir: &Path,
    home: &Path,
    run: RunId<'_>,
    session: SessionId<'_>,
) {
    let outcome = give_back(app, data_dir, home, run, session).await;
    settle_hand_back(data_dir, home, run, outcome);
}

/// What follows a give back: a conversation taken back (or archived) lets
/// the home go, and the forks recorded for the run go with it; one that
/// could not be given back or archived keeps the home and their records for
/// the next sweep. Both the stop (`finish`) and the sweep come here.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn settle_hand_back(
    data_dir: &Path,
    home: &Path,
    run: RunId<'_>,
    outcome: Result<Option<code_handoff::Returned>, AppError>,
) {
    let run_id = run.0;
    match outcome {
        Ok(None) | Ok(Some(code_handoff::Returned::Imported { .. })) => {}
        Ok(Some(code_handoff::Returned::Kept { reason, export })) => {
            match code_handoff::archive(data_dir, run_id, &export) {
                Ok(_) => tracing::warn!(
                    reason = %reason,
                    "a Code mode run's conversation was not taken back; it is archived"
                ),
                Err(error) => {
                    tracing::warn!(%error, reason = %reason, "a Code mode run's conversation was not taken back, nor archived; its home is kept");
                    return;
                }
            }
        }
        Err(error) if error.code == super::admin_once::TOO_LARGE_CODE => {
            // Past the bound it is never taken back, however often it is
            // tried: the home (and what the run wrote) is kept, not lost.
            tracing::warn!(
                limit_bytes = super::admin_once::MAX_ANSWER_BYTES,
                "a Code mode conversation is too large to give back; its home is kept"
            );
            return;
        }
        Err(error) => {
            tracing::warn!(
                code = %error.code,
                "a Code mode conversation could not be given back; its home is kept"
            );
            return;
        }
    }
    code_handoff::forget(data_dir, run_id);
    remove_home(home);
    forget_forks_of_gone_home(data_dir, home, run_id);
}

/// Code mode ended and its home is gone: the forks recorded for the run are
/// ordinary chats now. A home that is still there keeps their records.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn forget_forks_of_gone_home(data_dir: &Path, home: &Path, run_id: &str) {
    if !home.exists() {
        crate::code_review::branch::forget_run(data_dir, run_id);
    }
}

/// What the sweep does with a home no runtime uses (third pass, B2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sweep {
    /// The home of the run a start is making: left to it.
    Leave,
    /// Its conversation given back (as `hand_back` says), then removed:
    /// whatever its run's status, a running run's included (the app was
    /// killed, or its runtime died); its next start takes it in again.
    HandBack,
}

/// The sweep's rule for one home.
pub(crate) fn sweep_rule(in_use: bool, starting: bool) -> Sweep {
    if in_use || starting {
        Sweep::Leave
    } else {
        Sweep::HandBack
    }
}

/// The homes of Code mode runs on disk (audit, second and third passes: no
/// leak of disk space, no conversation left behind). A home that no
/// runtime uses, and that is not the one `starting` makes, has its
/// conversation given back and is removed, whatever its run's status; one
/// whose give back could not run is kept. Past [`MAX_KEPT_HOMES`], the
/// caches of the oldest kept homes are emptied. The caller holds
/// [`STARTS`].
#[cfg(target_os = "macos")]
async fn sweep_homes(app: &AppHandle, data_dir: &Path, starting: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(data_dir) else {
        return;
    };
    let in_use: HashSet<PathBuf> = lock(&RUNTIMES)
        .values()
        .map(|runtime| runtime.home.clone())
        .collect();
    let homes: Vec<(PathBuf, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let run_id = name.strip_prefix(HOME_PREFIX)?.to_string();
            let meta = entry.path().symlink_metadata().ok()?;
            meta.is_dir().then(|| (entry.path(), run_id))
        })
        .collect();
    let Ok(repositories) = crate::commands::repositories(app).await else {
        return;
    };
    let pool = repositories.pool.clone();
    for (path, run_id) in homes {
        let rule = sweep_rule(in_use.contains(&path), starting == Some(path.as_path()));
        if rule == Sweep::Leave {
            continue;
        }
        let run = crate::code::runs::get(&pool, &run_id).await.ok().flatten();
        match run.and_then(|run| run.session_id) {
            Some(session) => {
                hand_back(app, data_dir, &path, RunId(&run_id), SessionId(&session)).await;
            }
            // No run to name its conversation: nothing was taken in, or it
            // cannot be told whose; kept when it holds one.
            None if !path.join(IMPORTED_MARK).is_file() => {
                remove_home(&path);
                forget_forks_of_gone_home(data_dir, &path, &run_id);
            }
            None => tracing::warn!("a Code mode run's home is kept: its run is unknown"),
        }
    }
    // What is left: the oldest homes' caches emptied past the bound.
    let mut kept: Vec<(PathBuf, std::time::SystemTime)> = std::fs::read_dir(data_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(HOME_PREFIX))
        .filter(|entry| !in_use.contains(&entry.path()))
        .filter_map(|entry| {
            let meta = entry.path().symlink_metadata().ok()?;
            meta.is_dir().then(|| {
                (
                    entry.path(),
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                )
            })
        })
        .collect();
    kept.sort_by_key(|(_, modified)| *modified);
    let excess = kept.len().saturating_sub(MAX_KEPT_HOMES);
    for (path, _) in kept.into_iter().take(excess) {
        remove_home(&path.join("cache"));
    }
}

/// The sweep at launch and resume (`background::sweep`, third pass, B2):
/// the homes left by an app that was killed, their conversations given
/// back first. Under the start lock, like every move of a conversation.
pub(crate) async fn sweep_left_homes(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let _start = STARTS.lock().await;
        if let Ok(data_dir) = crate::app_paths::app_data_dir(app) {
            sweep_homes(app, &data_dir, None).await;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// The runtime's own log, in its home.
fn open_log(hermes_home: &Path) -> Option<(std::fs::File, std::fs::File)> {
    let dir = super::home_prep::app_log_dir(hermes_home);
    std::fs::create_dir_all(&dir).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join("dashboard.log"))
        .ok()?;
    let clone = file.try_clone().ok()?;
    Some((file, clone))
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "code_runtime_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "code_runtime_meeting_tests.rs"]
mod meeting_tests;

#[cfg(all(test, unix))]
#[path = "code_runtime_branch_tests.rs"]
mod branch_tests;

#[cfg(all(test, unix))]
#[path = "code_runtime_wiring_tests.rs"]
mod wiring_tests;
