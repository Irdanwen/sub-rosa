//! What the ACP engine decides, without a process or a pipe (lot C8.7,
//! ADR-0142): the capabilities it declares, the folder's trust, the modes,
//! the lines it forwards and the approvals it relays. Pure, so each rule
//! is a test and a mutant.

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use crate::code::trust;

/// How long the runtime's ACP adapter waits for an approval before it
/// refuses by itself, saying nothing (`make_approval_callback(...,
/// timeout=60.0)` and `make_acp_edit_approval_requester(..., timeout=60.0)`
/// in Hermes 0.19, not configurable: docs/hermes-code-surface.md, 8).
pub const ADAPTER_APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

/// How long the engine waits for the editor's answer to an approval
/// before it refuses itself, out loud, well before the adapter's silent
/// refusal ([`ADAPTER_APPROVAL_TIMEOUT`]).
pub const APPROVAL_DEADLINE: Duration = Duration::from_secs(45);

// The engine always answers first.
const _: () = assert!(APPROVAL_DEADLINE.as_secs() + 10 <= ADAPTER_APPROVAL_TIMEOUT.as_secs());

/// How long a session's process may take to answer `initialize` and
/// `session/new` (its backend and its runtime start first).
pub const HANDSHAKE: Duration = Duration::from_secs(180);

/// The options of an approval the editor is shown, by id: once, or no. A
/// closed list: "for this session" and "always" are the app's to keep
/// (ADR-0126, third addendum), never an editor's.
pub const FORWARDED_OPTIONS: &[&str] = &["allow_once", "deny"];

/// The refusal the engine answers the runtime with.
pub const DENY_OPTION: &str = "deny";

/// The only mode an editor session has: the runtime asks before each
/// edit. Auto mode (lot C8.1) and the adapter's own "accept edits" and
/// "don't ask" are off in ACP.
pub const DEFAULT_MODE: &str = "default";

/// What the runtime's ACP adapter does not carry, by id, and what the
/// person loses, in their language
/// (docs/hermes-code-surface.md, 8). Said in `initialize`.
#[must_use]
pub fn lost() -> Vec<(&'static str, String)> {
    vec![
        ("clarify", crate::tr!("The agent cannot ask you a question in the middle of a turn.")),
        ("sudo", crate::tr!("No command that needs your password can run.")),
        ("secret", crate::tr!("The agent cannot ask you for a secret.")),
        ("subagents", crate::tr!("Work delegated to a subagent is not shown step by step.")),
        ("compress", crate::tr!("The conversation cannot be compressed from the editor.")),
        ("branch", crate::tr!("A conversation cannot be branched or undone.")),
        ("background", crate::tr!("A background command does not wake the agent when it ends.")),
        ("load_session", crate::tr!("A session ends with its editor tab: it cannot be loaded, resumed, listed or forked.")),
        ("mcp_servers", crate::tr!("MCP servers the editor offers are not started: Sub Rosa's own tools only.")),
    ]
}

/// The label of a session without the OS sandbox (Windows, or Seatbelt
/// missing), in the person's language.
#[must_use]
pub fn sandbox_label(sandboxed: bool) -> String {
    if sandboxed {
        crate::tr!("Sandboxed")
    } else {
        crate::tr!("No sandbox")
    }
}

/// The answer to the editor's `initialize`.
#[must_use]
pub fn initialize_result(sandboxed: bool) -> Value {
    let lost: Vec<Value> = lost()
        .into_iter()
        .map(|(id, what)| json!({"id": id, "what": what}))
        .collect();
    json!({
        "protocolVersion": crate::code::acp::PROTOCOL_VERSION,
        "agentInfo": {
            "name": "subrosa-code",
            "title": "Sub Rosa",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "agentCapabilities": {
            "loadSession": false,
            "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true},
            "mcpCapabilities": {"http": false, "sse": false},
        },
        "authMethods": [],
        "_meta": {
            "subrosa": {
                "oneSessionPerProcess": true,
                "sandboxed": sandboxed,
                "sandboxLabel": sandbox_label(sandboxed),
                "autoMode": "off",
                "approvalDeadlineSeconds": APPROVAL_DEADLINE.as_secs(),
                "projectTrust": crate::tr!("Approve a folder in Sub Rosa or with `subrosa-code trust`. An approval is never given from the editor."),
                "lost": lost,
            }
        }
    })
}

/// Where the folder stands, from the CLI's own answers alone: the file
/// the person writes with `subrosa-code trust` (or `run --trust-folder`),
/// outside any jail. Nothing an editor sends is read.
#[must_use]
pub fn folder_state(dir: &Path, cli_store: &Path) -> trust::State {
    trust::status_with(dir, Some(cli_store)).state
}

/// Whether the session keeps the folder read-only: anything but trusted.
#[must_use]
pub fn read_only(state: trust::State) -> bool {
    state != trust::State::Trusted
}

/// Why a session cannot open, if it cannot: without the sandbox nothing
/// keeps a folder not trusted read-only.
#[must_use]
pub fn refusal_without_sandbox(read_only: bool, sandboxed: bool) -> Option<String> {
    (read_only && !sandboxed).then(|| {
        crate::tr!("This folder is not approved, and without the sandbox Sub Rosa cannot keep it read-only. Approve it in Sub Rosa or with `subrosa-code trust`, then open the session again.")
    })
}

/// The sentences the editor reads when its session opens: read-only, and
/// without the sandbox.
#[must_use]
pub fn opening_notes(read_only: bool, sandboxed: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if read_only {
        notes.push(crate::tr!("This folder is not approved in Sub Rosa, so this session is read-only: the agent can read and answer, and every write is refused. Approve the folder in Sub Rosa or with `subrosa-code trust <folder>`. An approval is never given from the editor."));
    }
    if !sandboxed {
        notes.push(crate::tr!("No sandbox: the agent's commands run with your rights. Each command the rules ask about waits for your answer here."));
    }
    notes
}

/// The answer to `session/new`, for the editor's session `id`: one mode,
/// and what the session is.
#[must_use]
pub fn new_session_result(id: &str, read_only: bool, sandboxed: bool) -> Value {
    json!({
        "sessionId": id,
        "modes": {
            "currentModeId": DEFAULT_MODE,
            "availableModes": [{
                "id": DEFAULT_MODE,
                "name": crate::tr!("Ask before edits"),
                "description": crate::tr!("Auto mode is off in editors: every edit and every command the rules ask about waits for your answer."),
            }],
        },
        "_meta": {"subrosa": {
            "readOnly": read_only,
            "sandboxed": sandboxed,
            "sandboxLabel": sandbox_label(sandboxed),
            "autoMode": "off",
        }},
    })
}

/// Why a mode or setting request is refused, if it is: any mode but the
/// default (auto mode is off in ACP), and any setting or model change (the
/// model is the one the engine was started with).
#[must_use]
pub fn setting_refusal(method: &str, params: &Value) -> Option<String> {
    match method {
        "session/set_mode" => (params.get("modeId").and_then(Value::as_str) != Some(DEFAULT_MODE))
            .then(|| crate::tr!("Auto mode is off in editors: Sub Rosa asks before each edit.")),
        "session/set_config_option" | "session/set_model" => Some(crate::tr!(
            "This setting is chosen when the engine starts, not from the editor."
        )),
        _ => None,
    }
}

/// The methods an editor may call that the engine does not serve, each
/// refused with a sentence.
pub const UNSERVED: &[&str] = &[
    "session/load",
    "session/resume",
    "session/fork",
    "session/list",
];

/// The `session/prompt` the runtime is sent: its session's id and the
/// prompt, nothing else (a closed list). `None` when there is no prompt.
#[must_use]
pub fn child_prompt(child_session: &str, params: &Value) -> Option<Value> {
    let prompt = params.get("prompt")?.as_array()?;
    Some(json!({"sessionId": child_session, "prompt": prompt}))
}

/// The `session/new` the runtime is sent: the folder the engine checked,
/// no MCP server of the editor's.
#[must_use]
pub fn child_new_session(dir: &Path) -> Value {
    json!({"cwd": dir.to_string_lossy(), "mcpServers": []})
}

/// Whether a line of the runtime speaks for its own session: its
/// `sessionId` is exactly the one it was given.
#[must_use]
pub fn speaks_for(params: &Value, child_session: &str) -> bool {
    params.get("sessionId").and_then(Value::as_str) == Some(child_session)
}

/// The same params, said of the editor's session `id`.
#[must_use]
pub fn as_editor_session(params: &Value, id: &str) -> Value {
    let mut params = params.clone();
    if let Some(object) = params.as_object_mut() {
        object.insert("sessionId".into(), json!(id));
    }
    params
}

/// Whether a `session/update` may reach the editor: a mode change to
/// anything but the default never does.
#[must_use]
pub fn update_relayed(params: &Value) -> bool {
    let update = params.get("update").unwrap_or(&Value::Null);
    if update.get("sessionUpdate").and_then(Value::as_str) == Some("current_mode_update") {
        return update.get("currentModeId").and_then(Value::as_str) == Some(DEFAULT_MODE);
    }
    true
}

/// The approval the editor is asked, for its session `id`, and the option
/// ids it may answer: [`FORWARDED_OPTIONS`] alone. `None` when the request
/// offers none of them, or no way to refuse (it is then refused at once).
#[must_use]
pub fn editor_permission(params: &Value, id: &str) -> Option<(Value, Vec<String>)> {
    let options: Vec<Value> = params
        .get("options")?
        .as_array()?
        .iter()
        .filter(|option| {
            option
                .get("optionId")
                .and_then(Value::as_str)
                .is_some_and(|option_id| FORWARDED_OPTIONS.contains(&option_id))
        })
        .cloned()
        .collect();
    let allowed: Vec<String> = options
        .iter()
        .filter_map(|option| option.get("optionId")?.as_str().map(str::to_string))
        .collect();
    if !allowed.iter().any(|option| option == DENY_OPTION) || allowed.len() < 2 {
        return None;
    }
    let mut asked = as_editor_session(params, id);
    asked["options"] = Value::Array(options);
    if let Some(blocks) = asked
        .pointer_mut("/toolCall/content")
        .and_then(Value::as_array_mut)
    {
        for block in blocks {
            if let Some(text) = block.pointer_mut("/content/text") {
                if let Some(readable) = text.as_str().and_then(readable_card) {
                    *text = Value::String(readable);
                }
            }
        }
    }
    // The runtime's raw input repeats the card in its description.
    if let Some(raw) = asked
        .pointer_mut("/toolCall/rawInput")
        .and_then(Value::as_object_mut)
    {
        for value in raw.values_mut() {
            if let Some(readable) = value.as_str().and_then(readable_card) {
                *value = Value::String(readable);
            }
        }
    }
    if let Some(title) = asked.pointer_mut("/toolCall/title") {
        if let Some(readable) = title.as_str().and_then(readable_card) {
            *title = Value::String(readable.lines().next().unwrap_or_default().to_string());
        }
    }
    Some((asked, allowed))
}

/// The plugin's approval codes (`RULE_APPROVAL_CODE` and `APPROVAL_CODE`
/// in `src-tauri/src/hermes/subrosa_code.py`), read by the app's cards
/// (`src/lib/code/rule-approval.ts`, `check-approval.ts`).
const RULE_CODE: &str = "subrosa-rule-approval ";
const CHECK_CODE: &str = "subrosa-check-approval ";

/// What an editor shows of one of the plugin's approval cards: a sentence
/// and what the call runs, rather than its code and JSON. `None` for any
/// other text, left as it is.
#[must_use]
pub fn readable_card(text: &str) -> Option<String> {
    let (sentence, rest) =
        if let Some(rest) = text.find(RULE_CODE).map(|at| &text[at + RULE_CODE.len()..]) {
            (crate::tr!("Sub Rosa's rules ask before this call."), rest)
        } else if let Some(rest) = text
            .find(CHECK_CODE)
            .map(|at| &text[at + CHECK_CODE.len()..])
        {
            (crate::tr!("Sub Rosa asks before running this check."), rest)
        } else {
            return None;
        };
    let mut out = sentence;
    // The card is the first JSON value; the runtime may add its own words
    // after it (the title is `<card>: <tool> (plugin approval rule)`).
    match serde_json::Deserializer::from_str(rest.trim_start())
        .into_iter::<Value>()
        .next()
    {
        Some(Ok(card)) => {
            let tool = card.get("tool").and_then(Value::as_str).unwrap_or_default();
            if let Some(command) = card.get("command").and_then(Value::as_str) {
                out.push_str(&format!(
                    "\n$ {}",
                    command.chars().take(2000).collect::<String>()
                ));
            } else if !tool.is_empty() {
                out.push_str(&format!("\n{tool}"));
            }
            for proposal in card
                .get("proposals")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(subject) = proposal.get("subject").and_then(Value::as_str) {
                    out.push_str(&format!("\n- {subject}"));
                }
            }
        }
        _ => out.push_str(&format!(
            "\n{}",
            rest.chars().take(2000).collect::<String>()
        )),
    }
    Some(out)
}

/// What the runtime is answered for the editor's `answer` to an approval
/// whose options were `allowed`: the option it chose when it is one of
/// them, else a refusal.
#[must_use]
pub fn child_answer(answer: Option<&Value>, allowed: &[String]) -> Value {
    let chosen = answer
        .and_then(|answer| answer.get("outcome"))
        .filter(|outcome| outcome.get("outcome").and_then(Value::as_str) == Some("selected"))
        .and_then(|outcome| outcome.get("optionId"))
        .and_then(Value::as_str)
        .filter(|option| allowed.iter().any(|allowed| allowed == option));
    selected(chosen.unwrap_or(DENY_OPTION))
}

/// The runtime's answer that refuses.
#[must_use]
pub fn child_refusal() -> Value {
    selected(DENY_OPTION)
}

fn selected(option: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option}})
}

/// What the editor reads when the engine refused an approval at its
/// deadline.
#[must_use]
pub fn deadline_note(deadline: Duration) -> String {
    crate::tr!(
        "Sub Rosa refused this request because no answer came within {seconds} seconds. Nothing was changed. Ask again to retry.",
        seconds = deadline.as_secs().max(1)
    )
}

/// What the editor reads when its session's process ended.
#[must_use]
pub fn ended_note() -> String {
    crate::tr!("This session stopped: its Sub Rosa process ended. Your other sessions go on. Open a new session to continue.")
}

/// A `session/update` that shows the editor one of Sub Rosa's sentences.
#[must_use]
pub fn message_update(id: &str, text: &str) -> Value {
    json!({
        "sessionId": id,
        "update": {
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": format!("\n[Sub Rosa] {text}\n")},
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn asked(options: &[&str]) -> Value {
        json!({
            "sessionId": "child",
            "toolCall": {"toolCallId": "t", "title": "subrosa-rule-approval {\"tool\":\"terminal\",\"command\":\"touch ../x\"}: <terminal> (plugin approval rule)",
                "content": [{"type": "content", "content": {"type": "text",
                    "text": "subrosa-rule-approval {\"tool\":\"terminal\",\"command\":\"touch ../x\",\"proposals\":[{\"subject\":\"~/w\"}]}"}}],
                "rawInput": {"command": "<terminal> (plugin approval rule)",
                    "description": "subrosa-rule-approval {\"command\":\"touch ../x\"}"}},
            "options": options.iter().map(|id| json!({"optionId": id, "kind": "x", "name": id})).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn an_approval_offers_once_and_no_and_reads_as_a_sentence() {
        let (shown, allowed) = editor_permission(
            &asked(&[
                "allow_once",
                "allow_session",
                "allow_always",
                "deny",
                "deny_always",
            ]),
            "ed",
        )
        .unwrap();
        assert_eq!(allowed, ["allow_once", "deny"]);
        assert_eq!(shown["sessionId"], "ed");
        // Nothing the editor may show carries the card's code (the fourth
        // walk found it in the raw input).
        assert!(!shown["toolCall"]
            .to_string()
            .contains("subrosa-rule-approval"));
        let text = shown["toolCall"]["content"][0]["content"]["text"]
            .as_str()
            .unwrap();
        assert!(!text.contains("subrosa-rule-approval"));
        assert!(text.contains("$ touch ../x") && text.contains("- ~/w"));
        assert!(!shown["toolCall"]["title"]
            .as_str()
            .unwrap()
            .contains("plugin approval"));
        // No way to refuse, or nothing to say yes to: refused at once.
        assert!(editor_permission(&asked(&["allow_once"]), "ed").is_none());
        assert!(editor_permission(&asked(&["allow_always", "deny"]), "ed").is_none());
        assert_eq!(readable_card("Allow this?"), None);
    }

    #[test]
    fn only_a_chosen_option_that_was_offered_approves() {
        let allowed = vec!["allow_once".to_string(), "deny".to_string()];
        let pick =
            |answer: Value| child_answer(Some(&answer), &allowed)["outcome"]["optionId"].clone();
        assert_eq!(
            pick(json!({"outcome": {"outcome": "selected", "optionId": "allow_once"}})),
            "allow_once"
        );
        assert_eq!(
            pick(json!({"outcome": {"outcome": "selected", "optionId": "allow_always"}})),
            "deny"
        );
        assert_eq!(
            pick(json!({"outcome": {"outcome": "cancelled", "optionId": "allow_once"}})),
            "deny"
        );
        assert_eq!(pick(json!({"approved": true})), "deny");
        assert_eq!(child_answer(None, &allowed)["outcome"]["optionId"], "deny");
    }

    #[test]
    fn no_mode_but_the_default_and_no_setting_from_the_editor() {
        for mode in ["dont_ask", "accept_edits", "auto", ""] {
            assert!(
                setting_refusal("session/set_mode", &json!({"modeId": mode})).is_some(),
                "{mode}"
            );
        }
        assert!(setting_refusal("session/set_mode", &json!({"modeId": "default"})).is_none());
        assert!(setting_refusal("session/set_config_option", &json!({})).is_some());
        assert!(setting_refusal("session/set_model", &json!({})).is_some());
        assert!(!update_relayed(
            &json!({"update": {"sessionUpdate": "current_mode_update", "currentModeId": "dont_ask"}})
        ));
        assert!(update_relayed(
            &json!({"update": {"sessionUpdate": "plan"}})
        ));
        let result = new_session_result("s", true, false);
        assert_eq!(
            result["modes"]["availableModes"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            initialize_result(true)["_meta"]["subrosa"]["autoMode"],
            "off"
        );
    }

    #[test]
    fn a_folder_not_trusted_is_read_only_and_without_the_sandbox_refused() {
        use crate::code::trust::State;
        for state in [
            State::Unknown,
            State::ReadOnly,
            State::Changed,
            State::Incomplete,
        ] {
            assert!(read_only(state));
        }
        assert!(!read_only(State::Trusted));
        assert!(refusal_without_sandbox(true, false).is_some());
        assert!(refusal_without_sandbox(true, true).is_none());
        assert!(refusal_without_sandbox(false, false).is_none());
    }
}
