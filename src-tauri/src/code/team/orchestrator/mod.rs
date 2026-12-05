//! The team's loop (lot C7.5, plan section 8, ADR-0132 addendum of
//! 2026-11-30): the seven phases as rows, driven by the app, never by a
//! model.
//!
//! ```text
//! 1 interview  2 mandate  3 checks  4 code  5 control  6 decision  7 finish
//! ```
//!
//! Interview and mandate are what the lead and the council did before the
//! cards existed: the loop records them as settled lines when it starts.
//! Checks, code, control and decision are a card's, in that order, and a
//! red decision sends the card back to the code with the failing output, at
//! most twice ([`MAX_REPRISES`]), after which the pilot decides
//! ([`drive::decide`]). Finish is the whole mandate's.
//!
//! What this module holds, and where:
//!
//! - [`ledger`]: the rows (migration 095). A paid call writes its line
//!   BEFORE it is made, with its reservation held against the role's cap and
//!   the card's budget in the same transaction, and settles it after. That
//!   one write is the intent, the reservation and the "maybe billed" a
//!   restart reads;
//! - [`plan`]: from the rows alone, what comes next ([`plan::next`], a pure
//!   function): the seven phases, the reprises, the pilot's turn, and a
//!   stop said whenever a row cannot be read, never a phase skipped;
//! - [`budget`]: the cap of each role, the quote made before the start, and
//!   the estimate a call reserves;
//! - [`turns`]: what a turn is told (the repository brief at the head of
//!   every prompt, the role's block, the card, the adopted checks the
//!   builder may read and never write) and how its reply is read;
//! - [`drive`]: the loop itself over [`drive::Effects`] (what the world does
//!   for it), the report of a turn, the pilot's decision, and the sweep a
//!   launch makes ([`drive::resume_pool`], called by
//!   `crate::background::sweep` through [`resume_unfinished`]);
//! - [`effects`]: the app's own [`drive::Effects`].
//!
//! The rules the loop keeps, each with a test and a mutant:
//!
//! - **A settled paid call is never made again.** A line is `intended` when
//!   the call is about to be made, `answered` once its reply is kept (the
//!   app's own step on it is then free and runs again), `settled` when that
//!   step is done. A line found `intended` by a process that did not make
//!   the call is `lost`: possibly billed, its reservation counted as spent.
//!   The turn is made again only as a reprise (counted, at most two a card)
//!   or after the pilot's decision.
//! - **One turn at a time for a card, one writer a tree.** Two indexes of
//!   the database say it (a second open line of a card, a second builder in
//!   a folder, a second live loop on a folder are refused by the write).
//! - **Fail closed.** A row of a later version, a word this build does not
//!   know, a role without a model the operator serves or without a price:
//!   the loop stops and says why ([`plan::Next::Stop`]).
//! - **A run without a budget spends nothing.** No cap, no reservation, no
//!   call.
//! - **The families.** The check author and the verdict never run on the
//!   builder's family, checked again at every turn against the roster the
//!   loop froze when it started.
//! - **Alive is a question of the process.** Whether a line is being worked
//!   on is [`drive::live`], in memory (the verdict's own
//!   `SittingClaim` rule, ADR-0018): the database never tells a live line
//!   from a dead one, or a warm resume would run it twice.
//!
//! Desktop only, like the rest of `code::team`.

/// A point where a test may cut the process, for the bench of cuts
/// (`cuts.rs`) and the tests that need "the process died right here": nothing
/// outside the tests. `SUBROSA_CUT_AT` names the point, `SUBROSA_CUT_NTH`
/// the pass at which the process dies by SIGKILL, with no destructor and no
/// flush; a test may also hold a task at a point for ever ([`HOLD`]) and
/// abort it, which drops what it held as a death does.
macro_rules! kill_point {
    ($name:literal) => {
        #[cfg(test)]
        $crate::code::team::orchestrator::cut_here($name).await;
    };
}

/// Where a test holds a task, and the flag the task raises once it is held.
#[cfg(test)]
#[derive(Clone)]
pub struct Held {
    pub at: &'static str,
    pub parked: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Given, the task goes on once it is notified, instead of staying held
    /// for ever (a pause, not a death).
    pub resume: Option<std::sync::Arc<tokio::sync::Notify>>,
}

#[cfg(test)]
tokio::task_local! {
    /// The point this task is held at, when a test says so.
    pub static HOLD: Held;
}

#[cfg(test)]
pub async fn cut_here(name: &str) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static PASSES: AtomicU64 = AtomicU64::new(0);
    let held = HOLD
        .try_with(Clone::clone)
        .ok()
        .filter(|held| held.at == name);
    if let Some(held) = held {
        held.parked.store(true, Ordering::SeqCst);
        match &held.resume {
            Some(resume) => resume.notified().await,
            None => std::future::pending::<()>().await,
        }
    }
    if std::env::var("SUBROSA_CUT_AT").as_deref() != Ok(name) {
        return;
    }
    let nth: u64 = std::env::var("SUBROSA_CUT_NTH")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    if PASSES.fetch_add(1, Ordering::SeqCst) + 1 == nth {
        #[cfg(unix)]
        // SAFETY: kill(2) on this very process, at a point chosen by the bench.
        unsafe {
            libc::kill(libc::getpid(), libc::SIGKILL);
        }
        std::process::exit(137);
    }
}

pub mod budget;
pub mod causes;
pub mod decision;
pub mod drive;
pub mod effects;
pub mod executor;
pub mod ledger;
pub mod parallel_glue;
pub mod plan;
pub mod plan_set;
pub mod reader;
pub mod surface;
pub mod turns;
pub mod verdict;
pub mod wire;

#[cfg(all(test, target_os = "macos"))]
mod app_run_tests;
#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod cuts;
#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod drive_tests;
#[cfg(test)]
mod executor_tests;
#[cfg(test)]
mod ledger_tests;
#[cfg(test)]
mod money_tests;
#[cfg(test)]
mod pass3_tests;
#[cfg(test)]
mod pass4_tests;
#[cfg(test)]
mod pass5_tests;
#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod private_tests;
#[cfg(test)]
mod race_tests;
#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod restart_tests;
#[cfg(test)]
mod surface_tests;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod unstarted4_tests;
#[cfg(test)]
mod unstarted5_tests;
#[cfg(test)]
mod unstarted6_tests;
#[cfg(test)]
mod unstarted_tests;

use serde::Serialize;

pub use drive::resume_unfinished;

/// The version of the rows this build writes and reads. A loop or a line of
/// a later version is never read by an earlier one.
pub const FORMAT: i64 = 1;

/// The reprises a card may use, counting those a restart cost: past them,
/// the pilot decides.
pub const MAX_REPRISES: i64 = 2;

/// The questions a builder may put on one card before the pilot decides.
pub const MAX_QUESTIONS: i64 = 3;

/// How long a turn handed to the window may stay out. Past it the line is no
/// longer alive: a window reloaded, or closed, does not leave a line alive
/// until the next launch. The line is then lost and counted, and a late
/// report is not taken for a call made here.
pub const TURN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(3 * 60 * 60);

/// The phases, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Interview,
    Mandate,
    Checks,
    Code,
    Control,
    Decision,
    Finish,
}

impl Phase {
    pub const ALL: [Phase; 7] = [
        Phase::Interview,
        Phase::Mandate,
        Phase::Checks,
        Phase::Code,
        Phase::Control,
        Phase::Decision,
        Phase::Finish,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Interview => "interview",
            Self::Mandate => "mandate",
            Self::Checks => "checks",
            Self::Code => "code",
            Self::Control => "control",
            Self::Decision => "decision",
            Self::Finish => "finish",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|phase| phase.as_str() == word)
    }
}

/// Where a line stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The call is about to be made, or is being made: its reservation is
    /// held.
    Intended,
    /// The call is over and its reply is kept: only the app's own step on
    /// it is left, free, and made again if it was cut.
    Answered,
    Settled,
    /// Intended in a process that did not make the call: possibly billed,
    /// counted as spent, made again only as a reprise.
    Lost,
}

impl State {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intended => "intended",
            Self::Answered => "answered",
            Self::Settled => "settled",
            Self::Lost => "lost",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        [Self::Intended, Self::Answered, Self::Settled, Self::Lost]
            .into_iter()
            .find(|state| state.as_str() == word)
    }

    /// The call may still be in flight, or its step may be unmade.
    #[must_use]
    pub fn is_open(self) -> bool {
        matches!(self, Self::Intended | Self::Answered)
    }
}

/// How a loop stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    /// Waiting for the pilot's decision or the person's answer.
    Waiting,
    Stopped,
    Finished,
    Failed,
}

impl Status {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Stopped => "stopped",
            Self::Finished => "finished",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        [
            Self::Running,
            Self::Waiting,
            Self::Stopped,
            Self::Finished,
            Self::Failed,
        ]
        .into_iter()
        .find(|status| status.as_str() == word)
    }
}

/// What a line ended with: a closed list, the words the plan reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// An app step with nothing to say (the phases done before the cards,
    /// a card that takes no checks).
    Ok,
    /// The check author's batch is adopted.
    Adopted,
    /// The batch was refused, or the author answered nothing readable.
    Refused,
    /// The builder ended with its handoff note.
    Handoff,
    /// The builder ended with a question for the lead.
    Question,
    /// A turn that gave nothing readable (an error, no handoff, silence).
    Silent,
    /// The checks passed and nothing else is wrong.
    Green,
    /// The checks passed, but their runner shares the process of the code
    /// under test: given to the review, never counted as proof.
    GreenUnverified,
    Red,
    /// The builder's diff touched a check or the harness.
    Tampered,
    /// Nothing can be verified for this card.
    NotVerifiable,
    /// The store no longer holds what was adopted.
    PrintChanged,
    /// The seats held the work.
    Held,
    NotHeld,
    /// The decision: the card is done.
    Done,
    /// The decision: back to the builder.
    Retry,
    /// The decision: the pilot decides.
    Pilot,
    /// The finish.
    Finished,
    /// A call that did not come back, counted (what a lost line ends as).
    Lost,
    /// The builder's turn wrote outside its own tree (lot C7.7): the card
    /// is paused, and the pilot decides.
    Escaped,
}

const OUTCOMES: [Outcome; 20] = [
    Outcome::Ok,
    Outcome::Adopted,
    Outcome::Refused,
    Outcome::Handoff,
    Outcome::Question,
    Outcome::Silent,
    Outcome::Green,
    Outcome::GreenUnverified,
    Outcome::Red,
    Outcome::Tampered,
    Outcome::NotVerifiable,
    Outcome::PrintChanged,
    Outcome::Held,
    Outcome::NotHeld,
    Outcome::Done,
    Outcome::Retry,
    Outcome::Pilot,
    Outcome::Finished,
    Outcome::Lost,
    Outcome::Escaped,
];

impl Outcome {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Adopted => "adopted",
            Self::Refused => "refused",
            Self::Handoff => "handoff",
            Self::Question => "question",
            Self::Silent => "silent",
            Self::Green => "green",
            Self::GreenUnverified => "green_unverified",
            Self::Red => "red",
            Self::Tampered => "tampered",
            Self::NotVerifiable => "not_verifiable",
            Self::PrintChanged => "print_changed",
            Self::Held => "held",
            Self::NotHeld => "not_held",
            Self::Done => "done",
            Self::Retry => "retry",
            Self::Pilot => "pilot",
            Self::Finished => "finished",
            Self::Lost => "lost",
            Self::Escaped => "escaped",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        OUTCOMES
            .into_iter()
            .find(|outcome| outcome.as_str() == word)
    }
}

/// The roles a line names: the app itself, or a role of the roster.
pub const LINE_ROLES: &[&str] = &[
    "app",
    "lead",
    "builder",
    "check_author",
    "objection",
    "verdict",
];

/// Why a row could not be read: the loop stops on it, and says so.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Illegible {
    pub what: String,
}

impl Illegible {
    #[must_use]
    pub fn new(what: impl Into<String>) -> Self {
        Self { what: what.into() }
    }

    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "The team's loop stopped: it cannot read {}. Nothing was skipped.",
            self.what
        )
    }
}
