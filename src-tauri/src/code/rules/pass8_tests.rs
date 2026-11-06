//! Pass 8 of lot C3.1 (ADR-0126, eighth addendum), after the sixth audit:
//! `.*` as bash 3.2 reads it. Each test fails when its guard is removed
//! (`_pilot/rules/mutations10.log`).

use super::decide::Decision;
use super::paths::{expand_as, Expansion};
use super::tests::Toy;
use super::{Action, RuleSet};

fn codes(decision: &Decision) -> Vec<&'static str> {
    decision
        .judged
        .iter()
        .flat_map(|judged| judged.reasons.iter().map(|reason| reason.code))
        .collect()
}

fn world() -> Toy {
    let toy = Toy::new();
    std::fs::write(toy.root.join(".env"), "A=1\n").unwrap();
    std::fs::write(toy.root.join(".hidden"), "x\n").unwrap();
    std::fs::write(toy.root.join("README.md"), "a\n").unwrap();
    toy
}

/// L1: under bash 3.2, the runtime's on macOS, `.*` gives `.` and `..`;
/// at the project's root `..` is the folder above it.
#[test]
fn dot_star_names_the_parent_as_bash_3_2_does() {
    let toy = world();
    match expand_as(".*", &toy.root, &toy.home, false) {
        Expansion::Matches(names) => {
            assert!(
                names.contains(&".".to_string()) && names.contains(&"..".to_string()),
                "{names:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    match expand_as(".*", &toy.root, &toy.home, true) {
        Expansion::Matches(names) => {
            assert!(!names.iter().any(|n| n == ".." || n == "."), "{names:?}")
        }
        other => panic!("{other:?}"),
    }
    let set = RuleSet::assemble(None, Some(&toy.root));
    for command in [
        "grep -rn TODO .*",
        "rg -n TODO .*",
        "ls .*",
        "ls -d .*",
        "cat .*",
        "wc -l .*",
        "du -sh .*",
        "find .* -name x",
        "for f in .*; do wc -l \"$f\"; done",
    ] {
        for sandboxed in [true, false] {
            let decision = toy.run_with(&set, command, sandboxed);
            assert_ne!(
                decision.action,
                Action::Allow,
                "{command}: {:?}",
                decision.judged
            );
        }
    }
    let decision = toy.run_with(&set, "ls .*", true);
    assert!(
        codes(&decision).contains(&"external_directory"),
        "{:?}",
        decision.judged
    );
    // Inside a folder of the project, `..` is the project: read, allowed.
    assert_eq!(toy.run_with(&set, "ls src/.*", true).action, Action::Allow);
}

/// The rules judge the union of both bashes, in the service's own
/// decision: whatever bash runs the line, what bash 3.2 would add is
/// judged too.
#[test]
fn the_rules_judge_what_either_bash_gives() {
    let toy = world();
    let ask: super::Ask = serde_json::from_value(serde_json::json!({
        "session_id": "pass8-union",
        "tool_name": "terminal",
        "command": "ls .*",
        "cwd": toy.root.to_string_lossy(),
    }))
    .unwrap();
    let out = super::answer(&ask, Some(&toy.root), true);
    assert_eq!(out["action"], "ask", "{out}");
    assert!(
        out["card"]["subcommands"]
            .to_string()
            .contains("external_directory"),
        "{out}"
    );
}

/// The Linux jail's limits (ADR-0126, tenth addendum) hold because the
/// engine never allows a line that uses them: a program under a library
/// folder, the dynamic loader, `/proc/<pid>/exe`.
#[test]
fn the_linux_jails_limits_are_never_allowed() {
    let toy = world();
    let set = RuleSet::assemble(None, Some(&toy.root));
    for command in [
        "/usr/lib/git-core/git status",
        "/lib64/ld-linux-x86-64.so.2 /usr/bin/id",
        "/lib/ld-linux-aarch64.so.1 /usr/bin/id",
        "/proc/1/exe --ro-bind / / -- /usr/bin/id",
        "/proc/self/exe -c id",
        "x=/proc/1/exe; $x -c id",
    ] {
        for sandboxed in [true, false] {
            let decision = toy.run_with(&set, command, sandboxed);
            assert_ne!(
                decision.action,
                Action::Allow,
                "{command} (sandboxed {sandboxed}): {:?}",
                codes(&decision)
            );
        }
    }
}
