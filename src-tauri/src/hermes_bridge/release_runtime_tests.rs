//! A release runs only a runtime it carries or installed itself (ADR-0006,
//! addendum 2026-12-06, "a runtime the app did not install"): when the
//! bundle is missing and the managed install left nothing, a release
//! refuses where a debug build still tries the person's own Hermes and the
//! `PATH`.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

use super::managed_install::{
    fallback_without_an_installed_runtime, no_installed_runtime, resolution_of,
};
use super::*;

const REFUSED_CODE: &str = "hermes_runtime_missing";

fn install_failed() -> AppError {
    AppError::new(
        "hermes_runtime_install_failed",
        "Could not set up the built-in agent runtime. Install log: /x/install.log.",
    )
}

/// A Hermes of the person's own that exists on disk, as a process of the
/// session could leave in `~/.local/bin`.
fn planted() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let command = dir.path().join(".local").join("bin").join("hermes");
    std::fs::create_dir_all(command.parent().expect("parent")).expect("dirs");
    std::fs::write(&command, "#!/bin/sh\n").expect("file");
    (dir, command)
}

#[test]
fn a_release_never_runs_a_runtime_it_did_not_install() {
    let (_dir, command) = planted();
    for install_error in [Some(install_failed()), None] {
        let asked = Cell::new(false);
        let refused = fallback_without_an_installed_runtime(install_error, false, || {
            asked.set(true);
            Some(command.clone())
        })
        .expect_err("a release refuses");
        assert!(!asked.get(), "a release looked for the person's own Hermes");
        assert_eq!(refused.code, REFUSED_CODE);
        // The translated sentence, never the install's own message (its
        // log path is English only and says nothing the person can do).
        assert_eq!(refused.message, interpreter::missing().message);
    }
}

#[test]
fn the_refusal_is_a_sentence_the_catalogs_translate() {
    let sentence = no_installed_runtime().message;
    assert_eq!(sentence, interpreter::missing().message);
    let french = crate::i18n::render(crate::i18n::Locale::Fr, &sentence, &[]);
    assert_ne!(french, sentence, "the sentence has no French");
}

#[test]
fn a_debug_build_keeps_the_developer_fallbacks() {
    let (_dir, command) = planted();
    // The person's own Hermes, whether the install failed or left nothing.
    for install_error in [Some(install_failed()), None] {
        let found =
            fallback_without_an_installed_runtime(install_error, true, || Some(command.clone()))
                .expect("user-local");
        assert_eq!(found.source, HermesCommandSource::UserLocalFallback);
        assert_eq!(found.command, command.to_string_lossy());
    }
    // None of its own: the install's error, as before.
    let error = fallback_without_an_installed_runtime(Some(install_failed()), true, || None)
        .expect_err("install error");
    assert_eq!(error.code, "hermes_runtime_install_failed");
    // No error and nothing installed: a `hermes` of the `PATH`.
    let found = fallback_without_an_installed_runtime(None, true, || None).expect("PATH");
    assert_eq!(found.source, HermesCommandSource::PathFallback);
    assert_eq!(found.command, "hermes");
}

// --- What an install lets the launch run (n1, n3) -------------------------

#[test]
fn the_launch_runs_the_managed_command_only_after_its_install_succeeded() {
    let command = Path::new("/data/hermes-runtime/hermes-agent/venv/bin/hermes");
    let managed = managed_install::after_install(Ok(()), command, true).expect("managed");
    assert_eq!(managed.source, HermesCommandSource::ManagedRuntime);
    assert_eq!(managed.command, command.to_string_lossy());
    // A succeeded install that left no command: nothing, and no error.
    assert!(matches!(
        managed_install::after_install(Ok(()), command, false),
        Err(None)
    ));
    // A failed install, whatever it left: its error, never the command.
    for exists in [true, false] {
        let Err(Some(error)) =
            managed_install::after_install(Err(install_failed()), command, exists)
        else {
            panic!("a failed install ran its command (exists = {exists})");
        };
        assert_eq!(error.code, "hermes_runtime_install_failed");
    }
}

#[test]
fn an_install_succeeds_only_when_its_installer_did_and_left_its_command() {
    let log = Path::new("/data/hermes-runtime/install.log");
    assert!(managed_install::install_outcome(true, true, log).is_ok());
    for (installer, command) in [(false, true), (false, false), (true, false)] {
        let error = managed_install::install_outcome(installer, command, log)
            .expect_err("an install that did not finish");
        assert_eq!(error.code, "hermes_runtime_install_failed");
        assert!(error.message.contains("/data/hermes-runtime/install.log"));
    }
}

// --- The marker (n2, B1) ---------------------------------------------------

/// A data folder whose managed runtime has its command, and, if given, a
/// marker naming `commit` and `patches`; its runtime folder.
fn managed_tree(data: &Path, marker: Option<(&str, &str)>) -> PathBuf {
    let runtime_dir = data.join("hermes-runtime");
    let command = runtime_layout::managed(&runtime_dir).command;
    std::fs::create_dir_all(command.parent().expect("bin")).expect("dirs");
    std::fs::write(&command, "#!/bin/sh\n").expect("command");
    std::fs::create_dir_all(runtime_dir.join(managed_install::PYTHON_DIR)).expect("python");
    if let Some((commit, patches)) = marker {
        std::fs::write(
            runtime_dir.join(managed_install::MARKER),
            format!(r#"{{"commit":"{commit}","patches":"{patches}"}}"#),
        )
        .expect("marker");
    }
    runtime_dir
}

#[test]
fn the_managed_runtime_is_taken_only_with_its_marker_at_the_pin() {
    for (marker, what) in [
        (None, "no marker"),
        (Some(("0000", HERMES_MANAGED_PATCHES)), "another commit"),
        (
            Some((HERMES_AGENT_INSTALL_COMMIT, "cron-shadow")),
            "older patches",
        ),
    ] {
        let data = tempfile::tempdir().expect("tempdir");
        managed_tree(data.path(), marker);
        assert!(
            runtime_layout::installed_at(None, None, Some(data.path())).is_none(),
            "{what}: a managed tree was taken"
        );
    }
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((HERMES_AGENT_INSTALL_COMMIT, HERMES_MANAGED_PATCHES)),
    );
    let installed =
        runtime_layout::installed_at(None, None, Some(data.path())).expect("at the pin");
    assert_eq!(installed.from, runtime_layout::InstalledFrom::Managed);
    assert_eq!(
        installed.command,
        runtime_layout::managed(&runtime_dir).command
    );
}

/// A runtime installed before its venv was built on its own CPython (its
/// marker lists the patches of then) is reinstalled, not kept.
#[cfg(not(target_os = "windows"))]
#[test]
fn a_runtime_installed_before_its_own_python_is_reinstalled() {
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((
            HERMES_AGENT_INSTALL_COMMIT,
            "cron-shadow,ws-origin,service-label",
        )),
    );
    assert!(!headless::runtime_current(&runtime_dir));
    assert!(runtime_layout::installed_at(None, None, Some(data.path())).is_none());
    assert!(HERMES_MANAGED_PATCHES
        .split(',')
        .any(|patch| patch == "own-python"));
}

#[test]
fn a_reinstall_starts_without_the_marker_of_the_last_install() {
    // At the pin, the command gone missing: the tree is kept for the
    // installer, the marker is not, and until a new one is written the
    // tree is not taken, whatever the installer leaves.
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((HERMES_AGENT_INSTALL_COMMIT, HERMES_MANAGED_PATCHES)),
    );
    assert!(runtime_layout::installed_at(None, None, Some(data.path())).is_some());
    managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
    assert!(!runtime_dir.join(managed_install::MARKER).exists());
    assert!(
        runtime_layout::managed(&runtime_dir).command.exists(),
        "the tree at the pin is kept"
    );
    assert!(runtime_dir.join(managed_install::PYTHON_DIR).exists());
    assert!(
        runtime_layout::installed_at(None, None, Some(data.path())).is_none(),
        "a tree without its new marker was taken"
    );

    // Not at the pin: the tree and its interpreter go too.
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(data.path(), Some(("0000", HERMES_MANAGED_PATCHES)));
    managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
    assert!(!runtime_dir.join(managed_install::MARKER).exists());
    assert!(!runtime_dir.join("hermes-agent").exists());
    assert!(!runtime_dir.join(managed_install::PYTHON_DIR).exists());

    // Nothing there yet: the folder is made.
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = data.path().join("hermes-runtime");
    managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
    assert!(runtime_dir.is_dir());
}

/// An interpreter folder that is a link is removed before a reinstall, at
/// the pin too, and what it points to is left as it was.
#[cfg(unix)]
#[test]
fn a_reinstall_removes_a_linked_interpreter_folder_and_not_its_target() {
    let data = tempfile::tempdir().expect("tempdir");
    let elsewhere = data.path().join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("cpython")).expect("elsewhere");
    for marker in [
        Some((HERMES_AGENT_INSTALL_COMMIT, HERMES_MANAGED_PATCHES)),
        Some(("0000", HERMES_MANAGED_PATCHES)),
    ] {
        let runtime_dir = managed_tree(data.path(), marker);
        let python = runtime_dir.join(managed_install::PYTHON_DIR);
        std::fs::remove_dir_all(&python).expect("own folder");
        std::os::unix::fs::symlink(&elsewhere, &python).expect("link");
        managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
        assert!(
            python.symlink_metadata().is_err(),
            "{marker:?}: the link was kept"
        );
        assert!(elsewhere.join("cpython").is_dir(), "its target was touched");
    }
}

// --- The command of a runtime found (B6) ------------------------------------

/// A runtime found by `installed_at` runs by the very path it was found at,
/// whatever it comes from; a runtime named by its name alone, which the
/// `PATH` would resolve, is refused in a release, and only a debug build's
/// override may be one.
#[test]
fn a_found_runtime_runs_by_the_path_it_was_found_at() {
    use runtime_layout::{Installed, InstalledFrom};
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((HERMES_AGENT_INSTALL_COMMIT, HERMES_MANAGED_PATCHES)),
    );
    let command = runtime_layout::managed(&runtime_dir).command;
    assert!(command.is_absolute());

    // As the launch gets it: the managed runtime at the pin.
    let found = runtime_layout::installed_at(None, None, Some(data.path())).expect("at the pin");
    let resolution = resolution_of(found, false).expect("a release runs it");
    assert_eq!(resolution.command, command.to_string_lossy());
    assert_eq!(resolution.source, HermesCommandSource::ManagedRuntime);

    for (from, source) in [
        (InstalledFrom::Override, HermesCommandSource::EnvOverride),
        (InstalledFrom::Bundled, HermesCommandSource::BundledRuntime),
        (InstalledFrom::Managed, HermesCommandSource::ManagedRuntime),
    ] {
        for debug in [false, true] {
            let found = Installed {
                command: command.clone(),
                from,
                layout: None,
            };
            let resolution = resolution_of(found, debug).expect("a full path");
            assert_eq!(resolution.command, command.to_string_lossy(), "{from:?}");
            assert_eq!(resolution.source, source);
        }
        let named = Installed {
            command: PathBuf::from("hermes"),
            from,
            layout: None,
        };
        let refused = resolution_of(named.clone(), false).expect_err("a release runs no name");
        assert_eq!(refused.code, REFUSED_CODE, "{from:?}");
        assert_eq!(refused.message, interpreter::missing().message);
        let kept = resolution_of(named, true).expect("a debug build's override");
        assert_eq!(kept.command, "hermes");
        assert_eq!(kept.source, source);
    }
}

// --- One install at a time (B2) --------------------------------------------

#[tokio::test]
async fn one_install_at_a_time_and_the_second_caller_finds_the_first_ones() {
    let (lock, installed, running, runs, overlapped) = (
        &tokio::sync::Mutex::new(()),
        &AtomicBool::new(false),
        &AtomicUsize::new(0),
        &AtomicUsize::new(0),
        &AtomicBool::new(false),
    );
    let turn = move || {
        managed_install::install_once(
            lock,
            move || {
                installed
                    .load(SeqCst)
                    .then_some("the first install's runtime")
            },
            move || async move {
                runs.fetch_add(1, SeqCst);
                if running.fetch_add(1, SeqCst) > 0 {
                    overlapped.store(true, SeqCst);
                }
                for _ in 0..16 {
                    tokio::task::yield_now().await;
                }
                installed.store(true, SeqCst);
                running.fetch_sub(1, SeqCst);
                Ok(())
            },
        )
    };
    let (first, second) = tokio::join!(turn(), turn());
    assert!(!overlapped.load(SeqCst), "two installs ran at once");
    assert_eq!(runs.load(SeqCst), 1, "the second caller installed again");
    let mut ran = 0;
    let mut found = 0;
    for outcome in [first, second] {
        match outcome {
            managed_install::InstallTurn::Ran(result) => {
                assert!(result.is_ok());
                ran += 1;
            }
            managed_install::InstallTurn::Installed(runtime) => {
                assert_eq!(runtime, "the first install's runtime");
                found += 1;
            }
        }
    }
    assert_eq!((ran, found), (1, 1));
}

// --- The managed runtime's own interpreter (M1) -----------------------------

/// The Unix installer builds the venv on a CPython of the runtime's own
/// folder, as the Windows one does: nothing of uv's or Python's setting
/// comes from the environment, uv finds and installs a CPython only in
/// `hermes-runtime/python`, and the install fails, before its marker, when
/// the venv's interpreter lies anywhere else.
#[test]
fn the_unix_installer_builds_the_venv_on_its_own_python() {
    let script = MANAGED_HERMES_INSTALL_SCRIPT;
    let at = |needle: &str| {
        script
            .find(needle)
            .unwrap_or_else(|| panic!("the script lacks {needle:?}"))
    };
    let own_dir = format!(
        r#"python_dir="$runtime_dir/{}""#,
        managed_install::PYTHON_DIR
    );
    let first_stage = at("run_stage venv\n");
    let unset = at(r#"unset "$inherited""#);
    let case = &script[at("for inherited in $(compgen -e); do")..unset];
    for pattern in [
        "UV_*",
        "PYTHON*",
        "VIRTUAL_ENV",
        "CONDA_PREFIX",
        "TERMUX_VERSION",
        "PREFIX",
    ] {
        assert!(case.contains(pattern), "{pattern} is inherited");
    }
    let mut last = unset;
    for setting in [
        own_dir.as_str(),
        "export UV_NO_CONFIG=1\n",
        "export UV_PYTHON_INSTALL_DIR=\"$python_dir\"\n",
        "export UV_PYTHON_PREFERENCE=only-managed\n",
        "export UV_PYTHON_INSTALL_BIN=0\n",
        "export UV_LINK_MODE=copy\n",
    ] {
        let found = at(setting);
        assert_eq!(script.matches(setting).count(), 1, "{setting}");
        assert!(found < first_stage, "{setting} comes after the first stage");
        if found > unset {
            assert!(found > last, "{setting} out of order");
            last = found;
        }
    }
    assert!(
        at(&own_dir) < unset,
        "the folder is named before the settings"
    );
    for setting in ["UV_PYTHON_INSTALL_DIR", "UV_PYTHON_PREFERENCE"] {
        assert_eq!(script.matches(setting).count(), 1, "{setting} is set again");
    }
    // No interpreter is named to uv or to the upstream installer.
    assert!(!script.contains("--python"));
    assert!(!script.contains("UV_PYTHON="));
    // The venv is checked as soon as it exists, and again just before the
    // marker, which is written last.
    assert!(script.contains("run_stage venv\ncheck_own_python\n"));
    let check = script.rfind("check_own_python\n").expect("the last check");
    let marker = at(r#"cat > "$runtime_dir/runtime.json""#);
    assert!(script[check..marker].trim() == "check_own_python");
    // What the check refuses is run, not read, by
    // `the_unix_installer_writes_its_marker_only_over_its_own_python`.
    // The Windows installer's interpreter folder is the same one.
    assert!(include_str!("managed_install.ps1").contains(&format!(
        r#"Join-Path $runtimeDir "{}""#,
        managed_install::PYTHON_DIR
    )));
}

/// The upstream installer, in place of `scripts/install.sh` in a tree
/// already extracted: its `venv` stage builds the venv on the interpreter
/// `STUB_BASE_PYTHON` names, as uv does (`venv/bin/python` a link to it,
/// `pyvenv.cfg`'s `home` its folder), and `python-deps` leaves the command.
/// No stage reaches the network.
#[cfg(unix)]
const STUB_UPSTREAM_INSTALLER: &str = r#"stage=""
while [ $# -gt 0 ]; do
  case "$1" in
    --stage) stage="$2"; shift 2 ;;
    *) shift ;;
  esac
done
case "$stage" in
  venv)
    mkdir -p "$HERMES_INSTALL_DIR/venv/bin"
    ln -sfn "$STUB_BASE_PYTHON" "$HERMES_INSTALL_DIR/venv/bin/python"
    printf 'home = %s\n' "$(dirname "$STUB_BASE_PYTHON")" > "$HERMES_INSTALL_DIR/venv/pyvenv.cfg"
    ;;
  python-deps)
    printf '#!/bin/sh\n' > "$HERMES_INSTALL_DIR/venv/bin/hermes"
    chmod +x "$HERMES_INSTALL_DIR/venv/bin/hermes"
    ;;
esac
echo "{\"ok\":true,\"stage\":\"$stage\"}"
"#;

/// What CPython reports, run from a venv, for the installer's probe: the
/// interpreter as invoked, and the prefix above `pyvenv.cfg`'s `home`. The
/// probe itself then runs on the host's Python, so its `realpath` and
/// `os.walk` follow the tree's real links.
#[cfg(unix)]
const CPYTHON_IN_A_VENV: &str = r#"import os, sys
invoked = os.path.abspath(sys.argv[1])
with open(os.path.join(os.path.dirname(os.path.dirname(invoked)), "pyvenv.cfg")) as cfg:
    home = next(line.split("=", 1)[1].strip() for line in cfg if line.startswith("home"))
sys.executable = invoked
sys.base_prefix = sys.base_exec_prefix = os.path.dirname(home)
assert sys.argv[2:4] == ["-I", "-c"], sys.argv
exec(compile(sys.argv[4], "<string>", "exec"), {"__name__": "__main__"})
"#;

/// The host's Python 3, followed to its binary, which runs
/// [`CPYTHON_IN_A_VENV`].
#[cfg(unix)]
fn host_python() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let candidates = std::env::split_paths(&path)
        .map(|dir| dir.join("python3"))
        .chain(["/usr/bin/python3", "/usr/local/bin/python3"].map(PathBuf::from));
    for candidate in candidates.filter(|candidate| candidate.is_file()) {
        let Ok(out) = std::process::Command::new(&candidate)
            .args([
                "-I",
                "-c",
                "import os, sys; print(os.path.realpath(sys.executable))",
            ])
            .stdin(Stdio::null())
            .output()
        else {
            continue;
        };
        let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !found.is_empty() {
            return PathBuf::from(found);
        }
    }
    panic!("this test needs a python3 to stand for the runtime's CPython");
}

/// A CPython tree at `prefix` whose interpreter is a stand-in: `bin/python3.11`
/// (with `bin/python3`, a link beside it, as uv's trees have) and
/// `lib/python3.11/os.py`. Its interpreter's path.
#[cfg(unix)]
fn stand_in_cpython(prefix: &Path, host: &Path, emulation: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = prefix.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let lib = prefix.join("lib").join("python3.11");
    std::fs::create_dir_all(&lib).expect("lib");
    std::fs::write(lib.join("os.py"), "").expect("os.py");
    let quote = |path: &Path| {
        let text = path.to_string_lossy().into_owned();
        assert!(!text.contains('\''), "{text}");
        format!("'{text}'")
    };
    let python = bin.join("python3.11");
    std::fs::write(
        &python,
        format!(
            "#!/bin/sh\nexec {} -I {} \"$0\" \"$@\"\n",
            quote(host),
            quote(emulation)
        ),
    )
    .expect("interpreter");
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::os::unix::fs::symlink("python3.11", bin.join("python3")).expect("python3");
    python
}

/// Where the venv's interpreter comes from, in one run of the installer.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VenvBase {
    /// A CPython in `hermes-runtime/python`, the data folder reached
    /// through a link (on macOS the temporary folder is one too).
    Own,
    /// A CPython outside the runtime.
    Outside,
    /// `hermes-runtime/python` is itself a link to a folder outside that
    /// holds a CPython.
    LinkedFolder,
    /// A CPython in `hermes-runtime/python`, its standard library a link
    /// to the one of a CPython outside.
    LinkedStdlib,
}

/// Runs the real `managed_install.sh`, as `install_managed_hermes_runtime_unix`
/// runs it, over a tree already extracted (no download), its upstream
/// installer [`STUB_UPSTREAM_INSTALLER`]. Its exit status, the marker it
/// wrote, if any, and its log.
#[cfg(unix)]
fn run_the_unix_installer(base: VenvBase) -> (bool, Option<String>, String) {
    let scratch = tempfile::tempdir().expect("tempdir");
    let root = scratch.path();
    let host = host_python();
    let emulation = root.join("cpython-in-a-venv.py");
    std::fs::write(&emulation, CPYTHON_IN_A_VENV).expect("emulation");

    let data = root.join("Application Support");
    std::fs::create_dir_all(&data).expect("data");
    let reached = if base == VenvBase::Own {
        let link = root.join("data through a link");
        std::os::unix::fs::symlink(&data, &link).expect("data link");
        link
    } else {
        data
    };
    let runtime_dir = reached.join("hermes-runtime");
    let install_dir = runtime_dir.join("hermes-agent");
    let hermes_home = root.join("hermes-home");
    std::fs::create_dir_all(install_dir.join("scripts")).expect("tree");
    std::fs::write(install_dir.join("pyproject.toml"), "").expect("pyproject");
    std::fs::write(
        install_dir.join("scripts").join("install.sh"),
        STUB_UPSTREAM_INSTALLER,
    )
    .expect("upstream");

    let cpython = "cpython-3.11-stand-in";
    let python_dir = runtime_dir.join(managed_install::PYTHON_DIR);
    let outside = root.join("outside");
    let outside_python = stand_in_cpython(&outside.join(cpython), &host, &emulation);
    let base_python = match base {
        VenvBase::Outside => outside_python,
        VenvBase::LinkedFolder => {
            std::os::unix::fs::symlink(&outside, &python_dir).expect("linked folder");
            python_dir.join(cpython).join("bin").join("python3.11")
        }
        VenvBase::Own | VenvBase::LinkedStdlib => {
            let own = stand_in_cpython(&python_dir.join(cpython), &host, &emulation);
            if base == VenvBase::LinkedStdlib {
                let stdlib = python_dir.join(cpython).join("lib").join("python3.11");
                std::fs::remove_dir_all(&stdlib).expect("own stdlib");
                std::os::unix::fs::symlink(
                    outside.join(cpython).join("lib").join("python3.11"),
                    &stdlib,
                )
                .expect("linked stdlib");
            }
            own
        }
    };

    let out = std::process::Command::new("/bin/bash")
        .arg("-c")
        .arg(MANAGED_HERMES_INSTALL_SCRIPT)
        .env("JUNE_HERMES_RUNTIME_DIR", &runtime_dir)
        .env("JUNE_HERMES_INSTALL_DIR", &install_dir)
        .env("JUNE_HERMES_HOME", &hermes_home)
        .env("JUNE_HERMES_INSTALL_COMMIT", HERMES_AGENT_INSTALL_COMMIT)
        .env("JUNE_HERMES_PATCHES", HERMES_MANAGED_PATCHES)
        .env("JUNE_HERMES_SOURCE_TARBALL_URL", HERMES_SOURCE_TARBALL_URL)
        .env(
            "JUNE_HERMES_SOURCE_TARBALL_SHA256",
            HERMES_SOURCE_TARBALL_SHA256,
        )
        .env("HERMES_HOME", &hermes_home)
        .env("HERMES_INSTALL_DIR", &install_dir)
        .env("UV_NO_CONFIG", "1")
        .env("STUB_BASE_PYTHON", &base_python)
        .stdin(Stdio::null())
        .output()
        .expect("the installer runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        install_dir
            .join("venv")
            .join("bin")
            .join("python")
            .symlink_metadata()
            .is_ok(),
        "{base:?}: the venv stage did not run: {log}"
    );
    (
        out.status.success(),
        std::fs::read_to_string(runtime_dir.join(managed_install::MARKER)).ok(),
        log,
    )
}

/// The installer's check before its marker, run: over a venv built on the
/// runtime's own CPython it writes its marker; over a venv built on a
/// Python outside, through a linked `hermes-runtime/python`, or with a
/// standard library linked from outside, it fails and writes none.
#[cfg(unix)]
#[test]
fn the_unix_installer_writes_its_marker_only_over_its_own_python() {
    let (succeeded, marker, log) = run_the_unix_installer(VenvBase::Own);
    assert!(succeeded, "its own Python was refused: {log}");
    let marker = marker.expect("the marker");
    assert!(
        marker.contains(&format!(r#""patches":"{HERMES_MANAGED_PATCHES}""#)),
        "{marker}"
    );
    for base in [
        VenvBase::Outside,
        VenvBase::LinkedFolder,
        VenvBase::LinkedStdlib,
    ] {
        let (succeeded, marker, log) = run_the_unix_installer(base);
        assert!(!succeeded, "{base:?}: the install succeeded: {log}");
        assert!(marker.is_none(), "{base:?}: the marker was written: {log}");
        assert!(
            log.contains("The runtime's Python lies outside"),
            "{base:?}: {log}"
        );
    }
}

// --- The source guard (B3) ---------------------------------------------------

/// The crate's Rust sources, test files left out, and each file's text cut
/// before its `#[cfg(test)] mod tests` block.
fn production_sources() -> Vec<(PathBuf, String)> {
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "tests") {
                    rust_files(&path, out);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && !path.to_string_lossy().ends_with("tests.rs")
            {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 100, "{} files", files.len());
    files
        .into_iter()
        .map(|file| {
            let text = std::fs::read_to_string(&file).expect("source");
            let production = text
                .split("#[cfg(test)]\nmod tests {")
                .next()
                .expect("text")
                .to_string();
            (
                file.strip_prefix(&root).unwrap_or(&file).to_path_buf(),
                production,
            )
        })
        .collect()
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The expression given to `command:` from `at`, up to its comma.
fn command_expression(text: &str, at: usize) -> &str {
    let start = at + text[at..].find("command:").expect("a command field") + "command:".len();
    let mut depth = 0i32;
    for (offset, c) in text[start..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return &text[start..start + offset],
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => return &text[start..start + offset],
            _ => {}
        }
    }
    &text[start..]
}

/// Every `HermesCommandResolution` the crate builds takes its command from
/// one of these named expressions, and nothing else: the path a runtime was
/// found at (`resolution_of`), the managed install's command
/// (`after_install`), and, in the debug branch of
/// `fallback_without_an_installed_runtime` only, the person's own Hermes
/// and a `hermes` of the `PATH`. A new way to build a command, whatever it
/// is labelled, fails here until it is named. What `resolution_of` does
/// with a name the `PATH` would resolve is run, not read, by
/// `a_found_runtime_runs_by_the_path_it_was_found_at`.
#[test]
fn a_release_command_is_always_a_path() {
    let mut built = Vec::new();
    for (file, text) in production_sources() {
        let text = squeeze(&text);
        // The debug branch of the fallback: past the release's refusal.
        let debug_branch = text
            .find("fnfallback_without_an_installed_runtime(")
            .map(|start| {
                let refused = start
                    + text[start..]
                        .find("returnErr(no_installed_runtime());}")
                        .expect("the release refuses first");
                let end = start
                    + text[start..]
                        .find("fnno_installed_runtime()")
                        .expect("next");
                refused..end
            });
        for (at, _) in text.match_indices("HermesCommandResolution{") {
            let before = &text[..at];
            if before.ends_with("struct") || before.ends_with("->") {
                continue;
            }
            let expression = command_expression(&text, at);
            let in_debug = debug_branch
                .as_ref()
                .is_some_and(|range| range.contains(&at));
            built.push((
                file.to_string_lossy().replace('\\', "/"),
                expression.to_string(),
                in_debug,
            ));
        }
    }
    built.sort();
    let named = |file: &str, expression: &str, in_debug: bool| {
        (file.to_string(), expression.to_string(), in_debug)
    };
    let mut expected = vec![
        named(
            "hermes_bridge/managed_install.rs",
            "found.command.to_string_lossy().into_owned()",
            false,
        ),
        named(
            "hermes_bridge/managed_install.rs",
            "managed_command.to_string_lossy().into_owned()",
            false,
        ),
        named(
            "hermes_bridge/managed_install.rs",
            "command.to_string_lossy().into_owned()",
            true,
        ),
        named(
            "hermes_bridge/managed_install.rs",
            r#""hermes".to_string()"#,
            true,
        ),
    ];
    expected.sort();
    assert_eq!(
        built, expected,
        "a command built from an expression this guard does not name"
    );
}

/// Wherever the crate runs a managed install script, the function returns
/// the outcome of that installer's own exit status: a failed installer is
/// never an install that succeeded.
#[test]
fn every_managed_installer_answers_with_its_exit_status() {
    let mut installers = 0;
    for (file, text) in production_sources() {
        for (at, _) in text.match_indices("MANAGED_HERMES_INSTALL_SCRIPT") {
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let line = text[line_start..].lines().next().unwrap_or("").trim_start();
            if line.starts_with("const ") || line.starts_with("//") {
                continue;
            }
            installers += 1;
            let end = at
                + text[at..]
                    .find("\n}\n")
                    .unwrap_or_else(|| panic!("{}: the end of the installer", file.display()));
            let body = squeeze(&text[at..end]);
            let status = body
                .rfind(".status()")
                .unwrap_or_else(|| panic!("{}: the installer is not waited for", file.display()));
            let after = &body[status..];
            assert!(
                after.ends_with(
                    r#"managed_install::install_outcome(status.success(),hermes_venv_command(&install_dir.join("venv")).exists(),&install_log,)"#
                ),
                "{}: the installer's status is not its answer: {after}",
                file.display()
            );
            assert!(!after.contains("return"), "{}: {after}", file.display());
        }
    }
    assert_eq!(installers, 2, "the Unix and the Windows installers");
}

/// The launch hands the build's answer and the install's own result on: one
/// call of the fallback, with `cfg!(debug_assertions)`, after the managed
/// runtime was refused with the result the install gave, and both calls of
/// `resolution_of` with the same; in the fallback a release returns before
/// anything is looked for. Each form is counted in every production file
/// of the crate: the calls are the launch's (`hermes_bridge.rs`), the
/// definitions the managed install's, and no other file names the person's
/// own Hermes or the `PATH` fallback, which the managed install names once
/// each, in the fallback's debug branch.
#[test]
fn the_launch_lets_the_build_decide_the_fallback() {
    const BRIDGE: &str = "hermes_bridge.rs";
    const INSTALL: &str = "hermes_bridge/managed_install.rs";
    let sources: Vec<(String, String)> = production_sources()
        .into_iter()
        .map(|(file, text)| (file.to_string_lossy().replace('\\', "/"), squeeze(&text)))
        .collect();
    let text_of = |wanted: &str| {
        sources
            .iter()
            .find(|(file, _)| file == wanted)
            .map(|(_, text)| text.as_str())
            .expect("a production file")
    };
    for (form, expected) in [
        (
            "managed_install::InstallTurn::Ran(installed)=>installed,};matchmanaged_install::after_install(installed,&managed_command,managed_command.exists()){Ok(managed)=>Ok(managed),Err(install_error)=>managed_install::fallback_without_an_installed_runtime(install_error,cfg!(debug_assertions),user_local_hermes_command,),}",
            vec![(BRIDGE, 1)],
        ),
        (
            "fallback_without_an_installed_runtime(",
            vec![(BRIDGE, 1), (INSTALL, 1)],
        ),
        ("managed_install::after_install(", vec![(BRIDGE, 1)]),
        ("resolution_of(", vec![(BRIDGE, 2), (INSTALL, 1)]),
        (
            "returnmanaged_install::resolution_of(found,cfg!(debug_assertions))",
            vec![(BRIDGE, 2)],
        ),
        ("user_local_hermes_command", vec![(BRIDGE, 2)]),
        ("UserLocalFallback", vec![(BRIDGE, 1), (INSTALL, 1)]),
        ("PathFallback", vec![(BRIDGE, 1), (INSTALL, 1)]),
        ("HermesCommandSource::UserLocalFallback", vec![(INSTALL, 1)]),
        ("HermesCommandSource::PathFallback", vec![(INSTALL, 1)]),
    ] {
        let mut found: Vec<(&str, usize)> = sources
            .iter()
            .map(|(file, text)| (file.as_str(), text.matches(form).count()))
            .filter(|(_, count)| *count > 0)
            .collect();
        found.sort();
        assert_eq!(found, expected, "{form}");
    }
    let body = text_of(INSTALL)
        .split("fnfallback_without_an_installed_runtime(")
        .nth(1)
        .expect("definition");
    let body = &body[..body
        .find("fnno_installed_runtime()")
        .expect("the next function")];
    let refused = body
        .find("if!debug{")
        .expect("the release branch opens the function");
    let returned = body
        .find("returnErr(no_installed_runtime());}")
        .expect("the release refuses");
    let looked = body.find("user_local()").expect("the debug fallback");
    assert!(refused < returned && returned < looked, "{body}");
    assert!(!body[refused..returned].contains("user_local"));
    assert!(!body[refused..returned].contains("Ok("));
    for source in ["UserLocalFallback", "PathFallback"] {
        assert!(body[returned..].contains(source), "{source}: {body}");
    }
}
