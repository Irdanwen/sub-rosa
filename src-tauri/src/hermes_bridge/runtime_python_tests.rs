//! The interpreter of the MCP servers, on the bundle's real layout (suivi
//! `hermes_python_command`, 2026-12-01). The bundle's launcher
//! (`native/hermes/bin/hermes`, `bin\hermes.exe` on Windows) has no
//! interpreter beside it: `release.yml` runs `bundle-hermes-runtime.sh`
//! (`-windows.ps1`), whose launcher execs `python/current/bin/python3.11`
//! (`python\current\python.exe`) and which deletes `hermes-agent/venv/bin`.
//! A lookup beside the command alone fell back to the `PATH`'s `python3`
//! in the shipped app, which has none of the runtime's packages.

use std::path::{Path, PathBuf};

use crate::hermes_bridge::{default_python_command, hermes_python_command};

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

#[test]
fn the_shipped_bundle_runs_its_mcp_servers_on_its_embedded_python() {
    let resources = tempfile::tempdir().expect("resources");
    let (command, python) = shipped_bundle(resources.path());
    let chosen = hermes_python_command(&command.to_string_lossy());
    assert_eq!(
        Path::new(&chosen),
        python,
        "the launcher has no interpreter beside it: the bundle's own must be named, not the PATH's"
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

#[test]
fn a_launcher_whose_embedded_python_is_missing_falls_back_to_the_path() {
    let resources = tempfile::tempdir().expect("resources");
    let (command, python) = shipped_bundle(resources.path());
    std::fs::remove_file(&python).expect("remove");
    let chosen = hermes_python_command(&command.to_string_lossy());
    assert_eq!(chosen, default_python_command());
}

#[test]
fn a_command_on_the_path_still_gets_the_path_python() {
    assert_eq!(hermes_python_command("hermes"), default_python_command());
}
