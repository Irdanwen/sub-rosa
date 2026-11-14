//! The project's hooks (lot C3.4, ADR-0126 addendum "the project's hooks,
//! commands and agents"): five events of the format coding agents already
//! keep in a repository, `.claude/settings.json` and
//! `.claude/settings.local.json`.
//!
//! The app never runs a hook. It answers two questions of the
//! `subrosa_code` plugin, which runs them inside the jailed runtime:
//!
//! - [`plan`]: which commands an event runs. Only from a folder the person
//!   trusts as it is now (`code::trust::granted`), read from the very bytes
//!   the trust's fingerprint hashed; nothing otherwise. An entry Sub Rosa
//!   cannot read is part of the plan, as a hook that cannot run: it fails.
//! - [`judge`]: what the hooks' outcomes decide. Every outcome that is not
//!   a clean exit with a reply Sub Rosa reads in full refuses; and for
//!   `PreToolUse` the answer is never looser than the code rules' own
//!   (`floor`): a hook can refuse or ask about a call the rules allow,
//!   never allow one they ask about or refuse.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::code::rules::Action;
use crate::code::trust::Inventory;

/// The settings files whose hooks run, spelled as the disk answered to
/// them (`Item::known_path`). A closed list.
pub const SETTINGS_FILES: &[&str] = &[".claude/settings.json", ".claude/settings.local.json"];
/// A hook's deadline when its entry names none.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// The longest a hook may run, whatever its entry says.
pub const MAX_TIMEOUT_MS: u64 = 60_000;
/// The most hooks one event runs.
pub const MAX_HOOKS: usize = 16;
/// The most of a hook's output kept for the model.
pub const MAX_CONTEXT: usize = 8 * 1024;

/// The five events (a closed list: any other event of the file is listed
/// by the trust's card and never run).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    Stop,
}

impl Event {
    pub const ALL: [Self; 5] = [
        Self::SessionStart,
        Self::UserPromptSubmit,
        Self::PreToolUse,
        Self::PostToolUse,
        Self::Stop,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::Stop => "Stop",
        }
    }

    /// The event named exactly `name`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == name)
    }

    /// Whether its plain text output (not JSON) is context for the model,
    /// as the format says for these two; for the others it is an answer
    /// Sub Rosa cannot read.
    fn plain_text_is_context(self) -> bool {
        matches!(self, Self::SessionStart | Self::UserPromptSubmit)
    }
}

/// The names a hook's `matcher` may give a runtime tool, by the runtime's
/// name. A closed, exact list: a tool missing here is matched by its own
/// name only. The tools that run something are all `Bash` (the checks'
/// tool included, under each name the plugin's `CHECKS_TOOL` accepts), so a
/// hook that guards the shell guards every way the agent runs a program.
pub const TOOL_NAMES: &[(&str, &[&str])] = &[
    ("terminal", &["Bash"]),
    ("execute_code", &["Bash"]),
    ("process", &["Bash"]),
    ("read_file", &["Read"]),
    ("write_file", &["Write"]),
    ("patch", &["Edit", "MultiEdit"]),
    ("search_files", &["Grep", "Glob"]),
    ("web_search", &["WebSearch"]),
    ("web_extract", &["WebFetch"]),
    ("todo", &["TodoWrite"]),
    // The checks' tool runs a program of the project (lot C1.5): a hook
    // that guards the shell guards it too, by every name the runtime gives
    // it (`CHECKS_TOOL` in the plugin, the two servers that serve it).
    ("mcp__subrosa_checks__run_checks", &["Bash"]),
    ("mcp_subrosa_checks_run_checks", &["Bash"]),
    ("mcp__subrosa_checks_run_checks", &["Bash"]),
    ("mcp_subrosa_checks__run_checks", &["Bash"]),
    ("mcp__subrosa_code__run_checks", &["Bash"]),
    ("mcp_subrosa_code_run_checks", &["Bash"]),
    ("mcp__subrosa_code_run_checks", &["Bash"]),
    ("mcp_subrosa_code__run_checks", &["Bash"]),
    ("delegate_task", &["Task", "Agent"]),
];

/// Every name a matcher is tried against for the runtime's `tool`: its
/// own, then the format's.
#[must_use]
pub fn names_of(tool: &str) -> Vec<&str> {
    let mut names = vec![tool];
    if let Some((_, aliases)) = TOOL_NAMES.iter().find(|(name, _)| *name == tool) {
        names.extend(aliases.iter().copied());
    }
    names
}

/// The format's name for `tool`, what a hook reads in `tool_name`.
#[must_use]
pub fn shown_name(tool: &str) -> &str {
    TOOL_NAMES
        .iter()
        .find(|(name, _)| *name == tool)
        .and_then(|(_, aliases)| aliases.first().copied())
        .unwrap_or(tool)
}

/// Whether a hook whose `matcher` is this runs for `subject` (a tool for
/// the tool events, `startup` for `SessionStart`). It fails closed: no
/// matcher, an empty one, `*`, or one that is not a pattern Sub Rosa can
/// compile runs the hook.
#[must_use]
pub fn matches(matcher: Option<&str>, subjects: &[&str]) -> bool {
    let Some(matcher) = matcher
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "*")
    else {
        return true;
    };
    let Ok(pattern) = regex::Regex::new(&format!("^(?:{matcher})$")) else {
        return true;
    };
    subjects.iter().any(|subject| pattern.is_match(subject))
}

/// One command an event runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hook {
    /// The command, run by `/bin/sh -c` in the project folder. `None` for
    /// an entry Sub Rosa cannot read: it is run as a hook that failed.
    pub command: Option<String>,
    pub timeout_ms: u64,
    /// Where it comes from (the settings file and the event), for the
    /// model's message.
    pub source: String,
}

/// What an event runs in a trusted folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub hooks: Vec<Hook>,
}

fn broken(source: &str, why: &str) -> Hook {
    Hook {
        command: None,
        timeout_ms: 0,
        source: format!("{source} ({why})"),
    }
}

/// The hooks `event` runs for `tool` in the trusted folder whose inventory
/// is `granted`, read from the bytes it hashed.
#[must_use]
pub fn plan(granted: &Inventory, event: Event, tool: Option<&str>) -> Plan {
    let mut hooks = Vec::new();
    for item in &granted.items {
        let Some(known) = item.known_path.as_deref() else {
            continue;
        };
        if !SETTINGS_FILES.contains(&known) {
            continue;
        }
        let source = format!("{} {}", item.path, event.as_str());
        let Some(bytes) = granted.bytes(&item.path) else {
            hooks.push(broken(&source, "not read"));
            continue;
        };
        hooks.extend(plan_file(bytes, event, tool, &source));
    }
    if hooks.len() > MAX_HOOKS {
        hooks.truncate(MAX_HOOKS);
        hooks.push(broken("", "more hooks than Sub Rosa runs for one event"));
    }
    Plan { hooks }
}

/// The hooks one settings file gives `event`.
fn plan_file(bytes: &[u8], event: Event, tool: Option<&str>, source: &str) -> Vec<Hook> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return vec![broken(source, "the file is not JSON Sub Rosa can read")];
    };
    let Some(all) = value.get("hooks") else {
        return Vec::new();
    };
    let Some(all) = all.as_object() else {
        return vec![broken(source, "its hooks are not a map of events")];
    };
    let Some(groups) = all.get(event.as_str()) else {
        return Vec::new();
    };
    let Some(groups) = groups.as_array() else {
        return vec![broken(source, "the event is not a list")];
    };
    let subjects: Vec<&str> = match event {
        Event::PreToolUse | Event::PostToolUse => names_of(tool.unwrap_or("")),
        Event::SessionStart => vec!["startup"],
        Event::UserPromptSubmit | Event::Stop => Vec::new(),
    };
    let mut out = Vec::new();
    for group in groups {
        let Some(group) = group.as_object() else {
            out.push(broken(source, "an entry is not an object"));
            continue;
        };
        let matcher = match group.get("matcher") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(text)) => Some(text.as_str()),
            Some(_) => {
                out.push(broken(source, "a matcher is not text"));
                continue;
            }
        };
        let selected = subjects.is_empty() || matches(matcher, &subjects);
        if !selected {
            continue;
        }
        let Some(list) = group.get("hooks").and_then(serde_json::Value::as_array) else {
            out.push(broken(source, "an entry has no list of hooks"));
            continue;
        };
        for hook in list {
            out.push(read_hook(hook, source));
        }
    }
    out
}

fn read_hook(hook: &serde_json::Value, source: &str) -> Hook {
    let Some(hook) = hook.as_object() else {
        return broken(source, "a hook is not an object");
    };
    if hook.get("type").and_then(serde_json::Value::as_str) != Some("command") {
        return broken(source, "a hook that is not a command");
    }
    let Some(command) = hook
        .get("command")
        .and_then(serde_json::Value::as_str)
        .filter(|command| !command.trim().is_empty())
    else {
        return broken(source, "a hook without a command");
    };
    let timeout_ms = match hook.get("timeout") {
        None | Some(serde_json::Value::Null) => DEFAULT_TIMEOUT_MS,
        Some(value) => match value.as_f64() {
            Some(seconds) if seconds.is_finite() && seconds > 0.0 => {
                ((seconds * 1000.0) as u64).clamp(1, MAX_TIMEOUT_MS)
            }
            _ => return broken(source, "a timeout that is not a number of seconds"),
        },
    };
    Hook {
        command: Some(command.to_string()),
        timeout_ms,
        source: source.to_string(),
    }
}

/// How a hook ended, as the plugin saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Outcome {
    /// It started.
    #[serde(default)]
    pub ran: bool,
    /// Its exit code; `None` when it was killed (its deadline, a signal).
    #[serde(default)]
    pub exit: Option<i32>,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub source: String,
    /// It wrote more than the app reads (`jailed_run::MAX_READ`): stopped.
    #[serde(default)]
    pub overflowed: bool,
    /// Something of its run could not be stopped at its end.
    #[serde(default)]
    pub survived: bool,
}

/// What the hooks of an event decide.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Verdict {
    /// For `PreToolUse`, the call's answer, never looser than the rules'.
    /// For the other events, `deny` when a hook refused or failed: the
    /// plugin blocks the turn's calls, or tells the model (a tool's result,
    /// the end of a turn).
    pub action: &'static str,
    /// Why, for the model, when a hook refused, asked or failed.
    pub reason: Option<String>,
    /// What the hooks add to the model's context.
    pub context: Option<String>,
    /// For a `PreToolUse` that asks: the hooks' own words
    /// (`permissionDecisionReason`), shown on the card inside a translated
    /// sentence; never a sentence of the app's.
    pub detail: Option<String>,
}

/// The words a hook gave with its "ask", as written.
fn ask_words(outcome: &Outcome) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(outcome.stdout.trim()).ok()?;
    value
        .get("hookSpecificOutput")?
        .get("permissionDecisionReason")?
        .as_str()
        .map(cut)
        .filter(|text| !text.is_empty())
}

/// How strict an answer is.
#[must_use]
pub fn rank(action: Action) -> u8 {
    match action {
        Action::Allow => 0,
        Action::Ask => 1,
        Action::Deny => 2,
    }
}

fn stricter(a: Action, b: Action) -> Action {
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

fn cut(text: &str) -> String {
    let text = text.trim();
    if text.len() <= MAX_CONTEXT {
        return text.to_string();
    }
    let mut end = MAX_CONTEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The keys of a hook's JSON reply Sub Rosa reads; any other key refuses
/// (a closed list: a field Sub Rosa does not apply never counts as none).
const REPLY_KEYS: &[&str] = &[
    "continue",
    "stopReason",
    "suppressOutput",
    "systemMessage",
    "decision",
    "reason",
    "hookSpecificOutput",
];
const SPECIFIC_KEYS: &[&str] = &[
    "hookEventName",
    "permissionDecision",
    "permissionDecisionReason",
    "additionalContext",
];

/// One hook's answer: its action, why, and its context.
fn one(event: Event, outcome: &Outcome) -> (Action, Option<String>, Option<String>) {
    let source = if outcome.source.is_empty() {
        "a hook of the project".to_string()
    } else {
        format!("the project's hook ({})", outcome.source)
    };
    let refuse = |why: String| (Action::Deny, Some(why), None);
    if !outcome.ran {
        return refuse(format!("{source} could not run."));
    }
    // Whatever it answered: what it left running, or wrote past the bound,
    // refuses (a hook killed never counts as an allow).
    if outcome.survived {
        return refuse(format!("{source} left a process Sub Rosa could not stop."));
    }
    if outcome.overflowed {
        return refuse(format!(
            "{source} wrote more than Sub Rosa reads and was stopped."
        ));
    }
    if outcome.timed_out {
        return refuse(format!(
            "{source} did not finish before its deadline and was stopped."
        ));
    }
    let Some(code) = outcome.exit else {
        return refuse(format!("{source} was stopped before it finished."));
    };
    if code == 2 {
        let said = cut(&outcome.stderr);
        return refuse(if said.is_empty() {
            format!("{source} refused (exit code 2).")
        } else {
            format!("{source} refused: {said}")
        });
    }
    if code != 0 {
        let said = cut(&outcome.stderr);
        return refuse(format!(
            "{source} failed (exit code {code}){}{said}",
            if said.is_empty() { "." } else { ": " }
        ));
    }
    let stdout = outcome.stdout.trim();
    if stdout.is_empty() {
        return (Action::Allow, None, None);
    }
    if !stdout.starts_with('{') {
        if event.plain_text_is_context() {
            return (Action::Allow, None, Some(cut(stdout)));
        }
        return refuse(format!("{source} answered something Sub Rosa cannot read."));
    }
    let Ok(serde_json::Value::Object(reply)) = serde_json::from_str::<serde_json::Value>(stdout)
    else {
        return refuse(format!("{source} answered JSON Sub Rosa cannot read."));
    };
    reply_action(event, &reply, &source)
}

fn text_of(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(serde_json::Value::as_str)
        .map(cut)
        .filter(|text| !text.is_empty())
}

fn reply_action(
    event: Event,
    reply: &serde_json::Map<String, serde_json::Value>,
    source: &str,
) -> (Action, Option<String>, Option<String>) {
    let refuse = |why: String| (Action::Deny, Some(why), None);
    if let Some(key) = reply.keys().find(|key| !REPLY_KEYS.contains(&key.as_str())) {
        return refuse(format!(
            "{source} answered a field Sub Rosa does not apply ({key})."
        ));
    }
    let mut action = Action::Allow;
    let mut reason = None;
    match reply.get("continue") {
        None | Some(serde_json::Value::Bool(true)) => {}
        Some(serde_json::Value::Bool(false)) => {
            action = Action::Deny;
            reason = Some(text_of(reply.get("stopReason")).map_or_else(
                || format!("{source} stopped the work."),
                |why| format!("{source} stopped the work: {why}"),
            ));
        }
        Some(_) => {
            return refuse(format!(
                "{source} answered a `continue` that is not true or false."
            ))
        }
    }
    match reply.get("decision") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::String(decision)) if decision == "approve" => {}
        Some(serde_json::Value::String(decision)) if decision == "block" => {
            action = Action::Deny;
            reason = reason.or_else(|| {
                Some(text_of(reply.get("reason")).map_or_else(
                    || format!("{source} refused."),
                    |why| format!("{source} refused: {why}"),
                ))
            });
        }
        Some(_) => {
            return refuse(format!(
                "{source} answered a decision Sub Rosa does not know."
            ))
        }
    }
    let mut context = None;
    match reply.get("hookSpecificOutput") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Object(specific)) => {
            if let Some(key) = specific
                .keys()
                .find(|key| !SPECIFIC_KEYS.contains(&key.as_str()))
            {
                return refuse(format!(
                    "{source} answered a field Sub Rosa does not apply ({key})."
                ));
            }
            match specific.get("hookEventName") {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::String(name)) if name == event.as_str() => {}
                Some(_) => return refuse(format!("{source} answered for another event.")),
            }
            match specific.get("permissionDecision") {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::String(decision)) => {
                    let why = text_of(specific.get("permissionDecisionReason"));
                    match (event, decision.as_str()) {
                        (Event::PreToolUse, "allow") => {}
                        (Event::PreToolUse, "ask") => {
                            action = stricter(action, Action::Ask);
                            reason = reason.or_else(|| {
                                Some(why.clone().map_or_else(
                                    || format!("{source} asks you to confirm this call."),
                                    |why| format!("{source} asks you to confirm this call: {why}"),
                                ))
                            });
                        }
                        (Event::PreToolUse, "deny") => {
                            action = Action::Deny;
                            reason = Some(why.map_or_else(
                                || format!("{source} refused this call."),
                                |why| format!("{source} refused this call: {why}"),
                            ));
                        }
                        _ => {
                            return refuse(format!(
                                "{source} answered a permission Sub Rosa does not know."
                            ))
                        }
                    }
                }
                Some(_) => {
                    return refuse(format!(
                        "{source} answered a permission Sub Rosa does not know."
                    ))
                }
            }
            match specific.get("additionalContext") {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::String(text)) => {
                    let text = cut(text);
                    context = (!text.is_empty()).then_some(text);
                }
                Some(_) => return refuse(format!("{source} answered a context that is not text.")),
            }
        }
        Some(_) => {
            return refuse(format!(
                "{source} answered a `hookSpecificOutput` that is not an object."
            ))
        }
    }
    (action, reason, context)
}

/// What the `outcomes` of `event`'s hooks decide, `floor` being the code
/// rules' answer for a `PreToolUse` (`allow` for the other events): the
/// strictest of the floor and every hook's answer; fewer outcomes than
/// the plan's `expected` hooks refuses. The answer is never looser than
/// `floor`.
#[must_use]
pub fn judge(event: Event, floor: Action, outcomes: &[Outcome], expected: usize) -> Verdict {
    let mut answers: Vec<(Action, Option<String>)> = Vec::new();
    let mut contexts: Vec<String> = Vec::new();
    if outcomes.len() < expected {
        answers.push((
            Action::Deny,
            Some("Some of the project's hooks did not report back.".to_string()),
        ));
    }
    let mut words: Vec<String> = Vec::new();
    for outcome in outcomes {
        let (said, why, context) = one(event, outcome);
        if said == Action::Ask {
            words.extend(ask_words(outcome));
        }
        answers.push((said, why));
        contexts.extend(context);
    }
    let action = answers
        .iter()
        .fold(floor, |action, (said, _)| stricter(action, *said));
    // Why: the hooks that gave the answer kept (none when it is the rules').
    let reasons: Vec<String> = answers
        .into_iter()
        .filter(|(said, _)| *said == action && rank(*said) > 0)
        .filter_map(|(_, why)| why)
        .collect();
    let mut action = action;
    // For the events that are not a call's permission, "ask" has no
    // meaning: what is not a plain yes refuses.
    if event != Event::PreToolUse && action == Action::Ask {
        action = Action::Deny;
    }
    let join = |parts: Vec<String>| (!parts.is_empty()).then(|| cut(&parts.join("\n\n")));
    let detail = if action == Action::Ask {
        join(words)
    } else {
        None
    };
    Verdict {
        action: action.as_str(),
        reason: join(reasons),
        context: join(contexts),
        detail,
    }
}

/// The question of `/hooks/run`: an event's hooks, run by the app.
#[derive(Debug, Deserialize)]
pub struct RunAsk {
    pub session_id: String,
    #[serde(default)]
    pub lineage: Vec<String>,
    pub event: String,
    #[serde(default)]
    pub tool_name: Option<String>,
    /// The code rules' answer to the call (`PreToolUse`, required there).
    #[serde(default)]
    pub floor: Option<String>,
    /// What the hook reads on its standard input, beside the fields the app
    /// sets itself (`session_id`, `cwd`, `hook_event_name`, `tool_name`).
    #[serde(default)]
    pub payload: serde_json::Map<String, serde_json::Value>,
}

/// The service's answer to `/hooks/count`: how many hooks `/hooks/run`
/// would run for this event in `root` (a folder trusted as it is now),
/// without running any: the plugin asks it first, on a short delay, so a
/// call never waits on a long one when there is nothing to run.
#[must_use]
pub(crate) fn count_answer(ask: &RunAsk, root: Option<&Path>) -> serde_json::Value {
    let Some(event) = Event::parse(&ask.event) else {
        return serde_json::json!({"tracked": true, "hooks": 1});
    };
    let count = root
        .and_then(|root| root.canonicalize().ok())
        .and_then(|root| crate::code::trust::granted(&root))
        .map_or(0, |granted| {
            plan(&granted, event, ask.tool_name.as_deref()).hooks.len()
        });
    serde_json::json!({"tracked": true, "hooks": count})
}

/// The service's answer to `/hooks/run` for a run in `root`, whose runtime
/// was launched as `launch` (none: not under the jail). Nothing runs from
/// a folder not trusted as it is now; from a trusted folder each hook runs
/// in the runtime's jail as a run of its own (`jailed_run`), and none
/// without the jail (each counts as a hook that could not run). An event
/// or a floor it cannot read refuses.
#[must_use]
pub(crate) fn run_answer(
    ask: &RunAsk,
    root: Option<&Path>,
    launch: Option<&crate::hermes_bridge::jailed_run::Launch>,
) -> serde_json::Value {
    let refuse =
        |reason: &str| serde_json::json!({"tracked": true, "action": "deny", "reason": reason});
    let Some(event) = Event::parse(&ask.event) else {
        return refuse("Sub Rosa could not read the project's hooks.");
    };
    let floor = match (event, ask.floor.as_deref()) {
        (Event::PreToolUse, Some(floor)) => Action::parse(floor),
        (Event::PreToolUse, None) => None,
        (_, None) => Some(Action::Allow),
        (_, Some(floor)) => Action::parse(floor),
    };
    let Some(floor) = floor else {
        return refuse("Sub Rosa could not read the code rules' answer.");
    };
    let nothing = serde_json::json!({"tracked": true, "action": floor.as_str(), "ran": 0});
    let Some(root) = root.and_then(|root| root.canonicalize().ok()) else {
        return nothing;
    };
    let Some(granted) = crate::code::trust::granted(&root) else {
        return nothing;
    };
    let plan = plan(&granted, event, ask.tool_name.as_deref());
    if plan.hooks.is_empty() {
        return nothing;
    }
    let mut payload = ask.payload.clone();
    payload.insert("session_id".into(), ask.session_id.clone().into());
    payload.insert("cwd".into(), root.to_string_lossy().into_owned().into());
    payload.insert("hook_event_name".into(), event.as_str().into());
    if let Some(tool) = ask.tool_name.as_deref() {
        payload.insert("tool_name".into(), shown_name(tool).into());
    }
    let stdin = serde_json::to_vec(&payload).unwrap_or_default();
    let project = root.to_string_lossy().into_owned();
    let outcomes: Vec<Outcome> = plan
        .hooks
        .iter()
        .map(|hook| {
            let (Some(command), Some(launch)) = (hook.command.as_deref(), launch) else {
                return Outcome {
                    source: hook.source.clone(),
                    ..Outcome::default()
                };
            };
            let ran = crate::hermes_bridge::jailed_run::run(
                &crate::hermes_bridge::jailed_run::Request {
                    launch,
                    command,
                    cwd: &root,
                    stdin: stdin.clone(),
                    deadline: std::time::Duration::from_millis(hook.timeout_ms),
                    extra: vec![("CLAUDE_PROJECT_DIR".to_string(), project.clone())],
                },
                &crate::hermes_bridge::jailed_run::Unwatched,
            );
            Outcome {
                ran: ran.ran,
                exit: ran.exit,
                timed_out: ran.timed_out,
                stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
                source: hook.source.clone(),
                overflowed: ran.overflowed,
                survived: ran.survived,
            }
        })
        .collect();
    let verdict = judge(event, floor, &outcomes, plan.hooks.len());
    let mut answer =
        serde_json::to_value(verdict).unwrap_or_else(|_| serde_json::json!({"action": "deny"}));
    if let Some(map) = answer.as_object_mut() {
        map.insert("tracked".into(), true.into());
        map.insert("ran".into(), plan.hooks.len().into());
    }
    answer
}
