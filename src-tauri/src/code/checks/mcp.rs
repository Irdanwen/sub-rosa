//! The `subrosa_checks` MCP server (lot C1.5): its script and its entry in
//! the `config.yaml` the app and the code CLI write.
//!
//! The runtime starts MCP servers with a filtered environment (`PATH`,
//! `HOME`, `TMPDIR` and what the entry's `env` names), so the entry passes
//! the runtime's toolchain environment through by reference (`${VAR}`, which
//! the runtime fills in from its own environment when it spawns the server):
//! a check builds with the caches and the Cargo target folder of the runtime
//! (ADR-0125), never the person's. It passes the runtime's working folder
//! too (`SUBROSA_CODE_FOLDER`, set by `toolchain::apply_runtime_env` when a
//! folder is granted): a runtime without one is offered no tool.

use std::path::Path;

/// The server's name under `mcp_servers:`; the pinned runtime calls its
/// tool `mcp__subrosa_checks__run_checks` (measured).
pub const SERVER: &str = "subrosa_checks";
pub const SCRIPT_NAME: &str = "subrosa_checks_mcp.py";
pub const SCRIPT: &str = include_str!("../../hermes/subrosa_checks_mcp.py");
/// A check may run for minutes; the server stops it at 1,500 s at most.
const CALL_TIMEOUT_S: u32 = 1600;

/// Writes the script into `dir` (a folder the jail cannot write: the app's
/// MCP folder, or the CLI's own beside its runtime home). Rewritten at every
/// runtime start, so an app update carries it.
pub fn install(dir: &Path) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(SCRIPT_NAME);
    crate::code::structure::mcp::replace_file(&path, SCRIPT.as_bytes())?;
    Ok(path)
}

/// The variables the entry passes through: every one the runtime's
/// toolchain environment sets, but `PATH`, which the runtime passes itself.
#[must_use]
pub fn passed_env() -> Vec<&'static str> {
    crate::code::toolchain::toolchain_env(
        Path::new("/"),
        None,
        std::ffi::OsString::new(),
        Some(std::path::PathBuf::from("/")),
    )
    .into_iter()
    .map(|(key, _)| key)
    .filter(|key| *key != "PATH")
    .chain(std::iter::once(crate::code::toolchain::FOLDER_ENV))
    .collect()
}

/// The server's entry under `mcp_servers:`, run by `python` (the runtime's
/// interpreter).
#[must_use]
pub fn entry(python: &str, script: &Path) -> String {
    let quote = |value: &str| serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into());
    let mut env = String::from("      PYTHONUNBUFFERED: \"1\"\n");
    for key in passed_env() {
        env.push_str(&format!("      {key}: \"${{{key}}}\"\n"));
    }
    format!(
        "  {SERVER}:\n    enabled: true\n    command: {python}\n    args:\n      - {script}\n    env:\n{env}    timeout: {CALL_TIMEOUT_S}\n    connect_timeout: 10\n",
        python = quote(python),
        script = quote(&script.to_string_lossy()),
    )
}
