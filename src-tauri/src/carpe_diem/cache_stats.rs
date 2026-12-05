//! What the operator's prompt cache did for this run of the app.
//!
//! Carpe Diem reports, on every chat completion, how much of the prompt it
//! served from its cache and what that saved. Nothing in the app used to read
//! it: the desktop's usage panel is fed by the agent runtime's own accounting,
//! which knows nothing about the operator, and the mobile chat read no usage at
//! all. This ledger is the second source that fills that gap.
//!
//! It is deliberately an in-memory aggregate for the current run, not a table:
//! the question it answers is "is the cache working right now", which does not
//! need history, a schema, or a retention policy. It is fed from the one place
//! every completion passes through on both shells — the June API proxy — so the
//! desktop agent, the mobile chat, memory extraction, session titles and the
//! Studio briefs all count without any of them knowing about it.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// Running totals since the app started. All counters saturate: a ledger is
/// never worth crashing or wrapping over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    /// Completions observed. The denominator for "how much of this run is
    /// measured at all".
    pub turns: u64,
    /// Completions where the operator reported a cache read.
    pub turns_with_cache_hit: u64,
    /// Prompt tokens seen, cached ones included.
    pub prompt_tokens: u64,
    /// Prompt tokens the operator served from its cache.
    pub cached_tokens: u64,
    /// Prompt tokens written into the cache.
    pub cache_creation_tokens: u64,
    /// Completion tokens seen.
    pub completion_tokens: u64,
    /// What the operator says the cache saved, in micro-USDC.
    pub cache_saved_usdc_micro: u64,
    /// What the operator says these turns cost, in micro-USDC.
    pub cost_usdc_micro: u64,
    /// Completions that came with the operator's price, a price of zero
    /// included: a free model is priced, a model without a price is not. The
    /// code CLI's budget tells the two apart with it (ADR-0123). Not sent to
    /// the webview.
    #[serde(skip)]
    pub priced_turns: u64,
    /// Streamed completions that ended without their usage frame: abandoned
    /// halfway (an interrupt, a lost connection) or cut short. The operator
    /// may still bill them and nothing here knows how much, so a budget that
    /// sees one says its total is incomplete. Not sent to the webview.
    #[serde(skip)]
    pub unmetered_streams: u64,
    /// Of those, the ones read to their end that carried no usage at all:
    /// not cut, the upstream sent none (the `/router` rail streams none).
    /// The code CLI stops its run on one (lot C1.6); a cut stream is only
    /// an incomplete cost. Not sent to the webview.
    #[serde(skip)]
    pub usage_missing_streams: u64,
    /// Streamed completions under way right now. Not sent to the webview.
    #[serde(skip)]
    pub open_streams: u64,
    /// Completions whose cost was estimated, not read on the operator's bill
    /// (lot C1.6, after C8.1's pass 8: the Auto judge's when its reply
    /// carried no billed cost). Not sent to the webview.
    #[serde(skip)]
    pub estimated_turns: u64,
}

impl CacheStats {
    /// Share of prompt tokens served from the cache, 0.0 to 1.0. `None` when no
    /// prompt tokens have been observed yet — a rate with no denominator is not
    /// "zero percent", it is "unknown", and the UI must be able to tell the
    /// difference.
    #[must_use]
    pub fn hit_ratio(self) -> Option<f64> {
        if self.prompt_tokens == 0 {
            return None;
        }
        #[allow(
            clippy::cast_precision_loss,
            reason = "a ratio of token counts does not need u64 precision"
        )]
        Some(self.cached_tokens as f64 / self.prompt_tokens as f64)
    }

    fn add(&mut self, turn: TurnUsage) {
        self.turns = self.turns.saturating_add(1);
        if turn.cached_tokens > 0 {
            self.turns_with_cache_hit = self.turns_with_cache_hit.saturating_add(1);
        }
        self.prompt_tokens = self.prompt_tokens.saturating_add(turn.prompt_tokens);
        // Clamp to the prompt total for the same reason the backend does: an
        // upstream that reports more cached tokens than prompt tokens would
        // otherwise show a hit rate above 100 %.
        self.cached_tokens = self
            .cached_tokens
            .saturating_add(turn.cached_tokens.min(turn.prompt_tokens));
        self.cache_creation_tokens = self
            .cache_creation_tokens
            .saturating_add(turn.cache_creation_tokens);
        self.completion_tokens = self
            .completion_tokens
            .saturating_add(turn.completion_tokens);
        self.cache_saved_usdc_micro = self
            .cache_saved_usdc_micro
            .saturating_add(turn.cache_saved_usdc_micro);
        self.cost_usdc_micro = self.cost_usdc_micro.saturating_add(turn.cost_usdc_micro);
        if turn.cost_reported {
            self.priced_turns = self.priced_turns.saturating_add(1);
        }
        if turn.estimated {
            self.estimated_turns = self.estimated_turns.saturating_add(1);
        }
    }
}

/// One completion's metering, as read from the sidecar's response headers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_saved_usdc_micro: u64,
    pub cost_usdc_micro: u64,
    /// The operator's price came with the completion (zero included). False
    /// when no price field was there at all.
    pub cost_reported: bool,
    /// The cost is an estimate, not the operator's bill (C1.6, pass 8).
    pub estimated: bool,
}

impl TurnUsage {
    /// True when the sidecar reported anything at all. A response that carries
    /// no metering headers (an error, or a build without them) must not be
    /// counted as a turn with zero tokens, which would drag the hit rate down
    /// with turns that were never measured.
    #[must_use]
    pub fn is_measured(self) -> bool {
        self.prompt_tokens > 0 || self.completion_tokens > 0
    }
}

static LEDGER: Mutex<CacheStats> = Mutex::new(CacheStats {
    turns: 0,
    turns_with_cache_hit: 0,
    prompt_tokens: 0,
    cached_tokens: 0,
    cache_creation_tokens: 0,
    completion_tokens: 0,
    cache_saved_usdc_micro: 0,
    cost_usdc_micro: 0,
    priced_turns: 0,
    unmetered_streams: 0,
    usage_missing_streams: 0,
    open_streams: 0,
    estimated_turns: 0,
});

/// One run's own ledger (lot C7.6, pass 3, D3). The process's ledger counts
/// every completion of the app, so a run made inside the app could not tell
/// its own cost from what a chat or a summary spent meanwhile and said it
/// did not know it. A run in the app gives its completions' proxy this
/// ledger: whatever passes through that proxy is counted here as well as in
/// the process's, and nothing else is.
pub type RunLedger = std::sync::Arc<Mutex<CacheStats>>;

tokio::task_local! {
    /// The run whose proxy is forwarding this completion, when it is one.
    static RUN: RunLedger;
}

/// A run's empty ledger.
#[must_use]
pub fn new_run_ledger() -> RunLedger {
    std::sync::Arc::new(Mutex::new(CacheStats::default()))
}

/// Runs `work` with `ledger` as the run's: every completion it forwards is
/// counted in the process's ledger and in `ledger`.
pub async fn scoped<F: std::future::Future>(ledger: RunLedger, work: F) -> F::Output {
    RUN.scope(ledger, work).await
}

/// The run ledger of the task this is called from, if it has one.
#[must_use]
pub fn current_run() -> Option<RunLedger> {
    RUN.try_with(Clone::clone).ok()
}

/// The totals of one run's ledger.
#[must_use]
pub fn run_snapshot(ledger: &RunLedger) -> CacheStats {
    ledger.lock().map(|stats| *stats).unwrap_or_default()
}

/// Applies `change` to the process's ledger and to `run`'s.
fn count(run: Option<&RunLedger>, change: impl Fn(&mut CacheStats)) {
    count_on(&LEDGER, run, change);
}

/// [`count`], on the ledger `process` stands for: the process's own in the
/// app, a ledger of its own in a test, so that what the process's counts is
/// read exactly and not against what the other tests add meanwhile (lot
/// C7.6, pass 4, B5).
fn count_on(
    process: &Mutex<CacheStats>,
    run: Option<&RunLedger>,
    change: impl Fn(&mut CacheStats),
) {
    if let Ok(mut stats) = process.lock() {
        change(&mut stats);
    }
    if let Some(Ok(mut stats)) = run.map(|run| run.lock()) {
        change(&mut stats);
    }
}

/// Records one completion. Never fails and never blocks the turn: a poisoned
/// lock costs a data point, not a reply.
pub fn record(turn: TurnUsage) {
    record_in(current_run().as_ref(), turn);
}

/// [`record`], for the run `run` (the one a tap captured when its stream
/// opened, whatever task reads its end).
pub(crate) fn record_in(run: Option<&RunLedger>, turn: TurnUsage) {
    if !turn.is_measured() {
        return;
    }
    count(run, |stats| stats.add(turn));
    if let Ok(mut each) = EACH.lock() {
        if let Some(each) = each.as_mut() {
            if each.len() < MAX_EACH {
                each.push(turn);
            }
        }
    }
}

/// Each completion, kept when a run asks (an external engine's run, lot
/// C4.4: its log names every completion, to be paired one by one with the
/// operator's usage ledger).
static EACH: Mutex<Option<Vec<TurnUsage>>> = Mutex::new(None);
const MAX_EACH: usize = 10_000;

/// Starts keeping each completion from now on (what was kept is dropped).
pub fn keep_each() {
    if let Ok(mut each) = EACH.lock() {
        *each = Some(Vec::new());
    }
}

/// The completions kept since [`keep_each`].
#[must_use]
pub fn kept() -> Vec<TurnUsage> {
    EACH.lock()
        .ok()
        .and_then(|each| each.clone())
        .unwrap_or_default()
}

/// A streamed completion started; its usage comes with its last frame.
pub(crate) fn stream_opened_in(run: Option<&RunLedger>) {
    count(run, |stats| {
        stats.open_streams = stats.open_streams.saturating_add(1);
    });
}

/// A streamed completion ended: `metered` when its usage frame was seen,
/// `complete` when its body was read to the end (so a missing usage is the
/// upstream's, not a cut).
pub(crate) fn stream_ended_in(run: Option<&RunLedger>, metered: bool, complete: bool) {
    count(run, |stats| {
        if !metered && complete {
            stats.usage_missing_streams = stats.usage_missing_streams.saturating_add(1);
        }
        stats.open_streams = stats.open_streams.saturating_sub(1);
        if !metered {
            stats.unmetered_streams = stats.unmetered_streams.saturating_add(1);
        }
    });
}

/// The totals so far. Returns the default (all zeros, `hit_ratio` `None`) if
/// the lock is poisoned, which reads to the UI as "nothing measured yet".
#[must_use]
pub fn snapshot() -> CacheStats {
    LEDGER.lock().map(|stats| *stats).unwrap_or_default()
}

/// Reads the prompt-cache totals for this run of the app.
///
/// A shared command: it must appear in BOTH `generate_handler!` lists in
/// `lib.rs`, because both shells feed the same ledger.
#[tauri::command]
#[must_use]
pub fn carpe_diem_cache_stats() -> CacheStatsDto {
    let stats = snapshot();
    CacheStatsDto {
        stats,
        hit_ratio: stats.hit_ratio(),
    }
}

/// The totals plus the derived rate, so the two shells do not each reimplement
/// the "no denominator means unknown, not zero" rule.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStatsDto {
    #[serde(flatten)]
    pub stats: CacheStats,
    /// 0.0 to 1.0, or `null` when nothing has been measured yet.
    pub hit_ratio: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::{CacheStats, TurnUsage};

    /// Lot C4.4: a run that asks keeps each measured completion, in order,
    /// for its pairing with the operator's ledger; an unmeasured one is not
    /// a completion.
    #[test]
    fn each_completion_is_kept_once_asked() {
        super::keep_each();
        let turn = TurnUsage {
            prompt_tokens: 4_242_421,
            completion_tokens: 17,
            cost_usdc_micro: 99,
            cost_reported: true,
            ..TurnUsage::default()
        };
        super::record(turn);
        super::record(TurnUsage::default());
        let kept = super::kept();
        assert!(kept.contains(&turn));
        assert!(!kept.contains(&TurnUsage::default()));
    }

    /// `generate_handler!` cannot cfg individual entries, so `lib.rs` carries
    /// two full command lists — one for desktop, one for mobile. A shared
    /// command added to only one of them compiles fine and then fails at
    /// runtime on the other platform, which is exactly the kind of bug nobody
    /// finds until a user hits it. Both shells feed this ledger, so both must
    /// be able to read it.
    #[test]
    fn the_cache_command_is_registered_on_both_shells() {
        let lib_rs = include_str!("../lib.rs");

        let registrations = lib_rs
            .matches("carpe_diem::cache_stats::carpe_diem_cache_stats")
            .count();

        assert_eq!(
            registrations, 2,
            "carpe_diem_cache_stats must appear in BOTH generate_handler! lists in lib.rs"
        );
    }

    fn turn(prompt: u64, cached: u64) -> TurnUsage {
        TurnUsage {
            prompt_tokens: prompt,
            completion_tokens: 10,
            cached_tokens: cached,
            ..TurnUsage::default()
        }
    }

    #[test]
    fn an_empty_ledger_has_no_hit_rate_rather_than_a_zero_one() {
        assert_eq!(CacheStats::default().hit_ratio(), None);
    }

    #[test]
    fn accumulates_hits_and_misses_into_one_rate() {
        let mut stats = CacheStats::default();
        stats.add(turn(1_000, 0));
        stats.add(turn(1_000, 900));

        assert_eq!(stats.turns, 2);
        assert_eq!(stats.turns_with_cache_hit, 1);
        assert_eq!(stats.prompt_tokens, 2_000);
        assert_eq!(stats.cached_tokens, 900);
        assert_eq!(stats.hit_ratio(), Some(0.45));
    }

    /// A response with no metering headers is an unmeasured turn, not a cold
    /// one: counting it would invent a miss the operator never reported.
    #[test]
    fn an_unmeasured_turn_is_not_counted() {
        assert!(!TurnUsage::default().is_measured());
        assert!(turn(1, 0).is_measured());
    }

    /// The webview reads these keys by name. `#[serde(flatten)]` plus two
    /// `rename_all` attributes is exactly the kind of thing that silently
    /// renames a field, and the failure would be a card that renders zeros
    /// forever rather than an error anyone would notice.
    #[test]
    fn the_dto_serializes_the_keys_the_webview_reads() {
        let dto = super::CacheStatsDto {
            stats: CacheStats {
                turns: 2,
                turns_with_cache_hit: 1,
                prompt_tokens: 2_000,
                cached_tokens: 900,
                cache_creation_tokens: 40,
                completion_tokens: 120,
                cache_saved_usdc_micro: 41_000,
                cost_usdc_micro: 9_100,
                ..CacheStats::default()
            },
            hit_ratio: Some(0.45),
        };

        let json = serde_json::to_value(dto).expect("serializes");

        assert_eq!(json["turns"], 2);
        assert_eq!(json["turnsWithCacheHit"], 1);
        assert_eq!(json["promptTokens"], 2_000);
        assert_eq!(json["cachedTokens"], 900);
        assert_eq!(json["cacheCreationTokens"], 40);
        assert_eq!(json["completionTokens"], 120);
        assert_eq!(json["cacheSavedUsdcMicro"], 41_000);
        assert_eq!(json["costUsdcMicro"], 9_100);
        assert_eq!(json["hitRatio"], 0.45);
        // The budget's counters stay in the process.
        assert!(json.get("pricedTurns").is_none());
        assert!(json.get("openStreams").is_none());
    }

    /// A free model is priced (its price is zero); a completion without a
    /// price field is not, and the two counts differ.
    #[test]
    fn a_price_of_zero_counts_as_priced() {
        let mut stats = CacheStats::default();
        stats.add(TurnUsage {
            cost_reported: true,
            ..turn(10, 0)
        });
        stats.add(turn(10, 0));
        assert_eq!(stats.turns, 2);
        assert_eq!(stats.priced_turns, 1);
        assert_eq!(stats.cost_usdc_micro, 0);
    }

    /// An empty ledger must send `null`, not `0.0` — the webview keys off the
    /// difference to keep the card hidden on a fresh launch.
    #[test]
    fn an_unmeasured_ledger_serializes_an_absent_rate() {
        let stats = CacheStats::default();
        let dto = super::CacheStatsDto {
            stats,
            hit_ratio: stats.hit_ratio(),
        };

        let json = serde_json::to_value(dto).expect("serializes");

        assert!(json["hitRatio"].is_null());
    }

    #[test]
    fn a_nonsensical_split_cannot_push_the_rate_over_one() {
        let mut stats = CacheStats::default();
        stats.add(turn(100, 9_999));

        assert_eq!(stats.cached_tokens, 100);
        assert_eq!(stats.hit_ratio(), Some(1.0));
    }

    #[test]
    fn totals_saturate_instead_of_wrapping() {
        let mut stats = CacheStats::default();
        stats.add(TurnUsage {
            prompt_tokens: u64::MAX,
            cached_tokens: u64::MAX,
            ..TurnUsage::default()
        });
        stats.add(TurnUsage {
            prompt_tokens: u64::MAX,
            cached_tokens: u64::MAX,
            ..TurnUsage::default()
        });

        assert_eq!(stats.prompt_tokens, u64::MAX);
        assert_eq!(stats.cached_tokens, u64::MAX);
    }
    /// A run's ledger counts what is recorded in its scope and nothing else;
    /// the process's counts both (lot C7.6, pass 3, D3).
    #[tokio::test]
    async fn a_runs_ledger_counts_only_what_was_recorded_in_its_scope() {
        let run = super::new_run_ledger();
        let before = super::snapshot();
        super::record(turn(10, 0));
        super::scoped(run.clone(), async {
            super::record(turn(20, 0));
            // A task the scope spawns is not in it.
            tokio::spawn(async { super::record(turn(30, 0)) })
                .await
                .unwrap();
        })
        .await;
        let own = super::run_snapshot(&run);
        assert_eq!((own.turns, own.prompt_tokens), (1, 20));
        let all = super::snapshot();
        assert!(all.turns >= before.turns + 3);
        assert!(all.prompt_tokens >= before.prompt_tokens + 60);
        assert!(super::current_run().is_none(), "the scope ended");
    }

    /// What a completion counts, exactly: in the process's ledger and in its
    /// run's, once each; and, with no run, in the process's alone. Read on a
    /// ledger of the test's own, so no other test adds to it meanwhile.
    #[test]
    fn a_completion_is_counted_once_in_the_process_and_once_in_its_run() {
        use std::sync::Mutex;
        let process = Mutex::new(super::CacheStats::default());
        let run = super::new_run_ledger();
        let add = |stats: &mut super::CacheStats| stats.add(turn(20, 5));
        super::count_on(&process, Some(&run), add);
        super::count_on(&process, Some(&run), add);
        super::count_on(&process, None, add);
        let all = *process.lock().unwrap();
        assert_eq!((all.turns, all.prompt_tokens), (3, 60));
        let own = super::run_snapshot(&run);
        assert_eq!((own.turns, own.prompt_tokens), (2, 40));
    }
}
