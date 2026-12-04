//! Keeping every shadow store bounded, for the app and the CLI alike
//! (ADR-0124, addendum of 2026-10-24).
//!
//! One pass looks at every store under the timeline's folder of the data
//! folder: a store is packed and its unpinned objects pruned after seven
//! days, once a day; then, while the stores it may prune weigh more than
//! [`MAX_STORE_BYTES`] together, the oldest run's steps go, whichever of
//! them it was in. A store another process follows right now (its lock is
//! held there) is left alone entirely and does not count: it never makes the
//! others pay for its size; nor does a store this process follows, which is
//! packed once a day and otherwise left alone. A run this process follows,
//! or is rewinding, is never dropped; a store's lock is held for its own
//! work only, one store at a time; and the pass stops once no run is left
//! that it may drop. The app runs a pass when a
//! Code mode run starts and stops, the CLI when a run starts and ends.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;

use super::lock;
use super::shadow::{Store, MAX_STORE_BYTES};
use crate::domain::types::AppError;

/// How often a store is packed and its unreferenced objects pruned.
const GC_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// One pass at a time per data folder in a process (a second one asked
/// meanwhile has nothing left to do).
static RUNNING: LazyLock<Mutex<BTreeSet<PathBuf>>> = LazyLock::new(|| Mutex::new(BTreeSet::new()));

/// What the stores weigh, for Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSize {
    pub bytes: u64,
    pub ceiling: u64,
}

fn walk(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => walk(&entry.path()),
            Ok(_) => entry.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

/// What every store under `root` weighs together.
#[must_use]
pub fn size(root: &Path) -> StoreSize {
    StoreSize {
        bytes: walk(root),
        ceiling: MAX_STORE_BYTES,
    }
}

/// The stores under `root`, each with the folder it follows.
fn stores(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| dir.join("git").join("HEAD").exists())
        .filter_map(|dir| {
            let folder = std::fs::read_to_string(dir.join("folder")).ok()?;
            Some((dir, PathBuf::from(folder)))
        })
        .collect()
}

/// A store the pass may prune: no process follows it, this one included.
struct Prunable {
    store: Store,
}

/// One maintenance pass over every store under `root` (see the module).
/// `live` names the runs this process follows, never dropped.
pub fn maintain(root: &Path, live: &BTreeSet<String>) -> Result<(), AppError> {
    maintain_with(root, live, MAX_STORE_BYTES, GC_EVERY)
}

pub(crate) fn maintain_with(
    root: &Path,
    live: &BTreeSet<String>,
    ceiling: u64,
    every: Duration,
) -> Result<(), AppError> {
    let running = || {
        RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if !running().insert(root.to_path_buf()) {
        return Ok(());
    }
    let result = pass(root, live, ceiling, every);
    running().remove(root);
    result
}

/// How long a council sitting's capture is kept (its verdict and retakes
/// read it); past it, the next maintenance pass lets it go.
pub const COUNCIL_RETENTION: Duration = Duration::from_secs(14 * 24 * 3600);

/// How long the capture of a sitting that never ended is kept (the app
/// quit before its verdict and it was never taken up again): far past any
/// sitting still in use, so an open one is never pruned under it.
pub const COUNCIL_ABANDONED: Duration = Duration::from_secs(90 * 24 * 3600);

/// Whether a sitting's capture may go: ended past its retention, or never
/// ended and abandoned.
fn sitting_expired(age: Duration, ended: bool) -> bool {
    if ended {
        age >= COUNCIL_RETENTION
    } else {
        age >= COUNCIL_ABANDONED
    }
}

fn pass(
    root: &Path,
    live: &BTreeSet<String>,
    ceiling: u64,
    every: Duration,
) -> Result<(), AppError> {
    let mut prunable = Vec::new();
    for (dir, folder) in stores(root) {
        // A store this process follows: packed once a day (it holds the
        // lock already), never weighed, never pruned.
        let live_here = lock::held_here(&dir);
        // Another process follows it: skipped at once, it does its own.
        let held = if live_here {
            None
        } else {
            match lock::try_settled(&dir) {
                Ok(held) => Some(held),
                Err(_) => continue,
            }
        };
        let Ok(store) = Store::open_existing(&dir, &folder) else {
            continue;
        };
        let stamp = dir.join("gc-at");
        let due = std::fs::metadata(&stamp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_none_or(|age| age >= every);
        if due {
            match store.gc("7.days.ago") {
                Ok(()) => {
                    let _ = std::fs::write(&stamp, b"");
                }
                Err(error) => {
                    tracing::warn!(code = %error.code, "timeline: a store was not packed")
                }
            }
        }
        // What a rewind kept aside is pinned for its own time, whatever
        // happens to the run's steps.
        if let Err(error) = store.expire_kept() {
            tracing::debug!(code = %error.code, "timeline: kept versions not expired");
        }
        // A council sitting's capture is kept for its retention, then goes.
        for (pin, age, ended) in store.council_sittings() {
            if sitting_expired(age, ended) {
                store.forget_council(&pin);
            }
        }
        // The lock is held for this store's own work only.
        drop(held);
        if !live_here {
            prunable.push(Prunable { store });
        }
    }
    let weigh =
        |stores: &[Prunable]| -> u64 { stores.iter().map(|entry| walk(entry.store.dir())).sum() };
    let mut total = weigh(&prunable);
    let mut tried: BTreeSet<String> = BTreeSet::new();
    while total > ceiling {
        // The oldest run that may go, over the prunable stores (run ids
        // sort by creation).
        let mut oldest: Option<(String, usize)> = None;
        for (index, entry) in prunable.iter().enumerate() {
            for run in entry.store.pinned_runs().unwrap_or_default() {
                if live.contains(&run) || lock::rewinding(&run) || tried.contains(&run) {
                    continue;
                }
                if oldest.as_ref().is_none_or(|(best, _)| run < *best) {
                    oldest = Some((run, index));
                }
            }
        }
        // No run left that may go: the oldest council capture goes next
        // (they count in the ceiling too).
        let Some((run, index)) = oldest else {
            let mut sittings: Vec<(std::time::Duration, String, usize)> = Vec::new();
            for (index, entry) in prunable.iter().enumerate() {
                // Over the ceiling: an ended sitting (the oldest first),
                // never one still open.
                for (pin, age, ended) in entry.store.council_sittings() {
                    if ended && !tried.contains(&pin) {
                        sittings.push((age, pin, index));
                    }
                }
            }
            sittings.sort();
            let Some((_, pin, index)) = sittings.pop() else {
                break;
            };
            tried.insert(pin.clone());
            let Ok(held) = lock::try_settled(prunable[index].store.dir()) else {
                prunable.remove(index);
                total = weigh(&prunable);
                continue;
            };
            prunable[index].store.forget_council(&pin);
            let pruned = prunable[index].store.gc("now");
            drop(held);
            if pruned.is_err() {
                break;
            }
            total = weigh(&prunable);
            continue;
        };
        tried.insert(run.clone());
        // Taken again for this store's prune alone; a store a process
        // started to follow meanwhile drops out.
        let Ok(held) = lock::try_settled(prunable[index].store.dir()) else {
            prunable.remove(index);
            total = weigh(&prunable);
            continue;
        };
        let entry = &prunable[index];
        tracing::info!(%run, "timeline: the stores are over their ceiling, the oldest run's steps go");
        entry.store.unpin_prefix(&format!("runs/{run}/"))?;
        entry.store.forget_frozen(&super::frozen_key(&run));
        let pruned = entry.store.gc("now");
        drop(held);
        if let Err(error) = pruned {
            tracing::warn!(code = %error.code, "timeline: a store over the ceiling was not pruned");
            break;
        }
        total = weigh(&prunable);
    }
    Ok(())
}
