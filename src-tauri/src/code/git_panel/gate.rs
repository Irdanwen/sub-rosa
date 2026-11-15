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
    /// `runs_unreviewed`, `review_cut`, or, for a commit with the person's
    /// hooks, `repository_unread`, `changes_unreviewed`, `left_out`,
    /// `nested_repositories`, `attributes_changed`, `global_config_unread`
    /// and `run_active`.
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

/// The fields of `CodeReviewChanges` the hooks rule reads ([`hooks_blockers`]),
/// and those it leaves aside on purpose: two closed and exact lists. A
/// field added to the review and named in neither fails the test that
/// holds them (`the_hooks_rule_names_every_field_of_the_review`).
pub const HOOKS_RULE_FIELDS: &[&str] = &[
    "status",
    "changes",
    "truncated",
    "attributesChanged",
    "leftOut",
    "globalConfigUnread",
    "nestedRepositories",
    "appearedRepositories",
    "repositoriesUnchecked",
];
pub const HOOKS_NO_EFFECT_FIELDS: &[&str] = &[];
/// The same two lists for the review's `status`.
pub const HOOKS_STATUS_RULE_FIELDS: &[&str] = &["active", "repositoryNotice"];
pub const HOOKS_STATUS_NO_EFFECT_FIELDS: &[&str] = &["folder", "base", "startedAt"];

/// What keeps back a commit that runs the person's hooks: everything
/// [`blockers`] says, and anything that is not an empty, complete review.
/// A hook runs the project's code outside every jail (`npm run lint` runs
/// the scripts of a `package.json` the agent may have changed), so it runs
/// only once the person has seen everything: no change of the run left to
/// review, nothing the review could not record, no nested repository whose
/// content it does not compare, no repository it does not read, and no
/// flag that says it may not list everything. A closed rule over every
/// field of the review ([`HOOKS_RULE_FIELDS`]).
#[must_use]
pub fn hooks_blockers(review: &CodeReviewChanges) -> Vec<Blocker> {
    let mut out = blockers(review);
    if !review.status.active {
        return out;
    }
    let flag = |out: &mut Vec<Blocker>, code: &'static str, paths: Vec<String>| {
        if !out.iter().any(|blocker| blocker.code == code) {
            out.push(Blocker { code, paths });
        }
    };
    if review.status.repository_notice.is_some() {
        flag(&mut out, "repository_unread", Vec::new());
    }
    if !review.changes.is_empty() {
        let paths = review
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect();
        flag(&mut out, "changes_unreviewed", paths);
    }
    if review.truncated {
        flag(&mut out, "review_cut", Vec::new());
    }
    if !review.left_out.is_empty() {
        let paths = review
            .left_out
            .iter()
            .map(|left| left.path.clone())
            .collect();
        flag(&mut out, "left_out", paths);
    }
    if !review.nested_repositories.is_empty() {
        flag(
            &mut out,
            "nested_repositories",
            review.nested_repositories.clone(),
        );
    }
    if !review.appeared_repositories.is_empty() {
        let paths = review
            .appeared_repositories
            .iter()
            .map(|repository| repository.path.clone())
            .collect();
        flag(&mut out, "repository_appeared", paths);
    }
    if review.repositories_unchecked {
        flag(&mut out, "repositories_unchecked", Vec::new());
    }
    if review.attributes_changed {
        flag(&mut out, "attributes_changed", Vec::new());
    }
    if review.global_config_unread {
        flag(&mut out, "global_config_unread", Vec::new());
    }
    out
}

/// How long the run must have been quiet, its turn ended, before the
/// person's hooks may run.
pub const HOOKS_QUIET: std::time::Duration = std::time::Duration::from_secs(3);

/// The person's hooks wait for the agent: refused while the session's run
/// is going (a turn not ended, a call open, a background process it left
/// alive, or the runtime heard from within `quiet`). A session the app
/// follows no run for has no agent writing through it.
pub fn run_stopped(
    run: Option<&crate::code::timeline::RunTimeline>,
    quiet: std::time::Duration,
) -> Result<(), AppError> {
    match run {
        Some(run) if !run.is_idle(quiet) => Err(AppError::new(
            "code_git_run_active",
            "The assistant is still working in this project. Stop it, or wait until it is done, before you commit with your hooks.",
        )),
        _ => Ok(()),
    }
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
        "repository_unread" => {
            "Sub Rosa does not read this repository, so the review is not complete. Your hooks do not run here."
        }
        "left_out" => {
            "The review could not record some files of the run. Your hooks run only once the review saw everything."
        }
        "nested_repositories" => {
            "This project holds other git repositories, whose content the review does not compare. Your hooks do not run here."
        }
        "attributes_changed" => {
            "The repository's attributes files differ from the start of the run. Your hooks run only once the review is complete."
        }
        "global_config_unread" => {
            "Your global git configuration could not be read in full, so the review may not list everything. Your hooks do not run until it can."
        }
        "run_active" => {
            "The assistant is still working in this project. Stop it, or wait until it is done, before you commit with your hooks."
        }
        "changes_unreviewed" => {
            "Your hooks run the project's code, which the run may have changed. Keep or revert every change of the run in Changes before you commit with your hooks."
        }
        _ => "The review lists too many changes to check them all. Review them in Changes before you commit.",
    };
    let mut error = AppError::new("code_git_review_first", message);
    error.details = Some(serde_json::json!({ "blockers": blockers }));
    Some(error)
}

/// Whether the person may run their own hooks for one commit: only in a
/// project they trust as it is now (the trust card lists its hooks and
/// git's settings that run a program, ADR-0126 addendum 2026-11-15), the
/// same gate as their terminal's. Everything else refuses.
pub fn hooks_allowed(
    folder: &std::path::Path,
    trust: Option<&std::path::Path>,
) -> Result<(), AppError> {
    let refused = || {
        AppError::new(
            "code_git_hooks_untrusted",
            "Your hooks run only in a project you trust as it is now. Trust it, or commit without your hooks.",
        )
    };
    if !cfg!(unix) {
        return Err(AppError::new(
            "code_git_hooks_unsupported",
            "On Windows, Sub Rosa cannot check that nothing changed: run your hooks yourself.",
        ));
    }
    let root = folder.canonicalize().map_err(|_| refused())?;
    match crate::code::trust::status_with(&root, trust).state {
        crate::code::trust::State::Trusted => Ok(()),
        _ => Err(refused()),
    }
}
