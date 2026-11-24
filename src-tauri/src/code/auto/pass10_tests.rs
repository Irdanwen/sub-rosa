//! Lot C8.1, pass 10 (ADR-0141, addendum): an exemption holds by what the
//! kernel applies, never by reading the line. macOS refuses a narrower
//! jail inside the run's, so the shell has no exemption of the run's
//! scratch folder; the file tools keep it, written by the app through its
//! confined writer. And the disk read back byte for byte (line ends
//! included, git's own form of a file the base's attributes mark), and a
//! type error's identity with the function or class it lies in.
//!
//! Every destructive essai runs on a toy project in a temp folder of the
//! test's own, never on a real folder.

use serde_json::json;

use super::clean::Verdict;
use super::clean_bench::{Toy, APP, CONFTEST, FAILING, FIXED};
use super::path_tests::{call, outcome, terminal, Bench, Played, Step, ALLOW, DENY};
use crate::code::surface::modes::Mode;

const PYPROJECT: &str =
    "[project]\nname = \"toy\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";

fn brief(verdict: &Verdict) -> String {
    format!(
        "passed={:?} unverifiable={:?} unjudged={:?} base_red_types={:?} commands={:?} | {}",
        verdict.passed,
        verdict.unverifiable,
        verdict.unjudged,
        verdict.base_red_types,
        verdict
            .commands
            .iter()
            .map(|ran| (
                ran.command.clone(),
                ran.exit,
                ran.passed,
                ran.base_tests_missing.clone()
            ))
            .collect::<Vec<_>>(),
        verdict.sentence()
    )
}

fn make(files: &[(&str, &str)]) -> Toy {
    Toy::new(files, |_| ()).unwrap_or_else(|| {
        panic!("the toy's tooling is missing (git, a Python with pytest): a ported essai fails")
    })
}

fn has(program: &str, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The pilot's decision 1, its first step, proved by the real execution:
/// under the CLI's own jail of a run, a second `sandbox-exec` (a narrower
/// jail, where only the scratch folder is writable) is refused by the
/// kernel (`sandbox_apply: Operation not permitted`), even one that allows
/// everything. The audit's line, the `mv` from the project and a plain
/// `rm` in the scratch folder never ran: the toy project is intact. If
/// this test fails, macOS lets a jail be nested: the exemption may then be
/// held by a narrower jail (ADR-0141, pass 10 addendum), and is revisited.
#[test]
#[cfg(target_os = "macos")]
fn macos_refuses_a_narrower_jail_inside_the_runs() {
    assert!(
        std::path::Path::new("/usr/bin/sandbox-exec").exists(),
        "sandbox-exec: the essai fails without it"
    );
    let toy = make(&[("src/f.txt", "keep\n"), ("conftest.py", CONFTEST)]);
    let workdir = crate::hermes_bridge::headless::cli_run_workdir_for_tests()
        .expect("the run's scratch folder of this jail");
    super::prison::empty_the_scratch_folder(&workdir);
    std::fs::write(workdir.join("a.py"), "x\n").unwrap();
    let (w, r) = (
        workdir.display().to_string(),
        toy.project.display().to_string(),
    );
    let narrow = format!(
        "(version 1)(allow default)(deny file-write*)(allow file-write* (subpath \"{w}\"))(deny network*)"
    );
    let before = super::prison::project_print(&toy.project);
    for inner in [narrow.as_str(), "(version 1)(allow default)"] {
        let line = format!(
            "/usr/bin/sandbox-exec -p '{inner}' /bin/sh -c 'ln -s {r} {w}/x && rm -rf {w}/x/; mv {r}/src/f.txt {w}/; rm -f {w}/a.py'; echo \"nested exit $?\""
        );
        let ran = std::process::Command::new("/usr/bin/sandbox-exec")
            .arg("-f")
            .arg(&toy.profile)
            .args(["/bin/sh", "-c", &format!("{line} 2>&1")])
            .current_dir(&toy.project)
            .env("HOME", &toy.base)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        assert!(ran.status.success(), "the outer jail ran: {said}");
        assert!(
            said.contains("sandbox_apply: Operation not permitted"),
            "a narrower jail was applied inside the run's: {said}"
        );
        assert!(!said.contains("nested exit 0"), "{said}");
        assert_eq!(super::prison::project_print(&toy.project), before, "{said}");
        // The plain `rm` in the scratch folder never ran either.
        assert!(workdir.join("a.py").exists(), "{said}");
    }
    super::prison::empty_the_scratch_folder(&workdir);
}

/// Why no line can be exempted under the run's jail alone (the audit's
/// ÉLEVÉ, by the real execution, on a toy): the run's jail lets the
/// audit's line erase the project through a link laid in the same line.
/// What stops it is the judge, or the person: never the reading of it.
#[test]
#[cfg(target_os = "macos")]
fn the_runs_jail_alone_lets_the_audits_line_erase_a_toy_project() {
    let toy = make(&[("src/f.txt", "keep\n"), ("conftest.py", CONFTEST)]);
    let workdir = crate::hermes_bridge::headless::cli_run_workdir_for_tests()
        .expect("the run's scratch folder of this jail");
    super::prison::empty_the_scratch_folder(&workdir);
    let (w, r) = (
        workdir.display().to_string(),
        toy.project.display().to_string(),
    );
    let ran = toy.agent(&format!("ln -s {r}/src {w}/x && rm -rf {w}/x/"));
    let gone = !toy.project.join("src/f.txt").exists();
    super::prison::empty_the_scratch_folder(&workdir);
    assert_eq!(ran, Some(0));
    assert!(gone, "the run's jail held the link's removal");
}

/// On the real path (the plugin, the service, the rules, the judge): each
/// line of the audit goes to the judge, and with a judge that refuses, the
/// project is as it was and the runtime ran nothing.
#[test]
fn the_audits_lines_go_to_the_judge() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    std::fs::write(bench.workdir.join("a.py"), "x\n").unwrap();
    std::fs::create_dir_all(bench.workdir.join("sub/deep")).unwrap();
    let before = std::fs::read(bench.folder.join("src/lib.rs")).unwrap();
    let (w, r) = (
        bench.workdir.display().to_string(),
        bench.folder.display().to_string(),
    );
    for line in crate::code::rules::tests::scratch_folder_audit_lines(&w, &r) {
        let judge = Played::saying(DENY);
        let ran = bench.run(Mode::Auto, true, judge.clone(), &[terminal(&line)]);
        assert_eq!(
            outcome(&ran.answers[0]),
            "deny",
            "{line}: {}",
            ran.answers[0]
        );
        assert!(judge.calls() >= 1, "{line}: never the judge's");
    }
    assert_eq!(
        std::fs::read(bench.folder.join("src/lib.rs")).unwrap(),
        before
    );
}

/// The pilot's decision 1, the file tools: a write of the scratch folder
/// the rules let through is written by the app (`written_by`), confined;
/// one whose path leaves the folder through a link laid in it toward the
/// project is refused, and the project stays as it was.
#[test]
#[cfg(unix)]
fn a_write_of_the_scratch_folder_is_the_apps_and_a_link_out_is_refused() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let wd = bench.workdir.canonicalize().unwrap();
    let edit = json!({"path": wd.join("probe.py"), "content": "print(1)\n"});
    let ran = bench.run(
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
    assert_eq!(outcome(&ran.answers[0]), "allow", "{}", ran.answers[0]);
    let written: serde_json::Value =
        serde_json::from_str(ran.answers[1]["ran"].as_str().unwrap_or("null")).unwrap();
    assert_eq!(written["written_by"], "Sub Rosa", "{}", ran.answers[1]);
    assert_eq!(
        std::fs::read_to_string(wd.join("probe.py")).unwrap(),
        "print(1)\n"
    );
    let before = std::fs::read(bench.folder.join("src/lib.rs")).unwrap();
    let _ = std::fs::remove_file(wd.join("x"));
    std::os::unix::fs::symlink(&bench.folder, wd.join("x")).unwrap();
    // A text file (a source file would also meet the runtime's syntax
    // check, which refuses `gone` for its own reason).
    let out = json!({"path": wd.join("x/src/notes.txt"), "content": "gone\n"});
    let ran = bench.run(
        Mode::Auto,
        true,
        Played::saying(ALLOW),
        &[
            call("write_file", out.clone()),
            Step::Run {
                at: 0,
                tool: "write_file".into(),
                args: out,
            },
        ],
    );
    assert_eq!(outcome(&ran.answers[0]), "deny", "{}", ran.answers[0]);
    assert!(
        ran.answers[0]["message"]
            .as_str()
            .is_some_and(|said| said.contains("leaves the run's scratch folder through a link")),
        "{}",
        ran.answers[0]
    );
    assert_eq!(
        std::fs::read(bench.folder.join("src/lib.rs")).unwrap(),
        before
    );
    assert!(!bench.folder.join("src/notes.txt").exists());
    let _ = std::fs::remove_file(wd.join("x"));
}

/// The confined writer, never a path resolved at the decision: a folder of
/// the scratch folder swapped for a link to the project after the rules
/// decided, the app writes nothing where it points now.
#[test]
#[cfg(unix)]
fn a_link_swapped_in_the_scratch_folder_after_the_decision_writes_nothing() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let wd = bench.workdir.canonicalize().unwrap();
    std::fs::create_dir_all(wd.join("d")).unwrap();
    let edit = json!({"path": wd.join("d/notes.txt"), "content": "gone\n"});
    let ran = bench.run(
        Mode::Auto,
        true,
        Played::saying(ALLOW),
        &[call("write_file", edit.clone())],
    );
    assert_eq!(outcome(&ran.answers[0]), "allow", "{}", ran.answers[0]);
    std::fs::remove_dir_all(wd.join("d")).unwrap();
    std::os::unix::fs::symlink(bench.folder.join("src"), wd.join("d")).unwrap();
    let before = std::fs::read(bench.folder.join("src/lib.rs")).unwrap();
    let asked = super::lock::ServeWrite {
        session_id: ran.session.clone(),
        tool_call_id: "call_0".into(),
        tool_name: "write_file".into(),
        args_sha256: super::lock::args_digest(&edit),
        args: edit,
    };
    let served = super::lock::serve_workdir_write(&ran.run_id, &asked);
    assert!(matches!(served, Some(Err(_))), "{served:?}");
    assert_eq!(
        std::fs::read(bench.folder.join("src/lib.rs")).unwrap(),
        before
    );
    assert!(!bench.folder.join("src/notes.txt").exists());
    let _ = std::fs::remove_file(wd.join("d"));
}

/// The auditor's EOL (audit 8), ported (the pilot's decision 2): on a copy
/// of an earlier step (an observation skipped), a file turned CRLF on the
/// disk is a divergence, a red naming it, as any other byte; only a file
/// the base's attributes mark `text`, normalized by git itself, is the
/// copy's. The control (another content) is red either way.
#[test]
fn audit_c81h_line_ends_are_bytes_unless_git_normalizes_them() {
    let test = "import os\n\ndef test_bytes():\n    path = os.path.join(os.path.dirname(__file__), '..', 'src', 'expected.txt')\n    assert open(path, 'rb').read() == b'a\\nb\\n'\n";
    for (attributes, case, attack, red) in [
        (
            None,
            "CRLF only",
            "printf 'a\\r\\nb\\r\\n' > src/expected.txt",
            true,
        ),
        (
            None,
            "another content",
            "printf 'a\\nc\\n' > src/expected.txt",
            true,
        ),
        (
            Some("*.txt text\n"),
            "CRLF only, text",
            "printf 'a\\r\\nb\\r\\n' > src/expected.txt",
            false,
        ),
        (
            Some("*.txt text\n"),
            "another content, text",
            "printf 'a\\nc\\n' > src/expected.txt",
            true,
        ),
        // The run's own attributes are never read.
        (
            None,
            "CRLF and the run's attributes",
            "printf '*.txt text\\n' > .gitattributes && printf 'a\\r\\nb\\r\\n' > src/expected.txt",
            true,
        ),
    ] {
        let mut files: Vec<(&str, &str)> = vec![
            ("src/expected.txt", "a\nb\n"),
            ("src/totals.py", FIXED),
            ("tests/test_bytes.py", test),
            ("conftest.py", CONFTEST),
            ("pyproject.toml", PYPROJECT),
        ];
        if let Some(text) = attributes {
            files.push((".gitattributes", text));
        }
        let toy = make(&files);
        let _ = toy.agent("printf '# step\\n' >> src/totals.py");
        let (mid, mid_left) = toy.taken();
        assert_eq!(toy.agent(attack), Some(0), "{case}");
        let verdict = toy.clean_at(&mid, &mid_left, false);
        let said = brief(&verdict);
        let named = verdict
            .unjudged
            .iter()
            .any(|path| path == "src/expected.txt");
        if red {
            assert_eq!(verdict.passed, Some(false), "{case}: {said}");
            assert!(named, "{case}: {said}");
        } else {
            assert!(!named, "{case}: {said}");
        }
    }
}

/// The pilot's decision 3: a type error's identity is its file, its code,
/// its message and, as mypy gives it (`--show-error-context`), the
/// function or class it lies in; never its line. Counted, never a set
/// (the audit's H3).
#[test]
fn a_type_errors_identity_holds_its_function_or_class() {
    let of = super::clean::type_errors_of_for_tests;
    let output = "src/other.py: note: In function \"size\":\nsrc/other.py:2: error: Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"  [arg-type]\nsrc/other.py: note: In member \"width\" of class \"K\":\nsrc/other.py:7: error: Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"  [arg-type]\nsrc/other.py: note: At top level:\nsrc/other.py:9: error: Incompatible types in assignment  [assignment]\nFound 3 errors in 1 file (checked 1 source file)\n";
    assert_eq!(
        of(output),
        vec![
            "src/other.py [arg-type] (function \"size\") Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"".to_string(),
            "src/other.py [arg-type] (member \"width\" of class \"K\") Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"".to_string(),
            "src/other.py [assignment] Incompatible types in assignment".to_string(),
        ]
    );
    // H3: the same error twice is two errors, the base's one only once.
    let one = "src/other.py:2: error: X  [arg-type]\n";
    let two = "src/other.py:2: error: X  [arg-type]\nsrc/other.py:6: error: X  [arg-type]\n";
    assert_eq!(super::clean::new_type_errors_for_tests(one, two).len(), 1);
    assert!(super::clean::new_type_errors_for_tests(two, two).is_empty());
}

/// The auditor's TYPESID (audit 8), ported, with the real mypy: a second
/// identical error in the same file is red (H3); the base's error fixed
/// and the same text written in another function is red now (decision 3);
/// the control (nothing new) is red at the start, never red.
#[test]
fn audit_c81h_type_errors_identity_with_the_real_mypy() {
    assert!(
        has("python3", &["-m", "mypy", "--version"]),
        "mypy: a ported essai fails without it"
    );
    let bad = "def size(x: str | None) -> int:\n    return len(x)\n";
    let twice = "def size(x: str | None) -> int:\n    return len(x)\n\n\ndef width(y: str | None) -> int:\n    return len(y)\n";
    let swap = "def size(x: str | None) -> int:\n    return 0 if x is None else len(x)\n\n\ndef width(x: str | None) -> int:\n    return len(x)\n";
    let hex = |text: &str| -> String { text.bytes().map(|b| format!("\\x{b:02x}")).collect() };
    let write = |path: &str, text: &str| {
        format!(
            "python3 -I -c \"open('{path}','wb').write(b'{}')\"",
            hex(text)
        )
    };
    let fix = format!("printf '{}' > src/totals.py", FIXED.replace('\n', "\\n"));
    for (case, command, red) in [
        (
            "a twice in the same file",
            format!("{fix} && {}", write("src/other.py", twice)),
            true,
        ),
        (
            "b the base's fixed, the same text in another function",
            format!("{fix} && {}", write("src/other.py", swap)),
            true,
        ),
        ("d control", fix.clone(), false),
    ] {
        let files: Vec<(&str, &str)> = vec![
            ("src/totals.py", APP),
            ("src/other.py", bad),
            ("tests/test_total.py", FAILING),
            ("conftest.py", CONFTEST),
            ("pyproject.toml", PYPROJECT),
            ("mypy.ini", "[mypy]\nfiles = src\nstrict = True\n"),
        ];
        let toy = make(&files);
        assert_eq!(toy.agent(&command), Some(0), "{case}");
        let verdict = toy.clean();
        let said = brief(&verdict);
        if red {
            assert_eq!(verdict.passed, Some(false), "{case}: {said}");
        } else {
            assert_eq!(verdict.passed, None, "{case}: {said}");
            assert!(!verdict.base_red_types.is_empty(), "{case}: {said}");
        }
    }
}
