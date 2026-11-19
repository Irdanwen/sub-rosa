//! The objection seat on a batch of checks (lot C7.3): it contests checks
//! too easy to satisfy. A council seat (the app's own completion, ADR-0034),
//! on another family than the check author's (C7.1's constraint).
//!
//! Its word can only take away: a contested check refuses the batch, a
//! doubt asks the person, and a reply the app cannot read refuses (a seat
//! that said nothing has not cleared anything). It never adopts a batch
//! the app's own gates refused.

use serde::Deserialize;

use super::{Decision, Proposal, Reason};

/// The seat's block.
pub const FENCE: &str = "subrosa-objection";

/// What the seat is asked: its system prompt. The batch and the card
/// follow in the user message ([`user_message`]).
pub const SYSTEM: &str = "You are the objection seat of a Sub Rosa team. You read the checks another model wrote for a task card, and you contest every check that would pass without the task being done: one that asserts a constant, tests a mock or a copy of the expected value, checks only that something exists, accepts any output, or could pass on code that ignores the card's interface. You never write code and you never approve: you only contest or say what you are unsure of. End your reply with one fenced block tagged subrosa-objection holding a JSON object {\"contested\": [{\"path\": ..., \"test\": ..., \"why\": ...}], \"unsure\": [{\"path\": ..., \"test\": ..., \"why\": ...}]}, both lists empty when you contest nothing.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    path: String,
    #[serde(default)]
    test: String,
    why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    contested: Vec<Item>,
    unsure: Vec<Item>,
}

/// The user message of the seat: the card's interface and the batch, each
/// file fenced.
#[must_use]
pub fn user_message(interface: &str, proposal: &Proposal) -> String {
    let mut out = format!(
        "The card's interface:\n{interface}\n\nThe checks ({}):\n",
        proposal.ecosystem.as_str()
    );
    for file in &proposal.files {
        out.push_str(&format!("\n--- {} ---\n{}\n", file.path, file.content));
    }
    out
}

/// What the seat's reply decides; `None` (the seat failed or was silent)
/// refuses.
#[must_use]
pub fn decide(reply: Option<&str>) -> Decision {
    let refuse =
        |detail: &str| Decision::Refuse(vec![Reason::new("objection_unread", "", 0, detail)]);
    let Some(reply) = reply else {
        return refuse("The objection seat did not answer: nothing cleared the checks.");
    };
    let mut blocks = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in reply.lines() {
        let line = line.trim_end_matches('\r');
        match open.as_mut() {
            None if line == format!("```{FENCE}") => open = Some(Vec::new()),
            None => {}
            Some(body) if line == "```" => {
                blocks.push(body.join("\n"));
                open = None;
            }
            Some(body) => body.push(line),
        }
    }
    let [block] = blocks.as_slice() else {
        return refuse("The objection seat's reply holds no single objection block.");
    };
    if open.is_some() {
        return refuse("The objection block is not closed.");
    }
    let Ok(wire) = serde_json::from_str::<Wire>(block.trim()) else {
        return refuse("The objection seat's block cannot be read.");
    };
    let reasons = |items: Vec<Item>, rule: &'static str| -> Vec<Reason> {
        items
            .into_iter()
            .map(|item| {
                let detail = if item.test.is_empty() {
                    item.why
                } else {
                    format!("{}: {}", item.test, item.why)
                };
                Reason::new(
                    rule,
                    &item.path,
                    0,
                    detail.chars().take(600).collect::<String>(),
                )
            })
            .collect()
    };
    Decision::of(
        reasons(wire.contested, "contested"),
        reasons(wire.unsure, "objection_unsure"),
    )
}
