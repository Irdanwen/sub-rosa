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
pub mod trust;

use std::path::{Path, PathBuf};

use serde::Deserialize;

pub use detect::{detect, detect_with, Check, CheckKind, Detection, Origin, PackageManager};
pub use format::{formatter_for, Formatter, FormatterPlan, Trust};

/// The largest project file detection reads (a package.json, a Makefile).
pub(crate) const MAX_READ_BYTES: u64 = 1024 * 1024;
/// The most files one edit asks a formatter for.
const MAX_FORMAT_PATHS: usize = 32;

/// A project file, when it is a plain file small enough to read, reached
/// without a link: its folder must be its own resolved path (no link on the
/// way, the folders passed in are resolved), and the file itself is opened
/// without following a link (`O_NOFOLLOW`) or waiting on a pipe. The agent
/// writes this folder: a `package.json` that is a link to a file of the
/// person's is not read.
pub(crate) fn read_small(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let parent = path.parent()?;
    if parent.canonicalize().ok()?.as_path() != parent {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if std::fs::symlink_metadata(path)
        .ok()?
        .file_type()
        .is_symlink()
    {
        return None;
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_READ_BYTES).read_to_string(&mut text).ok()?;
    Some(text)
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
/// `folder`, each check and project formatter marked `confirmed` when the
/// person confirmed it for good (`trust`, the app's own registry).
#[must_use]
pub fn answer(route: &str, folder: &Path, ask: &Ask) -> serde_json::Value {
    answer_with(route, folder, ask, &trust::confirmed())
}

/// [`answer`] against the confirmed rules `trusted`.
#[must_use]
pub fn answer_with(
    route: &str,
    folder: &Path,
    ask: &Ask,
    trusted: &std::collections::BTreeSet<String>,
) -> serde_json::Value {
    let root = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let confirmed = |format: bool, fingerprint: Option<&serde_json::Value>| {
        fingerprint
            .and_then(serde_json::Value::as_str)
            .is_some_and(|fingerprint| trusted.contains(&trust::rule_for(format, fingerprint)))
    };
    match route {
        "/checks/format" => {
            let mut plans: Vec<serde_json::Value> = inside(&root, &ask.paths)
                .iter()
                .filter_map(|file| formatter_for(&root, file))
                .filter_map(|plan| serde_json::to_value(plan).ok())
                .collect();
            for plan in &mut plans {
                let mark = confirmed(true, plan.get("fingerprint"));
                plan["confirmed"] = mark.into();
            }
            serde_json::json!({ "tracked": true, "formatters": plans })
        }
        _ => {
            let detection = detect_with(&root, &inside(&root, &ask.paths));
            let mut value = serde_json::to_value(&detection).unwrap_or_default();
            if let Some(checks) = value
                .get_mut("checks")
                .and_then(serde_json::Value::as_array_mut)
            {
                for (check, detected) in checks.iter_mut().zip(&detection.checks) {
                    let format =
                        check.get("kind").and_then(serde_json::Value::as_str) == Some("format");
                    // A check whose card cannot show or follow all of what
                    // runs is never confirmed for good, whatever was kept.
                    let mark =
                        detected.origin.keepable() && confirmed(format, check.get("fingerprint"));
                    check["confirmed"] = mark.into();
                }
            }
            serde_json::json!({ "tracked": true, "detection": value })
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
mod apart_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod plugin_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
