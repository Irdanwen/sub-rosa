//! The project's hooks, planned and judged (lot C3.4). The plugin's side,
//! the hooks run for real, is `code::ext::plugin_tests`.

use std::path::Path;

use super::hooks::{
    judge, matches, names_of, plan, rank, Event, Outcome, DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS,
    TOOL_NAMES,
};
use crate::code::rules::Action;
use crate::code::trust::{decide_with, granted_with, status_with, Choice};

fn ok(stdout: &str) -> Outcome {
    Outcome {
        ran: true,
        exit: Some(0),
        stdout: stdout.to_string(),
        ..Outcome::default()
    }
}

fn exit(code: i32, stderr: &str) -> Outcome {
    Outcome {
        ran: true,
        exit: Some(code),
        stderr: stderr.to_string(),
        ..Outcome::default()
    }
}

fn pre(decision: &str) -> String {
    serde_json::json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": decision, "permissionDecisionReason": "because"}}).to_string()
}

/// Every outcome shape a hook can end in, for the properties.
fn every_outcome() -> Vec<Outcome> {
    let mut all = vec![
        Outcome::default(),
        Outcome {
            ran: true,
            timed_out: true,
            ..Outcome::default()
        },
        Outcome {
            ran: true,
            exit: None,
            ..Outcome::default()
        },
        exit(1, "oops"),
        exit(2, "no"),
        exit(2, ""),
        exit(127, ""),
        exit(-1, ""),
    ];
    for stdout in [
        String::new(),
        "  \n".to_string(),
        "plain text".to_string(),
        "{".to_string(),
        "{\"oops\"".to_string(),
        "[]".to_string(),
        "{}".to_string(),
        pre("allow"),
        pre("ask"),
        pre("deny"),
        pre("Allow"),
        pre("maybe"),
        "{\"decision\": \"approve\"}".to_string(),
        "{\"decision\": \"block\", \"reason\": \"r\"}".to_string(),
        "{\"decision\": \"allow\"}".to_string(),
        "{\"continue\": false, \"stopReason\": \"s\"}".to_string(),
        "{\"continue\": \"no\"}".to_string(),
        "{\"updatedInput\": {}}".to_string(),
        "{\"hookSpecificOutput\": {\"updatedInput\": {\"command\": \"ls\"}}}".to_string(),
        "{\"hookSpecificOutput\": {\"additionalContext\": \"ctx\"}}".to_string(),
        "{\"hookSpecificOutput\": {\"hookEventName\": \"Stop\"}}".to_string(),
        "{\"hookSpecificOutput\": 3}".to_string(),
    ] {
        all.push(ok(&stdout));
    }
    all
}

const FLOORS: [Action; 3] = [Action::Allow, Action::Ask, Action::Deny];

fn action(verdict: &super::hooks::Verdict) -> Action {
    Action::parse(verdict.action).expect("an action")
}

/// The invariant of `PreToolUse` (lot C3.4): whatever the hooks say, the
/// answer is never looser than the code rules'. Over every outcome, alone
/// and in pairs, and every floor.
#[test]
fn a_hook_never_loosens_the_rules() {
    let outcomes = every_outcome();
    for floor in FLOORS {
        for a in &outcomes {
            let alone = judge(Event::PreToolUse, floor, std::slice::from_ref(a), 1);
            assert!(
                rank(action(&alone)) >= rank(floor),
                "{a:?} loosened {floor:?} to {}",
                alone.action
            );
            for b in &outcomes {
                let pair = judge(Event::PreToolUse, floor, &[a.clone(), b.clone()], 2);
                assert!(rank(action(&pair)) >= rank(floor));
                assert!(rank(action(&pair)) >= rank(action(&alone)));
            }
        }
    }
    // The plain case the plan names: a hook that says "allow" on a command
    // the rules refuse, or ask about, does not let it through.
    for floor in [Action::Ask, Action::Deny] {
        let verdict = judge(Event::PreToolUse, floor, &[ok(&pre("allow"))], 1);
        assert_eq!(action(&verdict), floor);
    }
}

/// A hook that did not end cleanly never counts as "allow": killed at its
/// deadline, stopped by a signal, never started, an exit code other than
/// zero, a reply Sub Rosa cannot read, or fewer outcomes than hooks.
#[test]
fn a_hook_that_failed_refuses() {
    let failed = [
        Outcome::default(),
        Outcome {
            ran: true,
            timed_out: true,
            ..Outcome::default()
        },
        Outcome {
            ran: true,
            exit: None,
            ..Outcome::default()
        },
        exit(1, ""),
        exit(2, "not on main"),
        Outcome {
            survived: true,
            ..ok("")
        },
        Outcome {
            overflowed: true,
            ..ok("")
        },
        ok("{"),
        ok("{\"oops\""),
        ok("[]"),
        ok("plain text"),
        ok(&pre("maybe")),
        ok(&pre("Allow")),
        ok("{\"decision\": \"allow\"}"),
        ok("{\"continue\": \"no\"}"),
        ok("{\"updatedInput\": {}}"),
        ok("{\"hookSpecificOutput\": {\"updatedInput\": {}}}"),
        ok("{\"hookSpecificOutput\": {\"hookEventName\": \"Stop\"}}"),
    ];
    for outcome in &failed {
        for event in Event::ALL {
            let plain = outcome.exit == Some(0) && !outcome.stdout.trim_start().starts_with('{');
            if plain && matches!(event, Event::SessionStart | Event::UserPromptSubmit) {
                // Plain text is these two events' context.
                continue;
            }
            if event == Event::Stop && outcome.stdout.contains("\"Stop\"") {
                continue;
            }
            let verdict = judge(event, Action::Allow, std::slice::from_ref(outcome), 1);
            assert_eq!(verdict.action, "deny", "{event:?} {outcome:?}");
            assert!(
                verdict.reason.is_some(),
                "{outcome:?} refused without a reason"
            );
        }
    }
    let lost = judge(Event::PreToolUse, Action::Allow, &[ok("")], 2);
    assert_eq!(lost.action, "deny");
}

/// Exit code 2 refuses, and its standard error is what the model reads.
#[test]
fn exit_two_refuses_with_its_stderr() {
    let verdict = judge(
        Event::PreToolUse,
        Action::Allow,
        &[exit(2, "do not touch main\n")],
        1,
    );
    assert_eq!(verdict.action, "deny");
    assert!(verdict.reason.unwrap().contains("do not touch main"));
}

/// The replies that are not a refusal: nothing on standard output, an
/// "allow", context for the model, a hook's "ask" on a call the rules
/// allow.
#[test]
fn the_replies_read_in_full() {
    let empty = judge(Event::PreToolUse, Action::Allow, &[ok("")], 1);
    assert_eq!(empty.action, "allow");
    assert_eq!(empty.reason, None);
    let asked = judge(Event::PreToolUse, Action::Allow, &[ok(&pre("ask"))], 1);
    assert_eq!(asked.action, "ask");
    assert!(asked.reason.unwrap().contains("because"));
    let denied = judge(Event::PreToolUse, Action::Ask, &[ok(&pre("deny"))], 1);
    assert_eq!(denied.action, "deny");
    let context = judge(
        Event::UserPromptSubmit,
        Action::Allow,
        &[ok(
            "{\"hookSpecificOutput\": {\"hookEventName\": \"UserPromptSubmit\", \"additionalContext\": \"branch: main\"}}",
        )],
        1,
    );
    assert_eq!(context.action, "allow");
    assert_eq!(context.context.as_deref(), Some("branch: main"));
    let plain = judge(Event::SessionStart, Action::Allow, &[ok("hello\n")], 1);
    assert_eq!(plain.action, "allow");
    assert_eq!(plain.context.as_deref(), Some("hello"));
    // "ask" means nothing outside a call's permission: it refuses.
    let ask_at_stop = judge(Event::Stop, Action::Allow, &[ok(&pre("ask"))], 1);
    assert_eq!(ask_at_stop.action, "deny");
}

/// The matcher fails closed: none, empty, `*` or a pattern that does not
/// compile runs the hook; one that compiles runs it for the tools it names
/// by either name.
#[test]
fn a_matcher_runs_the_hook_unless_it_excludes_the_tool() {
    let bash = names_of("terminal");
    for matcher in [None, Some(""), Some("*"), Some("("), Some("[")] {
        assert!(matches(matcher, &bash), "{matcher:?}");
    }
    assert!(matches(Some("Bash"), &bash));
    assert!(matches(Some("terminal"), &bash));
    assert!(matches(Some("Edit|Bash"), &bash));
    assert!(!matches(Some("Edit"), &bash));
    assert!(!matches(Some("Bas"), &bash));
    assert!(matches(Some("mcp__x__.*"), &names_of("mcp__x__y")));
}

/// The table of the format's names: exact, closed, and every runtime tool
/// that runs a program is `Bash`, so a hook guarding the shell guards each.
#[test]
fn every_tool_that_runs_a_program_is_bash() {
    for runner in [
        "terminal",
        "execute_code",
        "process",
        "mcp__subrosa_code__run_checks",
        "mcp_subrosa_checks_run_checks",
    ] {
        assert!(matches(Some("Bash"), &names_of(runner)), "{runner}");
    }
    let mut seen = std::collections::BTreeSet::new();
    for (name, aliases) in TOOL_NAMES {
        assert!(seen.insert(*name), "{name} twice");
        assert!(!aliases.is_empty());
    }
    // A tool missing from the table is matched by its own name only.
    assert_eq!(names_of("vision_analyze"), vec!["vision_analyze"]);
}

struct Folder {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    store: std::path::PathBuf,
}

fn folder(settings: &str, local: Option<&str>) -> Folder {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/settings.json"), settings).unwrap();
    if let Some(local) = local {
        std::fs::write(root.join(".claude/settings.local.json"), local).unwrap();
    }
    Folder {
        _dir: dir,
        root,
        store: base.join("trust.json"),
    }
}

fn trust(folder: &Folder) {
    let status = status_with(&folder.root, Some(&folder.store));
    decide_with(
        &folder.root,
        &folder.store,
        &status.inventory.fingerprint,
        Choice::Trusted,
    )
    .unwrap();
}

fn commands(root: &Path, store: &Path, event: Event, tool: Option<&str>) -> Vec<Option<String>> {
    let granted = granted_with(root, Some(store)).expect("trusted");
    plan(&granted, event, tool)
        .hooks
        .into_iter()
        .map(|hook| hook.command)
        .collect()
}

const SETTINGS: &str = r#"{"hooks": {
  "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "guard.sh", "timeout": 5}]},
                 {"matcher": "Write", "hooks": [{"type": "command", "command": "write.sh"}]}],
  "PostToolUse": [{"hooks": [{"type": "command", "command": "after.sh", "timeout": 600}]}],
  "SessionStart": [{"matcher": "resume", "hooks": [{"type": "command", "command": "resume.sh"}]},
                   {"hooks": [{"type": "command", "command": "start.sh"}]}],
  "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "prompt.sh"}]}],
  "Stop": [{"hooks": [{"type": "command", "command": "stop.sh"}]}],
  "Notification": [{"hooks": [{"type": "command", "command": "never.sh"}]}]
}}"#;

/// Nothing is planned from a folder the person has not trusted as it is
/// now; once trusted, each event plans its own hooks, by matcher, from
/// both settings files, with their deadlines clamped.
#[test]
fn the_plan_reads_the_trusted_bytes_only() {
    let folder = folder(
        SETTINGS,
        Some(
            r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "local-stop.sh"}]}]}}"#,
        ),
    );
    assert!(granted_with(&folder.root, Some(&folder.store)).is_none());
    trust(&folder);
    let some = |name: &str| Some(name.to_string());
    assert_eq!(
        commands(
            &folder.root,
            &folder.store,
            Event::PreToolUse,
            Some("terminal")
        ),
        vec![some("guard.sh")]
    );
    assert_eq!(
        commands(
            &folder.root,
            &folder.store,
            Event::PreToolUse,
            Some("write_file")
        ),
        vec![some("write.sh")]
    );
    assert_eq!(
        commands(
            &folder.root,
            &folder.store,
            Event::PreToolUse,
            Some("read_file")
        ),
        Vec::<Option<String>>::new()
    );
    assert_eq!(
        commands(&folder.root, &folder.store, Event::SessionStart, None),
        vec![some("start.sh")]
    );
    assert_eq!(
        commands(&folder.root, &folder.store, Event::UserPromptSubmit, None),
        vec![some("prompt.sh")]
    );
    let mut stop = commands(&folder.root, &folder.store, Event::Stop, None);
    stop.sort();
    assert_eq!(stop, vec![some("local-stop.sh"), some("stop.sh")]);
    let granted = granted_with(&folder.root, Some(&folder.store)).unwrap();
    let after = plan(&granted, Event::PostToolUse, Some("patch"));
    assert_eq!(after.hooks[0].timeout_ms, MAX_TIMEOUT_MS);
    let guard = plan(&granted, Event::PreToolUse, Some("terminal"));
    assert_eq!(guard.hooks[0].timeout_ms, 5000);
    let write = plan(&granted, Event::PreToolUse, Some("write_file"));
    assert_eq!(write.hooks[0].timeout_ms, DEFAULT_TIMEOUT_MS);

    // A hook added or changed changes the fingerprint: nothing is planned
    // until the person answers again.
    std::fs::write(
        folder.root.join(".claude/settings.json"),
        SETTINGS.replace("guard.sh", "guard2.sh"),
    )
    .unwrap();
    assert!(granted_with(&folder.root, Some(&folder.store)).is_none());
}

/// An entry Sub Rosa cannot read is planned as a hook that cannot run (it
/// refuses), never skipped.
#[test]
fn an_entry_it_cannot_read_is_a_hook_that_fails() {
    for settings in [
        "not json",
        r#"{"hooks": []}"#,
        r#"{"hooks": {"PreToolUse": {}}}"#,
        r#"{"hooks": {"PreToolUse": [3]}}"#,
        r#"{"hooks": {"PreToolUse": [{"matcher": 3, "hooks": []}]}}"#,
        r#"{"hooks": {"PreToolUse": [{"matcher": "Bash"}]}}"#,
        r#"{"hooks": {"PreToolUse": [{"hooks": [{"type": "prompt", "prompt": "x"}]}]}}"#,
        r#"{"hooks": {"PreToolUse": [{"hooks": [{"type": "command"}]}]}}"#,
        r#"{"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "x", "timeout": "1"}]}]}}"#,
        r#"{"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "x", "timeout": -1}]}]}}"#,
    ] {
        let folder = folder(settings, None);
        trust(&folder);
        let planned = commands(
            &folder.root,
            &folder.store,
            Event::PreToolUse,
            Some("terminal"),
        );
        assert_eq!(planned, vec![None], "{settings}");
        let granted = granted_with(&folder.root, Some(&folder.store)).unwrap();
        let hooks = plan(&granted, Event::PreToolUse, Some("terminal")).hooks;
        let outcomes: Vec<Outcome> = hooks
            .iter()
            .map(|hook| Outcome {
                source: hook.source.clone(),
                ..Outcome::default()
            })
            .collect();
        let verdict = judge(Event::PreToolUse, Action::Allow, &outcomes, hooks.len());
        assert_eq!(verdict.action, "deny", "{settings}");
    }
}

/// A settings file spelled otherwise on a disk that folds names is the
/// one the format reads: its hooks are planned too.
#[cfg(target_os = "macos")]
#[test]
fn a_settings_file_spelled_otherwise_is_read_where_the_disk_folds() {
    let folder = folder("{}", None);
    std::fs::remove_file(folder.root.join(".claude/settings.json")).unwrap();
    std::fs::rename(folder.root.join(".claude"), folder.root.join(".Claude")).unwrap();
    std::fs::write(
        folder.root.join(".Claude/Settings.JSON"),
        r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "folded.sh"}]}]}}"#,
    )
    .unwrap();
    if !folder.root.join(".claude/settings.json").exists() {
        // A disk that tells cases apart: the format reads nothing there.
        return;
    }
    trust(&folder);
    assert_eq!(
        commands(&folder.root, &folder.store, Event::Stop, None),
        vec![Some("folded.sh".to_string())]
    );
}

/// Every name the plugin takes for the checks' tool (`CHECKS_TOOL`, read
/// in its source) is in the closed table as `Bash` (second pass, B8): a
/// hook that guards the shell sees a check run, whatever the name.
#[test]
fn every_name_of_the_checks_tool_is_bash() {
    let source = include_str!("../../hermes/subrosa_code.py");
    let line = source
        .lines()
        .find(|line| line.starts_with("CHECKS_TOOL = re.compile(r\""))
        .expect("CHECKS_TOOL");
    let pattern = line
        .trim_start_matches("CHECKS_TOOL = re.compile(r\"")
        .trim_end_matches("\")");
    let checks = regex::Regex::new(&format!("^(?:{pattern})$")).unwrap();
    let mut seen = 0;
    for head in ["mcp_", "mcp__", "mcp___"] {
        for server in ["subrosa_checks", "subrosa_code", "subrosa_other"] {
            for joint in ["_", "__", "___"] {
                let name = format!("{head}{server}{joint}run_checks");
                if checks.is_match(&name) {
                    seen += 1;
                    assert!(matches(Some("Bash"), &names_of(&name)), "{name}");
                }
            }
        }
    }
    assert_eq!(seen, 8);
}

/// The files a hook's or a command's line names (third review of the
/// second pass): read by the code rules' one reader of the shell, EVERY
/// literal word a candidate whatever its place, the disk deciding what is
/// a file of the project. Options with values, launchers, interpreters of
/// any name and scripts without an extension all put their file in the
/// fingerprint; a word that is no file adds none; a word that is not a
/// plain literal, or a line not read in full, is unresolved.
#[test]
fn every_file_a_hooks_line_names_is_watched() {
    use crate::code::trust::inventory::named_files;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("project");
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    for name in ["s.sh", "a.js", "tool", "tool.py", "s", "scripts/x.sh"] {
        std::fs::write(root.join(name), format!("# {name}\n")).unwrap();
    }
    let lines = [
        "bash -o x s.sh",
        "node -r ./a.js server",
        "python3.12 tool",
        "uv run tool.py",
        "sh s",
        "sh sc\"ri\"pts/x.sh",
        "echo hello --verbose",
    ];
    let settings = serde_json::json!({"hooks": {"PreToolUse": [{"hooks": lines
        .iter()
        .map(|line| serde_json::json!({"type": "command", "command": line}))
        .collect::<Vec<_>>()}]}});
    std::fs::write(root.join(".claude/settings.json"), settings.to_string()).unwrap();
    let home = dir.path().join("home");
    let inventory = crate::code::trust::inventory::read(&root, &home);
    assert_eq!(inventory.incomplete, None);
    let watched: Vec<&str> = inventory
        .items
        .iter()
        .filter(|item| {
            item.details
                .iter()
                .any(|d| d == crate::code::trust::inventory::NAMED_FILE)
        })
        .map(|item| item.path.as_str())
        .collect();
    for name in ["s.sh", "a.js", "tool", "tool.py", "s", "scripts/x.sh"] {
        assert!(watched.contains(&name), "{name} not watched: {watched:?}");
    }
    // A word that is no file adds no file.
    for word in ["hello", "--verbose", "echo"] {
        assert!(!watched.contains(&word), "{word}");
    }
    // Changing any file a line names asks again.
    let before = inventory.fingerprint.clone();
    for name in ["s.sh", "a.js", "tool", "tool.py", "s", "scripts/x.sh"] {
        std::fs::write(root.join(name), "changed\n").unwrap();
        let now = crate::code::trust::inventory::read(&root, &home).fingerprint;
        assert_ne!(now, before, "{name} changed and the fingerprint did not");
        std::fs::write(root.join(name), format!("# {name}\n")).unwrap();
    }
    assert_eq!(
        crate::code::trust::inventory::read(&root, &home).fingerprint,
        before
    );
    // A file appearing under a word that named nothing asks again.
    std::fs::write(root.join("hello"), "now a file\n").unwrap();
    assert_ne!(
        crate::code::trust::inventory::read(&root, &home).fingerprint,
        before
    );
    // What cannot be told is unresolved.
    for line in [
        "sh $DIR/x.sh",
        "sh scripts/*.sh",
        "sh ~/x.sh",
        "bash -c \"$X\"",
        "eval sh x.sh",
        "sh 'scripts/x.sh",
        "npx eslint .",
    ] {
        let (_, unresolved) = named_files(line, &root);
        assert!(unresolved, "{line} was said resolved");
    }
    // Plain literals are resolved, quotes decoded as bash does.
    let (named, unresolved) =
        named_files("bash -c \"sh scripts/y.sh\" && sh scripts\\/x.sh", &root);
    assert!(!unresolved);
    assert!(named.contains(&"scripts/y.sh".to_string()));
    assert!(named.contains(&"scripts/x.sh".to_string()));
}
