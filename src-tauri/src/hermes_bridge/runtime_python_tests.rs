//! The interpreter of the MCP servers, on the bundle's real layout (suivi
//! `hermes_python_command`, 2026-12-01). The bundle's launcher
//! (`native/hermes/bin/hermes`, `bin\hermes.exe` on Windows) has no
//! interpreter beside it: `release.yml` runs `bundle-hermes-runtime.sh`
//! (`-windows.ps1`), whose launcher execs `python/current/bin/python3.11`
//! (`python\current\python.exe`) and which deletes `hermes-agent/venv/bin`.
//! A lookup beside the command alone fell back to the `PATH`'s `python3`
//! in the shipped app, which has none of the runtime's packages.
//!
//! Since the merge of 1.97.4 the resolver is `interpreter.rs`, which fails
//! closed in a release instead of falling back: the two tests that pinned
//! the old fallback now pin the refusal (same fixtures), and the Code
//! mode's own callers are held to it too.

use std::path::{Path, PathBuf};

use crate::hermes_bridge::hermes_python_command;
use crate::hermes_bridge::interpreter::{self, Platform};

fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, "").expect("file");
}

/// The tree `release.yml` ships under `Resources/native/hermes`, for the
/// platform this test runs on: the launcher, the standalone CPython, the
/// source with its venv (no `bin`/`Scripts` beside the launcher).
/// Returns (launcher command, the interpreter the launcher itself execs).
fn shipped_bundle(resources: &Path) -> (PathBuf, PathBuf) {
    let root = resources.join("native").join("hermes");
    std::fs::create_dir_all(root.join("hermes-agent").join("venv").join("lib")).expect("source");
    touch(&root.join("hermes-agent").join("venv").join("pyvenv.cfg"));
    touch(
        &root
            .join("hermes-agent")
            .join("agent")
            .join("prompt_builder.py"),
    );
    if cfg!(target_os = "windows") {
        let command = root.join("bin").join("hermes.exe");
        let python = root.join("python").join("current").join("python.exe");
        touch(&command);
        touch(&python);
        (command, python)
    } else {
        let command = root.join("bin").join("hermes");
        let python = root
            .join("python")
            .join("current")
            .join("bin")
            .join("python3.11");
        touch(&command);
        touch(&python);
        // The bundle script deletes every symlink of python/current/bin.
        (command, python)
    }
}

/// What a release resolves for `command` (no explicit choice honoured).
fn released(command: &str) -> Result<PathBuf, crate::domain::types::AppError> {
    interpreter::resolve(command, Platform::HOST, None, false)
}

#[test]
fn the_shipped_bundle_runs_its_mcp_servers_on_its_embedded_python() {
    let resources = tempfile::tempdir().expect("resources");
    let (command, python) = shipped_bundle(resources.path());
    let chosen =
        hermes_python_command(&command.to_string_lossy()).expect("the bundle's interpreter");
    assert_eq!(
        Path::new(&chosen),
        python,
        "the launcher has no interpreter beside it: the bundle's own must be named, not the PATH's"
    );
    assert_eq!(
        released(&command.to_string_lossy()).expect("release"),
        python
    );
}

#[test]
fn the_shipped_bundle_has_no_interpreter_beside_its_launcher() {
    // Guards the fixture itself: if a `python3` appeared in `bin`, the
    // test above would pass for the wrong reason.
    let resources = tempfile::tempdir().expect("resources");
    let (command, _) = shipped_bundle(resources.path());
    let bin = command.parent().expect("bin");
    for name in ["python3", "python", "python.exe"] {
        assert!(!bin.join(name).exists(), "{name} beside the launcher");
    }
}

/// Was `..._falls_back_to_the_path` before 1.97.4: the `PATH`'s `python3`
/// is the defect itself (no runtime packages, an install prompt on a Mac
/// without the developer tools), so a release now refuses.
#[test]
fn a_launcher_whose_embedded_python_is_missing_fails_closed() {
    let resources = tempfile::tempdir().expect("resources");
    let (command, python) = shipped_bundle(resources.path());
    std::fs::remove_file(&python).expect("remove");
    let error = released(&command.to_string_lossy()).expect_err("never the PATH's");
    assert_eq!(error.code, "hermes_python_missing");
}

/// Was `a_command_on_the_path_still_gets_the_path_python` before 1.97.4.
#[test]
fn a_command_on_the_path_fails_closed_in_a_release() {
    let error = released("hermes").expect_err("never the PATH's");
    assert_eq!(error.code, "hermes_python_missing");
}

/// Restored from before 1.97.4 (main removed it with its fallback): a venv
/// whose only interpreter is `python` (`python.exe`) beside its script,
/// through the function every caller uses.
#[test]
fn hermes_python_command_prefers_the_runtime_venv_python() {
    let home = tempfile::tempdir().expect("tempdir");
    let bin = home
        .path()
        .join("venv")
        .join(if cfg!(target_os = "windows") {
            "Scripts"
        } else {
            "bin"
        });
    std::fs::create_dir_all(&bin).expect("bin");
    let hermes = bin.join(if cfg!(target_os = "windows") {
        "hermes.exe"
    } else {
        "hermes"
    });
    let python = bin.join(if cfg!(target_os = "windows") {
        "python.exe"
    } else {
        "python"
    });
    std::fs::write(&hermes, "").expect("hermes");
    std::fs::write(&python, "").expect("python");

    assert_eq!(
        hermes_python_command(&hermes.to_string_lossy()).expect("the venv's"),
        python.to_string_lossy()
    );
}

/// The Code mode's callers (a Code run's tools and checks, its give back,
/// the CLI's runtime) take the resolved interpreter or stop: none of them
/// may turn the refusal back into a fallback. Read from the source, as
/// `interpreter`'s guard reads the app's four servers and `admin_once`.
#[test]
fn the_code_modes_callers_take_the_interpreter_or_stop() {
    for (name, source, calls) in [
        ("code_runtime.rs", include_str!("code_runtime.rs"), 2),
        ("headless.rs", include_str!("headless.rs"), 1),
    ] {
        assert_eq!(
            source.matches("hermes_python_command(").count(),
            calls,
            "{name}"
        );
        let propagated = source.matches("hermes_python_command(&command)?)").count()
            + source
                .matches("hermes_python_command(&command.to_string_lossy())?;")
                .count();
        assert_eq!(propagated, calls, "{name}: every call ends in `?`");
        assert!(!source.contains("default_python_command"), "{name}");
    }
}
