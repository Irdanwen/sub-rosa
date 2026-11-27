//! A second, identical request to the judge's one model when the first has
//! not answered in time (lot C8.1, pass 13, addendum of ADR-0141).
//!
//! The judge changes nothing: it reads a question and answers it, so asking
//! it the same question twice is safe. When no reply has come by
//! [`HEDGE_AFTER`], a second request goes to the SAME model, the first one
//! left running; the first complete reply to arrive is kept and the other
//! is abandoned. The whole wait stays [`super::judge::JUDGE_TIMEOUT`].
//!
//! - Never another model: both requests are the judge's own.
//! - A reply that came before [`HEDGE_AFTER`], readable or not, or a
//!   failure that came before it, is the answer: no second request.
//! - Both requests are counted in the run's cost and the journal: a reply
//!   at its bill; a request abandoned while its twin answered at the kept
//!   reply's bill (the same request to the same model); a request
//!   abandoned with no reply kept at all at the estimate of its own
//!   request (its size, its `max_tokens`, the doubled prices: never below
//!   what it could cost); a request that failed at nothing, as before.
//! - Both fail: the failure of the first, unless it was still waiting, in
//!   which case the second's. The person decides, told why.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use super::judge::{Failure, Judged, Reply, JUDGE_TIMEOUT};

/// When the second request goes: the p95 of the judge's successful replies
/// in pass 12's measure of the whole corpus (`e2ee-deepseek-v4-1-flash-1017`,
/// 296 replies of `auto/corpus/recorded.jsonl`: p50 2.9 s, p95 10.8 s
/// interpolated, 11.1 s by rank, at most 24.2 s), rounded: one reply in
/// twenty is still waited for there, and the second request has 14 s left.
pub const HEDGE_AFTER: Duration = Duration::from_secs(11);

/// When the second request goes, and how long both are waited for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timings {
    pub after: Duration,
    pub budget: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            after: HEDGE_AFTER,
            budget: JUDGE_TIMEOUT,
        }
    }
}

/// Whether a second request was sent, and whether its reply was kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hedge {
    /// One request.
    None,
    /// A second request went; the first's reply was kept (or both failed).
    Sent,
    /// The second's reply was kept (the journal's « couverture »).
    Won,
}

impl Hedge {
    /// The journal's word: `None` for one request.
    #[must_use]
    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Sent => Some("sent"),
            Self::Won => Some("won"),
        }
    }
}

/// What the judge's requests for one question came to.
#[derive(Clone, Debug)]
pub struct Raced {
    pub result: Result<Reply, Failure>,
    /// How many requests went (1 or 2).
    pub calls: u8,
    pub hedge: Hedge,
    /// What every request cost, in dollars: the kept reply's bill, and each
    /// one abandoned without a reply at its estimate.
    pub cost_usd: f64,
    /// Part of the cost is an estimate.
    pub estimated: bool,
}

impl Raced {
    /// One request's outcome, no second one.
    #[must_use]
    pub fn single(result: Result<Reply, Failure>) -> Self {
        let (cost_usd, estimated) = result
            .as_ref()
            .map_or((0.0, false), |reply| (reply.cost_usd, reply.estimated));
        Self {
            result,
            calls: 1,
            hedge: Hedge::None,
            cost_usd,
            estimated,
        }
    }
}

pub type RacedFuture<'a> = Pin<Box<dyn Future<Output = Raced> + Send + 'a>>;

/// Races the judge's requests: `leg(0)` at once, `leg(1)` at
/// `timings.after` when the first has not come back, the first complete
/// reply kept, everything over by `timings.budget`. `unanswered_usd` is
/// what one request abandoned with no reply kept at all is counted at.
pub async fn race<'a, L>(leg: L, timings: Timings, unanswered_usd: f64) -> Raced
where
    L: Fn(u8) -> Judged<'a>,
{
    let deadline = tokio::time::Instant::now() + timings.budget;
    let mut first = leg(0);
    let after = timings.after.min(timings.budget);
    if let Ok(result) = tokio::time::timeout(after, &mut first).await {
        // Came back in time, readable or not, or failed: the answer.
        return Raced::single(result);
    }
    if after >= timings.budget {
        drop(first);
        return Raced {
            result: Err(Failure::Timeout),
            calls: 1,
            hedge: Hedge::None,
            cost_usd: unanswered_usd,
            estimated: true,
        };
    }
    let mut second = leg(1);
    let mut failed: [Option<Failure>; 2] = [None, None];
    let kept = loop {
        tokio::select! {
            biased;
            result = &mut first, if failed[0].is_none() => match result {
                Ok(reply) => break Some((0usize, reply)),
                Err(failure) => failed[0] = Some(failure),
            },
            result = &mut second, if failed[1].is_none() => match result {
                Ok(reply) => break Some((1usize, reply)),
                Err(failure) => failed[1] = Some(failure),
            },
            () = tokio::time::sleep_until(deadline) => break None,
        }
        if failed.iter().all(Option::is_some) {
            break None;
        }
    };
    drop((first, second));
    // Each request with neither a reply nor a failure was abandoned.
    let abandoned = |leg: usize, kept: Option<usize>| kept != Some(leg) && failed[leg].is_none();
    let kept_leg = kept.as_ref().map(|(leg, _)| *leg);
    let unanswered = (0..2).filter(|&leg| abandoned(leg, kept_leg)).count();
    // An abandoned twin of the kept reply asked the same thing of the same
    // model: it is counted at that reply's bill.
    let each = kept
        .as_ref()
        .map_or(unanswered_usd, |(_, reply)| reply.cost_usd);
    let mut cost_usd = unanswered as f64 * each;
    let mut estimated = unanswered > 0;
    let (result, hedge) = match kept {
        Some((leg, reply)) => {
            cost_usd += reply.cost_usd;
            estimated |= reply.estimated;
            let hedge = if leg == 1 { Hedge::Won } else { Hedge::Sent };
            (Ok(reply), hedge)
        }
        None => {
            let [first, second] = failed;
            let failure = match (first, second) {
                (Some(Failure::Timeout) | None, Some(other)) => other,
                (Some(first), _) => first,
                (None, None) => Failure::Timeout,
            };
            (Err(failure), Hedge::Sent)
        }
    };
    Raced {
        result,
        calls: 2,
        hedge,
        cost_usd,
        estimated,
    }
}
