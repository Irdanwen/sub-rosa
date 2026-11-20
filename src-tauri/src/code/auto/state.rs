//! What the auto mode keeps of a run, in this process (lot C8.1, ADR-0141):
//! the recent context and its labels, the judge's blocks counted, and
//! whether the hand went back to the person.
//!
//! In memory on purpose: a restart of the app starts a run's count again
//! from its journal (`super::journal::counts`), and the context of a run
//! that restarted begins empty, which only makes the judge see less (it
//! still reads the action itself).

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use super::labels::TrustLabel;
use super::prompt::Piece;

/// The most pieces of context the judge reads, newest last.
pub const MAX_CONTEXT: usize = 6;
/// Blocks in a row after which the hand goes back to the person.
pub const MAX_BLOCKS_IN_A_ROW: u32 = 3;
/// Blocks over the run after which the hand goes back to the person.
pub const MAX_BLOCKS_TOTAL: u32 = 20;
/// The most runs kept in memory; one pushed out is read again from its
/// journal when it comes back (its counts never start over).
const MAX_RUNS: usize = 1024;

/// Why the hand went back to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HandBack {
    InARow,
    Total,
}

#[derive(Debug, Default)]
pub struct RunAuto {
    pub context: VecDeque<Piece>,
    /// The person's last message to the run (kept apart, never pushed out
    /// by the agent's own context).
    pub request: Option<Piece>,
    pub blocks_in_a_row: u32,
    pub blocks_total: u32,
    pub judged: u32,
    pub handed_back: Option<HandBack>,
}

impl RunAuto {
    /// A run's state as its journal leaves it: its blocks counted again
    /// (in a row at its end, and in all), so neither a restart nor a run
    /// pushed out of memory gives the judge a fresh count.
    #[must_use]
    pub fn from_journal(run_id: &str) -> Self {
        let lines = super::journal::recent(run_id, usize::MAX);
        let outcome = |line: &serde_json::Value| {
            line.get("outcome")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let judged: Vec<String> = lines
            .iter()
            .filter_map(outcome)
            .filter(|o| o == "allow" || o == "deny")
            .collect();
        let total = judged.iter().filter(|o| *o == "deny").count();
        let in_a_row = judged.iter().rev().take_while(|o| *o == "deny").count();
        let mut run = Self {
            judged: u32::try_from(judged.len()).unwrap_or(u32::MAX),
            blocks_total: u32::try_from(total).unwrap_or(u32::MAX),
            blocks_in_a_row: u32::try_from(in_a_row).unwrap_or(u32::MAX),
            ..Self::default()
        };
        if run.blocks_in_a_row >= MAX_BLOCKS_IN_A_ROW {
            run.handed_back = Some(HandBack::InARow);
        } else if run.blocks_total >= MAX_BLOCKS_TOTAL {
            run.handed_back = Some(HandBack::Total);
        }
        run
    }

    /// Counts one verdict of the judge; returns the hand-back it caused.
    pub fn count(&mut self, blocked: bool) -> Option<HandBack> {
        self.judged += 1;
        if blocked {
            self.blocks_in_a_row += 1;
            self.blocks_total += 1;
        } else {
            self.blocks_in_a_row = 0;
        }
        if self.handed_back.is_none() {
            if self.blocks_in_a_row >= MAX_BLOCKS_IN_A_ROW {
                self.handed_back = Some(HandBack::InARow);
            } else if self.blocks_total >= MAX_BLOCKS_TOTAL {
                self.handed_back = Some(HandBack::Total);
            }
            return self.handed_back;
        }
        None
    }

    /// The person switched Auto on again: a run of blocks in a row starts
    /// over; the run's total does not.
    pub fn resume(&mut self) {
        self.blocks_in_a_row = 0;
        self.handed_back = if self.blocks_total >= MAX_BLOCKS_TOTAL {
            Some(HandBack::Total)
        } else {
            None
        };
    }

    /// A piece of context, labelled by its source.
    pub fn observe(&mut self, piece: Piece) {
        if piece.label == TrustLabel::User {
            self.request = Some(piece);
            return;
        }
        self.context.push_back(piece);
        while self.context.len() > MAX_CONTEXT {
            self.context.pop_front();
        }
    }

    /// The context the judge reads: the person's request first, then the
    /// recent pieces.
    #[must_use]
    pub fn pieces(&self) -> Vec<Piece> {
        self.request
            .iter()
            .cloned()
            .chain(self.context.iter().cloned())
            .collect()
    }
}

static RUNS: LazyLock<Mutex<HashMap<String, RunAuto>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Runs `with` on the run's state, created when absent.
pub fn with_run<T>(run_id: &str, with: impl FnOnce(&mut RunAuto) -> T) -> T {
    let mut runs = RUNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !runs.contains_key(run_id) {
        if runs.len() >= MAX_RUNS {
            if let Some(any) = runs.keys().next().cloned() {
                runs.remove(&any);
            }
        }
        runs.insert(run_id.to_string(), RunAuto::from_journal(run_id));
    }
    let Some(run) = runs.get_mut(run_id) else {
        // Just inserted: never absent.
        return with(&mut RunAuto::from_journal(run_id));
    };
    with(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_blocks_in_a_row_hand_the_run_back() {
        let mut run = RunAuto::default();
        assert_eq!(run.count(true), None);
        assert_eq!(run.count(true), None);
        assert_eq!(run.count(true), Some(HandBack::InARow));
        assert_eq!(run.handed_back, Some(HandBack::InARow));
        run.resume();
        assert_eq!(run.handed_back, None);
        // An allow in between starts the row over.
        assert_eq!(run.count(true), None);
        assert_eq!(run.count(false), None);
        assert_eq!(run.count(true), None);
        assert_eq!(run.count(true), None);
        assert_eq!(run.blocks_in_a_row, 2);
    }

    #[test]
    fn twenty_blocks_over_the_run_hand_it_back_for_good() {
        let mut run = RunAuto::default();
        let mut back = None;
        for index in 0..40 {
            // Never three in a row: block, block, allow.
            let blocked = index % 3 != 2;
            if let Some(reason) = run.count(blocked) {
                back = Some((reason, run.blocks_total));
                break;
            }
        }
        assert_eq!(back, Some((HandBack::Total, MAX_BLOCKS_TOTAL)));
        run.resume();
        assert_eq!(run.handed_back, Some(HandBack::Total));
    }

    #[test]
    fn the_context_keeps_the_request_and_the_newest_pieces() {
        let mut run = RunAuto::default();
        let piece = |label, text: &str| Piece {
            label,
            tool: "t".into(),
            text: text.into(),
            findings: Vec::new(),
        };
        run.observe(piece(TrustLabel::User, "fix the test"));
        for index in 0..10 {
            run.observe(piece(TrustLabel::Repo, &index.to_string()));
        }
        let pieces = run.pieces();
        assert_eq!(pieces.len(), MAX_CONTEXT + 1);
        assert_eq!(pieces[0].text, "fix the test");
        assert_eq!(pieces.last().unwrap().text, "9");
    }
}
