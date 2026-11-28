//! Starting Python over the runtime's code in a test (H1 of the second
//! audit of C8.3, a defect of C8.1's tests).
//!
//! Importing the runtime's modules runs its code: `tools.process_registry`
//! builds its registry, which opens `get_hermes_home()/state.db` for
//! writing (WAL, a table, an `UPDATE` of abandoned delegations), and
//! `get_hermes_home()` is `~/.hermes` when no `HERMES_HOME` is named. A
//! test once wrote the person's own `~/.hermes/state.db` that way, and the
//! bytecode of the system's Python into the installed runtime.
//!
//! Every test that starts Python over the runtime's code goes through
//! [`command`]: it refuses to start unless `HERMES_HOME` and `HOME` are
//! both under a temporary folder, and it never writes bytecode (`-B`,
//! which `-I` does not cancel, and `PYTHONDONTWRITEBYTECODE`). [`homes`]
//! makes a pair of fresh homes in one. The unit tests use it as
//! `crate::code::test_runtime_python`; an integration test includes this same
//! file by `#[path]`.

#![allow(dead_code, clippy::expect_used, clippy::unwrap_used)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The folders a test's homes may live under: this process's temporary
/// folder (`TMPDIR`), the system's (`/private/tmp`) and macOS's per-user
/// ones (`/private/var/folders`), each resolved.
fn temporary_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for root in [
        std::env::temp_dir(),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/private/var/folders"),
    ] {
        if let Ok(resolved) = std::fs::canonicalize(&root) {
            if !roots.contains(&resolved) {
                roots.push(resolved);
            }
        }
    }
    roots
}

/// Whether `path` lies strictly inside a temporary folder, resolved (it
/// must exist): never the folder itself, never a relative path, never a
/// path a link leads out of one.
#[must_use]
pub fn under_temporary(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(resolved) = std::fs::canonicalize(path) else {
        return false;
    };
    temporary_roots()
        .iter()
        .any(|root| resolved != *root && resolved.starts_with(root))
}

/// `python`, to run over the runtime's code with `HERMES_HOME` and `HOME`
/// both named, both under a temporary folder, and no bytecode written.
/// Refused (nothing started) otherwise.
///
/// # Errors
/// When a home is not inside a temporary folder.
pub fn command(
    python: impl AsRef<OsStr>,
    hermes_home: &Path,
    home: &Path,
) -> Result<Command, String> {
    for (name, path) in [("HERMES_HOME", hermes_home), ("HOME", home)] {
        if !under_temporary(path) {
            return Err(format!(
                "refused to start Python over the runtime's code: {name} {} is not inside a temporary folder",
                path.display()
            ));
        }
    }
    let mut command = Command::new(python);
    command
        .arg("-B")
        .env("HERMES_HOME", hermes_home)
        .env("HOME", home)
        .env("PYTHONDONTWRITEBYTECODE", "1");
    Ok(command)
}

/// A fresh `HOME`, and a `HERMES_HOME` inside it, in a temporary folder;
/// both go when this is dropped.
pub struct Homes {
    _dir: tempfile::TempDir,
    pub home: PathBuf,
    pub hermes_home: PathBuf,
}

/// Fresh homes for one Python run.
///
/// # Panics
/// When no temporary folder can be made.
#[must_use]
pub fn homes() -> Homes {
    let dir = tempfile::Builder::new()
        .prefix("subrosa-test-home-")
        .tempdir()
        .expect("a temporary folder");
    let home = std::fs::canonicalize(dir.path()).expect("the temporary folder");
    let hermes_home = home.join(".hermes");
    std::fs::create_dir_all(&hermes_home).expect("the test's HERMES_HOME");
    Homes {
        _dir: dir,
        home,
        hermes_home,
    }
}

impl Homes {
    /// [`command`] in these homes.
    ///
    /// # Panics
    /// Never for homes [`homes`] made (they are temporary).
    #[must_use]
    pub fn python(&self, python: impl AsRef<OsStr>) -> Command {
        command(python, &self.hermes_home, &self.home).expect("the test's homes are temporary")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard refuses the person's own homes, a relative path, a
    /// missing one and the system's temporary folder itself; it lets a fresh pair of
    /// homes through, which then name both variables and write no bytecode.
    #[test]
    fn python_over_the_runtime_starts_only_in_temporary_homes() {
        let person = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
        let temporary = homes();
        let real_hermes = person.join(".hermes");
        for (hermes_home, home) in [
            (real_hermes.as_path(), temporary.home.as_path()),
            (temporary.hermes_home.as_path(), person.as_path()),
            (Path::new(".hermes"), temporary.home.as_path()),
            (
                Path::new("/nowhere/at/all/.hermes"),
                temporary.home.as_path(),
            ),
            (Path::new("/private/tmp"), temporary.home.as_path()),
        ] {
            let refused = command("python3", hermes_home, home);
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|why| why.starts_with("refused")),
                "{} / {}: {:?}",
                hermes_home.display(),
                home.display(),
                refused.map(|c| format!("{c:?}"))
            );
        }
        // A link out of a temporary folder is followed, and refused.
        let link = temporary.home.join("out");
        std::os::unix::fs::symlink(&person, &link).unwrap();
        assert!(!under_temporary(&link));
        let python = temporary.python("python3");
        let envs: Vec<_> = python
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(OsStr::to_owned)))
            .collect();
        let value = |key: &str| {
            envs.iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| v.clone())
        };
        assert_eq!(
            value("HERMES_HOME"),
            Some(temporary.hermes_home.clone().into())
        );
        assert_eq!(value("HOME"), Some(temporary.home.clone().into()));
        assert_eq!(value("PYTHONDONTWRITEBYTECODE"), Some("1".into()));
        assert_eq!(python.get_args().next(), Some(OsStr::new("-B")));
    }
}
