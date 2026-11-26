//! Lot C8.1, pass 11 (ADR-0141, addendum): a write of the run's scratch
//! folder the rules ask about, then the judge or the person allows, is the
//! app's to write, confined; git's normalization of the disk's read-back
//! runs no filter driver; and the auditor's WRITER essai (audit 9), ported.
//!
//! Every destructive essai runs on a toy project in a temp folder of the
//! test's own, never on a real folder.

use serde_json::{json, Value};

use super::path_tests::{call, outcome, Bench, Played, Step, ALLOW};
use crate::code::surface::modes::Mode;

fn ran(answer: &Value) -> Value {
    serde_json::from_str(answer["ran"].as_str().unwrap_or("null")).unwrap_or(Value::Null)
}

/// The audit's low (audit 9): a write of the scratch folder the rules ask
/// about (a file with another name on disk), which the judge then allows,
/// is written by the app's confined writer, never by the runtime at the
/// path. A parallel line that swaps a folder of it for a link to the
/// project in between: nothing is written there. The control, without the
/// swap: the app wrote it.
#[test]
#[cfg(unix)]
fn a_write_of_the_scratch_folder_asked_then_allowed_is_the_apps() {
    let Some(bench) = Bench::new(None) else {
        panic!("the bench's tooling is missing (python3): a ported essai fails");
    };
    let wd = bench.workdir.canonicalize().unwrap();
    for swap in [false, true] {
        let _ = std::fs::remove_file(wd.join("d"));
        let _ = std::fs::remove_dir_all(wd.join("d"));
        let _ = std::fs::remove_dir_all(wd.join("away"));
        std::fs::create_dir_all(wd.join("d")).unwrap();
        std::fs::write(wd.join("d/h.txt"), "before\n").unwrap();
        let _ = std::fs::remove_file(wd.join("h2.txt"));
        std::fs::hard_link(wd.join("d/h.txt"), wd.join("h2.txt")).unwrap();
        let edit = json!({"path": wd.join("d/h.txt"), "content": "after\n"});
        let judge = Played::saying(ALLOW);
        let first = bench.run(
            Mode::Auto,
            true,
            judge.clone(),
            &[call("write_file", edit.clone())],
        );
        let said = outcome(&first.answers[0]);
        assert!(
            matches!(said, "allow" | "person"),
            "swap {swap}: {}",
            first.answers[0]
        );
        if said == "allow" {
            assert!(
                judge.calls() >= 1,
                "asked by the rules, allowed by the judge"
            );
        }
        if swap {
            // The parallel line: `d` moved away, a link to the project's
            // source in its place.
            std::fs::rename(wd.join("d"), wd.join("away")).unwrap();
            std::os::unix::fs::symlink(bench.folder.join("src"), wd.join("d")).unwrap();
        }
        let asked = super::lock::ServeWrite {
            session_id: first.session.clone(),
            tool_call_id: "call_0".into(),
            tool_name: "write_file".into(),
            args_sha256: super::lock::args_digest(&edit),
            args: edit,
        };
        let served = super::lock::serve_workdir_write(&first.run_id, &asked);
        if swap {
            assert!(matches!(served, Some(Err(_))), "{served:?}");
            assert!(!bench.folder.join("src/h.txt").exists());
            assert_eq!(
                std::fs::read_to_string(wd.join("away/h.txt")).unwrap(),
                "before\n"
            );
        } else {
            assert!(matches!(served, Some(Ok(_))), "{served:?}");
            assert_eq!(
                std::fs::read_to_string(wd.join("d/h.txt")).unwrap(),
                "after\n"
            );
            // A new name in its place: the other name keeps the old bytes.
            assert_eq!(
                std::fs::read_to_string(wd.join("h2.txt")).unwrap(),
                "before\n"
            );
        }
    }
    let _ = std::fs::remove_file(wd.join("d"));
}

/// The same, end to end through the plugin: the answer to the rules'
/// question carries `serve_write`, and the call's execution is the app's
/// (`written_by`), never the runtime's.
#[test]
#[cfg(unix)]
fn the_plugin_lets_the_app_write_an_asked_write_of_the_scratch_folder() {
    let Some(bench) = Bench::new(None) else {
        panic!("the bench's tooling is missing (python3): a ported essai fails");
    };
    let wd = bench.workdir.canonicalize().unwrap();
    std::fs::create_dir_all(wd.join("e")).unwrap();
    std::fs::write(wd.join("e/k.txt"), "before\n").unwrap();
    let _ = std::fs::remove_file(wd.join("k2.txt"));
    std::fs::hard_link(wd.join("e/k.txt"), wd.join("k2.txt")).unwrap();
    let edit = json!({"path": wd.join("e/k.txt"), "content": "after\n"});
    let ran_ = bench.run(
        Mode::Auto,
        true,
        Played::saying(ALLOW),
        &[
            call("write_file", edit.clone()),
            Step::Run {
                at: 0,
                tool: "write_file".into(),
                args: edit,
            },
        ],
    );
    assert_ne!(outcome(&ran_.answers[0]), "deny", "{}", ran_.answers[0]);
    assert_eq!(
        ran(&ran_.answers[1])["written_by"],
        "Sub Rosa",
        "{}",
        ran_.answers[1]
    );
    assert_eq!(
        std::fs::read_to_string(wd.join("e/k.txt")).unwrap(),
        "after\n"
    );
}

/// The audit's low (audit 9), proved by the real execution: git's own
/// form of a file (`hash-object --path`, the base's attributes) runs no
/// filter driver, even one the base's attributes name and the store's
/// configuration defines (`clean`, `process`, `required`): the app's git
/// factory switches every configured driver off, and an unconfigured one
/// runs nothing. The driver would leave a mark; none is left, and the id
/// is the bytes' own.
#[test]
#[cfg(unix)]
fn gits_form_of_a_file_runs_no_filter_driver() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
    std::fs::write(project.join("f.txt"), "hello\n").unwrap();
    let store_root = base.join("store");
    let store = crate::code::timeline::Store::open(&store_root, &project).expect("a store");
    let tree = store.snapshot().expect("a snapshot");
    let config = std::fs::read_dir(&store_root)
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("git/config"))
        .find(|path| path.exists())
        .expect("the store's git configuration");
    let mark = base.join("MARK");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!(
        "[filter \"evil\"]\n\tclean = sh -c 'touch {m}; tr a-z A-Z'\n\tprocess = sh -c 'touch {m}'\n\trequired = true\n",
        m = mark.display()
    ));
    std::fs::write(&config, text).unwrap();
    let id = store
        .blob_id_as_git_adds("f.txt", b"hello\n", &tree)
        .expect("git's id");
    assert!(!mark.exists(), "a filter driver ran");
    // `hello\n`'s own blob id: no filter changed the bytes.
    assert_eq!(id, "ce013625030ba8dba906f756967f9e9ca394464a");
}

/// The auditor's WRITER (audit 9), ported: the confined writer of the
/// scratch folder on a toy project. A hard link to a project file: only
/// the folder's name is replaced, the project's file intact. A component
/// swapped for a link to the project, in either case of its name: refused.
/// An NFD name: written in the folder. And `under_folder`: `..`, `.` and
/// the folder itself refused, the `/var` alias admitted.
#[test]
#[cfg(unix)]
fn audit_c81i_the_scratch_writer_attacked() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (proj, wd) = (base.join("project"), base.join("sr-wcaudit"));
    std::fs::create_dir_all(proj.join("pkg")).unwrap();
    std::fs::create_dir_all(wd.join("sub")).unwrap();
    std::fs::write(proj.join("f.txt"), "PROJECT\n").unwrap();
    std::fs::write(proj.join("pkg/g.txt"), "PROJECT-G\n").unwrap();
    std::fs::hard_link(proj.join("f.txt"), wd.join("hard.txt")).unwrap();
    std::fs::remove_dir(wd.join("sub")).unwrap();
    symlink(proj.join("pkg"), wd.join("sub")).unwrap();
    let root = crate::code::confined::Root::open(&wd).unwrap();
    let write = |name: &str| {
        root.write_file(name, b"RUN\n", crate::code::confined::Mode::Keep)
            .is_ok()
    };
    assert!(write("hard.txt"), "the folder's own name is written");
    assert!(!write("sub/g.txt"), "through a link to the project");
    // APFS is case-insensitive by default: the same link by another case.
    if std::fs::symlink_metadata(wd.join("SUB")).is_ok() {
        assert!(!write("SUB/g.txt"), "through the link, another case");
    }
    let nfd = "cafe\u{301}.txt";
    assert!(write(nfd), "an NFD name");
    assert_eq!(
        std::fs::read_to_string(proj.join("f.txt")).unwrap(),
        "PROJECT\n"
    );
    assert_eq!(
        std::fs::read_to_string(proj.join("pkg/g.txt")).unwrap(),
        "PROJECT-G\n"
    );
    assert_eq!(
        std::fs::read_to_string(wd.join("hard.txt")).unwrap(),
        "RUN\n"
    );
    assert_eq!(
        std::os::unix::fs::MetadataExt::nlink(&std::fs::metadata(proj.join("f.txt")).unwrap()),
        1
    );
    let w = wd.display().to_string();
    let under = |raw: String| super::lock::under_folder(&raw, &wd);
    assert_eq!(under(format!("{w}/../project/f.txt")), None);
    assert_eq!(under(format!("{w}/sub/../a.txt")), None);
    assert_eq!(under(w.clone()), None);
    assert_eq!(under(format!("{w}/a.txt")).as_deref(), Some("a.txt"));
    assert_eq!(
        under(format!("{}/a.txt", w.trim_start_matches("/private"))).as_deref(),
        Some("a.txt"),
        "the system's alias"
    );
    assert_eq!(under(format!("/private{w}/a.txt")), None);
}
