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
//! Only the tools of the session's closed list (`settings::ENGINE_TOOLS`)
//! are judged; a call of any other name is refused and logged, whatever it
//! is (second pass: the session offers no other, so one that arrives is
//! an engine not doing what it was opened with). Asking nothing of the
//! rules is reserved to [`INTERNAL_TOOLS`], an exact list.

use std::path::Path;

use serde_json::{json, Value};

use crate::code::rules::Action;

/// Tools that change nothing outside the engine's own state: allowed
/// without a rule, by exact name. A subagent's own calls come back here
/// one by one, judged as any other.
pub const INTERNAL_TOOLS: &[&str] = &["Agent"];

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
    /// The folder a command runs in, when the call names one (opencode's
    /// `bash` takes a `workdir`); else the run's folder.
    pub workdir: Option<String>,
    /// Why a path of the call cannot be read with certainty as the engine
    /// reads it: the call then asks, whatever the rules say.
    pub uncertain: Option<String>,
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

/// Each tool's closed schema (Claude Code 2.1.323, `sdk-tools.d.ts`): a
/// key off its list refuses the call, whatever it holds. A key the engine
/// adds in a new version is refused until it is named here.
pub const SCHEMAS: &[(&str, &[&str])] = &[
    (
        "Bash",
        &["command", "timeout", "description", "run_in_background"],
    ),
    ("Read", &["file_path", "offset", "limit", "pages"]),
    ("Write", &["file_path", "content"]),
    (
        "Edit",
        &["file_path", "old_string", "new_string", "replace_all"],
    ),
    (
        "NotebookEdit",
        &[
            "notebook_path",
            "cell_id",
            "new_source",
            "cell_type",
            "edit_mode",
        ],
    ),
    // `mode`, `isolation` and `team_name` are left out: a subagent never
    // runs in another permission mode, a worktree or a team the app did
    // not open.
    (
        "Agent",
        &[
            "description",
            "prompt",
            "subagent_type",
            "model",
            "effort",
            "run_in_background",
            "name",
        ],
    ),
];

/// The keys of `input` off `tool`'s schema; `Err` when the tool has none
/// or the input is not an object.
fn unknown_keys(tool: &str, input: &Value) -> Result<Vec<String>, ()> {
    let schema = SCHEMAS
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, keys)| *keys)
        .ok_or(())?;
    let object = input.as_object().ok_or(())?;
    Ok(object
        .keys()
        .filter(|key| !schema.contains(&key.as_str()))
        .cloned()
        .collect())
}

/// Why a path as written cannot be read the way the engine reads it, if
/// it cannot: `~user` (the rules' resolver takes it for another person's
/// home, the engine for a relative name). `~` and `~/` are the home for
/// both, and `..` folds without the disk for both (the engine's file tools
/// resolve a path as Node's `path.resolve` does).
fn uncertain(raw: &str) -> Option<String> {
    (raw.starts_with('~') && raw != "~" && !raw.starts_with("~/")).then(|| {
        format!(
            "Sub Rosa cannot tell for sure which path `{}` names.",
            raw.chars().take(200).collect::<String>()
        )
    })
}

/// The path as the rules read it: the raw text through their own
/// resolver (`rules::paths::absolute`, the one C3.1 uses for a command's
/// folder), never a second one.
fn resolved(raw: &str, cwd: &Path, home: &Path) -> String {
    crate::code::rules::paths::absolute(raw, cwd, home)
        .to_string_lossy()
        .into_owned()
}

fn text(input: &Value, key: &str) -> Option<String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

/// Maps one request onto the rules' question. `home` is where `~` points.
#[must_use]
pub fn classify(tool: Option<&str>, input: &Value, cwd: &Path, home: &Path) -> Classified {
    let Some(tool) = tool else {
        return Classified::Refused("Sub Rosa could not tell which tool this is.".into());
    };
    if !crate::code::acp::settings::ENGINE_TOOLS.contains(&tool) {
        return Classified::Refused(format!(
            "The tool `{}` is not offered in this run, so it is refused.",
            tool.chars().take(80).collect::<String>()
        ));
    }
    match unknown_keys(tool, input) {
        Ok(unknown) if unknown.is_empty() => {}
        Ok(unknown) => {
            return Classified::Refused(format!(
                "This call carries what Sub Rosa does not know ({}), so it is refused.",
                unknown
                    .iter()
                    .map(|key| key.chars().take(40).collect::<String>())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
        // No schema: the tool is judged by name below (refused unless
        // named), or its input is not an object.
        Err(()) if SCHEMAS.iter().any(|(name, _)| *name == tool) => {
            return Classified::Refused("This call's input is not an object.".into())
        }
        Err(()) => {}
    }
    if INTERNAL_TOOLS.contains(&tool) {
        return Classified::Internal;
    }
    let mut doubt: Option<String> = None;
    let path_of = |key: &str, doubt: &mut Option<String>| {
        text(input, key).map(|raw| {
            if doubt.is_none() {
                *doubt = uncertain(&raw);
            }
            resolved(&raw, cwd, home)
        })
    };
    let ruled = |rules_tool, command, paths, target, patch_mode, uncertain| {
        Classified::Ruled(Box::new(RuledCall {
            rules_tool,
            command,
            paths,
            target,
            patch_mode,
            workdir: None,
            uncertain,
        }))
    };
    match tool {
        "Bash" => match text(input, "command") {
            Some(command) => ruled("terminal", Some(command), Vec::new(), None, None, None),
            None => Classified::Refused("A shell call without a command.".into()),
        },
        "Read" | "Edit" | "Write" | "NotebookEdit" => {
            let key = if tool == "NotebookEdit" {
                "notebook_path"
            } else {
                "file_path"
            };
            let Some(path) = path_of(key, &mut doubt) else {
                return Classified::Refused("A file tool without a file.".into());
            };
            let (rules_tool, patch_mode) = match tool {
                "Read" => ("read_file", None),
                "Edit" => ("patch", Some("replace".to_string())),
                _ => ("write_file", None),
            };
            ruled(rules_tool, None, vec![path], None, patch_mode, doubt)
        }
        // Unreachable: every name of the closed list is matched above.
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
        "workdir": call.workdir.clone().unwrap_or_else(|| cwd.to_string_lossy().into_owned()),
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
