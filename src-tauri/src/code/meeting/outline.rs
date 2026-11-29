//! The folder's outline (lot C8.4, ADR-0146): the names of its files, so a
//! spec can point at the ones the meeting talked about.
//!
//! Names only, never a byte of a file, read without running anything and
//! without following a link. A secret file is left out by C3.5's rule, the
//! one the run's decisions apply (`secret_index::secret_named_by`): its
//! name, the name a link at it leads to, and a hard link to a secret of the
//! project or of the home's credential folders under an ordinary name
//! (second pass, B2). Its name never reaches the model, the spec or the
//! run's first message.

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

/// Whether `relative`, under `root`, is a secret file by C3.5's rule, for
/// the person whose home is `home`.
#[must_use]
pub fn is_secret(root: &Path, relative: &str, home: &Path) -> bool {
    crate::code::rules::secret_index::secret_named_by(root, Path::new(relative), home)
}

/// Whether the name `relative` carries what the masker hides (third pass,
/// b3: a key in a file's name): such a file, or folder, is left out of the
/// outline, since a masked name would name no file. The outline is what
/// the model reads and the spec's files are taken from.
#[must_use]
pub fn name_holds_a_secret(relative: &str) -> bool {
    super::spec::mask_said(relative) != relative || super::spec::holds_a_secret(relative)
}

fn person_home() -> std::path::PathBuf {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name).map_or_else(std::path::PathBuf::new, std::path::PathBuf::from)
}

fn plain(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(char::is_control) && !name.contains('\\')
}

/// The relative names of `root`'s files, breadth first and sorted within a
/// folder, secret files and links left out.
#[must_use]
pub fn outline(root: &Path) -> Vec<String> {
    outline_for(root, &person_home())
}

/// [`outline`] for the person whose home is `home`.
#[must_use]
pub fn outline_for(root: &Path, home: &Path) -> Vec<String> {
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
            if name_holds_a_secret(&relative) {
                continue;
            }
            if is_dir {
                if !is_secret(root, &relative, home) {
                    queue.push_back(relative);
                }
            } else if !is_secret(root, &relative, home) && files.len() < MAX_FILES {
                files.push(relative);
            }
        }
        if read > MAX_ENTRIES || files.len() >= MAX_FILES {
            break;
        }
    }
    files
}
