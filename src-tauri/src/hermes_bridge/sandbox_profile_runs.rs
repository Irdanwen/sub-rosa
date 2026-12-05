//! The run folders' locks, sweep and removal (lot C8.1, passes 6 and 7).
//! A part of [`super`] (`sandbox_profile.rs`), apart for its size.

use super::*;

/// The locks this process holds on its live run folders (lot C8.1, pass 6):
/// one `flock` per folder, held while the run lives, given back by an unlock
/// when it ends (`file_lock::Locked`), or when the process does.
pub(super) static HELD: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, crate::file_lock::Locked>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Whether `file` (a folder opened) takes `flock`'s exclusive lock now.
#[cfg(unix)]
pub(super) fn try_lock(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd as _;
    // SAFETY: a file descriptor this process owns.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// Windows has no `flock` on a folder (lot X1): never taken, so a sweep
/// takes every folder for a live run's and removes none, and [`hold`]
/// fails. The run folders belong to the macOS jail, which Windows has not.
#[cfg(not(unix))]
pub(super) fn try_lock(_file: &std::fs::File) -> bool {
    false
}

/// The folder `dir` opened to be locked; on Windows an error that says
/// so, never a lock that would not hold (lot X1).
fn open_to_lock(dir: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(not(unix))]
    {
        let _ = dir;
        Err(crate::hermes_bridge::process_kill::not_on_windows())
    }
    #[cfg(unix)]
    std::fs::File::open(dir)
}

/// Holds the run folder `dir`'s lock in this process (once).
pub(super) fn hold(dir: &Path) -> std::io::Result<()> {
    let mut held = HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if held.contains_key(dir) {
        return Ok(());
    }
    let file = open_to_lock(dir)?;
    if !try_lock(&file) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "a live run holds this folder",
        ));
    }
    held.insert(dir.to_path_buf(), crate::file_lock::Locked::new(file));
    Ok(())
}

/// [`hold`], for a test's other process (pass 7).
#[cfg(test)]
pub(crate) fn hold_for_tests(dir: &Path) -> std::io::Result<()> {
    hold(dir)
}

/// Releases the run folder `dir`'s lock.
pub(super) fn release(dir: &Path) {
    HELD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(dir);
}

/// The root's own lock, around a sweep or a run folder's making. None on
/// Windows (no `flock`): a sweep then removes nothing (lot X1).
#[cfg(not(unix))]
pub(super) fn root_lock(_root: &Path) -> Option<crate::file_lock::Locked> {
    None
}

/// [`root_lock`] on macOS and Linux.
#[cfg(unix)]
pub(super) fn root_lock(root: &Path) -> Option<crate::file_lock::Locked> {
    use std::os::fd::AsRawFd as _;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(".lock"))
        .ok()?;
    // SAFETY: a file descriptor this process owns.
    (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0)
        .then(|| crate::file_lock::Locked::new(file))
}

/// Whether `name` is a run's own folder (`sr-jc…`, `sr-wc…`, pass 7): never
/// a folder several processes share (`sr-jail`), which no sweep touches.
pub(super) fn is_run_folder(name: &str) -> bool {
    name.starts_with("sr-jc") || name.starts_with("sr-wc")
}

/// Removes the run folders under `root` that no live run holds (lot C8.1,
/// pass 6): a folder whose lock is free is a dead run's (killed, or a test
/// that ended), never one a live run holds. A link in a folder's place is
/// removed as a link, never followed. The names it removed.
pub(crate) fn sweep_run_folders(root: &Path) -> Vec<String> {
    let mut removed = Vec::new();
    let Some(_root) = root_lock(root) else {
        return removed;
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_run_folder(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_dir() {
            if std::fs::remove_file(&path).is_ok() {
                removed.push(name);
            }
            continue;
        }
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        if !try_lock(&file) {
            continue;
        }
        let file = crate::file_lock::Locked::new(file);
        if std::fs::remove_dir_all(&path).is_ok() {
            removed.push(name);
        }
        drop(file);
    }
    removed
}

/// Makes the run folder `dir` fresh under the root's lock and holds its
/// lock: emptied when no live run holds it, an error when one does.
pub(super) fn fresh_held(dir: &Path) -> std::io::Result<()> {
    if dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        let file = open_to_lock(dir)?;
        let mine = HELD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(dir);
        if !mine && !try_lock(&file) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "a live run holds this folder",
            ));
        }
        release(dir);
        // Given back by an unlock (a no-op when this process held it through
        // `HELD`, whose own unlock went with `release`).
        drop(crate::file_lock::Locked::new(file));
        std::fs::remove_dir_all(dir)?;
    }
    create_private_dir(dir)?;
    hold(dir)
}

/// Makes the run's temp and scratch folders fresh (emptied, private, held)
/// for a run's start, under the app's root; sweeps the dead runs' folders
/// first, and removes the legacy shared folder.
pub(crate) fn fresh_run_folders(name: &str) -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let base = std::fs::canonicalize(&base).unwrap_or(base);
    let legacy = base.join(LEGACY_CLI_JAIL_TMP_NAME);
    if legacy.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        let _ = std::fs::remove_dir_all(&legacy);
    }
    let root = runs_root_real();
    sweep_run_folders(&root);
    sweep_run_folders(&workdirs_root_real());
    let _root = root_lock(&root);
    let tmp = root.join(name);
    for dir in std::iter::once(tmp.clone()).chain(run_workdir_for(&tmp)) {
        fresh_held(&dir)?;
    }
    Ok(tmp)
}

/// Removes the run's temp and scratch folders at its end, and their locks.
pub(crate) fn remove_run_folders(name: &str) {
    let tmp = runs_root_real().join(name);
    for dir in std::iter::once(tmp.clone()).chain(run_workdir_for(&tmp)) {
        release(&dir);
        if dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// A test's run folder under the app's root (lot C8.1, pass 6), held as a
/// live run's is: removed with the test, never swept while it runs.
#[cfg(test)]
pub(crate) struct TestRunDir {
    _lock: crate::file_lock::Locked,
    dir: tempfile::TempDir,
}

#[cfg(test)]
impl TestRunDir {
    #[must_use]
    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// [`TestRunDir`] named `prefix…`.
#[cfg(test)]
pub(crate) fn test_run_dir(prefix: &str) -> TestRunDir {
    // A scratch folder under its own root (pass 7), a temp folder under the
    // runs root.
    let root = if prefix.starts_with("sr-wc") {
        workdirs_root_real()
    } else {
        runs_root_real()
    };
    let _root = root_lock(&root);
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&root)
        .expect("a test's run folder");
    let lock = std::fs::File::open(dir.path()).expect("its lock");
    assert!(try_lock(&lock));
    TestRunDir {
        _lock: crate::file_lock::Locked::new(lock),
        dir,
    }
}

/// The run's own scratch folder, told to a code run (lot C8.1, pass 5): a
/// folder the app made for this run, apart from the `TMPDIR` where the
/// runtime keeps what it runs itself (its shell snapshot).
pub(crate) fn workdir_hint(workdir: &Path) -> String {
    format!(
        "Your own scratch folder for this session: {}. Put scratch files and helper scripts there or in the working folder, never in $TMPDIR (the runtime keeps its own files there) nor /tmp: a write anywhere else outside the working folder is asked or refused.",
        workdir.display()
    )
}

/// Joins `hint` and the run's scratch folder line.
pub(crate) fn with_workdir_hint(hint: Option<String>, workdir: Option<&Path>) -> Option<String> {
    match (hint, workdir) {
        (Some(hint), Some(workdir)) => Some(format!("{hint} {}", workdir_hint(workdir))),
        (None, Some(workdir)) => Some(workdir_hint(workdir)),
        (hint, None) => hint,
    }
}

/// Windows has no `flock` on a folder (lot X1): a run folder's lock is an
/// error that says so, and a sweep removes nothing, a folder a live run
/// could hold included.
#[cfg(all(test, windows))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod windows_tests {
    use super::*;

    #[test]
    fn a_run_folders_lock_is_refused_on_windows() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("sr-jcx1");
        std::fs::create_dir_all(&dir).unwrap();
        let error = hold(&dir).expect_err("no lock on Windows");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("Windows"), "{error}");
        assert!(sweep_run_folders(root.path()).is_empty());
        assert!(dir.is_dir());
    }
}
