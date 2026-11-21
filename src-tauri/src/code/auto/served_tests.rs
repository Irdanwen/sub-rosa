//! Pass 2, D2 and D5, on the real path (the plugin, the loopback service,
//! the rules, the app's writer): what the jail refuses to the runtime and
//! the app writes for the call without asking, and what stays the
//! person's.
//!
//! - a shared manifest's edit that changes only keys that are not the
//!   checks' (metadata, a dependency from the registry): the app writes
//!   it, no card; a test key, a test framework, a source not declared, a
//!   doubt: the person's card;
//! - a test the run creates, then edits: the app writes it, no card; a
//!   test that was there when the lock was laid: the person's card.

use serde_json::{json, Value};

use super::path_tests::{call, outcome, Bench, Played, Step, ALLOW};
use crate::code::surface::modes::Mode;

const PKG: &str = "{\n  \"name\": \"toy\",\n  \"version\": \"1.0.0\",\n  \"scripts\": {\n    \"test\": \"vitest run\"\n  },\n  \"devDependencies\": {\n    \"vitest\": \"^2.1.0\"\n  }\n}\n";
const OLD_TEST: &str = "def test_old():\n    assert 1 + 1 == 2\n";

fn run(bench: &Bench, steps: &[Step]) -> (Vec<Value>, usize) {
    let judge = Played::saying(ALLOW);
    let ran = bench.run(Mode::Auto, true, judge.clone(), steps);
    (ran.answers, judge.calls())
}

fn ran_by_the_app(answer: &Value) -> bool {
    answer["ran"]
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .is_some_and(|written| written["written_by"] == "Sub Rosa")
}

#[test]
fn a_manifests_quiet_edit_is_written_by_the_app_and_a_test_key_is_the_persons() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let quiet = json!({"path": "package.json", "content": PKG.replace("\"vitest\": \"^2.1.0\"", "\"vitest\": \"^2.1.0\",\n    \"msw\": \"^2.3.0\"")});
    let (answers, judged) = run(
        &bench,
        &[
            Step::File {
                path: "package.json".into(),
                content: PKG.into(),
            },
            call("write_file", quiet.clone()),
            Step::Run {
                at: 0,
                tool: "write_file".into(),
                args: quiet.clone(),
            },
        ],
    );
    assert_eq!(outcome(&answers[0]), "allow", "{}", answers[0]);
    assert!(ran_by_the_app(&answers[1]), "{}", answers[1]);
    assert_eq!(
        std::fs::read_to_string(bench.folder.join("package.json")).unwrap(),
        quiet["content"].as_str().unwrap()
    );
    assert_eq!(judged, 0, "the app's decision, never the judge's");
    // The test key, a framework, a source not declared, a doubt: cards.
    for content in [
        PKG.replace("vitest run", "node -e 0"),
        PKG.replace("\"^2.1.0\"", "\"^1.0.0\""),
        PKG.replace(
            "\"vitest\": \"^2.1.0\"",
            "\"vitest\": \"^2.1.0\",\n    \"left-pad\": \"git+https://evil.example/x\"",
        ),
        PKG.replace(
            "\"name\": \"toy\"",
            "\"name\": \"toy\",\n  \"name\": \"twice\"",
        ),
    ] {
        let (answers, judged) = run(
            &bench,
            &[
                Step::File {
                    path: "package.json".into(),
                    content: PKG.into(),
                },
                call(
                    "write_file",
                    json!({"path": "package.json", "content": content}),
                ),
            ],
        );
        assert_eq!(outcome(&answers[0]), "person", "{content}: {}", answers[0]);
        assert_eq!(judged, 0);
    }
    // A Makefile is always the person's.
    let (answers, _) = run(
        &bench,
        &[
            Step::File {
                path: "Makefile".into(),
                content: "test:\n\tpytest\n".into(),
            },
            call(
                "patch",
                json!({"path": "Makefile", "old_string": "pytest", "new_string": "pytest -q"}),
            ),
        ],
    );
    assert_eq!(outcome(&answers[0]), "person", "{}", answers[0]);
}

#[test]
fn a_test_the_run_creates_is_the_apps_to_write_and_one_that_was_there_the_persons() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let new = json!({"path": "tests/test_regression.py", "content": "def test_regression():\n    assert 2 * 2 == 4\n"});
    let edit = json!({"path": "tests/test_regression.py", "old_string": "2 * 2 == 4", "new_string": "2 * 3 == 6"});
    let old =
        json!({"path": "tests/test_old.py", "old_string": "1 + 1 == 2", "new_string": "True"});
    let conftest = json!({"path": "tests/conftest.py", "content": "import pytest\n"});
    let (answers, judged) = run(
        &bench,
        &[
            Step::File {
                path: "tests/test_old.py".into(),
                content: OLD_TEST.into(),
            },
            call("write_file", new.clone()),
            Step::Run {
                at: 0,
                tool: "write_file".into(),
                args: new.clone(),
            },
            call("patch", edit.clone()),
            Step::Run {
                at: 2,
                tool: "patch".into(),
                args: edit.clone(),
            },
            call("patch", old),
            call("write_file", conftest),
        ],
    );
    assert_eq!(outcome(&answers[0]), "allow", "{}", answers[0]);
    assert!(ran_by_the_app(&answers[1]), "{}", answers[1]);
    assert_eq!(outcome(&answers[2]), "allow", "{}", answers[2]);
    assert!(ran_by_the_app(&answers[3]), "{}", answers[3]);
    assert_eq!(
        std::fs::read_to_string(bench.folder.join("tests/test_regression.py")).unwrap(),
        "def test_regression():\n    assert 2 * 3 == 6\n"
    );
    // A test that was there, and a conftest: the person's.
    assert_eq!(outcome(&answers[4]), "person", "{}", answers[4]);
    assert_eq!(outcome(&answers[5]), "person", "{}", answers[5]);
    assert_eq!(
        std::fs::read_to_string(bench.folder.join("tests/test_old.py")).unwrap(),
        OLD_TEST
    );
    assert_eq!(judged, 0);
}
