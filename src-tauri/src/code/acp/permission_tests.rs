use super::*;
use std::path::Path;

const HOME_TEXT: &str = "/Users/me";

fn request(tool: &str, input: Value) -> Value {
    json!({
        "sessionId": "s",
        "toolCall": {"toolCallId": "t1", "rawInput": input, "_meta": {"claudeCode": {"toolName": tool}}},
        "options": [
            {"optionId": "allow-always", "name": "Always", "kind": "allow_always"},
            {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ],
    })
}

#[test]
fn refusing_wins_over_asking_which_wins_over_allowing() {
    use Action::{Allow, Ask, Deny};
    assert_eq!(combine(&[Allow, Allow]), Allow);
    assert_eq!(combine(&[Allow, Ask]), Ask);
    assert_eq!(combine(&[Ask, Allow]), Ask);
    assert_eq!(combine(&[Allow, Deny, Ask]), Deny);
    assert_eq!(combine(&[Ask, Deny]), Deny);
    // No answer is no permission.
    assert_eq!(combine(&[]), Deny);
}

#[test]
fn an_unreadable_answer_refuses() {
    assert_eq!(action_of(&json!({"action": "allow"})), Action::Allow);
    assert_eq!(action_of(&json!({"action": "ask"})), Action::Ask);
    assert_eq!(action_of(&json!({"action": "maybe"})), Action::Deny);
    assert_eq!(action_of(&json!({})), Action::Deny);
}

#[test]
fn each_tool_becomes_the_question_the_rules_answer() {
    let cwd = Path::new("/work");
    let params = request("Bash", json!({"command": "rm -rf build"}));
    match classify(
        tool_name(&params).as_deref(),
        &raw_input(&params),
        cwd,
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => {
            assert_eq!(call.rules_tool, "terminal");
            assert_eq!(call.command.as_deref(), Some("rm -rf build"));
        }
        other => panic!("{other:?}"),
    }
    match classify(
        Some("Read"),
        &json!({"file_path": "src/a.rs"}),
        cwd,
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => {
            assert_eq!(call.rules_tool, "read_file");
            assert_eq!(call.paths, vec!["/work/src/a.rs".to_string()]);
        }
        other => panic!("{other:?}"),
    }
    match classify(
        Some("Edit"),
        &json!({"file_path": "/work/a.rs"}),
        cwd,
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => {
            assert_eq!(call.rules_tool, "patch");
            assert_eq!(call.patch_mode.as_deref(), Some("replace"));
        }
        other => panic!("{other:?}"),
    }
    match classify(
        Some("Write"),
        &json!({"file_path": "/work/.env"}),
        cwd,
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => assert_eq!(call.rules_tool, "write_file"),
        other => panic!("{other:?}"),
    }
    match classify(
        Some("Glob"),
        &json!({"pattern": "*.rs"}),
        cwd,
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => {
            assert_eq!(call.rules_tool, "search_files");
            assert_eq!(call.target.as_deref(), Some("files"));
            assert_eq!(call.paths, vec!["/work".to_string()]);
        }
        other => panic!("{other:?}"),
    }
    match classify(
        Some("Grep"),
        &json!({"pattern": "x", "path": "src"}),
        cwd,
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => {
            assert_eq!(call.target, None);
            assert_eq!(call.paths, vec!["/work/src".to_string()]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_tool_off_the_lists_is_refused() {
    let cwd = Path::new("/work");
    for tool in [
        "WebFetch",
        "WebSearch",
        "ExitPlanMode",
        "KillShell",
        "mcp__x__y",
        "Skill",
        "SomethingNew",
    ] {
        assert!(
            matches!(
                classify(Some(tool), &json!({}), cwd, Path::new(HOME_TEXT)),
                Classified::Refused(_)
            ),
            "{tool}"
        );
    }
    assert!(matches!(
        classify(None, &json!({}), cwd, Path::new(HOME_TEXT)),
        Classified::Refused(_)
    ));
    // A ruled tool whose input says nothing is refused, never asked empty.
    assert!(matches!(
        classify(Some("Bash"), &json!({}), cwd, Path::new(HOME_TEXT)),
        Classified::Refused(_)
    ));
    assert!(matches!(
        classify(Some("Read"), &json!({}), cwd, Path::new(HOME_TEXT)),
        Classified::Refused(_)
    ));
}

/// The exemption is an exact, closed list: a mutant that widens it, or a
/// tool that resembles one, is caught.
#[test]
fn the_internal_tools_are_exactly_four() {
    assert_eq!(
        INTERNAL_TOOLS,
        &["TodoWrite", "Task", "Agent", "BashOutput"]
    );
    let cwd = Path::new("/w");
    for tool in INTERNAL_TOOLS {
        assert_eq!(
            classify(Some(tool), &json!({}), cwd, Path::new(HOME_TEXT)),
            Classified::Internal
        );
    }
    for near in ["todowrite", "TodoWrite ", "Tasks", "BashOutputs", "bash"] {
        assert_ne!(
            classify(Some(near), &json!({}), cwd, Path::new(HOME_TEXT)),
            Classified::Internal,
            "{near}"
        );
    }
}

#[test]
fn the_client_never_picks_an_always_option() {
    let params = request("Bash", json!({"command": "ls"}));
    assert_eq!(pick_option(&params, true).as_deref(), Some("allow"));
    assert_eq!(pick_option(&params, false).as_deref(), Some("reject"));
    let only_always = json!({"options": [{"optionId": "a", "kind": "allow_always"}]});
    assert_eq!(pick_option(&only_always, true), None);
    assert_eq!(outcome(None), json!({"outcome": {"outcome": "cancelled"}}));
    assert_eq!(
        outcome(Some("reject".into())),
        json!({"outcome": {"outcome": "selected", "optionId": "reject"}})
    );
}

fn paths_of(tool: &str, input: Value) -> (Vec<String>, Option<String>) {
    match classify(
        Some(tool),
        &input,
        Path::new("/work/repo"),
        Path::new(HOME_TEXT),
    ) {
        Classified::Ruled(call) => (call.paths, call.uncertain),
        other => panic!("{tool}: {other:?}"),
    }
}

/// Defect 2 of the security review: a path is read by the rules' own
/// resolver, as the engine reads it; one it cannot be sure of asks.
#[test]
fn a_path_is_resolved_as_the_engine_resolves_it_or_asked() {
    assert_eq!(
        paths_of("Read", json!({"file_path": "~/.ssh/id_rsa"})),
        (vec!["/Users/me/.ssh/id_rsa".to_string()], None)
    );
    assert_eq!(
        paths_of("Read", json!({"file_path": "../../etc/passwd"})),
        (vec!["/etc/passwd".to_string()], None)
    );
    assert_eq!(
        paths_of("Write", json!({"file_path": "a/../../b", "content": ""})),
        (vec!["/work/b".to_string()], None)
    );
    let (_, doubt) = paths_of("Read", json!({"file_path": "~root/x"}));
    assert!(doubt.is_some(), "~user asks");
    let (_, doubt) = paths_of(
        "Edit",
        json!({"file_path": "~/x", "old_string": "a", "new_string": "b"}),
    );
    assert!(doubt.is_none());
}

/// Defect 3: a search's patterns are judged as paths when they may reach
/// out; a pattern that reaches out without a fixed part asks.
#[test]
fn a_search_pattern_that_reaches_out_is_judged_as_a_path() {
    let (paths, doubt) = paths_of("Glob", json!({"pattern": "/etc/**"}));
    assert_eq!(paths, vec!["/work/repo".to_string(), "/etc".to_string()]);
    assert!(doubt.is_none());
    let (paths, _) = paths_of("Grep", json!({"pattern": "secret", "glob": "../**"}));
    assert_eq!(paths, vec!["/work/repo".to_string(), "/work".to_string()]);
    let (paths, _) = paths_of("Glob", json!({"pattern": "~/**", "path": "src"}));
    assert_eq!(
        paths,
        vec!["/work/repo/src".to_string(), "/Users/me".to_string()]
    );
    let (paths, doubt) = paths_of("Glob", json!({"pattern": "src/**/*.rs"}));
    assert_eq!(paths, vec!["/work/repo".to_string()]);
    assert!(doubt.is_none());
    // Grep's own `pattern` is a regular expression, not a path.
    let (paths, _) = paths_of("Grep", json!({"pattern": "/etc/passwd"}));
    assert_eq!(paths, vec!["/work/repo".to_string()]);
    for pattern in ["*/../x", "**/../../etc", "~root/**", "src/*/~/x"] {
        let (_, doubt) = paths_of("Glob", json!({"pattern": pattern}));
        assert!(doubt.is_some(), "{pattern} asks");
    }
}

/// Defect 3: each tool's schema is closed; a key off it refuses.
#[test]
fn a_key_off_the_schema_refuses_the_call() {
    let cwd = Path::new("/work");
    for (tool, input) in [
        ("Glob", json!({"pattern": "*", "follow": true})),
        ("Grep", json!({"pattern": "x", "paths": ["/etc"]})),
        (
            "Bash",
            json!({"command": "ls", "dangerouslyDisableSandbox": true}),
        ),
        ("Read", json!({"file_path": "a", "allow_large": true})),
        (
            "Task",
            json!({"description": "d", "prompt": "p", "mode": "bypassPermissions"}),
        ),
        (
            "Agent",
            json!({"description": "d", "prompt": "p", "isolation": "worktree"}),
        ),
        ("TodoWrite", json!({"todos": [], "extra": 1})),
    ] {
        assert!(
            matches!(
                classify(Some(tool), &input, cwd, Path::new(HOME_TEXT)),
                Classified::Refused(_)
            ),
            "{tool} {input}"
        );
    }
    assert!(matches!(
        classify(Some("Read"), &json!("a"), cwd, Path::new(HOME_TEXT)),
        Classified::Refused(_)
    ));
    assert!(matches!(
        classify(
            Some("Grep"),
            &json!({"pattern": "x", "-i": true, "output_mode": "content"}),
            cwd,
            Path::new(HOME_TEXT)
        ),
        Classified::Ruled(_)
    ));
}
