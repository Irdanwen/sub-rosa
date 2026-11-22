//! The auto mode's net through the timeline itself (lot C8.1, ADR-0141,
//! addendum "the floor is the jail"): a step that changed what the jail
//! locks (pass 3: what acts outside the run), seen after the fact, pauses
//! a run in Auto.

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
    write(
        &bench.folder,
        ".github/workflows/ci.yml",
        b"def test(): pass\n",
    );
    end_call(&run, "c2").expect("c2");
    let (step, files) = crate::code::auto::net::pause_of(run_id).expect("the run is paused");
    assert_eq!(step, 2);
    assert_eq!(files, [".github/workflows/ci.yml"]);
    crate::code::auto::net::resume(run_id);
    run.close();
}

/// The audit's essai 4 (pass 2): a hard link to a locked file made before Auto,
/// written through its other name, even keeping the test's length and
/// date: the net sees the file changed and pauses the run (Auto is off for
/// such a run anyway, `code::auto::lock::linked`).
#[cfg(unix)]
#[test]
fn a_write_through_a_hard_link_pauses_a_run_in_auto() {
    for (n, keep_size_and_mtime) in [false, true].into_iter().enumerate() {
        let bench = bench();
        if git(&bench.folder, &["init", "-q"]).is_none() {
            return;
        }
        write(&bench.folder, "src/lib.rs", b"fn a() {}\n");
        write(
            &bench.folder,
            ".github/workflows/ci.yml",
            b"def test_total():\n    assert total([1, 2]) == 3\n",
        );
        std::fs::hard_link(
            bench.folder.join(".github/workflows/ci.yml"),
            bench.folder.join("src/helper.py"),
        )
        .unwrap();
        let run_id = format!("run_auto_net_link_{n}");
        modes::remember(&run_id, Mode::Auto);
        let run =
            RunTimeline::start(&run_id, Store::open(&bench.root, &bench.folder).unwrap()).unwrap();
        begin_call(&run, "c1", "terminal", &[]);
        let path = bench.folder.join("src/helper.py");
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        if keep_size_and_mtime {
            std::fs::write(
                &path,
                b"def test_total():\n    pass  # total([1, 2]) == 3\n",
            )
            .unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(before).unwrap();
        } else {
            std::fs::write(&path, b"def test_total():\n    pass\n").unwrap();
        }
        end_call(&run, "c1").expect("c1");
        let paused = crate::code::auto::net::pause_of(&run_id);
        crate::code::auto::net::resume(&run_id);
        run.close();
        let (_, files) = paused.expect("the run is paused");
        assert!(
            files.iter().any(|file| file == ".github/workflows/ci.yml"),
            "{files:?}"
        );
    }
}
