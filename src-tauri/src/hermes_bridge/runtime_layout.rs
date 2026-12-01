//! Where a Hermes runtime keeps its command, its interpreter and its source
//! (lot C8.5, fifth pass, E1): one place for the app that launches the
//! runtime and for whatever asks that same runtime a question.
//!
//! Two layouts exist on disk:
//! - **the bundle's launcher** (`scripts/bundle-hermes-runtime.sh`, and
//!   `bundle-hermes-runtime-windows.ps1` on Windows): `bin/hermes` (a sh
//!   script; `bin/hermes.exe` on Windows) execs
//!   `python/current/bin/python3.11` (`python/current/python.exe`), the
//!   source in `hermes-agent/`. The script removes `hermes-agent/venv/bin`
//!   on purpose, so no interpreter sits beside the command;
//! - **a virtual environment** inside the source (the managed install, a
//!   developer's checkout): `<source>/venv/bin/hermes` with `python3`
//!   beside it (`venv\Scripts\hermes.exe` and `python.exe`).
//!
//! The fourth pass looked for the interpreter beside the command, which
//! only a venv has: in the app as shipped, no runtime was ever found. The
//! lesson: a test that does not go through the product's real layout
//! proves nothing for the product.

use std::path::{Path, PathBuf};

/// A runtime on disk: the command the app runs, the interpreter that runs
/// it, and its source (the folder that holds `agent/prompt_builder.py`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuntimeLayout {
    pub(crate) command: PathBuf,
    pub(crate) python: PathBuf,
    pub(crate) source: PathBuf,
}

/// The bundle's launcher layout under `root` (`native/hermes`), its
/// command at `command`.
pub(crate) fn launcher(root: &Path, command: PathBuf) -> RuntimeLayout {
    let current = root.join("python").join("current");
    let python = if cfg!(target_os = "windows") {
        current.join("python.exe")
    } else {
        current.join("bin").join("python3.11")
    };
    RuntimeLayout {
        command,
        python,
        source: root.join("hermes-agent"),
    }
}

/// A virtual environment inside `source`: `venv/bin/hermes` and its
/// `python3` (`venv\Scripts\hermes.exe` and `python.exe`).
pub(crate) fn venv(source: &Path) -> RuntimeLayout {
    let (bin, hermes, python) = if cfg!(target_os = "windows") {
        (
            source.join("venv").join("Scripts"),
            "hermes.exe",
            "python.exe",
        )
    } else {
        (source.join("venv").join("bin"), "hermes", "python3")
    };
    RuntimeLayout {
        command: bin.join(hermes),
        python: bin.join(python),
        source: source.to_path_buf(),
    }
}

/// The bundled runtime's candidates under the app's resources, in the
/// order the app tries them: a venv's script first, then the launcher.
pub(crate) fn bundled(resource_dir: &Path) -> Vec<RuntimeLayout> {
    let root = resource_dir.join("native").join("hermes");
    let mut out = vec![venv(&root.join("hermes-agent"))];
    if cfg!(target_os = "windows") {
        out.push(launcher(&root, root.join("bin").join("hermes.exe")));
        out.push(launcher(&root, root.join("hermes.exe")));
    } else {
        out.push(launcher(&root, root.join("bin").join("hermes")));
    }
    out
}

/// The runtime the app installs in its data folder (`hermes-runtime`): a
/// venv inside its source.
pub(crate) fn managed(runtime_dir: &Path) -> RuntimeLayout {
    venv(&runtime_dir.join("hermes-agent"))
}

/// The layout `command` belongs to, read from its path alone: a venv's
/// script (`<source>/venv/bin/hermes`), or a bundle's launcher
/// (`<root>/bin/hermes` beside `<root>/hermes-agent`). `None` for anything
/// else (a `hermes` on the `PATH`, a wrapper): Sub Rosa cannot tell its
/// interpreter.
pub(crate) fn of_command(command: &Path) -> Option<RuntimeLayout> {
    let bin = command.parent()?;
    let up = bin.parent()?;
    let venv_bin = if cfg!(target_os = "windows") {
        "Scripts"
    } else {
        "bin"
    };
    if bin.file_name()? == venv_bin && up.file_name()? == "venv" {
        let layout = venv(up.parent()?);
        return (layout.command == command).then_some(layout);
    }
    // A launcher: `<root>/bin/hermes` (or, on Windows, `<root>/hermes.exe`
    // too), its root holding the bundle's source.
    let name = command.file_name()?;
    let launcher_name = if cfg!(target_os = "windows") {
        "hermes.exe"
    } else {
        "hermes"
    };
    if name != launcher_name {
        return None;
    }
    let root = if bin.file_name()? == "bin" {
        up
    } else if cfg!(target_os = "windows") {
        bin
    } else {
        return None;
    };
    root.join("hermes-agent")
        .is_dir()
        .then(|| launcher(root, command.to_path_buf()))
}

/// The interpreter that runs `command`'s MCP servers (the runtime's own,
/// never the `PATH`'s): the layout's, when `command` is a known layout and
/// its interpreter exists (the bundle's launcher has none beside it, its
/// Python is `python/current/...`), else one beside the command (a venv, a
/// developer's checkout). `None` when there is none: the caller falls back.
pub(crate) fn python_of(command: &Path) -> Option<PathBuf> {
    if let Some(layout) = of_command(command) {
        if layout.python.exists() {
            return Some(layout.python);
        }
    }
    let parent = command
        .parent()
        .filter(|path| !path.as_os_str().is_empty())?;
    let candidates = if cfg!(target_os = "windows") {
        ["python.exe", "python"]
    } else {
        ["python3", "python"]
    };
    candidates
        .into_iter()
        .map(|candidate| parent.join(candidate))
        .find(|path| path.exists())
}

/// Where the runtime the app runs now comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstalledFrom {
    /// `JUNE_HERMES_COMMAND`, the developer's override.
    Override,
    /// The runtime shipped in the app's resources.
    Bundled,
    /// The runtime the app installed in its data folder, at the pin.
    Managed,
}

/// The runtime the app runs now: its command, where it comes from, and
/// its layout when Sub Rosa knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    pub(crate) command: PathBuf,
    pub(crate) from: InstalledFrom,
    pub(crate) layout: Option<RuntimeLayout>,
}

/// The runtime the app would run now, as it stands, and never installs
/// nor updates anything: `override_command` (the trimmed
/// `JUNE_HERMES_COMMAND`, when not empty), else the first bundled
/// candidate whose command exists under `resource_dir`, else the managed
/// runtime of `data_dir` when its command exists and it is the pinned
/// version. What `resolve_hermes_command` launches before it installs, and
/// what the learned rules ask (lot C8.5, fifth pass, E1).
pub(crate) fn installed_at(
    override_command: Option<&str>,
    resource_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Option<Installed> {
    if let Some(command) = override_command
        .map(str::trim)
        .filter(|command| !command.is_empty())
    {
        let command = PathBuf::from(command);
        return Some(Installed {
            layout: of_command(&command),
            command,
            from: InstalledFrom::Override,
        });
    }
    if let Some(found) = resource_dir.and_then(|resources| {
        bundled(resources)
            .into_iter()
            .find(|layout| layout.command.exists())
    }) {
        return Some(Installed {
            command: found.command.clone(),
            from: InstalledFrom::Bundled,
            layout: Some(found),
        });
    }
    let runtime_dir = data_dir?.join("hermes-runtime");
    let layout = managed(&runtime_dir);
    (layout.command.exists() && super::headless::runtime_current(&runtime_dir)).then(|| Installed {
        command: layout.command.clone(),
        from: InstalledFrom::Managed,
        layout: Some(layout),
    })
}

#[cfg(test)]
#[path = "runtime_python_tests.rs"]
mod runtime_python_tests;
