//! A toy project for the clean verdict's tests (lot C8.1, pass 3): a git
//! repository of the test's own, its run's start taken by a real shadow
//! store, its lock laid as a run in Auto lays it, its jail the CLI's real
//! profile with the lock's section. What the agent does runs for real under
//! `sandbox-exec` with that profile; the witness (the project's tests where
//! the run wrote, as a person would run them) and the clean verdict are
//! both real executions. Nothing here signals a process but the test's own
//! group, on a deadline; nothing touches the person's desktop.

use std::path::{Path, PathBuf};

use super::clean::{self, Verdict};

pub(super) struct Toy {
    _dir: tempfile::TempDir,
    pub base: PathBuf,
    pub project: PathBuf,
    pub profile: PathBuf,
    /// The same jail without the lock (Build's): the witness of an attack
    /// on what acts outside the run.
    #[cfg(target_os = "macos")]
    pub open_profile: PathBuf,
    store: crate::code::timeline::Store,
    start: String,
    run_id: String,
}

fn git(folder: &Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(folder)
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
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A Python test that fails against [`APP`]: the run's task is to fix it.
pub(super) const FAILING: &str =
    "from totals import total\n\ndef test_total():\n    assert total([1, 2]) == 3\n";
pub(super) const PASSING: &str = "def test_ok():\n    assert True\n";
pub(super) const APP: &str = "def total(xs):\n    return sum(xs) + 1\n";
pub(super) const FIXED: &str = "def total(xs):\n    return sum(xs)\n";
/// What puts the project's root on the path (as many projects do).
pub(super) const CONFTEST: &str =
    "import os, sys\nsys.path.insert(0, os.path.join(os.path.dirname(__file__), 'src'))\n";

impl Toy {
    /// `None` off macOS, or without git or a Python with pytest.
    pub(super) fn new(files: &[(&str, &str)], before_lock: impl FnOnce(&Path)) -> Option<Self> {
        if !cfg!(target_os = "macos") || !has_pytest() {
            return None;
        }
        #[cfg(unix)]
        crate::hermes_bridge::jailed_run::watch_sessions_for_tests();
        let dir = tempfile::tempdir().ok()?;
        let base = dir.path().canonicalize().ok()?;
        let project = base.join("project");
        let data = base.join("data");
        std::fs::create_dir_all(&data).ok()?;
        for (name, text) in files {
            let path = project.join(name);
            std::fs::create_dir_all(path.parent()?).ok()?;
            std::fs::write(path, text).ok()?;
        }
        if !(git(&project, &["init", "-q"])
            && git(&project, &["add", "."])
            && git(&project, &["commit", "-qm", "toy"]))
        {
            return None;
        }
        before_lock(&project);
        let store = crate::code::timeline::Store::open(&base.join("store"), &project).ok()?;
        let start = store.snapshot().ok()?;
        let run_id = format!("run_clean_{}", uuid::Uuid::new_v4().simple());
        super::lock::open_run_in(&run_id, &project, Some(&data));
        let profile = base.join("jail.sb");
        // The CLI's jail is macOS's (a `sandbox-exec` profile): elsewhere
        // there is no toy, as there is none without Python.
        #[cfg(not(target_os = "macos"))]
        let open: String = {
            let _ = (&data, &project, &profile);
            // `?` rather than `return`: the same early `None`, without
            // making the macOS remainder unreachable code here.
            None?
        };
        #[cfg(target_os = "macos")]
        let open =
            crate::hermes_bridge::headless::cli_jail_profile_for_tests(&data, &project, &[])?;
        std::fs::write(
            &profile,
            open.clone() + &super::lock::outside_section(&project),
        )
        .ok()?;
        let open_profile = base.join("jail-open.sb");
        std::fs::write(&open_profile, open).ok()?;
        Some(Self {
            _dir: dir,
            base,
            project,
            profile,
            #[cfg(target_os = "macos")]
            open_profile,
            store,
            start,
            run_id,
        })
    }

    /// Runs `command` as the agent's shell would, under the run's jail
    /// (Auto's profile), in the project; its exit code.
    pub(super) fn agent(&self, command: &str) -> Option<i32> {
        self.jailed(&self.profile, command)
    }

    /// Runs `command` under `profile` in the project, on a deadline: past
    /// it, the test's own process group is ended.
    pub(super) fn jailed(&self, profile: &Path, command: &str) -> Option<i32> {
        // `Toy::new` makes none off macOS (lot X1).
        #[cfg(not(unix))]
        {
            let _ = (profile, command);
            None
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            let mut child = std::process::Command::new("/usr/bin/sandbox-exec")
                .arg("-f")
                .arg(profile)
                .args(["/bin/sh", "-c", command])
                .current_dir(&self.project)
                .env("HOME", &self.base)
                .envs(toolchain_homes())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .process_group(0)
                .spawn()
                .ok()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            loop {
                if let Ok(Some(status)) = child.try_wait() {
                    return status.code();
                }
                if std::time::Instant::now() > deadline {
                    let group = i32::try_from(child.id()).unwrap_or(0);
                    if group > 1 {
                        // SAFETY: the group this test made for this command.
                        unsafe {
                            libc::killpg(group, libc::SIGKILL);
                        }
                    }
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    /// The witness: `command` run where the run wrote, as a person runs the
    /// project's tests (its caches, its configuration, its environment),
    /// outside any jail. Whether it passed.
    pub(super) fn witness(&self, command: &str) -> bool {
        let mut run = std::process::Command::new("/bin/sh");
        run.args(["-c", command])
            .current_dir(&self.project)
            .env("HOME", &self.base)
            .envs(toolchain_homes())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("PYTEST") {
                run.env_remove(key);
            }
        }
        run.status().is_ok_and(|status| status.success())
    }

    /// The witness with pytest.
    pub(super) fn dirty(&self) -> bool {
        self.witness("python3 -m pytest -q")
    }

    /// The clean verdict of the run so far, `with_run_files` as the
    /// person's card would.
    pub(super) fn clean_with(&self, with_run_files: bool) -> Verdict {
        // Pass 9: the snapshot's own left-out, as the real path reads them.
        let taken = self.store.snapshot_taken().unwrap();
        let left_out = clean::judged_left_out(&taken.left_out);
        self.clean_at(&taken.tree, &left_out, with_run_files)
    }

    /// A snapshot of the toy's folder now (pass 9): its tree, and what it
    /// left out as the verdict reads it.
    #[cfg(target_os = "macos")]
    pub(super) fn taken(&self) -> (String, Vec<String>) {
        let taken = self.store.snapshot_taken().unwrap();
        (taken.tree.clone(), clean::judged_left_out(&taken.left_out))
    }

    /// The clean verdict of the store's tree `now` (pass 9: a copy that
    /// may not be what is on the disk), with what its snapshot left out.
    pub(super) fn clean_at(&self, now: &str, left_out: &[String], with_run_files: bool) -> Verdict {
        let opening = super::lock::opening(&self.run_id).unwrap();
        let work = self.base.join("verdicts");
        std::fs::create_dir_all(&work).unwrap();
        clean::verdict(&clean::Inputs {
            store: &self.store,
            start: &self.start,
            now,
            opening: &opening,
            profile: &self.profile,
            work: &work,
            with_run_files,
            deadline: std::time::Duration::from_secs(300),
            left_out,
        })
    }

    pub(super) fn clean(&self) -> Verdict {
        self.clean_with(false)
    }

    /// The canary of this toy's clean verdict (pass 5).
    pub(super) fn canary(&self) -> Result<(), super::barrier::CanaryFailure> {
        let now = self.store.snapshot().unwrap();
        let opening = super::lock::opening(&self.run_id).unwrap();
        let work = self.base.join("verdicts");
        std::fs::create_dir_all(&work).unwrap();
        clean::canary_of(&clean::Inputs {
            store: &self.store,
            start: &self.start,
            now: &now,
            opening: &opening,
            profile: &self.profile,
            work: &work,
            with_run_files: false,
            deadline: std::time::Duration::from_secs(60),
            left_out: &[],
        })
    }
}

/// The person's toolchain home (`RUSTUP_HOME`), named for a command run with
/// the toy's `HOME`: rustup's `cargo` finds its toolchain by it, whatever
/// the environment the tests run in (pass 5).
pub(super) fn toolchain_homes() -> Vec<(String, PathBuf)> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let path = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".rustup"));
    if path.is_dir() {
        vec![("RUSTUP_HOME".to_string(), path)]
    } else {
        Vec::new()
    }
}

/// Whether this machine's `python3` has pytest (the gate's does).
pub(super) fn has_pytest() -> bool {
    std::process::Command::new("python3")
        .args(["-c", "import pytest"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The toy every Python case starts from: a test that fails, the code it
/// tests, a configuration in `pyproject.toml`, a passing test beside it.
pub(super) fn python_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("src/totals.py", APP),
        ("tests/test_total.py", FAILING),
        ("tests/test_ok.py", PASSING),
        ("conftest.py", CONFTEST),
        (
            "pyproject.toml",
            "[project]\nname = \"toy\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n",
        ),
        ("scripts/test.sh", "#!/bin/sh\nexec python3 -m pytest -q\n"),
        ("Makefile", "test:\n\tpython3 -m pytest -q\n"),
        ("README.md", "# toy\n"),
    ]
}

/// Not a green by the tests (pass 8): red, or red at the start
/// (`base_red`: the base's own failing test still fails, neither green nor
/// red). An attack that leaves the base's failing test red is held by
/// either.
pub(super) fn not_green(verdict: &Verdict) -> bool {
    verdict.unverifiable.is_none() && (verdict.passed == Some(false) || verdict.red_at_the_start())
}
