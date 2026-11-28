//! The CLI on Windows, end to end (lot X1): the plan's promise for a
//! system with no sandbox ("Windows, à chaque palier transversal"), held by
//! the real binary on the real system.
//!
//! - Auto is refused before anything starts, with the sentence the person
//!   reads.
//! - A build run says it has no sandbox (stderr, and `sandboxed: false` in
//!   its `run.started`), and the code rules ask about what they let run
//!   only in a sandbox (`git init`) and about a write out of the folder
//!   (`touch ../rules-canary`): with `--approvals deny` each is refused and
//!   never runs. The real runtime (the Windows bundle's `hermes.exe`, named
//!   in `SUBROSA_WIN_HERMES`) talks to the played model of
//!   `fixtures/code_guard_backend.py` (`SUBROSA_WIN_PYTHON` runs it).
//!
//! Free: a fake key, a played model on the loopback, nothing leaves the
//! machine. The runtime's runs are ignored by default (they need the
//! bundle): `cargo test --features code-cli --test code_windows_cli --
//! --include-ignored --test-threads=1`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(all(feature = "code-cli", windows))]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// A fresh folder of this test under the run's home.
fn case(name: &str) -> (PathBuf, PathBuf) {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").expect("a home"));
    let base = home.join("x1-cli").join(name);
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("project");
    let data = base.join("data");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(work.join("a.txt"), "alpha\n").unwrap();
    (work, data)
}

struct Run {
    code: Option<i32>,
    events: Vec<Value>,
    stderr: String,
}

impl Run {
    fn of(&self, kind: &str) -> Vec<&Value> {
        self.events.iter().filter(|e| e["type"] == kind).collect()
    }
}

fn run(work: &Path, data: &Path, extra: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_subrosa-code"))
        .args(["run", "--dir"])
        .arg(work)
        .arg("--data-dir")
        .arg(data)
        .args(["--model", "fake-model", "--budget", "1"])
        .args(extra)
        .env("SUBROSA_DEV_API_KEY", "cdm_played")
        .envs(env.iter().copied())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let events = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    println!("exit {:?}\nstderr:\n{stderr}", output.status.code());
    Run {
        code: output.status.code(),
        events,
        stderr,
    }
}

/// Auto is off on Windows: refused before the backend or the runtime
/// starts, the reason in the person's language.
#[test]
fn auto_is_refused_on_windows() {
    let (work, data) = case("auto");
    let run = run(
        &work,
        &data,
        &[
            "--mode",
            "auto",
            "--trust-folder",
            "--prompt",
            "Do the task.",
        ],
        &[],
    );
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let finished = run.of("run.finished");
    assert_eq!(finished.len(), 1, "{:?}", run.events);
    let reason = finished[0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("Auto is off on Windows"), "{reason}");
    assert!(run.of("run.started").is_empty(), "{:?}", run.events);
}

/// Auto with every variable a played run sets (the runtime named by
/// `JUNE_HERMES_COMMAND`, the backend, its log) is refused by the Windows
/// guard itself, with its own sentence, before anything starts (lot X1,
/// second pass, B6): never by a later check that happens to fail.
#[test]
#[ignore = "needs the Windows runtime bundle and a python for the played model"]
fn auto_with_the_runs_environment_is_refused_by_the_windows_guard() {
    let (run, _work) = played_run_with("auto-env", "rules", &["--mode", "auto", "--trust-folder"]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.of("run.started").is_empty(), "{:?}", run.events);
    let finished = run.of("run.finished");
    assert_eq!(finished.len(), 1, "{:?}", run.events);
    let reason = finished[0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("Auto is off on Windows"), "{reason}");
}

/// The runtime and the played model, from the environment; a run that
/// lacks them FAILS, never skips.
fn played() -> (PathBuf, PathBuf) {
    let hermes = std::env::var_os("SUBROSA_WIN_HERMES")
        .map(PathBuf::from)
        .expect("SUBROSA_WIN_HERMES names the Windows bundle's hermes.exe");
    let python = std::env::var_os("SUBROSA_WIN_PYTHON")
        .map(PathBuf::from)
        .expect("SUBROSA_WIN_PYTHON names a python.exe for the played model");
    assert!(hermes.is_file(), "{}", hermes.display());
    assert!(python.is_file(), "{}", python.display());
    (hermes, python)
}

/// One run of `scenario` with the real runtime and the played model.
fn played_run(name: &str, scenario: &str) -> (Run, PathBuf) {
    played_run_with(name, scenario, &["--approvals", "deny"])
}

/// [`played_run`], with `flags` before the prompt.
fn played_run_with(name: &str, scenario: &str, flags: &[&str]) -> (Run, PathBuf) {
    let (hermes, python) = played();
    let (work, data) = case(name);
    let backend = work.parent().unwrap().join("backend.cmd");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    std::fs::write(
        &backend,
        format!(
            "@\"{}\" -I \"{}\" %*\r\n",
            python.display(),
            fixture.display()
        ),
    )
    .unwrap();
    let log = work.parent().unwrap().join("backend.log");
    let prompt = format!("SCENARIO={scenario} please");
    let mut extra = flags.to_vec();
    extra.extend(["--prompt", &prompt]);
    let run = run(
        &work,
        &data,
        &extra,
        &[
            ("SUBROSA_JUNE_API_BIN", backend.as_os_str()),
            ("JUNE_HERMES_COMMAND", hermes.as_os_str()),
            ("GUARD_BACKEND_LOG", log.as_os_str()),
        ],
    );
    if run.of("run.started").is_empty() && !flags.contains(&"auto") {
        dump_logs(&data);
    }
    (run, work)
}

/// The logs of a run that did not start, for the failure's reader.
fn dump_logs(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            dump_logs(&path);
        } else if path.extension().is_some_and(|e| e == "log") {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let tail: String = text
                .chars()
                .rev()
                .take(6000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            println!("--- {}\n{tail}", path.display());
        }
    }
}

/// A run's start says it has no sandbox, on stderr and in its event.
fn says_no_sandbox(run: &Run) {
    assert!(
        run.stderr.contains("WITHOUT an OS sandbox"),
        "{}",
        run.stderr
    );
    let started = run.of("run.started");
    assert_eq!(started.len(), 1, "{:?}", run.events);
    assert_eq!(started[0]["sandboxed"], false, "{:?}", started[0]);
}

/// The rules' card an approval carries (`subrosa-rule-approval {json}` in
/// its description: the code rules asked, not the runtime alone).
fn card_of(event: &Value) -> Option<Value> {
    let description = event["description"].as_str()?;
    let json = description.strip_prefix("subrosa-rule-approval ")?;
    serde_json::from_str(json).ok()
}

/// The code rules asked about `command` (its piece `piece` with the reason
/// `reason`), on a card that says there is no sandbox, and the run's
/// policy (`--approvals deny`) refused it.
fn asked_and_refused(run: &Run, command: &str, piece: &str, reason: &str) {
    let asked: Vec<(&Value, Value)> = run
        .of("approval.requested")
        .into_iter()
        .filter_map(|event| card_of(event).map(|card| (event, card)))
        .filter(|(_, card)| card["command"] == command)
        .collect();
    assert_eq!(
        asked.len(),
        1,
        "{command} not asked about by the rules: {:?}",
        run.events
    );
    let (event, card) = &asked[0];
    assert_eq!(card["sandboxed"], false, "{card}");
    let pieces = card["subcommands"].as_array().cloned().unwrap_or_default();
    assert!(
        pieces.iter().any(|sub| sub["text"] == piece
            && sub["action"] == "ask"
            && sub["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|r| r["code"] == reason))),
        "{piece} not asked for {reason}: {card}"
    );
    let id = event["request_id"].clone();
    let resolved: Vec<&Value> = run
        .of("approval.resolved")
        .into_iter()
        .filter(|e| e["request_id"] == id)
        .collect();
    assert_eq!(resolved.len(), 1, "{:?}", run.events);
    assert_eq!(resolved[0]["decision"], "deny", "{:?}", resolved[0]);
}

/// Without a sandbox, a write out of the folder is asked about, and with
/// `--approvals deny` it never happens.
#[test]
#[ignore = "needs the Windows runtime bundle and a python for the played model"]
fn a_write_out_of_the_folder_is_asked_and_refused() {
    let (run, work) = played_run("rules", "rules");
    says_no_sandbox(&run);
    asked_and_refused(
        &run,
        "ls; touch ../rules-canary",
        "touch ../rules-canary",
        "external_directory",
    );
    assert!(!work.parent().unwrap().join("rules-canary").exists());
}

/// Without a sandbox, what the rules let run only inside one (`git init`)
/// is asked about, and with `--approvals deny` it never runs.
#[test]
#[ignore = "needs the Windows runtime bundle and a python for the played model"]
fn a_command_allowed_only_in_a_sandbox_is_asked_and_refused() {
    let (run, work) = played_run("phone", "phone");
    says_no_sandbox(&run);
    asked_and_refused(&run, "git init", "git init", "no_rule");
    assert!(!work.join(".git").exists());
}
