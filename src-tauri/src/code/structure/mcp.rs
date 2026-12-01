//! The `subrosa_code` MCP server's script and its `config.yaml` entry, for
//! the app's runtime (beside the other built-in servers) and the CLI's.

use std::path::{Path, PathBuf};

pub const SERVER_NAME: &str = "subrosa_code";
pub const SCRIPT_NAME: &str = "subrosa_code_mcp.py";
pub const SCRIPT: &str = include_str!("../../hermes/subrosa_code_mcp.py");

/// The one tool that writes, as the runtime names it: its call is framed by
/// the plugin, and the service applies a rewrite only inside its step.
pub const APPLY_TOOL: &str = "mcp__subrosa_code__structural_rewrite_apply";

/// The tools the server offers, as the runtime names them
/// (`mcp__<server>__<tool>`). Only `structural_rewrite_apply` and
/// `studio_asset_generate` (lot C8.9) write, each inside its own step
/// (`code_wiki_ask` keeps the wiki, outside the folder).
pub const TOOLS: &[&str] = &[
    "structural_search",
    "structural_rewrite",
    "structural_rewrite_apply",
    "symbols",
    "find_symbol",
    "git_read",
    "ask_oracle",
    "studio_asset_quote",
    "studio_asset_generate",
    "code_wiki_ask",
];

/// Writes the script into `dir`, a folder the runtime's jail cannot write
/// (the app's `hermes-mcp`, the CLI's `code-cli/mcp`), and returns its path.
pub fn write_script(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(SCRIPT_NAME);
    replace_file(&path, SCRIPT.as_bytes())?;
    Ok(path)
}

/// Puts `bytes` at `path` in one step: written whole to a file of its own
/// in the same folder, then renamed over `path`. A runtime that starts
/// while another one rewrites the script (every start rewrites it) reads
/// the old script or the new one, never a half of either (L249). What
/// stood at `path` is replaced, not written through: a link is replaced as
/// a link and its target is left as it is.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = folder.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

fn quoted(text: &str) -> String {
    // A JSON string is a YAML double-quoted scalar.
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

/// The server's entry under `mcp_servers:`. Its timeout covers a Studio
/// card the person may take minutes to answer (lot C8.9, `ANSWER_WAIT`);
/// every other tool has its own, shorter, deadline. Its environment names the
/// runtime's own variables: Hermes resolves `${...}` from the runtime's
/// environment when it starts the server, so each runtime hands its server
/// the ticket it was spawned with, though they share one `config.yaml`.
#[must_use]
pub fn entry(python: &str, script: &Path) -> String {
    format!(
        r#"  {SERVER_NAME}:
    enabled: true
    command: {command}
    args:
      - {script}
    env:
      PYTHONUNBUFFERED: "1"
      {url}: "${{{url}}}"
      {ticket}: "${{{ticket}}}"
    timeout: 600
    connect_timeout: 10
"#,
        command = quoted(python),
        script = quoted(&script.to_string_lossy()),
        url = super::URL_ENV,
        ticket = super::TICKET_ENV,
    )
}

/// `config` (a rendered `config.yaml` whose `mcp_servers:` block is last)
/// with the server's entry added to that block.
#[must_use]
pub fn with_server(config: &str, entry: &str) -> String {
    if let Some(at) = config.rfind("mcp_servers: {}\n") {
        let mut out = config[..at].to_string();
        out.push_str("mcp_servers:\n");
        out.push_str(entry);
        out.push_str(&config[at + "mcp_servers: {}\n".len()..]);
        return out;
    }
    let mut out = config.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(entry);
    out
}
