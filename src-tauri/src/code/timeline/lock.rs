//! Who follows a working folder's timeline right now (ADR-0124, addendum of
//! 2026-10-24).
//!
//! The app and the code CLI share the data folder, so they share each
//! folder's shadow store and the `code_run_steps` rows. Two processes
//! recording steps of the same folder, or one returning it to a step while
//! the other records, would number their steps against each other. So the
//! process that follows a folder (a live run) holds that folder's lock, an
//! exclusive lock on `<store>/live.lock` (`File::try_lock`, every platform),
//! until the run closes; a rewind, a prune or a new live run in another
//! process asks for it first and is refused while it is held.
//!
//! Inside one process the lock is shared (two chats of the app on the same
//! folder): what serializes them there is the store's own mutex, and what
//! keeps them from undoing each other is the activity below ([`set_open`],
//! [`begin_rewind`]): a rewind is refused while another run of the folder
//! has a call open, and maintenance never unpins a run being rewound.
//!
//! A lock given back by closing its file alone could read as held for an
//! instant: a process this one spawns at that moment (git, a test's helper)
//! carries a copy of the descriptor from its fork until its `exec`, and the
//! kernel's lock follows the open file. The lock is therefore held through a
//! [`Locked`], which unlocks it before the file closes (test hygiene, second
//! pass): a lock this process lets go is free at once, and nothing here
//! waits out a lock that only reads as held.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::domain::types::AppError;
use crate::file_lock::Locked;

const LOCK_NAME: &str = "live.lock";

struct Held {
    _file: Locked,
    count: usize,
}

/// The folder locks this process holds, by store folder.
static HELD: LazyLock<Mutex<HashMap<PathBuf, Held>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Per store folder: the runs of this process with calls open, and how many.
static OPEN: LazyLock<Mutex<HashMap<PathBuf, HashMap<String, usize>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The runs of this process being rewound right now.
static REWINDING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn guard<T>(mutex: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn busy() -> AppError {
    AppError::new(
        "code_timeline_folder_busy",
        "Another Sub Rosa process is running code in this folder. Wait for it to finish, then try again.",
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
        let mut held = guard(&HELD);
        let last = match held.get_mut(&self.dir) {
            Some(entry) => {
                entry.count = entry.count.saturating_sub(1);
                entry.count == 0
            }
            None => false,
        };
        if last {
            held.remove(&self.dir);
        }
    }
}

/// Whether this process holds `dir`'s lock.
pub fn held_here(dir: &Path) -> bool {
    guard(&HELD).contains_key(dir)
}

/// Takes `dir`'s lock, or shares it when this process already holds it.
/// Refused at once while another process holds it (maintenance skips that
/// store this time).
pub fn acquire(dir: &Path) -> Result<FolderLock, AppError> {
    try_acquire(dir)
}

/// [`acquire`], retried for up to `patience` while another process holds the
/// lock (a maintenance pass holds it for the length of a `gc`).
pub fn acquire_waiting(dir: &Path, patience: Duration) -> Result<FolderLock, AppError> {
    let deadline = Instant::now() + patience;
    loop {
        match try_acquire(dir) {
            Err(error)
                if error.code == "code_timeline_folder_busy" && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            other => return other,
        }
    }
}

fn try_acquire(dir: &Path) -> Result<FolderLock, AppError> {
    let mut held = guard(&HELD);
    if let Some(entry) = held.get_mut(dir) {
        entry.count += 1;
        return Ok(FolderLock {
            dir: dir.to_path_buf(),
        });
    }
    fs::create_dir_all(dir)
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_NAME))
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?;
    let file = Locked::try_take(file)
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?
        .ok_or_else(busy)?;
    // The pid only names the holder to someone reading the file.
    let _ = file.set_len(0);
    let _ = write!(&*file, "{}", std::process::id());
    held.insert(
        dir.to_path_buf(),
        Held {
            _file: file,
            count: 1,
        },
    );
    Ok(FolderLock {
        dir: dir.to_path_buf(),
    })
}

/// Records how many calls `run_id` has open on the folder of `dir`.
pub(crate) fn set_open(dir: &Path, run_id: &str, open: usize) {
    let mut all = guard(&OPEN);
    let runs = all.entry(dir.to_path_buf()).or_default();
    if open == 0 {
        runs.remove(run_id);
    } else {
        runs.insert(run_id.to_string(), open);
    }
    if runs.is_empty() {
        all.remove(dir);
    }
}

/// Whether a run of this process other than `run_id` has a call open on the
/// folder of `dir`.
pub(crate) fn other_run_open(dir: &Path, run_id: &str) -> bool {
    guard(&OPEN)
        .get(dir)
        .is_some_and(|runs| runs.keys().any(|run| run != run_id))
}

/// Marks `run_id` as being rewound until the value drops.
pub(crate) struct Rewinding(String);

impl Drop for Rewinding {
    fn drop(&mut self) {
        guard(&REWINDING).remove(&self.0);
    }
}

pub(crate) fn begin_rewind(run_id: &str) -> Rewinding {
    guard(&REWINDING).insert(run_id.to_string());
    Rewinding(run_id.to_string())
}

/// Whether `run_id` is being rewound in this process.
pub(crate) fn rewinding(run_id: &str) -> bool {
    guard(&REWINDING).contains(run_id)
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

    /// The cause of a lock read as held just after its release: a process
    /// spawned at that moment. Given back by an unlock, the lock is taken
    /// again at once, without any wait, while four threads spawn processes.
    #[test]
    fn a_lock_released_while_processes_spawn_is_taken_again() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let stop = Arc::new(AtomicBool::new(false));
        let spawners: Vec<_> = (0..4)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let _ =
                            std::process::Command::new(if cfg!(windows) { "cmd" } else { "true" })
                                .args(if cfg!(windows) {
                                    &["/C", "exit"][..]
                                } else {
                                    &[][..]
                                })
                                .output();
                    }
                })
            })
            .collect();
        let mut refused = 0;
        for _ in 0..1000 {
            match acquire(&store) {
                Ok(hold) => drop(hold),
                Err(_) => refused += 1,
            }
        }
        stop.store(true, Ordering::Relaxed);
        for spawner in spawners {
            spawner.join().unwrap();
        }
        assert_eq!(refused, 0);
    }

    #[test]
    fn another_runs_open_call_and_a_rewind_in_progress_are_seen() {
        let dir = Path::new("/nowhere/store-activity");
        set_open(dir, "run_a", 2);
        assert!(other_run_open(dir, "run_b"));
        assert!(!other_run_open(dir, "run_a"));
        set_open(dir, "run_a", 0);
        assert!(!other_run_open(dir, "run_b"));
        let marked = begin_rewind("run_r");
        assert!(rewinding("run_r"));
        drop(marked);
        assert!(!rewinding("run_r"));
    }
}
