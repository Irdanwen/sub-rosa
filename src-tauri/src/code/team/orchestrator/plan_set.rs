//! What comes next for a loop with parallel builders (lot C7.7): the same
//! pure function over the rows as [`super::plan::next`], but a SET of steps,
//! one per card that can go on, instead of the first card's.
//!
//! The rules it keeps on top of the sequential plan:
//!
//! - a card at work is never given a second step while its line is live (one
//!   turn at a time for a card), and a card never begins unless the schedule
//!   admits it ([`crate::code::team::parallel::schedule::admit`]: at most
//!   `limit` at work, scopes that may touch the same file never together,
//!   the pilot's serialization respected);
//! - a card that needs the pilot (paused, a question) or a row that cannot
//!   be read stops everything new: what is live is waited for, and nothing
//!   new is asked until the pilot has decided;
//! - a card done and controlled is merged, one at a time, before the loop
//!   finishes.

use std::collections::{HashMap, HashSet};

use super::ledger::{CardRow, Snapshot};
use super::plan::{self, card_next, Idle, Next, Why};
use super::State;
use crate::code::team::parallel::schedule::{self, Candidate, Wait};
use crate::code::team::parallel::Phase as TreePhase;

/// What the parallel plan reads besides the loop's rows.
pub struct Ctx<'a> {
    /// The builders at most at once.
    pub limit: usize,
    /// The principal scope of each card.
    pub scopes: &'a HashMap<String, Vec<String>>,
    /// The card each serialized card waits for.
    pub serial: &'a HashMap<String, String>,
    /// The phase of each card's tree.
    pub trees: &'a HashMap<String, TreePhase>,
}

fn candidate(ctx: &Ctx<'_>, card: &CardRow) -> Candidate {
    Candidate {
        id: card.id.clone(),
        scope: ctx.scopes.get(&card.id).cloned().unwrap_or_default(),
        after: ctx.serial.get(&card.id).cloned(),
    }
}

/// Whether a card's tree is behind it: merged, given up, cleared, or none.
fn settled_tree(ctx: &Ctx<'_>, card: &str) -> bool {
    !matches!(
        ctx.trees.get(card),
        Some(TreePhase::Creating | TreePhase::Ready | TreePhase::Paused | TreePhase::Merging)
    )
}

/// The steps to take now. Empty is never returned: a loop with nothing to do
/// says why ([`Next::Idle`]), or stops, said.
#[must_use]
pub fn next_set(snapshot: &Snapshot, live: &dyn Fn(&str) -> bool, ctx: &Ctx<'_>) -> Vec<Next> {
    if let Some(stopped) = plan::checked(snapshot) {
        return vec![stopped];
    }
    let open: Vec<_> = snapshot
        .lines
        .iter()
        .filter(|line| line.state.is_open())
        .collect();
    if let Some(line) = open
        .iter()
        .find(|line| line.state == State::Answered && !live(&line.id))
    {
        return vec![Next::Resume(line.id.clone())];
    }
    let dead: Vec<String> = open
        .iter()
        .filter(|line| !live(&line.id))
        .map(|line| line.id.clone())
        .collect();
    if !dead.is_empty() {
        return vec![Next::Recover(dead)];
    }
    let live_lines: Vec<&str> = open.iter().map(|line| line.id.as_str()).collect();
    let live_cards: HashSet<&str> = open.iter().map(|line| line.task_id.as_str()).collect();

    let mut runs = Vec::new();
    let mut marks = Vec::new();
    let mut merges = Vec::new();
    let mut waiting = Vec::new();
    let mut active = Vec::new();
    let mut blocker: Option<Next> = None;
    let mut pilot: Option<Next> = None;
    for card in &snapshot.cards {
        match card.status.as_str() {
            "failed" => continue,
            "done" => {
                if !settled_tree(ctx, &card.id) {
                    // Done, but not yet in the person's branch: a card whose
                    // scope may touch the same files waits for the merge, so
                    // it starts from what was merged.
                    merges.push(card.id.clone());
                    active.push(candidate(ctx, card));
                }
                continue;
            }
            "paused" => {
                blocker.get_or_insert(Next::Idle(Idle::WaitingPilot(card.id.clone())));
                continue;
            }
            _ => {}
        }
        if live_cards.contains(card.id.as_str()) {
            active.push(candidate(ctx, card));
            continue;
        }
        if snapshot.lines_of(&card.id).is_empty() {
            waiting.push(candidate(ctx, card));
            continue;
        }
        active.push(candidate(ctx, card));
        match card_next(snapshot, card) {
            step @ Next::Run(_) => runs.push(step),
            Next::MarkDone(task) => marks.push(Next::MarkDone(task)),
            stop @ Next::Stop(_) => return vec![stop],
            ask @ Next::Pilot { .. } => {
                pilot.get_or_insert(ask);
            }
            idle @ Next::Idle(_) => {
                blocker.get_or_insert(idle);
            }
            other => runs.push(other),
        }
    }
    // A card that waits for one that can never be done is the pilot's.
    let status_of = |id: &str| {
        snapshot
            .cards
            .iter()
            .find(|card| card.id == id)
            .map(|card| card.status.as_str())
    };
    let after = |id: &str| match status_of(id) {
        Some("done") if settled_tree(ctx, id) => Wait::Over,
        Some("failed") | None => Wait::Never,
        _ => Wait::Pending,
    };
    for card in &waiting {
        if card.after.as_deref().map(after) == Some(Wait::Never) {
            return vec![Next::Pilot {
                task_id: card.id.clone(),
                why: Why::Blocked,
            }];
        }
    }
    if blocker.is_some() || pilot.is_some() {
        // Nothing new while the pilot or the person is awaited: what is
        // live is waited for, the rest of what is due is only marked.
        if !marks.is_empty() {
            return marks;
        }
        if let Some(line) = live_lines.first() {
            return vec![Next::Idle(Idle::InFlight((*line).to_string()))];
        }
        return vec![pilot.or(blocker).unwrap_or(Next::Idle(Idle::NotRunning))];
    }
    let mut out = marks;
    out.extend(runs);
    let room = ctx.limit.saturating_sub(active.len());
    for id in schedule::admit(&waiting, &active, active.len() + room, &after) {
        if let Some(card) = snapshot.cards.iter().find(|card| card.id == id) {
            out.push(card_next(snapshot, card));
        }
    }
    if let Some(task) = merges.into_iter().next() {
        out.push(Next::Merge(task));
    }
    if !out.is_empty() {
        return out;
    }
    if let Some(line) = live_lines.first() {
        return vec![Next::Idle(Idle::InFlight((*line).to_string()))];
    }
    let undone = snapshot
        .cards
        .iter()
        .any(|card| !matches!(card.status.as_str(), "done" | "failed"));
    if undone {
        return vec![Next::Stop(super::Illegible::new(
            "the cards left to do, none of which can begin",
        ))];
    }
    let finished = snapshot
        .lines
        .iter()
        .any(|line| line.phase == super::Phase::Finish && line.state == State::Settled);
    vec![if finished {
        Next::Idle(Idle::Finished)
    } else {
        Next::Finish
    }]
}
