//! The sessions that received a secret file's content (lot C3.5, third
//! pass, ADR-0126 addendum of 2026-11-09), kept in the app's data folder,
//! outside the jail: a compaction, a restart or a resumed session forgets
//! nothing.
//!
//! - **Marked.** A session is marked when a call that may have sent a
//!   secret's content ran (`/rules/secret-read`), and a session whose
//!   lineage holds a marked one is marked on its first question
//!   (`/rules/marked`): a session compression rotated, a delegated child.
//! - **Refused, not filtered.** Every model request goes through the app's
//!   provider proxy. A request of a marked session (the plugin names it in
//!   `X-Subrosa-Secret-Session`), or one carrying content a secret read left
//!   ([`MARK`], which a compaction's input and a search of past sessions
//!   carry too), goes only to a model that runs in a TEE; any other is
//!   refused there ([`refusal`]).
//! - **Memory.** The extraction of user memory from a marked session runs
//!   only on a model in a TEE, else it is skipped (`memory::extract`).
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

/// The header the plugin names a marked session's requests with.
pub const HEADER: &str = "x-subrosa-secret-session";

/// The file, beside the person's code rules.
pub const FILE_NAME: &str = "code-secret-sessions.json";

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
}

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static LOCK: Mutex<()> = Mutex::new(());

/// The folder the marks live in: the app's data folder (as the person's
/// code rules, `rules::use_home`).
pub fn use_dir(dir: &Path) {
    *DIR.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(dir.to_path_buf());
}

fn path() -> Option<PathBuf> {
    DIR.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|dir| dir.join(FILE_NAME))
}

fn read(path: &Path) -> File {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Marks `session`. A mark that cannot be written is said in the log; the
/// session is still held in this process.
pub fn mark(session: &str) {
    if session.is_empty() {
        return;
    }
    MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(session.to_string(), ());
    let Some(path) = path() else { return };
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut file = read(&path);
    if file.sessions.contains_key(session) {
        return;
    }
    file.sessions.insert(
        session.to_string(),
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    );
    while file.sessions.len() > MAX_SESSIONS {
        let oldest = file
            .sessions
            .iter()
            .min_by(|a, b| a.1.cmp(b.1))
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => file.sessions.remove(&id),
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

/// The marks of this process, for a folder that could not be written.
static MEMORY: LazyLock<Mutex<HashMap<String, ()>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether any of `sessions` is marked.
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
    let Some(path) = path() else { return false };
    let file = read(&path);
    sessions
        .iter()
        .any(|session| file.sessions.contains_key(*session))
}

/// Whether a request body carries content a secret read left.
#[must_use]
pub fn carries_mark(body: &[u8]) -> bool {
    let mark = MARK.as_bytes();
    body.windows(mark.len()).any(|window| window == mark)
}

/// Why the proxy refuses a request, when it must: it belongs to a marked
/// session (`header`, the ids the plugin names) or carries a secret's
/// content, and its model is not confirmed in a TEE. `facts` tells the
/// model's (the catalog, asked only then).
pub async fn refusal<F, Fut>(body: &[u8], header: Option<&str>, facts: F) -> Option<String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = super::secrets::ModelFacts>,
{
    let named: Vec<&str> = header
        .map(|ids| ids.split(',').map(str::trim).collect())
        .unwrap_or_default();
    if !(marked(&named) || carries_mark(body)) {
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
    Some(format!(
        "This conversation received the content of a file that may hold secrets, so it continues only with a model that runs in a TEE, and {name} is not confirmed as one. Pick {models}, or start a new conversation."
    ))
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
pub fn serve(sessions: &[&str], path: &Path) -> Result<(String, bool), String> {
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
    let text = String::from_utf8_lossy(&bytes).into_owned();
    mark(&session);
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

    #[test]
    fn a_marked_session_goes_only_to_a_model_in_a_tee() {
        let session = format!("marked-{}", uuid::Uuid::new_v4().simple());
        let body = br#"{"model":"claude-opus-5-5","messages":[{"role":"user","content":"hi"}]}"#;
        // Not marked, no mark in the body: not the proxy's concern.
        assert_eq!(
            block(refusal(body, Some(&session), facts(Tee::NotListed))),
            None
        );
        mark(&session);
        assert!(marked(&[session.as_str()]));
        let header = format!("{session},parent");
        let refused = block(refusal(body, Some(&header), facts(Tee::NotListed))).unwrap();
        assert!(refused.contains("GLM 5.2 (e2ee-glm-5-2-p)"), "{refused}");
        assert_eq!(
            block(refusal(body, Some(&header), facts(Tee::Confirmed))),
            None
        );
        // A request with no header but a secret's content (a compaction's
        // input, a search of past sessions) is refused too.
        let carried = format!(
            r#"{{"model":"claude-opus-5-5","messages":[{{"role":"user","content":"x {MARK}"}}]}}"#
        );
        assert!(block(refusal(carried.as_bytes(), None, facts(Tee::Router))).is_some());
        assert_eq!(
            block(refusal(carried.as_bytes(), None, facts(Tee::Confirmed))),
            None
        );
    }

    #[test]
    fn marks_outlive_the_process_in_the_apps_folder() {
        let dir = tempfile::tempdir().unwrap();
        use_dir(dir.path());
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

    #[test]
    fn a_read_is_served_once_and_only_as_approved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join(".env"), "API_KEY=sk-test\n").unwrap();
        std::fs::write(root.join(".npmrc"), "x\n").unwrap();
        let session = format!("serve-{}", uuid::Uuid::new_v4().simple());
        assert!(
            serve(&[session.as_str()], &root.join(".env")).is_err(),
            "never approved"
        );
        expect_serve(&session, &root.join(".env"));
        assert!(
            serve(&["another"], &root.join(".env")).is_err(),
            "another session"
        );
        assert!(
            serve(&[session.as_str()], &root.join(".npmrc")).is_err(),
            "another file"
        );
        let (content, truncated) = serve(&[session.as_str()], &root.join(".env")).unwrap();
        assert_eq!(content, "API_KEY=sk-test\n");
        assert!(!truncated);
        assert!(marked(&[session.as_str()]), "served: the session is marked");
        assert!(
            serve(&[session.as_str()], &root.join(".env")).is_err(),
            "once"
        );
        // A link at the name is never followed.
        std::os::unix::fs::symlink(root.join(".env"), root.join("link.env")).unwrap();
        expect_serve(&session, &root.join("link.env"));
        assert!(serve(&[session.as_str()], &root.join("link.env")).is_err());
    }
}
