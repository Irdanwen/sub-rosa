//! The gate of the code plan's first tier (ADR-0124): every step of a run is
//! reversible, the files a shell created included, and a rewind never undoes
//! what the person changed by hand.
//!
//! A run is simulated the way the `subrosa_code` plugin drives it: each tool
//! call begins and ends around its writes. One call writes a file, one patches
//! another, one is a shell that creates a folder of output and deletes a file,
//! one leaves a background process that writes after the call returned, and
//! the person edits files between calls. Then the folder goes back to the
//! start, and forward to the middle, and every byte is checked.
// Integration tests fail by panicking; the production rules on unwrap and
// expect (Cargo.toml [lints]) stop at this crate boundary.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(not(any(target_os = "ios", target_os = "android")))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use os_june_lib::code::timeline::{Attribution, CallBegin, CallEnd, RunTimeline, Store};

/// Every regular file under `folder`, `.git` aside, with its content.
fn contents(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if entry.file_name() == ".git" {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(folder, folder, &mut out);
    out
}

fn write(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn begin(run: &RunTimeline, id: &str, tool: &str) {
    run.begin(CallBegin {
        call_id: id.to_string(),
        tool_name: tool.to_string(),
        ..CallBegin::default()
    })
    .unwrap();
}

fn end(run: &RunTimeline, id: &str) -> Option<u32> {
    run.end(CallEnd {
        call_id: id.to_string(),
        background: None,
    })
    .unwrap()
}

fn shell(folder: &Path, script: &str) {
    let status = Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(folder)
        .status()
        .unwrap();
    assert!(status.success());
}

struct Bench {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    root: PathBuf,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    std::fs::create_dir_all(&folder).unwrap();
    Bench {
        root: base.join("data").join("code-timeline"),
        folder,
        _dir: dir,
    }
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn simulate_and_rewind(bench: &Bench) {
    let folder = &bench.folder;
    let store = Store::open(&bench.root, folder).unwrap();
    let run = RunTimeline::start("run_gate", store).unwrap();
    run.watch();
    let start = contents(folder);

    // 1. write_file creates a file.
    begin(&run, "c1", "write_file");
    write(folder, "a.txt", "written by the agent\n");
    let s1 = end(&run, "c1").expect("a step");
    // 2. patch edits a file that was there.
    begin(&run, "c2", "patch");
    write(folder, "src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let s2 = end(&run, "c2").expect("a step");
    // 3. a shell creates a folder of output and deletes a file.
    begin(&run, "c3", "terminal");
    shell(
        folder,
        "mkdir -p gen/deep && echo out > gen/deep/out.txt && rm old.txt && chmod +x run.sh",
    );
    let s3 = end(&run, "c3").expect("a step");
    let after_three = contents(folder);
    // 4. a background process the next call leaves running writes later.
    let mut process = Command::new("sleep").arg("30").spawn().unwrap();
    begin(&run, "c4", "terminal");
    assert_eq!(
        run.end(CallEnd {
            call_id: "c4".into(),
            background: Some((Some("proc_1".into()), Some(process.id()))),
        })
        .unwrap(),
        None
    );
    write(folder, "bg.log", "the background process wrote this\n");
    run.observe().unwrap();
    process.kill().unwrap();
    process.wait().unwrap();
    // 5. the person edits a file outside every call...
    write(folder, "notes.md", "my own notes, by hand\n");
    // ...which the next call's beginning records as theirs.
    begin(&run, "c5", "patch");
    write(folder, "a.txt", "written, then rewritten\n");
    end(&run, "c5").expect("a step");
    // 6. and edits one more after the last call.
    write(
        folder,
        "src/lib.rs",
        "pub fn a() {}\npub fn b() {}\n// mine\n",
    );

    let steps = run.steps();
    let by = |n: u32| steps.iter().find(|s| s.n == n).unwrap();
    assert_eq!(by(s1).files, vec!["a.txt"]);
    assert_eq!(by(s2).files, vec!["src/lib.rs"]);
    assert_eq!(by(s3).files, vec!["gen/deep/out.txt", "old.txt", "run.sh"]);
    let background: Vec<_> = steps
        .iter()
        .filter(|s| s.attribution == Attribution::Background)
        .collect();
    assert_eq!(background.len(), 1, "{steps:#?}");
    assert_eq!(background[0].files, vec!["bg.log"]);
    assert_eq!(background[0].tool_call_id.as_deref(), Some("c4"));
    let hand: Vec<_> = steps
        .iter()
        .filter(|s| s.attribution == Attribution::Hand)
        .collect();
    assert_eq!(hand.len(), 1, "{steps:#?}");
    assert_eq!(hand[0].files, vec!["notes.md"]);

    // Back to the start: everything the run did goes, the shell's output and
    // the background log included; what the person wrote stays.
    let report = run.rewind(0).unwrap();
    assert_eq!(report.kept_by_hand, vec!["notes.md", "src/lib.rs"]);
    let mut expected = start.clone();
    expected.insert("notes.md".into(), b"my own notes, by hand\n".to_vec());
    expected.insert(
        "src/lib.rs".into(),
        b"pub fn a() {}\npub fn b() {}\n// mine\n".to_vec(),
    );
    assert_eq!(contents(folder), expected);
    assert!(!folder.join("gen").exists(), "the shell's folder is gone");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(folder.join("run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0, "the mode the shell changed is back");
    }
    let rewind_step = report.step.expect("the rewind is a step");

    // Forward again to the state after the shell, from the rewind: still
    // nothing of the person's is touched.
    let report = run.rewind(s3).unwrap();
    let mut expected = after_three.clone();
    expected.insert("notes.md".into(), b"my own notes, by hand\n".to_vec());
    expected.insert(
        "src/lib.rs".into(),
        b"pub fn a() {}\npub fn b() {}\n// mine\n".to_vec(),
    );
    assert_eq!(contents(folder), expected);
    assert!(report.kept_by_hand.contains(&"src/lib.rs".to_string()));

    // And the rewind itself can be undone, back to where it led.
    run.rewind(rewind_step).unwrap();
    let mut expected = start;
    expected.insert("notes.md".into(), b"my own notes, by hand\n".to_vec());
    expected.insert(
        "src/lib.rs".into(),
        b"pub fn a() {}\npub fn b() {}\n// mine\n".to_vec(),
    );
    assert_eq!(contents(folder), expected);

    // A run read back from its rows (another process) rewinds the same way.
    let reopened = RunTimeline::with_steps(
        "run_gate",
        Store::open(&bench.root, folder).unwrap(),
        run.steps(),
    )
    .unwrap();
    reopened.rewind(s1).unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "written by the agent\n"
    );
    run.close();
}

fn seed(folder: &Path) {
    write(folder, "src/lib.rs", "pub fn a() {}\n");
    write(folder, "old.txt", "to be deleted by a shell\n");
    write(folder, "run.sh", "echo run\n");
}

#[test]
fn every_step_of_a_run_is_reversible_in_a_plain_folder() {
    if !git_available() {
        return;
    }
    let bench = bench();
    seed(&bench.folder);
    simulate_and_rewind(&bench);
}

#[test]
fn every_step_of_a_run_is_reversible_in_a_repository() {
    if !git_available() {
        return;
    }
    let bench = bench();
    let folder = &bench.folder;
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(folder)
            .args([
                "-c",
                "user.email=t@example.org",
                "-c",
                "user.name=T",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    assert!(git(&["init", "-q"]).status.success());
    seed(folder);
    assert!(git(&["add", "."]).status.success());
    assert!(git(&["commit", "-qm", "start"]).status.success());
    let head = git(&["rev-parse", "HEAD"]).stdout;
    simulate_and_rewind(&bench);
    // The person's history is untouched: no commit, no ref.
    assert_eq!(git(&["rev-parse", "HEAD"]).stdout, head);
}
