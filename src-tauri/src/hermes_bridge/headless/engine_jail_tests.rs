//! The engine's jail (lot C4.3), under the real `sandbox-exec`: what a
//! process of the engine may write, and where it may connect. Each
//! command is a child of the test, bounded in time and stopped by its own
//! pid; nothing here signals another process or touches the desktop.
//!
//! Ignored by default (they need `sandbox-exec`). Run with
//! `cargo test --features code-cli --lib hermes_bridge::headless::engine::jail_tests -- --ignored --test-threads=1`.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{engine_home, profile_for_tests, EngineOptions};
use crate::code::egress_proxy::{MemoryLedger, RunEgress, RunProxy};

fn proxy() -> RunProxy {
    RunProxy::open(RunEgress {
        run_id: "engine-jail-test".into(),
        declared: Vec::new(),
        added: Vec::new(),
        pass_env: Vec::new(),
        secret_env: Vec::new(),
        ledger: Some(std::sync::Arc::new(MemoryLedger::default())),
    })
    .unwrap()
}

/// `/bin/sh -c script` under `profile`: its exit code. Past 20 s its exact
/// pid is killed.
fn jailed(profile: &Path, script: &str) -> Option<i32> {
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(profile)
        .args(["/bin/sh", "-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        if started.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The engine writes its folder and its state, never its plans, its hook's
/// script, nor the rest of the data folder.
#[test]
#[ignore = "needs sandbox-exec"]
fn the_engine_writes_its_folder_and_state_never_its_plans() {
    // Outside the temp folders, which the jail may write.
    let caches = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches");
    let root = tempfile::tempdir_in(caches).unwrap();
    let data = root.path().join("data");
    let work = root.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let home = engine_home(&data);
    for dir in ["sessions", "workspace", "plans"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    let proxy = proxy();
    let work = work.canonicalize().unwrap();
    let data = data.canonicalize().unwrap();
    let profile = profile_for_tests(&EngineOptions {
        name: super::CLAUDE_CODE,
        data_dir: &data,
        working_dir: &work,
        program: Path::new("/bin/sh"),
        args: Vec::new(),
        egress: &proxy,
        passthrough_port: 1,
        own_port: None,
        env: Vec::new(),
    })
    .unwrap();
    assert!(profile.contains(&format!("{}", proxy.port())));
    let path = root.path().join("engine.sb");
    std::fs::write(&path, &profile).unwrap();
    let home = home.canonicalize().unwrap();
    let write = |target: &Path| jailed(&path, &format!("echo x > '{}'", target.display()));
    assert_eq!(write(&work.join("ok.txt")), Some(0), "the working folder");
    assert_eq!(
        write(&home.join("sessions/ok")),
        Some(0),
        "the engine's state"
    );
    assert_ne!(write(&home.join("plans/forged.json")), Some(0), "the plans");
    assert_ne!(
        write(&home.join("diagnostics.mjs")),
        Some(0),
        "the hook's script"
    );
    assert_ne!(
        write(&data.join("notes.sqlite3")),
        Some(0),
        "the app's data"
    );
    assert!(!home.join("plans/forged.json").exists());
}
