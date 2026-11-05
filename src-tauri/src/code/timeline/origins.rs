//! Where each foreign `.git` comes from (ADR-0124, addendum "what the report
//! names, the person's gesture undoes", D2), and the person's gesture that
//! removes one (`discard-git`).

use super::shadow::nested::Discarded;
use super::{
    frozen_key, is_under, AppError, KeptMissed, LeftOut, LeftOutWhy, RunTimeline, State, Store,
};

impl RunTimeline {
    /// Where each foreign `.git` the snapshot named comes from, the first
    /// time it is met (by its identity): `unknown` at the start, or under a
    /// folder a snapshot could not read or left out (it may have been there
    /// all along); `foreign` otherwise (it appeared during the run where the
    /// walk sees everything). A `.git` moved out of a folder no snapshot
    /// ever lists in full reads as `foreign`: the archive `discard-git`
    /// takes first is what keeps it.
    pub(super) fn classify_gits(&self, state: &mut State, left_out: &[LeftOut], start: bool) {
        let Ok(reader) = crate::code::confined::ReadRoot::open(self.store.folder()) else {
            return;
        };
        let hidden: Vec<String> = state
            .caught_up
            .keys()
            .cloned()
            .chain(state.late.values().cloned())
            .chain(
                left_out
                    .iter()
                    .filter(|left| left.why.unrecorded() || left.why == LeftOutWhy::Whole)
                    .map(|left| left.path.clone()),
            )
            .collect();
        for left in left_out
            .iter()
            .filter(|left| left.why == LeftOutWhy::InsideGit)
        {
            let Some((dev, ino)) = reader.identity(&left.path) else {
                continue;
            };
            let key = format!("{dev}:{ino}");
            if state.git_origins.contains_key(&key) {
                continue;
            }
            let unknown = start || hidden.iter().any(|folder| is_under(&left.path, folder));
            state
                .git_origins
                .insert(key, if unknown { "unknown" } else { "foreign" }.to_string());
        }
    }
}

/// Whether the `.git` at `path` is known to have appeared during the run
/// `run_id` where its walk saw everything (`foreign`), from what the run
/// kept. Anything else (met at the start, under a hidden folder, or never
/// met) is of unknown origin.
#[must_use]
pub fn git_is_foreign(store: &Store, run_id: &str, path: &str) -> bool {
    let Some((dev, ino)) = crate::code::confined::ReadRoot::open(store.folder())
        .ok()
        .and_then(|reader| reader.identity(path))
    else {
        return false;
    };
    store
        .missed(&frozen_key(run_id))
        .and_then(|bytes| serde_json::from_slice::<KeptMissed>(&bytes).ok())
        .and_then(|kept| kept.git_origins.get(&format!("{dev}:{ino}")).cloned())
        .is_some_and(|origin| origin == "foreign")
}

/// `discard-git` for a run (the caller holds the folder's lock): a `.git`
/// of unknown origin only with `unknown_origin`, the person's second
/// confirmation.
pub fn discard_git(
    store: &Store,
    run_id: &str,
    path: &str,
    unknown_origin: bool,
) -> Result<Discarded, AppError> {
    let confirmed = unknown_origin || git_is_foreign(store, run_id, path);
    store.discard_git(run_id, path, confirmed)
}
