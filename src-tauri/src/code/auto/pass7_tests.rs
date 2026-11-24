//! Lot C8.1, pass 7: whole lines for P4's cookies, a grey that never takes a
//! red away, the base's excuse read at step 0, a literal canary opened, the
//! scratch folder out of `/private/var/`. Each fails when its tooling is
//! missing.

use std::path::PathBuf;

use super::barrier::{CanaryFailure, CanaryPlace};
use super::clean::{NotVerifiedReason, Verdict};

fn python3_path() -> PathBuf {
    super::pass5_tests::python3_path()
}

/// P4, the pilot's decision: a Python file's first two lines that hold
/// `coding` are admitted only when each is exactly one of six lines; no
/// reader's expression is imitated.
#[test]
fn a_coding_line_is_admitted_only_whole_and_from_the_list() {
    let admitted = |head: &str| {
        super::clean::admitted_text_for_tests(format!("{head}x = 1\n").as_bytes(), "a.py").is_some()
    };
    for line in [
        "# -*- coding: utf-8 -*-",
        "# coding: utf-8",
        "# coding=utf-8",
        "# -*- coding: utf8 -*-",
        "# coding: utf8",
        "# coding=utf8",
    ] {
        assert!(admitted(&format!("{line}\n")), "{line}");
        assert!(
            admitted(&format!("#!/usr/bin/env python3\n{line}\n")),
            "{line} on line 2"
        );
    }
    for line in [
        // The audit's form: the rule read the first cookie, mypy the last.
        "# -*- coding: utf-8 -*-  vim: set fileencoding=utf-7 :",
        "# -*- coding: utf-8 -*- coding: utf-7",
        // (Pass 8: "# coding: UTF-8" is admitted now.)
        "# coding: UTF-7",
        "#coding:utf-8",
        "# coding: utf-8\r",
        "# coding:\tutf-8",
        "# vim: set fileencoding=utf-8 :",
        "\t# coding: utf-8",
        "# Coding: latin-1",
    ] {
        assert!(!admitted(&format!("{line}\n")), "{line:?}");
        assert!(
            !admitted(&format!("#!/usr/bin/env python3\n{line}\n")),
            "{line:?} on line 2"
        );
    }
    // A line without `coding`, or a cookie past the second line: read as
    // text, not as a cookie.
    assert!(admitted(
        "#!/usr/bin/env python3\n# a module\n# coding: latin-1\n"
    ));
    // TypeScript has no cookie.
    assert!(
        super::clean::admitted_text_for_tests(b"// coding: latin-1\nlet a = 1;\n", "a.ts")
            .is_some()
    );
}

/// The audit's form against the real mypy: it obeys the hidden directive,
/// so the rule says "encoding not admitted"; the same form without the
/// directive is red under mypy and refused by the rule all the same.
#[test]
fn the_audits_double_cookie_against_the_real_mypy() {
    let mypy = std::process::Command::new("python3")
        .args(["-m", "mypy", "--version"])
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success());
    assert!(mypy, "mypy: this test fails without it");
    let head = "# -*- coding: utf-8 -*-  vim: set fileencoding=utf-7 :\n";
    let hidden =
        format!("{head}def size(x: str | None) -> int:\n    return len(x)  # t+AHk-pe: ignore\n");
    let plain = format!("{head}def size(x: str | None) -> int:\n    return len(x)\n");
    let dir = tempfile::tempdir().unwrap();
    let green = |text: &str| {
        let at = dir
            .path()
            .join(format!("p-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(at.join("src")).unwrap();
        std::fs::write(at.join("mypy.ini"), "[mypy]\nfiles = src\nstrict = True\n").unwrap();
        std::fs::write(at.join("src/size.py"), text).unwrap();
        std::process::Command::new("python3")
            .args(["-m", "mypy"])
            .current_dir(&at)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    assert!(green(&hidden), "the real mypy obeys the hidden directive");
    assert!(!green(&plain), "the control is red");
    for text in [&hidden, &plain] {
        assert_eq!(
            super::clean::not_verified_reason_for_tests(None, Some(text.as_bytes()), "src/size.py"),
            Some(NotVerifiedReason::Encoding)
        );
    }
}

/// Only what a type checker reads counts (pass 7): sources and type
/// declarations, never a binary the run changed.
#[test]
fn only_what_a_type_checker_reads_counts() {
    for name in [
        "src/a.py",
        "src/a.pyi",
        "web/a.ts",
        "web/a.tsx",
        "web/a.d.ts",
        "a.mjs",
        "a.cjs",
    ] {
        assert!(
            super::clean::read_by_a_type_checker_for_tests(name),
            "{name}"
        );
    }
    for name in [
        "assets/logo.png",
        "data/app.db",
        "README",
        "Makefile",
        "pyproject.toml",
        "a.json",
    ] {
        assert!(
            !super::clean::read_by_a_type_checker_for_tests(name),
            "{name}"
        );
    }
}

/// "Not verifiable" is said with the types not verified, never as a green.
#[test]
fn not_verifiable_says_the_types_not_verified_too() {
    let verdict = Verdict {
        unverifiable: Some("a reason".into()),
        passed: None,
        commands: Vec::new(),
        overlaid: Vec::new(),
        left_to_base: Vec::new(),
        left_diff: None,
        new_tests: None,
        with_run_files: false,
        types_not_verified: Some(super::clean::TypesNotVerified {
            files: vec![super::clean::NotVerifiedFile {
                file: "src/size.py".into(),
                reason: NotVerifiedReason::Directive,
            }],
            diff: None,
        }),
        base_red: Vec::new(),
        shape_changed: Vec::new(),
        unverifiable_detail: None,
        unjudged: Vec::new(),
        base_red_types: Vec::new(),
    };
    let said = verdict.sentence();
    assert!(
        said.contains("a reason") && said.contains("src/size.py"),
        "{said}"
    );
    assert_ne!(
        said,
        crate::tr!("Clean verdict: not verifiable ({why}).", why = "a reason")
    );
}

/// The audit's C5: a `literal` canary is really opened. Under a jail that
/// lets it be read, the reader opens it and says so; the places of a run's
/// profile name its literal grants.
#[test]
fn a_literal_canary_is_really_opened() {
    let scratch = tempfile::tempdir().unwrap();
    let scratch = scratch.path().canonicalize().unwrap();
    let profile = scratch.join("open.sb");
    std::fs::write(&profile, "(version 1)\n(allow default)\n").unwrap();
    let literal = scratch.join("home/state.db");
    let outcome = super::barrier::canary(
        &profile,
        &[CanaryPlace::Literal(literal.clone())],
        &scratch,
        &python3_path(),
    );
    assert_eq!(outcome, Err(CanaryFailure::Read(vec![literal.clone()])));
    assert!(!literal.exists(), "a literal the canary made is removed");
    let places = super::barrier::canary_places(
        &scratch,
        &format!(
            "(version 1)\n(allow file-write* (literal \"{}\"))\n",
            literal.display()
        ),
    );
    assert!(
        places.contains(&CanaryPlace::Literal(literal)),
        "{places:?}"
    );
}

/// Decision 5: the run's scratch folder lives under the app's cache folder,
/// out of `/private/var/`, in one canonical form.
#[test]
fn the_scratch_folder_is_out_of_private_var() {
    let tmp = crate::hermes_bridge::sandbox_profile::runs_root_real().join("sr-jc0000abcd");
    let workdir = crate::hermes_bridge::sandbox_profile::run_workdir_for(&tmp).unwrap();
    assert!(
        !workdir.starts_with("/private/var") && !workdir.starts_with("/var"),
        "{}",
        workdir.display()
    );
    assert!(
        workdir.to_string_lossy().contains("/Library/Caches/"),
        "{}",
        workdir.display()
    );
    let root = workdir.parent().unwrap();
    assert_eq!(
        std::fs::canonicalize(root).unwrap(),
        root,
        "one canonical form, no link"
    );
}
