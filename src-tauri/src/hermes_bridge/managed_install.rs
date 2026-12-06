//! The managed runtime's install, the parts that decide (ADR-0006, addendum
//! 2026-12-06, "a runtime the app did not install"): one install at a time,
//! a marker that certifies only the install that wrote it, and what an
//! install's outcome lets the launch run, with the runtime a release may
//! run and what it refuses. The installers themselves (a script per
//! platform, `managed_install.sh` and `managed_install.ps1`) stay in
//! `hermes_bridge.rs`; each hands its exit status to [`install_outcome`].

use std::{
    future::Future,
    path::{Path, PathBuf},
};

use super::{runtime_layout, HermesCommandResolution, HermesCommandSource};
use crate::domain::types::AppError;

/// The folder of the runtime's own CPython, beside its source
/// (`$runtime_dir/python` in both installers).
pub(super) const PYTHON_DIR: &str = "python";

/// The marker an install writes last, once every stage succeeded.
pub(super) const MARKER: &str = "runtime.json";

/// One managed install at a time in this process: the chat, Code mode, the
/// debug TUI and both homes install into the one `hermes-runtime`, and two
/// installers there would remove and rebuild each other's tree.
pub(super) static INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What a turn at the install found once it held the lock.
pub(super) enum InstallTurn<T> {
    /// A runtime was installed by the time the lock was taken (by the
    /// install another caller was running): nothing ran.
    Installed(T),
    /// No runtime was there, and this caller's install ran.
    Ran(Result<(), AppError>),
}

/// Runs `install` under `lock`, unless `installed`, asked again once the
/// lock is held, finds a runtime: a second caller then gets the first
/// one's runtime instead of a second install over it.
pub(super) async fn install_once<T, Fut>(
    lock: &tokio::sync::Mutex<()>,
    installed: impl Fn() -> Option<T>,
    install: impl FnOnce() -> Fut,
) -> InstallTurn<T>
where
    Fut: Future<Output = Result<(), AppError>>,
{
    let _held = lock.lock().await;
    if let Some(found) = installed() {
        return InstallTurn::Installed(found);
    }
    InstallTurn::Ran(install().await)
}

/// Readies `runtime_dir` for its installer. A tree not at the pin is removed
/// with its interpreter, and the marker always is: from here until the
/// installer writes a new one, `runtime_layout::installed_at` takes nothing
/// from this folder, so a reinstall that fails halfway leaves no tree that
/// an older marker would vouch for. An interpreter folder that is a link,
/// at the pin or not, is never the runtime's own (the installer's check
/// fails on it): the link goes, never what it points to, and the installer
/// puts a CPython of its own there.
pub(super) fn prepare_reinstall(runtime_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(runtime_dir)?;
    let python = runtime_dir.join(PYTHON_DIR);
    if python
        .symlink_metadata()
        .is_ok_and(|found| found.file_type().is_symlink())
    {
        // A link to a folder is a file on Unix and a folder on Windows.
        std::fs::remove_file(&python).or_else(|_| std::fs::remove_dir(&python))?;
    }
    if !super::headless::runtime_current(runtime_dir) {
        for stale in [
            runtime_dir.join("hermes-agent"),
            runtime_dir.join(PYTHON_DIR),
        ] {
            if stale.exists() {
                std::fs::remove_dir_all(&stale)?;
            }
        }
    }
    match std::fs::remove_file(runtime_dir.join(MARKER)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Whether an install succeeded: its installer exited 0 and the command it
/// builds exists. Anything else fails, naming the install's log.
pub(super) fn install_outcome(
    installer_succeeded: bool,
    command_created: bool,
    install_log: &Path,
) -> Result<(), AppError> {
    if !installer_succeeded {
        return Err(AppError::new(
            "hermes_runtime_install_failed",
            format!(
                "Could not set up the built-in agent runtime. Install log: {}.",
                install_log.display()
            ),
        ));
    }
    if !command_created {
        return Err(AppError::new(
            "hermes_runtime_install_failed",
            format!(
                "Agent runtime setup completed but its command was not created. Install log: {}.",
                install_log.display()
            ),
        ));
    }
    Ok(())
}

/// What the launch runs after the managed install: its command, by its full
/// path, only when the install succeeded and the command is there. Else
/// nothing, with the install's error if it failed, for
/// `fallback_without_an_installed_runtime` to decide.
pub(super) fn after_install(
    installed: Result<(), AppError>,
    managed_command: &Path,
    command_exists: bool,
) -> Result<HermesCommandResolution, Option<AppError>> {
    match installed {
        Ok(()) if command_exists => Ok(HermesCommandResolution {
            command: managed_command.to_string_lossy().into_owned(),
            source: HermesCommandSource::ManagedRuntime,
        }),
        Ok(()) => Err(None),
        Err(error) => Err(Some(error)),
    }
}

/// The command of a runtime `runtime_layout::installed_at` found: the
/// override, the bundle, or the managed runtime at the pin, by the path it
/// was found at. A release refuses a command that is not a full path, a
/// name the `PATH` would resolve; only a debug build's override may be one.
pub(super) fn resolution_of(
    found: runtime_layout::Installed,
    debug: bool,
) -> Result<HermesCommandResolution, AppError> {
    let resolution = HermesCommandResolution {
        command: found.command.to_string_lossy().into_owned(),
        source: match found.from {
            runtime_layout::InstalledFrom::Override => HermesCommandSource::EnvOverride,
            runtime_layout::InstalledFrom::Bundled => HermesCommandSource::BundledRuntime,
            runtime_layout::InstalledFrom::Managed => HermesCommandSource::ManagedRuntime,
        },
    };
    if debug || Path::new(&resolution.command).is_absolute() {
        Ok(resolution)
    } else {
        Err(no_installed_runtime())
    }
}

/// What the app runs when it has no bundled runtime and its managed install
/// left none (ADR-0006, addendum 2026-12-06, "a runtime the app did not
/// install"). `install_error` is the install's failure, if it failed.
///
/// A debug build keeps the developer's fallbacks: a Hermes of the person's
/// own (`~/.hermes/hermes-agent/venv`, `~/.local/bin`, read by
/// `user_local`), else the install's error, else a `hermes` of the `PATH`.
/// A release runs only a runtime it carries in its bundle or installed
/// itself, so it refuses here: those folders and the `PATH` are anyone's in
/// the session to write, and what the app starts there would run under the
/// permissions macOS granted the app. `user_local` is then never called.
pub(super) fn fallback_without_an_installed_runtime(
    install_error: Option<AppError>,
    debug: bool,
    user_local: impl FnOnce() -> Option<PathBuf>,
) -> Result<HermesCommandResolution, AppError> {
    if !debug {
        if let Some(error) = &install_error {
            eprintln!(
                "hermes: the managed runtime could not be installed, and a release runs no other: {}",
                error.message
            );
        }
        return Err(no_installed_runtime());
    }
    if let Some(command) = user_local() {
        if let Some(error) = &install_error {
            eprintln!(
                "failed to install June-managed Hermes runtime; using existing user-local Hermes fallback: {}",
                error.message
            );
        }
        return Ok(HermesCommandResolution {
            command: command.to_string_lossy().into_owned(),
            source: HermesCommandSource::UserLocalFallback,
        });
    }
    if let Some(error) = install_error {
        return Err(error);
    }
    Ok(HermesCommandResolution {
        command: "hermes".to_string(),
        source: HermesCommandSource::PathFallback,
    })
}

/// What a person reads when a release has no runtime it installed or
/// carries: the sentence of an install that lost a part, which reinstalling
/// restores (the one `interpreter::missing` shows, already translated).
pub(super) fn no_installed_runtime() -> AppError {
    AppError::new(
        "hermes_runtime_missing",
        "Your assistant's tools cannot run because files they need are missing. Reinstall Sub Rosa, then open it again.",
    )
}
