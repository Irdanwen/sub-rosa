//! Who is asking the oracle (lot C8.6, the security review of its first
//! commit). A folder names no run, and a folder token names no caller: the
//! call's identity is the one the runtime's plugin reported when the call
//! BEGAN (`/guard/check`, which every tool call passes), bound to the spawn
//! whose token reported it. The tools' route accepts a call only from the
//! same spawn, finding exactly one open window of it, and consumes it. No
//! window, several windows, a window of another spawn: refused with its
//! cause, nothing is asked and nothing is charged.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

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

struct Window {
    caller: Caller,
    at: Instant,
}

static WINDOWS: LazyLock<Mutex<HashMap<(String, String), Window>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn windows() -> std::sync::MutexGuard<'static, HashMap<(String, String), Window>> {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why no caller is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// No window of this spawn is open.
    None,
    /// Several are: which call is asking cannot be told.
    Several,
}

/// The plugin of `spawn` began the call `call_id` of the oracle for `caller`.
/// Refused (false), never overwriting: a key already open, or the spawn's
/// bound reached.
pub fn open(spawn: &str, call_id: &str, caller: Caller) -> bool {
    if spawn.is_empty() || call_id.is_empty() || caller.run_id.is_empty() {
        return false;
    }
    let mut open = windows();
    open.retain(|_, window| window.at.elapsed() < LIFE);
    let key = (spawn.to_string(), call_id.to_string());
    if open.contains_key(&key)
        || open.keys().filter(|(owner, _)| owner == spawn).count() >= MAX_PER_SPAWN
    {
        return false;
    }
    open.insert(
        key,
        Window {
            caller,
            at: Instant::now(),
        },
    );
    true
}

/// The caller of the one open window of `spawn`, consumed. Nothing is
/// consumed when it cannot be told.
pub fn take(spawn: &str) -> Result<Caller, Unknown> {
    let mut open = windows();
    open.retain(|_, window| window.at.elapsed() < LIFE);
    let keys: Vec<(String, String)> = open
        .keys()
        .filter(|(owner, _)| owner == spawn)
        .cloned()
        .collect();
    match keys.as_slice() {
        [] => Err(Unknown::None),
        [key] => Ok(open.remove(key).map(|w| w.caller).ok_or(Unknown::None)?),
        _ => Err(Unknown::Several),
    }
}

/// Every window of `spawn` goes (its runtime ended).
pub fn close_spawn(spawn: &str) {
    windows().retain(|(owner, _), _| owner != spawn);
}

/// What a plugin's `/guard/check` body says of the call.
#[derive(serde::Deserialize)]
struct Check {
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    tool_call_id: String,
}

/// A call's check passed through the service: when it is the oracle's, its
/// window opens for `run_id`, the spawn that reported it and the lineage.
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
        );
    }
}
