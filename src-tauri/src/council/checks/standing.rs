//! The checks as the verdict's third source of evidence (lot C7.4), beside
//! the folder's capture and the agent's reply: what the app ran, read from
//! the reports it kept in its store, never from what a seat or the builder
//! says about them.
//!
//! The rule is the app's, after the seats: a task whose checks are not
//! green fails its criteria. Red, tampered, or a store that no longer holds
//! what was adopted: every "satisfied" becomes "unsatisfied". Not verified
//! (no report, a runner the app cannot trust, a run it could not read):
//! every "satisfied" becomes "unverifiable". The seats only ever lose a
//! pass here; the checks never grant one.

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
        let batch_known = report
            .as_ref()
            .and_then(|report| report.get("batch"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|batch| batches.contains_key(batch));
        let line = format!("{}: {status}", card.title);
        match (status.as_str(), batch_known) {
            ("green", true) => {}
            ("red" | "tampered" | "print_changed", _) => red.push(line.clone()),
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

/// The app's rule over the seats' criteria. `tampered`: paths the
/// evidence's harness guard found.
pub fn apply(criteria: &mut [CriterionVerdictDto], standing: &Standing, tampered: &[String]) {
    let (to, why) = if !tampered.is_empty() {
        (
            "unsatisfied",
            format!(
                "The builder's diff touches a check or the harness: {}.",
                tampered.join(", ")
            ),
        )
    } else {
        match standing {
            Standing::Green => return,
            Standing::Red(lines) => (
                "unsatisfied",
                format!("The app's checks are not green: {}.", lines.join("; ")),
            ),
            Standing::Unverified(lines) => (
                "unverifiable",
                format!("The app could not verify the checks: {}.", lines.join("; ")),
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
