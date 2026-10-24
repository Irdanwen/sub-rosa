//! The files of a working folder the structural tools may read: what git
//! would track or could (`.gitignore`, `.git/info/exclude` and the global
//! ignore file are honoured, even outside a repository), never `.git`,
//! never a link, never a credential store, never a file too large to be
//! source. Bounded in files and in time, and said when it was cut.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use globset::{Glob, GlobMatcher};

use super::lang::Lang;
use crate::domain::types::AppError;

/// Largest file read, in bytes: past this it is data, not source.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Most files a walk returns.
pub const MAX_FILES: usize = 20_000;
/// Longest a walk runs.
const WALK_BUDGET: Duration = Duration::from_secs(20);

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
            AppError::new(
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

/// The source files under `root` in one of `langs` (every known language
/// when empty) that `glob` matches.
#[must_use]
pub fn files(root: &Path, langs: &[Lang], glob: Option<&GlobMatcher>) -> Listing {
    let started = Instant::now();
    let mut files = Vec::new();
    let mut truncated = false;
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(true)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    for entry in walker.flatten() {
        if started.elapsed() > WALK_BUDGET || files.len() >= MAX_FILES {
            truncated = true;
            break;
        }
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else {
            continue;
        };
        let Some(lang) = Lang::from_path(relative) else {
            continue;
        };
        if !(langs.is_empty() || langs.contains(&lang)) || !allowed(relative) {
            continue;
        }
        if glob.is_some_and(|glob| !glob.is_match(relative)) {
            continue;
        }
        if entry
            .metadata()
            .map_or(true, |meta| meta.len() > MAX_FILE_BYTES)
        {
            continue;
        }
        files.push(Entry {
            relative: relative.to_path_buf(),
            lang,
        });
    }
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    Listing { files, truncated }
}

/// The refusal of a path the tools may not touch. The tools' messages are
/// for the agent, never shown on screen, so they stay out of the catalog
/// (`search::bad`, not a literal `AppError::new`).
fn outside() -> AppError {
    super::search::bad(
        "code_structure_outside",
        "That path is outside the working folder, inside .git, or a credential file.",
    )
}

/// Reads a file of the folder as text, refusing a link at any level and a
/// path that leaves the folder once resolved. `None` for a file that is not
/// UTF-8 or is too large.
pub fn read(root: &Path, relative: &Path) -> Result<Option<String>, AppError> {
    let path = resolve(root, relative)?;
    let meta = std::fs::metadata(&path)
        .map_err(|error| AppError::new("code_structure_read_failed", error.to_string()))?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Ok(None);
    }
    let bytes = std::fs::read(&path)
        .map_err(|error| AppError::new("code_structure_read_failed", error.to_string()))?;
    Ok(String::from_utf8(bytes).ok())
}

/// `root/relative`, once proven to be a plain file path inside `root` with
/// no link on the way. `root` is canonical.
pub fn resolve(root: &Path, relative: &Path) -> Result<PathBuf, AppError> {
    let deny = outside;
    if relative.is_absolute() || !allowed(relative) {
        return Err(deny());
    }
    let path = root.join(relative);
    let canonical = path
        .canonicalize()
        .map_err(|error| AppError::new("code_structure_read_failed", error.to_string()))?;
    if canonical != path || !crate::path_confinement::is_confined(root, &canonical) {
        return Err(deny());
    }
    Ok(path)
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
