//! Who follows a working folder's timeline right now (ADR-0124, addendum of
//! 2026-10-24).
//!
//! The app and the code CLI share the data folder, so they share each
//! folder's shadow store and the `code_run_steps` rows. Two processes
//! recording steps of the same folder, or one returning it to a step while
//! the other records, would number their steps against each other. So the
//! process that follows a folder (a live run) holds that folder's lock, an
//! exclusive lock on `<store>/live.lock`, until the run closes; a rewind, a
//! prune or a new live run in another process asks for it first and is
//! refused while it is held.
//!
//! Inside one process the lock is shared (two chats of the app on the same
//! folder): what serializes them there is the store's own mutex.
//!
//! On unix the lock is a `flock`, released by the kernel with its holder,
//! crash included. Elsewhere it is a file created exclusively that names its
//! holder's pid, and a file whose pid no longer runs is taken over.

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::domain::types::AppError;

const LOCK_NAME: &str = "live.lock";

struct Held {
    #[cfg(unix)]
    _file: fs::File,
    count: usize,
}

/// The folder locks this process holds, by store folder.
static HELD: LazyLock<Mutex<HashMap<PathBuf, Held>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn held() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Held>> {
    HELD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn busy() -> AppError {
    AppError::new(
        "code_timeline_folder_busy",
        "Another Sub Rosa process is running code in this folder (the app or the code command line). Wait for it to finish, then try again.",
    )
}

/// A hold on a folder's lock, released when the last hold of this process
/// drops.
#[derive(Debug)]
pub struct FolderLock {
    dir: PathBuf,
}

impl Drop for FolderLock {
    fn drop(&mut self) {
        let mut held = held();
        let last = match held.get_mut(&self.dir) {
            Some(entry) => {
                entry.count = entry.count.saturating_sub(1);
                entry.count == 0
            }
            None => false,
        };
        if last {
            held.remove(&self.dir);
            #[cfg(not(unix))]
            {
                let _ = fs::remove_file(self.dir.join(LOCK_NAME));
            }
        }
    }
}

/// Whether this process holds `dir`'s lock.
pub fn held_here(dir: &Path) -> bool {
    held().contains_key(dir)
}

/// Takes `dir`'s lock, or shares it when this process already holds it.
/// Refused while another process holds it.
pub fn acquire(dir: &Path) -> Result<FolderLock, AppError> {
    let mut held = held();
    if let Some(entry) = held.get_mut(dir) {
        entry.count += 1;
        return Ok(FolderLock {
            dir: dir.to_path_buf(),
        });
    }
    fs::create_dir_all(dir)
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?;
    let entry = take(&dir.join(LOCK_NAME))?;
    held.insert(dir.to_path_buf(), entry);
    Ok(FolderLock {
        dir: dir.to_path_buf(),
    })
}

/// [`acquire`], retried for up to `patience` while another process holds the
/// lock (a maintenance pass holds it for the length of a `gc`).
pub fn acquire_waiting(dir: &Path, patience: std::time::Duration) -> Result<FolderLock, AppError> {
    let deadline = std::time::Instant::now() + patience;
    loop {
        match acquire(dir) {
            Err(error)
                if error.code == "code_timeline_folder_busy"
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

#[cfg(unix)]
fn take(path: &Path) -> Result<Held, AppError> {
    use std::os::unix::io::AsRawFd as _;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?;
    // SAFETY: flock(2) on a descriptor this function owns; it reads and
    // writes no memory.
    #[allow(unsafe_code)]
    let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if !locked {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Err(busy());
        }
        return Err(AppError::new("code_timeline_failed", error.to_string()));
    }
    let _ = file.set_len(0);
    let _ = write!(file, "{}", std::process::id());
    Ok(Held {
        _file: file,
        count: 1,
    })
}

#[cfg(not(unix))]
fn take(path: &Path) -> Result<Held, AppError> {
    for _ in 0..2 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut file) => {
                let _ = write!(file, "{}", std::process::id());
                return Ok(Held { count: 1 });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let holder = fs::read_to_string(path)
                    .ok()
                    .and_then(|pid| pid.trim().parse::<u32>().ok());
                match holder {
                    Some(pid) if pid != std::process::id() && super::watch::pid_alive(pid) => {
                        return Err(busy());
                    }
                    // Its holder is gone (or never wrote its pid and crashed):
                    // the file is no lock any more.
                    _ => {
                        let _ = fs::remove_file(path);
                    }
                }
            }
            Err(error) => return Err(AppError::new("code_timeline_failed", error.to_string())),
        }
    }
    Err(busy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_shares_its_hold_and_lets_go_with_the_last() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let first = acquire(&store).unwrap();
        let second = acquire(&store).unwrap();
        assert!(held_here(&store));
        drop(first);
        assert!(held_here(&store), "the second hold keeps it");
        drop(second);
        assert!(!held_here(&store));
        let again = acquire(&store).unwrap();
        drop(again);
    }
}
