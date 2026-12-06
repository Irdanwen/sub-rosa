//! Waiting, in a test, for something that settles on its own.
//!
//! A lock (`flock`, `LockFileEx`) belongs to the open file, not to the
//! descriptor. A process another thread spawns at the moment a lock is let
//! go by a close carries a copy of the descriptor from its fork until its
//! `exec`, and for that instant the lock reads as held. Every lock of the
//! product is given back by an unlock first (`crate::file_lock`), which no
//! copy keeps, so a test asks "is it free?" once, right after. What is
//! still released by a close alone is a process that dies: a test standing
//! in for a crash (`provenance::journal::die_for_tests`) waits here for the
//! copies to go.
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
/// limit, if lower) until the value returned drops, which puts back the
/// limit it found. The default soft limit on Linux is 1 024 descriptors,
/// for the whole test binary: a test that opens thousands of connections
/// leaves every test running beside it unable to open a database or a
/// file (`EMFILE`, which shows as "unable to open database file").
#[cfg(unix)]
#[must_use]
pub(crate) fn raise_open_files(wanted: u64) -> OpenFiles {
    // One raiser at a time, so each puts back what it found itself.
    let one = RAISING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(mut limit) = open_files() else {
        return OpenFiles {
            before: None,
            _one: one,
        };
    };
    let before = limit.rlim_cur;
    let wanted = libc::rlim_t::try_from(wanted)
        .unwrap_or(libc::rlim_t::MAX)
        .min(limit.rlim_max);
    if before < wanted {
        limit.rlim_cur = wanted;
        // SAFETY: setrlimit on a buffer we own; a refusal leaves the limit
        // as it was.
        let _ = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
    }
    OpenFiles {
        before: Some(before),
        _one: one,
    }
}

/// Held by a test while it has the limit raised.
#[cfg(unix)]
static RAISING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The soft and hard limits on open files of this process.
#[cfg(unix)]
fn open_files() -> Option<libc::rlimit> {
    // SAFETY: getrlimit on a buffer we own.
    let mut limit: libc::rlimit = unsafe { std::mem::zeroed() };
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0).then_some(limit)
}

/// The soft limit on open files [`raise_open_files`] found, put back when
/// dropped (only if it was raised: never lowered below what it found).
#[cfg(unix)]
pub(crate) struct OpenFiles {
    before: Option<libc::rlim_t>,
    _one: std::sync::MutexGuard<'static, ()>,
}

#[cfg(unix)]
impl Drop for OpenFiles {
    fn drop(&mut self) {
        let (Some(before), Some(mut limit)) = (self.before, open_files()) else {
            return;
        };
        if limit.rlim_cur > before {
            limit.rlim_cur = before;
            // SAFETY: setrlimit on a buffer we own.
            let _ = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
        }
    }
}

// Two attributes, not `all(test, unix)`: clippy allows `unwrap` in a plain
// `cfg(test)` only.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    /// The limit a test raises is the one it found once the test is over.
    #[test]
    fn the_limit_on_open_files_is_put_back() {
        let raised = super::raise_open_files(65_536);
        let found = raised.before.expect("control: the limit was read");
        let during = super::open_files().unwrap();
        assert!(
            during.rlim_cur >= found,
            "control: raised or kept ({} from {found})",
            during.rlim_cur
        );
        drop(raised);
        // Under the raisers' lock, no other test has it raised.
        let _alone = super::RAISING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(super::open_files().unwrap().rlim_cur, found);
    }
}
