//! The code rules end to end (lot C3.1), free: `subrosa-code run` with its
//! real runtime, jail and plugins, and the played model of
//! `fixtures/code_guard_backend.py` (scenario `rules`). A command the rules
//! allow runs without a question; a line with a path out of the project
//! goes to the runtime's approval under the rules' key, and the CLI's
//! default policy refuses it.
//!
//! Ignored by default: it needs the runtime the app installed in this build's
//! data folder, which CI does not have. Run it with
//! `cargo test --features code-cli --test code_rules_cli -- --ignored`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(all(feature = "code-cli", target_os = "macos"))]

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_rules_ask_before_a_path_out_of_the_project() {
    let data = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/xyz.carpediem.subrosa-dev");
    if !data
        .join("hermes-runtime/hermes-agent/venv/bin/python3")
        .exists()
    {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    }
    let base = scratch_root("code-rules");
    // Removed even when an assertion fails (ninth audit).
    struct Remove(PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _remove = Remove(base.clone());
    let work = base.join("project");
    std::fs::create_dir_all(&work).unwrap();
    let _ = std::fs::remove_file(base.join("rules-canary"));
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    let output = Command::new(env!("CARGO_BIN_EXE_subrosa-code"))
        .args(["run", "--dir"])
        .arg(&work)
        .args([
            "--model",
            "fake-model",
            "--budget",
            "1",
            "--prompt",
            "SCENARIO=rules please",
        ])
        .env("SUBROSA_DEV_API_KEY", "cdm_played")
        .env("SUBROSA_JUNE_API_BIN", backend)
        .current_dir(&work)
        .output()
        .unwrap();
    let events: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let of = |kind: &str| -> Vec<&Value> { events.iter().filter(|e| e["type"] == kind).collect() };
    let asked = of("approval.requested");
    assert_eq!(
        asked.len(),
        1,
        "only the line with a path out of the project asks: {events:#?}"
    );
    assert!(
        asked[0]["rule"]
            .as_str()
            .unwrap_or_default()
            .starts_with("plugin_rule:subrosa_rule:"),
        "{:?}",
        asked[0]
    );
    let resolved = of("approval.resolved");
    assert_eq!(resolved[0]["decision"], "deny");
    assert!(!base.join("rules-canary").exists());
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Where the end-to-end runs make their working folders: a folder of the
/// person's caches, whatever `TMPDIR` or the build's target folder is. The
/// app refuses a system folder (`/tmp`, `/private/...`) as a working folder,
/// so a target folder under `/tmp` (a mutation copy) made every run fail.
/// Each test removes its own folder at its end.
fn scratch_root(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Caches/subrosa-e2e")
        .join(name)
}
