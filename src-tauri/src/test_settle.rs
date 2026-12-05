//! Waiting, in a test, for something that settles on its own.
//!
//! A lock (`flock`, `LockFileEx`) belongs to the open file, not to the
//! descriptor. A process another thread spawns at the moment a lock is let
//! go carries a copy of the descriptor from its fork until its `exec`, and
//! for that instant the lock reads as held. The test binary runs hundreds
//! of tests on as many threads, many of them spawning git, so right after
//! a hold ends, "the lock is free" is true only once the copies are gone
//! (measured on Linux: more than a third of re-acquisitions fail while two
//! threads spawn processes). The product waits this out where it matters
//! (`code::timeline::lock::TRANSIENT`, the wiki's `LOCK_WAIT`); a test that
//! asks the question once, right after, is what is wrong.
//!
//! This is not a delay added until a test goes green: the condition is the
//! test's own assertion, tried again until it holds, and a lock that is
//! never let go still fails it, after [`PATIENCE`], naming what it waited
//! for.

use std::future::Future;
use std::time::{Duration, Instant};

/// Far longer than a child takes to reach its `exec`, even on a machine
/// loaded enough to starve it for seconds.
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);

const STEP: Duration = Duration::from_millis(5);

/// Tries `ready` until it holds; fails, naming `what`, after [`PATIENCE`].
pub(crate) fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let give_up = Instant::now() + PATIENCE;
    while !ready() {
        assert!(
            Instant::now() < give_up,
            "still not, after {PATIENCE:?}: {what}"
        );
        std::thread::sleep(STEP);
    }
}

/// [`until`], for a condition that is asked asynchronously.
pub(crate) async fn until_async<F, Fut>(what: &str, mut ready: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let give_up = Instant::now() + PATIENCE;
    while !ready().await {
        assert!(
            Instant::now() < give_up,
            "still not, after {PATIENCE:?}: {what}"
        );
        tokio::time::sleep(STEP).await;
    }
}

/// Raises this process's soft limit on open files to `wanted` (or its hard
/// limit, if lower). The default soft limit on Linux is 1 024 descriptors,
/// for the whole test binary: a test that opens thousands of connections
/// leaves every test running beside it unable to open a database or a
/// file (`EMFILE`, which shows as "unable to open database file").
#[cfg(unix)]
pub(crate) fn raise_open_files(wanted: u64) {
    // SAFETY: getrlimit and setrlimit on a buffer we own.
    let mut limit: libc::rlimit = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return;
    }
    let wanted = libc::rlim_t::try_from(wanted)
        .unwrap_or(libc::rlim_t::MAX)
        .min(limit.rlim_max);
    if limit.rlim_cur < wanted {
        limit.rlim_cur = wanted;
        // SAFETY: as above; a refusal leaves the limit as it was.
        let _ = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
    }
}
