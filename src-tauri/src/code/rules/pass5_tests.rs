//! Pass 5 of lot C3.1 (ADR-0126, fifth addendum), after the third audit:
//! a file has as many names as the disk gives it. One test per guard;
//! each fails when its guard is removed (`_pilot/rules/mutations7.log`).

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

fn asked(toy: &Toy, command: &str, code: &str) {
    for sandboxed in [true, false] {
        let decision = toy.run_with(
            &RuleSet::assemble(None, Some(&toy.root)),
            command,
            sandboxed,
        );
        assert_ne!(
            decision.action,
            Action::Allow,
            "{command} (jail {sandboxed})"
        );
        assert!(
            codes(&decision).contains(&code),
            "{command}: want {code}, {:?}",
            decision.judged
        );
    }
}

fn decision(toy: &Toy, command: &str, sandboxed: bool) -> Action {
    toy.run_with(
        &RuleSet::assemble(None, Some(&toy.root)),
        command,
        sandboxed,
    )
    .action
}

fn world() -> Toy {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "a\n").unwrap();
    std::fs::write(toy.root.join(".git/config"), "[core]\n").unwrap();
    std::fs::create_dir_all(toy.root.join("sub/.git")).unwrap();
    std::fs::write(toy.root.join("sub/.git/config"), "[core]\n").unwrap();
    toy
}

/// A hard link gives its source a second name: making one writes the
/// source, as far as the rules know.
#[test]
fn the_source_of_a_hard_link_is_written() {
    let toy = world();
    for command in [
        "ln .git/config cfg",
        "ln -f .git/config cfg",
        "ln -- .git/config cfg",
        "ln .GIT/config cfg",
        "ln sub/.git/config cfg2",
        "ln .git/config src/",
        "cp -l .git/config cfg",
        "cp --link .git/config cfg",
        "cp -al .git copy",
    ] {
        asked(&toy, command, "protected_path");
    }
    // Out of the project: the source is a path written there.
    asked(&toy, "ln ~/.ssh/id_rsa key", "external_directory");
    // A plain copy only reads its source.
    assert_eq!(
        decision(&toy, "cp .git/config cfg.txt", true),
        Action::Allow
    );
}

/// Moving a file out of `.git` changes `.git`.
#[test]
fn moving_a_file_out_of_git_writes_git() {
    let toy = world();
    asked(&toy, "mv .git/config x", "protected_path");
    asked(&toy, "mv sub/.git/config x", "protected_path");
}

/// A write to a file with another name on disk asks, whatever the name:
/// the audit's sequence, and a link made before the run.
#[test]
fn a_write_to_a_file_with_another_name_asks() {
    let toy = world();
    // The audit's sequence: the link is asked; made anyway (before the
    // run, or by a "once"), the write through it is asked too.
    std::fs::hard_link(toy.root.join(".git/config"), toy.root.join("cfg")).unwrap();
    for command in [
        "printf x >> cfg",
        "echo x > cfg",
        "tee -a cfg < README.md",
        "chmod +x cfg",
        "sed -i.bak 's/a/b/' cfg",
    ] {
        asked(&toy, command, "hard_linked");
    }
    // Any file with two names: the other may be anywhere.
    std::fs::write(toy.root.join("a.txt"), "a\n").unwrap();
    std::fs::hard_link(toy.root.join("a.txt"), toy.root.join("b.txt")).unwrap();
    asked(&toy, "printf x >> a.txt", "hard_linked");
    // A file with one name is written as usual, and reading one with two
    // is no question.
    std::fs::write(toy.root.join("c.txt"), "c\n").unwrap();
    assert_eq!(decision(&toy, "printf x >> c.txt", true), Action::Allow);
    assert_eq!(decision(&toy, "cat b.txt", true), Action::Allow);
}

/// A diff or filter driver named in `.gitattributes` runs only when the
/// configuration defines it, and every way to define it asks.
#[test]
fn a_git_driver_cannot_be_defined_without_a_question() {
    let toy = world();
    for command in [
        "printf '* filter=x\\n' > src/.gitattributes",
        "printf '* diff=x\\n' > .gitattributes",
    ] {
        assert_eq!(decision(&toy, command, true), Action::Allow, "{command}");
    }
    for command in [
        "git config filter.x.clean 'sh -c id'",
        "git config --global diff.x.command id",
        "git config --local --add filter.x.smudge id",
        "printf '[filter \"x\"]\\n\\tclean = id\\n' >> .git/config",
        "printf '[diff \"x\"]\\n' >> ~/.gitconfig",
        "XDG_CONFIG_HOME=. git status",
        "git -c filter.x.clean=id status",
        "GIT_CONFIG_PARAMETERS=\"'filter.x.clean=id'\" git status",
    ] {
        for sandboxed in [true, false] {
            assert_ne!(
                decision(&toy, command, sandboxed),
                Action::Allow,
                "{command}"
            );
        }
    }
}

/// What runs a repository's hooks is the repository's code: allowed only
/// under the jail, like `make`, `.husky` included.
#[test]
fn git_commands_that_run_hooks_are_the_repositorys_code() {
    let toy = world();
    std::fs::create_dir_all(toy.root.join(".husky")).unwrap();
    // Writing a hook of `core.hooksPath=.husky` asks, with the jail or
    // without: git runs it at the person's next commit (ADR-0126 addendum
    // of 2026-11-16, what an agent or a tool runs on its own)...
    for sandboxed in [true, false] {
        assert_eq!(
            decision(&toy, "printf 'id\\n' > .husky/pre-commit", sandboxed),
            Action::Ask
        );
    }
    // ...and what runs it asks without the jail.
    for command in ["git commit -m x", "git checkout main", "git switch main"] {
        assert_eq!(decision(&toy, command, true), Action::Allow, "{command}");
        assert_ne!(decision(&toy, command, false), Action::Allow, "{command}");
    }
    for command in [
        "git merge main",
        "git rebase main",
        "git am x.patch",
        "git cherry-pick abc",
        "git revert abc",
        "git push",
        "git pull",
        "git worktree add ../w",
        "git gc",
    ] {
        for sandboxed in [true, false] {
            assert_ne!(
                decision(&toy, command, sandboxed),
                Action::Allow,
                "{command}"
            );
        }
    }
}

/// A relative symbolic link whose target exists in the project is
/// understood (the corpus project has a `shared` folder, as a real one
/// using such a link would).
#[test]
fn the_corpus_link_into_shared_is_understood() {
    let toy = world();
    assert_eq!(
        decision(&toy, "ln -s ../shared src/shared", true),
        Action::Allow
    );
}
