//! The runtime the app would run now, read as it stands (lot C8.5, fourth
//! pass, ADR-0145): what the learned rules ask to judge a context file.

use std::path::PathBuf;

use tauri::AppHandle;

use super::{
    bundled_hermes_command, managed_hermes_command, managed_hermes_runtime_current,
    JUNE_HERMES_COMMAND_ENV,
};

/// The runtime command the app would run now, as it stands: the
/// developer's override, the bundled runtime, or the managed one when it is
/// the pinned version. Never installs nor updates anything (lot C8.5,
/// fourth pass: the runtime asked to judge a context file is the one that
/// will load it, or none).
pub(crate) fn installed_hermes_command(app: &AppHandle) -> Option<PathBuf> {
    if let Ok(command) = std::env::var(JUNE_HERMES_COMMAND_ENV) {
        let command = command.trim();
        if !command.is_empty() {
            return Some(PathBuf::from(command));
        }
    }
    if let Some(command) = bundled_hermes_command(app) {
        return Some(command);
    }
    let managed = managed_hermes_command(app).ok()?;
    (managed.exists() && managed_hermes_runtime_current(app).ok()?).then_some(managed)
}
