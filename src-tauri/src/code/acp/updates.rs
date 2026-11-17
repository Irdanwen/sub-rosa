//! ACP `session/update` notifications to the neutral code events
//! (ADR-0123: one contract, an adapter per engine). Pure and stateful: the
//! translator remembers each tool call between its start and its end, and
//! the answer's text until the turn ends.

use std::collections::HashMap;
use std::time::Instant;

use serde_json::Value;

use crate::code::event::{
    CodeEvent, LineRange, MessageChannel, TodoItem, TodoStatus, ToolDetail, ToolKind,
};

/// The longest text kept from a tool's output for an event.
const MAX_OUTPUT: usize = 4 * 1024;

struct OpenCall {
    name: String,
    kind: ToolKind,
    detail: ToolDetail,
    started: Instant,
}

/// One session's translator.
#[derive(Default)]
pub struct Translator {
    calls: HashMap<String, OpenCall>,
    /// Each open call's input as last announced whole (opencode sends its
    /// permission requests without it: the client judges the call on this).
    inputs: HashMap<String, Value>,
    answer: String,
    reasoning: String,
    /// The tool's name is the first `title` of its announcement (opencode,
    /// lot C4.4), not Claude Code's `_meta.claudeCode.toolName`.
    names_from_title: bool,
}

fn kind_of(acp_kind: Option<&str>, name: &str) -> ToolKind {
    match (acp_kind, name) {
        (_, "Bash") | (Some("execute"), _) => ToolKind::Shell,
        (_, "Read") | (Some("read"), _) => ToolKind::Read,
        (_, "Edit" | "MultiEdit" | "Write" | "NotebookEdit")
        | (Some("edit" | "delete" | "move"), _) => ToolKind::Edit,
        (_, "Grep" | "Glob" | "LS") | (Some("search"), _) => ToolKind::Search,
        (_, "Task" | "Agent") => ToolKind::Delegate,
        _ => ToolKind::Other,
    }
}

fn detail_of(name: &str, input: &Value, update: &Value) -> ToolDetail {
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .map(|value| value.chars().take(2000).collect::<String>())
    };
    let mut detail = ToolDetail {
        path: text("file_path")
            .or_else(|| text("notebook_path"))
            .or_else(|| text("filePath")),
        command: if name == "Bash" || name == "bash" {
            text("command")
        } else {
            None
        },
        query: if matches!(name, "Grep" | "Glob") {
            text("pattern")
        } else {
            None
        },
        ..ToolDetail::default()
    };
    if detail.path.is_none() {
        detail.path = update
            .pointer("/locations/0/path")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    if let Some(line) = update
        .pointer("/locations/0/line")
        .and_then(Value::as_u64)
        .and_then(|line| u32::try_from(line).ok())
    {
        detail.lines = Some(LineRange {
            start: line,
            end: line,
        });
    }
    detail
}

/// The text a tool's content carries (`content: [{type: "content",
/// content: {type: "text", text}}]`), cut to [`MAX_OUTPUT`].
fn output_of(update: &Value) -> Option<String> {
    let mut out = String::new();
    for item in update.get("content").and_then(Value::as_array)? {
        if let Some(text) = item.pointer("/content/text").and_then(Value::as_str) {
            out.push_str(text);
        }
        if out.len() >= MAX_OUTPUT {
            break;
        }
    }
    let out: String = out.chars().take(MAX_OUTPUT).collect();
    (!out.is_empty()).then_some(out)
}

impl Translator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A translator for an engine that names a call by its announcement's
    /// first `title` (opencode, lot C4.4).
    #[must_use]
    pub fn named_by_title() -> Self {
        Self {
            names_from_title: true,
            ..Self::default()
        }
    }

    /// The input of an open call as its last whole announcement gave it
    /// (an object with at least one key), if any.
    #[must_use]
    pub fn call_input(&self, call_id: &str) -> Option<&Value> {
        self.inputs.get(call_id)
    }

    fn keep_input(&mut self, call_id: &str, update: &Value) {
        if let Some(input) = update
            .get("rawInput")
            .filter(|input| input.as_object().is_some_and(|object| !object.is_empty()))
        {
            self.inputs.insert(call_id.to_string(), input.clone());
        }
    }

    /// The name of an open call (for the timeline's step).
    #[must_use]
    pub fn call_name(&self, call_id: &str) -> Option<&str> {
        self.calls.get(call_id).map(|call| call.name.as_str())
    }

    /// One `session/update`'s `update` object, as events.
    pub fn update(&mut self, update: &Value) -> Vec<CodeEvent> {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "agent_message_chunk" | "agent_thought_chunk" => {
                let Some(text) = update.pointer("/content/text").and_then(Value::as_str) else {
                    return Vec::new();
                };
                let channel = if kind == "agent_message_chunk" {
                    self.answer.push_str(text);
                    MessageChannel::Answer
                } else {
                    self.reasoning.push_str(text);
                    MessageChannel::Reasoning
                };
                vec![CodeEvent::MessageDelta {
                    message_id: None,
                    channel,
                    text: text.to_string(),
                }]
            }
            "tool_call" => self.tool_call(update),
            "tool_call_update" => self.tool_update(update),
            "plan" => vec![CodeEvent::TodoUpdated {
                items: update
                    .get("entries")
                    .and_then(Value::as_array)
                    .map(|entries| {
                        entries
                            .iter()
                            .filter_map(|entry| {
                                Some(TodoItem {
                                    id: None,
                                    content: entry.get("content")?.as_str()?.to_string(),
                                    status: match entry.get("status").and_then(Value::as_str) {
                                        Some("in_progress") => TodoStatus::InProgress,
                                        Some("completed") => TodoStatus::Completed,
                                        _ => TodoStatus::Pending,
                                    },
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            }],
            _ => Vec::new(),
        }
    }

    fn tool_call(&mut self, update: &Value) -> Vec<CodeEvent> {
        let Some(call_id) = update.get("toolCallId").and_then(Value::as_str) else {
            return Vec::new();
        };
        if self.calls.contains_key(call_id) {
            // A call announced again (its input arrived): an update.
            return self.tool_update(update);
        }
        let named = if self.names_from_title {
            update.get("title")
        } else {
            update.pointer("/_meta/claudeCode/toolName")
        };
        let name = named.and_then(Value::as_str).map_or_else(
            || "tool".to_string(),
            |name| name.chars().take(80).collect(),
        );
        self.keep_input(call_id, update);
        let input = update.get("rawInput").cloned().unwrap_or(Value::Null);
        let kind = kind_of(update.get("kind").and_then(Value::as_str), &name);
        let detail = detail_of(&name, &input, update);
        let label = update
            .get("title")
            .and_then(Value::as_str)
            .map(|title| title.chars().take(200).collect());
        self.calls.insert(
            call_id.to_string(),
            OpenCall {
                name: name.clone(),
                kind,
                detail: detail.clone(),
                started: Instant::now(),
            },
        );
        let mut events = vec![CodeEvent::ToolStarted {
            call_id: call_id.to_string(),
            name,
            kind,
            label,
            detail,
        }];
        events.extend(self.ended(call_id, update));
        events
    }

    fn tool_update(&mut self, update: &Value) -> Vec<CodeEvent> {
        let Some(call_id) = update.get("toolCallId").and_then(Value::as_str) else {
            return Vec::new();
        };
        if self.calls.contains_key(call_id) {
            self.keep_input(call_id, update);
        }
        if let (Some(call), Some(input)) = (self.calls.get_mut(call_id), update.get("rawInput")) {
            let fresh = detail_of(&call.name, input, update);
            if !fresh.is_empty() {
                call.detail = fresh;
            }
        }
        self.ended(call_id, update)
    }

    /// The call's end, if this update says it ended.
    fn ended(&mut self, call_id: &str, update: &Value) -> Vec<CodeEvent> {
        let ok = match update.get("status").and_then(Value::as_str) {
            Some("completed") => true,
            Some("failed") => false,
            _ => return Vec::new(),
        };
        let Some(call) = self.calls.remove(call_id) else {
            return Vec::new();
        };
        self.inputs.remove(call_id);
        let output = output_of(update);
        let mut events = Vec::new();
        if call.kind == ToolKind::Shell {
            if let Some(text) = &output {
                events.push(CodeEvent::TerminalOutput {
                    call_id: Some(call_id.to_string()),
                    process_id: None,
                    text: text.clone(),
                    exit_code: None,
                    truncated: text.chars().count() >= MAX_OUTPUT,
                });
            }
        }
        events.push(CodeEvent::ToolCompleted {
            call_id: call_id.to_string(),
            name: call.name,
            kind: call.kind,
            ok,
            detail: call.detail,
            summary: None,
            error: if ok { None } else { output },
            duration_ms: u64::try_from(call.started.elapsed().as_millis()).ok(),
        });
        events
    }

    /// The calls still open (a turn that ended without their end).
    #[must_use]
    pub fn open_calls(&self) -> Vec<String> {
        self.calls.keys().cloned().collect()
    }

    /// The turn's end: its whole answer, once, and the calls it left open
    /// closed as failed.
    pub fn end_turn(&mut self) -> Vec<CodeEvent> {
        let mut events: Vec<CodeEvent> = Vec::new();
        let open: Vec<String> = self.open_calls();
        for call_id in open {
            self.inputs.remove(&call_id);
            if let Some(call) = self.calls.remove(&call_id) {
                events.push(CodeEvent::ToolCompleted {
                    call_id,
                    name: call.name,
                    kind: call.kind,
                    ok: false,
                    detail: call.detail,
                    summary: None,
                    error: Some("The turn ended before this call did.".into()),
                    duration_ms: None,
                });
            }
        }
        let answer = std::mem::take(&mut self.answer);
        self.reasoning.clear();
        if !answer.trim().is_empty() {
            events.push(CodeEvent::MessageCompleted {
                message_id: None,
                text: answer,
                interim: false,
            });
        }
        events
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_call_starts_ends_and_says_what_it_touched() {
        let mut t = Translator::new();
        let started = t.update(&json!({
            "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Edit a.rs",
            "kind": "edit", "status": "pending",
            "rawInput": {"file_path": "/w/a.rs"},
            "_meta": {"claudeCode": {"toolName": "Edit"}},
        }));
        assert!(
            matches!(&started[0], CodeEvent::ToolStarted { name, kind: ToolKind::Edit, detail, .. }
            if name == "Edit" && detail.path.as_deref() == Some("/w/a.rs"))
        );
        assert_eq!(t.call_name("c1"), Some("Edit"));
        let ended = t.update(&json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        }));
        assert!(matches!(
            &ended[0],
            CodeEvent::ToolCompleted { ok: true, .. }
        ));
        assert!(t.open_calls().is_empty());
    }

    #[test]
    fn a_shell_call_reports_its_output_and_a_failure_its_error() {
        let mut t = Translator::new();
        t.update(&json!({"sessionUpdate": "tool_call", "toolCallId": "b",
            "rawInput": {"command": "ls"}, "_meta": {"claudeCode": {"toolName": "Bash"}}}));
        let ended = t.update(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "b",
            "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": "boom"}}]}));
        assert!(matches!(&ended[0], CodeEvent::TerminalOutput { text, .. } if text == "boom"));
        assert!(
            matches!(&ended[1], CodeEvent::ToolCompleted { ok: false, error: Some(e), .. } if e == "boom")
        );
    }

    #[test]
    fn the_answer_is_sealed_once_at_the_end_of_the_turn() {
        let mut t = Translator::new();
        t.update(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hel"}}));
        t.update(&json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}}));
        t.update(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "lo"}}));
        t.update(&json!({"sessionUpdate": "tool_call", "toolCallId": "x", "_meta": {"claudeCode": {"toolName": "Read"}}}));
        let end = t.end_turn();
        assert!(matches!(
            &end[0],
            CodeEvent::ToolCompleted { ok: false, .. }
        ));
        assert!(matches!(&end[1], CodeEvent::MessageCompleted { text, .. } if text == "Hello"));
        assert!(t.end_turn().is_empty());
    }

    /// opencode (lot C4.4): the name is the first title, later titles are
    /// labels; the input kept is the last whole one, and goes with the call.
    #[test]
    fn an_opencode_call_is_named_by_its_first_title_and_keeps_its_input() {
        let mut t = Translator::named_by_title();
        t.update(
            &json!({"sessionUpdate": "tool_call", "toolCallId": "c", "title": "read",
            "kind": "read", "status": "pending", "rawInput": {}}),
        );
        assert_eq!(t.call_name("c"), Some("read"));
        assert_eq!(t.call_input("c"), None);
        t.update(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "title": "hello.txt",
            "status": "in_progress", "rawInput": {"filePath": "hello.txt"}}),
        );
        assert_eq!(t.call_name("c"), Some("read"));
        assert_eq!(t.call_input("c"), Some(&json!({"filePath": "hello.txt"})));
        // An empty input later never replaces a whole one.
        t.update(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "rawInput": {}}));
        assert_eq!(t.call_input("c"), Some(&json!({"filePath": "hello.txt"})));
        t.update(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed"}),
        );
        assert_eq!(t.call_input("c"), None);
        // Claude Code's translator never takes a title for a name.
        let mut claude = Translator::new();
        claude.update(&json!({"sessionUpdate": "tool_call", "toolCallId": "d", "title": "Bash"}));
        assert_eq!(claude.call_name("d"), Some("tool"));
    }

    #[test]
    fn a_plan_is_the_task_list() {
        let mut t = Translator::new();
        let events = t.update(&json!({"sessionUpdate": "plan", "entries": [
            {"content": "a", "status": "completed"}, {"content": "b", "status": "in_progress"}
        ]}));
        assert!(matches!(&events[0], CodeEvent::TodoUpdated { items }
            if items.len() == 2 && items[1].status == TodoStatus::InProgress));
        assert!(t
            .update(&json!({"sessionUpdate": "something_new"}))
            .is_empty());
    }
}
