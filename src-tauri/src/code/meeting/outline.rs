//! The folder's outline (lot C8.4, ADR-0146): the names of its files, so a
//! spec can point at the ones the meeting talked about.
//!
//! Names only, never a byte of a file, read without running anything and
//! without following a link. A secret file (the code rules' list, lot C3.5,
//! and the council's broader one) is left out: its name never reaches the
//! model, the spec or the run's first message.

use std::collections::VecDeque;
use std::path::Path;

/// The most file names an outline holds.
pub const MAX_FILES: usize = 400;
/// The most entries read before the outline stops.
pub const MAX_ENTRIES: usize = 20_000;

/// Folders an outline does not go into: what is built, fetched or
/// generated, and every hidden folder (`.git` among them).
const SKIPPED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "vendor",
    "__pycache__",
    "venv",
    "Pods",
    "DerivedData",
];

/// Whether `relative` is a secret file, by either list.
#[must_use]
pub fn is_secret(relative: &str) -> bool {
    let path = Path::new(relative);
    crate::code::rules::secret_names::is_secret_path(path)
        || crate::path_confinement::is_secret_file(path)
}

fn plain(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(char::is_control) && !name.contains('\\')
}

/// The relative names of `root`'s files, breadth first and sorted within a
/// folder, secret files and links left out.
#[must_use]
pub fn outline(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut queue = VecDeque::from([String::new()]);
    let mut read = 0usize;
    while let Some(folder) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        let mut names: Vec<(String, bool)> = Vec::new();
        for entry in entries.flatten() {
            read += 1;
            if read > MAX_ENTRIES {
                break;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !plain(&name) {
                continue;
            }
            // `symlink_metadata`: a link is neither followed nor named.
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_dir() {
                if !name.starts_with('.') && !SKIPPED.contains(&name.as_str()) {
                    names.push((name, true));
                }
            } else if meta.file_type().is_file() {
                names.push((name, false));
            }
        }
        names.sort();
        for (name, is_dir) in names {
            let relative = if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            };
            if is_dir {
                if !is_secret(&relative) {
                    queue.push_back(relative);
                }
            } else if !is_secret(&relative) && files.len() < MAX_FILES {
                files.push(relative);
            }
        }
        if read > MAX_ENTRIES || files.len() >= MAX_FILES {
            break;
        }
    }
    files
}
