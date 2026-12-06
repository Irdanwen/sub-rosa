//! A file lock given back by an explicit unlock, before its file closes.
//!
//! A lock taken on a file (`flock` on macOS and Linux, `LockFileEx` on
//! Windows) belongs to the open file, not to one descriptor. A process
//! another thread spawns carries a copy of every descriptor from its `fork`
//! until its `exec` closes them (they are all close-on-exec). A lock given
//! back by closing its file is therefore still held, for that instant, by
//! the child's copy: the next taker reads it as another process's.
//!
//! An unlock is not a close: `flock(LOCK_UN)` (std's `File::unlock`;
//! `UnlockFile` on Windows) lets go of the open file's lock for every copy
//! at once. Measured (test hygiene audit, 2026-12-05, four threads spawning
//! processes, 20 000 re-acquisitions): given back by a close, 13 997 found
//! the lock still held under Linux and 2 046 on a Mac; unlocked first, none
//! on either. So every lock of the product is held through a [`Locked`],
//! whose drop unlocks before the file closes, and no taker in this process
//! has to wait out a lock that only reads as held.
//!
//! A process that dies is given back its locks by the kernel's close, not by
//! an unlock: what a taker sees just after another process crashed can
//! still be a spawning child's copy, for an instant. Where that matters, the
//! taker says so where it waits.

use std::fs::File;
use std::ops::Deref;

/// A file whose lock this process holds, unlocked when it drops.
#[derive(Debug)]
pub struct Locked {
    file: File,
    /// Cleared only by a test standing in for a process that died.
    unlock: bool,
}

impl Locked {
    /// `file`, whose lock this process has just taken (by
    /// `File::try_lock`, or `flock` on Unix: the same lock).
    #[must_use]
    pub fn new(file: File) -> Self {
        Self { file, unlock: true }
    }

    /// Takes `file`'s exclusive lock now: `None` when another holder has it.
    pub fn try_take(file: File) -> std::io::Result<Option<Self>> {
        match file.try_lock() {
            Ok(()) => Ok(Some(Self::new(file))),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error),
        }
    }

    /// Closes the file without unlocking it first, as the kernel does for a
    /// process that died: a test's stand-in for a crash.
    #[cfg(test)]
    pub fn close_as_a_crash(mut self) {
        self.unlock = false;
    }
}

impl Deref for Locked {
    type Target = File;

    fn deref(&self) -> &File {
        &self.file
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        if self.unlock {
            let _ = self.file.unlock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn open(path: &std::path::Path) -> File {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .unwrap()
    }

    /// Threads that spawn processes without a pause, until dropped.
    struct Spawners {
        stop: Arc<AtomicBool>,
        threads: Vec<std::thread::JoinHandle<()>>,
    }

    impl Spawners {
        fn start(count: usize) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let threads = (0..count)
                .map(|_| {
                    let stop = stop.clone();
                    std::thread::spawn(move || {
                        while !stop.load(Ordering::Relaxed) {
                            let mut command = if cfg!(windows) {
                                let mut command = std::process::Command::new("cmd");
                                command.args(["/C", "exit"]);
                                command
                            } else {
                                std::process::Command::new("true")
                            };
                            let _ = command.output();
                        }
                    })
                })
                .collect();
            Self { stop, threads }
        }
    }

    impl Drop for Spawners {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            for thread in self.threads.drain(..) {
                let _ = thread.join();
            }
        }
    }

    /// The cause, put out at its source: a lock given back while four
    /// threads spawn processes is free at once, every time, on a new open
    /// of the file (another taker's). Given back by a close alone, a
    /// spawning child's copy of the descriptor keeps it held for an instant
    /// (2 046 times in 20 000 on a Mac, 13 997 under Linux).
    #[test]
    fn a_lock_given_back_while_processes_spawn_is_free_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.lock");
        let _spawners = Spawners::start(4);
        let mut held_by_a_copy = 0;
        for _ in 0..1000 {
            let held = Locked::try_take(open(&path)).unwrap().expect("free");
            drop(held);
            match Locked::try_take(open(&path)).unwrap() {
                Some(again) => drop(again),
                None => held_by_a_copy += 1,
            }
        }
        assert_eq!(held_by_a_copy, 0, "a lock given back read as held");
    }

    /// A lock is a lock: held, another open of the file is refused; given
    /// back, it is taken.
    #[test]
    fn a_held_lock_refuses_another_taker_until_it_drops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.lock");
        let held = Locked::try_take(open(&path)).unwrap().expect("free");
        assert!(Locked::try_take(open(&path)).unwrap().is_none());
        drop(held);
        assert!(Locked::try_take(open(&path)).unwrap().is_some());
    }

    /// A child spawned with a copy of the descriptor, killed and reaped
    /// whatever the test's outcome.
    #[cfg(unix)]
    struct Keeper(std::process::Child);

    #[cfg(unix)]
    impl Keeper {
        /// `sleep`, whose stdin is a copy of `held`'s open file: the same
        /// lock, kept for as long as the child lives.
        fn spawn(held: &Locked) -> Self {
            let mut command = std::process::Command::new("sleep");
            command
                .arg("30")
                .stdin(std::process::Stdio::from(held.try_clone().unwrap()))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            let child = command.spawn().unwrap();
            // The command keeps this process's copy until it drops: only the
            // child's copy is left after this.
            drop(command);
            Self(child)
        }
    }

    #[cfg(unix)]
    impl Drop for Keeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The crash stand-in is faithful: a process that dies has its file
    /// closed, never unlocked, so a child still holding a copy of the
    /// descriptor keeps the lock. That is what lets a test see a tool that
    /// inherited the follower's lock (`provenance::journal::die_for_tests`);
    /// a stand-in that unlocked would hide it. A drop, by contrast, unlocks
    /// for every copy at once, the child's included.
    #[cfg(unix)]
    #[test]
    fn a_crash_stand_in_leaves_the_lock_to_a_child_s_copy_where_a_drop_frees_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.lock");

        let held = Locked::try_take(open(&path)).unwrap().expect("free");
        let keeper = Keeper::spawn(&held);
        held.close_as_a_crash();
        assert!(
            Locked::try_take(open(&path)).unwrap().is_none(),
            "a crash stand-in gave the lock back while a child holds a copy"
        );
        drop(keeper);

        // Reaped: the last copy is closed. Taken in a loop for a bounded
        // while only because another test's spawning child may still hold a
        // copy for an instant (the module's note on crashes).
        let given_up = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let held = loop {
            if let Some(held) = Locked::try_take(open(&path)).unwrap() {
                break held;
            }
            assert!(
                std::time::Instant::now() < given_up,
                "the lock outlived the child that held its last copy"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let _keeper = Keeper::spawn(&held);
        drop(held);
        assert!(
            Locked::try_take(open(&path)).unwrap().is_some(),
            "a drop left the lock to a child's copy"
        );
    }
}
