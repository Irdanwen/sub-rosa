//! The checks as the verdict's third source of evidence (lot C7.4), beside
//! the folder's capture and the agent's reply: what the app ran, read from
//! the reports it kept in its store, never from what a seat or the builder
//! says about them.
//!
//! The rule is the app's, after the seats: a task whose checks are not
//! green fails its criteria. Red, tampered, or a store that no longer holds
//! what was adopted: every "satisfied" becomes "unsatisfied". Not verified
//! (no report, a runner the app cannot trust, a run it could not read, a
//! green report of an older batch or of another tree than the folder now,
//! code that reaches into the test framework): every "satisfied" becomes
//! "unverifiable". The seats only ever lose a pass here; the checks never
//! grant one.
//!
//! A green counts only for the batch adopted last for its card, and only
//! when the report's tree is the folder as it stands now (the timeline's
//! capture taken here): a commit after the last control keeps no green.

use std::path::Path;

use crate::domain::types::CriterionVerdictDto;

use super::store::Store;
use super::CheckKind;

/// Where a mandate's checks stand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Every card with checks has a green report of its adopted batch.
    Green,
    Red(Vec<String>),
    Unverified(Vec<String>),
}

/// One card, as the verdict reads it.
pub struct CardChecks {
    pub task: String,
    pub title: String,
    pub kind: CheckKind,
}

/// A mandate's checks: each card's last report and adopted paths.
pub struct TeamChecks {
    pub standing: Standing,
    /// Every adopted check's path, for the harness guard of the evidence.
    pub paths: Vec<String>,
    /// What the seats read: the app's own lines, the runners' output fenced.
    pub block: String,
}

/// Reads the store for `cards` of a mandate working in `folder`. `None`
/// when no card takes checks (a council without a team).
#[must_use]
pub fn read(data_dir: &Path, folder: &Path, cards: &[CardChecks]) -> Option<TeamChecks> {
    let checked: Vec<&CardChecks> = cards
        .iter()
        .filter(|card| matches!(card.kind, CheckKind::RedGreen | CheckKind::GreenGreen))
        .collect();
    if checked.is_empty() {
        return None;
    }
    let mut red = Vec::new();
    let mut unverified = Vec::new();
    let mut paths = Vec::new();
    let mut block = String::from(
        "<app_check_results>\nThe app ran each task's adopted checks itself, in the jail, with its own command line; the exit codes decided. A seat cannot overturn these lines.\n",
    );
    let store = match Store::open(data_dir, folder) {
        Ok(store) => Some(store),
        Err(broken) => {
            unverified.push(broken.message());
            None
        }
    };
    // The folder as it stands now: the tree a green must be of.
    let now = crate::code::timeline::Store::open(
        &data_dir.join(crate::code::timeline::TIMELINE_DIR),
        folder,
    )
    .and_then(|timeline| timeline.snapshot())
    .ok();
    for card in checked {
        let Some(store) = &store else { break };
        let batches = store.batches(&card.task);
        for manifest in batches.values() {
            paths.extend(manifest.files.iter().map(|(path, _)| path.clone()));
        }
        let report = store.last_report(&card.task).ok().flatten();
        let status = report
            .as_ref()
            .and_then(|report| report.get("status"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("missing")
            .to_string();
        let field = |name: &str| {
            report
                .as_ref()
                .and_then(|report| report.get(name))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let latest = store.latest(&card.task).ok().flatten();
        let batch_latest = field("batch").is_some_and(|batch| {
            batches.contains_key(&batch) && latest.as_deref() == Some(batch.as_str())
        });
        let tree_now = field("tree").is_some_and(|tree| now.as_deref() == Some(tree.as_str()));
        let standing_of = match (status.as_str(), batch_latest, tree_now) {
            ("green", true, true) => "green",
            ("green", false, _) => "older_batch",
            ("green", true, false) => "other_tree",
            (other, ..) => other,
        };
        let mut line = format!("{}: {}", card.title, status_phrase(standing_of));
        // The label (pass 5): a contestation proved on the author's second
        // batch, the checks accepting two behaviours for one input, in
        // sight of the review; never a green taken away.
        let contested = report
            .as_ref()
            .and_then(|report| report.get("contested"))
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| !items.is_empty());
        if contested {
            line.push_str(&format!(
                " ({})",
                crate::tr!("the checks accept two behaviours for one input: a rival proved it")
            ));
        }
        match standing_of {
            "green" => {}
            "red" | "tampered" | "print_changed" => red.push(line.clone()),
            _ => unverified.push(line.clone()),
        }
        block.push_str(&format!("- {line}\n"));
        if let Some(runs) = report
            .as_ref()
            .and_then(|report| report.get("runs"))
            .and_then(|runs| runs.as_array())
        {
            for run in runs.iter().take(8) {
                let tail = run
                    .get("tail")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if !tail.trim().is_empty() {
                    let short: String = tail
                        .chars()
                        .rev()
                        .take(1500)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    block.push_str(&super::super::evidence::fenced_for_checks(&short));
                    block.push('\n');
                }
            }
        }
    }
    block.push_str("</app_check_results>\n\n");
    let standing = if !red.is_empty() {
        Standing::Red(red)
    } else if !unverified.is_empty() {
        Standing::Unverified(unverified)
    } else {
        Standing::Green
    };
    Some(TeamChecks {
        standing,
        paths,
        block,
    })
}

/// What a person reads for a card's standing: the report's status, or
/// why a green does not count. In their language.
#[must_use]
pub fn status_phrase(status: &str) -> String {
    match status {
        "green" => crate::tr!("passed"),
        "red" => crate::tr!("did not pass"),
        "tampered" => crate::tr!("the builder touched a check or what runs them"),
        "print_changed" => crate::tr!("the adopted checks changed in the store"),
        "not_verifiable" => crate::tr!("could not be verified"),
        "green_unverifiable" => crate::tr!("passed, but their runner shares the process of the code under test: the green is not proof"),
        "older_batch" => crate::tr!("passed for checks that are no longer the latest adopted"),
        "other_tree" => crate::tr!("passed on another state of the folder than the one judged"),
        "missing" => crate::tr!("not run yet"),
        _ => crate::tr!("in a state Sub Rosa does not know"),
    }
}

/// The app's rule over the seats' criteria. `tampered`: paths the
/// evidence's harness guard found.
pub fn apply(criteria: &mut [CriterionVerdictDto], standing: &Standing, tampered: &[String]) {
    let (to, why) = if !tampered.is_empty() {
        (
            "unsatisfied",
            crate::tr!(
                "The builder's changes touch a check or what decides how the checks run: {paths}.",
                paths = tampered.join(", ")
            ),
        )
    } else {
        match standing {
            Standing::Green => return,
            Standing::Red(lines) => (
                "unsatisfied",
                crate::tr!(
                    "Sub Rosa ran this task's checks and they did not pass: {lines}.",
                    lines = lines.join("; ")
                ),
            ),
            Standing::Unverified(lines) => (
                "unverifiable",
                crate::tr!(
                    "Sub Rosa could not verify this task's checks: {lines}.",
                    lines = lines.join("; ")
                ),
            ),
        }
    };
    for criterion in criteria.iter_mut() {
        if criterion.status == "satisfied" {
            criterion.status = to.to_string();
            criterion.evidence = if criterion.evidence.is_empty() {
                why.clone()
            } else {
                format!("{why} {}", criterion.evidence)
            };
            criterion.seat = "app".to_string();
        }
    }
}
