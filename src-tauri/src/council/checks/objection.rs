//! The objection seat on a batch of checks (lot C7.3): it contests checks
//! too easy to satisfy. A council seat (the app's own completion, ADR-0034),
//! on another family than the check author's (C7.1's constraint).
//!
//! Pass 4 (the pilot's decision): whether a check is ENOUGH cannot be
//! decided by a machine, so the app no longer decides it. What it measures
//! (the gate's notes, the app's wrong implementations the checks passed,
//! the mutants of the builder's code they let live, with their diffs) is
//! information, and it comes here. The seat contests or accepts, with its
//! reasons. A contestation sends the batch back to its author once; after
//! that the card goes on labelled "checks contested", in sight of the
//! review. Never a question to the person, and never a refusal: a check
//! too weak is not a check falsified (integrity is held elsewhere, by
//! structure).
//!
//! A reply the app cannot read is a contestation (`objection_unread`): a
//! seat that said nothing has accepted nothing.

use serde::Deserialize;

use super::mutation::{Fate, Tried};
use super::{Proposal, Reason};

/// The seat's block.
pub const FENCE: &str = "subrosa-objection";

/// What the seat is asked: its system prompt. The card, the batch and what
/// the app measured follow in the user message ([`user_message`]).
pub const SYSTEM: &str = "You are the objection seat of a Sub Rosa team. You read the checks another model wrote for a task card, with what Sub Rosa measured about them: the wrong implementations it wrote that the checks still pass, the small changes to the builder's code (mutants) the checks let live, and the notes of its static gate. You decide whether the checks are enough to tell the card done from not done. Contest a check that would pass without the behaviour the card names: one that asserts a constant, tests a copy of the expected value, checks only that something exists or has some length, accepts any output, reads the result through a normalisation that hides what the card asks for (case, ends, separators), takes its expected value from the code under test, or lets live a mutant that changes behaviour the card names. A mutant that changes nothing the card asks for (an equivalent one, or code outside the card) is no reason to contest. You never write code. End your reply with one fenced block tagged subrosa-objection holding a JSON object {\"contested\": [{\"path\": ..., \"test\": ..., \"why\": ...}]}, the list empty when you accept the checks.";

/// What the app measured, for the seat.
#[derive(Default)]
pub struct Evidence<'a> {
    /// The gate's notes on how much the checks hold.
    pub notes: &'a [super::Note],
    /// The app's wrong implementations the checks passed at step 0.
    pub stubs_passed: &'a [String],
    /// Why no wrong implementation could be run.
    pub stubs_unrun: Option<&'a str>,
    /// The mutants of the builder's code run at the control, each with its
    /// fate (the conditional ones among them).
    pub mutants: &'a [Tried],
    /// The builder's diff holds code, but no mutant could be drawn from it.
    pub no_mutant_drawn: bool,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    path: String,
    #[serde(default)]
    test: String,
    #[serde(default)]
    why: String,
}

#[derive(Deserialize)]
struct Wire {
    contested: Vec<Item>,
    /// A doubt is a contestation: older seats wrote one apart.
    #[serde(default)]
    unsure: Vec<Item>,
}

/// The user message of the seat: the card's interface, the batch (each file
/// fenced), then what the app measured.
#[must_use]
pub fn user_message(interface: &str, proposal: &Proposal, evidence: &Evidence<'_>) -> String {
    let mut out = format!(
        "The card's interface:\n{interface}\n\nThe checks ({}):\n",
        proposal.ecosystem.as_str()
    );
    for file in &proposal.files {
        out.push_str(&format!("\n--- {} ---\n{}\n", file.path, file.content));
    }
    out.push_str("\nWhat Sub Rosa measured (information, not a verdict):\n");
    if evidence.notes.is_empty() {
        out.push_str("- The static gate has no note.\n");
    }
    for note in evidence.notes {
        out.push_str(&format!(
            "- Gate note {} on {}: {}\n",
            note.rule, note.path, note.detail
        ));
    }
    if let Some(why) = evidence.stubs_unrun {
        out.push_str(&format!(
            "- No wrong implementation of Sub Rosa's could be run: {why}\n"
        ));
    } else if evidence.stubs_passed.is_empty() {
        out.push_str("- Every wrong implementation Sub Rosa wrote made the checks fail.\n");
    }
    for stub in evidence.stubs_passed {
        out.push_str(&format!(
            "- The checks PASS on a wrong implementation Sub Rosa wrote: {stub}\n"
        ));
    }
    if evidence.no_mutant_drawn {
        out.push_str("- The builder's diff holds code, but no mutant could be drawn from it: the checks were not shown to tell it from a changed one.\n");
    }
    let survivors: Vec<&Tried> = evidence
        .mutants
        .iter()
        .filter(|tried| tried.fate == Fate::Survived)
        .collect();
    if !evidence.mutants.is_empty() {
        out.push_str(&format!(
            "- {} mutants of the builder's code were run: {} killed, {} survived, {} did not run.\n",
            evidence.mutants.len(),
            evidence.mutants.iter().filter(|t| t.fate == Fate::Killed).count(),
            survivors.len(),
            evidence
                .mutants
                .iter()
                .filter(|t| t.fate == Fate::Stillborn)
                .count(),
        ));
    }
    for tried in &survivors {
        out.push_str(&format!(
            "\nA mutant the checks let live:\n{}\n",
            tried.mutant.diff()
        ));
    }
    for tried in evidence
        .mutants
        .iter()
        .filter(|tried| tried.mutant.conditional && tried.fate != Fate::Survived)
    {
        out.push_str(&format!(
            "\nA conditional mutated ({:?}):\n{}\n",
            tried.fate,
            tried.mutant.diff()
        ));
    }
    out
}

/// What the seat said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    Contested(Vec<Reason>),
}

/// What the seat's reply says; `None` (the seat failed or was silent), or a
/// reply without one readable block, is a contestation.
#[must_use]
pub fn decide(reply: Option<&str>) -> Verdict {
    let unread =
        |detail: &str| Verdict::Contested(vec![Reason::new("objection_unread", "", 0, detail)]);
    let Some(reply) = reply else {
        return unread("The objection seat did not answer: nothing accepted the checks.");
    };
    let mut blocks = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in reply.lines() {
        let line = line.trim_end_matches('\r');
        match open.as_mut() {
            None if line.trim() == format!("```{FENCE}") => open = Some(Vec::new()),
            None => {}
            Some(body) if line.trim() == "```" => {
                blocks.push(body.join("\n"));
                open = None;
            }
            Some(body) => body.push(line),
        }
    }
    let [block] = blocks.as_slice() else {
        return unread("The objection seat's reply holds no single objection block.");
    };
    if open.is_some() {
        return unread("The objection block is not closed.");
    }
    let Ok(wire) = serde_json::from_str::<Wire>(block.trim()) else {
        return unread("The objection seat's block cannot be read.");
    };
    let reasons: Vec<Reason> = wire
        .contested
        .into_iter()
        .chain(wire.unsure)
        .map(|item| {
            let detail = if item.test.is_empty() {
                item.why
            } else {
                format!("{}: {}", item.test, item.why)
            };
            Reason::new(
                "contested",
                &item.path,
                0,
                detail.chars().take(600).collect::<String>(),
            )
        })
        .collect();
    if reasons.is_empty() {
        Verdict::Accepted
    } else {
        Verdict::Contested(reasons)
    }
}
