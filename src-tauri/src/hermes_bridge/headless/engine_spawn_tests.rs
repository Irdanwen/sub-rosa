//! An external engine's run is held for its stop on every system it starts
//! on (lot X1, third pass, B-E): its shutdown takes the grandchild it left.

use std::process::Stdio;
use std::time::Duration;

use crate::hermes_bridge::process_kill::test_support::{leaving_a_grandchild, python, Left};

/// A fake engine leaves a grandchild that holds its output; the engine's
/// shutdown takes it, at most 2 s after.
#[test]
fn an_engines_shutdown_takes_the_grandchild_it_left() {
    let Some(python) = python() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("grandchild.pid");
    let mut cmd = leaving_a_grandchild(&python, &out);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::hermes_bridge::sandbox_profile::own_session(&mut cmd);
    let mark = crate::hermes_bridge::jail_reaper::new_mark();
    let mut engine = super::spawn_engine(&mut cmd, mark)
        .map_err(|error| error.message)
        .expect("the fake engine started");
    let grandchild = Left::grandchild_of(&out);
    assert!(grandchild.alive(), "the fake engine's grandchild started");

    engine.shutdown();

    assert!(
        grandchild.gone_within(Duration::from_secs(2)),
        "the engine's grandchild outlived its shutdown"
    );
}
