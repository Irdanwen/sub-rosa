//! The files of a working folder the structural tools may read, reached
//! only through descriptors (`code::confined`).
//!
//! The service runs outside the runtime's jail, in a folder the agent (and
//! whatever it left running) can rewrite while the service works: a folder
//! on the way can become a link to anywhere between two system calls. So
//! the folder is opened once ([`Folder::open`]), every folder below it is
//! opened from its parent with `O_DIRECTORY | O_NOFOLLOW`, every file with
//! `O_NOFOLLOW` and a size bound, and nothing is ever reached again by a
//! path. A link met anywhere is skipped when listing and refused when
//! reading or writing.
//!
//! What git would track or could is listed: the folder's `.gitignore` files
//! (read through the same descriptors), `.git/info/exclude` and the person's
//! global ignore file are honoured, even outside a repository; never `.git`,
//! never a credential file, never a file larger than source is. A walk is
//! bounded in files and by the request's [`Deadline`], and says when it was
//! cut.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use globset::{Glob, GlobMatcher};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::Match;

use super::lang::Lang;
use super::search::bad;
use crate::code::confined::{Kind, Read, Root};
use crate::domain::types::AppError;

/// Largest file read, in bytes: past this it is data, not source.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Most files a walk returns.
pub const MAX_FILES: usize = 20_000;
/// Longest a request's walk and parsing run together.
pub const REQUEST_BUDGET: Duration = Duration::from_secs(20);
/// Deepest folder a walk enters.
pub(crate) const MAX_DEPTH: usize = 64;

/// When a request must stop: shared by its walk and its parsing, checked
/// file by file.
#[derive(Clone, Copy, Debug)]
pub struct Deadline(Instant);

impl Deadline {
    #[must_use]
    pub fn after(budget: Duration) -> Self {
        Self(Instant::now() + budget)
    }

    #[must_use]
    pub fn passed(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// A file the walk found: its path under the folder, and its language.
#[derive(Clone, Debug)]
pub struct Entry {
    pub relative: PathBuf,
    pub lang: Lang,
}

pub struct Listing {
    pub files: Vec<Entry>,
    /// The walk stopped early (too many files, or out of time).
    pub truncated: bool,
}

/// A `path_glob` as the tools take it: relative to the folder, `**` across
/// folders (`src/**/*.ts`); a bare name matches at any depth (`*.rs`).
pub fn glob(pattern: Option<&str>) -> Result<Option<GlobMatcher>, AppError> {
    let Some(pattern) = pattern.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let pattern = pattern.trim_start_matches("./");
    let full = if pattern.contains('/') {
        pattern.to_string()
    } else {
        format!("**/{pattern}")
    };
    Glob::new(&full)
        .map(|glob| Some(glob.compile_matcher()))
        .map_err(|error| {
            bad(
                "code_structure_bad_glob",
                format!("path_glob is not a valid glob: {error}"),
            )
        })
}

/// Whether a path under the folder is one the tools may touch at all: plain
/// components only, no `.git`, nothing credential-shaped.
#[must_use]
pub fn allowed(relative: &Path) -> bool {
    !relative.as_os_str().is_empty()
        && relative.components().all(|component| match component {
            Component::Normal(name) => name != ".git",
            _ => false,
        })
        && !crate::path_confinement::is_sensitive_path(relative)
}

/// A relative path as `confined` names it (`a/b/c`).
fn name_of(relative: &Path) -> String {
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The refusal of a path the tools may not touch.
fn outside() -> AppError {
    AppError::new(
        "code_structure_outside",
        "That path is outside the working folder, inside .git, or a credential file.",
    )
}

fn read_failed(error: impl std::fmt::Display) -> AppError {
    bad("code_structure_read_failed", error.to_string())
}

/// The ignore rules of one folder level: its `.gitignore`, built from what
/// was read through its descriptor.
fn rules_of(dir: &Root, absolute: &Path) -> Option<Gitignore> {
    read_rules(dir, absolute).ok().flatten()
}

/// [`rules_of`], saying when the file could not be read (a walk that went
/// on without its rules would list what it ignores).
fn read_rules(dir: &Root, absolute: &Path) -> Result<Option<Gitignore>, ()> {
    match dir.read_file(".gitignore", MAX_FILE_BYTES) {
        Ok(Read::Bytes(bytes)) => Ok(rules_from(absolute, &bytes)),
        Ok(_) => Ok(None),
        Err(_) => Err(()),
    }
}

fn rules_from(base: &Path, bytes: &[u8]) -> Option<Gitignore> {
    let mut builder = GitignoreBuilder::new(base);
    for line in String::from_utf8_lossy(bytes).lines() {
        let _ = builder.add_line(None, line);
    }
    builder.build().ok().filter(|rules| !rules.is_empty())
}

/// The working folder, held open by its descriptor.
pub struct Folder {
    root: Root,
    path: PathBuf,
    exclude: Option<Gitignore>,
    global: Gitignore,
}

impl Folder {
    /// Opens `path` (canonical) itself, never through a link.
    pub fn open(path: &Path) -> Result<Self, AppError> {
        let root = Root::open(path).map_err(read_failed)?;
        let exclude = root.folder(".git/info").ok().flatten().and_then(|info| {
            match info.read_file("exclude", MAX_FILE_BYTES) {
                Ok(Read::Bytes(bytes)) => rules_from(path, &bytes),
                _ => None,
            }
        });
        Ok(Self {
            root,
            path: path.to_path_buf(),
            exclude,
            global: Gitignore::global().0,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn root(&self) -> &Root {
        &self.root
    }

    /// Whether `relative` is ignored, given the levels' rules from the
    /// folder down to its parent (the deepest that matches decides).
    fn ignored_by(&self, levels: &[Option<Gitignore>], relative: &Path, is_dir: bool) -> bool {
        let absolute = self.path.join(relative);
        for rules in levels.iter().rev().flatten() {
            match rules.matched(&absolute, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        for rules in self.exclude.iter() {
            match rules.matched(&absolute, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        self.global.matched(relative, is_dir).is_ignore()
    }

    /// Whether a file of the folder is ignored (its folders included), the
    /// rules read through descriptors.
    pub fn ignored(&self, relative: &Path) -> Result<bool, AppError> {
        let mut levels = vec![rules_of(&self.root, &self.path)];
        let mut current = PathBuf::new();
        let parts: Vec<_> = relative.components().collect();
        for (index, part) in parts.iter().enumerate() {
            current.push(part.as_os_str());
            let is_dir = index + 1 < parts.len();
            if self.ignored_by(&levels, &current, is_dir) {
                return Ok(true);
            }
            if is_dir {
                let dir = self
                    .root
                    .folder(&name_of(&current))
                    .map_err(|_| outside())?
                    .ok_or_else(|| read_failed("no such folder"))?;
                levels.push(rules_of(&dir, &self.path.join(&current)));
            }
        }
        Ok(false)
    }

    /// The source files in one of `langs` (every known language when
    /// empty) that `glob` matches.
    #[must_use]
    pub fn files(&self, langs: &[Lang], glob: Option<&GlobMatcher>, deadline: Deadline) -> Listing {
        let (found, truncated) = self.walk(deadline, &mut |child| {
            let Some(lang) = Lang::from_path(child) else {
                return false;
            };
            (langs.is_empty() || langs.contains(&lang))
                && glob.is_none_or(|glob| glob.is_match(child))
        });
        let files = found
            .into_iter()
            .filter_map(|relative| {
                let lang = Lang::from_path(&relative)?;
                Some(Entry { relative, lang })
            })
            .collect();
        Listing { files, truncated }
    }

    /// Every file of the folder `keep` takes (any language, or none),
    /// sorted, and whether the walk was cut: the code wiki's reading (lot
    /// C8.3) goes through the same descriptors and ignore rules as the
    /// structural tools.
    #[must_use]
    pub fn every_file(
        &self,
        deadline: Deadline,
        keep: &mut dyn FnMut(&Path) -> bool,
    ) -> (Vec<PathBuf>, bool) {
        self.walk(deadline, keep)
    }

    fn walk(
        &self,
        deadline: Deadline,
        keep: &mut dyn FnMut(&Path) -> bool,
    ) -> (Vec<PathBuf>, bool) {
        let mut files = Vec::new();
        let mut truncated = false;
        // Folders still to list, by name, with the rules of the levels
        // above them: each is opened again from the root's descriptor when
        // its turn comes, so the walk holds a handful of descriptors however
        // wide the folder is. A folder that cannot be opened or read (a
        // link swapped in, too many files open) cuts the walk, said as
        // `truncated`, never skipped in silence.
        let mut stack: Vec<(PathBuf, Vec<Option<Gitignore>>)> = vec![(PathBuf::new(), Vec::new())];
        while let Some((relative, mut levels)) = stack.pop() {
            if deadline.passed() || files.len() >= MAX_FILES {
                truncated = true;
                break;
            }
            let opened;
            let dir = if relative.as_os_str().is_empty() {
                &self.root
            } else {
                match self.root.folder(&name_of(&relative)) {
                    Ok(Some(dir)) => {
                        opened = dir;
                        &opened
                    }
                    // Gone since it was listed.
                    Ok(None) => continue,
                    Err(_) => {
                        truncated = true;
                        continue;
                    }
                }
            };
            match read_rules(dir, &self.path.join(&relative)) {
                Ok(rules) => levels.push(rules),
                Err(()) => {
                    truncated = true;
                    continue;
                }
            }
            let Ok(mut entries) = dir.entries() else {
                truncated = true;
                continue;
            };
            entries.sort_by(|a, b| b.0.cmp(&a.0));
            for (name, kind) in entries {
                if name == ".git" {
                    continue;
                }
                let child = relative.join(&name);
                if !allowed(&child) {
                    continue;
                }
                match kind {
                    Kind::Folder => {
                        if levels.len() >= MAX_DEPTH || self.ignored_by(&levels, &child, true) {
                            continue;
                        }
                        stack.push((child, levels.clone()));
                    }
                    Kind::File => {
                        if !keep(&child) || self.ignored_by(&levels, &child, false) {
                            continue;
                        }
                        files.push(child);
                    }
                    _ => {}
                }
            }
        }
        files.sort();
        (files, truncated)
    }

    /// The bytes of a file of the folder, through descriptors. `None` for a
    /// file that is missing, too large or not a file.
    pub fn read_bytes(&self, relative: &Path) -> Result<Option<Vec<u8>>, AppError> {
        if !allowed(relative) {
            return Err(outside());
        }
        match self.root.read_file(&name_of(relative), MAX_FILE_BYTES) {
            Ok(Read::Bytes(bytes)) => Ok(Some(bytes)),
            Ok(_) => Ok(None),
            Err(crate::code::confined::Refusal::Io(error)) => Err(read_failed(error)),
            Err(_) => Err(outside()),
        }
    }

    /// [`Self::read_bytes`] as text; `None` too for a file that is not UTF-8.
    pub fn read(&self, relative: &Path) -> Result<Option<String>, AppError> {
        Ok(self
            .read_bytes(relative)?
            .and_then(|bytes| String::from_utf8(bytes).ok()))
    }

    /// `confined`'s name of a path under the folder.
    #[must_use]
    pub fn name(relative: &Path) -> String {
        name_of(relative)
    }
}

/// A path the agent gave, absolute or relative to the folder, as a path
/// under the folder.
pub fn relative_to(root: &Path, given: &str) -> Result<PathBuf, AppError> {
    let given = Path::new(given.trim());
    let relative = if given.is_absolute() {
        given
            .strip_prefix(root)
            .map(Path::to_path_buf)
            .map_err(|_| outside())?
    } else {
        given
            .components()
            .filter(|component| !matches!(component, Component::CurDir))
            .collect()
    };
    if !allowed(&relative) {
        return Err(outside());
    }
    Ok(relative)
}
