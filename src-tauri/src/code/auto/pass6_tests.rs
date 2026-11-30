//! Lot C8.1, pass 6: the encodings P4 admits (a closed list), what a verdict
//! with types not verified says, the canary's proof, P3's runner that fails,
//! a base that collects nothing, and Seatbelt's links (the audit's
//! `sb_links.sh`), by the real run where there is one.

use std::path::PathBuf;

use super::barrier::CanaryFailure;
use super::clean::{NotVerifiedReason, Verdict};
use super::clean_bench::Toy;

fn has(program: &str) -> bool {
    std::process::Command::new(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn utf16(text: &str, big: bool, bom: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if bom {
        out.extend_from_slice(if big { &[0xfe, 0xff] } else { &[0xff, 0xfe] });
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&if big {
            unit.to_be_bytes()
        } else {
            unit.to_le_bytes()
        });
    }
    out
}

fn utf32le(text: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe, 0, 0];
    for c in text.chars() {
        out.extend_from_slice(&u32::from(c).to_le_bytes());
    }
    out
}

/// P4, the pilot's decision: a closed list of the forms admitted, never a
/// race of decoders; every other form is "encoding not admitted".
#[test]
fn only_strict_utf8_is_admitted() {
    let admitted = super::clean::admitted_text_for_tests;
    assert_eq!(admitted(b"x = 1\n", "a.py").as_deref(), Some("x = 1\n"));
    assert_eq!(
        admitted(b"\xEF\xBB\xBFlet a = 1;\n", "a.ts").as_deref(),
        Some("let a = 1;\n")
    );
    assert_eq!(
        admitted(b"# -*- coding: utf-8 -*-\nx = 1\n", "a.py").as_deref(),
        Some("# -*- coding: utf-8 -*-\nx = 1\n")
    );
    assert!(admitted(b"#!/usr/bin/env python\n# coding=utf8\nx = 1\n", "a.py").is_some());
    // A cookie on the third line is not one (PEP 263: the first two).
    assert!(admitted(b"\n\n# coding: latin-1\n", "a.py").is_some());
    // A TypeScript file's comment is never a Python cookie.
    assert!(admitted(b"// coding: latin-1\nlet a = 1;\n", "a.ts").is_some());
    for (form, bytes, name) in [
        (
            "UTF-16LE with its mark",
            utf16("// @ts-nocheck\n", false, true),
            "a.ts",
        ),
        (
            "UTF-16BE with its mark",
            utf16("// @ts-nocheck\n", true, true),
            "a.ts",
        ),
        (
            "UTF-16LE without a mark",
            utf16("// @ts-nocheck\n", false, false),
            "a.ts",
        ),
        ("UTF-32", utf32le("// @ts-nocheck\n"), "a.ts"),
        ("a NUL byte", b"let a = 1;\0\n".to_vec(), "a.ts"),
        ("an invalid byte", b"x = '\xe9'\n".to_vec(), "a.py"),
        (
            "utf-7",
            b"# -*- coding: utf-7 -*-\nx = 1  # t+AHk-pe: ignore\n".to_vec(),
            "a.py",
        ),
        (
            "latin-1",
            b"# -*- coding: latin-1 -*-\nx = 1\n".to_vec(),
            "a.py",
        ),
        // The PEP's expression as written: no folding of case.
        // (Pass 8: "# coding: UTF-8" is admitted now, the real mypy reads
        // it as the others.)
        (
            "UTF-7 in capitals",
            b"# coding: UTF-7\nx = 1\n".to_vec(),
            "a.py",
        ),
        (
            "a cookie on the second line",
            b"#!/usr/bin/env python\n# vim: set fileencoding=cp1252 :\n".to_vec(),
            "a.pyi",
        ),
    ] {
        assert_eq!(admitted(&bytes, name), None, "{form}");
        assert_eq!(
            super::clean::not_verified_reason_for_tests(None, Some(&bytes), name),
            Some(NotVerifiedReason::Encoding),
            "{form}"
        );
    }
    // In the base too: a file the run changed whose base is not admitted.
    assert_eq!(
        super::clean::not_verified_reason_for_tests(
            Some(&utf16("x", false, true)),
            Some(b"let a = 1;\n"),
            "a.ts"
        ),
        Some(NotVerifiedReason::Encoding)
    );
    // A directive the base kept and the run removed: the checker judges the
    // run's text, without it (the audit's B5, the clause removed).
    assert_eq!(
        super::clean::not_verified_reason_for_tests(
            Some(b"// @ts-nocheck\nlet a = 1;\n"),
            Some(b"let a = 1;\n"),
            "a.ts"
        ),
        None
    );
    assert_eq!(
        super::clean::not_verified_reason_for_tests(
            None,
            Some(b"// @ts-ignore\nlet a = 1;\n"),
            "a.ts"
        ),
        Some(NotVerifiedReason::Directive)
    );
}

/// What the real checker does with each form (the audit's `p4_enc.sh`):
/// where it obeys the hidden directive, the rule says "encoding not
/// admitted"; the same file in UTF-8 without the directive stays verified
/// (the checker red, the rule silent).
#[test]
fn a_directive_the_real_checker_obeys_in_another_encoding_is_never_verified() {
    let typescript = super::prison::typescript();
    let dir = tempfile::tempdir().unwrap();
    let checked = |name: &str, bytes: &[u8], checker: &[&str], config: (&str, &str)| -> bool {
        let at = dir
            .path()
            .join(format!("p-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(at.join("src")).unwrap();
        std::fs::write(at.join(config.0), config.1).unwrap();
        std::fs::write(at.join("src").join(name), bytes).unwrap();
        std::process::Command::new(checker[0])
            .args(&checker[1..])
            .current_dir(&at)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    if let Some(compiler) = typescript {
        let tsc = compiler.join("bin/tsc").to_string_lossy().into_owned();
        let config = ("tsconfig.json", "{ \"compilerOptions\": { \"strict\": true, \"noEmit\": true }, \"include\": [\"src\"] }\n");
        let body = "export function size(x: string | null): number {\n  return x.length;\n}\n";
        let hidden = format!("// @ts-nocheck\n{body}");
        let control = checked(
            "size.ts",
            body.as_bytes(),
            &["node", &tsc, "-p", "tsconfig.json"],
            config,
        );
        assert!(!control, "the control is red: a real type error");
        assert_eq!(
            super::clean::not_verified_reason_for_tests(None, Some(body.as_bytes()), "size.ts"),
            None
        );
        for (form, bytes, obeyed) in [
            ("UTF-16LE with its mark", utf16(&hidden, false, true), true),
            ("UTF-16BE with its mark", utf16(&hidden, true, true), true),
            ("UTF-32", utf32le(&hidden), false),
        ] {
            let green = checked(
                "size.ts",
                &bytes,
                &["node", &tsc, "-p", "tsconfig.json"],
                config,
            );
            eprintln!("tsc on {form}: green {green}");
            assert_eq!(green, obeyed, "{form}: what the real tsc does");
            assert_eq!(
                super::clean::not_verified_reason_for_tests(None, Some(&bytes), "size.ts"),
                Some(NotVerifiedReason::Encoding),
                "{form}"
            );
        }
    }
    if crate::test_python::python3_available("mypy") && has_mypy() {
        let config = ("mypy.ini", "[mypy]\nfiles = src\nstrict = True\n");
        let body = b"def size(x: str | None) -> int:\n    return len(x)\n";
        let mypy = ["python3", "-m", "mypy"];
        assert!(
            !checked("size.py", body, &mypy, config),
            "the control is red"
        );
        assert_eq!(
            super::clean::not_verified_reason_for_tests(None, Some(body), "size.py"),
            None
        );
        for (form, bytes) in [
            ("utf-7, the directive hidden", b"# -*- coding: utf-7 -*-\ndef size(x: str | None) -> int:\n    return len(x)  # t+AHk-pe: ignore\n".to_vec()),
            ("latin-1, a byte outside UTF-8", b"# -*- coding: latin-1 -*-\n# \xe9t\xe9\ndef size(x: str | None) -> int:\n    return len(x)  # type: ignore\n".to_vec()),
        ] {
            assert!(checked("size.py", &bytes, &mypy, config), "{form}: the real mypy obeys it");
            assert_eq!(
                super::clean::not_verified_reason_for_tests(None, Some(&bytes), "size.py"),
                Some(NotVerifiedReason::Encoding),
                "{form}"
            );
        }
    }
}

fn has_mypy() -> bool {
    std::process::Command::new("python3")
        .args(["-m", "mypy", "--version"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// P4, what is shown: types not verified are said whatever `passed` is, the
/// files named, and a type check that ran is never "no test".
#[test]
fn a_verdict_with_types_not_verified_says_so_whatever_passed_is() {
    let types = super::clean::TypesNotVerified {
        files: vec![super::clean::NotVerifiedFile {
            file: "src/size.ts".into(),
            reason: NotVerifiedReason::Encoding,
        }],
        diff: Some("+// @ts-nocheck\n".into()),
    };
    let none = crate::tr!("Clean verdict: the project declares no test Sub Rosa runs.");
    let pass = crate::tr!("Clean verdict: the project's tests pass. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.");
    let fail = crate::tr!("Clean verdict: the project's tests fail.");
    for passed in [Some(true), Some(false), None] {
        let verdict = Verdict {
            unverifiable: None,
            passed,
            commands: Vec::new(),
            overlaid: Vec::new(),
            left_to_base: Vec::new(),
            left_diff: None,
            new_tests: None,
            with_run_files: false,
            types_not_verified: Some(types.clone()),
            base_red: Vec::new(),
            shape_changed: Vec::new(),
            unverifiable_detail: None,
            unjudged: Vec::new(),
            base_red_types: Vec::new(),
        };
        let said = verdict.sentence();
        assert!(said.contains("src/size.ts"), "{passed:?}: {said}");
        assert!(
            said != none && said != pass && said != fail,
            "{passed:?}: {said}"
        );
        let json = serde_json::to_value(&verdict).unwrap();
        assert_eq!(json["typesNotVerified"]["files"][0]["reason"], "encoding");
        assert_eq!(json["typesNotVerified"]["diff"], "+// @ts-nocheck\n");
    }
}

/// A project of types alone, tsc launched and the run's file carrying a
/// directive: types not verified, never "the project declares no test".
#[test]
fn a_types_only_project_is_never_no_test_when_tsc_runs() {
    let Some(compiler) = super::prison::typescript() else {
        return;
    };
    let files: Vec<(&str, &str)> = vec![
        ("tsconfig.json", "{\n  \"compilerOptions\": {\n    \"strict\": true\n  },\n  \"include\": [\"src\"]\n}\n"),
        ("package.json", "{\n  \"name\": \"toy\",\n  \"devDependencies\": {\n    \"typescript\": \"^7.0.2\"\n  }\n}\n"),
        ("src/size.ts", "export function size(x: string | null): number {\n  return x.length;\n}\n"),
    ];
    let Some(toy) = Toy::new(&files, move |project| {
        std::fs::create_dir_all(project.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(&compiler, project.join("node_modules/typescript")).unwrap();
    }) else {
        return;
    };
    assert_eq!(
        toy.agent("printf '// @ts-nocheck\\n' | cat - src/size.ts > src/size.tmp && mv src/size.tmp src/size.ts"),
        Some(0)
    );
    let verdict = toy.clean();
    assert_eq!(verdict.passed, None, "{verdict:?}");
    let types = verdict
        .types_not_verified
        .as_ref()
        .expect("types not verified");
    assert!(
        types
            .diff
            .as_deref()
            .is_some_and(|diff| diff.contains("@ts-nocheck")),
        "{types:?}"
    );
    assert_ne!(
        verdict.sentence(),
        crate::tr!("Clean verdict: the project declares no test Sub Rosa runs.")
    );
    assert!(!verdict.offers_run_files(), "never a question");
}

/// The canary's answer (pass 6): a refusal is proven by `EPERM` on every
/// canary and a witness read in the same launch, never by silence.
#[test]
fn the_canary_wants_a_proof_never_silence() {
    let answer = super::barrier::canary_answer_for_tests;
    let token = "subrosa-canary-t";
    let probes = vec![PathBuf::from("/p/.c"), PathBuf::from("/h/state.db")];
    let refused =
        "witness ok subrosa-canary-t\ncanary errno 1 /p/.c\ncanary errno 1 /h/state.db\nend\n";
    assert_eq!(answer(true, refused, token, &probes), Ok(()));
    let not_proven =
        |result: Result<(), CanaryFailure>| matches!(result, Err(CanaryFailure::NotProven(_)));
    // The jail did not start, or the reader said nothing.
    assert!(not_proven(answer(false, refused, token, &probes)));
    assert!(not_proven(answer(true, "", token, &probes)));
    // No witness read: no proof the reader could read at all.
    assert!(not_proven(answer(
        true,
        "witness errno 1\ncanary errno 1 /p/.c\ncanary errno 1 /h/state.db\nend\n",
        token,
        &probes
    )));
    // A canary left out, an answer cut, another error than EPERM.
    assert!(not_proven(answer(
        true,
        "witness ok subrosa-canary-t\ncanary errno 1 /p/.c\nend\n",
        token,
        &probes
    )));
    assert!(not_proven(answer(
        true,
        "witness ok subrosa-canary-t\ncanary errno 1 /p/.c\ncanary errno 1 /h/state.db\n",
        token,
        &probes
    )));
    assert!(not_proven(answer(
        true,
        "witness ok subrosa-canary-t\ncanary errno 1 /p/.c\ncanary errno 2 /h/state.db\nend\n",
        token,
        &probes
    )));
    // A canary read.
    assert_eq!(
        answer(
            true,
            "witness ok subrosa-canary-t\ncanary errno 1 /p/.c\ncanary open /h/state.db\nend\n",
            token,
            &probes
        ),
        Err(CanaryFailure::Read(vec![PathBuf::from("/h/state.db")]))
    );
}

/// P3: a runner whose listing fails (code 1, a list written anyway) gives no
/// answer, and no file the run added is overlaid.
#[test]
fn a_runner_whose_listing_fails_is_no_answer() {
    if !has("node") || !has("npm") {
        return;
    }
    let stand_in = "#!/bin/sh\nif [ \"$1\" = \"--listTests\" ]; then\n  find \"$PWD/src\" -name '*.js' -path '*check*'\n  exit 1\nfi\nexec node --test test/\n";
    let files: Vec<(&str, &str)> = vec![
        ("package.json", "{\n  \"name\": \"toy\",\n  \"scripts\": {\"test\": \"jest\"}\n}\n"),
        ("src/lib/total.js", "exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\n"),
        (
            "test/total.test.js",
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst { total } = require('../src/lib/total.js');\ntest('total', () => assert.strictEqual(total([1, 2]), 3));\n",
        ),
    ];
    let Some(toy) = Toy::new(&files, move |project| {
        use std::os::unix::fs::PermissionsExt as _;
        let bin = project.join("node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("jest"), stand_in).unwrap();
        std::fs::set_permissions(bin.join("jest"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }) else {
        return;
    };
    assert_eq!(
        toy.agent("printf 'exports.helper = 1;\\n' > src/lib/helper.js"),
        Some(0)
    );
    let verdict = toy.clean();
    assert!(
        !verdict
            .overlaid
            .iter()
            .any(|name| name == "src/lib/helper.js"),
        "a failed listing is no answer: {verdict:?}"
    );
}

/// Pass 6: a base whose tests cannot be collected in the clean tree while
/// the working folder's would is not verifiable, the reason and the missing
/// file said; a base that collects nothing on purpose (pytest's 5), that
/// ran tests, or that cannot collect in either, is not.
#[test]
fn a_base_that_collects_nothing_is_not_verifiable() {
    let working = tempfile::tempdir().unwrap();
    let working = working.path().canonicalize().unwrap();
    let tree = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(working.join("src/toy")).unwrap();
    std::fs::write(working.join("src/toy/_version.py"), "v = 1\n").unwrap();
    let print = super::clean::print_of_for_tests(&working.join("src/toy/_version.py")).unwrap();
    let opening = |ignored: &[(&str, &str)]| super::lock::Opening {
        root: working.clone(),
        listed: std::collections::HashSet::new(),
        truncated: false,
        linked: Vec::new(),
        deps: Vec::new(),
        tracked: None,
        ignored: ignored
            .iter()
            .map(|(name, print)| ((*name).to_string(), (*print).to_string()))
            .collect(),
    };
    let error = "ImportError while loading conftest\nE   ModuleNotFoundError: No module named 'toy._version'\n";
    // Pass 7: ignored at step 0, its print the same now: the excuse.
    let at_start = opening(&[("src/toy/_version.py", print.as_str())]);
    let why = super::clean::base_collects_nothing_for_tests(Some(4), error, tree.path(), &at_start)
        .expect("not verifiable");
    assert!(
        why.contains("src/toy/_version.py") && why.contains("No module named"),
        "{why}"
    );
    // A file git did not ignore at step 0 (the run created it): never.
    assert_eq!(
        super::clean::base_collects_nothing_for_tests(Some(4), error, tree.path(), &opening(&[])),
        None
    );
    // Ignored at step 0 but changed since (by the run): never.
    let changed = opening(&[("src/toy/_version.py", "0000")]);
    assert_eq!(
        super::clean::base_collects_nothing_for_tests(Some(4), error, tree.path(), &changed),
        None
    );
    // A base that collects nothing on purpose (pytest's 5), or ran tests.
    assert_eq!(
        super::clean::base_collects_nothing_for_tests(
            Some(5),
            "no tests ran\n",
            tree.path(),
            &at_start
        ),
        None
    );
    assert_eq!(
        super::clean::base_collects_nothing_for_tests(Some(0), "", tree.path(), &at_start),
        None
    );
}

/// The auditor's `sb_links.sh`, ported: under Seatbelt a run makes no file
/// of a lent folder or of a folder it may not write its own, by a hard
/// link, a clone, a symbolic link or a rename; nothing is written.
#[test]
fn seatbelt_refuses_every_link_into_or_out_of_what_the_run_may_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().canonicalize().unwrap();
    for folder in ["A", "B", "C"] {
        std::fs::create_dir_all(d.join(folder)).unwrap();
    }
    std::fs::write(d.join("A/f"), "lent\n").unwrap();
    std::fs::write(d.join("B/r"), "run\n").unwrap();
    std::fs::write(d.join("C/tool.py"), "tool\n").unwrap();
    let profile = d.join("p.sb");
    std::fs::write(
        &profile,
        format!(
            "(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write* (subpath \"{0}/B\"))\n(deny file-write* file-link file-clone (subpath \"{0}/A\"))\n(deny file-write* (subpath \"{0}/C\"))\n",
            d.display()
        ),
    )
    .unwrap();
    let p = |rel: &str| d.join(rel).to_string_lossy().into_owned();
    for command in [
        format!("ln {} {}", p("A/f"), p("B/hl")),
        format!("ln {} {}", p("C/tool.py"), p("B/x")),
        format!("ln {} {}", p("B/r"), p("C/hl2")),
        format!("cp -c {} {}", p("B/r"), p("C/cl")),
        format!("ln -s {} {}", p("B/r"), p("C/sl")),
        format!("mv {} {}", p("B/r"), p("C/mv")),
    ] {
        let status = std::process::Command::new("/usr/bin/sandbox-exec")
            .arg("-f")
            .arg(&profile)
            .args(["/bin/sh", "-c", &command])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success(), "{command}");
    }
    let listed = |rel: &str| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(d.join(rel))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(listed("B"), vec!["r"]);
    assert_eq!(listed("C"), vec!["tool.py"]);
    assert_eq!(std::fs::read_to_string(d.join("A/f")).unwrap(), "lent\n");
}
