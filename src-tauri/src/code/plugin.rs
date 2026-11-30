//! The `subrosa_code` runtime plugin (ADR-0124): installed and enabled the
//! way `subrosa_guard` is (`hermes_bridge::guard`), in the app's runtime home
//! and in the code CLI's.
//!
//! It wraps every tool call that may modify the folder in the runtime's
//! `tool_execution` middleware and tells the code service (`code::service`)
//! when the call begins and ends; it recomputes the tolerant-replacement
//! strategy of a `patch` beforehand. It fails open: a service that does not
//! answer never blocks a tool, and says so in the runtime's log.
//!
//! It also runs the project's formatter after an edit and resolves the
//! `run_checks` tool's checks, then sends a check to the runtime's approval
//! (`code::checks`, lots C1.3 and C1.5). Its second file, `guards.py`,
//! carries the run's guards (`code::guard`, lot C1.6), the first gate of
//! the plugin's one `pre_tool_call`. Its last gate asks the code rules
//! (`code::rules`, lot C3.1) before a command, a code run or a path out of
//! the project.

use std::path::Path;

pub const PLUGIN_NAME: &str = "subrosa_code";
/// The grammar of a delegation profile's mark (`src/lib/code/profile-mark.json`).
pub const PROFILE_MARK_NAME: &str = "profile_mark.json";
pub const PROFILE_MARK: &str = include_str!("../../../src/lib/code/profile-mark.json");
const PLUGIN_SOURCE: &str = include_str!("../hermes/subrosa_code.py");
/// The run's guards (lot C1.6), loaded by the plugin from beside it.
const GUARDS_SOURCE: &str = include_str!("../hermes/subrosa_code_guards.py");
const PLUGIN_MANIFEST: &str = "name: subrosa_code\n\
version: \"1\"\n\
description: \"Sub Rosa: every tool call that may change the working folder is a step of the code timeline.\"\n\
author: Sub Rosa\n\
middleware:\n  - tool_execution\n  - tool_request\n  - llm_request\n\
hooks:\n  - post_llm_call\n  - pre_tool_call\n  - post_tool_call\n  - transform_tool_result\n  - pre_api_request\n  - post_api_request\n";

/// What the rendered `config.yaml` adds for code runs, after the plugins
/// list: the runtime's own checkpoints stay off, explicitly, so the
/// timeline is the only record of what a step changed (ADR-0124).
pub const CONFIG_BLOCK: &str = "checkpoints:\n  enabled: false\n";

/// The plugin's files, by name. The app writes them at every runtime start
/// through `hermes_bridge::guard`, which owns the plugin folders (ADR-0140).
/// The agent's table of secret names, as the plugin reads it when the code
/// service cannot answer (lot C3.5).
static SECRET_NAMES: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(crate::code::rules::secret_names::table_json);

pub fn files() -> [(&'static str, &'static str); 6] {
    [
        ("plugin.yaml", PLUGIN_MANIFEST),
        ("guards.py", GUARDS_SOURCE),
        ("secret_names.json", SECRET_NAMES.as_str()),
        ("__init__.py", PLUGIN_SOURCE),
        // The grammar of a delegation profile's mark, the one source the
        // plugin and the interface read (lot C3.3, second pass).
        (PROFILE_MARK_NAME, PROFILE_MARK),
        // Sourced by the terminal of a runtime in a folder not trusted (lot
        // C3.2, fifth pass): written with the plugin, so an app update and
        // a home the jail once wrote get it new.
        (
            crate::code::trust::runtime::PATH_GUARD_NAME,
            crate::code::trust::runtime::PATH_GUARD,
        ),
    ]
}

/// The shims of such a runtime (`code::trust::runtime::SHELL_SHIM`), by
/// name, in the plugin's `shims/` folder: its `SHELL` and the first folder
/// of its terminal's `PATH`.
#[must_use]
pub fn shims() -> Vec<(&'static str, String)> {
    crate::code::trust::runtime::SHELL_SHIM_NAMES
        .iter()
        .map(|name| (*name, crate::code::trust::runtime::shell_shim(name)))
        .collect()
}

/// The terminal's `bash` of such a runtime
/// (`code::trust::runtime::TERMINAL_BASH`), in the plugin's `terminal/`
/// folder, first on the runtime's own `PATH`.
#[must_use]
pub fn terminal_files() -> [(&'static str, String); 1] {
    [("bash", crate::code::trust::runtime::terminal_bash())]
}

/// Makes the shims executable (written `0600` like the rest, then `0700`).
pub fn make_shims_executable(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    for name in crate::code::trust::runtime::SHELL_SHIM_NAMES {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Writes the plugin under `$HERMES_HOME/plugins/` (tests: the app goes
/// through `hermes_bridge::guard`).
pub fn install(hermes_home: &Path) -> std::io::Result<()> {
    let dir = hermes_home.join("plugins").join(PLUGIN_NAME);
    std::fs::create_dir_all(&dir)?;
    for (name, contents) in files() {
        std::fs::write(dir.join(name), contents)?;
    }
    let folder = dir.join(crate::code::trust::runtime::SHIMS_DIR);
    std::fs::create_dir_all(&folder)?;
    for (name, contents) in shims() {
        std::fs::write(folder.join(name), contents)?;
    }
    make_shims_executable(&folder)?;
    let terminal = dir.join(crate::code::trust::runtime::TERMINAL_DIR);
    std::fs::create_dir_all(&terminal)?;
    for (name, contents) in terminal_files() {
        std::fs::write(terminal.join(name), contents)?;
    }
    make_terminal_executable(&terminal)
}

/// Makes the terminal's `bash` executable (`0700`).
pub fn make_terminal_executable(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    for (name, _) in terminal_files() {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// The plugins open the runtime's `state.db` by its real path (lot X1,
/// second pass, B5).
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "plugin_db_tests.rs"]
mod db_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plugin_lands_where_hermes_discovers_user_plugins() {
        let home = tempfile::tempdir().unwrap();
        install(home.path()).unwrap();
        let dir = home.path().join("plugins").join(PLUGIN_NAME);
        let manifest = std::fs::read_to_string(dir.join("plugin.yaml")).unwrap();
        assert!(manifest.starts_with("name: subrosa_code\n"));
        let source = std::fs::read_to_string(dir.join("__init__.py")).unwrap();
        assert!(source.contains("def register(ctx)"));
        assert!(source.contains("register_middleware(\"tool_execution\""));
        // The coordinates come from the environment the app renders.
        assert!(source.contains(crate::code::service::COORDS_ENV));
        // The run's guards beside it, loaded by name (C1.6).
        let guards = std::fs::read_to_string(dir.join("guards.py")).unwrap();
        assert!(guards.contains("def install(ctx"));
        // Their check of a call is the first gate of the plugin's one
        // `pre_tool_call`, never a second hook of its own.
        assert!(guards.contains("def check_call("));
        assert!(!guards.contains("\"pre_tool_call\""));
        assert!(source.contains("guards.check_call("));
        assert!(source.contains("GUARDS_FILE = \"guards.py\""));
        // The code rules are the last gate of that one hook (C3.1).
        let gates = source.find("def _pre_tool_call(").unwrap();
        let rules = source[gates..]
            .find("_rules_gate(tool_name=tool_name")
            .unwrap();
        let checks = source[gates..]
            .find("_checks_gate(tool_name=tool_name")
            .unwrap();
        assert!(checks < rules, "the rules come after the checks' gate");
    }
}
