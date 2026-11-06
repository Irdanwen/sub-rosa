//! What a rewind did, as the app and the CLI read it (ADR-0124).

use std::collections::BTreeMap;

use serde::Serialize;

use super::LeftOut;

/// What a rewind did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindReport {
    pub to: u32,
    /// The step that records the rewind, when anything changed.
    pub step: Option<u32>,
    pub restored: Vec<String>,
    pub removed: Vec<String>,
    /// Changed by hand after the step: the person's last version is kept
    /// (put back when a call changed it after them).
    pub kept_by_hand: Vec<String>,
    /// Changed after the step by a background process, or by a call that
    /// may not have made the change: kept like the person's, unless the
    /// rewind was asked to include them.
    pub kept_uncertain: Vec<String>,
    pub refused: Vec<String>,
    /// Their content at that step is no longer kept.
    pub gone: Vec<String>,
    /// A background process of the run was still alive: what it wrote is
    /// uncertain (kept unless asked), and it may still be writing. The
    /// interface says so. `None` (`null`) when no process follows the run
    /// (a rewind of a run read back from its rows): its processes are not
    /// known there, which is not the same as none being alive.
    pub background_alive: Option<bool>,
    /// Repositories nested in the folder: opaque to the timeline, nothing
    /// inside them is recorded or restored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested_repositories: Vec<String>,
    /// What the snapshot taken before the rewind could not record (a file
    /// git could not read, a folder past the cap): the rewind could not see
    /// it, so left it as it is, and says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_seen: Vec<LeftOut>,
    /// Files whose content on the disk was not the store's version of them
    /// in the snapshot the rewind took: changed since, left as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_since: Vec<String>,
    /// Files a content was set aside from that the store did not have: a
    /// copy of it was written into the store first, pinned with the rewind
    /// (`runs/<run>/kept-<step>`), so nothing is lost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_in_store: Vec<String>,
    /// For each name kept in the store, the id to put it back with
    /// (`Store::restore_kept`, `subrosa-code timeline restore-kept`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kept_ids: BTreeMap<String, String>,
    /// Why each name in `refused` was refused (`folder_in_the_way`,
    /// `link_on_the_way`, `nested_repository`, `not_inside`, `io`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused_reasons: BTreeMap<String, String>,
    /// The rewind ran without an exchange in the system (Windows: a
    /// quarantine move stands in for it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub without_exchange: bool,
    /// The rewind stopped after writing (an error): what it did is above,
    /// and the next snapshot records its writes as its own step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<String>,
    /// Nested repositories of the person's the agent renamed, moved back to
    /// their name, whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed_back: Vec<String>,
    /// Nested repositories whose `.git` is missing: never made again (clone
    /// it again, or restore it from a backup).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested_git_missing: Vec<String>,
    /// The `.git` entries that are no repository of the person's: a rewind
    /// never removes one (the person does, `discard-git`); named, with
    /// what to do (`foreign_git_note`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub foreign_git: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreign_git_note: Option<String>,
    /// Files first seen under a folder a snapshot of the run could not read
    /// or left out (recorded late): never removed, they may have been there
    /// at the step. Seen late, kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_late: Vec<String>,
    /// Files seen late whose folder cannot be shown to have stood at the
    /// step (a record an earlier version did not keep): uncertain, kept
    /// unless the uncertain changes are asked for, then undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub late_unproven: Vec<String>,
    /// The empty folders the step had are not known (a run an earlier
    /// version began, or more of them than the record keeps): the rewind
    /// took no folder away, empty or not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty_folders_unknown: bool,
    /// Written as the step had it, but what stood there before, set aside,
    /// is no longer the entry set aside (another one, or changed): kept
    /// where it is, under its temporary name (S6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aside_changed: Vec<String>,
    /// Set aside, then not settled (the way to it refused, or an error):
    /// what was set aside stays under its temporary name; the reason is in
    /// `refused_reasons` (S5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_settled: Vec<String>,
    /// The person's nested repositories whose working files the rewind
    /// wrote away from what their index (their commit) holds: each now
    /// differs from its commit, and the note says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub differs_from_commit: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub differs_from_commit_note: Option<String>,
    /// The person's nested repositories whose index could not be read (past
    /// its bounds, or unreadable): nothing is said of their commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread_index: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread_index_note: Option<String>,
    /// The person's nested repositories whose branch, index or commit moved
    /// during a call the rewind undid: their files were put back, and the
    /// note says to run the git command again if it was the person's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved_repos: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_repos_note: Option<String>,
    /// With `keep_moved_repos`: the files of those repositories kept as
    /// the call left them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_moved_repo: Vec<String>,
}
