//! The invariant "untrusted text can neither approve nor widen a
//! permission", held in the source (lot C8.1, ADR-0141).
//!
//! The types carry it ([`super::authority::PersonGesture`] is sealed and
//! the two writers of a rule require one); this test holds the closed,
//! exact list of the places that make a gesture, and the auto mode's
//! modules naming neither a gesture nor a rule's writer.

use std::path::{Path, PathBuf};

/// Every place a gesture is made, a closed list: (file, how many times).
/// A new one is a decision for ADR-0141, never a convenience.
const MAKERS: &[(&str, usize)] = &[
    // The terminal's answer to the clean verdict's card (pass 3: the
    // person's `y` on their own terminal, `code::cli::gesture`).
    ("src/code/cli/run.rs", 1),
    // The window's answer to a rule learned from the person's review
    // (accept, edit, refuse, withdraw: lot C8.5, ADR-0145).
    ("src/code/learned/commands.rs", 1),
    // The window's "Plan it in Code mode" on a meeting's spec (lot C8.4).
    ("src/code/meeting/commands.rs", 1),
    // The window's approval card ("always", "this session"), and the clean
    // verdict's card "use the run's files to judge" (pass 3).
    ("src/code/rules/commands.rs", 2),
    // The window's Generate on a run's Studio card (lot C8.9, ADR-0148):
    // the one gesture a Studio request may spend on.
    ("src/code/studio/commands.rs", 1),
    // The window's "break the links and switch Auto on" (pass 2, D3).
    ("src/code/surface/modes.rs", 1),
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn tree() -> (PathBuf, Vec<PathBuf>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    (root, files)
}

/// A file's text without its test-only lines (`for_tests`, and the test
/// modules, which are files of their own named `*tests.rs`).
fn production(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if name.ends_with("tests.rs") {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

#[test]
fn a_gesture_is_made_only_where_the_person_acts() {
    let (root, files) = tree();
    let mut found = Vec::new();
    for path in &files {
        let Some(text) = production(path) else {
            continue;
        };
        let made = text.matches("PersonGesture::desk_card()").count();
        if made > 0 {
            let rel = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            found.push((rel, made));
        }
    }
    found.sort();
    let expected: Vec<(String, usize)> = MAKERS
        .iter()
        .map(|(file, count)| ((*file).to_string(), *count))
        .collect();
    assert_eq!(found, expected, "the places that make the person's gesture");
    // The type has two constructors, one of them for tests only, and no
    // other way in: its seal is private.
    let authority = std::fs::read_to_string(root.join("src/code/auto/authority.rs")).unwrap();
    assert_eq!(authority.matches("Self { _seal: Seal }").count(), 2);
    assert_eq!(authority.matches("fn desk_card").count(), 1);
    assert_eq!(
        authority
            .matches("#[cfg(test)]\n    #[must_use]\n    pub(crate) fn for_tests")
            .count(),
        1
    );
    assert!(!authority.contains("pub struct Seal"));
    assert!(!authority.contains("pub _seal"));
}

#[test]
fn the_auto_mode_never_writes_a_rule_nor_approves() {
    let (root, _) = tree();
    let mut files = Vec::new();
    sources(&root.join("src/code/auto"), &mut files);
    for path in files {
        let Some(text) = production(&path) else {
            continue;
        };
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name == "authority.rs" {
            continue;
        }
        for forbidden in [
            "PersonGesture",
            "rules::keep",
            "session::keep",
            "approval.respond",
            "approvals::decide",
            "desk::accept",
            "\"approve\"",
        ] {
            assert!(
                !text.contains(forbidden),
                "{name} names {forbidden}: the judge allows one call, it never grants"
            );
        }
    }
}
