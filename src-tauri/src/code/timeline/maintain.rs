//! Keeping every shadow store bounded, for the app and the CLI alike
//! (ADR-0124, addendum of 2026-10-24).
//!
//! One pass looks at every store under the timeline's folder of the data
//! folder: a store is packed and its unpinned objects pruned after seven
//! days, once a day; then, while all the stores together weigh more than
//! [`MAX_STORE_BYTES`], the oldest run's steps go, whichever folder it was
//! in. A store another process follows right now (its lock is held there)
//! is left alone entirely; a run this process follows is never dropped; and
//! a store this process follows is pruned with an hour of grace, since a
//! tree it just wrote may not be pinned yet. The app runs a pass when a
//! Code mode run starts and stops, the CLI when a run starts and ends.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;

use super::lock;
use super::shadow::{Store, MAX_STORE_BYTES};
use crate::domain::types::AppError;

/// How often a store is packed and its unreferenced objects pruned.
const GC_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// One pass at a time in a process.
static RUNNING: AtomicBool = AtomicBool::new(false);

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

struct Open {
    store: Store,
    /// This process follows the folder: an hour of grace on a prune.
    live_here: bool,
    _lock: lock::FolderLock,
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
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let result = pass(root, live, ceiling, every);
    RUNNING.store(false, Ordering::SeqCst);
    result
}

fn pass(
    root: &Path,
    live: &BTreeSet<String>,
    ceiling: u64,
    every: Duration,
) -> Result<(), AppError> {
    let mut open = Vec::new();
    for (dir, folder) in stores(root) {
        let live_here = lock::held_here(&dir);
        // Another process follows this folder: its own pass will do it.
        let Ok(held) = lock::acquire(&dir) else {
            continue;
        };
        // A folder that is gone still has its store counted and pruned.
        let Ok(store) = Store::open_existing(&dir, &folder) else {
            continue;
        };
        let stamp = dir.join("gc-at");
        let due = std::fs::metadata(&stamp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .map_or(true, |age| age >= every);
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
        open.push(Open {
            store,
            live_here,
            _lock: held,
        });
    }
    let mut total = walk(root);
    while total > ceiling {
        // The oldest run that may go, over every store (run ids sort by
        // creation).
        let mut oldest: Option<(String, usize)> = None;
        for (index, entry) in open.iter().enumerate() {
            for run in entry.store.pinned_runs().unwrap_or_default() {
                if live.contains(&run) {
                    continue;
                }
                if oldest.as_ref().map_or(true, |(best, _)| run < *best) {
                    oldest = Some((run, index));
                }
            }
        }
        let Some((run, index)) = oldest else { break };
        let entry = &open[index];
        tracing::info!(%run, "timeline: the stores are over their ceiling, the oldest run's steps go");
        entry.store.unpin_prefix(&format!("runs/{run}/"))?;
        let prune = if entry.live_here { "1.hour.ago" } else { "now" };
        if let Err(error) = entry.store.gc(prune) {
            tracing::warn!(code = %error.code, "timeline: a store over the ceiling was not pruned");
            break;
        }
        let after = walk(root);
        if after >= total && entry.live_here {
            // What it held is younger than the grace: nothing more to win
            // here now.
            break;
        }
        total = after;
    }
    Ok(())
}
