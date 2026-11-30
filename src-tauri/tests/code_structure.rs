//! The edit veto parses what the runtime will write (lot C1.3, ADR-0125
//! addendum): for `patch` (both modes) and `write_file`, the content the
//! `subrosa_code` plugin predicts before the call is the content the pinned
//! runtime's own tool leaves on disk, on a corpus of tolerant matches, byte
//! order marks, Windows line endings, multi-file V4A patches (add, move,
//! delete, a context hint) and refused calls. Runs on the installed runtime
//! and on the vendored files, or on the vendored files alone.
// Integration tests fail by panicking; the production rules on unwrap and
// expect (Cargo.toml [lints]) stop at this crate boundary.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(not(any(target_os = "ios", target_os = "android")))]

use std::path::PathBuf;
use std::process::Command;

// Python over the runtime's code, homed in temporary folders only (H1 of
// the second audit of C8.3): the same file as the unit tests' helper.
#[cfg(unix)]
#[path = "../src/code/test_runtime_python.rs"]
mod test_runtime_python;

const VENDORED: &str = "tests/fixtures/hermes-pinned";

/// The installed runtime at the pinned commit, if this machine has one.
fn pinned_runtime() -> Option<PathBuf> {
    let source = std::fs::read_to_string("src/hermes_bridge.rs").unwrap();
    let pinned = source
        .split("HERMES_AGENT_INSTALL_COMMIT: &str = \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_string();
    let candidates: Vec<PathBuf> = std::env::var_os("SUBROSA_HERMES_AGENT_DIR")
        .map(|dir| vec![PathBuf::from(dir)])
        .unwrap_or_else(|| {
            let support = std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join("Library/Application Support"))
                .unwrap_or_default();
            std::fs::read_dir(&support)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.path().join("hermes-runtime"))
                        .filter(|runtime| {
                            std::fs::read_to_string(runtime.join("runtime.json"))
                                .is_ok_and(|text| text.contains(&pinned))
                        })
                        .map(|runtime| runtime.join("hermes-agent"))
                        .collect()
                })
                .unwrap_or_default()
        });
    candidates
        .into_iter()
        .find(|dir| dir.join("venv/bin/python").exists())
}

/// The installed runtime with its own Python, then the vendored files with
/// it; or (CI) the vendored files with any Python 3, which must be there.
fn runtime_sources() -> Vec<(PathBuf, PathBuf, &'static str)> {
    if let Some(installed) = pinned_runtime() {
        let python = installed.join("venv/bin/python");
        return vec![
            (installed, python.clone(), "local"),
            (PathBuf::from(VENDORED), python, "minimal"),
        ];
    }
    let found = Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let ci = std::env::var("CI").is_ok_and(|value| value == "true" || value == "1");
    assert!(
        found || !ci,
        "python3 is missing under CI: the gate cannot be skipped there"
    );
    if found {
        vec![(PathBuf::from(VENDORED), PathBuf::from("python3"), "minimal")]
    } else {
        Vec::new()
    }
}

#[cfg(unix)]
#[test]
fn the_veto_parses_what_the_runtime_writes() {
    let mut runs = 0;
    for (hermes, python, backend) in runtime_sources() {
        let homes = test_runtime_python::homes();
        let output = homes
            .python(&python)
            .arg("-I")
            .arg("tests/fixtures/code_veto_harness.py")
            .arg(std::fs::canonicalize(&hermes).unwrap())
            .arg(std::fs::canonicalize("src/hermes/subrosa_code.py").unwrap())
            .arg(backend)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(lines.len() >= 17, "{lines:?}");
        let different: Vec<&serde_json::Value> =
            lines.iter().filter(|l| l["same"] != true).collect();
        assert!(
            different.is_empty(),
            "{backend}: the plugin's prediction and the runtime's write disagree: {different:#?}"
        );
        // The corpus covers calls the runtime refuses, and multi-file patches.
        assert!(lines.iter().any(|l| l["runtime_failed"] == true));
        assert!(lines.iter().any(|l| l["predicted"] == 2));
        runs += 1;
    }
    if runs == 0 {
        eprintln!("no python3 here: the veto corpus is skipped");
    }
}
