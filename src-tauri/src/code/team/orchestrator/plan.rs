//! What comes next, from the rows alone: a pure function, so the seven
//! phases, the reprises and every stop are tested without a database or a
//! model, and so a restart reads exactly what a running loop does.
//!
//! Nothing here skips a phase. A row it cannot read, a word that does not
//! belong to the phase it is in, or an outcome that contradicts the one
//! before it is a [`Next::Stop`], said, never a guess.

use super::ledger::{CardRow, Line, Snapshot};
use super::{Illegible, Outcome, Phase, State, Status, MAX_QUESTIONS, MAX_REPRISES};

/// Why the pilot decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Two reprises are used.
    Exhausted,
    /// Nothing can be verified for this card: a reprise would change
    /// nothing.
    NotVerifiable,
    /// The builder asked more questions than a card allows.
    Questions,
    /// The builder's turn wrote outside its tree (lot C7.7).
    Escaped,
    /// A merge went back: a conflict, a moved branch, a dirty path.
    Merge,
    /// The card waits for one that failed.
    Blocked,
    /// The tree of the card could not be made or found.
    Tree,
}

impl Why {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exhausted => "reprises_used",
            Self::NotVerifiable => "not_verifiable",
            Self::Questions => "questions",
            Self::Escaped => "escaped",
            Self::Merge => "merge",
            Self::Blocked => "blocked",
            Self::Tree => "tree",
        }
    }
}

/// Why nothing is done now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Idle {
    NotRunning,
    /// A call is being made by this process.
    InFlight(String),
    /// The pilot's decision is awaited.
    WaitingPilot(String),
    /// The person's answer to the builder's question is awaited.
    WaitingAnswer(String),
    Finished,
}

/// One step to take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub task_id: String,
    pub phase: Phase,
    pub attempt: i64,
    pub turn: i64,
    /// The role that makes it: a session role, a seat, or `app`.
    pub role: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Idle(Idle),
    /// Lines left `intended` by a process that did not make their call.
    Recover(Vec<String>),
    /// A line left `answered`: the app's step on its reply is made again.
    Resume(String),
    Run(Step),
    /// The decision said done: the card is marked so (a restart may have
    /// come between the line and the mark).
    MarkDone(String),
    /// The pilot decides, for this card and for this reason.
    Pilot {
        task_id: String,
        why: Why,
    },
    Stop(Illegible),
    Finish,
    /// The card is done and controlled: its tree is merged now (lot C7.7,
    /// parallel loops only).
    Merge(String),
}

/// What a phase may end with.
#[must_use]
pub fn allowed(phase: Phase, outcome: Outcome) -> bool {
    use Outcome::{
        Adopted, Done, Escaped, Finished, Green, GreenUnverified, Handoff, Held, Lost, NotHeld,
        NotVerifiable, Ok, Pilot, PrintChanged, Question, Red, Refused, Retry, Silent, Tampered,
    };
    match phase {
        Phase::Interview | Phase::Mandate => outcome == Ok,
        Phase::Checks => matches!(outcome, Ok | Adopted | Refused | Silent | Lost | Escaped),
        Phase::Code => matches!(outcome, Handoff | Question | Silent | Lost | Escaped),
        Phase::Control => matches!(
            outcome,
            Ok | Green
                | GreenUnverified
                | Red
                | Tampered
                | NotVerifiable
                | PrintChanged
                | Held
                | NotHeld
                | Silent
                | Lost
        ),
        Phase::Decision => matches!(outcome, Done | Retry | Pilot),
        Phase::Finish => outcome == Finished,
    }
}

fn step(task: &str, phase: Phase, attempt: i64, turn: i64, role: &'static str) -> Next {
    Next::Run(Step {
        task_id: task.to_string(),
        phase,
        attempt,
        turn,
        role,
    })
}

/// The card's next step after a failure of `phase` at `attempt`: the same
/// phase again as a reprise, or the pilot when none is left. Never a third.
fn reprise(task: &str, phase: Phase, attempt: i64, role: &'static str) -> Next {
    if attempt + 1 > MAX_REPRISES {
        return Next::Pilot {
            task_id: task.to_string(),
            why: Why::Exhausted,
        };
    }
    step(task, phase, attempt + 1, 0, role)
}

/// The role that checks of a card kind: the check author when the kind
/// takes checks, the app (which notes there is nothing to write) otherwise.
fn checks_role(card: &CardRow) -> &'static str {
    match card.check_kind.as_str() {
        "red_green" | "green_green" => "check_author",
        _ => "app",
    }
}

/// `Some` when nothing is to be done at all: the loop is not running, or a
/// row cannot be read (a stop, said). Shared by the sequential and the
/// parallel plan.
pub(super) fn checked(snapshot: &Snapshot) -> Option<Next> {
    if snapshot.row.status != Status::Running {
        return Some(Next::Idle(Idle::NotRunning));
    }
    for line in &snapshot.lines {
        if let Some(outcome) = line.outcome {
            if !allowed(line.phase, outcome) {
                return Some(Next::Stop(Illegible::new(format!(
                    "the outcome {} of a {} line",
                    outcome.as_str(),
                    line.phase.as_str()
                ))));
            }
        } else if line.state == State::Settled {
            return Some(Next::Stop(Illegible::new(
                "a settled line without an outcome",
            )));
        }
    }
    None
}

/// What is next for `snapshot`. `live` says whether this process is making
/// the call of a line (the database never says it).
#[must_use]
pub fn next(snapshot: &Snapshot, live: &dyn Fn(&str) -> bool) -> Next {
    if let Some(stopped) = checked(snapshot) {
        return stopped;
    }
    // A line in the middle of a call or of its step comes before anything.
    let open: Vec<&Line> = snapshot
        .lines
        .iter()
        .filter(|line| line.state.is_open())
        .collect();
    if let Some(line) = open.iter().find(|line| live(&line.id)) {
        return Next::Idle(Idle::InFlight(line.id.clone()));
    }
    if let Some(line) = open.iter().find(|line| line.state == State::Answered) {
        return Next::Resume(line.id.clone());
    }
    let dead: Vec<String> = open.iter().map(|line| line.id.clone()).collect();
    if !dead.is_empty() {
        return Next::Recover(dead);
    }
    for card in &snapshot.cards {
        match card.status.as_str() {
            "done" | "failed" => continue,
            "paused" => return Next::Idle(Idle::WaitingPilot(card.id.clone())),
            _ => return card_next(snapshot, card),
        }
    }
    let finished = snapshot
        .lines
        .iter()
        .any(|line| line.phase == Phase::Finish && line.state == State::Settled);
    if finished {
        Next::Idle(Idle::Finished)
    } else {
        Next::Finish
    }
}

pub(super) fn card_next(snapshot: &Snapshot, card: &CardRow) -> Next {
    let lines = snapshot.lines_of(&card.id);
    let Some(last) = lines.last() else {
        return step(&card.id, Phase::Checks, 0, 0, checks_role(card));
    };
    let task = card.id.as_str();
    let attempt = last.attempt;
    let outcome = last.outcome.unwrap_or(Outcome::Lost);
    let lost = last.state == State::Lost;
    match last.phase {
        Phase::Checks => {
            if outcome == Outcome::Escaped {
                return Next::Idle(Idle::WaitingPilot(card.id.clone()));
            }
            if lost || matches!(outcome, Outcome::Refused | Outcome::Silent) {
                reprise(task, Phase::Checks, attempt, checks_role(card))
            } else {
                step(task, Phase::Code, attempt, 0, "builder")
            }
        }
        Phase::Code => {
            if lost || outcome == Outcome::Silent {
                return reprise(task, Phase::Code, attempt, "builder");
            }
            if outcome == Outcome::Escaped {
                return Next::Idle(Idle::WaitingPilot(card.id.clone()));
            }
            if outcome == Outcome::Question {
                let seq = last.detail["questionSeq"].as_i64().unwrap_or(0);
                let asked = lines
                    .iter()
                    .filter(|line| {
                        line.phase == Phase::Code && line.outcome == Some(Outcome::Question)
                    })
                    .count();
                if !card.answered.contains(&seq) {
                    return Next::Idle(Idle::WaitingAnswer(card.id.clone()));
                }
                if i64::try_from(asked).unwrap_or(i64::MAX) > MAX_QUESTIONS {
                    return Next::Pilot {
                        task_id: card.id.clone(),
                        why: Why::Questions,
                    };
                }
                return step(task, Phase::Code, attempt, last.turn + 1, "builder");
            }
            step(task, Phase::Control, attempt, 0, "app")
        }
        Phase::Control => control_next(card, last, lost, outcome),
        Phase::Decision => match outcome {
            Outcome::Retry => step(task, Phase::Code, attempt + 1, 0, "builder"),
            Outcome::Pilot => Next::Idle(Idle::WaitingPilot(card.id.clone())),
            _ => Next::MarkDone(card.id.clone()),
        },
        // A card's lines never end on the mandate's phases.
        Phase::Interview | Phase::Mandate | Phase::Finish => Next::Stop(Illegible::new(format!(
            "a {} line on the card {}",
            last.phase.as_str(),
            card.title
        ))),
    }
}

fn control_next(card: &CardRow, last: &Line, lost: bool, outcome: Outcome) -> Next {
    let task = card.id.as_str();
    let attempt = last.attempt;
    if lost {
        return reprise(task, Phase::Control, attempt, "app");
    }
    if last.turn == 0 {
        return match outcome {
            Outcome::Ok | Outcome::Green | Outcome::GreenUnverified => {
                step(task, Phase::Control, attempt, 1, "verdict")
            }
            Outcome::Red | Outcome::Tampered => step(task, Phase::Decision, attempt, 0, "app"),
            Outcome::NotVerifiable => Next::Pilot {
                task_id: card.id.clone(),
                why: Why::NotVerifiable,
            },
            Outcome::PrintChanged => Next::Stop(Illegible::new(
                "the adopted checks, which are no longer what was adopted",
            )),
            _ => reprise(task, Phase::Control, attempt, "app"),
        };
    }
    match outcome {
        Outcome::Held | Outcome::NotHeld => step(task, Phase::Decision, attempt, 0, "app"),
        _ => reprise(task, Phase::Control, attempt, "app"),
    }
}
