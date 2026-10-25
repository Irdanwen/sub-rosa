//! The two ways of knowing what a working folder held when Code mode started:
//! git, when the folder is in a repository with a commit, and a copy of the
//! folder's files otherwise. Both feed the same review (`review.rs`).

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use sha2::Digest as _;

use crate::domain::types::AppError;

/// Folders a code review never walks: what tools rebuild, not what anyone
/// wrote. Git mode does not need this list, `.gitignore` already says it.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    "Pods",
    ".DS_Store",
];

/// A folder bigger than this is not copied: without git there is no cheap
/// way to follow it, and a copy that takes minutes is not a mode switch.
pub(super) const MAX_SNAPSHOT_FILES: usize = 20_000;
/// A file larger than this is not read at all: it is neither shown nor
/// followed.
pub(super) const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub(super) fn sha(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A path as the review names it: relative, `/`-separated, only plain names.
pub(super) fn relative_name(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => parts.push(name.to_str()?.to_string()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// What a regular file holds now, or `None` when there is no regular file
/// there (missing, a folder, a link, or too large to read).
pub(super) fn read_current(folder: &Path, name: &str) -> Option<Vec<u8>> {
    // Through descriptors: a link on the way or at the name (to a key
    // outside the folder) is never followed, a FIFO never waited on.
    let bytes = crate::code::confined::Root::open(folder)
        .ok()?
        .read(name, MAX_FILE_BYTES + 1)?;
    (bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes)
}

/// Every regular file under `folder`, skipping links and rebuilt folders.
/// Errors when the folder holds more than `limit` files.
pub(super) fn walk(folder: &Path, limit: usize) -> Result<BTreeSet<String>, AppError> {
    let mut files = BTreeSet::new();
    let mut pending: Vec<PathBuf> = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(folder.join(&relative)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(text) = name.to_str() else { continue };
            if SKIP_DIRS.contains(&text) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let child = relative.join(&name);
            if kind.is_dir() {
                pending.push(child);
            } else if kind.is_file() {
                if let Some(name) = relative_name(&child) {
                    files.insert(name);
                }
                if files.len() > limit {
                    return Err(AppError::new(
                        "code_review_too_large",
                        "This folder has too many files to follow without git. Pick a smaller folder or make it a git repository.",
                    ));
                }
            }
        }
    }
    Ok(files)
}

/// Git, run in the working folder so paths are relative to it and limited
/// to it, through `code::repo_git`: the person's own configuration (their
/// ignore rules, their line endings), but no program the repository's
/// configuration names ever runs (the agent can write `.git/config`).
pub(super) struct Git<'a> {
    pub folder: &'a Path,
    /// The app's data folder, where a view is made (outside the jail).
    pub data: &'a Path,
}

impl Git<'_> {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, AppError> {
        // A diff against the working tree and a filtered read may run a
        // filter: they run in a view that defines none (`repo_git::View`).
        let filtering = matches!(args.first(), Some(&("diff" | "cat-file")));
        let view = filtering
            .then(|| crate::code::repo_git::View::open(self.folder, true, self.data))
            .flatten();
        // Never into a submodule: its own configuration would be read.
        let args: Vec<&str> = if args.first() == Some(&"diff") {
            let mut with = vec!["diff", "--ignore-submodules=all"];
            with.extend(&args[1..]);
            with
        } else {
            args.to_vec()
        };
        let mut command = match &view {
            Some(view) => view.command(),
            None if filtering => {
                return Err(AppError::new(
                    "code_review_git_failed",
                    "This repository cannot be read safely.",
                ))
            }
            None => crate::code::repo_git::command(self.folder),
        };
        let output = crate::code::repo_git::output(command.args(&args))
            .map_err(|error| AppError::new("code_review_git_failed", error.to_string()))?;
        if !output.status.success() {
            return Err(AppError::new(
                "code_review_git_failed",
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(output.stdout)
    }

    /// The commit the folder is on, when it is in a repository that has one.
    #[cfg(test)]
    pub fn head(&self) -> Option<String> {
        let inside = self.run(&["rev-parse", "--is-inside-work-tree"]).ok()?;
        if String::from_utf8_lossy(&inside).trim() != "true" {
            return None;
        }
        let head = self.run(&["rev-parse", "--verify", "HEAD^{commit}"]).ok()?;
        let head = String::from_utf8_lossy(&head).trim().to_string();
        (head.len() >= 40 && head.chars().all(|c| c.is_ascii_hexdigit())).then_some(head)
    }

    fn names(&self, args: &[&str]) -> Result<BTreeSet<String>, AppError> {
        let out = self.run(args)?;
        Ok(out
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .filter_map(|name| std::str::from_utf8(name).ok())
            .filter_map(|name| relative_name(Path::new(name)))
            .collect())
    }

    /// Files that differ from `head` in the working tree (tracked ones), and
    /// files git has never heard of that are not ignored.
    pub fn changed_since(&self, head: &str) -> Result<BTreeSet<String>, AppError> {
        let mut names = self.names(&[
            "diff",
            "--name-only",
            "-z",
            "--relative",
            "--no-ext-diff",
            "--no-textconv",
            head,
            "--",
        ])?;
        names.extend(self.names(&["ls-files", "-z", "--others", "--exclude-standard"])?);
        Ok(names)
    }

    /// The file as `head` has it, or `None` when `head` has no such file.
    pub fn file_at(&self, head: &str, name: &str) -> Result<Option<Vec<u8>>, AppError> {
        let listed = self.run(&["ls-tree", "-z", head, "--", name])?;
        if listed.is_empty() {
            return Ok(None);
        }
        // A folder or a submodule at that path is not a file to restore.
        if listed
            .split(|byte| *byte == b' ')
            .nth(1)
            .is_none_or(|kind| kind != b"blob")
        {
            return Ok(None);
        }
        // A filter driver (Git LFS, for one) is never run here, so a file
        // routed to one cannot be put back as the person sees it: refused
        // rather than written as what the repository stores.
        let attribute = self.run(&["check-attr", "-z", "filter", "--", name])?;
        let value = attribute
            .split(|byte| *byte == 0)
            .nth(2)
            .map(|value| String::from_utf8_lossy(value).into_owned())
            .unwrap_or_default();
        if !matches!(value.as_str(), "" | "unspecified" | "unset") {
            return Err(AppError::new(
                "code_review_filtered",
                "This file goes through a filter of the repository (Git LFS, for example). Put it back with git.",
            ));
        }
        let spec = format!("{head}:./{name}");
        self.run(&["cat-file", "--filters", &spec]).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_relative_and_plain() {
        assert_eq!(
            relative_name(Path::new("src/a.rs")).as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(relative_name(Path::new("../a")), None);
        assert_eq!(relative_name(Path::new("/etc/passwd")), None);
        assert_eq!(relative_name(Path::new("./a")), None);
        assert_eq!(relative_name(Path::new("")), None);
    }

    #[test]
    fn a_walk_skips_rebuilt_folders_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/x")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "a").unwrap();
        std::fs::write(dir.path().join("node_modules/x/b.js"), "b").unwrap();
        std::fs::write(dir.path().join("README"), "r").unwrap();
        let files = walk(dir.path(), 10).unwrap();
        assert_eq!(
            files.into_iter().collect::<Vec<_>>(),
            vec!["README", "src/a.rs"]
        );
        assert_eq!(
            walk(dir.path(), 1).unwrap_err().code,
            "code_review_too_large"
        );
    }
}
