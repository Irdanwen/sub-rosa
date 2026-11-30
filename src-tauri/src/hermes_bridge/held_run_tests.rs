//! A settings change (`admin_once`) and an MCP sign-in (`mcp_login`) past
//! their deadline end their whole run (lot X1, third pass, B-H): the
//! grandchild a fake run leaves behind (a package manager's, a helper's),
//! holding the run's output, is gone at most 2 s after the wait returns,
//! and the wait never waits on it. Each wait runs on a thread of its own,
//! so a wait held by a pipe fails the test instead of hanging it.

use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

use crate::hermes_bridge::process_kill::test_support::{leaving_a_grandchild, python, Left};

/// The deadline of the waits here: past the fake run's start, far before
/// its end.
const DEADLINE: Duration = Duration::from_secs(4);

/// How long the test waits for a wait to return before it says the wait
/// is held.
const RETURNS_WITHIN: Duration = Duration::from_secs(30);

#[test]
fn a_settings_change_past_its_deadline_ends_what_it_started() {
    let Some(python) = python() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("grandchild.pid");
    let mut cmd = leaving_a_grandchild(&python, &out);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    super::super::sandbox_profile::own_session(&mut cmd);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let request = serde_json::json!({ "op": "a change" });
        let finished = super::spawn_and_wait(&mut cmd, &request, DEADLINE)
            .map(|finished| finished.timed_out)
            .map_err(|error| error.message);
        let _ = sender.send(finished);
    });
    let grandchild = Left::grandchild_of(&out);

    let finished = receiver
        .recv_timeout(RETURNS_WITHIN)
        .expect("the settings change's wait is held past its deadline");
    assert_eq!(finished, Ok(true), "the change ran past its deadline");
    assert!(
        grandchild.gone_within(Duration::from_secs(2)),
        "what the settings change started outlived its deadline"
    );
}

#[test]
fn mcp_login_past_its_deadline_ends_what_it_started_and_its_output_is_read() {
    let Some(python) = python() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("grandchild.pid");
    let mut cmd = leaving_a_grandchild(&python, &out);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    super::super::sandbox_profile::own_session(&mut cmd);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let finished = super::super::mcp_login::run_login(&mut cmd, DEADLINE)
            .map(|finished| finished.timed_out)
            .map_err(|error| error.message);
        let _ = sender.send(finished);
    });
    let grandchild = Left::grandchild_of(&out);

    // Its grandchild holds the output the wait reads: only its end lets the
    // wait return.
    let finished = receiver
        .recv_timeout(RETURNS_WITHIN)
        .expect("the sign-in's wait is held by a process that keeps its output open");
    assert_eq!(finished, Ok(true), "the sign-in ran past its deadline");
    assert!(
        grandchild.gone_within(Duration::from_secs(2)),
        "what the sign-in started outlived its deadline"
    );
}
