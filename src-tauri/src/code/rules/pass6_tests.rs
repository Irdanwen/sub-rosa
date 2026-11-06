//! Pass 6 of lot C3.1 (ADR-0126, sixth addendum), after the fourth audit:
//! the kind of a link is read by the one reader of options, and a copy
//! into a folder is judged on the files it replaces. One test per guard;
//! each fails when its guard is removed (`_pilot/rules/mutations8.log`).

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

/// The audit's world: `nm/pkg/index.js` is a hard link of a file out of
/// the project (a package store), `sub/config` one of `.git/config`.
fn world() -> Toy {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "a\n").unwrap();
    std::fs::write(toy.root.join(".git/config"), "[core]\n").unwrap();
    let store = toy.home.join("store");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("index.js"), "original\n").unwrap();
    std::fs::create_dir_all(toy.root.join("nm/pkg")).unwrap();
    std::fs::hard_link(store.join("index.js"), toy.root.join("nm/pkg/index.js")).unwrap();
    std::fs::create_dir_all(toy.root.join("patch")).unwrap();
    std::fs::write(toy.root.join("patch/index.js"), "patched\n").unwrap();
    std::fs::write(toy.root.join("patch/config"), "[core]\n").unwrap();
    std::fs::create_dir_all(toy.root.join("sub")).unwrap();
    std::fs::hard_link(toy.root.join(".git/config"), toy.root.join("sub/config")).unwrap();
    std::fs::create_dir_all(toy.root.join("dist")).unwrap();
    toy
}

/// `ln -Ss A B` is `ln -S s A B` (a backup suffix, GNU): a hard link. The
/// link's kind comes from the schema's reading of the cluster, never from a
/// letter found in a word.
#[test]
fn the_kind_of_a_link_is_read_by_the_schema() {
    let toy = world();
    let abs = toy.root.join(".git/config").to_string_lossy().into_owned();
    for command in [
        format!("ln -Ss {abs} cfg"),
        format!("ln -S.bs {abs} cfg"),
        "ln -Ss .git/config cfg".to_string(),
        "cp -ls .git/config cfg".to_string(),
    ] {
        asked(&toy, &command, "protected_path");
    }
    // A real `-s`, alone or in a cluster: symbolic.
    for command in ["ln -fs .git/config cfg", "ln -sf ../.git src/g"] {
        asked(&toy, command, "link_created");
    }
}

/// `-t DIR` and `-SX` take their value, attached or apart: the source of a
/// hard link made into a folder is written; a symbolic link into a folder
/// an option names is asked.
#[test]
fn an_option_value_attached_or_apart_is_the_options() {
    let toy = world();
    let abs = toy.root.join(".git/config").to_string_lossy().into_owned();
    for command in [
        format!("ln -tsub {abs}"),
        format!("ln -t sub {abs}"),
        "ln -tsub .git/config".to_string(),
        "ln --target-directory=sub .git/config".to_string(),
        format!("ln -T {abs} cfg"),
    ] {
        asked(&toy, &command, "protected_path");
    }
    asked(&toy, "ln -s -tsub ../README.md", "link_created");
    // The folder `-tX` names makes `README.md` point to `sub/README.md`.
    asked(&toy, "ln -s -tsub README.md", "link_created");
}

/// A hard link's absolute source is a path written, never exempted.
#[test]
fn a_hard_links_absolute_source_is_written() {
    let toy = world();
    let abs = toy.root.join(".git/config").to_string_lossy().into_owned();
    asked(&toy, &format!("ln {abs} cfg"), "protected_path");
    asked(&toy, "ln ~/store/index.js js", "external_directory");
}

/// A copy into a folder replaces `folder/<name>`: judged as a write, a file
/// with another name on disk included.
#[test]
fn a_copy_into_a_folder_is_judged_on_the_file_it_replaces() {
    let toy = world();
    for command in [
        "cp patch/index.js nm/pkg/",
        "cp patch/index.js nm/pkg",
        "cp patch/config sub/",
    ] {
        asked(&toy, command, "hard_linked");
    }
    // Nothing to replace: a copy as any other.
    assert_eq!(
        decision(&toy, "cp patch/index.js dist/", true),
        Action::Allow
    );
    // A rename replaces the entry and writes through no link.
    assert_eq!(
        decision(&toy, "mv patch/index.js nm/pkg/", true),
        Action::Allow
    );
}

/// A recursive copy replaces the source tree's files at their place under
/// the destination, under both readings of a trailing `/`.
#[test]
fn a_recursive_copy_is_judged_on_every_file_it_replaces() {
    let toy = world();
    for command in [
        "cp -R patch/ nm/pkg/",
        "cp -R patch/. nm/pkg",
        "cp -a patch/ nm/pkg",
    ] {
        asked(&toy, command, "hard_linked");
    }
    // `cp -R patch nm` replaces `nm/patch/...`: nothing there yet.
    assert_eq!(decision(&toy, "cp -R patch dist", true), Action::Allow);
}

/// What a copy replaces is not computed past a ceiling, nor for a source
/// not on the disk: asked.
#[test]
fn a_copy_whose_replaced_files_are_not_known_is_asked() {
    let toy = world();
    let big = toy.root.join("big");
    std::fs::create_dir_all(&big).unwrap();
    for n in 0..1_100 {
        std::fs::write(big.join(format!("{n}.txt")), "x").unwrap();
    }
    asked(&toy, "cp -R big/ dist/", "copy_too_large");
    asked(&toy, "cp missing.txt dist/", "copy_unknown");
    asked(&toy, "cp -t dist patch/index.js", "copy_unknown");
}

/// No function of the decision reads a command's options by itself: they
/// come from the schema's one reader (the cause of F5 and K1). A word's
/// leading `-` is looked at in `decide.rs` only where a line says it is not
/// an option reading.
#[test]
fn the_decision_reads_no_option_by_itself() {
    let source = include_str!("decide.rs");
    let lines: Vec<&str> = source.lines().collect();
    let mut readers = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let reads = [
            "starts_with('-')",
            "starts_with(\"-",
            "contains('s')",
            "contains('l')",
        ]
        .iter()
        .any(|form| line.contains(form));
        if !reads || line.trim_start().starts_with("//") {
            continue;
        }
        let marked = lines[at.saturating_sub(6)..at]
            .iter()
            .any(|before| before.contains("Not an option reading"));
        if !marked {
            readers.push(format!("decide.rs:{}: {}", at + 1, line.trim()));
        }
    }
    assert!(
        readers.is_empty(),
        "options read outside the schema: {readers:#?}"
    );
    // The schema reads no option from a word's letters either, outside its
    // cluster reader: the old readers of links are gone.
    let schema = include_str!("schema.rs");
    for gone in ["fn creates_symbolic_link", "fn creates_hard_link"] {
        assert!(!schema.contains(gone), "{gone} is back");
    }
    let readers_source = include_str!("shell_readers.rs");
    assert!(!readers_source.contains("fn sed_in_place_scripts"));
}
