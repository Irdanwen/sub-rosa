//! What a run keeps of what its snapshots could not record (ADR-0124): the
//! folders each one hid, and the files over the size threshold.

use std::collections::BTreeMap;
use std::path::Path;

use super::{LeftOut, LeftOutWhy};

/// The folders a snapshot could not read or left out (`step_hidden`).
pub(super) fn hidden_folders(left_out: &[LeftOut]) -> Vec<String> {
    left_out
        .iter()
        .filter(|left| left.why.unrecorded() || left.why == LeftOutWhy::Whole)
        .map(|left| left.path.clone())
        .collect()
}

/// What `lstat` says of each of `paths` that stands (a file over the size
/// threshold: never read).
pub(super) fn large_states(
    folder: &Path,
    paths: impl IntoIterator<Item = String>,
) -> BTreeMap<String, String> {
    let Ok(reader) = crate::code::confined::ReadRoot::open(folder) else {
        return BTreeMap::new();
    };
    paths
        .into_iter()
        .filter_map(|path| {
            let found = reader.stat(&path)?;
            let changed = found
                .status_changed
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            Some((path, format!("{}:{}:{changed}", found.size, found.inode)))
        })
        .collect()
}
