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

/// The tools Claude Code is made to ask about, each by name: an `ask` rule
/// reaches the client even for a tool Claude Code would run without asking
/// (a read, a search).
pub const ASKED_TOOLS: &[&str] = &[
    "Bash",
    "BashOutput",
    "KillShell",
    "KillBash",
    "Read",
    "Write",
    "Edit",
    "MultiEdit",
    "NotebookEdit",
    "Glob",
    "Grep",
    "LS",
    "Task",
    "Agent",
    "TodoWrite",
    "ExitPlanMode",
    "SlashCommand",
    "Skill",
];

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
        for tool in ["Bash", "Read", "Edit", "Write", "Grep", "Glob", "Task"] {
            assert!(
                settings["permissions"]["ask"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(tool)),
                "{tool} is asked"
            );
        }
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
        assert_eq!(options["allowDangerouslySkipPermissions"], false);
        assert_eq!(options["permissionMode"], "default");
        assert_eq!(meta["systemPrompt"]["append"], "Folder rules.");
        assert!(session_meta(&injected(None), Some("  "))
            .get("systemPrompt")
            .is_none());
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
