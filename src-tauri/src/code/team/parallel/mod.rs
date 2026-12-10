//! Builders in parallel (lot C7.7, plan section 8, ADR-0014 and ADR-0132
//! addenda of 2026-11-30): tasks whose principal scopes differ work each in
//! a git worktree of its own under the granted folder, merged one at a time
//! by the app once their control is over.
//!
//! The rules, each with a test and a mutant:
//!
//! - **One process, one granted folder (ADR-0014).** A tree lives UNDER the
//!   folder the person granted ([`layout::served_by`]): no session ever asks
//!   a process for another folder, so nothing restarts and no sibling session
//!   dies. The tree's place is `.subrosa/worktrees/<card>`, a name made from
//!   the card's id and never from a model's text ([`layout`]).
//! - **A tree is a durable row (ADR-0018)** ([`rows`], migration 097). The
//!   row is written BEFORE git touches the disk; a restart adopts the tree it
//!   finds and never makes one again, nor loses one in progress
//!   ([`trees::ensure`]).
//! - **A cleanup never follows a link** ([`clean`]): by descriptor, from the
//!   granted folder, only while the folder still IS the one recorded (device
//!   and inode), the patron of the discard of lot C8.3.
//! - **A merge is mechanical, serial and after the control** ([`merge`]): the
//!   trusted git of the app (`repo_git`, no hook, no program of the
//!   repository's), one merge a folder (an index of the database), nothing
//!   written in the person's tree before git says the merge is clean, and a
//!   conflict, a moved branch or a dirty path sends the card back to the
//!   pilot with nothing written.
//! - **A write outside the tree is seen** ([`watch`]): by the shadow store's
//!   diff of the main tree and of the other trees, around each turn. The
//!   card is paused and the pilot serializes ([`schedule`], the pilot's
//!   `Serialize` decision). A scope is principal, never exclusive.
//! - **The budget and the loop's indexes hold with N builders**: a card has
//!   its own builder session, one turn at a time and one writer a tree, the
//!   reservation is one transaction with N of them, and the verdict never
//!   runs on the builder's family (the loop's own checks, unchanged).
//!
//! Desktop only, like the rest of `code::team`.

pub mod clean;
pub mod layout;
pub mod merge;
pub mod named;
pub mod rows;
pub mod schedule;
pub mod trees;
pub mod watch;

#[cfg(test)]
mod bench;
#[cfg(all(test, unix))]
mod cuts;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_loop;
#[cfg(test)]
mod tests_pass2;
#[cfg(test)]
mod tests_pass3;
#[cfg(test)]
mod tests_pass4;
#[cfg(test)]
mod tests_pass5;
#[cfg(test)]
mod tests_pass6;
#[cfg(test)]
mod tests_pass7;
#[cfg(test)]
mod tests_pass8;
#[cfg(test)]
mod tests_pass9;
#[cfg(test)]
mod tests_support;

use serde::Serialize;

/// The most builders at once.
pub const MAX_PARALLEL: i64 = 8;

/// Where a tree stands. Only ever forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// The row is written, git has not finished.
    Creating,
    Ready,
    /// The pilot decides (a write outside the tree, a conflict, a moved
    /// branch).
    Paused,
    /// A merge is under way: one a folder.
    Merging,
    Merged,
    /// Never merged: the card was replaced or the team stopped.
    Discarded,
    /// The folder is gone.
    Cleaned,
}

impl Phase {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Ready => "ready",
            Self::Paused => "paused",
            Self::Merging => "merging",
            Self::Merged => "merged",
            Self::Discarded => "discarded",
            Self::Cleaned => "cleaned",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        [
            Self::Creating,
            Self::Ready,
            Self::Paused,
            Self::Merging,
            Self::Merged,
            Self::Discarded,
            Self::Cleaned,
        ]
        .into_iter()
        .find(|phase| phase.as_str() == word)
    }
}
