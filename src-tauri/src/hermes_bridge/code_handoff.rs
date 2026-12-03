//! What a Code mode run's conversation may bring back (lot C4.1b, third
//! pass, audit H1 and M4).
//!
//! The run's home is written by its jail: what it exports is a request,
//! never a fact. So the app keeps, OUTSIDE every jail (`code-handoff/` in
//! its data folder, which no profile opens), what it gave at take in: the
//! exact ids, the parent each had, and the conversation's revision in the
//! sandboxed home. At give back the export is admitted only when:
//!
//! - every id it names is one given, or a NEW id whose parent chain ends on
//!   a given one (the compressions made in this run);
//! - a given id keeps the parent it was given; a new one points only into
//!   that set; a message belongs to the session that carries it;
//! - the sandboxed home's copy has not moved since take in (the chat went
//!   on outside Code mode, a deleted chat): then the app's version is kept
//!   and the run's is archived, never written over it.
//!
//! Anything else refuses the whole import, with a sentence in the log; the
//! conversation stays in the sandboxed home as it was at take in, and what
//! the run wrote is archived beside the record. Only the fields the
//! runtime's import reads pass ([`SESSION_FIELDS`], [`MESSAGE_FIELDS`]).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest as _;

use crate::domain::types::AppError;

/// The records' folder in the app's data folder.
pub(crate) const DIR: &str = "code-handoff";
/// Where the runs' exports that were not taken back are kept.
pub(crate) const ARCHIVE_DIR: &str = "archive";
/// The most sessions an export may carry (a conversation and its
/// compressions).
pub(crate) const MAX_SESSIONS: usize = 64;

/// The session fields the runtime's import reads (`import_sessions`), and
/// `messages`. Any other is dropped.
pub(crate) const SESSION_FIELDS: &[&str] = &[
    "id",
    "source",
    "user_id",
    "model",
    "model_config",
    "system_prompt",
    "parent_session_id",
    "started_at",
    "ended_at",
    "end_reason",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "cwd",
    "git_branch",
    "git_repo_root",
    "billing_provider",
    "billing_base_url",
    "billing_mode",
    "estimated_cost_usd",
    "actual_cost_usd",
    "cost_status",
    "cost_source",
    "pricing_version",
    "title",
    "api_call_count",
    "archived",
    "messages",
];

/// The message fields the runtime's import writes (`_insert_message_rows`).
/// A message's `session_id` is checked, then dropped: the import files it
/// under the session that carries it.
pub(crate) const MESSAGE_FIELDS: &[&str] = &[
    "role",
    "content",
    "tool_call_id",
    "tool_calls",
    "tool_name",
    "effect_disposition",
    "timestamp",
    "token_count",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
    "platform_message_id",
    "message_id",
    "observed",
    "api_content",
];

/// What the app gave a run at take in, kept outside every jail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Handoff {
    pub(crate) session_id: String,
    /// Every id given, with the parent it had.
    pub(crate) given: BTreeMap<String, Option<String>>,
    /// The conversation's revision in the sandboxed home then.
    pub(crate) revision: String,
}

/// Why an export is not taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    NotAList,
    TooMany,
    BadSession,
    Duplicate(String),
    NotThisConversation,
    ParentChanged(String),
    Unanchored(String),
    MessageElsewhere(String),
}

impl Refused {
    /// The sentence the log says.
    pub(crate) fn sentence(&self) -> String {
        match self {
            Refused::NotAList | Refused::BadSession => {
                "The run's export is not a list of sessions, so its conversation was not taken back.".into()
            }
            Refused::TooMany => format!(
                "The run's export holds more than {MAX_SESSIONS} sessions, so its conversation was not taken back."
            ),
            Refused::Duplicate(id) => {
                format!("The run's export names session {id} twice, so its conversation was not taken back.")
            }
            Refused::NotThisConversation => {
                "The run's export does not hold its conversation, so it was not taken back.".into()
            }
            Refused::ParentChanged(id) => format!(
                "The run changed where session {id} belongs, so its conversation was not taken back."
            ),
            Refused::Unanchored(id) => format!(
                "The run's export holds session {id}, which is neither a session it was given nor a continuation of one, so its conversation was not taken back."
            ),
            Refused::MessageElsewhere(id) => format!(
                "A message of session {id} in the run's export belongs to another session, so its conversation was not taken back."
            ),
        }
    }
}

/// The record's file for a run, when its id is one the app makes.
pub(crate) fn path(data_dir: &Path, run_id: &str) -> Option<PathBuf> {
    super::home_path(data_dir, run_id)?;
    Some(data_dir.join(DIR).join(format!("{run_id}.json")))
}

/// The ids and parents an export names, in order.
fn sessions_of(export: &Value) -> Vec<(String, Option<String>)> {
    export
        .as_array()
        .map(|sessions| {
            sessions
                .iter()
                .filter_map(|session| {
                    let id = session.get("id")?.as_str()?.to_string();
                    let parent = session
                        .get("parent_session_id")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    Some((id, parent))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The record of a take in: the export the sandboxed home gave (`None`
/// when it had no such conversation yet: then the session alone, rootless).
pub(crate) fn record(session_id: &str, export: Option<&Value>) -> Handoff {
    let mut given: BTreeMap<String, Option<String>> = export
        .map(sessions_of)
        .unwrap_or_default()
        .into_iter()
        .collect();
    given.entry(session_id.to_string()).or_insert(None);
    Handoff {
        session_id: session_id.to_string(),
        given,
        revision: revision(export),
    }
}

/// A conversation's revision: its sessions' ids and every message's role,
/// content and time, hashed. Housekeeping on a session row (its end, its
/// title) does not move it; a message added, changed or removed does, and
/// so does a conversation that is no longer there.
pub(crate) fn revision(export: Option<&Value>) -> String {
    let mut hasher = sha2::Sha256::new();
    let mut sessions: Vec<&Value> = export
        .and_then(Value::as_array)
        .map(|list| list.iter().collect())
        .unwrap_or_default();
    sessions.sort_by_key(|session| session.get("id").and_then(Value::as_str).unwrap_or(""));
    for session in sessions {
        let id = session.get("id").and_then(Value::as_str).unwrap_or("");
        hasher.update(format!("session {}\n", id.len()).as_bytes());
        hasher.update(id.as_bytes());
        for message in session
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let line = serde_json::json!([
                message.get("role"),
                message.get("content"),
                message.get("timestamp"),
            ])
            .to_string();
            hasher.update(format!("\nmessage {}\n", line.len()).as_bytes());
            hasher.update(line.as_bytes());
        }
        hasher.update(b"\n");
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The export, admitted: only the fields the import reads, when every
/// pointer stays in the conversation the app gave (module doc).
pub(crate) fn admit(handoff: &Handoff, export: &Value) -> Result<Value, Refused> {
    let sessions = export.as_array().ok_or(Refused::NotAList)?;
    if sessions.is_empty() {
        return Err(Refused::NotThisConversation);
    }
    if sessions.len() > MAX_SESSIONS {
        return Err(Refused::TooMany);
    }
    let mut parents: BTreeMap<String, Option<String>> = BTreeMap::new();
    for session in sessions {
        let object = session.as_object().ok_or(Refused::BadSession)?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or(Refused::BadSession)?;
        super::super::session_owner::valid_session_id(id).map_err(|_| Refused::BadSession)?;
        let parent = match object.get("parent_session_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(parent)) if !parent.is_empty() => Some(parent.clone()),
            Some(Value::String(_)) => None,
            Some(_) => return Err(Refused::ParentChanged(id.to_string())),
        };
        if parents.insert(id.to_string(), parent).is_some() {
            return Err(Refused::Duplicate(id.to_string()));
        }
    }
    if !parents.contains_key(&handoff.session_id) {
        return Err(Refused::NotThisConversation);
    }
    // A given id keeps the parent it was given.
    for (id, parent) in &parents {
        if let Some(given_parent) = handoff.given.get(id) {
            if parent != given_parent {
                return Err(Refused::ParentChanged(id.clone()));
            }
        }
    }
    // A new id hangs, through new ids of this export only, from a given one.
    for id in parents.keys() {
        if handoff.given.contains_key(id) {
            continue;
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut current = id.as_str();
        loop {
            if !seen.insert(current) {
                return Err(Refused::Unanchored(id.clone()));
            }
            let Some(Some(parent)) = parents.get(current) else {
                return Err(Refused::Unanchored(id.clone()));
            };
            if handoff.given.contains_key(parent) {
                break;
            }
            current = parent.as_str();
        }
    }
    let mut admitted = Vec::with_capacity(sessions.len());
    for session in sessions {
        let object = session.as_object().ok_or(Refused::BadSession)?;
        let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
        let mut kept = serde_json::Map::new();
        for field in SESSION_FIELDS {
            if *field == "messages" {
                continue;
            }
            if let Some(value) = object.get(*field) {
                kept.insert((*field).to_string(), value.clone());
            }
        }
        let mut messages = Vec::new();
        match object.get("messages") {
            None | Some(Value::Null) => {}
            Some(Value::Array(list)) => {
                for message in list {
                    let message = message
                        .as_object()
                        .ok_or_else(|| Refused::MessageElsewhere(id.to_string()))?;
                    match message.get("session_id") {
                        None | Some(Value::Null) => {}
                        Some(Value::String(owner)) if owner == id => {}
                        Some(_) => return Err(Refused::MessageElsewhere(id.to_string())),
                    }
                    let mut clean = serde_json::Map::new();
                    for field in MESSAGE_FIELDS {
                        if let Some(value) = message.get(*field) {
                            clean.insert((*field).to_string(), value.clone());
                        }
                    }
                    messages.push(Value::Object(clean));
                }
            }
            Some(_) => return Err(Refused::BadSession),
        }
        kept.insert("messages".into(), Value::Array(messages));
        admitted.push(Value::Object(kept));
    }
    Ok(Value::Array(admitted))
}

/// What a give back did.
#[derive(Debug)]
pub(crate) enum Returned {
    /// The run's conversation is the sandboxed home's again: these sessions.
    Imported { ids: Vec<String> },
    /// The sandboxed home keeps its own; the run's export is to archive.
    Kept { reason: String, export: Value },
}

/// One op of the admin script on a home: its status and body.
pub(crate) type AdminOp<'a> = dyn Fn(&Path, Value) -> Result<(u16, Value), AppError> + 'a;

/// Takes the conversation out of `sandboxed` into the run's `home`, and
/// says what was given. The export is the app's reading of the sandboxed
/// home; the run's home receives it whole.
#[cfg(test)]
pub(crate) fn take_in_with(
    admin: &AdminOp<'_>,
    sandboxed: &Path,
    home: &Path,
    session_id: &str,
) -> Result<Handoff, AppError> {
    take_in_with_branches(admin, sandboxed, home, session_id, &[])
}

/// [`take_in_with`], and the conversations of `branches` (the forks of a chat
/// in Code mode, ADR-0153 addendum) with it: each one's export is read from
/// the sandboxed home when it is there, and given with the rest. The
/// conversation's revision is the chat's own, never a fork's.
pub(crate) fn take_in_with_branches(
    admin: &AdminOp<'_>,
    sandboxed: &Path,
    home: &Path,
    session_id: &str,
    branches: &[String],
) -> Result<Handoff, AppError> {
    let (status, export) = admin(
        sandboxed,
        serde_json::json!({"op": "export_session", "session_id": session_id}),
    )?;
    let export = match status {
        200 => Some(export),
        // A conversation the sandboxed home does not have yet (created in
        // Code mode): nothing to take in.
        404 => None,
        _ => return Err(moved_failed()),
    };
    let mut handoff = record(session_id, export.as_ref());
    let export = match export {
        Some(root) => Some(with_branches(
            admin,
            sandboxed,
            root,
            branches,
            &mut handoff,
        )?),
        None => None,
    };
    if let Some(sessions) = export {
        let given: Vec<&String> = handoff.given.keys().collect();
        let (status, _) = admin(
            home,
            serde_json::json!({
                "op": "replace_session",
                "session_id": session_id,
                "given": given,
                "sessions": sessions,
            }),
        )?;
        if status != 200 {
            return Err(moved_failed());
        }
    }
    Ok(handoff)
}

/// Gives the conversation back from the run's `home` to `sandboxed`, by
/// the record of its take in. An error leaves both homes as they were (the
/// caller keeps the run's home and tries again later).
#[cfg(test)]
pub(crate) fn give_back_with(
    admin: &AdminOp<'_>,
    sandboxed: &Path,
    home: &Path,
    handoff: &Handoff,
) -> Result<Returned, AppError> {
    give_back_with_branches(admin, sandboxed, home, handoff, &[])
}

/// The export `root` with the conversations of `branches` read from `from`
/// added (one that is not there is left out), each id once. With `given`
/// the ids are recorded, with their parents, as given.
fn with_branches(
    admin: &AdminOp<'_>,
    from: &Path,
    root: Value,
    branches: &[String],
    given: &mut Handoff,
) -> Result<Value, AppError> {
    let mut all = root.as_array().cloned().unwrap_or_default();
    for branch in branches {
        let (status, export) = admin(
            from,
            serde_json::json!({"op": "export_session", "session_id": branch}),
        )?;
        match status {
            200 => {
                let known: HashSet<String> = sessions_of(&Value::Array(all.clone()))
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                for session in export.as_array().cloned().unwrap_or_default() {
                    let id = session.get("id").and_then(Value::as_str).unwrap_or("");
                    if !known.contains(id) {
                        all.push(session);
                    }
                }
            }
            404 => {}
            _ => return Err(moved_failed()),
        }
    }
    let merged = Value::Array(all);
    for (id, parent) in sessions_of(&merged) {
        given.given.entry(id).or_insert(parent);
    }
    Ok(merged)
}

/// [`give_back_with`], and the forks of the chat (`branches`) with it: what
/// the run's home holds of each is admitted like a compression of the
/// conversation (a new id that hangs from a given one).
pub(crate) fn give_back_with_branches(
    admin: &AdminOp<'_>,
    sandboxed: &Path,
    home: &Path,
    handoff: &Handoff,
    branches: &[String],
) -> Result<Returned, AppError> {
    let session_id = handoff.session_id.as_str();
    let (status, export) = admin(
        home,
        serde_json::json!({"op": "export_session", "session_id": session_id}),
    )?;
    if status != 200 {
        return Err(moved_failed());
    }
    // What the home holds of the forks. Not recorded as given: whatever the
    // run made is new, and `admit` anchors it on what was given.
    let mut unrecorded = handoff.clone();
    let export = with_branches(admin, home, export, branches, &mut unrecorded)?;
    if handoff.given.is_empty() {
        return Ok(Returned::Kept {
            reason: "Sub Rosa has no record of what this run was given, so its conversation was not taken back and is archived.".into(),
            export,
        });
    }
    // The sandboxed home's copy, as it is now (M4).
    let (status, current) = admin(
        sandboxed,
        serde_json::json!({"op": "export_session", "session_id": session_id}),
    )?;
    let current = match status {
        200 => Some(current),
        404 => None,
        _ => return Err(moved_failed()),
    };
    if revision(current.as_ref()) != handoff.revision {
        return Ok(Returned::Kept {
            reason: "This chat's conversation changed outside Code mode while its run held it, so the chat keeps that version and the run's is archived.".into(),
            export,
        });
    }
    let sessions = match admit(handoff, &export) {
        Ok(sessions) => sessions,
        Err(refused) => {
            return Ok(Returned::Kept {
                reason: refused.sentence(),
                export,
            })
        }
    };
    let given: Vec<&String> = handoff.given.keys().collect();
    let (status, _) = admin(
        sandboxed,
        serde_json::json!({
            "op": "replace_session",
            "session_id": session_id,
            "given": given,
            "sessions": sessions,
        }),
    )?;
    if status != 200 {
        return Err(moved_failed());
    }
    let ids = sessions_of(&sessions)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    Ok(Returned::Imported { ids })
}

fn moved_failed() -> AppError {
    AppError::new(
        "code_runtime_conversation_failed",
        "This chat's conversation could not be moved for Code mode.",
    )
}

/// Keeps the record of a take in.
pub(crate) fn save(data_dir: &Path, run_id: &str, handoff: &Handoff) -> std::io::Result<()> {
    let path = path(data_dir, run_id).ok_or_else(|| std::io::Error::other("not a run id"))?;
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder"))?;
    super::super::sandbox_profile::create_private_dir(dir)?;
    let body = serde_json::to_vec_pretty(handoff).map_err(std::io::Error::other)?;
    let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, body)?;
    std::fs::rename(&temp, &path)
}

/// The record of a run's take in; `None` when there is none or it cannot
/// be read (the caller then takes nothing back).
pub(crate) fn load(data_dir: &Path, run_id: &str) -> Option<Handoff> {
    let text = std::fs::read_to_string(path(data_dir, run_id)?).ok()?;
    serde_json::from_str(&text).ok()
}

/// Forgets a run's record (its conversation is back, or archived).
pub(crate) fn forget(data_dir: &Path, run_id: &str) {
    if let Some(path) = path(data_dir, run_id) {
        let _ = std::fs::remove_file(path);
    }
}

/// Keeps what a run wrote that was not taken back, beside the records.
pub(crate) fn archive(data_dir: &Path, run_id: &str, export: &Value) -> std::io::Result<PathBuf> {
    let record = path(data_dir, run_id).ok_or_else(|| std::io::Error::other("not a run id"))?;
    let dir = record
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder"))?
        .join(ARCHIVE_DIR);
    super::super::sandbox_profile::create_private_dir(&dir)?;
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let path = dir.join(format!("{run_id}-{stamp}.json"));
    std::fs::write(
        &path,
        serde_json::to_vec(export).map_err(std::io::Error::other)?,
    )?;
    Ok(path)
}

/// The conversation's secret mark follows it (audit M3): when any of its
/// sessions is marked, every one of `sessions` is marked in `home` too,
/// before a request of that home is served. Where it was marked stays.
pub(crate) fn carry_marks<'a>(sessions: impl IntoIterator<Item = &'a str> + Clone, home: &Path) {
    use crate::code::rules::secret_sessions;
    let all: Vec<&str> = sessions.clone().into_iter().collect();
    if !secret_sessions::marked(&all) {
        return;
    }
    let home = home.to_string_lossy();
    for session in sessions {
        secret_sessions::mark_in(session, Some(&home));
    }
}

#[cfg(all(test, target_os = "macos"))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "code_handoff_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "code_handoff_branch_tests.rs"]
mod branch_tests;
