//! A project's checks and formatters (lots C1.3 and C1.5, ADR-0125 addendum).
//!
//! What a working folder declares, read from its files and nothing else:
//!
//! - [`detect`]: the commands that test, lint or type-check it (package.json
//!   scripts run by the package manager its lockfile names, Makefile
//!   targets, Cargo, pytest, Go), each with a fingerprint of what it runs;
//! - [`formatter_for`]: the formatter a file of it is formatted with
//!   (biome, prettier, rustfmt, ruff, gofmt, shfmt), and how to call it.
//!
//! Detection is pure and only reads bounded files: the app never runs a
//! project command outside the jail (ADR-0125 addendum, "what the app runs
//! outside the jail"). The code service answers these questions for the
//! runtime's `subrosa_code` plugin ([`answer`], on `/checks/detect` and
//! `/checks/format`); the plugin runs the formatter after an edit and the
//! `subrosa_checks` MCP server ([`mcp`]) runs a check, both inside the
//! runtime's jail.

mod detect;
mod format;
pub mod mcp;

use std::path::{Path, PathBuf};

use serde::Deserialize;

pub use detect::{detect, Check, CheckKind, Detection, PackageManager};
pub use format::{formatter_for, Formatter, FormatterPlan};

/// The largest project file detection reads (a package.json, a Makefile).
pub(crate) const MAX_READ_BYTES: u64 = 1024 * 1024;
/// The most files one edit asks a formatter for.
const MAX_FORMAT_PATHS: usize = 32;

/// A project file, when it exists and is small enough to read.
pub(crate) fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// What the plugin sends: the call's session and its parents, and for a
/// formatter the files the edit named.
#[derive(Debug, Deserialize)]
pub struct Ask {
    pub session_id: String,
    #[serde(default)]
    pub lineage: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
}

/// The answer to `/checks/detect` or `/checks/format` for a run working in
/// `folder`.
#[must_use]
pub fn answer(route: &str, folder: &Path, ask: &Ask) -> serde_json::Value {
    let root = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    match route {
        "/checks/format" => {
            let plans: Vec<FormatterPlan> = inside(&root, &ask.paths)
                .iter()
                .filter_map(|file| formatter_for(&root, file))
                .collect();
            serde_json::json!({ "tracked": true, "formatters": plans })
        }
        _ => {
            let detection = detect(&root);
            serde_json::json!({ "tracked": true, "detection": detection })
        }
    }
}

/// The existing files among `paths` that are inside `root` once every link
/// is resolved (a link out of the folder is not followed), at most
/// [`MAX_FORMAT_PATHS`], each once.
fn inside(root: &Path, paths: &[String]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for raw in paths.iter().take(MAX_FORMAT_PATHS * 2) {
        let path = Path::new(raw);
        if !path.is_absolute() {
            continue;
        }
        let Ok(real) = path.canonicalize() else {
            continue;
        };
        if real.starts_with(root) && real.is_file() && !found.contains(&real) {
            found.push(real);
        }
        if found.len() >= MAX_FORMAT_PATHS {
            break;
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod plugin_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
