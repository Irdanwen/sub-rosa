//! A permission Claude Code asks for, judged by the app (lot C4.3).
//!
//! Every tool asks (`settings::ASKED_TOOLS`), so each call reaches here as
//! `session/request_permission`. What it asks is mapped onto the question
//! the code rules already answer for Hermes (`rules::Ask`, lot C3.1): a
//! shell command is `terminal`, a read `read_file`, an edit `patch`, a
//! write `write_file`, a search `search_files`. The rules' answer (they
//! read the folder's trust, lot C3.2) and the project's `PreToolUse` hooks
//! (lot C3.4) are then combined into ONE action, where refusing wins over
//! asking, which wins over allowing ([`combine`]).
//!
//! A tool not on the closed lists below is refused: a new tool of a new
//! version is denied until it is named here (fails closed). Asking
//! nothing of the rules is reserved to [`INTERNAL_TOOLS`], an exact list of
//! tools that only touch the engine's own state.

use serde_json::{json, Value};

use crate::code::rules::Action;

/// Tools that change nothing outside the engine's own state: allowed
/// without a rule, by exact name.
pub const INTERNAL_TOOLS: &[&str] = &["TodoWrite", "Task", "Agent", "BashOutput"];

/// What the client makes of one request.
#[derive(Clone, Debug, PartialEq)]
pub enum Classified {
    /// Judged by the code rules, as this question.
    Ruled(Box<RuledCall>),
    /// One of [`INTERNAL_TOOLS`].
    Internal,
    /// Refused by name, with the reason the engine reads.
    Refused(String),
}

/// A call the rules judge.
#[derive(Clone, Debug, PartialEq)]
pub struct RuledCall {
    /// The rules' tool name (`terminal`, `read_file`, `patch`, ...).
    pub rules_tool: &'static str,
    pub command: Option<String>,
    pub paths: Vec<String>,
    /// `search_files`: `files` for a search of names.
    pub target: Option<String>,
    /// `patch`: `replace` (one file, old and new text).
    pub patch_mode: Option<String>,
}

/// The tool's name as the request says it: the adapter's
/// `_meta.claudeCode.toolName`, set only for a subagent's call or an MCP
/// tool; the client otherwise reads it from the call's announcement
/// (`tool_call`, `updates::Translator::call_name`). None: refused.
#[must_use]
pub fn tool_name(params: &Value) -> Option<String> {
    params
        .pointer("/toolCall/_meta/claudeCode/toolName")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The call's input, as the engine sent it.
#[must_use]
pub fn raw_input(params: &Value) -> Value {
    params
        .pointer("/toolCall/rawInput")
        .cloned()
        .unwrap_or(Value::Null)
}

fn absolute(path: &str, cwd: &std::path::Path) -> String {
    let given = std::path::Path::new(path);
    if given.is_absolute() {
        path.to_string()
    } else {
        cwd.join(given).to_string_lossy().into_owned()
    }
}

fn text(input: &Value, key: &str) -> Option<String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

/// Maps one request onto the rules' question.
#[must_use]
pub fn classify(tool: Option<&str>, input: &Value, cwd: &std::path::Path) -> Classified {
    let Some(tool) = tool else {
        return Classified::Refused("Sub Rosa could not tell which tool this is.".into());
    };
    if INTERNAL_TOOLS.contains(&tool) {
        return Classified::Internal;
    }
    let cwd_text = cwd.to_string_lossy().into_owned();
    let path_of = |key: &str| text(input, key).map(|path| absolute(&path, cwd));
    let ruled = |rules_tool, command, paths, target, patch_mode| {
        Classified::Ruled(Box::new(RuledCall {
            rules_tool,
            command,
            paths,
            target,
            patch_mode,
        }))
    };
    match tool {
        "Bash" => match text(input, "command") {
            Some(command) => ruled("terminal", Some(command), Vec::new(), None, None),
            None => Classified::Refused("A shell call without a command.".into()),
        },
        "Read" => match path_of("file_path") {
            Some(path) => ruled("read_file", None, vec![path], None, None),
            None => Classified::Refused("A read without a file.".into()),
        },
        "Edit" | "MultiEdit" => match path_of("file_path") {
            Some(path) => ruled("patch", None, vec![path], None, Some("replace".into())),
            None => Classified::Refused("An edit without a file.".into()),
        },
        "Write" => match path_of("file_path") {
            Some(path) => ruled("write_file", None, vec![path], None, None),
            None => Classified::Refused("A write without a file.".into()),
        },
        "NotebookEdit" => match path_of("notebook_path") {
            Some(path) => ruled("write_file", None, vec![path], None, None),
            None => Classified::Refused("A notebook edit without a file.".into()),
        },
        "Glob" | "LS" => ruled(
            "search_files",
            None,
            vec![path_of("path").unwrap_or_else(|| cwd_text.clone())],
            Some("files".into()),
            None,
        ),
        "Grep" => ruled(
            "search_files",
            None,
            vec![path_of("path").unwrap_or(cwd_text)],
            None,
            None,
        ),
        "KillShell" | "KillBash" => Classified::Refused(
            "Stopping a background shell is not offered in this run; let it end.".into(),
        ),
        "WebFetch" | "WebSearch" => Classified::Refused(
            "This run reaches the network only through its own filter; fetching for the model is not offered.".into(),
        ),
        "ExitPlanMode" => Classified::Refused(
            "This run is in build mode; there is no plan mode to leave.".into(),
        ),
        other => Classified::Refused(format!(
            "Sub Rosa does not know the tool `{}`, so it is refused.",
            other.chars().take(80).collect::<String>()
        )),
    }
}

/// The rules' question for a ruled call.
#[must_use]
pub fn ask_of(call: &RuledCall, session_id: &str, cwd: &std::path::Path, model: &str) -> Value {
    json!({
        "session_id": session_id,
        "tool_name": call.rules_tool,
        "command": call.command,
        "workdir": cwd.to_string_lossy(),
        "cwd": cwd.to_string_lossy(),
        "paths": call.paths,
        "target": call.target,
        "patch_mode": call.patch_mode,
        "model": model,
    })
}

/// An action read from an answer (`action`); anything else refuses.
#[must_use]
pub fn action_of(answer: &Value) -> Action {
    answer
        .get("action")
        .and_then(Value::as_str)
        .and_then(Action::parse)
        .unwrap_or(Action::Deny)
}

/// One action from several: refusing wins over asking, which wins over
/// allowing. No answer at all refuses.
#[must_use]
pub fn combine(actions: &[Action]) -> Action {
    if actions.is_empty() || actions.contains(&Action::Deny) {
        Action::Deny
    } else if actions.contains(&Action::Ask) {
        Action::Ask
    } else {
        Action::Allow
    }
}

/// The option the client picks: `allow_once` to allow, `reject_once` to
/// refuse. Never an `always` option (a lasting rule would be the engine's,
/// read by nobody here), never one that changes the mode. `None` when the
/// engine offered no such option: the request is then cancelled, which
/// the adapter reads as a refusal.
#[must_use]
pub fn pick_option(params: &Value, allow: bool) -> Option<String> {
    let wanted = if allow { "allow_once" } else { "reject_once" };
    params
        .get("options")
        .and_then(Value::as_array)?
        .iter()
        .find(|option| option.get("kind").and_then(Value::as_str) == Some(wanted))
        .and_then(|option| option.get("optionId").and_then(Value::as_str))
        .map(str::to_string)
}

/// The answer to `session/request_permission`.
#[must_use]
pub fn outcome(option: Option<String>) -> Value {
    match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "permission_tests.rs"]
mod tests;
