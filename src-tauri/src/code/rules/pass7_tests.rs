//! Pass 7 of lot C3.1 (ADR-0126, seventh addendum), after the fifth audit:
//! the folders a copy writes on its way. Each test fails when its guard is
//! removed (`_pilot/rules/mutations9.log`).

use super::decide::Decision;
use super::tests::Toy;
use super::{Action, RuleSet};

fn codes(decision: &Decision) -> Vec<&'static str> {
    decision
        .judged
        .iter()
        .flat_map(|judged| judged.reasons.iter().map(|reason| reason.code))
        .collect()
}

/// `$'a\ b'` is `a\ b` for bash 3.2 and 5 alike (an unknown escape keeps
/// its backslash): no longer read as `a b`, the word is not understood.
#[test]
fn an_escape_bash_does_not_know_is_not_read() {
    let toy = Toy::new();
    let decision = toy.run("cat $'a\\ b'");
    assert_ne!(decision.action, Action::Allow, "{:?}", decision.judged);
    assert!(
        codes(&decision).contains(&"ansi_c_escape"),
        "{:?}",
        decision.judged
    );
    assert_eq!(toy.run("echo $'a\\tb'").action, Action::Allow);
}

/// A1: `tree/pkg` is a link to a folder out of the project. A recursive
/// copy of `patch/pkg` into `tree/` writes through it, though no file is
/// there yet: the folder on the way is judged as a write.
#[test]
#[cfg(unix)]
fn a_folder_a_copy_writes_through_is_judged() {
    let toy = Toy::new();
    let outside = toy.home.join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(toy.root.join("tree")).unwrap();
    std::os::unix::fs::symlink(&outside, toy.root.join("tree/pkg")).unwrap();
    std::fs::create_dir_all(toy.root.join("patch/pkg")).unwrap();
    std::fs::write(toy.root.join("patch/pkg/index.js"), "x\n").unwrap();
    let set = RuleSet::assemble(None, Some(&toy.root));
    for command in ["cp -R patch/pkg tree/", "cp -a patch/pkg tree"] {
        for sandboxed in [true, false] {
            let decision = toy.run_with(&set, command, sandboxed);
            assert_ne!(decision.action, Action::Allow, "{command}");
            assert!(
                codes(&decision).contains(&"external_directory"),
                "{command}: {:?}",
                decision.judged
            );
        }
    }
    // A copy into a new folder of the project is as before.
    std::fs::create_dir_all(toy.root.join("dist")).unwrap();
    assert_eq!(
        toy.run_with(&set, "cp -R patch/pkg dist/", true).action,
        Action::Allow
    );
}
