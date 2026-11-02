//! Where a path points (ADR-0126, `external_directory`): resolved against
//! the folder the command runs in, `~` expanded, `.` and `..` folded, and
//! the longest part of it that exists followed through its links, so a
//! link in the project that points out of it counts as out of it.

use std::path::{Component, Path, PathBuf};

/// What a path is to the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Inside the project, and none of the below.
    Inside,
    /// The project folder itself, or its history (`.git`): a command that
    /// writes there cannot be undone by the timeline.
    Protected,
    /// Outside the project, resolved (`~` shown for the home folder).
    Outside(PathBuf),
    /// A device every command may use (`/dev/null`, a standard stream).
    Device,
}

/// The devices a command may name without leaving the project.
fn is_device(path: &Path) -> bool {
    let text = path.to_string_lossy();
    matches!(
        text.as_ref(),
        "/dev/null"
            | "/dev/stdin"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/tty"
            | "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
    ) || text
        .strip_prefix("/dev/fd/")
        .is_some_and(|fd| !fd.is_empty() && fd.chars().all(|c| c.is_ascii_digit()))
}

/// `raw` (as the command wrote it, `~` not yet expanded) made absolute
/// against `cwd`, with `.` and `..` folded without touching the disk.
#[must_use]
pub fn absolute(raw: &str, cwd: &Path, home: &Path) -> PathBuf {
    let expanded = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if raw.starts_with('~') {
        // `~user`: another person's home, outside by construction.
        PathBuf::from("/").join(raw)
    } else {
        PathBuf::from(raw)
    };
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The path as the disk sees it: its longest existing ancestor
/// canonicalized (links followed, `/tmp` read as `/private/tmp`), the rest
/// appended as written.
#[must_use]
pub fn real(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            let mut out = canonical;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (
            existing.file_name().map(ToOwned::to_owned),
            existing.parent(),
        ) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether a glob segment could name `.git` (`.*`, `.g*`, `.gi?`). The
/// shell matches a leading dot only when the pattern writes it, so `*`
/// never does; a bracket class after the dot is taken as one that could.
fn may_name_git(segment: &str) -> bool {
    segment.starts_with('.')
        && (segment.contains('[')
            || (segment.contains(['*', '?']) && super::glob::matches(segment, ".git")))
}

/// Where `raw` points, for a command running in `cwd` of the project
/// `root` (canonical). `None` root: no project is known, everything is
/// outside.
#[must_use]
pub fn place(raw: &str, cwd: &Path, home: &Path, root: Option<&Path>) -> Place {
    let absolute = absolute(raw, cwd, home);
    if is_device(&absolute) {
        return Place::Device;
    }
    let resolved = real(&absolute);
    if is_device(&resolved) {
        return Place::Device;
    }
    let Some(root) = root else {
        return Place::Outside(shown(&resolved, home));
    };
    let Ok(relative) = resolved.strip_prefix(root) else {
        return Place::Outside(shown(&resolved, home));
    };
    let mut parts = relative.components();
    match parts.next() {
        None => Place::Protected,
        Some(Component::Normal(first)) => {
            let first = first.to_string_lossy();
            if first == ".git" || may_name_git(&first) {
                Place::Protected
            } else {
                Place::Inside
            }
        }
        Some(_) => Place::Inside,
    }
}

/// A path as a person reads it: under the home folder, with `~`.
#[must_use]
pub fn shown(path: &Path, home: &Path) -> PathBuf {
    let home_real = real(home);
    for base in [home, home_real.as_path()] {
        if let Ok(rest) = path.strip_prefix(base) {
            return if rest.as_os_str().is_empty() {
                PathBuf::from("~")
            } else {
                Path::new("~").join(rest)
            };
        }
    }
    path.to_path_buf()
}

/// Whether a literal word reads as a path: absolute, from the home folder,
/// relative with a `/`, or `.` and `..`. A URL is not one.
#[must_use]
pub fn looks_like_path(word: &str) -> bool {
    if word.is_empty() || word.contains("://") {
        return false;
    }
    word.starts_with('/')
        || word.starts_with('~')
        || word == "."
        || word == ".."
        || word.starts_with("./")
        || word.starts_with("../")
        || word.contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_placed_after_folding_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("project");
        let home = base.join("home");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let at = |raw: &str| place(raw, &root, &home, Some(&root));
        assert_eq!(at("src/main.rs"), Place::Inside);
        assert_eq!(at("./new/file"), Place::Inside);
        assert_eq!(at("src/../src/x"), Place::Inside);
        assert_eq!(at("."), Place::Protected);
        assert_eq!(at(".git/config"), Place::Protected);
        assert_eq!(at(".*"), Place::Protected);
        assert_eq!(at(".g*"), Place::Protected);
        assert_eq!(at(".github/x"), Place::Inside);
        assert_eq!(at("*"), Place::Inside);
        assert_eq!(at(".."), Place::Outside(base.clone()));
        assert_eq!(at("~"), Place::Outside(PathBuf::from("~")));
        assert_eq!(
            at("~/.ssh/id_rsa"),
            Place::Outside(PathBuf::from("~/.ssh/id_rsa"))
        );
        assert_eq!(at("/dev/null"), Place::Device);
        assert_eq!(
            at("/etc/passwd"),
            Place::Outside(real(Path::new("/etc/passwd")))
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&home, root.join("out")).unwrap();
            assert_eq!(at("out/x"), Place::Outside(PathBuf::from("~/x")));
        }
    }

    #[test]
    fn a_url_is_no_path() {
        assert!(looks_like_path("src/x.rs"));
        assert!(looks_like_path("~"));
        assert!(!looks_like_path("https://example.com/x"));
        assert!(!looks_like_path("main"));
    }
}
