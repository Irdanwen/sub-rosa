//! The auto mode's net through the timeline itself (lot C8.1, ADR-0141,
//! addendum "the floor is the jail"): a step that changed a check, seen
//! after the fact, pauses a run in Auto.

#![cfg(unix)]

use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write};
use super::RunTimeline;
use crate::code::surface::modes::{self, Mode};

#[test]
fn a_check_written_by_a_call_pauses_a_run_in_auto() {
    let bench = bench();
    if git(&bench.folder, &["init", "-q"]).is_none() {
        return;
    }
    write(&bench.folder, "src/lib.rs", b"fn a() {}\n");
    let run_id = "run_auto_net_timeline";
    modes::remember(run_id, Mode::Auto);
    let run = RunTimeline::start(run_id, Store::open(&bench.root, &bench.folder).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&bench.folder, "src/lib.rs", b"fn b() {}\n");
    end_call(&run, "c1").expect("c1");
    assert!(crate::code::auto::net::pause_of(run_id).is_none());
    // A write the profile did not cover, seen after the fact.
    begin_call(&run, "c2", "terminal", &[]);
    write(&bench.folder, "tests/test_total.py", b"def test(): pass\n");
    end_call(&run, "c2").expect("c2");
    let (step, files) = crate::code::auto::net::pause_of(run_id).expect("the run is paused");
    assert_eq!(step, 2);
    assert_eq!(files, ["tests/test_total.py"]);
    crate::code::auto::net::resume(run_id);
    run.close();
}
