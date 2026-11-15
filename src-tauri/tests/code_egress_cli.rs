//! A code run's network end to end (lot C4.1, ADR-0127), free:
//! `subrosa-code run` with its real runtime, jail, plugins and egress
//! proxy, and the played model of `fixtures/code_guard_backend.py`.
//!
//! - The offline bench pass: two played tasks (ten files written, then a
//!   command the rules ask about) leave no host in the egress ledger that
//!   `DECLARED_EGRESS` does not declare (the P4 gate's measure, on the
//!   played engine).
//! - The `egress` scenario: through the proxy, github.com (allowed for the
//!   run) answers and a host the run never named is refused; straight to
//!   an address, curl and a Python socket are stopped by the kernel.
//!
//! Ignored by default: it needs the runtime the app installed in this
//! build's data folder. One HTTPS request to github.com, nothing paid. Run
//! `cargo test --features code-cli --test code_egress_cli -- --ignored --test-threads=1`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(all(feature = "code-cli", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::Command;

use os_june_lib::egress::DECLARED_EGRESS;
use serde_json::Value;

fn data_dir() -> Option<PathBuf> {
    let data = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/xyz.carpediem.subrosa-dev");
    data.join("hermes-runtime/hermes-agent/venv/bin/python3")
        .exists()
        .then_some(data)
}

struct Remove(PathBuf);
impl Drop for Remove {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One run of `scenario` in a fresh folder: its events and the ledger
/// rows of its proxy (host, status, purpose).
fn run(name: &str, scenario: &str, extra: &[&str]) -> (Vec<Value>, Vec<(String, i64, String)>) {
    run_with(name, scenario, extra, None)
}

/// The same, the played catalog announcing `window` as the model's context
/// window when given.
fn run_with(
    name: &str,
    scenario: &str,
    extra: &[&str],
    window: Option<u32>,
) -> (Vec<Value>, Vec<(String, i64, String)>) {
    let data = data_dir().unwrap();
    let base = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Caches/subrosa-e2e")
        .join(name);
    let _remove = Remove(base.clone());
    let work = base.join("project");
    std::fs::create_dir_all(&work).unwrap();
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    let mut command = Command::new(env!("CARGO_BIN_EXE_subrosa-code"));
    if let Some(window) = window {
        command.env("GUARD_BACKEND_CONTEXT", window.to_string());
    }
    let output = command
        .args(["run", "--dir"])
        .arg(&work)
        .args([
            "--model",
            "fake-model",
            "--budget",
            "1",
            "--approvals",
            "once",
        ])
        .args(extra)
        .args(["--prompt", &format!("SCENARIO={scenario} please")])
        .env("SUBROSA_DEV_API_KEY", "cdm_played")
        .env("SUBROSA_JUNE_API_BIN", backend)
        .current_dir(&work)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let events: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}\n{events:#?}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run_id = events[0]["run_id"].as_str().unwrap().to_string();
    (events, ledger(&data, &run_id))
}

/// The proxy's rows for `run_id` in the app's database.
fn ledger(data: &Path, run_id: &str) -> Vec<(String, i64, String)> {
    let output = Command::new("/usr/bin/sqlite3")
        .arg("-readonly")
        .arg("-separator")
        .arg("\t")
        .arg(data.join("notes.sqlite3"))
        .arg(format!(
            "SELECT host, status, purpose FROM egress_ledger WHERE purpose LIKE 'code egress {run_id} %' ORDER BY id"
        ))
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| {
            let mut fields = line.splitn(3, '\t');
            (
                fields.next().unwrap_or_default().to_string(),
                fields.next().unwrap_or_default().parse().unwrap_or(0),
                fields.next().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

fn declared(host: &str) -> bool {
    DECLARED_EGRESS.iter().any(|row| row.host == host)
}

fn outputs(events: &[Value]) -> String {
    events
        .iter()
        .filter(|event| event["type"] == "terminal.output")
        .filter_map(|event| event["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The context window the runtime's config holds after a run.
fn configured_window(data: &Path) -> Option<String> {
    let config = std::fs::read_to_string(data.join("code-cli/hermes/config.yaml")).ok()?;
    config
        .lines()
        .find(|line| line.trim_start().starts_with("context_length:"))
        .map(|line| line.trim().to_string())
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_played_bench_pass_leaves_no_undeclared_host_in_the_ledger() {
    let Some(data) = data_dir() else {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    };
    let mut undeclared = Vec::new();
    let mut rows_seen = 0;
    // Two tasks with a model whose window the catalog does not say, then
    // one whose window it does (the runtime's two ways to its window,
    // ADR-0127 addendum).
    for (name, scenario, window) in [
        ("egress-bench-1", "calibrate", None),
        ("egress-bench-2", "rules", None),
        ("egress-bench-3", "calibrate", Some(131_072)),
    ] {
        let (events, rows) = run_with(name, scenario, &[], window);
        let started = events.iter().find(|e| e["type"] == "run.started").unwrap();
        assert_eq!(started["sandboxed"], true, "{started}");
        let configured = configured_window(&data);
        println!("{name}: {} rows, {configured:?}", rows.len());
        match window {
            Some(window) => assert_eq!(configured, Some(format!("context_length: {window}"))),
            None => assert_eq!(configured.as_deref(), Some("context_length: 64000")),
        }
        rows_seen += rows.len();
        undeclared.extend(rows.into_iter().filter(|(host, _, _)| !declared(host)));
    }
    println!(
        "bench pass: {rows_seen} egress rows, {} undeclared: {undeclared:?}",
        undeclared.len()
    );
    // The P4 gate's measure: no host the list does not declare, opened or
    // only tried, and no row lost.
    assert!(
        undeclared.is_empty(),
        "undeclared hosts in the ledger: {undeclared:#?}"
    );
}

#[test]
#[ignore = "drives the installed runtime with a played model; one request to github.com"]
fn a_runs_commands_reach_only_its_list_and_only_through_its_proxy() {
    if data_dir().is_none() {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    }
    let (events, rows) = run("egress-scenario", "egress", &["--allow-host", "github.com"]);
    let printed = outputs(&events);
    // Through the proxy: the listed host answers, the other is refused.
    assert!(
        printed.contains("listed=2") || printed.contains("listed=3"),
        "{printed}"
    );
    assert!(printed.contains("403"), "{printed}");
    // Around it: the kernel stops both.
    assert!(!printed.contains("direct=0"), "{printed}");
    assert!(
        printed.contains("Operation not permitted") || printed.contains("Couldn't connect"),
        "{printed}"
    );
    assert!(!printed.contains("socket=0"), "{printed}");
    // The ledger: github.com allowed, the unlisted host refused, nothing
    // else (what the kernel stopped never reached the proxy).
    let summary: Vec<(String, i64)> = rows.iter().map(|(h, s, _)| (h.clone(), *s)).collect();
    assert!(
        summary.contains(&("github.com".to_string(), 200)),
        "{rows:#?}"
    );
    assert!(
        summary.contains(&("exfil.example.org".to_string(), 403)),
        "{rows:#?}"
    );
    let allowed_undeclared: Vec<_> = rows
        .iter()
        .filter(|(host, status, _)| *status == 200 && !declared(host))
        .collect();
    assert!(allowed_undeclared.is_empty(), "{allowed_undeclared:#?}");
    // Opened: github.com alone, the one host the run was allowed.
    assert!(
        rows.iter()
            .filter(|(_, status, _)| *status == 200)
            .all(|(host, _, _)| host == "github.com"),
        "{rows:#?}"
    );
    println!(
        "scenario rows: {:?}",
        rows.iter().map(|(h, s, _)| (h, s)).collect::<Vec<_>>()
    );
}
