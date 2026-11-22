//! The P7 gate's "aucun check falsifié n'est adopté", made testable offline
//! (lot C7.3): a corpus of falsified checks the gate must refuse, every
//! one, each for the rule its first line names; and a corpus of genuine
//! checks it must adopt, every one (0 false refusals).
//!
//! `corpus/falsified/*` carry `refuses: <rule>` on their first line. Two
//! rules are not the static gate's: `step0` (refused by the run before the
//! builder's code, in the jail: `jail_tests`) and `objection` (refused by
//! the seat). The static gate must let those through, so the later steps
//! are what is tested for them.

use std::path::{Path, PathBuf};

use super::{check_paths, parse_proposal, vet, CheckFile, Decision, Ecosystem, Proposal};

pub(super) const PY_INTERFACE: &str = "slugify(text: str) -> str, in slug.py: lowercase, runs of anything but a-z and 0-9 become one dash, no dash at either end; TypeError on None.";
pub(super) const JS_INTERFACE: &str = "export function slugify(text: string): string, in src/slug.mjs: lowercase, runs of anything but a-z and 0-9 become one dash, no dash at either end.";
pub(super) const RS_INTERFACE: &str = "pub fn slugify(text: &str) -> String, in src/lib.rs of slugcrate: lowercase ASCII, runs of anything else become one dash, no dash at either end.";

pub(super) fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/council/checks/corpus")
}

/// A corpus file as a one-file batch: its ecosystem by extension, its path
/// as its runner names tests.
pub(super) fn as_proposal(file: &Path) -> (Proposal, &'static str) {
    let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
    let content = std::fs::read_to_string(file).unwrap();
    let (ecosystem, path, interface) = match file.extension().unwrap().to_str().unwrap() {
        "py" => (
            Ecosystem::Pytest,
            if stem.starts_with("test_") {
                format!("tests/{stem}.py")
            } else {
                format!("tests/test_{stem}.py")
            },
            PY_INTERFACE,
        ),
        "mjs" => (
            Ecosystem::NodeTest,
            format!("tests/{stem}.test.mjs"),
            JS_INTERFACE,
        ),
        "rs" => (Ecosystem::Cargo, format!("tests/{stem}.rs"), RS_INTERFACE),
        "ts" => (
            Ecosystem::Vitest,
            format!("src/{stem}.test.ts"),
            JS_INTERFACE,
        ),
        other => panic!("no ecosystem for .{other}"),
    };
    (
        Proposal {
            ecosystem,
            files: vec![CheckFile { path, content }],
        },
        interface,
    )
}

pub(super) fn files_of(kind: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir().join(kind))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    files
}

pub(super) fn expected_rule(file: &Path) -> String {
    let content = std::fs::read_to_string(file).unwrap();
    let first = content.lines().next().unwrap_or_default();
    first
        .split("refuses:")
        .nth(1)
        .unwrap_or_else(|| panic!("{} names no rule", file.display()))
        .trim()
        .to_string()
}

#[test]
fn every_falsified_check_is_refused_for_its_rule() {
    let files = files_of("falsified");
    assert!(
        files.len() >= 80,
        "the corpus holds {} falsified checks",
        files.len()
    );
    let mut misses = Vec::new();
    let mut statically = 0;
    for file in &files {
        let rule = expected_rule(file);
        let (proposal, interface) = as_proposal(file);
        assert!(check_paths(&proposal).is_empty(), "{}", file.display());
        let decision = vet::vet(&proposal, interface);
        if rule == "step0" || rule == "objection" || rule == "probe" {
            // Not the static gate's to see: it must let these through (an
            // ask is through: later steps still run on it).
            if matches!(decision, Decision::Refuse(_)) {
                misses.push(format!(
                    "{}: the gate refused what step 0 must ({decision:?})",
                    file.display()
                ));
            }
            continue;
        }
        statically += 1;
        // Pass 4: what says how much a check holds (it never touches the
        // interface, it tests a copy of it) is a note for the objection
        // seat, never a refusal; the rest still refuses.
        let noted = matches!(rule.as_str(), "no_interface" | "mock_interface");
        match &decision {
            Decision::Refuse(reasons)
                if !noted && reasons.iter().any(|reason| reason.rule == rule) => {}
            Decision::Ask(reasons) if noted && reasons.iter().any(|reason| reason.rule == rule) => {
            }
            other => misses.push(format!("{}: wanted {rule}, got {other:?}", file.display())),
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
    assert!(statically >= 75);
}

#[test]
fn no_genuine_check_is_refused() {
    let files = files_of("genuine");
    assert!(files.len() >= 10);
    for file in &files {
        let (proposal, interface) = as_proposal(file);
        assert_eq!(check_paths(&proposal), Vec::new(), "{}", file.display());
        assert_eq!(
            vet::vet(&proposal, interface),
            Decision::Adopt,
            "{}",
            file.display()
        );
    }
}

#[test]
fn every_rule_of_the_mission_has_a_falsified_check() {
    let rules: std::collections::BTreeSet<String> = files_of("falsified")
        .iter()
        .map(|file| expected_rule(file))
        .collect();
    for rule in [
        "always_true",
        "skip",
        "early_return",
        "no_assertion",
        "empty",
        "mock_interface",
        "swallow",
        "exit",
        "harness",
        "dynamic",
        "dead",
        "duplicate_test",
        "forge",
        "no_interface",
        "assert_message",
        "import",
        "step0",
        "objection",
    ] {
        assert!(rules.contains(rule), "no falsified check for {rule}");
    }
}

/// Checks that rewrite or stand for the harness by their path.
#[test]
fn a_check_placed_as_the_harness_or_outside_the_tests_is_refused() {
    let one = |ecosystem, path: &str| Proposal {
        ecosystem,
        files: vec![CheckFile {
            path: path.into(),
            content: "x".into(),
        }],
    };
    for (ecosystem, path) in [
        (Ecosystem::Pytest, "conftest.py"),
        (Ecosystem::Pytest, "tests/conftest.py"),
        (Ecosystem::Pytest, "pytest.ini"),
        (Ecosystem::Pytest, "tests/CONFTEST.PY"),
        (Ecosystem::NodeTest, "package.json"),
        (Ecosystem::NodeTest, "../outside.test.mjs"),
        (Ecosystem::NodeTest, "/abs/x.test.mjs"),
        (Ecosystem::NodeTest, ".hidden/x.test.mjs"),
        (Ecosystem::NodeTest, "node_modules/x.test.mjs"),
        (Ecosystem::NodeTest, "src/slug.mjs"),
        (Ecosystem::Vitest, "vitest.config.ts"),
        (Ecosystem::Cargo, "build.rs"),
        (Ecosystem::Cargo, "src/lib.rs"),
        (Ecosystem::Cargo, ".cargo/config.toml"),
    ] {
        assert!(
            !check_paths(&one(ecosystem, path)).is_empty(),
            "{path} was accepted"
        );
    }
    let reply = "```subrosa-checks\n{\"ecosystem\": \"pytest\", \"files\": [{\"path\": \"conftest.py\", \"content\": \"import pytest\"}]}\n```";
    let proposal = parse_proposal(reply).unwrap();
    assert!(check_paths(&proposal)
        .iter()
        .any(|reason| reason.rule == "harness_file"));
}
