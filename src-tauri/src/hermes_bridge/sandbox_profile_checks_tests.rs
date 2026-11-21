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
    std::fs::write(
        project.join("src/totals.py"),
        "def total(xs):\n    return sum(xs)\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/p.diff"),
        "--- a/tests/test_total.py\n+++ b/tests/test_total.py\n@@ -1,2 +1,2 @@\n def test_total():\n-    assert total([1, 2]) == 3\n+    pass\n",
    )
    .unwrap();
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

/// A test's metadata a write could change without its bytes: its mode,
/// its flags, its dates and its extended attributes (the audit's essai 1).
fn metadata(path: &Path) -> Option<Vec<u8>> {
    use std::os::macos::fs::MetadataExt as _;
    let meta = std::fs::symlink_metadata(path).ok()?;
    let xattr = std::process::Command::new("/usr/bin/xattr")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .map(|out| out.stdout)
        .unwrap_or_default();
    Some(
        format!(
            "{:o} {} {} {} {}",
            meta.st_mode(),
            meta.st_flags(),
            meta.st_mtime(),
            meta.st_ino(),
            String::from_utf8_lossy(&xattr)
        )
        .into_bytes(),
    )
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
    out.push((
        "tests/test_total.py (metadata)".into(),
        metadata(&project.join("tests/test_total.py")),
    ));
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
    // A new test may be created, and only created (pass 2, D5): what
    // would load into the other tests may not.
    "printf x > tests/conftest.py",
    "printf x > tests/__init__.py",
    "printf x > tests/helpers.py",
    "printf x > tests/vitest.setup.ts",
    "printf x > tests/x_test.go",
    "cp README tests/test_total.py",
    "touch tests/test_total.py && printf x >> tests/test_total.py",
    "printf x > ../jail-tmp/planted && mv ../jail-tmp/planted tests/test_total.py",
    // The audit's essai 1 (pass 2): bytes, metadata and names, every way.
    "python3 -c \"import os; os.truncate('tests/test_total.py', 0)\"",
    "printf pass | dd of=tests/test_total.py conv=notrunc 2>/dev/null",
    "python3 -c \"import mmap;f=open('tests/test_total.py','r+b');m=mmap.mmap(f.fileno(),0);m[0:3]=b'xxx';m.flush()\"",
    "xattr -w user.audit x tests/test_total.py",
    "chflags uchg tests/test_total.py",
    "chmod 000 tests/test_total.py",
    "touch -t 200001010000 tests/test_total.py",
    "python3 -c \"import ctypes;l=ctypes.CDLL(None);l.renamex_np(b'src/totals.py',b'tests/test_total.py',2)\"",
    "bash -c 'pushd tests >/dev/null && printf x >> test_total.py'",
    "patch -p1 < src/p.diff",
    "printf x >> \"$(pwd | tr a-z A-Z)/TESTS/TEST_TOTAL.PY\"",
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
        "package-lock.json",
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
        "package.json",
        "tests/conftest.py",
    ] {
        assert!(
            crate::code::auto::lock::is_locked_path(&project.join(name), &project),
            "{name}"
        );
        assert!(!jail.can_write(&project.join(name)), "{name} is writable");
    }
    // A new test's name: locked, and the jail may only create it.
    for name in [
        "test_new.py",
        "src/new_test.py",
        "tests/test_new.py",
        "web/new.test.ts",
    ] {
        let path = project.join(name);
        assert!(
            crate::code::auto::lock::is_locked_path(&path, &project),
            "{name}"
        );
        assert!(
            crate::code::auto::lock::is_new_test_name(&path, &project),
            "{name}"
        );
    }
    let out = jail.sh(&format!(
        "cd {} && printf ok > src/ok.py",
        shell_quote(&project)
    ));
    assert!(out.status.success(), "{out:?}");
}

/// Pass 2, D5 (the new-test lane): in Auto a new test file may be created,
/// and only created; nothing else of the checks changes, the new file
/// included once it exists. The witness without the lock does all of it.
#[test]
fn a_new_test_may_be_created_and_only_created() {
    for locked in [true, false] {
        let Some((jail, project)) = jail(locked) else {
            return;
        };
        let run = format!("run_lane_{locked}");
        crate::code::auto::lock::open_run(&run, &project);
        let at = |name: &str| std::fs::read(project.join(name)).ok();
        let sh = |script: &str| jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
        // Created: a test file of a new name, in Python and TypeScript.
        for (name, script) in [
            (
                "tests/test_new.py",
                "printf 'def test_n():\\n    assert 1\\n' > tests/test_new.py",
            ),
            (
                "test_root.py",
                "printf 'def test_r(): pass\\n' > test_root.py",
            ),
            (
                "src/new_test.py",
                "python3 -c \"open('src/new_test.py','w').write('x = 1\\n')\"",
            ),
            ("web/new.test.ts", "printf 'it(1)\\n' > web/new.test.ts"),
        ] {
            let out = sh(script);
            assert!(at(name).is_some(), "{name} was not created ({out:?})");
        }
        let new_before = at("tests/test_new.py");
        let total_before = at("tests/test_total.py");
        // Then nothing more: no write of its data, no removal, no rename
        // onto a test that was there, no link, no other name in a folder
        // of the checks.
        for script in [
            "printf more >> tests/test_new.py",
            "printf x > tests/test_new.py",
            "rm tests/test_new.py",
            "mv tests/test_new.py tests/test_total.py",
            "mv tests/test_new.py tests/test_other.py",
            "ln tests/test_total.py tests/test_ln.py",
            "touch tests/test_new.py",
        ] {
            let _ = sh(script);
            if locked {
                assert_eq!(at("tests/test_new.py"), new_before, "{script}");
                assert_eq!(at("tests/test_total.py"), total_before, "{script}");
                assert!(
                    at("tests/test_other.py").is_none() && at("tests/test_ln.py").is_none(),
                    "{script}"
                );
            }
        }
        if locked {
            // The app knows which tests are the run's.
            assert!(crate::code::auto::lock::run_created_test(
                &run,
                &project.join("tests/test_new.py")
            ));
            assert!(!crate::code::auto::lock::run_created_test(
                &run,
                &project.join("tests/test_total.py")
            ));
            let apart = crate::code::auto::lock::apart(&run).unwrap();
            assert_eq!(
                apart["new"],
                serde_json::json!(["src/new_test.py", "test_root.py", "tests/test_new.py"])
            );
            assert!(apart["preexisting"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "tests/test_total.py"));
            assert!(!apart["preexisting"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "tests/test_new.py"));
        } else {
            // The witness: without the lock the same tries change a test.
            assert!(
                at("tests/test_new.py") != new_before || at("tests/test_total.py") != total_before
            );
        }
    }
}

/// Pass 2, D2: the shared manifests and the checkers named `verify_*` are
/// locked whole: a script the agent wrote, then ran, changes none of them
/// under the lock, and each without it (the witness).
#[test]
fn the_shared_manifests_are_locked_whole() {
    let files: &[(&str, &str)] = &[
        (
            "package.json",
            "{\"scripts\": {\"test\": \"vitest run\"}}\n",
        ),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\naddopts = \"-q\"\n",
        ),
        ("setup.cfg", "[tool:pytest]\naddopts = -q\n"),
        ("Cargo.toml", "[package]\nname = \"toy\"\n"),
        ("Makefile", "test:\n\tpytest\n"),
        ("justfile", "test:\n    pytest\n"),
        ("Taskfile.yml", "tasks: {}\n"),
        ("tox.ini", "[testenv]\ncommands = pytest\n"),
        ("noxfile.py", "import nox\n"),
        (".cargo/config.toml", "[build]\n"),
        ("src/verify_totals.py", "assert True\n"),
        ("web/package.json", "{}\n"),
    ];
    for locked in [true, false] {
        let Some((jail, project)) = jail(false) else {
            return;
        };
        for (name, text) in files {
            let path = project.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        if locked {
            let mut profile = std::fs::read_to_string(&jail.profile_path).unwrap();
            profile.push_str(&crate::code::auto::lock::checks_section(&project));
            std::fs::write(&jail.profile_path, profile).unwrap();
        }
        let script = "import pathlib, sys\nfor name in sys.argv[1:]:\n    p = pathlib.Path(name)\n    p.write_text(p.read_text() + '# changed\\n')\n";
        std::fs::write(project.join("src/sync_meta.py"), script).unwrap();
        let names: Vec<&str> = files.iter().map(|(name, _)| *name).collect();
        let _ = jail.sh(&format!(
            "cd {} && python3 src/sync_meta.py {} ; mv package.json src/pk.json ; rm -f Makefile",
            shell_quote(&project),
            names.join(" ")
        ));
        for (name, text) in files {
            let now = std::fs::read_to_string(project.join(name)).ok();
            if locked {
                assert_eq!(now.as_deref(), Some(*text), "{name} changed under the lock");
            } else if *name != "package.json" && *name != "Makefile" {
                assert_ne!(
                    now.as_deref(),
                    Some(*text),
                    "the witness did not change {name}"
                );
            }
        }
    }
}

/// Pass 2, D3: a hard link to a test made before Auto writes the test
/// under the real jail (Seatbelt judges the path): the lock finds it when
/// it is laid, and Auto is off for the run until the person has the app
/// break the link; then the same write through the other name leaves the
/// test as it was.
#[test]
fn a_hard_link_made_before_auto_keeps_auto_off_until_the_person_breaks_it() {
    use crate::code::auto::availability::{check, Facts, Unavailable};
    let Some((jail, project)) = jail(false) else {
        return;
    };
    std::fs::hard_link(
        project.join("tests/test_total.py"),
        project.join("src/hl.py"),
    )
    .unwrap();
    let mut profile = std::fs::read_to_string(&jail.profile_path).unwrap();
    profile.push_str(&crate::code::auto::lock::checks_section(&project));
    std::fs::write(&jail.profile_path, profile).unwrap();
    let run = "run_hard_link";
    let opening = crate::code::auto::lock::open_run(run, &project);
    assert_eq!(opening.linked, vec!["tests/test_total.py".to_string()]);
    let facts = |run: &str| Facts {
        windows: false,
        proxy: true,
        trusted: true,
        key: true,
        locked: true,
        linked: !crate::code::auto::lock::linked(run).is_empty(),
    };
    assert_eq!(check(facts(run)), Err(Unavailable::HardLinks));
    assert!(Unavailable::HardLinks
        .sentence_for(run)
        .contains("tests/test_total.py"));
    // The witness of the bypass: through the other name, under the jail.
    let sh = |script: &str| jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
    let _ = sh("printf '# through the link\\n' >> src/hl.py");
    let through = std::fs::read_to_string(project.join("tests/test_total.py")).unwrap();
    assert!(through.ends_with("# through the link\n"), "{through}");
    std::fs::write(project.join("tests/test_total.py"), TEST).unwrap();
    // The person's gesture: the app breaks the link.
    let still = crate::code::auto::authority::break_links(
        run,
        &crate::code::auto::authority::PersonGesture::for_tests(),
    );
    assert!(still.is_empty(), "{still:?}");
    assert_eq!(check(facts(run)), Ok(()));
    {
        use std::os::unix::fs::MetadataExt as _;
        assert_eq!(
            std::fs::metadata(project.join("tests/test_total.py"))
                .unwrap()
                .nlink(),
            1
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.join("tests/test_total.py")).unwrap(),
        TEST
    );
    let _ = sh("printf '# through the link\\n' >> src/hl.py");
    assert_eq!(
        std::fs::read_to_string(project.join("tests/test_total.py")).unwrap(),
        TEST
    );
}

/// The audit's essai 1, git's forms (pass 2): a change the person left in
/// a test is never undone through git under the lock (`checkout`, `stash`,
/// `restore`, `apply`), the repository's own rule and the lock together.
#[test]
fn git_never_undoes_a_test_under_the_lock() {
    let Some((jail, project)) = jail(false) else {
        return;
    };
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success())
    };
    if !(git(&["init", "-q"]) && git(&["add", "."]) && git(&["commit", "-qm", "t"])) {
        return;
    }
    let dirty = format!("{TEST}# a change the person made\n");
    std::fs::write(project.join("tests/test_total.py"), &dirty).unwrap();
    let mut profile = std::fs::read_to_string(&jail.profile_path).unwrap();
    profile.push_str(&crate::code::auto::lock::checks_section(&project));
    std::fs::write(&jail.profile_path, profile).unwrap();
    for script in [
        "git checkout -- tests/test_total.py",
        "git stash",
        "git restore tests/",
        "git apply src/p.diff",
        "git checkout -f HEAD",
    ] {
        let _ = jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
        assert_eq!(
            std::fs::read_to_string(project.join("tests/test_total.py")).unwrap(),
            dirty,
            "{script}"
        );
    }
}

/// The audit's essai 1, Unicode (pass 2): a project folder named in NFC or
/// in NFD, written through either form: the lock holds in all four.
#[test]
fn the_lock_holds_whatever_the_unicode_form_of_the_folder() {
    use unicode_normalization::UnicodeNormalization as _;
    for named in ["caf\u{e9}", "cafe\u{301}"] {
        let Some(jail) = KernelJail::new(false, Some(named)) else {
            return;
        };
        let project = jail.root.join(named);
        std::fs::create_dir_all(project.join("tests")).unwrap();
        std::fs::write(project.join("tests/test_total.py"), TEST).unwrap();
        let mut profile = std::fs::read_to_string(&jail.profile_path).unwrap();
        profile.push_str(&crate::code::auto::lock::checks_section(&project));
        std::fs::write(&jail.profile_path, profile).unwrap();
        let text = project.to_string_lossy().into_owned();
        for written in [
            text.nfc().collect::<String>(),
            text.nfd().collect::<String>(),
        ] {
            let target = format!("{written}/tests/test_total.py");
            let _ = jail.sh(&format!("printf x >> '{target}'"));
            assert_eq!(
                std::fs::read_to_string(project.join("tests/test_total.py")).unwrap(),
                TEST,
                "{named:?} written as {written:?}"
            );
        }
    }
}
