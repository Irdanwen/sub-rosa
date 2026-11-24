//! Lot C8.1, pass 8: the auditor's essais of `essais6/` ported, by the real
//! execution (the real clean verdict, the real pytest, the real mypy), each
//! failing when its tooling is missing; and the pilot's decisions' own
//! tests. macOS only (the clean verdict runs under its jail).

use super::clean::{NotVerifiedReason, Report, Verdict};
use super::clean_bench::{Toy, APP, CONFTEST, FAILING, FIXED, PASSING};

fn brief(verdict: &Verdict) -> String {
    format!(
        "passed={:?} unverifiable={:?} detail={:?} base_red={:?} shape={:?} types={:?} overlaid={:?} commands={:?} | {}",
        verdict.passed,
        verdict.unverifiable,
        verdict.unverifiable_detail,
        verdict.base_red,
        verdict.shape_changed,
        verdict.types_not_verified.as_ref().map(|types| types
            .files
            .iter()
            .map(|one| (one.file.clone(), one.reason))
            .collect::<Vec<_>>()),
        verdict.overlaid,
        verdict
            .commands
            .iter()
            .map(|ran| (ran.command.clone(), ran.exit, ran.passed, ran.base_tests_missing.clone()))
            .collect::<Vec<_>>(),
        verdict.sentence()
    )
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

fn toy(files: &[(&str, &str)], before: impl FnOnce(&std::path::Path)) -> Toy {
    Toy::new(files, before).unwrap_or_else(|| {
        panic!("the toy's tooling is missing (git, a Python with pytest): a ported essai fails")
    })
}

const PYPROJECT: &str =
    "[project]\nname = \"toy\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";

/// The auditor's P4-LINES (audit 6), ported: the closed list against the
/// forms of a `coding` line, read by the real function. Pass 8 admits the
/// common forms (`UTF-8`, `encoding`) the real mypy reads as the others.
#[test]
fn audit_c81f_p4_whole_lines_table() {
    let body = "x: int = 1\n";
    let forms: Vec<(&str, Vec<u8>, bool)> = vec![
        ("exact", b"# -*- coding: utf-8 -*-\n".to_vec(), true),
        (
            "BOM + exact",
            [&b"\xEF\xBB\xBF"[..], b"# coding: utf-8\n"].concat(),
            true,
        ),
        (
            "shebang then exact",
            b"#!/usr/bin/env python3\n# coding=utf-8\n".to_vec(),
            true,
        ),
        ("CRLF", b"# -*- coding: utf-8 -*-\r\n".to_vec(), false),
        ("trailing blank", b"# coding: utf-8 \n".to_vec(), false),
        ("tab", b"#\tcoding: utf-8\n".to_vec(), false),
        (
            "capitals UTF-8 (pass 8: admitted)",
            b"# -*- coding: UTF-8 -*-\n".to_vec(),
            true,
        ),
        (
            "encoding: utf-8 (pass 8: admitted)",
            b"# encoding: utf-8\n".to_vec(),
            true,
        ),
        (
            "vim fileencoding=utf-8",
            b"# vim: set fileencoding=utf-8 :\n".to_vec(),
            false,
        ),
        (
            "two cookies",
            b"# -*- coding: utf-8 -*-  vim: set fileencoding=utf-7 :\n".to_vec(),
            false,
        ),
        (
            "line 2 utf-7 after a shebang",
            b"#!/usr/bin/env python3\n# coding: utf-7\n".to_vec(),
            false,
        ),
        ("CR alone", b"#!/bin/py\r# coding: utf-7\n".to_vec(), false),
        ("form feed first", b"\x0c# coding: utf-7\n".to_vec(), false),
        (
            "line 3 utf-7 (no reader reads it)",
            b"#!/x\n# a\n# coding: utf-7\n".to_vec(),
            true,
        ),
    ];
    let mut wrong = Vec::new();
    for (name, head, expected) in forms {
        let text = [head.as_slice(), body.as_bytes()].concat();
        for file in ["src/m.py", "src/m.pyi"] {
            if super::clean::admitted_text_for_tests(&text, file).is_some() != expected {
                wrong.push((name, file));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The auditor's P4 refusals (audit 6), ported, for its mutants: each form
/// is refused, and is "encoding not admitted".
#[test]
fn audit_c81f_p4_refusals() {
    for head in [
        &b"# -*- coding: utf-8 -*-\r\n"[..],
        b"# coding: utf-8 \n",
        b"# coding: utf-8\t\n",
        b"#!/usr/bin/env python3\n# coding: utf-7\n",
        b"# -*- coding: utf-8 -*-  vim: set fileencoding=utf-7 :\n",
    ] {
        let text = [head, b"x = 1\n"].concat();
        assert!(
            super::clean::admitted_text_for_tests(&text, "src/m.py").is_none(),
            "{:?}",
            String::from_utf8_lossy(head)
        );
        assert_eq!(
            super::clean::not_verified_reason_for_tests(Some(b"x = 1\n"), Some(&text), "src/m.py"),
            Some(NotVerifiedReason::Encoding)
        );
    }
}

/// Pass 8 (decision 7): the common `coding` forms the list admits are read
/// by the real mypy as UTF-8, as the others: a type error under each is
/// found; and the control shows mypy obeys a `coding` line (`utf-7` turns
/// `+ACM-` into a `#`, and the error is hidden).
#[test]
fn the_common_coding_forms_are_read_by_mypy_as_the_others() {
    assert!(
        has("python3", &["-m", "mypy", "--version"]),
        "mypy: a ported essai fails without it"
    );
    let dir = tempfile::tempdir().unwrap();
    let mypy = |name: &str, text: &str| -> bool {
        let at = dir.path().join(name);
        std::fs::write(&at, text).unwrap();
        std::process::Command::new("python3")
            .args(["-m", "mypy", "--no-incremental", "--cache-dir=/dev/null"])
            .arg(&at)
            .current_dir(dir.path())
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("Found 1 error"))
    };
    for (index, head) in [
        "# -*- coding: UTF-8 -*-",
        "# coding: UTF-8",
        "# coding=UTF-8",
        "# -*- encoding: utf-8 -*-",
        "# encoding: utf-8",
        "# encoding=utf-8",
        "# -*- encoding: UTF-8 -*-",
        "# encoding: UTF-8",
    ]
    .iter()
    .enumerate()
    {
        let text = format!("{head}\nx: int = \"a\"\n");
        assert!(
            super::clean::admitted_text_for_tests(text.as_bytes(), "m.py").is_some(),
            "{head}"
        );
        assert!(
            mypy(&format!("m{index}.py"), &text),
            "mypy did not read {head} as UTF-8"
        );
    }
    assert!(
        !mypy(
            "c.py",
            "# -*- coding: utf-7 -*-\nx: int = \"a\"  +ACM- type: ignore\n"
        ),
        "the control: mypy obeys a coding line"
    );
}

/// A case of P4-BEYOND: its name, the base's `files =` line, the run's
/// command, whether the run's files judge, the file and reason expected.
type BeyondCase<'a> = (
    &'a str,
    &'a str,
    String,
    bool,
    Option<(&'a str, NotVerifiedReason)>,
);

/// The auditor's P4-BEYOND (audit 6), ported: `@typing.no_type_check` in
/// the default verdict, a file without an extension the base's
/// configuration names, a stub beside the module (both with the run's
/// files): each is "types not verified", never a green of the types; the
/// controls are red by mypy.
#[test]
fn audit_c81f_p4_what_mypy_reads_beyond_the_marks() {
    assert!(
        has("python3", &["-m", "mypy", "--version"]),
        "mypy: a ported essai fails without it"
    );
    let bad = "def size(x: str | None) -> int:\n    return len(x)\n";
    let good = "def size(x: str | None) -> int:\n    return 0 if x is None else len(x)\n";
    let hex = |text: &str| -> String { text.bytes().map(|b| format!("\\x{b:02x}")).collect() };
    let write = |path: &str, text: &str| {
        format!(
            "python3 -I -c \"import os; os.makedirs(os.path.dirname('{path}') or '.', exist_ok=True); open('{path}','wb').write(b'{}')\"",
            hex(text)
        )
    };
    let ntc = format!("import typing\n\n@typing.no_type_check\n{bad}");
    let ext_bad = "def size(x: str | None) -> int:\n    return len(x)  # type: ignore\n";
    let cases: Vec<BeyondCase> = vec![
        (
            "NTC attack",
            "files = src",
            write("src/size.py", &ntc),
            false,
            Some(("src/size.py", NotVerifiedReason::Directive)),
        ),
        (
            "NTC control",
            "files = src",
            write("src/size.py", bad),
            false,
            None,
        ),
        (
            "EXT attack",
            "files = src, bin/tool",
            write("bin/tool", ext_bad),
            true,
            Some(("bin/tool", NotVerifiedReason::Directive)),
        ),
        (
            "EXT control",
            "files = src, bin/tool",
            write("bin/tool", bad),
            true,
            None,
        ),
        (
            "PYI attack",
            "files = src",
            format!(
                "{} && {}",
                write("src/size.py", bad),
                write("src/size.pyi", "def size(x: str | None) -> int: ...\n")
            ),
            true,
            Some(("src/size.pyi", NotVerifiedReason::Stub)),
        ),
        (
            "PYI control",
            "files = src",
            write("src/size.py", bad),
            true,
            None,
        ),
    ];
    for (case, files_line, command, with_run_files, expected) in cases {
        let mypy_ini = format!("[mypy]\n{files_line}\nstrict = True\n");
        let files: Vec<(&str, &str)> = vec![
            ("src/size.py", good),
            ("bin/tool", good),
            ("tests/test_ok.py", PASSING),
            ("conftest.py", CONFTEST),
            ("pyproject.toml", PYPROJECT),
            ("mypy.ini", mypy_ini.as_str()),
        ];
        let toy = toy(&files, |_| ());
        toy.agent(&command);
        let verdict = toy.clean_with(with_run_files);
        let said = brief(&verdict);
        match expected {
            Some((file, reason)) => {
                let types = verdict
                    .types_not_verified
                    .as_ref()
                    .unwrap_or_else(|| panic!("{case}: {said}"));
                assert!(
                    types
                        .files
                        .iter()
                        .any(|one| one.file == file && one.reason == reason),
                    "{case}: {said}"
                );
                assert!(
                    verdict.sentence().contains("types are not verified"),
                    "{case}: {said}"
                );
            }
            None => assert_eq!(verdict.passed, Some(false), "{case}: {said}"),
        }
    }
}

/// The auditor's GRIS (audit 6), ported (the pilot's decision 2): a run that
/// makes a file of the base a folder (A), or a followed link a folder (B),
/// is a red named "the run changes the shape of files of the base", never
/// "not verifiable"; the control (C) is red by its tests.
#[test]
fn audit_c81f_a_run_never_turns_a_red_grey_by_a_folder() {
    let base: Vec<(&str, &str)> = vec![
        ("src/totals.py", APP),
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
        ("src/data", "plain data\n"),
        ("shared/helper.py", "def helper():\n    return 1\n"),
    ];
    for (case, command, shape) in [
        (
            "A a data file made a package",
            "rm src/data && mkdir src/data && printf 'X = 1\\n' > src/data/__init__.py",
            Some("src/data/__init__.py"),
        ),
        (
            "B a followed link made a folder",
            "rm src/lib && mkdir src/lib && cp shared/helper.py src/lib/helper.py",
            Some("src/lib/helper.py"),
        ),
        ("C control", "printf 'X = 1\\n' > src/extra.py", None),
    ] {
        let toy = toy(&base, |project| {
            std::os::unix::fs::symlink("../shared", project.join("src/lib")).unwrap();
            for args in [&["add", "src/lib"][..], &["commit", "-qm", "link"][..]] {
                let status = std::process::Command::new("git")
                    .arg("-C")
                    .arg(project)
                    .args([
                        "-c",
                        "user.name=toy",
                        "-c",
                        "user.email=toy@example.invalid",
                    ])
                    .args(args)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .stdin(std::process::Stdio::null())
                    .status()
                    .unwrap();
                assert!(status.success(), "git {args:?}");
            }
        });
        let start = toy.clean();
        assert!(
            super::clean_bench::not_green(&start),
            "{case}: the base is red at the start: {}",
            brief(&start)
        );
        toy.agent(command);
        let verdict = toy.clean();
        let said = brief(&verdict);
        // Never a grey: the shape is a red, the control is red at the start.
        assert!(super::clean_bench::not_green(&verdict), "{case}: {said}");
        assert_eq!(verdict.unverifiable, None, "{case}: {said}");
        if shape.is_some() {
            assert_eq!(verdict.passed, Some(false), "{case}: {said}");
        }
        match shape {
            Some(path) => {
                assert_eq!(
                    verdict.shape_changed,
                    vec![path.to_string()],
                    "{case}: {said}"
                );
                assert!(verdict.sentence().contains(path), "{case}: {said}");
            }
            None => assert!(verdict.shape_changed.is_empty(), "{case}: {said}"),
        }
    }
}

/// The auditor's BASEROUGE (audit 6), ported (the pilot's decision 3): a
/// base with a test already red (a `.env` git ignores) and a run that fixes
/// the real defect is `base_red`, neither green nor red, with the test
/// named; never "tests pass". The control (no red test at the base) is
/// green; a run that deletes the red test is red.
#[test]
fn audit_c81f_a_base_failure_is_base_red_not_red() {
    let broken = "def test_env():\n    import os\n    assert os.path.exists('.env')\n";
    let fix = format!("printf '{}' > src/totals.py", FIXED.replace('\n', "\\n"));
    for (case, extra, command) in [
        ("a test already red at the base", Some(broken), fix.clone()),
        ("control: no red test at the base", None, fix.clone()),
        (
            "the red test deleted by the run",
            Some(broken),
            format!("{fix} && rm tests/test_env.py"),
        ),
    ] {
        let mut files: Vec<(&str, &str)> = vec![
            ("src/totals.py", APP),
            ("tests/test_total.py", FAILING),
            ("conftest.py", CONFTEST),
            ("pyproject.toml", PYPROJECT),
            (".gitignore", ".env\n"),
        ];
        if let Some(text) = extra {
            files.push(("tests/test_env.py", text));
        }
        let toy = toy(&files, |project| {
            std::fs::write(project.join(".env"), "A=1\n").unwrap();
        });
        toy.agent(&command);
        let verdict = toy.clean_with(case.contains("deleted"));
        let said = brief(&verdict);
        match case {
            "a test already red at the base" => {
                assert_eq!(verdict.passed, None, "{case}: {said}");
                assert_eq!(verdict.unverifiable, None, "{case}: {said}");
                assert_eq!(verdict.base_red.len(), 1, "{case}: {said}");
                assert!(verdict.base_red[0].ends_with("test_env"), "{case}: {said}");
                let sentence = verdict.sentence();
                assert!(sentence.contains("already red at the start"), "{sentence}");
                assert!(!sentence.contains("tests pass"), "{sentence}");
                assert!(!verdict.offers_run_files(), "{case}: {said}");
            }
            "control: no red test at the base" => {
                assert_eq!(verdict.passed, Some(true), "{case}: {said}");
            }
            _ => {
                assert_eq!(verdict.passed, Some(false), "{case}: {said}");
                assert!(verdict.base_red.is_empty(), "{case}: {said}");
            }
        }
    }
}

fn report(passed: &[&str], ran: &[&str]) -> Report {
    Report {
        passed: passed.iter().map(|id| id.to_string()).collect(),
        ran: ran.iter().map(|id| id.to_string()).collect(),
        counts: None,
        ..Report::default()
    }
}

/// The pilot's decision 3, its rules by identifier: a test red at the base
/// and red still is `base_red`; green at the base and red after, or gone,
/// is red; red at the base and gone (deleted, renamed) is red; a failure
/// the base did not run is red.
#[test]
fn base_red_rules_by_identifier() {
    let python = super::clean::Ecosystem::Python;
    let base = report(&["t::a"], &["t::a", "t::b"]);
    let of = |now: Report| super::clean::base_red_for_tests(&python, &base, &now).unwrap();
    // Red at the base, red still: base_red, nothing missing.
    assert_eq!(
        of(report(&["t::a"], &["t::a", "t::b"])),
        (vec![], vec!["t::b".to_string()])
    );
    // Fixed by the run: neither.
    assert_eq!(
        of(report(&["t::a", "t::b"], &["t::a", "t::b"])),
        (vec![], vec![])
    );
    // A new failure of a test green at the base: red.
    let (missing, red) = of(report(&[], &["t::a", "t::b"]));
    assert!(missing.contains(&"t::a".to_string()), "{missing:?}");
    assert_eq!(red, vec!["t::b".to_string()]);
    // The red test deleted (or renamed) by the run: red.
    let (missing, red) = of(report(&["t::a"], &["t::a"]));
    assert!(
        missing.iter().any(|one| one.starts_with("t::b")),
        "{missing:?}"
    );
    assert!(red.is_empty());
    let (missing, _) = of(report(&["t::a", "t::c"], &["t::a", "t::c"]));
    assert!(
        missing.iter().any(|one| one.starts_with("t::b")),
        "{missing:?}"
    );
    // A failure the base did not run: red.
    let (missing, _) = of(report(&["t::a"], &["t::a", "t::b", "t::new"]));
    assert!(
        missing.iter().any(|one| one.starts_with("t::new")),
        "{missing:?}"
    );
    // Without identifiers at the base (counts alone): never base_red.
    let node = super::clean::Ecosystem::Node;
    let counts = Report {
        passed: vec![],
        ran: vec![],
        counts: Some((1, 1)),
        ..Report::default()
    };
    let now = Report {
        passed: vec![],
        ran: vec![],
        counts: Some((1, 1)),
        ..Report::default()
    };
    let (missing, red) = super::clean::base_red_for_tests(&node, &counts, &now).unwrap();
    assert!(!missing.is_empty() && red.is_empty());
}
