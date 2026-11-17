//! The ACP client and Claude Code (lot C4.3, ADR-0128 addendum).
//!
//! An external engine speaks the Agent Client Protocol (JSON-RPC over
//! stdio); Sub Rosa is its client. Claude Code is reached through its ACP
//! adapter (`@agentclientprotocol/claude-agent-acp`, Apache-2.0), which
//! the person installs; the app pins no copy of it.
//!
//! - [`wire`]: the protocol's lines.
//! - [`client`]: one connection, its reader and writer.
//! - [`updates`]: `session/update` to the neutral code events (ADR-0123).
//! - [`permission`]: a permission asked, judged by the code rules (C3.1),
//!   the folder's trust (C3.2) and its hooks (C3.4), one action where
//!   refusing wins.
//! - [`settings`]: what Claude Code is started with: no settings of its
//!   own read, every tool asked, `bypassPermissions` refused, its own
//!   traffic off.
//! - [`config`]: Claude Code's configuration folder, new for each run.
//! - [`diagnostics`]: the `PostToolUse` hook that tells the model what the
//!   project's formatter says of a file it edited.
//! - [`engines`]: which engines are installed, Hermes the default (C4.5).
//! - [`opencode`]: opencode as the engine (lot C4.4): its configuration,
//!   its folders, its mode, its closed list of tools and their schemas.
//!
//! The process itself is started by `hermes_bridge::headless::engine`
//! (under the jail, behind the run's egress proxy, with the passthrough's
//! run token), and driven by the code CLI (`cli::engine_run`).

pub mod client;
pub mod config;
pub mod diagnostics;
pub mod engines;
pub mod opencode;
pub mod permission;
pub mod settings;
pub mod updates;
pub mod wire;

use std::path::{Path, PathBuf};

/// The ACP version the client speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// The adapter's package, as its `package.json` names it.
pub const ADAPTER_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp";
/// The oldest adapter the client was measured with (2026-11-16): an older
/// one is refused with a sentence rather than half working.
pub const MIN_ADAPTER_VERSION: (u64, u64, u64) = (0, 107, 0);
/// The variable naming the adapter's package folder.
pub const ADAPTER_ENV: &str = "SUBROSA_CLAUDE_AGENT_ACP";
/// The variable naming the `node` that runs it (else `node` on the
/// person's `PATH`, resolved once).
pub const NODE_ENV: &str = "SUBROSA_NODE";

/// The default budget of an engine run, in dollars (ADR-0128 addendum of
/// 2026-11-16): two ceilings of a Claude Code request in flight at a
/// Sonnet-class full price (about $2.40 each, the C4.2 audit) plus what was
/// spent. The CLI always takes `--budget`; the run bar's default for an
/// engine run (C2.5, C4.5) is this.
pub const DEFAULT_ENGINE_BUDGET_USD: f64 = 5.0;

/// The adapter found, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// The script `node` runs.
    pub entry: PathBuf,
    pub version: String,
    /// The Claude Code it bundles (`claudeCodeVersion` of its agent SDK).
    pub claude_code: Option<String>,
}

fn version_of(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Checks the adapter's package folder: its name, a version no older than
/// [`MIN_ADAPTER_VERSION`] (a pre-release counts as its version), and its
/// entry script. Each refusal says what to do.
pub fn adapter_at(dir: &Path) -> Result<Adapter, String> {
    let manifest = read_json(&dir.join("package.json")).ok_or_else(|| {
        format!(
            "No adapter package in {}: install {ADAPTER_PACKAGE} with npm and name its folder in {ADAPTER_ENV}.",
            dir.display()
        )
    })?;
    if manifest.get("name").and_then(serde_json::Value::as_str) != Some(ADAPTER_PACKAGE) {
        return Err(format!("{} is not {ADAPTER_PACKAGE}.", dir.display()));
    }
    let version = manifest
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    match version_of(&version) {
        Some(found) if found >= MIN_ADAPTER_VERSION => {}
        _ => {
            let (a, b, c) = MIN_ADAPTER_VERSION;
            return Err(format!(
                "{ADAPTER_PACKAGE} {version} is older than {a}.{b}.{c}, the oldest Sub Rosa was checked with. Update it."
            ));
        }
    }
    let entry = dir.join("dist").join("index.js");
    if !entry.is_file() {
        return Err(format!("{} is missing.", entry.display()));
    }
    let sdk = [
        dir.join("node_modules/@anthropic-ai/claude-agent-sdk/package.json"),
        dir.join("../../@anthropic-ai/claude-agent-sdk/package.json"),
    ];
    let claude_code = sdk.iter().find_map(|path| {
        read_json(path)?
            .get("claudeCodeVersion")?
            .as_str()
            .map(str::to_string)
    });
    Ok(Adapter {
        entry,
        version,
        claude_code,
    })
}

/// The `node` to run the adapter with: [`NODE_ENV`], else the first `node`
/// on `path`, resolved to an absolute file.
#[must_use]
pub fn node_in(
    explicit: Option<&std::ffi::OsStr>,
    path: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if let Some(explicit) = explicit.filter(|value| !value.is_empty()) {
        let given = PathBuf::from(explicit);
        return given.is_absolute().then_some(given).filter(|p| p.is_file());
    }
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("node"))
        .find(|candidate| candidate.is_file())
        .and_then(|found| found.canonicalize().ok())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn package(dir: &Path, name: &str, version: &str) {
        std::fs::create_dir_all(dir.join("dist")).unwrap();
        std::fs::write(
            dir.join("package.json"),
            format!(r#"{{"name":"{name}","version":"{version}"}}"#),
        )
        .unwrap();
        std::fs::write(dir.join("dist/index.js"), "").unwrap();
    }

    #[test]
    fn the_adapter_is_checked_by_name_and_version() {
        let dir = tempfile::tempdir().unwrap();
        package(dir.path(), ADAPTER_PACKAGE, "0.107.0");
        assert_eq!(adapter_at(dir.path()).unwrap().version, "0.107.0");
        package(dir.path(), ADAPTER_PACKAGE, "0.108.1-preview.2");
        assert!(adapter_at(dir.path()).is_ok());
        package(dir.path(), ADAPTER_PACKAGE, "0.106.9");
        assert!(adapter_at(dir.path()).unwrap_err().contains("older"));
        package(dir.path(), ADAPTER_PACKAGE, "garbage");
        assert!(adapter_at(dir.path()).is_err());
        package(dir.path(), "@zed-industries/claude-code-acp", "9.0.0");
        assert!(adapter_at(dir.path()).is_err());
        let empty = tempfile::tempdir().unwrap();
        assert!(adapter_at(empty.path()).is_err());
    }

    #[test]
    fn node_is_an_absolute_file() {
        assert_eq!(node_in(Some(std::ffi::OsStr::new("node")), None), None);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("node"), "").unwrap();
        let path = std::env::join_paths(["relative", dir.path().to_str().unwrap()]).unwrap();
        assert_eq!(
            node_in(None, Some(&path)),
            Some(dir.path().join("node").canonicalize().unwrap())
        );
    }
}
