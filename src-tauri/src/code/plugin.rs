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
//! (`code::checks`, lots C1.3 and C1.5).

use std::path::Path;

pub const PLUGIN_NAME: &str = "subrosa_code";
const PLUGIN_SOURCE: &str = include_str!("../hermes/subrosa_code.py");
const PLUGIN_MANIFEST: &str = "name: subrosa_code\n\
version: \"1\"\n\
description: \"Sub Rosa: every tool call that may change the working folder is a step of the code timeline.\"\n\
author: Sub Rosa\n\
middleware:\n  - tool_execution\n  - tool_request\n";

/// What the rendered `config.yaml` adds for code runs, after the plugins
/// list: the runtime's own checkpoints stay off, explicitly, so the
/// timeline is the only record of what a step changed (ADR-0124).
pub const CONFIG_BLOCK: &str = "checkpoints:\n  enabled: false\n";

/// Writes the plugin under `$HERMES_HOME/plugins/`, at every runtime start.
pub fn install(hermes_home: &Path) -> std::io::Result<()> {
    let dir = hermes_home.join("plugins").join(PLUGIN_NAME);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("plugin.yaml"), PLUGIN_MANIFEST)?;
    std::fs::write(dir.join("__init__.py"), PLUGIN_SOURCE)
}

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
    }
}
