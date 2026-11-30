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
//!
//! The cases an audit found broken have a test each here too: a link the
//! agent made, a call that began and never ended, the person editing while a
//! background process lives, two processes on one folder, and the edit
//! strategy the plugin recomputes measured against the runtime's own.
// Integration tests fail by panicking; the production rules on unwrap and
// expect (Cargo.toml [lints]) stop at this crate boundary.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(not(any(target_os = "ios", target_os = "android")))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

// Python over the runtime's code, homed in temporary folders only (H1 of
// the second audit of C8.3): the same file as the unit tests' helper.
#[cfg(unix)]
#[path = "../src/code/test_runtime_python.rs"]
mod test_runtime_python;

use os_june_lib::code::timeline::{self, Attribution, CallBegin, CallEnd, RunTimeline, Store};

/// The tests run without the developer's global git configuration: their
/// global ignore file would change what a step holds.
fn isolate_global_git() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("subrosa-timeline-git-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("gitconfig");
        std::fs::write(&config, "").unwrap();
        std::env::set_var("GIT_CONFIG_GLOBAL", &config);
        std::env::set_var("XDG_CONFIG_HOME", &dir);
    });
}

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
        tool_name: None,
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
    isolate_global_git();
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
            tool_name: None,
            background: Some((Some("proc_1".into()), Some(process.id()))),
        })
        .unwrap(),
        None
    );
    write(folder, "bg.log", "the background process wrote this\n");
    run.observe().unwrap();
    process.kill().unwrap();
    process.wait().unwrap();
    // A call ends after the process is gone: from here, no process of the
    // run has lived since the last call (until then, a change between
    // calls is the background's, 33rd pass).
    begin(&run, "c4b", "patch");
    assert_eq!(end(&run, "c4b"), None);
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

    // Back to the start: everything the calls did goes, the shell's output
    // included; what the person wrote stays, and so does what the background
    // process wrote, an uncertain change, until the rewind is asked to
    // include it.
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.kept_by_hand, vec!["notes.md", "src/lib.rs"]);
    assert_eq!(report.kept_uncertain, vec!["bg.log"]);
    let mut expected = start.clone();
    expected.insert("notes.md".into(), b"my own notes, by hand\n".to_vec());
    expected.insert(
        "src/lib.rs".into(),
        b"pub fn a() {}\npub fn b() {}\n// mine\n".to_vec(),
    );
    let mut with_log = expected.clone();
    with_log.insert(
        "bg.log".into(),
        b"the background process wrote this\n".to_vec(),
    );
    assert_eq!(contents(folder), with_log);
    let report = run.rewind(0, true).unwrap();
    assert_eq!(report.removed, vec!["bg.log"]);
    assert_eq!(report.kept_by_hand, vec!["notes.md", "src/lib.rs"]);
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
    let report = run.rewind(s3, false).unwrap();
    let mut expected = after_three.clone();
    expected.insert("notes.md".into(), b"my own notes, by hand\n".to_vec());
    expected.insert(
        "src/lib.rs".into(),
        b"pub fn a() {}\npub fn b() {}\n// mine\n".to_vec(),
    );
    assert_eq!(contents(folder), expected);
    assert!(report.kept_by_hand.contains(&"src/lib.rs".to_string()));

    // And the rewind itself can be undone, back to where it led.
    run.rewind(rewind_step, false).unwrap();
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
    reopened.rewind(s1, false).unwrap();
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

fn call(id: &str, tool: &str) -> CallBegin {
    CallBegin {
        call_id: id.to_string(),
        tool_name: tool.to_string(),
        session_id: "session".to_string(),
        ..CallBegin::default()
    }
}

/// A link the agent made: the rewind removes or replaces the link itself and
/// never writes or deletes the person's file it points to.
#[cfg(unix)]
#[test]
fn a_rewind_never_follows_a_link_the_agent_made() {
    use std::os::unix::fs::symlink;
    if !git_available() {
        return;
    }
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "notes.md", "made by hand\n");
    write(folder, "a.txt", "a before the run\n");
    let run = RunTimeline::start("run_link", Store::open(&bench.root, folder).unwrap()).unwrap();
    run.begin(call("c1", "terminal")).unwrap();
    symlink("notes.md", folder.join("latest")).unwrap();
    std::fs::remove_file(folder.join("a.txt")).unwrap();
    symlink("notes.md", folder.join("a.txt")).unwrap();
    end(&run, "c1").expect("a step");
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.removed, vec!["latest"]);
    assert_eq!(report.restored, vec!["a.txt"]);
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.md")).unwrap(),
        "made by hand\n"
    );
    assert!(std::fs::symlink_metadata(folder.join("a.txt"))
        .unwrap()
        .is_file());
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a before the run\n"
    );
    assert!(std::fs::symlink_metadata(folder.join("latest")).is_err());
}

/// A call that began and never ended (its runtime killed mid-call) does not
/// hold the timeline: once its runtime is gone, a rewind goes through.
#[test]
fn a_call_that_began_and_never_ended_never_blocks_a_rewind() {
    if !git_available() {
        return;
    }
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "a.txt", "a\n");
    let run = RunTimeline::start("run_orphan", Store::open(&bench.root, folder).unwrap()).unwrap();
    let mut runtime = Command::new("sleep").arg("30").spawn().unwrap();
    let mut begin = call("c1", "terminal");
    begin.runtime_pid = Some(runtime.id());
    assert!(run.begin(begin).unwrap());
    write(folder, "a.txt", "half written when the runtime died\n");
    assert_eq!(run.rewind(0, false).unwrap_err().code, "code_timeline_busy");
    runtime.kill().unwrap();
    runtime.wait().unwrap();
    // The window closed without its end: what it holds is uncertain (the
    // person may have written there meanwhile), kept unless asked.
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.kept_uncertain, vec!["a.txt"], "{report:?}");
    let report = run.rewind(0, true).unwrap();
    assert_eq!(report.restored, vec!["a.txt"]);
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a\n"
    );
}

/// The person edits a file while a background process an earlier call left
/// runs: the change is uncertain, and a rewind keeps it unless asked.
#[test]
fn an_edit_by_hand_while_a_background_process_lives_is_kept() {
    if !git_available() {
        return;
    }
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "notes.md", "notes\n");
    let run = RunTimeline::start("run_bg", Store::open(&bench.root, folder).unwrap()).unwrap();
    run.watch();
    let mut process = Command::new("sleep").arg("30").spawn().unwrap();
    run.begin(call("c1", "terminal")).unwrap();
    run.end(CallEnd {
        call_id: "c1".into(),
        tool_name: None,
        background: Some((Some("proc_1".into()), Some(process.id()))),
    })
    .unwrap();
    write(folder, "notes.md", "notes, and what I typed meanwhile\n");
    run.observe().unwrap();
    process.kill().unwrap();
    process.wait().unwrap();
    let steps = run.steps();
    assert_eq!(steps.last().unwrap().attribution, Attribution::Background);
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.kept_uncertain, vec!["notes.md"]);
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.md")).unwrap(),
        "notes, and what I typed meanwhile\n"
    );
    // Asked for, after the person confirmed it.
    run.rewind(0, true).unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.md")).unwrap(),
        "notes\n"
    );
    run.close();
}

/// Two processes on one folder: while one follows it (the app, a CLI run),
/// the other can neither follow it nor rewind it, and gets it back once the
/// first is gone.
#[test]
fn two_processes_never_record_the_same_folder() {
    if !git_available() || Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "a.txt", "a\n");
    let store = Store::open(&bench.root, folder).unwrap();
    let mut other = Command::new("python3")
        .args([
            "-c",
            "import fcntl, sys\nf = open(sys.argv[1], 'a')\nfcntl.flock(f, fcntl.LOCK_EX)\nprint('held', flush=True)\nsys.stdin.read()\n",
        ])
        .arg(store.dir().join("live.lock"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(other.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    assert_eq!(line.trim(), "held");
    let run = RunTimeline::start("run_two", store.clone()).unwrap();
    let refused = run.hold(std::time::Duration::from_millis(300)).unwrap_err();
    assert_eq!(refused.code, "code_timeline_folder_busy");
    assert_eq!(
        timeline::lock::acquire(store.dir()).unwrap_err().code,
        "code_timeline_folder_busy"
    );
    drop(other.stdin.take());
    other.wait().unwrap();
    run.hold(std::time::Duration::from_secs(5)).unwrap();
    // Now this process holds it, and another one is refused.
    let probe = Command::new("python3")
        .args([
            "-c",
            "import fcntl, sys\nf = open(sys.argv[1], 'a')\ntry:\n    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)\n    print('took it')\nexcept OSError:\n    print('refused')\n",
        ])
        .arg(store.dir().join("live.lock"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "refused");
    run.close();
}

/// The strategy the plugin recomputes for an edit is the one the pinned
/// runtime uses, on a corpus that covers what used to differ (a byte order
/// mark, Windows line endings, multi-hunk patches). Needs the pinned
/// runtime installed (the app's development build installs it); skipped
/// without it.
/// The Hermes commit the app pins (`HERMES_AGENT_INSTALL_COMMIT`).
fn pinned_commit() -> String {
    let source = std::fs::read_to_string("src/hermes_bridge.rs").unwrap();
    source
        .split("HERMES_AGENT_INSTALL_COMMIT: &str = \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_string()
}

/// The pinned runtime, when one is installed here (the app's development
/// build installs it), or the one `SUBROSA_HERMES_AGENT_DIR` names.
fn pinned_runtime() -> Option<PathBuf> {
    let pinned = pinned_commit();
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

const VENDORED: &str = "tests/fixtures/hermes-pinned";

/// Where the runtime's Python files come from for a gate test: the
/// installed pinned runtime with its own Python, or (CI) the vendored files
/// with any Python 3, which must then be there.
fn runtime_sources() -> Vec<(PathBuf, PathBuf, &'static str)> {
    let mut sources = Vec::new();
    if let Some(installed) = pinned_runtime() {
        let python = installed.join("venv/bin/python");
        sources.push((installed.clone(), python.clone(), "local"));
        sources.push((PathBuf::from(VENDORED), python, "minimal"));
        return sources;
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
        // The vendored runtime is written for Python 3.10 and later; an
        // older one fails here, never skips.
        let recent = Command::new("python3")
            .args([
                "-c",
                "import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)",
            ])
            .status()
            .is_ok_and(|status| status.success());
        assert!(
            recent,
            "python3 is older than 3.10: the code timeline's gate needs 3.10 or later"
        );
        sources.push((PathBuf::from(VENDORED), PathBuf::from("python3"), "minimal"));
    }
    sources
}

/// The vendored files are the pinned runtime's, byte for byte: their
/// manifest says so, and an installed runtime agrees.
#[test]
fn the_vendored_runtime_files_are_the_pinned_ones() {
    let manifest = std::fs::read_to_string(format!("{VENDORED}/MANIFEST.txt")).unwrap();
    // A Hermes bump that does not copy these files again fails here.
    let pinned = pinned_commit();
    assert!(
        manifest.contains(&format!("at commit {pinned}")),
        "the vendored files are not those of the pinned commit {pinned}: copy them again (FORK_NOTES)"
    );
    let installed = pinned_runtime();
    let mut files = 0;
    for line in manifest.lines().filter(|line| !line.starts_with('#')) {
        let (sha, path) = line.split_once("  ").unwrap();
        let vendored = std::fs::read(format!("{VENDORED}/{path}")).unwrap();
        assert_eq!(
            sha256_hex(&vendored),
            sha,
            "{path} differs from its manifest"
        );
        if let Some(installed) = &installed {
            let real = std::fs::read(installed.join(path)).unwrap();
            assert_eq!(
                sha256_hex(&real),
                sha,
                "{path} differs from the installed runtime"
            );
        }
        files += 1;
    }
    assert!(files >= 10);
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The strategy the plugin recomputes for an edit is the one the pinned
/// runtime uses, on a corpus that covers what used to differ (a byte order
/// mark, Windows line endings, multi-hunk patches). Runs on the installed
/// runtime and on the vendored files, or on the vendored files alone.
#[cfg(unix)]
#[test]
fn the_plugins_edit_strategy_is_the_runtimes() {
    let mut runs = 0;
    for (hermes, python, backend) in runtime_sources() {
        let homes = test_runtime_python::homes();
        let output = homes
            .python(&python)
            .arg("-I")
            .arg("tests/fixtures/code_strategy_harness.py")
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
        assert!(lines.len() >= 15, "{lines:?}");
        let different: Vec<&serde_json::Value> =
            lines.iter().filter(|l| l["same"] != true).collect();
        assert!(
            different.is_empty(),
            "{backend}: the plugin and the runtime disagree: {different:#?}"
        );
        runs += 1;
    }
    if runs == 0 {
        eprintln!("no python3 here: the strategy corpus is skipped");
    }
}

/// The token never reaches the agent's commands: the runtime builds each
/// command's environment from its own when the command starts
/// (`tools/environments/local.py`, `_make_run_env`), and once the plugin
/// has loaded, that environment has neither the token nor the path of the
/// file it came in, and the file is gone.
#[cfg(unix)]
#[test]
fn the_agents_commands_never_see_the_code_services_token() {
    for (hermes, python, _) in runtime_sources() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("subrosa-code/coords-test.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            r#"{"url":"http://127.0.0.1:9","token":"tok-should-stay-hidden"}"#,
        )
        .unwrap();
        let script = "import importlib.util, os, sys\n\
             sys.path.insert(0, sys.argv[1])\n\
             spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[2])\n\
             plugin = importlib.util.module_from_spec(spec)\n\
             spec.loader.exec_module(plugin)\n\
             from tools.environments.local import _make_run_env\n\
             env = _make_run_env({})\n\
             assert 'tok-should-stay-hidden' not in repr(env), env\n\
             assert 'SUBROSA_CODE_COORDS' not in env, env\n\
             assert not os.path.exists(sys.argv[3])\n\
             assert plugin._coordinates()[1] == 'tok-should-stay-hidden'\n\
             print('hidden')\n";
        let output = test_runtime_python::command(&python, home.path(), home.path())
            .unwrap()
            .arg("-I")
            .arg("-c")
            .arg(script)
            .arg(std::fs::canonicalize(&hermes).unwrap())
            .arg(std::fs::canonicalize("src/hermes/subrosa_code.py").unwrap())
            .arg(&file)
            .env("SUBROSA_CODE_COORDS", &file)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hidden");
    }
}
