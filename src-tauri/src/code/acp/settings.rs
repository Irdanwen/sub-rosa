//! What Claude Code is started with (lot C4.3, ADR-0128 addendum): the
//! settings the app injects (Claude Code's `--settings`, through the
//! adapter's `_meta.claudeCode.options.settings`), the session's options,
//! and the variables that turn its own traffic off.
//!
//! Pure, so each closure is a test:
//! - no settings of the person's or of the folder are read
//!   (`settingSources: []`): a project's `.claude/settings.json` could allow
//!   `Bash(*)` or run its hooks before the app's rules saw anything;
//! - every tool asks (`permissions.ask`), so each call reaches the client's
//!   card, where the code rules, the trust and the project's hooks decide;
//! - `bypassPermissions` is refused three times: the adapter is told
//!   `allowDangerouslySkipPermissions: false`, the settings say
//!   `disableBypassPermissionsMode: "disable"`, and the client checks that
//!   the session it opened offers no such mode (`offers_bypass`);
//! - the automatic mode, which lets a model decide permissions, is off.

use serde_json::{json, Value};

/// The ONLY tools the session offers the model (lot C4.3, second pass,
/// the audit's E1): the adapter hands the list to Claude Code
/// (`options.tools`), so any other tool (scheduling, worktrees, messages
/// between agents, a plan mode, skills, ...) is absent for the model.
/// Each is asked about (`ASKED_TOOLS`) and judged by Sub Rosa; the
/// passthrough refuses a request that offers anything else
/// (`OpenRun::tools`), and the client refuses a call of any other name.
/// Measured on Claude Code 2.1.323, whose 21 tools hold no Glob or Grep.
pub const ENGINE_TOOLS: &[&str] = &["Bash", "Read", "Edit", "Write", "NotebookEdit", "Agent"];

/// The tools an `ask` rule names: every tool of [`ENGINE_TOOLS`], so each
/// call reaches the client's card, even one Claude Code runs without
/// asking (a read).
pub const ASKED_TOOLS: &[&str] = ENGINE_TOOLS;

/// Refused by the settings, whatever the rules say: the run's network is
/// its proxy's (ADR-0127), and these tools fetch for the model.
pub const DENIED_TOOLS: &[&str] = &["WebFetch", "WebSearch"];

/// The variables that turn Claude Code's own traffic off, names read in
/// its binary (2.1.323): telemetry, error reports, the updater, feature
/// flags, the survey, and every non-essential call at once.
pub const TRAFFIC_OFF: &[(&str, &str)] = &[
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
    ("DISABLE_UPDATES", "1"),
    ("DISABLE_GROWTHBOOK", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
    ("CLAUDE_CODE_DISABLE_FEATURE_FLAGS", "1"),
    ("CLAUDE_CODE_ENABLE_TELEMETRY", "0"),
    // Fewer beta flags in each request: the passthrough keeps five named
    // ones and drops the rest (ADR-0128, second addendum).
    ("CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS", "1"),
    // The adapter's prompt suggestion is one more paid call per turn.
    ("CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION", "false"),
];

/// Belts under the closed list of tools: Claude Code's own switches for
/// tools that are off the list, each name read in its binary (2.1.323).
/// The list holds without them; they keep a tool off if an adapter ever
/// ignored the list.
pub const TOOLS_OFF: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_CRON", "1"),
    ("CLAUDE_CODE_DISABLE_WORKFLOWS", "1"),
    ("CLAUDE_CODE_DISABLE_WEB_FETCH", "1"),
    ("CLAUDE_CODE_DISABLE_MCP_TASKS", "1"),
    ("CLAUDE_CODE_DISABLE_BUNDLED_SKILLS", "1"),
    ("CLAUDE_CODE_DISABLE_CLAUDE_API_SKILL", "1"),
    ("CLAUDE_CODE_DISABLE_CLAUDE_CODE_SKILL", "1"),
    ("CLAUDE_CODE_DISABLE_ADVISOR_TOOL", "1"),
    ("CLAUDE_CODE_DISABLE_ARTIFACT", "1"),
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
];

/// The tools of a list that are off [`ENGINE_TOOLS`].
#[must_use]
pub fn tools_outside<'a>(tools: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    tools
        .into_iter()
        .filter(|tool| !ENGINE_TOOLS.contains(tool))
        .map(|tool| tool.chars().take(80).collect())
        .collect()
}

/// The only permission mode a session of the engine may be in.
pub const SESSION_MODE: &str = "default";

/// The mode an answer of the engine says the session is in:
/// `session/new`'s `modes.currentModeId`, or a `current_mode_update`'s
/// `currentModeId`. None when it says none.
#[must_use]
pub fn current_mode(value: &Value) -> Option<&str> {
    value
        .pointer("/modes/currentModeId")
        .or_else(|| value.get("currentModeId"))
        .and_then(Value::as_str)
}

/// The variables the engine must never receive from anywhere: the
/// person's provider credentials. The engine's environment is a closed
/// list already; this is checked on the command before the spawn.
pub const NEVER_PASSED: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "SUBROSA_DEV_API_KEY",
    "CARPE_DIEM_API_KEY",
];

/// The settings the app injects. `diagnostics` is the command a
/// `PostToolUse` hook runs after an edit (the formatter's verdict on the
/// file, read by the model as additional context); none leaves the hook
/// out.
#[must_use]
pub fn injected(diagnostics: Option<&str>) -> Value {
    let mut settings = json!({
        "permissions": {
            "defaultMode": "default",
            "disableBypassPermissionsMode": "disable",
            "disableAutoMode": "disable",
            "ask": ASKED_TOOLS,
            "deny": DENIED_TOOLS,
            "allow": [],
        },
        "disableAutoMode": "disable",
        "disableAllHooks": false,
        "includeCoAuthoredBy": false,
        "cleanupPeriodDays": 1,
        "enableAllProjectMcpServers": false,
        "env": {},
    });
    if let Some(command) = diagnostics {
        settings["hooks"] = json!({
            "PostToolUse": [{
                "matcher": "Edit|MultiEdit|Write|NotebookEdit",
                "hooks": [{"type": "command", "command": command, "timeout": 30}],
            }],
        });
    }
    settings
}

/// The `_meta` of `session/new`: the adapter's options for the query it
/// opens. `system_append` is what the app adds to Claude Code's own
/// system prompt (the folder's instructions when it is trusted).
#[must_use]
pub fn session_meta(settings: &Value, system_append: Option<&str>) -> Value {
    let mut meta = json!({
        "claudeCode": {
            "options": {
                "settingSources": [],
                "tools": ENGINE_TOOLS,
                "settings": settings,
                "allowDangerouslySkipPermissions": false,
                "permissionMode": "default",
                "disallowedTools": DENIED_TOOLS,
                "promptSuggestions": false,
            },
        },
    });
    if let Some(text) = system_append.filter(|text| !text.trim().is_empty()) {
        meta["systemPrompt"] = json!({"append": text});
    }
    meta
}

/// Whether an answer of the engine (`session/new`, or a mode update)
/// offers or names the bypass mode: the run refuses to go on if it does.
#[must_use]
pub fn offers_bypass(value: &Value) -> bool {
    fn walk(value: &Value) -> bool {
        match value {
            Value::String(text) => text == "bypassPermissions",
            Value::Array(items) => items.iter().any(walk),
            Value::Object(map) => map.values().any(walk),
            _ => false,
        }
    }
    walk(value)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_refuse_bypass_and_ask_for_every_tool() {
        let settings = injected(None);
        assert_eq!(
            settings["permissions"]["disableBypassPermissionsMode"],
            "disable"
        );
        assert_eq!(settings["permissions"]["defaultMode"], "default");
        assert_eq!(settings["disableAutoMode"], "disable");
        assert_eq!(settings["permissions"]["allow"], json!([]));
        // Every tool the session offers is asked about, exactly those
        // (the audit's A2: NotebookEdit out of the list passed unasked).
        assert_eq!(
            settings["permissions"]["ask"],
            json!(["Bash", "Read", "Edit", "Write", "NotebookEdit", "Agent"])
        );
        assert_eq!(
            settings["permissions"]["deny"],
            json!(["WebFetch", "WebSearch"])
        );
        assert!(settings.get("hooks").is_none());
        let with = injected(Some("/bin/diag"));
        assert_eq!(
            with["hooks"]["PostToolUse"][0]["hooks"][0]["command"],
            "/bin/diag"
        );
    }

    #[test]
    fn the_session_reads_no_settings_of_its_own_and_cannot_skip_permissions() {
        let meta = session_meta(&injected(None), Some("Folder rules."));
        let options = &meta["claudeCode"]["options"];
        assert_eq!(options["settingSources"], json!([]));
        // The closed list of tools, exactly (the audit's E1), and the two
        // fetching tools refused besides (its A9).
        assert_eq!(
            options["tools"],
            json!(["Bash", "Read", "Edit", "Write", "NotebookEdit", "Agent"])
        );
        assert_eq!(options["disallowedTools"], json!(["WebFetch", "WebSearch"]));
        assert_eq!(options["allowDangerouslySkipPermissions"], false);
        assert_eq!(options["permissionMode"], "default");
        assert_eq!(meta["systemPrompt"]["append"], "Folder rules.");
        assert!(session_meta(&injected(None), Some("  "))
            .get("systemPrompt")
            .is_none());
    }

    /// The 21 tools Claude Code 2.1.323 offers by default (the audit's
    /// e04, read in its first request): all but the closed list's six are
    /// off it.
    #[test]
    fn the_closed_list_leaves_out_every_other_tool_of_the_engine() {
        let offered = [
            "Agent",
            "Bash",
            "CronCreate",
            "CronDelete",
            "CronList",
            "Edit",
            "EnterPlanMode",
            "EnterWorktree",
            "ExitPlanMode",
            "ExitWorktree",
            "ListAgents",
            "Monitor",
            "NotebookEdit",
            "Read",
            "ReportFindings",
            "ScheduleWakeup",
            "SendMessage",
            "Skill",
            "TaskStop",
            "Workflow",
            "Write",
        ];
        let outside = tools_outside(offered);
        assert_eq!(outside.len(), 15);
        assert!(outside.contains(&"CronCreate".to_string()));
        assert!(outside.contains(&"EnterWorktree".to_string()));
        assert!(tools_outside(["Bash", "Read", "Agent"]).is_empty());
        assert_eq!(tools_outside(["bash", "Bash "]).len(), 2);
        for (name, value) in TOOLS_OFF {
            assert_eq!(*value, "1", "{name}");
        }
        assert!(TOOLS_OFF
            .iter()
            .any(|(name, _)| *name == "CLAUDE_CODE_DISABLE_CRON"));
    }

    #[test]
    fn the_mode_is_read_where_the_engine_says_it() {
        assert_eq!(
            current_mode(&json!({"modes": {"currentModeId": "acceptEdits"}})),
            Some("acceptEdits")
        );
        assert_eq!(
            current_mode(&json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"})),
            Some("plan")
        );
        assert_eq!(current_mode(&json!({"sessionId": "s"})), None);
    }

    #[test]
    fn a_session_that_offers_bypass_is_seen() {
        assert!(!offers_bypass(&json!({"modes": {"availableModes": [
            {"id": "default"}, {"id": "acceptEdits"}, {"id": "plan"}
        ]}})));
        assert!(offers_bypass(&json!({"modes": {"availableModes": [
            {"id": "default"}, {"id": "bypassPermissions"}
        ]}})));
        assert!(offers_bypass(
            &json!({"currentModeId": "bypassPermissions"})
        ));
    }

    #[test]
    fn the_traffic_switches_hold_the_four_names_the_plan_requires() {
        for name in [
            "DISABLE_TELEMETRY",
            "DISABLE_ERROR_REPORTING",
            "DISABLE_AUTOUPDATER",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
        ] {
            assert!(TRAFFIC_OFF.iter().any(|(n, v)| *n == name && *v == "1"));
        }
    }
}
