//! The team's queue on a run mirror (lot C7.6): one bounded JSON digest in
//! the `team` column, and its closed check. Shared: the phone reads it, the
//! desktop writes it (`team_writer`).
//!
//! The digest says what a phone may show of a team: its status, what it
//! waits for (a word, never an id), what it spent against its caps, its
//! tasks and the pilot's open question. It carries no reply, no prompt, no
//! path and no model name. A received digest is untrusted input like the rest
//! of the row: every key is required and typed, every string bounded and
//! filtered, and one that fails is refused whole (the row is set aside as an
//! issue, ADR-0109), never half read.
//!
//! The column rides the mirror's version gate (`MIRRORS_SINCE`): a mirror
//! leaves the device only once every app of the account reads mirrors, and
//! the first release that reads them reads this column too, so no app that
//! reads a mirror lacks it. A later column is another file and another gate.

use serde_json::{Map, Value};

use super::filters::{has_secret, safe_title};
use crate::domain::types::AppError;

/// The digest, serialized, in bytes.
pub const MAX_TEAM_BYTES: usize = 4 * 1024;
/// The most tasks it names.
pub const MAX_TASKS: usize = 40;
/// The pilot's question, in characters.
pub const MAX_ASK_CHARS: usize = 280;
/// The card numbers a digest names (their position, from 1).
pub const CARD_RANGE: std::ops::RangeInclusive<i64> = 1..=1_000;
/// The numbers of a question in a card's log (C7.6, pass 2): what the phone
/// signs to answer exactly that question.
pub const QUESTION_RANGE: std::ops::RangeInclusive<i64> = 1..=10_000;

pub const TEAM_STATUSES: &[&str] = &["running", "waiting", "stopped", "finished", "failed"];
pub const TEAM_WAITING: &[&str] = &["", "decision", "answer"];

const KEYS: &[&str] = &[
    "v",
    "status",
    "waiting",
    "composition",
    "spent",
    "cap",
    "maybe",
    "tasks",
    "ask",
];
const TASK_KEYS: &[&str] = &[
    "n", "title", "kind", "status", "phase", "outcome", "retry", "spent", "budget",
];

fn invalid() -> AppError {
    AppError::new("sync_format_invalid", "A run mirror was refused.")
}

fn word(value: Option<&Value>, max: usize) -> Result<&str, AppError> {
    value
        .and_then(Value::as_str)
        .filter(|text| {
            text.len() <= max
                && text
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .ok_or_else(invalid)
}

fn money(value: Option<&Value>) -> Result<(), AppError> {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && (0.0..=super::MAX_USD).contains(v))
        .map(|_| ())
        .ok_or_else(invalid)
}

fn exact(map: &Map<String, Value>, keys: &[&str]) -> Result<(), AppError> {
    if map.len() == keys.len() && keys.iter().all(|k| map.contains_key(*k)) {
        Ok(())
    } else {
        Err(invalid())
    }
}

/// The digest as the closed list admits it, or an error.
pub fn check(text: &str) -> Result<(), AppError> {
    if text.len() > MAX_TEAM_BYTES {
        return Err(invalid());
    }
    let value: Value = serde_json::from_str(text).map_err(|_| invalid())?;
    let digest = value.as_object().ok_or_else(invalid)?;
    exact(digest, KEYS)?;
    if digest["v"] != 1 {
        return Err(invalid());
    }
    let status = word(digest.get("status"), 16)?;
    if !TEAM_STATUSES.contains(&status) {
        return Err(invalid());
    }
    let waiting = digest["waiting"].as_str().ok_or_else(invalid)?;
    if !TEAM_WAITING.contains(&waiting) {
        return Err(invalid());
    }
    word(digest.get("composition"), 24)?;
    money(digest.get("spent"))?;
    money(digest.get("cap"))?;
    money(digest.get("maybe"))?;
    let tasks = digest["tasks"].as_array().ok_or_else(invalid)?;
    if tasks.len() > MAX_TASKS {
        return Err(invalid());
    }
    for task in tasks {
        let task = task.as_object().ok_or_else(invalid)?;
        exact(task, TASK_KEYS)?;
        task["n"]
            .as_i64()
            .filter(|n| (1..=1_000).contains(n))
            .ok_or_else(invalid)?;
        let title = task["title"].as_str().ok_or_else(invalid)?;
        if safe_title(title) != title {
            return Err(invalid());
        }
        for key in ["kind", "status", "phase"] {
            word(task.get(key), 24)?;
        }
        match task.get("outcome") {
            Some(Value::Null) => {}
            other => {
                word(other, 24)?;
            }
        }
        task["retry"]
            .as_i64()
            .filter(|n| (0..=10).contains(n))
            .ok_or_else(invalid)?;
        money(task.get("spent"))?;
        money(task.get("budget"))?;
    }
    match &digest["ask"] {
        Value::Null => {}
        Value::Object(ask) => {
            exact(ask, &["n", "q", "text"])?;
            ask["n"]
                .as_i64()
                .filter(|n| CARD_RANGE.contains(n))
                .ok_or_else(invalid)?;
            ask["q"]
                .as_i64()
                .filter(|q| QUESTION_RANGE.contains(q))
                .ok_or_else(invalid)?;
            let text = ask["text"].as_str().ok_or_else(invalid)?;
            if text.chars().count() > MAX_ASK_CHARS
                || has_secret(text)
                || text.chars().any(|c| c.is_control() && c != '\n')
            {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    Ok(())
}
