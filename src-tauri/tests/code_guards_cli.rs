//! The run's guards end to end (lot C1.6), free: `subrosa-code run` with its
//! real runtime, jail and plugins, and a played model in place of the
//! backend (`fixtures/code_guard_backend.py`), which reports a price on each
//! completion the way Carpe Diem does. Six scenarios: an agent that stops
//! repeating once refused, one that does not, an agent that concludes when
//! the budget is reached, one that does not, a rail that reports no usage,
//! and a turn whose results are too long for the model.
//!
//! Ignored by default: it needs the runtime the app installed in this build's
//! data folder, which CI does not have. Run it with
//! `cargo test --features code-cli --test code_guards_cli -- --ignored --test-threads=1`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(all(feature = "code-cli", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn data_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/xyz.carpediem.subrosa-dev");
    dir.join("hermes-runtime/hermes-agent/venv/bin/python3")
        .exists()
        .then_some(dir)
}

struct Run {
    code: i32,
    events: Vec<Value>,
}

impl Run {
    fn of(&self, kind: &str) -> Vec<&Value> {
        self.events.iter().filter(|e| e["type"] == kind).collect()
    }

    fn finished(&self) -> &Value {
        let last = self.events.last().unwrap();
        assert_eq!(last["type"], "run.finished");
        last
    }
}

fn run(scenario: &str, budget: &str, work: &Path) -> Run {
    let _ = std::fs::remove_file(work.join("backend.log"));
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    std::fs::create_dir_all(work).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_subrosa-code"))
        .args(["run", "--dir"])
        .arg(work)
        .args(["--model", "fake-model", "--budget", budget, "--prompt"])
        .arg(format!("SCENARIO={scenario} please"))
        .env("SUBROSA_DEV_API_KEY", "cdm_played")
        .env("SUBROSA_JUNE_API_BIN", backend)
        .env("GUARD_BACKEND_RAIL", work.join("rail.txt"))
        .env("GUARD_BACKEND_LOG", work.join("backend.log"))
        .current_dir(work)
        .output()
        .unwrap();
    // Shown with a failed test: why the run stopped (another run holding
    // this data folder's lock says so here).
    if !output.status.success() {
        eprintln!(
            "subrosa-code exited {:?}; its stderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let events = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    Run {
        code: output.status.code().unwrap_or(-1),
        events,
    }
}

/// Where the end-to-end runs make their working folders: a folder of the
/// person's caches, whatever `TMPDIR` or the build's target folder is, as
/// the other code CLI tests do (`code_rules_cli`, `code_trust_cli`): the app
/// refuses a system folder (`/tmp`, `/private/...`) as a working folder, so
/// a target folder under `/tmp` (a mutation copy) made every run fail.
fn work_dir(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Caches/subrosa-e2e/code-guards-e2e")
        .join(name)
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_guards_hold_end_to_end() {
    if data_dir().is_none() {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    }

    // Refused at the third identical call, the agent changes course.
    let listens = run("loop-listens", "1", &work_dir("loop-listens"));
    assert_eq!(listens.code, 0);
    // The run's backend is on the `/v1` rail, which reports usage, whatever
    // the app's base (by default `/router`, which reports none).
    let rail = std::fs::read_to_string(work_dir("loop-listens").join("rail.txt")).unwrap();
    assert!(!rail.ends_with("/router"), "{rail}");
    let loops = listens.of("loop.detected");
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0]["count"], 3);
    assert_eq!(loops[0]["stopped"], false);
    assert_eq!(listens.of("tool.completed").len(), 2, "the third call ran");
    assert_eq!(listens.finished()["status"], "completed");

    // It does not: the fifth identical call stops the turn.
    let stubborn = run("loop-stubborn", "1", &work_dir("loop-stubborn"));
    assert_eq!(stubborn.code, 1);
    let loops = stubborn.of("loop.detected");
    assert_eq!(loops.len(), 2);
    assert_eq!(loops[1]["count"], 5);
    assert_eq!(loops[1]["stopped"], true);
    assert_eq!(stubborn.of("tool.completed").len(), 2);
    assert!(stubborn.finished()["reason"]
        .as_str()
        .unwrap()
        .contains("kept repeating"));

    // The budget is reached: no call after it runs, and the agent says
    // what is left.
    let concludes = run("budget-listens", "0.01", &work_dir("budget-listens"));
    assert_eq!(concludes.code, 3);
    assert_eq!(concludes.of("budget.reached").len(), 1);
    let finished = concludes.finished();
    assert_eq!(finished["status"], "budget_exceeded");
    assert!(finished["remaining"]
        .as_str()
        .unwrap()
        .contains("Left to do"));
    assert!(finished["reason"].as_str().unwrap().contains("concluded"));
    let reached_at = concludes
        .events
        .iter()
        .position(|e| e["type"] == "budget.reached")
        .unwrap();
    // The line is seen on the meter's tick: a call let through just before
    // it may still start after the line is written, one at most, and the
    // model asked for it before the line (the played backend's clock).
    let late: Vec<&Value> = concludes.events[reached_at..]
        .iter()
        .filter(|e| e["type"] == "tool.started")
        .collect();
    assert!(late.len() <= 1);
    let line_at =
        chrono::DateTime::parse_from_rfc3339(concludes.events[reached_at]["at"].as_str().unwrap())
            .unwrap();
    let log = std::fs::read_to_string(work_dir("budget-listens").join("backend.log")).unwrap();
    for started in late {
        let id = started["call_id"].as_str().unwrap();
        let asked = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|entry| {
                entry["calls"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|x| x == id))
            })
            .unwrap();
        let asked_at = asked["time"].as_f64().unwrap();
        #[allow(clippy::cast_precision_loss)]
        let line_secs = line_at.timestamp_millis() as f64 / 1000.0;
        assert!(
            asked_at < line_secs,
            "{id} was asked for after the budget line"
        );
    }

    // It goes on calling tools: refused, then the turn is stopped.
    let ignores = run("budget-stubborn", "0.01", &work_dir("budget-stubborn"));
    assert_eq!(ignores.code, 3);
    let finished = ignores.finished();
    assert_eq!(finished["status"], "budget_exceeded");
    assert!(finished["reason"]
        .as_str()
        .unwrap()
        .contains("did not conclude"));
    assert!(ignores
        .of("turn.finished")
        .iter()
        .any(|e| e["status"] == "interrupted"));

    // The rail streams no usage: the budget cannot be held, and the run
    // says so and stops at once rather than run unmetered.
    let unmetered = run("no-usage", "1", &work_dir("no-usage"));
    assert_eq!(unmetered.code, 1);
    assert!(unmetered.events.iter().any(|e| e["type"] == "error"
        && e["code"] == "budget_unenforceable"
        && e["message"].as_str().unwrap().contains("without its usage")));
    assert!(
        unmetered.of("tool.completed").len() < 6,
        "the run went on unmetered"
    );

    // Five long results in one turn: the runtime keeps the largest in a
    // file, and the run says where: in the run's own temp folder, which
    // the run removes at its end with its scratch folder (lot C8.1, pass
    // 5: never another run's, and nothing of it left behind). The file is
    // the agent's to read during the run; after it, it is gone.
    let big = run("big-output", "1", &work_dir("big-output"));
    assert_eq!(big.code, 0);
    let saved = big.of("tool.output_saved");
    assert!(!saved.is_empty());
    let path = PathBuf::from(saved[0]["path"].as_str().unwrap());
    assert!(path.ends_with(format!(
        "hermes-results/{}.txt",
        saved[0]["call_id"].as_str().unwrap()
    )));
    assert!(saved[0]["chars"].as_u64().unwrap() > 0);
    assert!(
        path.to_string_lossy().contains("/sr/sr-jc"),
        "the run's own temp folder: {}",
        path.display()
    );
    assert!(!path.exists(), "removed with the run's folders");
    // L307: the run copied what it kept to the data folder before its own
    // folders went, under the run folder's name, and said where.
    let label = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .expect("the run folder's name");
    let copy = data_dir()
        .unwrap()
        .join("code-cli/outputs")
        .join(label)
        .join(path.file_name().unwrap());
    assert!(
        copy.is_file(),
        "the kept output was not copied: {}",
        copy.display()
    );
    assert!(std::fs::metadata(&copy).unwrap().len() > 0);
}
