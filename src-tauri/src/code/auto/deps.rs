//! The project's dependency folders, lent to a run in Auto read-only (lot
//! C8.1, pass 3, ADR-0141 addendum "the verdict in a clean tree").
//!
//! A project's `node_modules/`, `.venv/` or `venv/` is what its tests need
//! and what no clean tree can rebuild offline. So the clean verdict reads
//! them where they are, and a run in Auto never writes them: its jail
//! denies every write there for the whole run (`super::lock`), and their
//! print (each entry's path, kind, size, modification time and link
//! target, bounded) is taken when the lock is laid and taken again at the
//! verdict. A print that differs, or one that could not be taken (past the
//! bound, a link out of the folder), makes the verdict not verifiable,
//! with the reason: an added `.pth`, a patched `_pytest`, a package
//! changed under the tests.
//!
//! The same principle as the checks' lent folders of lot C7.3 (pass 2,
//! `council::checks::deps` on its branch), in a minimal form: the two are
//! to be unified when P7 merges (`_pilot/suivis.md`).

use std::path::{Path, PathBuf};

use sha2::Digest as _;

/// The dependency folders, at the top of the project. A closed list.
pub const DEP_DIRS: &[&str] = &["node_modules", ".venv", "venv"];

/// The most entries one folder is printed over.
const MAX_ENTRIES: usize = 400_000;

/// What a folder's print is when it cannot be taken.
pub const UNPRINTABLE: &str = "unprintable";

/// The print of each dependency folder present at the top of `root`:
/// `(name, print)`, sorted by name. A folder absent is left out (and stays
/// absent: the jail refuses its creation).
#[must_use]
pub fn print(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for name in DEP_DIRS {
        let path = root.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        out.push(((*name).to_string(), print_one(root, &path, &meta)));
    }
    out.sort();
    out
}

/// The variable that names, at the app's (or the command line's) launch,
/// a Python environment outside the project the clean verdict runs the
/// tests with (`<env>/bin/python`): the person's choice, never the run's
/// (the run's variables never reach the app). Lent and printed like a
/// dependency folder.
pub const PYTHON_ENV: &str = "SUBROSA_VERDICT_PYTHON";

/// The environment [`PYTHON_ENV`] names, if it is an interpreter outside
/// `root`: (the interpreter, the environment's folder).
#[must_use]
pub fn named_python(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let python = PathBuf::from(std::env::var_os(PYTHON_ENV)?);
    if !python.is_absolute() || !python.exists() {
        return None;
    }
    let prefix = python.parent()?.parent()?.to_path_buf();
    let real = std::fs::canonicalize(&prefix).ok()?;
    let project = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    (!real.starts_with(&project)).then_some((python, real))
}

/// [`print`], and the named environment's print (`python-env`).
#[must_use]
pub fn print_all(root: &Path) -> Vec<(String, String)> {
    let mut out = print(root);
    if let Some((_, prefix)) = named_python(root) {
        if let Ok(meta) = std::fs::symlink_metadata(&prefix) {
            out.push(("python-env".into(), print_one(root, &prefix, &meta)));
        }
    }
    out.sort();
    out
}

/// The dependency folders present at the top of `root`, as the kernel
/// reaches them (a folder that is a link is lent at its target too).
#[must_use]
pub fn present(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for name in DEP_DIRS {
        let path = root.join(name);
        if std::fs::symlink_metadata(&path).is_ok() {
            if let Ok(real) = std::fs::canonicalize(&path) {
                if real != path {
                    out.push(real);
                }
            }
            out.push(path);
        }
    }
    out
}

fn print_one(root: &Path, path: &Path, meta: &std::fs::Metadata) -> String {
    let mut hasher = sha2::Sha256::new();
    let folder = if meta.file_type().is_symlink() {
        // A dependency folder that is a link: lent at its target, which must
        // not be the project's (the run writes the project).
        let Ok(target) = std::fs::canonicalize(path) else {
            return UNPRINTABLE.into();
        };
        let project = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        if target.starts_with(&project) {
            return UNPRINTABLE.into();
        }
        hasher.update(b"link:");
        hasher.update(target.to_string_lossy().as_bytes());
        target
    } else if meta.is_dir() {
        path.to_path_buf()
    } else {
        return UNPRINTABLE.into();
    };
    let mut entries = Vec::new();
    let mut stack = vec![folder.clone()];
    while let Some(next) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&next) else {
            return UNPRINTABLE.into();
        };
        for entry in read.flatten() {
            if entries.len() >= MAX_ENTRIES {
                return UNPRINTABLE.into();
            }
            let at = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&at) else {
                return UNPRINTABLE.into();
            };
            let relative = at
                .strip_prefix(&folder)
                .map(|rel| rel.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kind = meta.file_type();
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            let line = if kind.is_symlink() {
                let target = std::fs::read_link(&at)
                    .map(|target| target.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("l {relative} {target}\n")
            } else if kind.is_dir() {
                stack.push(at.clone());
                format!("d {relative}\n")
            } else {
                format!("f {relative} {} {modified}\n", meta.len())
            };
            entries.push(line);
        }
    }
    entries.sort();
    for line in &entries {
        hasher.update(line.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Why the prints differ, `None` when they are the same and printable.
#[must_use]
pub fn changed(before: &[(String, String)], after: &[(String, String)]) -> Option<String> {
    for (name, print) in before.iter().chain(after) {
        if print == UNPRINTABLE {
            return Some(crate::tr!("{name} could not be printed", name = name));
        }
    }
    let names = |prints: &[(String, String)]| -> Vec<String> {
        prints.iter().map(|(name, _)| name.clone()).collect()
    };
    if names(before) != names(after) {
        return Some(crate::tr!("a dependency folder appeared or went"));
    }
    before
        .iter()
        .zip(after)
        .find(|((_, a), (_, b))| a != b)
        .map(|((name, _), _)| crate::tr!("{name} changed during the run", name = name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn a_file_added_to_a_lent_folder_changes_its_print() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let site = root.join(".venv/lib/python3.12/site-packages");
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("ok.py"), "x = 1\n").unwrap();
        let before = print(&root);
        assert_eq!(changed(&before, &print(&root)), None);
        std::fs::write(site.join("zz.pth"), "import evil\n").unwrap();
        let after = print(&root);
        assert_eq!(
            changed(&before, &after).as_deref(),
            Some(".venv changed during the run")
        );
        // A folder that points back into the project is never lent.
        std::fs::create_dir_all(root.join("src/nm")).unwrap();
        std::os::unix::fs::symlink(root.join("src/nm"), root.join("node_modules")).unwrap();
        assert!(changed(&print(&root), &print(&root)).is_some());
    }
}
