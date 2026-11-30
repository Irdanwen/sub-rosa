//! Who is asking the oracle (lot C8.6, the security review of its first
//! commit, then the second pass). A folder names no run, and a folder token
//! names no caller: the call's identity is the one the runtime's plugin
//! reported when the call BEGAN (`/guard/check`, which every tool call
//! passes), bound to the spawn whose token reported it.
//!
//! - **A window is the print of ONE call**: the session that made it, the
//!   tool call's id, and a hash of the exact question it carried
//!   ([`fingerprint`]). The tools' route consumes only the window whose
//!   print is the question it receives, so a question never takes another
//!   call's window, even of the same runtime and even while that one is
//!   open (the audit's D1).
//! - **A window dies with its call.** The plugin reports the end of the
//!   call (a result, an error, a refusal, a cancellation: `/guard/end`,
//!   [`close_call`]), the end of the runtime closes what is left
//!   ([`close_spawn`], [`close_run`]), and the clock is only the last
//!   resort.
//! - **A refusal frees its window at once.** A question consumes its window
//!   as it is taken, and when several windows carry the same question
//!   (which one is asking cannot be told) they are all closed, so the retry
//!   "one at a time" works now, not in ten minutes (the audit's D5).
//!
//! No window, no matching window, several: refused with its cause, nothing
//! is asked and nothing is charged.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};

/// The tool whose call opens a window.
pub const TOOL: &str = "mcp__subrosa_code__ask_oracle";
const LIFE: Duration = Duration::from_secs(600);
/// Most windows one spawn holds open.
pub const MAX_PER_SPAWN: usize = 8;

/// The caller of one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub run_id: String,
    /// The session of the call, then the sessions it came from.
    pub lineage: Vec<String>,
}

impl Caller {
    fn session(&self) -> &str {
        self.lineage.first().map_or("", String::as_str)
    }
}

struct Window {
    caller: Caller,
    /// The hash of the question the call began with.
    print: String,
    at: Instant,
}

/// (spawn, session, tool call id): two runs of one runtime that carry the
/// same provider-made call id are two windows.
type Key = (String, String, String);

static WINDOWS: LazyLock<Mutex<HashMap<Key, Window>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn windows() -> std::sync::MutexGuard<'static, HashMap<Key, Window>> {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why no caller is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// No window of this spawn is open.
    None,
    /// Windows are open, none for this question: it is not the one a call
    /// began with.
    Changed,
    /// Several windows carry this very question: which call is asking
    /// cannot be told. They were all closed.
    Several,
}

/// The hash of a question as the plugin and the service both write it: the
/// SHA-256 (hex) of the compact JSON `{"context":...,"kind":...,"question":...}`
/// (keys sorted, no spaces, characters not escaped to ASCII), where each
/// value is the string the call carried (`context` empty and `kind` `plan`
/// when absent). `None` when a field is not a string or the question is
/// missing: such a call has no window (it fails closed).
#[must_use]
pub fn fingerprint(arguments: &serde_json::Value) -> Option<String> {
    let text = |key: &str, default: &str| match arguments.get(key) {
        None => Some(default.to_string()),
        Some(serde_json::Value::String(value)) => Some(value.clone()),
        Some(_) => None,
    };
    let question = match arguments.get("question") {
        Some(serde_json::Value::String(value)) => value.clone(),
        _ => return None,
    };
    let context = text("context", "")?;
    let kind = text("kind", "plan")?;
    let quote = |value: &str| serde_json::to_string(value).ok();
    let canonical = format!(
        "{{\"context\":{},\"kind\":{},\"question\":{}}}",
        quote(&context)?,
        quote(&kind)?,
        quote(&question)?
    );
    Some(hex(&Sha256::digest(canonical.as_bytes())))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn is_print(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The plugin of `spawn` began the call `call_id` of the oracle for
/// `caller`, with the question whose hash is `print`. Refused (false),
/// never overwriting: a key already open, a print that is not a hash, or
/// the spawn's bound reached.
pub fn open(spawn: &str, call_id: &str, caller: Caller, print: &str) -> bool {
    if spawn.is_empty()
        || call_id.is_empty()
        || caller.run_id.is_empty()
        || caller.session().is_empty()
        || !is_print(print)
    {
        return false;
    }
    let mut open = windows();
    open.retain(|_, window| window.at.elapsed() < LIFE);
    let key = (
        spawn.to_string(),
        caller.session().to_string(),
        call_id.to_string(),
    );
    if open.contains_key(&key)
        || open.keys().filter(|(owner, _, _)| owner == spawn).count() >= MAX_PER_SPAWN
    {
        return false;
    }
    open.insert(
        key,
        Window {
            caller,
            print: print.to_string(),
            at: Instant::now(),
        },
    );
    true
}

/// The caller of the one window of `spawn` whose print is `print`,
/// consumed. When several carry it, all are closed and none serves; when
/// none does, nothing is consumed.
pub fn take(spawn: &str, print: &str) -> Result<Caller, Unknown> {
    let mut open = windows();
    open.retain(|_, window| window.at.elapsed() < LIFE);
    let of_spawn = |key: &&Key| key.0 == spawn;
    let keys: Vec<Key> = open
        .keys()
        .filter(of_spawn)
        .filter(|key| open.get(*key).is_some_and(|w| w.print == print))
        .cloned()
        .collect();
    match keys.as_slice() {
        [] if open.keys().any(|key| key.0 == spawn) => Err(Unknown::Changed),
        [] => Err(Unknown::None),
        [key] => Ok(open.remove(key).map(|w| w.caller).ok_or(Unknown::None)?),
        _ => {
            for key in &keys {
                open.remove(key);
            }
            Err(Unknown::Several)
        }
    }
}

/// The call `call_id` of `session` ended in `spawn` (a result, an error, a
/// refusal): its window, if still open, goes.
pub fn close_call(spawn: &str, session: &str, call_id: &str) {
    windows().remove(&(spawn.to_string(), session.to_string(), call_id.to_string()));
}

/// Every window of `spawn` goes (its runtime ended).
pub fn close_spawn(spawn: &str) {
    windows().retain(|(owner, _, _), _| owner != spawn);
}

/// Every window of run `run_id` goes (the run's runtime is gone).
pub fn close_run(run_id: &str) {
    windows().retain(|_, window| window.caller.run_id != run_id);
}

/// How many windows `spawn` holds open (tests).
#[cfg(test)]
pub(crate) fn open_count(spawn: &str) -> usize {
    windows().keys().filter(|key| key.0 == spawn).count()
}

/// What a plugin's `/guard/check` body says of the call.
#[derive(serde::Deserialize)]
struct Check {
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    tool_call_id: String,
    /// The hash of the question, computed by the plugin from the call's
    /// own arguments (`oracle_print` in `subrosa_code_guards.py`).
    #[serde(default)]
    args_sha256: String,
}

/// A call's check passed through the service: when it is the oracle's, its
/// window opens for `run_id`, the spawn that reported it, the lineage and
/// the print of its question.
pub fn note_check(body: &[u8], run_id: Option<&str>, lineage: &[String], spawn: Option<&str>) {
    let Ok(check) = serde_json::from_slice::<Check>(body) else {
        return;
    };
    if check.tool_name != TOOL {
        return;
    }
    if let (Some(run_id), Some(spawn)) = (run_id, spawn) {
        open(
            spawn,
            &check.tool_call_id,
            Caller {
                run_id: run_id.to_string(),
                lineage: lineage.to_vec(),
            },
            &check.args_sha256,
        );
    }
}
