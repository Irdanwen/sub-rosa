//! The two ways of knowing what a working folder held when Code mode started:
//! git, when the folder is in a repository with a commit, and a copy of the
//! folder's files otherwise. Both feed the same review (`review.rs`).

use std::collections::BTreeSet;
use std::path::{Component, Path};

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
/// there (missing, a folder, a link, or too large to read). Read without
/// following a link on any part of the path (ADR-0140): a folder on the way
/// the jail replaced by a link is refused, not followed.
pub(super) fn read_current(folder: &Path, name: &str) -> Option<Vec<u8>> {
    // Through descriptors: a link on the way or at the name (to a key
    // outside the folder) is never followed, a FIFO never waited on.
    let bytes = crate::code::confined::Root::open(folder)
        .ok()?
        .read(name, MAX_FILE_BYTES + 1)?;
    (bytes.len() as u64 <= MAX_FILE_BYTES).then_some(bytes)
}

/// Every regular file under `folder`, skipping links and rebuilt folders.
/// Errors when the folder holds more than `limit` files. Listed through
/// descriptors (`confined::Root::visit`): a folder swapped for a link to
/// somewhere else during the walk is never entered, so no name reported
/// stands for a file outside the folder.
pub(super) fn walk(folder: &Path, limit: usize) -> Result<BTreeSet<String>, AppError> {
    use crate::code::confined::{Kind, Root, Visit};
    let mut files = BTreeSet::new();
    let mut too_many = false;
    let Ok(root) = Root::open(folder) else {
        return Ok(files);
    };
    let _ = root.visit(|found| {
        if SKIP_DIRS.contains(&found.leaf()) {
            return Visit::Skip;
        }
        if found.kind == Kind::File {
            if let Some(name) = relative_name(Path::new(&found.name)) {
                files.insert(name);
            }
            if files.len() > limit {
                too_many = true;
                return Visit::Stop;
            }
        }
        Visit::Descend
    });
    if too_many {
        return Err(AppError::new(
            "code_review_too_large",
            "This folder has too many files to follow without git. Pick a smaller folder or make it a git repository.",
        ));
    }
    Ok(files)
}

/// Git on the folder's repository, always in a view of it
/// (`repo_git::View`: an index, a configuration and a `HEAD` of the app's
/// own over the working tree, run from the folder so paths are relative to
/// it and limited to it): the person's global configuration (their ignore
/// rules, their line endings), but nothing the repository's configuration
/// or index says is ever trusted (the agent writes both). One view serves
/// every command of a listing (it costs about a second on a large
/// repository), made on first use.
pub(super) struct Git<'a> {
    pub folder: &'a Path,
    /// The app's data folder, where a view is made (outside the jail).
    pub data: &'a Path,
    view: std::cell::OnceCell<Option<crate::code::repo_git::View>>,
}

impl<'a> Git<'a> {
    pub fn new(folder: &'a Path, data: &'a Path) -> Self {
        Self {
            folder,
            data,
            view: std::cell::OnceCell::new(),
        }
    }

    fn view(&self) -> Result<&crate::code::repo_git::View, AppError> {
        self.view
            .get_or_init(|| crate::code::repo_git::View::open(self.folder, true, self.data))
            .as_ref()
            .ok_or_else(|| {
                AppError::new(
                    "code_review_git_failed",
                    "This repository cannot be read safely.",
                )
            })
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>, AppError> {
        self.run_capped(args, crate::code::repo_git::DEFAULT_OUTPUT_BYTES)
    }

    /// [`Git::run`], git killed past `max_output` bytes of output.
    fn run_capped(&self, args: &[&str], max_output: u64) -> Result<Vec<u8>, AppError> {
        let view = self.view()?;
        // Never into a submodule: its own configuration would be read.
        let args: Vec<&str> = if args.first() == Some(&"diff") {
            let mut with = vec!["diff", "--ignore-submodules=all"];
            with.extend(&args[1..]);
            with
        } else {
            args.to_vec()
        };
        let output = crate::code::repo_git::output_capped(view.command().args(&args), max_output)
            .map_err(|error| {
            if error.kind() == std::io::ErrorKind::FileTooLarge {
                AppError::new(
                    "code_review_output_too_large",
                    "This is too large to read here.",
                )
            } else {
                AppError::new("code_review_git_failed", error.to_string())
            }
        })?;
        if !output.status.success() {
            return Err(AppError::new(
                "code_review_git_failed",
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(output.stdout)
    }

    /// The commit the folder is on, when it is in a repository that has one
    /// (resolved by the app, `repo_git::head_of`).
    #[cfg(test)]
    pub fn head(&self) -> Option<String> {
        crate::code::repo_git::head_of(self.folder)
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
            ".",
        ])?;
        names.extend(self.names(&[
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ])?);
        Ok(names)
    }

    /// What `head` (the review's base) holds at `name`, read without ever
    /// running a filter.
    pub fn base_entry(&self, head: &str, name: &str) -> Result<BaseEntry, AppError> {
        let listed = self.run(&["ls-tree", "-z", head, "--", name])?;
        let listed = String::from_utf8_lossy(&listed);
        let Some((meta, _)) = listed.split_once('\t') else {
            return Ok(BaseEntry::Absent);
        };
        let mut fields = meta.split(' ');
        // A folder or a submodule at that path is not a file to restore.
        let (_, Some("blob"), Some(oid)) = (fields.next(), fields.next(), fields.next()) else {
            return Ok(BaseEntry::Absent);
        };
        // A filter driver (Git LFS, for one) is never run here, so a file
        // routed to one cannot be put back as the person sees it. Which
        // files are routed is the base commit's say (`View::filtered`:
        // `check-attr --source`), never the working tree's.
        let filtered = match self.view()?.filtered(&[name.to_string()], head) {
            Ok(filtered) => filtered,
            Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
                return Ok(BaseEntry::Unknown);
            }
            Err(error) => return Err(AppError::new("code_review_git_failed", error.to_string())),
        };
        if !filtered.is_empty() {
            let pointer = self
                .run_capped(&["cat-file", "blob", oid], 1024)
                .ok()
                .and_then(|bytes| crate::code::repo_git::lfs_pointer(&bytes));
            return Ok(BaseEntry::Filtered { pointer });
        }
        // The bytes as committed: never through a filter the folder names.
        let spec = format!("{head}:./{name}");
        match self.run_capped(&["cat-file", "--filters", &spec], MAX_FILE_BYTES) {
            Ok(bytes) => Ok(BaseEntry::Content(bytes)),
            Err(error) if error.code == "code_review_output_too_large" => Ok(BaseEntry::TooLarge {
                oid: oid.to_string(),
            }),
            Err(error) => Err(error),
        }
    }

    /// The file as `head` has it, or `None` when `head` has no such file.
    /// A file the base routes to a filter, too large to read, or whose
    /// filter cannot be told (git older than 2.40) is refused.
    #[cfg(test)]
    pub fn file_at(&self, head: &str, name: &str) -> Result<Option<Vec<u8>>, AppError> {
        match self.base_entry(head, name)? {
            BaseEntry::Absent => Ok(None),
            BaseEntry::Content(bytes) => Ok(Some(bytes)),
            BaseEntry::Filtered { .. } => Err(filtered_refusal()),
            BaseEntry::TooLarge { .. } => Err(AppError::new(
                "code_review_output_too_large",
                "This is too large to read here.",
            )),
            BaseEntry::Unknown => Err(too_old()),
        }
    }

    /// What the base commit holds at `name`, every object on the way
    /// checked against its name (`View::verified_entry`); refused when one
    /// does not match.
    pub fn verified_entry(
        &self,
        head: &str,
        name: &str,
    ) -> Result<crate::code::repo_git::VerifiedEntry, AppError> {
        self.view()?.verified_entry(head, name).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                AppError::new(
                    "code_review_unverified",
                    "This file's starting content in the repository does not match what git recorded, so it is not put back here. Put it back with git once you have checked it.",
                )
            } else {
                AppError::new("code_review_git_failed", error.to_string())
            }
        })
    }

    /// Whether the attributes files differ from `base`
    /// (`View::attributes_changed`); false when no view can be made.
    pub fn attributes_changed(&self, base: &str) -> bool {
        self.view().is_ok_and(|view| view.attributes_changed(base))
    }

    /// Whether the folder's file has the content of the blob `oid`, hashed
    /// by git in a stream (`hash-object --no-filters`, the file opened
    /// through descriptors): for a file too large to read here.
    pub fn same_as_blob(&self, name: &str, oid: &str) -> bool {
        let Some(file) = crate::code::confined::Root::open(self.folder)
            .ok()
            .and_then(|root| root.file(name))
        else {
            return false;
        };
        let Ok(view) = self.view() else {
            return false;
        };
        crate::code::repo_git::output_from_file(
            view.command()
                .args(["hash-object", "--no-filters", "--stdin"]),
            file,
            crate::code::repo_git::GIT_LIMIT,
            1024,
        )
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| String::from_utf8_lossy(&output.stdout).trim() == oid)
    }
}

/// What a review's base holds at a name.
pub(super) enum BaseEntry {
    Absent,
    Content(Vec<u8>),
    /// Routed to a filter by the base commit's attributes; its Git LFS
    /// pointer (`sha256`, size) when it is one.
    Filtered {
        pointer: Option<(String, u64)>,
    },
    /// Too large to read here: compared by its blob id.
    TooLarge {
        oid: String,
    },
    /// Whether a filter applies cannot be told (git older than 2.40).
    Unknown,
}

pub(super) fn filtered_refusal() -> AppError {
    AppError::new(
        "code_review_filtered",
        "This file goes through a filter of the repository (Git LFS, for example). Put it back with git.",
    )
}

pub(super) fn too_old() -> AppError {
    AppError::new(
        "code_review_git_too_old",
        "Telling which files go through a filter needs git 2.40 or later. Update git to revert this file here.",
    )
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

/// ADR-0140 (final pass): the code review reads a folder the jail wrote
/// without running what it planted, and reads a past file as committed.
#[cfg(test)]
#[cfg(target_os = "macos")]
mod planted_tests {
    use super::Git;
    use crate::hermes_bridge::jailed_git::planted::{planted_repository, Plant};

    /// The review's git runs in a view of the app's own (`repo_git::View`):
    /// the repository's configuration is never read, so neither what the
    /// command's configuration outranks nor the programs `.git/config`
    /// defines (named by `.gitattributes` or `.git/info/attributes`) run.
    /// The scenarios of `jailed_git` (ADR-0140), on the merged review.
    #[test]
    fn the_review_runs_nothing_the_jail_planted() {
        for plant in [
            Plant::Neutralized,
            Plant::ProgramsInTheTree,
            Plant::Programs,
        ] {
            let planted = planted_repository(plant);
            planted.forget_marks();
            let data = tempfile::tempdir().unwrap();
            let git = Git::new(&planted.repo, data.path());
            let head = git.head().expect("a head");
            let changed = git.changed_since(&head).unwrap();
            let before = git.file_at(&head, "a.txt");
            let outputs = match &before {
                Ok(bytes) => vec![bytes.clone().unwrap_or_default()],
                Err(error) => vec![error.message.clone().into_bytes()],
            };
            planted.assert_untouched(&outputs);
            assert!(
                changed.contains("a.txt") && changed.contains("new.txt"),
                "{changed:?}"
            );
            if plant == Plant::Neutralized {
                assert_eq!(before.unwrap().as_deref(), Some(&b"one\n"[..]));
            }
        }
    }

    /// ADR-0140 (audit D5): a folder on the way replaced by a link to a
    /// folder outside is not read through.
    #[test]
    fn a_folder_replaced_by_a_link_is_not_read_through() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("work");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("id_ed25519"), "AUDIT-KEY-CONTENT").unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("d")).unwrap();
        assert_eq!(super::read_current(&folder, "d/id_ed25519"), None);
        std::fs::create_dir_all(folder.join("e")).unwrap();
        std::fs::write(folder.join("e/f.txt"), "inside").unwrap();
        assert_eq!(
            super::read_current(&folder, "e/f.txt").as_deref(),
            Some(&b"inside"[..])
        );
    }
}
