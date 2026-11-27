//! Who refused a run's approvals in the command line (finishing pass of
//! C8.1's passes 12 and 13, addendum of ADR-0141).
//!
//! A card the CLI's policy refuses with no person to ask (no terminal, a
//! command too long to show, a run started by a script or a bench) reaches
//! the runtime as `approval.respond` `deny`, which the runtime words as
//! "Action denied by user": a sentence that would tell the model a person
//! refused. The CLI notes, for each command card it answers `deny`, whether
//! a person gave that answer, before the runtime is told; the plugin, when
//! it meets the runtime's refusal in its exact words, asks
//! `/approvals/unattended`, which takes the run's oldest note. A refusal no
//! person made is then said to the model as one that waits for a person who
//! is not there, never as the person's.
//!
//! Limits, kept honest: the notes are the run's, in the order the CLI
//! answered; the plugin asks only for a refusal in the runtime's exact
//! words, so a refusal worded otherwise leaves its note for the next one.
//! A run's notes are bounded ([`MAX_NOTES`]).

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use serde_json::json;

use super::{http, lineage_of, lookup, may_act, may_act_on};

/// The most notes one run keeps (the oldest goes first past it).
pub const MAX_NOTES: usize = 64;

/// Per run, for each command card the CLI refused and the runtime has not
/// reported yet: whether a person made that refusal.
static NOTES: LazyLock<Mutex<HashMap<String, VecDeque<bool>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn notes() -> std::sync::MutexGuard<'static, HashMap<String, VecDeque<bool>>> {
    NOTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The CLI refused a command card of the run `run_id`; `by_person`, a
/// person answered it on their terminal. Noted before the runtime is told.
pub fn note_refusal(run_id: &str, by_person: bool) {
    let mut notes = notes();
    let run = notes.entry(run_id.to_string()).or_default();
    if run.len() >= MAX_NOTES {
        run.pop_front();
    }
    run.push_back(by_person);
}

/// Whether the run's oldest refusal not yet reported was made with no
/// person to ask; used once. No note: `false` (the person may have).
#[must_use]
pub fn take_unattended(run_id: &str) -> bool {
    let mut notes = notes();
    let Some(run) = notes.get_mut(run_id) else {
        return false;
    };
    let by_person = run.pop_front();
    if run.is_empty() {
        notes.remove(run_id);
    }
    by_person == Some(false)
}

/// `/approvals/unattended`: the plugin's question, for the session of the
/// refusal it met, behind the same spawn-bound tokens as a rule's.
pub(super) async fn route(request: &http::Request, own_token: &str) -> (u16, serde_json::Value) {
    #[derive(serde::Deserialize)]
    struct Asked {
        session_id: String,
        #[serde(default)]
        lineage: Vec<String>,
    }
    let Ok(asked) = serde_json::from_slice::<Asked>(&request.body) else {
        return (400, json!({"error": "a refusal names its session"}));
    };
    let lineage = lineage_of(&asked.session_id, &asked.lineage);
    let (allowed, run_id) = match lookup(&lineage) {
        Some(run) => (
            may_act(request, own_token, &run, false).await,
            run.run_id.clone(),
        ),
        None => match crate::code::guard::run_following(&lineage) {
            Some(run_id) => (
                may_act_on(request, own_token, &run_id, None, false).await,
                run_id,
            ),
            None => return (200, json!({"unattended": false})),
        },
    };
    if !allowed {
        return (200, json!({"unattended": false}));
    }
    (200, json!({"unattended": take_unattended(&run_id)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal no person made is said once, in the order the CLI
    /// answered; a person's refusal is never one; a run with no note says
    /// no; one run's notes are never another's.
    #[test]
    fn a_refusal_no_person_made_is_taken_once_in_order() {
        let run = "run_unattended-order";
        assert!(!take_unattended(run), "no note: the person may have");
        note_refusal(run, false);
        note_refusal(run, true);
        note_refusal(run, false);
        assert!(!take_unattended("run_unattended-other"));
        assert!(take_unattended(run));
        assert!(!take_unattended(run), "the person's refusal");
        assert!(take_unattended(run));
        assert!(!take_unattended(run), "each note is used once");
    }

    /// A run's notes are bounded: past the bound, the oldest goes.
    #[test]
    fn a_runs_notes_are_bounded() {
        let run = "run_unattended-bounded";
        note_refusal(run, true);
        for _ in 0..MAX_NOTES {
            note_refusal(run, false);
        }
        for _ in 0..MAX_NOTES {
            assert!(take_unattended(run));
        }
        assert!(!take_unattended(run));
    }
}
