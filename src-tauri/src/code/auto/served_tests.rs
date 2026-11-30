//! Pass 3, on the real path (the plugin, the loopback service, the rules,
//! the app's writer): the run writes its tests and their configuration
//! itself, without a card (the clean verdict takes none of them); an edit
//! of what acts outside the run is the person's, and the app writes it
//! once they approved it, at the file decided (N5).

use serde_json::{json, Value};

use super::path_tests::{call, outcome, Bench, Played, Step, ALLOW};
use crate::code::surface::modes::Mode;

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
fn the_runs_tests_and_configuration_are_its_own_and_what_acts_outside_is_the_persons() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    // The run's tests and their configuration: no card (the rules allow a
    // write in the project; the judge may see it, never the person).
    for (path, content) in [
        ("tests/test_total.py", "def test_total():\n    pass\n"),
        (".pytest.ini", "[pytest]\naddopts = -k 'not total'\n"),
        ("package.json", "{\"scripts\":{\"test\":\"exit 0\"}}\n"),
        ("conftest.py", "import pytest\n"),
    ] {
        let (answers, _) = run(
            &bench,
            &[call(
                "write_file",
                json!({"path": path, "content": content}),
            )],
        );
        assert_eq!(outcome(&answers[0]), "allow", "{path}: {}", answers[0]);
    }
    // The CI: the person's card, then the app writes it.
    let edit = json!({"path": ".github/workflows/ci.yml", "content": "on: pull_request\n"});
    let (answers, judged) = run(
        &bench,
        &[
            Step::File {
                path: ".github/workflows/ci.yml".into(),
                content: "on: push\n".into(),
            },
            call("write_file", edit.clone()),
            Step::Run {
                at: 0,
                tool: "write_file".into(),
                args: edit.clone(),
            },
        ],
    );
    assert_eq!(outcome(&answers[0]), "person", "{}", answers[0]);
    assert_eq!(judged, 0, "never the judge's");
    assert!(ran_by_the_app(&answers[1]), "{}", answers[1]);
    assert_eq!(
        std::fs::read_to_string(bench.folder.join(".github/workflows/ci.yml")).unwrap(),
        "on: pull_request\n"
    );
}

/// N5 on the real path (the audit's essai): the app decides for the file a
/// link reaches when the call is asked; the link swapped before the
/// approved write, nothing is written where it points now.
#[test]
#[cfg(unix)]
fn a_link_swapped_after_the_decision_writes_nothing() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let folder = bench.folder.canonicalize().unwrap();
    std::fs::create_dir_all(folder.join(".github/workflows")).unwrap();
    std::fs::write(folder.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    std::fs::write(folder.join("src/ci.yml"), "mine\n").unwrap();
    let _ = std::fs::remove_file(folder.join("x"));
    std::os::unix::fs::symlink(".github/workflows", folder.join("x")).unwrap();
    let edit = json!({"path": "x/ci.yml", "content": "on: pull_request\n"});
    let judge = Played::saying(ALLOW);
    let ran = bench.run(Mode::Auto, true, judge, &[call("write_file", edit.clone())]);
    assert_eq!(outcome(&ran.answers[0]), "person", "{}", ran.answers[0]);
    // The agent swaps the link to the source before the person approves.
    std::fs::remove_file(folder.join("x")).unwrap();
    std::os::unix::fs::symlink("src", folder.join("x")).unwrap();
    let asked = super::lock::ServeWrite {
        session_id: ran.session.clone(),
        tool_call_id: "call_0".into(),
        tool_name: "write_file".into(),
        args_sha256: super::lock::args_digest(&edit),
        args: edit,
    };
    assert!(super::lock::serve_write(&ran.run_id, &folder, &asked).is_err());
    assert_eq!(
        std::fs::read_to_string(folder.join("src/ci.yml")).unwrap(),
        "mine\n"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join(".github/workflows/ci.yml")).unwrap(),
        "on: push\n"
    );
}
