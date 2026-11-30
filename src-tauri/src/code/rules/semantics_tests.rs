//! Pass 3 of lot C3.1 (ADR-0126, third addendum): one test per guard of
//! the positive grammar, the one option reader with roles, `.git` at any
//! depth, the strict sed and awk readers, the environment list, and the
//! answers "this session" keeps. Each fails when its guard is removed
//! (`_pilot/rules/mutations5.log`).

use std::path::Path;

use super::decide::{decide, Call, Context};
use super::tests::Toy;
use super::{answer, session, Action, Ask, RuleSet, Written};

fn codes(decision: &super::decide::Decision) -> Vec<&'static str> {
    decision
        .judged
        .iter()
        .flat_map(|judged| judged.reasons.iter().map(|reason| reason.code))
        .collect()
}

fn asked(toy: &Toy, command: &str, code: &str) {
    for sandboxed in [true, false] {
        let decision = toy.run_with(
            &RuleSet::assemble(None, Some(&toy.root)),
            command,
            sandboxed,
        );
        assert_ne!(decision.action, Action::Allow, "{command}");
        assert!(
            codes(&decision).contains(&code),
            "{command}: want {code}, {:?}",
            decision.judged
        );
    }
}

fn allowed(toy: &Toy, command: &str) {
    let decision = toy.run(command);
    assert_eq!(
        decision.action,
        Action::Allow,
        "{command}: {:?}",
        decision.judged
    );
}

fn person(dir: &Path, rules: &[(&str, &str, &str)]) -> std::path::PathBuf {
    let rules: Vec<Written> = rules
        .iter()
        .map(|(tool, pattern, action)| Written {
            tool: (*tool).into(),
            pattern: (*pattern).into(),
            action: (*action).into(),
            sandboxed: false,
            matches: Vec::new(),
            not_match: Vec::new(),
            justification: None,
        })
        .collect();
    let path = dir.join("code-rules.json");
    std::fs::write(&path, serde_json::json!({ "rules": rules }).to_string()).unwrap();
    path
}

#[test]
fn the_grammar_refuses_what_it_does_not_list() {
    let toy = Toy::new();
    // Arithmetic runs a `$( )` hidden in a variable's text: never listed.
    asked(&toy, "x='a[$(touch /tmp/pwn)]'; echo $((x))", "arithmetic");
    asked(&toy, "x='a[$(touch /tmp/pwn)]'; (( x ))", "arithmetic");
    asked(
        &toy,
        "x='a[$(touch /tmp/pwn)]'; [[ $x -eq 0 ]]",
        "double_bracket",
    );
    asked(&toy, "echo ${x:-$(id)}", "expansion_operator");
    asked(&toy, "case x in x) ls;; esac", "case");
    // `[ ]` is the `test` builtin: no arithmetic there.
    allowed(&toy, "[ -d src ] && ls src");
}

#[test]
fn a_line_with_no_command_is_never_allowed_by_default() {
    let toy = Toy::new();
    for command in ["x=1", "", "   ", "# a comment"] {
        let decision = toy.run(command);
        assert_eq!(
            decision.action,
            Action::Ask,
            "{command:?}: {:?}",
            decision.judged
        );
        assert!(codes(&decision).contains(&"nothing_judged"), "{command:?}");
    }
}

#[test]
fn only_the_environment_list_may_be_given_to_a_command() {
    let toy = Toy::new();
    for command in [
        "XDG_CONFIG_HOME=./cfg git status",
        "RIPGREP_CONFIG_PATH=.rgrc rg foo",
        "GIT_DIR=x git status",
        "env PAGER=./x git log",
    ] {
        asked(&toy, command, "env_var");
    }
    asked(&toy, "export XDG_CONFIG_HOME=./cfg", "export");
    asked(
        &toy,
        "for HOME in ./fake; do git status; done",
        "loop_variable",
    );
    allowed(&toy, "CI=1 cargo test");
    allowed(&toy, "RUST_LOG=debug cargo run");
    allowed(&toy, "export NO_COLOR=1");
}

#[test]
fn an_operand_whose_role_is_unknown_is_its_strictest() {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "x\n").unwrap();
    // `diff` reads two operands: a third is past its line.
    asked(
        &toy,
        "diff README.md README.md .git/config",
        "protected_path",
    );
    // `uniq IN OUT` writes OUT.
    asked(&toy, "uniq README.md .git/config", "protected_path");
    // A command no schema describes changes what it names, as far as
    // anyone knows.
    asked(&toy, "frobnicate .git/config", "protected_path");
    // Writing into the project folder is what every edit does.
    allowed(&toy, "touch build/a");
}

#[test]
fn a_word_after_a_redirections_target_is_the_commands() {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "x\n").unwrap();
    // Bash gives `.git/config` to `uniq` as its output file: tree-sitter
    // keeps it inside the redirection.
    asked(
        &toy,
        "uniq README.md < README.md .git/config",
        "protected_path",
    );
}

#[test]
fn env_emptying_the_environment_is_not_understood() {
    let toy = Toy::new();
    for command in ["env -i ls", "env -u PATH ls", "env --unset=HOME git status"] {
        asked(&toy, command, "env_split");
    }
}

#[test]
fn an_unquoted_computed_option_value_is_not_understood() {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "x\n").unwrap();
    // Split by bash, `$x` may add operands: `x='1 /etc/passwd'`.
    asked(
        &toy,
        "x='1 /etc/passwd'; head -n $x README.md",
        "computed_word",
    );
    // Quoted, it is one value.
    allowed(&toy, "head -n \"$x\" README.md");
}

#[test]
fn a_git_folder_is_protected_at_any_depth_and_in_any_case() {
    let toy = Toy::new();
    for command in [
        "printf x >> .GIT/config",
        "printf x > .Git/hooks/pre-commit",
        "printf x > sub/.git/config",
        "printf x > a/b/.GiT/hooks/post-checkout",
        "touch .git./x",
        "cp src/main.rs vendor/lib/.git/config",
    ] {
        asked(&toy, command, "protected_path");
    }
    // Reading a history is no change.
    allowed(&toy, "cat .git/HEAD");
}

#[test]
fn sed_and_awk_are_read_by_their_grammars() {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "x\n").unwrap();
    for command in [
        "sed 'w /tmp/pwn' README.md",
        "sed 's/[/]/x/w /tmp/pwn' README.md",
        "sed '1r /etc/passwd' README.md",
        "sed -i.bak '1d' README.md",
    ] {
        asked(&toy, command, "sed_script");
    }
    for command in [
        "awk 'BEGIN{print \"}\" > \"/tmp/pwn\"}'",
        "awk 'BEGIN{ARGV[1]=\"/etc/passwd\";ARGC=2}{print}'",
        "awk '{print | \"sh\"}' README.md",
    ] {
        asked(&toy, command, "awk_program");
    }
    allowed(&toy, "sed -n '/[/]/p' README.md");
    allowed(&toy, "sed -i.bak 's/a/b/g' README.md");
    allowed(&toy, "awk '{print $1}' README.md");
}

#[test]
fn set_is_understood_only_for_its_listed_options() {
    let toy = Toy::new();
    asked(&toy, "set -k; git status HOME=./fake", "set_option");
    asked(&toy, "set -a", "set_option");
    allowed(&toy, "set -euo pipefail; cargo test");
}

#[test]
fn a_path_written_the_windows_way_is_not_understood() {
    let toy = Toy::new();
    asked(
        &toy,
        "sort 'C:\\Users\\me\\.aws\\credentials'",
        "windows_path",
    );
    asked(&toy, "cat '\\\\server\\share\\x'", "windows_path");
    // A pattern may hold backslashes.
    allowed(&toy, "grep -n 'a\\.b' src/main.rs");
}

#[test]
fn a_part_that_does_not_exist_yet_leaves_what_follows_unresolved() {
    let toy = Toy::new();
    asked(&toy, "cat missing/../../x", "unresolved_path");
}

#[test]
fn a_deny_matches_the_command_whatever_its_path() {
    let toy = Toy::new();
    let dir = tempfile::tempdir().unwrap();
    let set = RuleSet::assemble(
        Some(&person(dir.path(), &[("terminal", "git push *", "deny")])),
        Some(&toy.root),
    );
    for command in [
        "git push origin",
        "/usr/bin/git push origin",
        "/x/y/git push --force",
    ] {
        let decision = toy.run_with(&set, command, true);
        assert_eq!(
            decision.action,
            Action::Deny,
            "{command}: {:?}",
            decision.judged
        );
    }
}

#[test]
fn a_redirection_alone_is_judged_on_its_target() {
    let toy = Toy::new();
    let dir = tempfile::tempdir().unwrap();
    let set = RuleSet::assemble(
        Some(&person(dir.path(), &[("write_file", ".env", "deny")])),
        Some(&toy.root),
    );
    let decision = toy.run_with(&set, "> .env", true);
    assert_eq!(decision.action, Action::Deny, "{:?}", decision.judged);
    // With no rule about it, asked.
    let decision = toy.run(": > build/x; > build/y");
    assert_ne!(decision.action, Action::Allow, "{:?}", decision.judged);
}

#[test]
fn the_exact_key_names_the_folder_and_refuses_a_computed_word() {
    let toy = Toy::new();
    let set = RuleSet::assemble(None, Some(&toy.root));
    // A floor: no rule to keep, so the request itself is the key.
    let here = decide(
        &set,
        &toy.context(true),
        &Call::Terminal { command: "eval ls" },
    );
    let elsewhere = decide(
        &set,
        &Context {
            cwd: Some(toy.root.join("src")),
            ..toy.context(true)
        },
        &Call::Terminal { command: "eval ls" },
    );
    assert_eq!(here.action, Action::Ask);
    assert!(!here.keepable && here.exact_reusable, "{:?}", here.judged);
    assert_ne!(here.rule_key, elsewhere.rule_key);
    let computed = decide(
        &set,
        &toy.context(true),
        &Call::Terminal {
            command: "eval \"$X\"",
        },
    );
    assert!(!computed.exact_reusable, "{:?}", computed.judged);
    let plain = decide(
        &set,
        &toy.context(true),
        &Call::Terminal {
            command: "curl -s https://example.com",
        },
    );
    assert!(plain.keepable || plain.exact_reusable, "{:?}", plain.judged);
}

#[test]
fn a_changed_terminal_environment_asks_before_every_command() {
    let toy = Toy::new();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let decision = decide(
        &set,
        &Context {
            env_changed: vec!["PAGER".to_string()],
            ..toy.context(true)
        },
        &Call::Terminal { command: "git log" },
    );
    assert_eq!(decision.action, Action::Ask);
    assert!(
        codes(&decision).contains(&"env_changed"),
        "{:?}",
        decision.judged
    );
}

fn ask(session_id: &str, command: &str, cwd: &Path) -> Ask {
    Ask {
        run_workdir: None,
        session_id: session_id.to_string(),
        lineage: Vec::new(),
        tool_name: "terminal".to_string(),
        command: Some(command.to_string()),
        workdir: None,
        cwd: Some(cwd.to_string_lossy().into_owned()),
        paths: Vec::new(),
        paths_unread: false,
        text: None,
        path: None,
        env_changed: Vec::new(),
        env_unknown: false,
        model: None,
        target: None,
        process_command: None,
        edit_old: None,
        edit_new: None,
        edit_patch: None,
        edit_old_len: None,
        edit_new_len: None,
        edit_patch_len: None,
        edit_truncated: false,
        patch_mode: None,
        mode_only: false,
    }
}

#[test]
fn this_session_keeps_the_rule_as_the_person_edited_it() {
    let toy = Toy::new();
    let session_id = format!("pass3-session-{}", uuid::Uuid::new_v4().simple());
    let first = answer(
        &ask(&session_id, "curl -s https://example.com/a", &toy.root),
        Some(&toy.root),
        true,
    );
    assert_eq!(first["action"], "ask", "{first}");
    let key = first["card"]["card_id"].as_str().unwrap().to_string();
    // The person narrowed the rule on the card before "this session".
    let kept = vec![super::Kept {
        tool: "terminal".into(),
        pattern: "curl -s https://example.com/*".into(),
        subject: "curl -s https://example.com/a".into(),
    }];
    assert_eq!(
        session::keep(
            &key,
            &kept,
            &crate::code::auto::authority::PersonGesture::for_tests()
        ),
        Ok(1)
    );
    let again = answer(
        &ask(&session_id, "curl -s https://example.com/b", &toy.root),
        Some(&toy.root),
        true,
    );
    assert_eq!(again["action"], "allow", "{again}");
    // What the edited rule no longer covers is asked again.
    let other = answer(
        &ask(&session_id, "curl -s https://evil.example/x", &toy.root),
        Some(&toy.root),
        true,
    );
    assert_eq!(other["action"], "ask", "{other}");
    // Another session holds nothing.
    let stranger = answer(
        &ask(
            "pass3-someone-else",
            "curl -s https://example.com/b",
            &toy.root,
        ),
        Some(&toy.root),
        true,
    );
    assert_eq!(stranger["action"], "ask");
    // A rule that no longer matches its own request is refused, on the
    // stranger's own card.
    let wrong = vec![super::Kept {
        tool: "terminal".into(),
        pattern: "git status".into(),
        subject: "curl -s https://example.com/b".into(),
    }];
    let stranger_card = stranger["card"]["card_id"].as_str().unwrap().to_string();
    assert!(session::keep(
        &stranger_card,
        &wrong,
        &crate::code::auto::authority::PersonGesture::for_tests()
    )
    .is_err());
}

#[test]
fn this_session_holds_an_exact_request_only_when_every_word_is_known() {
    let toy = Toy::new();
    let session_id = format!("pass3-exact-{}", uuid::Uuid::new_v4().simple());
    let plain = answer(
        &ask(&session_id, "eval ls", &toy.root),
        Some(&toy.root),
        true,
    );
    assert_eq!(plain["action"], "ask");
    assert_eq!(plain["card"]["session"], true, "{plain}");
    let key = plain["card"]["card_id"].as_str().unwrap().to_string();
    assert_eq!(
        session::keep(
            &key,
            &[],
            &crate::code::auto::authority::PersonGesture::for_tests()
        ),
        Ok(1)
    );
    let again = answer(
        &ask(&session_id, "eval ls", &toy.root),
        Some(&toy.root),
        true,
    );
    assert_eq!(again["action"], "allow", "{again}");
    // The same text in another folder is another request.
    let elsewhere = answer(
        &ask(&session_id, "eval ls", &toy.root.join("src")),
        Some(&toy.root),
        true,
    );
    assert_eq!(elsewhere["action"], "ask");
    // A word computed when the command runs: never held.
    let computed = answer(
        &ask(&session_id, "eval \"$X\"", &toy.root),
        Some(&toy.root),
        true,
    );
    assert_eq!(computed["card"]["session"], false, "{computed}");
    let key = computed["card"]["card_id"].as_str().unwrap().to_string();
    assert!(session::keep(
        &key,
        &[],
        &crate::code::auto::authority::PersonGesture::for_tests()
    )
    .is_err());
}
