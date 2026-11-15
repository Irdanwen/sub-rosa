//! What keeps the git panel from committing (lot C5.1, ADR-0126 addendum
//! 2026-11-15): what the review has not had the person look at yet.
//!
//! The panel commits only once the review of the chat's run shows neither a
//! git repository that appeared during the run (`code::surface::repos`)
//! nor a change to a file that runs on the person's side
//! (`code::trust::runs_outside`: `.envrc`, a hook, git's own folder) that
//! they have not kept or reverted. Everything the review cannot tell is a
//! blocker too: no review, a folder that could not be checked for
//! repositories, a list cut short. A closed list of codes, each said in
//! the panel.

use serde::Serialize;

use crate::code_review::CodeReviewChanges;
use crate::domain::types::AppError;

/// Why the panel will not commit now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Blocker {
    /// `review_inactive`, `repositories_unchecked`, `repository_appeared`,
    /// `runs_unreviewed` or `review_cut`.
    pub code: &'static str,
    /// The paths it is about, when there are any.
    pub paths: Vec<String>,
}

/// Every reason the review gives not to commit, in the order the panel
/// shows them. Empty means the commit may go on.
#[must_use]
pub fn blockers(review: &CodeReviewChanges) -> Vec<Blocker> {
    let mut out = Vec::new();
    if !review.status.active {
        out.push(Blocker {
            code: "review_inactive",
            paths: Vec::new(),
        });
        return out;
    }
    if review.repositories_unchecked {
        out.push(Blocker {
            code: "repositories_unchecked",
            paths: Vec::new(),
        });
    }
    if !review.appeared_repositories.is_empty() {
        out.push(Blocker {
            code: "repository_appeared",
            paths: review
                .appeared_repositories
                .iter()
                .map(|repository| repository.path.clone())
                .collect(),
        });
    }
    let runs: Vec<String> = review
        .changes
        .iter()
        .filter(|change| change.runs)
        .map(|change| change.path.clone())
        .collect();
    if !runs.is_empty() {
        out.push(Blocker {
            code: "runs_unreviewed",
            paths: runs,
        });
    }
    if review.truncated {
        out.push(Blocker {
            code: "review_cut",
            paths: Vec::new(),
        });
    }
    out
}

/// The refusal a commit gets while `blockers` is not empty.
#[must_use]
pub fn refusal(blockers: &[Blocker]) -> Option<AppError> {
    let first = blockers.first()?;
    let message = match first.code {
        "review_inactive" => "Turn Code mode on for this chat to commit from the panel.",
        "repositories_unchecked" => {
            "Sub Rosa could not check this folder for git repositories that appeared during the run. Nothing is committed until it can."
        }
        "repository_appeared" => {
            "A git repository appeared in this project during the run. Review it in Changes before you commit."
        }
        "runs_unreviewed" => {
            "The run changed files that run on your side (a git hook, .envrc). Keep or revert them in Changes before you commit."
        }
        _ => "The review lists too many changes to check them all. Review them in Changes before you commit.",
    };
    let mut error = AppError::new("code_git_review_first", message);
    error.details = Some(serde_json::json!({ "blockers": blockers }));
    Some(error)
}
