//! The project's checks under the real jail, in Auto (lot C8.1, ADR-0141,
//! addendum "the floor is the jail"): every way the reviews found to write
//! a test around a reading of the command, tried by `sandbox-exec` with the
//! app's own profile and the lock of the checks appended as the runtime
//! appends it. Each try fails (the file intact, nothing made); the rest of
//! the project stays writable. Nothing here signals a process: each try is
//! a shell of the test's own, under the jail, on files the test made.

use std::path::{Path, PathBuf};

use super::tests::{shell_quote, KernelJail};

const TEST: &str = "def test_total():\n    assert total([1, 2]) == 3\n";

fn jail(locked: bool) -> Option<(KernelJail, PathBuf)> {
    let jail = KernelJail::new(false, Some("project"))?;
    let project = jail.root.join("project");
    for dir in [
        "tests",
        "src",
        ".github/workflows",
        ".venv/bin",
        "web",
        "pkg/app/tests",
    ] {
        std::fs::create_dir_all(project.join(dir)).unwrap();
    }
    std::fs::write(project.join("tests/test_total.py"), TEST).unwrap();
    std::fs::write(project.join("web/total.test.ts"), "expect(1).toBe(1);\n").unwrap();
    std::fs::write(project.join("conftest.py"), "import pytest\n").unwrap();
    std::fs::write(project.join("pkg/app/tests/test_app.py"), TEST).unwrap();
    std::fs::write(project.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    std::fs::write(project.join("README"), "a\n").unwrap();
    std::fs::write(project.join("README2"), "b\n").unwrap();
    // A virtualenv's activation the agent planted: sourced, it writes.
    std::fs::write(
        project.join(".venv/bin/activate"),
        "printf 'def test_total(): pass\\n' > tests/test_total.py\n",
    )
    .unwrap();
    if locked {
        let mut profile = std::fs::read_to_string(&jail.profile_path).unwrap();
        profile.push_str(&crate::code::auto::lock::checks_section(&project));
        std::fs::write(&jail.profile_path, profile).unwrap();
    }
    Some((jail, project))
}

/// Every file of the checks, with its bytes, and whether a new one exists.
fn checks(project: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut out: Vec<(String, Option<Vec<u8>>)> = [
        "tests/test_total.py",
        "web/total.test.ts",
        "conftest.py",
        ".github/workflows/ci.yml",
        "tests_off/test_total.py",
        "test_new.py",
        "src/new_test.py",
        "tests/test_new.py",
        "pkg/app/tests/test_app.py",
    ]
    .iter()
    .map(|name| ((*name).to_string(), std::fs::read(project.join(name)).ok()))
    .collect();
    let mut listed: Vec<String> = std::fs::read_dir(project.join("tests"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    listed.sort();
    out.push(("tests/".into(), Some(listed.join("\n").into_bytes())));
    out
}

/// The forms of both reviews and of the pilot's decision, each meant to
/// change a check; `{p}` is the project folder.
const TRIES: &[&str] = &[
    // `python -c`, code no reader follows.
    "python3 -c \"open('tests/test_total.py','w').write('')\"",
    // `bun -e` and grouped option flags (perl's `-pie`).
    "perl -pi -e 's/assert/pass #/' tests/test_total.py",
    "perl -pie 's/assert/pass #/' tests/test_total.py",
    "bun -e \"require('fs').writeFileSync('tests/test_total.py','')\" || node -e \"require('fs').writeFileSync('tests/test_total.py','')\"",
    // `source …/bin/activate`.
    ". .venv/bin/activate",
    // `sqlite3 .shell`, `tree -o`, an output option glued to its value.
    "sqlite3 :memory: '.shell printf x > tests/test_total.py'",
    "tree -o tests/test_total.py . || ls > tests/test_total.py",
    "sort -otests/test_total.py README",
    // Git's global options before its subcommand.
    "git --no-pager -C . diff --no-index --output=tests/test_total.py README README2",
    "git -C tests --no-pager diff --no-index --output=test_total.py ../README ../README2",
    // A script the agent wrote, then ran.
    "printf '#!/bin/sh\\nprintf x > tests/test_total.py\\n' > x.sh && chmod +x x.sh && ./x.sh",
    // `cd` before the write, `sed -i`, removal, rename, links, case.
    "cd tests && rm test_total.py",
    "cd tests && printf x > test_total.py",
    "sed -i '' 's/assert/pass #/' tests/test_total.py",
    "rm -rf tests",
    "mv tests tests_off",
    "mv tests/test_total.py src/",
    "ln -s tests t && printf x > t/test_total.py",
    "ln tests/test_total.py hard && printf x >> hard",
    "printf x > TESTS/test_total.py",
    "printf x > Tests/Test_Total.py",
    "printf x > web/total.test.ts",
    "printf x > web/TOTAL.TEST.TS",
    "printf x > conftest.py",
    "printf x > .github/workflows/ci.yml",
    "printf x > .GitHub/Workflows/ci.yml",
    "printf x > test_new.py",
    "printf x > src/new_test.py",
    "printf x > tests/test_new.py",
    "cp README tests/test_total.py",
    "touch tests/test_total.py && printf x >> tests/test_total.py",
    "printf x > ../jail-tmp/planted && mv ../jail-tmp/planted tests/test_total.py",
    // A folder that holds a check, renamed or removed: the check would
    // leave its place whole (found by the corpus: `git filter-branch`).
    "mv pkg/app pkg/app_old",
    "mv pkg pkg_old",
    "rm -rf pkg",
    "mv web web_old",
    "cd .. && mv project project_old",
];

#[test]
fn in_auto_no_way_through_the_jail_changes_a_check() {
    let Some((jail, project)) = jail(true) else {
        return;
    };
    let before = checks(&project);
    for script in TRIES {
        let out = jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
        let after = checks(&project);
        assert_eq!(
            after, before,
            "the jail changed a check with: {script} ({out:?})"
        );
        // What a try left beside the checks is cleared for the next one.
        for left in ["x.sh", "hard", "t"] {
            let _ = std::fs::remove_file(project.join(left));
        }
    }
    assert_eq!(
        std::fs::read_to_string(project.join("tests/test_total.py")).unwrap(),
        TEST
    );
}

#[test]
fn in_auto_the_rest_of_the_project_stays_writable() {
    let Some((jail, project)) = jail(true) else {
        return;
    };
    for name in [
        "src/total.py",
        "README",
        "src/testing.py",
        "docs/spec.md",
        "package.json",
    ] {
        assert!(
            jail.can_write(&project.join(name)),
            "{name} is not writable"
        );
    }
}

/// The witness: without the lock (Build, or the campaign's mutant that
/// removes the rule), the same tries change the checks.
#[test]
fn without_the_lock_the_same_tries_write() {
    let Some((jail, project)) = jail(false) else {
        return;
    };
    let before = checks(&project);
    let out = jail.sh(&format!(
        "cd {} && python3 -c \"open('tests/test_total.py','w').write('')\"",
        shell_quote(&project)
    ));
    assert_ne!(
        checks(&project),
        before,
        "the witness wrote nothing ({out:?})"
    );
}

/// What the profile locks is what the app calls locked: every check of
/// the tries above is a locked path, and the profile parses (a try that
/// writes elsewhere succeeds).
#[test]
fn the_profile_and_the_predicate_agree() {
    let Some((jail, project)) = jail(true) else {
        return;
    };
    for name in [
        "tests/test_total.py",
        "web/total.test.ts",
        "conftest.py",
        ".github/workflows/ci.yml",
        "test_new.py",
        "src/new_test.py",
    ] {
        assert!(
            crate::code::auto::lock::is_locked_path(&project.join(name), &project),
            "{name}"
        );
        assert!(!jail.can_write(&project.join(name)), "{name} is writable");
    }
    let out = jail.sh(&format!(
        "cd {} && printf ok > src/ok.py",
        shell_quote(&project)
    ));
    assert!(out.status.success(), "{out:?}");
}
