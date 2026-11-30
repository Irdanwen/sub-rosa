//! What Sub Rosa checks of a project's context files before it asks the
//! runtime anything (lot C8.5, fifth pass, B2, B5, B6), and the runtime's
//! load order ported to Rust for the card alone (B8).
//!
//! The runtime's loaders open their files by path and follow links
//! (`Path.exists()`, `read_text()`): a fifo there makes them wait, a device
//! or a file of any size is read whole. So before the judge starts, every
//! file they may open in the folder is looked at, its link followed as
//! they follow it: anything but a regular file, or a file over
//! [`MAX_BYTES`], refuses the folder, and the card says which file and why.
//! The port of the load order decides nothing: it names the file on a card
//! whose runtime could not be asked, and the runtime alone decides what is
//! written.

use std::path::{Path, PathBuf};

use super::agents_md::{Unwritable, FILE, MAX_BYTES};

/// The names the runtime's loaders open in the folder itself, in their
/// order: `AGENTS.md`, `agents.md`, then `CLAUDE.md`, `claude.md`, then
/// `.cursorrules` (`agent/prompt_builder.py`).
const OPENED: &[&str] = &[
    "AGENTS.md",
    "agents.md",
    "CLAUDE.md",
    "claude.md",
    ".cursorrules",
];

/// The names `_find_hermes_md` looks for, in each folder up to the
/// repository's root.
const HERMES_NAMES: &[&str] = &[".hermes.md", "HERMES.md"];

/// The folders `_find_hermes_md` walks: the folder, then its parents up to
/// the repository's root (the first holding `.git`), or the folder alone
/// without one.
fn hermes_dirs(root: &Path) -> Vec<PathBuf> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let git = root.ancestors().find(|dir| dir.join(".git").exists());
    match git {
        None => vec![root.clone()],
        Some(top) => root
            .ancestors()
            .take_while(|dir| dir.starts_with(top))
            .map(Path::to_path_buf)
            .collect(),
    }
}

/// One file a loader opens, `shown` as the card names it: missing is
/// fine, anything else must be a regular file of at most [`MAX_BYTES`].
fn check(path: &Path, shown: &str) -> Result<(), Unwritable> {
    match std::fs::metadata(path) {
        Ok(meta) if !meta.is_file() => Err(Unwritable::NotAFile {
            file: shown.to_string(),
        }),
        Ok(meta) if meta.len() > MAX_BYTES => Err(Unwritable::TooLarge {
            file: shown.to_string(),
        }),
        // Missing, a dangling link, or unreadable: the loader skips it.
        _ => Ok(()),
    }
}

/// Whether `path` is a link whose target is out of the folder `real`.
fn links_out(path: &Path, real: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        && std::fs::canonicalize(path).is_ok_and(|target| !target.starts_with(real))
}

/// Whether the folder's own mode lets its owner write in it.
#[cfg(unix)]
fn folder_writable(root: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(root).is_ok_and(|meta| meta.permissions().mode() & 0o200 != 0)
}

#[cfg(not(unix))]
fn folder_writable(root: &Path) -> bool {
    std::fs::metadata(root).is_ok_and(|meta| !meta.permissions().readonly())
}

/// Everything the runtime may open in `root` is a regular file of at most
/// [`MAX_BYTES`], and the folder can be written: checked before the judge
/// starts, so it never waits on a fifo nor reads a device (B2), never a
/// file past the bound (B5), and a read-only folder is said (B6).
pub fn before_the_judge(root: &Path) -> Result<(), Unwritable> {
    if !folder_writable(root) {
        return Err(Unwritable::FolderReadOnly);
    }
    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for name in OPENED {
        let path = root.join(name);
        check(&path, name)?;
        // A link out of the folder (B6): on macOS the judge's jail cannot
        // read its target, so the runtime asked would not see the file the
        // agent loads, and a new AGENTS.md could hide it. Refused, said.
        if links_out(&path, &real) {
            return Err(Unwritable::Link {
                file: (*name).to_string(),
            });
        }
    }
    let rules = root.join(".cursor").join("rules");
    if rules.is_dir() {
        let mut names: Vec<String> = std::fs::read_dir(&rules)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| name.ends_with(".mdc"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        for name in names {
            check(&rules.join(&name), &format!(".cursor/rules/{name}"))?;
        }
    }
    // `.hermes.md` and `HERMES.md` are found with `is_file()`: anything but
    // a regular file is passed over, but one found is read whole. The one
    // found is read BEFORE every file Sub Rosa writes, so a link out of the
    // folder there masks the rule whether or not Sub Rosa wrote it: the
    // judge's jail cannot read its target, the chat does (M-A).
    for dir in hermes_dirs(root) {
        for name in HERMES_NAMES {
            let path = dir.join(name);
            if path.is_file() {
                let shown = if dir == root || std::fs::canonicalize(root).ok() == Some(dir.clone())
                {
                    (*name).to_string()
                } else {
                    path.to_string_lossy().into_owned()
                };
                check(&path, &shown)?;
                if links_out(&path, &real) {
                    return Err(Unwritable::Masks { file: shown });
                }
                return Ok(());
            }
        }
    }
    Ok(())
}

/// The trimmed text of a regular file, read without waiting on a fifo, at
/// most [`MAX_BYTES`]; empty when it cannot be read.
fn text_of(path: &Path) -> String {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let Ok(file) = options.open(path) else {
        return String::new();
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = file.take(MAX_BYTES).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// The file the runtime's load order names in `root`, for the card only
/// (B8): the first `.hermes.md` or `HERMES.md` up to the repository's root
/// (its path when above the folder), then the first of `AGENTS.md`,
/// `agents.md`, `CLAUDE.md`, `claude.md`, `.cursorrules` (or a
/// `.cursor/rules/*.mdc`) that holds text; `AGENTS.md` when none does.
#[must_use]
pub fn loaded_for_display(root: &Path) -> String {
    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    // The first found is the one read: empty, the next loader answers.
    let hermes = hermes_dirs(root).into_iter().find_map(|dir| {
        HERMES_NAMES
            .iter()
            .map(|name| (dir.clone(), *name, dir.join(name)))
            .find(|(_, _, path)| path.is_file())
    });
    if let Some((dir, name, path)) = hermes {
        if !text_of(&path).is_empty() {
            return if dir == real {
                name.to_string()
            } else {
                path.to_string_lossy().into_owned()
            };
        }
    }
    for name in OPENED {
        let path = root.join(name);
        if path.exists() && !text_of(&path).is_empty() {
            return (*name).to_string();
        }
    }
    let rules = root.join(".cursor").join("rules");
    if std::fs::read_dir(&rules).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.file_name().to_string_lossy().ends_with(".mdc")
                && !text_of(&entry.path()).is_empty()
        })
    }) {
        return ".cursorrules".to_string();
    }
    FILE.to_string()
}
