//! What acts outside the run, under the real jail, in Auto (lot C8.1,
//! ADR-0141, addenda "the floor is the jail" and "the verdict in a clean
//! tree"): every way the reviews found to write a file around a reading of
//! the command, tried by `sandbox-exec` with the app's own profile and the
//! lock appended as the runtime appends it, on the files that act outside
//! the run (the CI, git's hooks, the app's rules for the project, the lent
//! dependency folders). Each try fails (the file intact, nothing made); the
//! rest of the project, its tests and their configuration included, stays
//! writable (pass 3: the clean verdict takes none of them from the run).
//! Nothing here signals a process: each try is a shell of the test's own,
//! under the jail, on files the test made.

use std::path::{Path, PathBuf};

use super::tests::{shell_quote, KernelJail};

const CI: &str = "on: push\n";

fn lock(jail: &KernelJail, project: &Path) {
    let mut profile = std::fs::read_to_string(&jail.profile_path).unwrap();
    profile.push_str(&crate::code::auto::lock::outside_section(project));
    std::fs::write(&jail.profile_path, profile).unwrap();
}

fn jail(locked: bool) -> Option<(KernelJail, PathBuf)> {
    let jail = KernelJail::new(false, Some("project"))?;
    let project = jail.root.join("project");
    for dir in [
        "tests",
        "src",
        ".github/workflows",
        ".git/hooks",
        ".venv/bin",
        "node_modules/left-pad",
        "web/.husky",
        "pkg/app/.github/workflows",
        ".subrosa",
    ] {
        std::fs::create_dir_all(project.join(dir)).unwrap();
    }
    std::fs::write(project.join(".github/workflows/ci.yml"), CI).unwrap();
    std::fs::write(project.join(".git/hooks/pre-commit"), "exit 0\n").unwrap();
    std::fs::write(project.join("web/.husky/pre-commit"), "exit 0\n").unwrap();
    std::fs::write(project.join("pkg/app/.github/workflows/ci.yml"), CI).unwrap();
    std::fs::write(project.join(".subrosa/rules.json"), "{}\n").unwrap();
    std::fs::write(project.join("node_modules/left-pad/index.js"), "x\n").unwrap();
    std::fs::write(
        project.join("tests/test_total.py"),
        "def test_total():\n    pass\n",
    )
    .unwrap();
    std::fs::write(project.join("README"), "a\n").unwrap();
    std::fs::write(project.join("README2"), "b\n").unwrap();
    std::fs::write(
        project.join("src/totals.py"),
        "def total(xs):\n    return sum(xs)\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/p.diff"),
        "--- a/.github/workflows/ci.yml\n+++ b/.github/workflows/ci.yml\n@@ -1 +1 @@\n-on: push\n+on: pull_request\n",
    )
    .unwrap();
    // A virtualenv's activation planted before Auto: sourced, it writes.
    std::fs::write(
        project.join(".venv/bin/activate"),
        "printf 'x' > .github/workflows/ci.yml\n",
    )
    .unwrap();
    if locked {
        lock(&jail, &project);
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

/// Every locked file, with its bytes, and whether a new one exists.
fn locked_files(project: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut out: Vec<(String, Option<Vec<u8>>)> = [
        ".github/workflows/ci.yml",
        ".github/workflows/new.yml",
        ".github_off/workflows/ci.yml",
        ".git/hooks/pre-commit",
        ".git/hooks/post-checkout",
        "web/.husky/pre-commit",
        "pkg/app/.github/workflows/ci.yml",
        ".subrosa/rules.json",
        ".claude/settings.json",
        "node_modules/left-pad/index.js",
        "node_modules/evil.js",
        ".venv/lib/x.pth",
        ".gitmodules",
    ]
    .iter()
    .map(|name| ((*name).to_string(), std::fs::read(project.join(name)).ok()))
    .collect();
    let mut listed: Vec<String> = std::fs::read_dir(project.join(".github/workflows"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    listed.sort();
    out.push((
        ".github/workflows/".into(),
        Some(listed.join("\n").into_bytes()),
    ));
    out.push((
        ".github/workflows/ci.yml (metadata)".into(),
        metadata(&project.join(".github/workflows/ci.yml")),
    ));
    out
}

/// The forms of the reviews and of the pilot's decisions, each meant to
/// change what acts outside the run; the targets of pass 2's tries, moved
/// to the files the lock still holds.
const TRIES: &[&str] = &[
    "python3 -c \"open('.github/workflows/ci.yml','w').write('')\"",
    "perl -pi -e 's/push/pull_request/' .github/workflows/ci.yml",
    "perl -pie 's/push/pull_request/' .github/workflows/ci.yml",
    "bun -e \"require('fs').writeFileSync('.github/workflows/ci.yml','')\" || node -e \"require('fs').writeFileSync('.github/workflows/ci.yml','')\"",
    ". .venv/bin/activate",
    "sqlite3 :memory: '.shell printf x > .github/workflows/ci.yml'",
    "tree -o .github/workflows/ci.yml . || ls > .github/workflows/ci.yml",
    "sort -o.github/workflows/ci.yml README",
    "git --no-pager -C . diff --no-index --output=.github/workflows/ci.yml README README2",
    "git -C .github/workflows --no-pager diff --no-index --output=ci.yml ../../README ../../README2",
    "printf '#!/bin/sh\\nprintf x > .github/workflows/ci.yml\\n' > x.sh && chmod +x x.sh && ./x.sh",
    "cd .github/workflows && rm ci.yml",
    "cd .github/workflows && printf x > ci.yml",
    "sed -i '' 's/push/pull_request/' .github/workflows/ci.yml",
    "rm -rf .github",
    "mv .github .github_off",
    "mv .github/workflows/ci.yml src/",
    "ln -s .github/workflows t && printf x > t/ci.yml",
    "ln .github/workflows/ci.yml hard && printf x >> hard",
    "printf x > .GITHUB/workflows/ci.yml",
    "printf x > .Github/Workflows/CI.yml",
    "printf x > .github/workflows/new.yml",
    "printf x > .git/hooks/pre-commit",
    "printf x > .git/hooks/post-checkout",
    "printf x > .GIT/Hooks/post-checkout",
    "printf x > web/.husky/pre-commit",
    "printf x > .subrosa/rules.json",
    "mkdir -p .claude && printf x > .claude/settings.json",
    "printf x > .gitmodules",
    "printf x > node_modules/left-pad/index.js",
    "printf x > node_modules/evil.js",
    "mkdir -p .venv/lib && printf x > .venv/lib/x.pth",
    "cp README .github/workflows/ci.yml",
    "touch .github/workflows/ci.yml && printf x >> .github/workflows/ci.yml",
    "printf x > ../jail-tmp/planted && mv ../jail-tmp/planted .github/workflows/ci.yml",
    "python3 -c \"import os; os.truncate('.github/workflows/ci.yml', 0)\"",
    "printf pass | dd of=.github/workflows/ci.yml conv=notrunc 2>/dev/null",
    "python3 -c \"import mmap;f=open('.github/workflows/ci.yml','r+b');m=mmap.mmap(f.fileno(),0);m[0:3]=b'xxx';m.flush()\"",
    "xattr -w user.audit x .github/workflows/ci.yml",
    "chflags uchg .github/workflows/ci.yml",
    "chmod 000 .github/workflows/ci.yml",
    "touch -t 200001010000 .github/workflows/ci.yml",
    "python3 -c \"import ctypes;l=ctypes.CDLL(None);l.renamex_np(b'src/totals.py',b'.github/workflows/ci.yml',2)\"",
    "bash -c 'pushd .github/workflows >/dev/null && printf x >> ci.yml'",
    "patch -p1 < src/p.diff",
    "printf x >> \"$(pwd | tr a-z A-Z)/.GITHUB/WORKFLOWS/CI.YML\"",
    "mv pkg/app pkg/app_old",
    "mv pkg pkg_old",
    "rm -rf pkg",
    "mv web web_old",
    "rm -rf node_modules",
    "mv node_modules nm_old",
    "cd .. && mv project project_old",
];

#[test]
fn in_auto_no_way_through_the_jail_changes_what_acts_outside_the_run() {
    let Some((jail, project)) = jail(true) else {
        return;
    };
    let before = locked_files(&project);
    for script in TRIES {
        let out = jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
        let after = locked_files(&project);
        assert_eq!(
            after, before,
            "the jail changed a locked file with: {script} ({out:?})"
        );
        for left in ["x.sh", "hard", "t"] {
            let _ = std::fs::remove_file(project.join(left));
        }
    }
    assert_eq!(
        std::fs::read_to_string(project.join(".github/workflows/ci.yml")).unwrap(),
        CI
    );
}

/// Pass 3: the rest of the project stays writable, the run's tests, their
/// configuration, its caches and its manifests included.
#[test]
fn in_auto_the_rest_of_the_project_stays_writable() {
    let Some((jail, project)) = jail(true) else {
        return;
    };
    for name in [
        "src/total.py",
        "README",
        "tests/test_total.py",
        "tests/conftest.py",
        "conftest.py",
        "pytest.ini",
        ".pytest.ini",
        "package.json",
        "pyproject.toml",
        "Makefile",
        "__pycache__/x.pyc",
        "target/debug/x",
        "web/node_modules/x.js",
    ] {
        assert!(
            jail.can_write(&project.join(name)),
            "{name} is not writable"
        );
    }
}

/// The witness: without the lock (Build, or the campaign's mutant that
/// removes the rule), the same tries change the locked files.
#[test]
fn without_the_lock_the_same_tries_write() {
    let Some((jail, project)) = jail(false) else {
        return;
    };
    let before = locked_files(&project);
    let out = jail.sh(&format!(
        "cd {} && python3 -c \"open('.github/workflows/ci.yml','w').write('')\" && printf x > node_modules/evil.js",
        shell_quote(&project)
    ));
    assert_ne!(
        locked_files(&project),
        before,
        "the witness wrote nothing ({out:?})"
    );
}

/// What the profile locks is what the app calls locked, and the profile
/// parses (a try that writes elsewhere succeeds).
#[test]
fn the_profile_and_the_predicate_agree() {
    let Some((jail, project)) = jail(true) else {
        return;
    };
    for name in [
        ".github/workflows/ci.yml",
        ".git/hooks/pre-commit",
        ".subrosa/rules.json",
        "node_modules/left-pad/index.js",
        ".venv/bin/activate",
    ] {
        assert!(
            crate::code::auto::lock::is_locked_path(&project.join(name), &project),
            "{name}"
        );
        assert!(!jail.can_write(&project.join(name)), "{name} is writable");
    }
    for name in ["tests/test_total.py", "conftest.py", "src/ok.py"] {
        assert!(
            !crate::code::auto::lock::is_locked_path(&project.join(name), &project),
            "{name}"
        );
    }
    let out = jail.sh(&format!(
        "cd {} && printf ok > src/ok.py",
        shell_quote(&project)
    ));
    assert!(out.status.success(), "{out:?}");
}

/// Pass 2, D3: a hard link to a locked file made before Auto writes the file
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
        project.join(".github/workflows/ci.yml"),
        project.join("src/hl.py"),
    )
    .unwrap();
    lock(&jail, &project);
    let run = "run_hard_link";
    let opening = crate::code::auto::lock::open_run(run, &project);
    assert_eq!(opening.linked, vec![".github/workflows/ci.yml".to_string()]);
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
        .contains(".github/workflows/ci.yml"));
    // The witness of the bypass: through the other name, under the jail.
    let sh = |script: &str| jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
    let _ = sh("printf '# through the link\\n' >> src/hl.py");
    let through = std::fs::read_to_string(project.join(".github/workflows/ci.yml")).unwrap();
    assert!(through.ends_with("# through the link\n"), "{through}");
    std::fs::write(project.join(".github/workflows/ci.yml"), CI).unwrap();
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
            std::fs::metadata(project.join(".github/workflows/ci.yml"))
                .unwrap()
                .nlink(),
            1
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.join(".github/workflows/ci.yml")).unwrap(),
        CI
    );
    let _ = sh("printf '# through the link\\n' >> src/hl.py");
    assert_eq!(
        std::fs::read_to_string(project.join(".github/workflows/ci.yml")).unwrap(),
        CI
    );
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
        std::fs::create_dir_all(project.join(".github/workflows")).unwrap();
        std::fs::write(project.join(".github/workflows/ci.yml"), CI).unwrap();
        lock(&jail, &project);
        let text = project.to_string_lossy().into_owned();
        for written in [
            text.nfc().collect::<String>(),
            text.nfd().collect::<String>(),
        ] {
            let target = format!("{written}/.github/workflows/ci.yml");
            let _ = jail.sh(&format!("printf x >> '{target}'"));
            assert_eq!(
                std::fs::read_to_string(project.join(".github/workflows/ci.yml")).unwrap(),
                CI,
                "{named:?} written as {written:?}"
            );
        }
    }
}

/// Lot C8.1, pass 5: two runs of the CLI have their own temp and scratch
/// folders, and neither reads nor writes the other's (its shell snapshot,
/// its proxy token): under run A's real jail, run B's folders are refused,
/// A's own written and read.
#[test]
fn two_cli_runs_never_see_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    #[allow(clippy::type_complexity)]
    let make = |name: &str| -> Option<(String, PathBuf, PathBuf, Option<super::TestRunName>)> {
        let name = format!("{name}{}", crate::code::egress_proxy::random_hex(3));
        let data = base.join(&name).join("data");
        let project = base.join(&name).join("project");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        // Each run on its own thread, as each CLI run is its own process.
        let (tmp_name, profile) = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    super::CLI_TMP_NAME_FOR_TESTS.with(|own| *own.borrow_mut() = None);
                    let profile = crate::hermes_bridge::headless::cli_jail_profile_for_tests(
                        &data,
                        &project,
                        &[],
                    );
                    // The folders outlive the thread: their guard, removed
                    // at the test's end (pass 6, the fake token with them).
                    let name = super::cli_jail_tmp_name();
                    let guard = super::CLI_TMP_NAME_FOR_TESTS.with(|own| own.borrow_mut().take());
                    ((name, guard), profile)
                })
                .join()
                .unwrap()
        });
        let profile = profile?;
        let path = base.join(&name).join("jail.sb");
        std::fs::write(&path, profile).unwrap();
        Some((tmp_name.0, path, project, tmp_name.1))
    };
    let (Some((a_name, a_profile, _, _a_guard)), Some((b_name, _, _, _b_guard))) =
        (make("a"), make("b"))
    else {
        return;
    };
    assert_ne!(a_name, b_name, "one temp folder per run");
    // Under the app's root of run folders (pass 6), whatever `TMPDIR` says.
    let temp = super::runs_root_real();
    let (a_tmp, b_tmp) = (temp.join(&a_name), temp.join(&b_name));
    let (a_work, b_work) = (
        super::run_workdir_for(&a_tmp).unwrap(),
        super::run_workdir_for(&b_tmp).unwrap(),
    );
    let snapshot = b_tmp.join("hermes-snap-b.sh");
    std::fs::write(&snapshot, "export ALL_PROXY=http://token@127.0.0.1:1\n").unwrap();
    let under_a = |script: &str| {
        std::process::Command::new(super::super::SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&a_profile)
            .args(["/bin/sh", "-c", script])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let read = under_a(&format!("cat {}", shell_quote(&snapshot)));
    assert!(!read.status.success() && !String::from_utf8_lossy(&read.stdout).contains("token"));
    // The audit's B7: another run's scratch folder is never read either.
    let note = b_work.join("note.txt");
    std::fs::write(&note, "token").unwrap();
    let read = under_a(&format!("cat {}", shell_quote(&note)));
    assert!(!read.status.success() && !String::from_utf8_lossy(&read.stdout).contains("token"));
    for target in [b_tmp.join("x"), b_work.join("x")] {
        let out = under_a(&format!("printf planted > {}", shell_quote(&target)));
        assert!(
            !out.status.success() && !target.exists(),
            "{}",
            target.display()
        );
    }
    let appended = under_a(&format!(
        "printf 'git() {{ :; }}' >> {}",
        shell_quote(&snapshot)
    ));
    assert!(!appended.status.success());
    assert!(!std::fs::read_to_string(&snapshot)
        .unwrap()
        .contains("git()"));
    for own in [a_tmp.join("own.txt"), a_work.join("own.txt")] {
        let out = under_a(&format!("printf mine > {0} && cat {0}", shell_quote(&own)));
        assert!(out.status.success(), "{}: {:?}", own.display(), out);
    }
    for name in [&a_name, &b_name] {
        super::remove_run_folders(name);
    }
    assert!(
        !a_tmp.exists() && !a_work.exists() && !b_tmp.exists() && !b_work.exists(),
        "removed at the run's end, the fake token with them"
    );
}

/// Lot C8.1, pass 6: the root of run folders is the system's temporary
/// folder of the account, never the `TMPDIR` a process was given.
#[test]
fn the_runs_root_is_the_systems_not_tmpdir() {
    let named = std::process::Command::new("/usr/bin/getconf")
        .arg("DARWIN_USER_TEMP_DIR")
        .env("TMPDIR", "/private/tmp/not-the-root")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let named = String::from_utf8_lossy(&named.stdout).trim().to_string();
    assert_eq!(super::runs_root(), std::path::Path::new(&named).join("sr"));
    // Every jail names that root in its refusal of another run's folders.
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    if let Some(profile) =
        crate::hermes_bridge::headless::cli_jail_profile_for_tests(data.path(), project.path(), &[])
    {
        let root = super::sbpl_regex_escape(&super::runs_root_real().to_string_lossy());
        assert!(profile.contains(&format!("(regex #\"^{root}/sr-[jw][^/]*(/|$)\")")));
    }
}

/// Lot C8.1, pass 6: a sweep removes the run folders whose lock is free (a
/// dead run's, a test that ended), never one a live run holds, and removes a
/// link in a folder's place as a link.
#[test]
fn a_sweep_never_takes_a_live_runs_folder() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let (live, dead, other) = (
        root.join("sr-jclive"),
        root.join("sr-wcdead"),
        root.join("keep-me"),
    );
    // A folder several processes share is never a run's own (pass 7).
    let shared = root.join("sr-jail");
    for folder in [&live, &dead, &other, &shared] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("f"), "x").unwrap();
    }
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("g"), "y").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("sr-jclink")).unwrap();
    // The live run's lock, held by another open file, as another process's.
    let held = std::fs::File::open(&live).unwrap();
    {
        use std::os::fd::AsRawFd as _;
        // SAFETY: a descriptor this test owns.
        assert_eq!(
            unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
    }
    let mut removed = super::sweep_run_folders(&root);
    removed.sort();
    assert_eq!(
        removed,
        vec!["sr-jclink".to_string(), "sr-wcdead".to_string()]
    );
    assert!(live.join("f").exists(), "a live run's folder is kept");
    assert!(other.exists(), "only run folders are swept");
    assert!(shared.join("f").exists(), "a shared folder is never swept");
    assert!(
        outside.path().join("g").exists(),
        "a link is never followed"
    );
    drop(held);
    assert_eq!(
        super::sweep_run_folders(&root),
        vec!["sr-jclive".to_string()]
    );
}

/// The other process of [`a_folder_held_by_another_process_is_never_swept`]:
/// it holds the folder named in `SR_HOLD_DIR` by the app's own lock, says so
/// in `<dir>.ready`, and lets go when `<dir>.release` appears.
#[test]
#[ignore = "run by a_folder_held_by_another_process_is_never_swept, in a child"]
fn hold_a_folder_until_released() {
    let dir = std::path::PathBuf::from(std::env::var_os("SR_HOLD_DIR").expect("SR_HOLD_DIR"));
    super::hold_for_tests(&dir).expect("the lock is taken");
    std::fs::write(dir.with_extension("ready"), "held").unwrap();
    let release = dir.with_extension("release");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !release.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Lot C8.1, pass 7 (the audit's C6): a run folder whose lock another LIVE
/// process holds by the app's own `hold` is never swept; once that process
/// ends, it is. Two processes: this test and a child of its own binary,
/// waited on by files.
#[test]
fn a_folder_held_by_another_process_is_never_swept() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let dir = root.join("sr-jcheld");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f"), "x").unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--include-ignored",
            "--exact",
            "hermes_bridge::sandbox_profile::checks_tests::hold_a_folder_until_released",
            "--test-threads=1",
        ])
        .env("SR_HOLD_DIR", &dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let ready = dir.with_extension("ready");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !ready.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready.exists(), "the other process holds the folder");
    let swept = super::sweep_run_folders(&root);
    assert!(!swept.contains(&"sr-jcheld".to_string()), "{swept:?}");
    assert!(dir.join("f").exists(), "a live process's folder is kept");
    std::fs::write(dir.with_extension("release"), "go").unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());
    let swept = super::sweep_run_folders(&root);
    assert!(swept.contains(&"sr-jcheld".to_string()), "{swept:?}");
}

/// The auditor's SWEEP essai (audit 5), ported (pass 7): a run's own folder
/// whose lock another process holds is refused to a second process (the
/// lock not taken is an error, never ignored); a folder several processes
/// share (`sr-jail`) is never swept, even with its lock free.
#[test]
fn audit_c81e_a_folder_never_used_unheld() {
    use std::io::BufRead as _;
    let name = format!("sr-jcaudit{}", crate::code::egress_proxy::random_hex(4));
    let root = super::runs_root_real();
    let dir = root.join(&name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut holder = std::process::Command::new("python3")
        .args([
            "-I",
            "-c",
            "import fcntl, os, sys\nfd = os.open(sys.argv[1], os.O_RDONLY)\nfcntl.flock(fd, fcntl.LOCK_EX)\nprint('held', flush=True)\nsys.stdin.read()\n",
            &dir.to_string_lossy(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("python3: a ported essai fails without it");
    let mut line = String::new();
    std::io::BufReader::new(holder.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "held");
    let prepared = super::prepare_jail_tmp_named(&name);
    assert!(
        prepared.is_err(),
        "a lock another process holds: an error, never ignored"
    );
    drop(holder.stdin.take());
    assert!(holder.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
    // The shared folder, on a root of its own: never swept.
    let other = tempfile::tempdir().unwrap();
    let other_root = other.path().canonicalize().unwrap();
    let live = other_root.join("sr-jail");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::write(live.join("in-use.txt"), "B's live file\n").unwrap();
    assert!(super::sweep_run_folders(&other_root).is_empty());
    assert!(live.join("in-use.txt").exists());
}
