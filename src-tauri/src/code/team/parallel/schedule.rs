//! Which cards work together (lot C7.7): a pure function, so the scope rule
//! and the pilot's serialization are tested without a database or a git.
//!
//! A card's scope is PRINCIPAL, never exclusive: it is what the card mainly
//! touches, read to decide who may start beside whom. Two cards whose scopes
//! may touch the same file do not start together; the second waits for the
//! first to be done and merged. A card with no scope, or one this reads as
//! unsafe (`..`, absolute, `.git`), may touch anything and works alone.
//! Whatever a card then really touches is the watch's to see
//! ([`super::watch`]): leaving the scope pauses it, and the pilot serializes.

use std::collections::BTreeSet;

/// A card, as the schedule needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub scope: Vec<String>,
    /// The card it waits for, when the pilot serialized the two.
    pub after: Option<String>,
}

/// What a card's `after` stands at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Done and merged: the card may start.
    Over,
    /// Not yet.
    Pending,
    /// Failed or gone: it will never be, so the card cannot start.
    Never,
}

/// A scope entry as a plain list of names, or `None` when it is unsafe.
fn parts(entry: &str) -> Option<Vec<&str>> {
    let trimmed = entry
        .trim()
        .trim_end_matches("/**")
        .trim_end_matches("/*")
        .trim_end_matches('/');
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains('\\') {
        return None;
    }
    let names: Vec<&str> = trimmed.split('/').filter(|part| *part != ".").collect();
    if names.is_empty()
        || names
            .iter()
            .any(|part| part.is_empty() || *part == ".." || part.eq_ignore_ascii_case(".git"))
        || trimmed.contains('*')
    {
        return None;
    }
    Some(names)
}

fn related(a: &[&str], b: &[&str]) -> bool {
    let n = a.len().min(b.len());
    a[..n] == b[..n]
}

/// Whether two scopes may touch the same file. What cannot be read as a
/// plain place (an empty scope, a glob, `..`) may touch anything.
#[must_use]
pub fn overlaps(a: &[String], b: &[String]) -> bool {
    let (Some(a), Some(b)) = (
        a.iter().map(|e| parts(e)).collect::<Option<Vec<_>>>(),
        b.iter().map(|e| parts(e)).collect::<Option<Vec<_>>>(),
    ) else {
        return true;
    };
    if a.is_empty() || b.is_empty() {
        return true;
    }
    a.iter().any(|x| b.iter().any(|y| related(x, y)))
}

/// Whether the file `name` (relative to a tree, `/`-separated) is outside a
/// card's principal scope. What cannot be read as plain places (an empty
/// scope, a glob, `..`) may touch anything, so nothing is outside it.
#[must_use]
pub fn outside(scope: &[String], name: &str) -> bool {
    let Some(places) = scope
        .iter()
        .map(|entry| parts(entry))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if places.is_empty() {
        return false;
    }
    let file: Vec<&str> = name.split('/').filter(|part| !part.is_empty()).collect();
    !places.iter().any(|place| related(place, &file))
}

/// The cards to start now, in the order given, among `waiting` (cards that
/// have not begun), beside `active` (cards at work): at most `limit` at
/// work in all, none whose scope may touch an active card's or one picked
/// before it, none whose `after` is not over.
#[must_use]
pub fn admit(
    waiting: &[Candidate],
    active: &[Candidate],
    limit: usize,
    after: &dyn Fn(&str) -> Wait,
) -> Vec<String> {
    let mut at_work: Vec<&Candidate> = active.iter().collect();
    let mut picked = Vec::new();
    let mut seen = BTreeSet::new();
    for card in waiting {
        if at_work.len() >= limit {
            break;
        }
        if !seen.insert(card.id.clone()) {
            continue;
        }
        if let Some(wait) = &card.after {
            if after(wait) != Wait::Over {
                continue;
            }
        }
        if at_work
            .iter()
            .any(|other| overlaps(&card.scope, &other.scope))
        {
            continue;
        }
        at_work.push(card);
        picked.push(card.id.clone());
    }
    picked
}

/// A cycle among `(card, after)` pairs, if adding `(task, after)` would make
/// one: the pilot serializes a card after another, never in a circle.
#[must_use]
pub fn would_cycle(pairs: &[(String, String)], task: &str, after: &str) -> bool {
    let mut at = after.to_string();
    for _ in 0..=pairs.len() {
        if at == task {
            return true;
        }
        match pairs.iter().find(|(card, _)| *card == at) {
            Some((_, next)) => at = next.clone(),
            None => return false,
        }
    }
    true
}
