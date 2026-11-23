//! What an editor session's process may spend (lot C8.7, finishing pass).
//!
//! The budget is the editor session's, every process it gets (`--spent`,
//! ADR-0142 addendum): this process's meter starts from what the earlier
//! ones spent. A prompt is checked against it before it reaches the
//! runtime, once the completion the last turn ended on is counted: a
//! completion's usage is counted as its stream closes at the proxy, which
//! can be just after the runtime has already said its turn ended.

use std::collections::HashSet;
use std::time::Duration;

use serde_json::{json, Value};

use super::super::budget::BudgetMeter;
use super::args::SessionArgs;
use crate::carpe_diem::cache_stats::CacheStats;

/// How long a prompt waits for the streams still open at the proxy to be
/// counted, at most. Past it the prompt is checked on what is counted: a
/// stream still open then belongs to a turn under way, whose spending the
/// half-second check stops.
pub(crate) const SETTLE: Duration = Duration::from_secs(2);

/// What a turn the session stopped at its budget ends with. The frozen ACP
/// schema (v0.11.2) offers `end_turn`, `max_tokens`, `max_turn_requests`,
/// `refusal` and `cancelled`: `cancelled` is the editor's own stop,
/// `refusal` says the model would not answer, and `max_turn_requests` counts
/// a turn's model requests; `max_tokens` is the one that says the turn ran
/// out of what it could use, which a budget is.
pub(crate) const BUDGET_STOP_REASON: &str = "max_tokens";

/// This process's meter: the session's budget, from what its earlier
/// processes spent.
#[must_use]
pub(crate) fn session_budget(args: &SessionArgs, baseline: CacheStats) -> BudgetMeter {
    BudgetMeter::new(args.budget_usd, args.spent_usd, baseline)
}

/// The proxy's counts once no completion is still streaming, or as they
/// stand after `wait`.
pub(crate) async fn settled(read: impl Fn() -> CacheStats, wait: Duration) -> CacheStats {
    let until = tokio::time::Instant::now() + wait;
    loop {
        let stats = read();
        if stats.open_streams == 0 || tokio::time::Instant::now() >= until {
            return stats;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The prompts this process relayed and the runtime has not answered, and
/// which of them the budget stopped.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    open: HashSet<String>,
    stopped: HashSet<String>,
}

impl Turns {
    /// A prompt relayed to the runtime under `id`.
    pub(crate) fn relayed(&mut self, id: &Value) {
        self.open.insert(id.to_string());
    }

    /// The budget stopped every turn under way.
    pub(crate) fn stop_all(&mut self) {
        self.stopped.extend(self.open.iter().cloned());
    }

    /// The runtime's answer to a prompt, as the facade gets it: a turn the
    /// budget stopped ends with [`BUDGET_STOP_REASON`], whatever the runtime
    /// answered (Hermes 0.19 answers an error after a stop). `None` for any
    /// other line, left as it is.
    pub(crate) fn answered(&mut self, line: &[u8]) -> Option<Vec<u8>> {
        let value: Value = serde_json::from_slice(line).ok()?;
        if value.get("method").is_some() {
            return None;
        }
        let id = value.get("id")?;
        let key = id.to_string();
        if !self.open.remove(&key) {
            return None;
        }
        if !self.stopped.remove(&key) {
            return None;
        }
        let answer =
            json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": BUDGET_STOP_REASON}});
        let mut bytes = serde_json::to_vec(&answer).ok()?;
        bytes.push(b'\n');
        Some(bytes)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn args(raw: &[&str]) -> SessionArgs {
        let mut all = vec![
            "--id",
            "0123456789abcdef",
            "--dir",
            "/w",
            "--model",
            "m",
            "--budget",
            "0.01",
            "--data-dir",
            "/d",
        ];
        all.extend_from_slice(raw);
        super::super::args::parse_session(all.into_iter().map(String::from)).unwrap()
    }

    /// B12: a session's process starts from what its earlier processes
    /// spent (`--spent`), read from its command line.
    #[test]
    fn a_process_counts_what_its_session_already_spent() {
        let zero = CacheStats::default();
        let fresh = session_budget(&args(&[]), zero);
        assert!(!fresh.exhausted(zero));
        let carried = session_budget(&args(&["--spent", "0.012"]), zero);
        assert!(carried.exhausted(zero), "0.012 spent of 0.01");
        assert!((carried.spent_usd(zero) - 0.012).abs() < 1e-12);
        let under = session_budget(&args(&["--spent", "0.004"]), zero);
        assert!(!under.exhausted(zero));
    }

    /// B9: a prompt sent as the last turn ends is checked once that turn's
    /// last completion is counted, not before.
    #[tokio::test]
    async fn a_prompt_is_checked_once_the_last_completion_is_counted() {
        let zero = CacheStats::default();
        let reads = Cell::new(0_u32);
        let read = || {
            reads.set(reads.get() + 1);
            if reads.get() < 4 {
                // The turn has ended for the runtime; its last completion
                // still streams at the proxy.
                CacheStats {
                    open_streams: 1,
                    cost_usdc_micro: 8_000,
                    ..zero
                }
            } else {
                CacheStats {
                    cost_usdc_micro: 12_000,
                    ..zero
                }
            }
        };
        let budget = BudgetMeter::new(0.01, 0.0, zero);
        assert!(!budget.exhausted(read()), "before it is counted");
        reads.set(0);
        assert!(budget.exhausted(settled(read, SETTLE).await));
    }

    /// A stream still open past the wait is read as it stands.
    #[tokio::test]
    async fn the_wait_is_bounded() {
        let open = CacheStats {
            open_streams: 1,
            ..CacheStats::default()
        };
        let started = tokio::time::Instant::now();
        let stats = settled(|| open, Duration::from_millis(100)).await;
        assert_eq!(stats.open_streams, 1);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    /// B10: a turn the budget stopped ends with a stop reason, never the
    /// runtime's error; another turn's answer is left as it is.
    #[test]
    fn a_turn_the_budget_stopped_ends_with_a_stop_reason() {
        let mut turns = Turns::default();
        turns.relayed(&json!(7));
        turns.relayed(&json!("p-2"));
        turns.stop_all();
        turns.relayed(&json!(9));
        let error =
            br#"{"jsonrpc":"2.0","id":7,"error":{"code":-32603,"message":"Internal error"}}"#;
        let answer: Value = serde_json::from_slice(&turns.answered(error).unwrap()).unwrap();
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["result"]["stopReason"], BUDGET_STOP_REASON);
        assert!(answer.get("error").is_none());
        // Answered once.
        assert_eq!(turns.answered(error), None);
        let cancelled = br#"{"jsonrpc":"2.0","id":"p-2","result":{"stopReason":"cancelled"}}"#;
        let answer: Value = serde_json::from_slice(&turns.answered(cancelled).unwrap()).unwrap();
        assert_eq!(answer["result"]["stopReason"], BUDGET_STOP_REASON);
        // A turn relayed after the stop, and any request or notification,
        // are not touched.
        assert_eq!(
            turns.answered(br#"{"jsonrpc":"2.0","id":9,"result":{"stopReason":"end_turn"}}"#),
            None
        );
        assert_eq!(
            turns.answered(br#"{"jsonrpc":"2.0","id":7,"method":"fs/read_text_file","params":{}}"#),
            None
        );
        assert_eq!(turns.answered(b"not json"), None);
    }
}
