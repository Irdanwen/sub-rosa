//! The sessions that received a secret file's content (lot C3.5, third
//! and fourth passes, ADR-0126 addenda of 2026-11-09 and 2026-11-10), kept
//! in the app's data folder, outside the jail, and read by the provider
//! proxy itself at every model request.
//!
//! - **Marked.** A session is marked when a call that may have sent a
//!   secret's content ran (`/rules/secret-read`, an approved read served),
//!   and, by the proxy, when one of its requests names a marked session as
//!   where it came from (its lineage: a compression's rotation, a delegated
//!   child's parent) or as what it received (a past session a search
//!   returned, a delegated child's result), or carries content a secret
//!   read left ([`MARK`]).
//! - **Refused, not filtered.** Every model request goes through the app's
//!   provider proxy. The runtime's plugin names the session on every
//!   request ([`HEADER`], [`RECEIVED_HEADER`]), and the runtime's own
//!   configuration names its home on every request, its side requests
//!   (a compression, a summary) among them ([`HOME_HEADER`]). A request of a
//!   marked session, one that carries the mark, and one that names no
//!   session from a home where a marked session lives, goes only to a model
//!   that runs in a TEE; any other is refused there ([`refusal`]). A file
//!   of marks that cannot be read refuses every request but a TEE's.
//! - **Memory.** The extraction of user memory from a marked session runs
//!   only on a model in a TEE, else it is skipped (`memory::extract`); the
//!   runtime's own memory is not written from one (the plugin).
//! - **Served reads.** A `read_file` of a secret the person approved for a
//!   model in a TEE is read by the app ([`serve`]), never by the jail, whose
//!   kernel refuses it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// What a tool result that carried a secret's content ends with: any request
/// holding it goes only to a model in a TEE.
pub const MARK: &str = "[subrosa:secret-content]";

/// The header the plugin names each request's session with, then the
/// sessions it came from.
pub const HEADER: &str = "x-subrosa-secret-session";

/// The header the plugin names the sessions a session received content
/// from with (a search of past sessions, a delegated child).
pub const RECEIVED_HEADER: &str = "x-subrosa-secret-received";

/// The header the runtime's configuration names its home with, on every
/// request it sends, its side requests among them.
pub const HOME_HEADER: &str = "x-subrosa-home";

/// The file, beside the person's code rules.
pub const FILE_NAME: &str = "code-secret-sessions.json";

/// A home not known: a mark made where the home was not said counts for
/// every home.
const ANY_HOME: &str = "?";

/// The most sessions kept (the oldest go first).
const MAX_SESSIONS: usize = 4096;

/// The longest content a served read returns.
pub const MAX_SERVED_BYTES: usize = 256 * 1024;

/// How long an approved read waits to be served.
const SERVE_WINDOW: Duration = Duration::from_secs(600);

#[derive(Default, Serialize, Deserialize)]
struct File {
    /// Session id, and when it was marked (RFC 3339).
    #[serde(default)]
    sessions: BTreeMap<String, String>,
    /// The home each marked session lives in (lot C3.5, fifth pass, D3); a
    /// session with none, or with [`ANY_HOME`], counts for every home.
    #[serde(default)]
    session_homes: BTreeMap<String, String>,
    // The fourth pass's `homes` is no longer read: a session without a home
    // here counts for every home.
}

impl File {
    fn holds(&self, sessions: &[&str]) -> bool {
        sessions.iter().any(|s| self.sessions.contains_key(*s))
    }

    /// Whether a marked session lives in `home` (any, when not said). A
    /// forgotten session, or a deleted one, no longer counts.
    fn home_marked(&self, home: Option<&str>) -> bool {
        self.sessions.keys().any(|session| {
            match (self.session_homes.get(session).map(String::as_str), home) {
                (None | Some(ANY_HOME), _) | (_, None) => true,
                (Some(lives), Some(home)) => lives == home,
            }
        })
    }

    fn forget(&mut self, sessions: &[&str]) -> bool {
        let mut changed = false;
        for session in sessions {
            changed |= self.sessions.remove(*session).is_some();
            self.session_homes.remove(*session);
        }
        changed
    }
}

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The tests that point the marks' folder somewhere hold it in turn.
#[cfg(test)]
pub(crate) static TEST_FOLDER: Mutex<()> = Mutex::new(());
static LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
thread_local! {
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// A test's own marks' folder, a fresh temporary one, as this test's thread
/// alone sees it until the guard drops. A test that reads marks therefore
/// never depends on a previous test having set the process's folder,
/// whatever the order or the filter, and no other test (nor `use_home`,
/// which every test that builds a runtime's command calls, at any moment)
/// moves it under it.
///
/// Its limit: it is this THREAD's. A read made from another thread (a
/// `spawn_blocking`, a worker of a multi-threaded runtime, a thread the
/// test starts) does not see it and reads the process's folder. A test
/// that uses it reads the marks on its own thread (`block` runs a
/// current-thread runtime there); one that cannot, sets the process's
/// folder under `TEST_FOLDER` instead.
#[cfg(test)]
pub(crate) struct TestFolder {
    _dir: tempfile::TempDir,
}

#[cfg(test)]
impl TestFolder {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        TEST_DIR.with(|own| *own.borrow_mut() = Some(dir.path().to_path_buf()));
        Self { _dir: dir }
    }
}

#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        TEST_DIR.with(|own| *own.borrow_mut() = None);
    }
}

/// The marks' folder: this test's own, if it set one, else the process's.
fn current_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(own) = TEST_DIR.with(|own| own.borrow().clone()) {
        return Some(own);
    }
    DIR.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The folder the marks live in: the app's data folder (as the person's
/// code rules, `rules::use_home`).
pub fn use_dir(dir: &Path) {
    *DIR.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(dir.to_path_buf());
}

/// Whether the folder of the marks is known in this process.
#[must_use]
pub fn dir_known() -> bool {
    current_dir().is_some()
}

/// A file of the marks' folder, when it is known.
pub(crate) fn file_in_folder(name: &str) -> Option<PathBuf> {
    current_dir().map(|dir| dir.join(name))
}

fn path() -> Option<PathBuf> {
    current_dir().map(|dir| dir.join(FILE_NAME))
}

/// The marks on disk: none when the file does not exist; an error when it
/// cannot be read or said (or no folder is known), which every caller
/// takes as "marked".
fn state() -> Result<File, ()> {
    state_at(path().as_deref())
}

fn state_at(path: Option<&Path>) -> Result<File, ()> {
    let path = path.ok_or(())?;
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| ()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(File::default()),
        Err(_) => Err(()),
    }
}

/// Marks `session`, in a home not said (every home holds it).
pub fn mark(session: &str) {
    mark_in(session, None);
}

/// Marks `session`, living in `home`. A mark that cannot be written is said
/// in the log; the session is still held in this process. A file that
/// cannot be read is never written over.
pub fn mark_in(session: &str, home: Option<&str>) {
    if session.is_empty() {
        return;
    }
    MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(session.to_string(), home.unwrap_or(ANY_HOME).to_string());
    let Some(path) = path() else { return };
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(mut file) = state() else {
        tracing::warn!("code rules: the secret sessions' file cannot be read; a mark is held in this process only");
        return;
    };
    let home = home.filter(|home| !home.is_empty()).unwrap_or(ANY_HOME);
    let lives = match file.session_homes.get(session).map(String::as_str) {
        Some(known) if known != home => ANY_HOME,
        _ => home,
    };
    if file.sessions.contains_key(session)
        && file.session_homes.get(session).map(String::as_str) == Some(lives)
    {
        return;
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    file.sessions.entry(session.to_string()).or_insert(now);
    file.session_homes
        .insert(session.to_string(), lives.to_string());
    while file.sessions.len() > MAX_SESSIONS {
        let oldest = file
            .sessions
            .iter()
            .min_by(|a, b| a.1.cmp(b.1))
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => {
                file.session_homes.remove(&id);
                file.sessions.remove(&id)
            }
            None => break,
        };
    }
    let written = serde_json::to_string_pretty(&file)
        .map_err(|error| error.to_string())
        .and_then(|body| {
            let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
            std::fs::write(&temp, body).map_err(|error| error.to_string())?;
            std::fs::rename(&temp, &path).map_err(|error| error.to_string())
        });
    if let Err(error) = written {
        tracing::warn!(%error, "code rules: a secret session's mark was not written");
    }
}

/// Forgets the marks of `sessions` (deleted, or forgotten by the person):
/// they no longer hold their home's requests that name no conversation.
/// The values the app served stay kept (`secret_values`).
pub fn forget(sessions: &[&str]) {
    {
        let mut memory = MEMORY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for session in sessions {
            memory.remove(*session);
        }
    }
    rewrite(|file| file.forget(sessions));
}

/// Forgets every mark (the person's action, in Settings).
pub fn forget_all() {
    MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    rewrite(|file| {
        let any = !file.sessions.is_empty();
        file.sessions.clear();
        file.session_homes.clear();
        any
    });
}

/// Whether a conversation is marked, or may be (marks that cannot be read).
#[must_use]
pub fn any_marked() -> bool {
    !MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty()
        || state().map_or(true, |file| !file.sessions.is_empty())
}

/// How many conversations are marked; `None` when the marks cannot be read.
#[must_use]
pub fn count() -> Option<usize> {
    state().ok().map(|file| file.sessions.len())
}

/// Rewrites the marks with `change` when it changed them; a file that
/// cannot be read is left as it is.
fn rewrite(change: impl FnOnce(&mut File) -> bool) {
    let Some(path) = path() else { return };
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(mut file) = state() else { return };
    if !change(&mut file) {
        return;
    }
    let written = serde_json::to_string_pretty(&file)
        .map_err(|error| error.to_string())
        .and_then(|body| {
            let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
            std::fs::write(&temp, body).map_err(|error| error.to_string())?;
            std::fs::rename(&temp, &path).map_err(|error| error.to_string())
        });
    if let Err(error) = written {
        tracing::warn!(%error, "code rules: the secret sessions' marks were not rewritten");
    }
}

/// The marks of this process (session, home), for a folder that could not
/// be written.
static MEMORY: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether any of `sessions` is marked. A file of marks that cannot be read
/// says yes.
#[must_use]
pub fn marked(sessions: &[&str]) -> bool {
    let sessions: Vec<&str> = sessions.iter().copied().filter(|s| !s.is_empty()).collect();
    if sessions.is_empty() {
        return false;
    }
    {
        let memory = MEMORY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if sessions.iter().any(|session| memory.contains_key(*session)) {
            return true;
        }
    }
    state().map_or(true, |file| file.holds(&sessions))
}

/// Whether a request body carries content a secret read left.
#[must_use]
pub fn carries_mark(body: &[u8]) -> bool {
    let mark = MARK.as_bytes();
    body.windows(mark.len()).any(|window| window == mark)
}

/// What a model request says of itself, from its headers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Named<'a> {
    /// The session, then the sessions it came from.
    pub session: Option<&'a str>,
    /// The sessions it received content from.
    pub received: Option<&'a str>,
    /// The runtime's home.
    pub home: Option<&'a str>,
}

fn ids(header: Option<&str>) -> Vec<&str> {
    header
        .map(|ids| {
            ids.split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .take(64)
                .collect()
        })
        .unwrap_or_default()
}

/// Why the proxy refuses a request, when it must, from the marks it reads
/// itself: the request's session (or one it came from, or one it received
/// content from) is marked, or it carries a secret's content, or it names
/// no session and a marked session lives in its home; and its model is not
/// confirmed in a TEE. A session that is to be held is marked first, so the
/// next request finds it however it is sent. `facts` tells the model's (the
/// catalog, asked only then).
pub async fn refusal<F, Fut>(body: &[u8], named: Named<'_>, facts: F) -> Option<String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = super::secrets::ModelFacts>,
{
    let memory = MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let values = super::secret_values::carried_in(body).map_err(|_| ());
    refusal_from(state(), &memory, values, body, named, facts).await
}

/// Why a Code mode run's own proxy refuses a request (lot C4.1b, fourth
/// pass, M-1). No identity is read from the request: its jail writes the
/// headers. The proxy serves one conversation, whose home and sessions the
/// app gave it: when one of those sessions is marked, it is marked in that
/// home too, and every request of the home is then held as one naming no
/// conversation is (a session named, absent, unknown or made up changes
/// nothing). A value the app served still holds any request that carries it.
pub async fn run_refusal<F, Fut>(
    body: &[u8],
    home: &str,
    sessions: &[String],
    facts: F,
) -> Option<String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = super::secrets::ModelFacts>,
{
    let own: Vec<&str> = sessions.iter().map(String::as_str).collect();
    if marked(&own) {
        for session in &own {
            mark_in(session, Some(home));
        }
    }
    refusal(
        body,
        Named {
            session: None,
            received: None,
            home: Some(home),
        },
        facts,
    )
    .await
}

async fn refusal_from<F, Fut>(
    marks: Result<File, ()>,
    memory: &HashMap<String, String>,
    values: Result<bool, ()>,
    body: &[u8],
    named: Named<'_>,
    facts: F,
) -> Option<String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = super::secrets::ModelFacts>,
{
    let sessions = ids(named.session);
    let received = ids(named.received);
    let home = named.home.map(str::trim).filter(|home| !home.is_empty());
    let read = {
        let in_memory = sessions
            .iter()
            .chain(&received)
            .any(|session| memory.contains_key(*session));
        let home_in_memory = memory.values().any(|marked| {
            home.is_none_or(|home| marked.as_str() == home) || marked.as_str() == ANY_HOME
        });
        marks.map(|file| (file, in_memory, home_in_memory))
    };
    // A value the app served, in whatever words and encoding (D1).
    let carries_value = values != Ok(false);
    let held = match &read {
        // Not read: every request is held, as marked.
        Err(()) => true,
        Ok((file, in_memory, home_in_memory)) => {
            let session_held = *in_memory
                || file.holds(&sessions)
                || file.holds(&received)
                || carries_mark(body)
                || carries_value;
            if session_held {
                if let Some(session) = sessions.first() {
                    mark_in(session, home);
                }
            }
            session_held || (sessions.is_empty() && (*home_in_memory || file.home_marked(home)))
        }
    };
    if !held {
        return None;
    }
    let model = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("model")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let facts = facts(model).await;
    if facts.tee == super::secrets::Tee::Confirmed {
        return None;
    }
    let models = if facts.tee_models.is_empty() {
        "a model the catalog lists as running in a TEE".to_string()
    } else {
        format!(
            "a model the catalog lists as running in a TEE, such as {}",
            facts.tee_models.join(", ")
        )
    };
    let name = facts.name.clone().unwrap_or_else(|| facts.model.clone());
    Some(match (&read, sessions.is_empty()) {
        _ if values.is_err() => format!(
            "Sub Rosa cannot read the values of the secret files it served (their file or its key is missing or cannot be read), so every request goes only to a model that runs in a TEE, and {name} is not confirmed as one. Pick {models}, or forget them in Settings, Privacy."
        ),
        _ if values == Ok(true) => format!(
            "This request holds a value of a file that may hold secrets, which Sub Rosa served to a model in a TEE, so it goes only to a model that runs in a TEE, and {name} is not confirmed as one. Pick {models}, or start a new conversation that does not carry it."
        ),
        (Err(()), _) => format!(
            "Sub Rosa cannot read which conversations received the content of a file that may hold secrets, so every request goes only to a model that runs in a TEE, and {name} is not confirmed as one. Pick {models}."
        ),
        (Ok(_), true) => format!(
            "A conversation of this agent received the content of a file that may hold secrets, so its requests that name no conversation (a summary, a compression) go only to a model that runs in a TEE, and {name} is not confirmed as one. Pick {models}."
        ),
        (Ok(_), false) => format!(
            "This conversation received the content of a file that may hold secrets, so it continues only with a model that runs in a TEE, and {name} is not confirmed as one. Pick {models}, or start a new conversation."
        ),
    })
}

/// An approved read waiting to be served: the session, the file, when.
static EXPECTED: LazyLock<Mutex<Vec<(String, PathBuf, Instant)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// The service let `session` read the secret at `path` (asked of the
/// person, for a model in a TEE): the app may serve it once.
pub fn expect_serve(session: &str, path: &Path) {
    let mut expected = EXPECTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    expected.retain(|(_, _, at)| at.elapsed() <= SERVE_WINDOW);
    if expected.len() >= 256 {
        expected.remove(0);
    }
    expected.push((session.to_string(), path.to_path_buf(), Instant::now()));
}

/// Serves an approved read of a secret: the file the service let this
/// session read (once, within ten minutes), read by the app's confined
/// reader (a regular file, no link followed, bounded). The session is
/// marked.
pub fn serve(sessions: &[&str], path: &Path, home: Option<&str>) -> Result<(String, bool), String> {
    let found = {
        let mut expected = EXPECTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        expected.retain(|(_, _, at)| at.elapsed() <= SERVE_WINDOW);
        let at = expected.iter().position(|(session, wanted, _)| {
            sessions.contains(&session.as_str()) && wanted == path
        });
        at.map(|at| expected.remove(at))
    };
    let Some((session, path, _)) = found else {
        return Err("no read of this file was approved for this session".to_string());
    };
    let (folder, name) = match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => (folder, name),
        _ => return Err("not a file".to_string()),
    };
    let (bytes, truncated) =
        crate::confined_read::read_prefix_beneath(folder, Path::new(name), MAX_SERVED_BYTES as u64)
            .map_err(|error| error.to_string())?;
    // Its values: any request that carries one later goes only to a model
    // in a TEE, whatever way it took (lot C3.5, fifth pass, D1); a database
    // read as its cells (D7-5).
    super::secret_values::remember_bytes(&path, &bytes);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    mark_in(&session, home);
    Ok((text, truncated))
}

#[cfg(test)]
mod tests {
    use super::super::secrets::{ModelFacts, Tee};
    use super::*;

    fn facts(tee: Tee) -> impl FnOnce(String) -> std::future::Ready<ModelFacts> {
        move |model| {
            std::future::ready(ModelFacts {
                model,
                name: None,
                tee,
                attested: true,
                tee_models: vec!["GLM 5.2 (e2ee-glm-5-2-p)".into()],
            })
        }
    }

    fn block<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn named<'a>(session: Option<&'a str>) -> Named<'a> {
        Named {
            session,
            ..Named::default()
        }
    }

    fn folder() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
        let held = TEST_FOLDER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        use_dir(dir.path());
        (held, dir)
    }

    #[test]
    fn a_marked_session_goes_only_to_a_model_in_a_tee() {
        let (_held, _dir) = folder();
        let session = format!("marked-{}", uuid::Uuid::new_v4().simple());
        let body = br#"{"model":"claude-opus-5-5","messages":[{"role":"user","content":"hi"}]}"#;
        // Not marked, no mark in the body: not the proxy's concern.
        assert_eq!(
            block(refusal(body, named(Some(&session)), facts(Tee::NotListed))),
            None
        );
        mark(&session);
        assert!(marked(&[session.as_str()]));
        let header = format!("{session},parent");
        let refused = block(refusal(body, named(Some(&header)), facts(Tee::NotListed))).unwrap();
        assert!(refused.contains("GLM 5.2 (e2ee-glm-5-2-p)"), "{refused}");
        assert_eq!(
            block(refusal(body, named(Some(&header)), facts(Tee::Confirmed))),
            None
        );
        // A request with no session but a secret's content (a compaction's
        // input) is refused too.
        let carried = format!(
            r#"{{"model":"claude-opus-5-5","messages":[{{"role":"user","content":"x {MARK}"}}]}}"#
        );
        assert!(block(refusal(carried.as_bytes(), named(None), facts(Tee::Router))).is_some());
        // The content mark alone holds a request, whatever the marks say
        // (none here, and this process's memory left out): a compaction's
        // input of an unmarked session id, and the session is marked.
        let fresh = format!("fresh-{}", uuid::Uuid::new_v4().simple());
        let alone = block(refusal_from(
            Ok(File::default()),
            &HashMap::new(),
            Ok(false),
            carried.as_bytes(),
            named(Some(&fresh)),
            facts(Tee::Router),
        ));
        assert!(alone.is_some());
        assert!(marked(&[fresh.as_str()]));
        MEMORY.lock().unwrap().remove(&fresh);
        assert_eq!(
            block(refusal(
                carried.as_bytes(),
                named(None),
                facts(Tee::Confirmed)
            )),
            None
        );
    }

    /// Lot C3.5, fourth pass (S3): the proxy decides from the marks it
    /// reads itself, whatever the run's tracking, the plugin's memory or a
    /// compaction that took the literal mark away.
    #[test]
    fn the_proxy_reads_the_marks_itself_and_fails_closed() {
        let (_held, dir) = folder();
        let home = "/data/hermes-sandboxed";
        let other_home = "/data/hermes";
        let body = br#"{"model":"claude-opus-5-5","messages":[{"role":"assistant","content":"The key is sk-FAKE"}]}"#;
        let marked_session = format!("a-{}", uuid::Uuid::new_v4().simple());
        let child = format!("child-{}", uuid::Uuid::new_v4().simple());
        let searcher = format!("b-{}", uuid::Uuid::new_v4().simple());
        let file = dir.path().join(FILE_NAME);
        // What the marks file alone says, without this process's memory
        // (which other tests fill).
        let alone = |named: Named<'_>, tee: Tee| {
            block(refusal_from(
                state_at(Some(&file)),
                &HashMap::new(),
                Ok(false),
                body,
                named,
                facts(tee),
            ))
        };
        // A home with no marked session: a side request (no session) goes.
        let side = Named {
            session: None,
            received: None,
            home: Some(home),
        };
        assert_eq!(alone(side, Tee::NotListed), None);
        mark_in(&marked_session, Some(home));
        // After a restart: this process's memory is gone, the file is not.
        MEMORY.lock().unwrap().remove(&marked_session);
        // A session compression rotated: named with its lineage, no mark in
        // its body. Refused, and marked itself.
        let lineage = format!("{child},{marked_session}");
        let rotated = Named {
            session: Some(&lineage),
            received: None,
            home: Some(home),
        };
        assert!(block(refusal(body, rotated, facts(Tee::NotListed))).is_some());
        MEMORY.lock().unwrap().remove(&child);
        assert!(marked(&[child.as_str()]), "the rotated session is marked");
        // A search of past sessions returned the marked one's words.
        let received = Named {
            session: Some(&searcher),
            received: Some(&marked_session),
            home: Some(home),
        };
        assert!(block(refusal(body, received, facts(Tee::NotListed))).is_some());
        MEMORY.lock().unwrap().remove(&searcher);
        assert!(
            marked(&[searcher.as_str()]),
            "the searching session is marked"
        );
        // A side request of the same home (a compression, no session): held.
        assert!(alone(side, Tee::NotListed).is_some());
        assert_eq!(alone(side, Tee::Confirmed), None);
        // Another home's side request is not.
        let elsewhere = Named {
            session: None,
            received: None,
            home: Some(other_home),
        };
        assert_eq!(alone(elsewhere, Tee::NotListed), None);
        // A request naming neither session nor home: held while any is marked.
        assert!(alone(named(None), Tee::NotListed).is_some());
        // A request of an unmarked session of the same home goes.
        assert_eq!(alone(named(Some("never-marked")), Tee::NotListed), None);
        // A file of marks that cannot be read: every request held but a
        // TEE's (read from its own path: the folder of this process stays
        // readable for the tests beside).
        let corrupt = dir.path().join("corrupt.json");
        std::fs::write(&corrupt, "{not json").unwrap();
        let unrelated = Named {
            session: Some("never-marked"),
            received: None,
            home: Some(other_home),
        };
        let refused = block(refusal_from(
            state_at(Some(&corrupt)),
            &HashMap::new(),
            Ok(false),
            body,
            unrelated,
            facts(Tee::NotListed),
        ))
        .unwrap();
        assert!(refused.contains("cannot read"), "{refused}");
        assert_eq!(
            block(refusal_from(
                state_at(Some(&corrupt)),
                &HashMap::new(),
                Ok(false),
                body,
                unrelated,
                facts(Tee::Confirmed)
            )),
            None
        );
        // No folder known: held too.
        assert!(state_at(None).is_err());
        assert!(block(refusal_from(
            state_at(None),
            &HashMap::new(),
            Ok(false),
            body,
            unrelated,
            facts(Tee::NotListed)
        ))
        .is_some());
        // A file that does not exist holds no mark.
        assert!(state_at(Some(&dir.path().join("none.json")))
            .is_ok_and(|file| file.sessions.is_empty()));
        for session in [&marked_session, &child, &searcher] {
            MEMORY.lock().unwrap().remove(session.as_str());
        }
    }

    #[test]
    fn marks_outlive_the_process_in_the_apps_folder() {
        let (_held, dir) = folder();
        let session = format!("durable-{}", uuid::Uuid::new_v4().simple());
        mark(&session);
        let file: File =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap())
                .unwrap();
        assert!(file.sessions.contains_key(&session));
        // A new process reads the file: not only this one's memory.
        MEMORY.lock().unwrap().remove(&session);
        assert!(marked(&[session.as_str()]));
    }

    /// Lot C3.5, fifth pass (D1): a request that holds a value the app
    /// served is held whatever names it, and a store of values that cannot
    /// be read holds every request but a TEE model's.
    #[test]
    fn a_served_value_holds_any_request_that_carries_it() {
        let body = br#"{"model":"claude-opus-5-5","messages":[{"role":"tool","content":"plain"}]}"#;
        let fresh = format!("v-{}", uuid::Uuid::new_v4().simple());
        let carried = block(refusal_from(
            Ok(File::default()),
            &HashMap::new(),
            Ok(true),
            body,
            named(Some(&fresh)),
            facts(Tee::NotListed),
        ))
        .unwrap();
        assert!(carried.contains("holds a value"), "{carried}");
        MEMORY.lock().unwrap().remove(&fresh);
        let unknown = block(refusal_from(
            Ok(File::default()),
            &HashMap::new(),
            Err(()),
            body,
            named(Some("never")),
            facts(Tee::NotListed),
        ))
        .unwrap();
        assert!(unknown.contains("cannot read the values"), "{unknown}");
        assert_eq!(
            block(refusal_from(
                Ok(File::default()),
                &HashMap::new(),
                Err(()),
                body,
                named(Some("never")),
                facts(Tee::Confirmed)
            )),
            None
        );
        MEMORY.lock().unwrap().remove("never");
    }

    /// Lot C3.5, fifth pass (D3): a mark is bounded. A deleted or
    /// forgotten conversation no longer holds its home's requests that name
    /// no conversation; another home's mark never did.
    #[test]
    fn a_mark_ends_when_its_conversation_is_deleted_or_forgotten() {
        let (_held, dir) = folder();
        let file = dir.path().join(FILE_NAME);
        let body = br#"{"model":"m","messages":[]}"#;
        let side = |home: &str| {
            block(refusal_from(
                state_at(Some(&file)),
                &HashMap::new(),
                Ok(false),
                body,
                Named {
                    session: None,
                    received: None,
                    home: Some(home),
                },
                facts(Tee::NotListed),
            ))
        };
        let a = format!("a-{}", uuid::Uuid::new_v4().simple());
        let b = format!("b-{}", uuid::Uuid::new_v4().simple());
        mark_in(&a, Some("/h1"));
        mark_in(&b, Some("/h2"));
        assert!(side("/h1").is_some() && side("/h2").is_some());
        assert_eq!(count(), Some(2));
        forget(&[a.as_str()]);
        assert!(side("/h1").is_none(), "the deleted conversation's home");
        assert!(side("/h2").is_some());
        assert!(!marked(&[a.as_str()]));
        forget_all();
        assert!(side("/h2").is_none());
        assert_eq!(count(), Some(0));
    }

    /// D6-2: what the Settings card and the approval card, as displayed,
    /// say forgetting reopens is what the proxy does: the side requests and
    /// the conversations that only repeat a value go again; a conversation
    /// that read the file still holds it, and stays with a model in a TEE.
    #[test]
    fn what_the_cards_say_forgetting_reopens_is_what_it_does() {
        let ui = |path: &str| {
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path))
                .unwrap()
        };
        let card = ui("src/components/settings/SecretConversationsCard.tsx");
        let approval = ui("src/lib/code/rule-approval.ts");
        for claim in [
            "Forgetting them lets the agent's summaries, compressions and image reading",
            "and conversations that only repeat a value, go to any model again",
            "A conversation that read a secret file still holds it, so it keeps going only to a model in a TEE",
        ] {
            assert!(card.contains(claim), "the card no longer says: {claim}");
        }
        for claim in [
            "for as long as it holds what it read, even after you forget it in Settings, Privacy",
            "image reading go there too, until you forget it",
        ] {
            assert!(
                approval.contains(claim),
                "the approval card no longer says: {claim}"
            );
        }
        assert!(!card.contains("let all of it go to any model again"));

        let (_held, _dir) = folder();
        super::super::secret_values::use_test_key();
        super::super::secret_values::remember(
            Path::new(".env"),
            "API_KEY=sk-live-FAKEabcdef123456\n",
        );
        let reader = format!("d62-reader-{}", uuid::Uuid::new_v4().simple());
        let echoer = format!("d62-echo-{}", uuid::Uuid::new_v4().simple());
        mark_in(&reader, Some("/h"));
        let history = serde_json::to_vec(&serde_json::json!({
            "model": "claude-opus-5-5",
            "messages": [
                { "role": "tool", "content": format!("API_KEY=sk-live-FAKEabcdef123456\n{MARK}") },
                { "role": "user", "content": "go on" },
            ],
        }))
        .unwrap();
        let echo = serde_json::to_vec(&serde_json::json!({
            "model": "claude-opus-5-5",
            "messages": [{ "role": "assistant", "content": "the key is sk-live-FAKEabcdef123456" }],
        }))
        .unwrap();
        let summary = serde_json::to_vec(&serde_json::json!({
            "model": "claude-opus-5-5",
            "messages": [{ "role": "user", "content": "Summarize the conversation so far." }],
        }))
        .unwrap();
        let side = Named {
            session: None,
            received: None,
            home: Some("/h"),
        };
        let refused = |body: &[u8], named: Named<'_>| {
            block(refusal(body, named, facts(Tee::NotListed))).is_some()
        };
        fn in_session(session: &str) -> Named<'_> {
            Named {
                session: Some(session),
                received: None,
                home: Some("/h"),
            }
        }
        // Before: all three held.
        assert!(refused(&summary, side), "a side request, before");
        assert!(refused(&echo, in_session(&echoer)), "an echo, before");
        assert!(refused(&history, in_session(&reader)), "the reader, before");
        // "Forget them" (both stores, as the command does).
        forget_all();
        super::super::secret_values::forget_all();
        // After: what the cards say reopens, reopens; the reader does not.
        assert!(
            !refused(&summary, side),
            "the card says side requests go again"
        );
        assert!(
            !refused(&echo, in_session(&echoer)),
            "the card says an echo goes again"
        );
        assert!(
            refused(&history, in_session(&reader)),
            "the card says a conversation that read the file stays in a TEE"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_read_is_served_once_and_only_as_approved() {
        // Its mark goes to the marks' folder: held, or it lands in another
        // test's folder (a mark with no home holds every side request).
        let (_held, _marks) = folder();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join(".env"), "API_KEY=sk-test\n").unwrap();
        std::fs::write(root.join(".npmrc"), "x\n").unwrap();
        let session = format!("serve-{}", uuid::Uuid::new_v4().simple());
        assert!(
            serve(&[session.as_str()], &root.join(".env"), None).is_err(),
            "never approved"
        );
        expect_serve(&session, &root.join(".env"));
        assert!(
            serve(&["another"], &root.join(".env"), None).is_err(),
            "another session"
        );
        assert!(
            serve(&[session.as_str()], &root.join(".npmrc"), None).is_err(),
            "another file"
        );
        let (content, truncated) = serve(&[session.as_str()], &root.join(".env"), None).unwrap();
        assert_eq!(content, "API_KEY=sk-test\n");
        assert!(!truncated);
        assert!(marked(&[session.as_str()]), "served: the session is marked");
        assert!(
            serve(&[session.as_str()], &root.join(".env"), None).is_err(),
            "once"
        );
        // A link at the name is never followed.
        std::os::unix::fs::symlink(root.join(".env"), root.join("link.env")).unwrap();
        expect_serve(&session, &root.join("link.env"));
        assert!(serve(&[session.as_str()], &root.join("link.env"), None).is_err());
    }
}
