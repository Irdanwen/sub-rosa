//! The run's guards (lot C1.6, ADR-0124 addendum 2026-10-31): what stops a
//! code run from burning credits on a repetition or past its budget, and
//! what tells the person where a tool's whole output went.
//!
//! The runtime already has loop guardrails of its own (Hermes'
//! `agent/tool_guardrails.py`): over a whole turn, not in a row, it counts
//! identical calls that FAIL and read-only calls that return the same
//! result again, and warns. Its hard stops stay off, as the runtime ships
//! them ([`CONFIG_BLOCK`]): counted over a turn, they would stop "run the
//! tests, fix, run the tests" at the third run of the failing tests. What
//! it does not catch is a run of identical calls IN A ROW, which is what
//! this module adds, with the run budget and the full outputs:
//!
//! - **Loop.** The `subrosa_code` plugin asks [`RunGuard::check`] before
//!   every call of a session a run follows. Three calls in a row with the
//!   same tool and the same arguments (normalized: key order and spacing
//!   do not count) in one turn: the third is not run, the agent is told
//!   why, and a `loop.detected` event goes to the run (a card in the app, a
//!   line from the CLI). In a row, as opencode's `doom_loop` counts them:
//!   "run the tests, fix, run the tests" repeats a command that a change
//!   in between made worth running again. If the agent goes on regardless,
//!   the fifth identical call in a row asks the driver to stop the turn.
//! - **Budget.** Once the run reached its budget, no tool runs any more:
//!   every call is refused with an instruction to conclude now with what is
//!   left to do, so the turn ends with an answer rather than being cut in
//!   the middle of a call. The driver stops the turn if the agent does not.
//!   The CLI meters what the operator billed (on the `/v1` rail, which
//!   reports it). The app prices the tokens each completion reported with
//!   the operator's price table (`usage` route), since one app process
//!   serves every chat and its ledger cannot be split by run; on the
//!   default `/router` rail a completion reports no usage, and its tokens
//!   are estimated from the characters sent and received, said as such.
//! - **Full output.** When the runtime kept a too long tool result in a file
//!   (`tool_result_storage`), the plugin says which call and where; the run
//!   gets a `tool.output_saved` event and the app can show the file
//!   ([`output`]).
//!
//! A guard is registered per run under the session it follows, like the
//! timeline, but apart from it: a plan run has no timeline and still has
//! guards. The plugin fails open: without the service, a call runs, and the
//! runtime's own guardrails remain.

#[cfg(test)]
mod tests;

pub(crate) mod act;
pub mod commands;
pub mod output;
pub mod output_keep;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::json;

use crate::code::event::CodeEvent;

/// The runtime's own loop guardrails, rendered into the `config.yaml` of
/// every runtime the app or the CLI starts, at the values the pinned
/// runtime ships (`hermes_cli/config.py`): warnings on, hard stops off.
/// Written out so a runtime update that changes its defaults does not
/// change ours unseen. Its counts run over a whole turn and are reset only
/// by a success of the same call, so a hard stop would end "run the tests,
/// fix, run the tests" at the third run of the still failing tests, and
/// stop an ordinary chat that reads the same page twice: the repetition
/// that matters, identical calls in a row, is this module's own rule.
pub const CONFIG_BLOCK: &str = "tool_loop_guardrails:\n  warnings_enabled: true\n  hard_stop_enabled: false\n  warn_after:\n    exact_failure: 2\n    same_tool_failure: 3\n    idempotent_no_progress: 2\n  hard_stop_after:\n    exact_failure: 5\n    same_tool_failure: 8\n    idempotent_no_progress: 5\n";

/// The identical calls in a row at which the last one is refused.
pub const LOOP_AT: u32 = 3;
/// The identical calls in a row at which the turn is stopped: the agent was
/// refused twice and went on.
pub const STOP_AT: u32 = 5;
/// After the budget is reached, the completions whose calls were refused at
/// which the turn is stopped: the agent was told to conclude and went on
/// calling tools. Counted by completion, not by call: a completion that
/// asks for three reads at once is one refusal, not three.
pub const WRAP_UP_REFUSALS: u32 = 3;
/// The guard's news kept for a window that opens the chat later.
const RECENT_KEPT: usize = 10;
/// After the budget is reached, the completions at which the turn is
/// stopped: one, the agent's conclusion (C1.6, after C8.1's pass 7: a run
/// went two completions past its cap; one at most now).
pub const WRAP_UP_COMPLETIONS: u32 = 1;
/// Characters per token, for a completion that reported no usage: the
/// runtime's own rough estimate (`estimate_tokens_rough`).
pub const CHARS_PER_TOKEN: u64 = 4;
/// The rule a `loop.detected` event names for the app's own check.
pub const IDENTICAL_CALLS: &str = "identical_calls";
/// The app's default run budget, in dollars, when the person set none: a
/// handful of bench tasks at their measured cost (ADR-0122: $0.18 to $0.50
/// each on kimi-k2-7-code), short of a runaway on a large model.
pub const DEFAULT_APP_BUDGET_USD: f64 = 2.0;
/// The largest budget a run accepts, as the CLI's `--budget`.
pub const MAX_BUDGET_USD: f64 = 100.0;

/// Tools whose repetition is the point: waiting on a background process,
/// asking the person.
const REPEATABLE_TOOLS: &[&str] = &["process", "clarify"];

/// What the model reads when a repeated call is refused. Model instructions,
/// not copy a person reads.
fn loop_message(tool: &str, count: u32) -> String {
    format!(
        "Not run: this exact call to {tool} came {count} times in a row, with the same arguments each time. If you are waiting for something to change, space the checks out (do something else in between) or change the command; otherwise use the result you already have, change approach, or say what is blocking you."
    )
}

/// What the model reads for every call once the budget is reached.
pub const WRAP_UP_MESSAGE: &str = "Not run: this run has reached its budget, so no more tools can be called. Answer now without calling any tool: say what you did, what is left to do, and how to continue.";

/// What the agent is told at once when the budget is reached, on the next
/// tool result (the runtime's `session.steer`), before it even tries a call.
pub const WRAP_UP_STEER: &str = "The run budget is reached. Do not call any more tools. Answer now: say what you did, what is left to do, and how to continue.";

/// Who drives the run, and so who meters it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    /// The app: priced here from the completions' token counts.
    App,
    /// The code CLI: metered from what the operator billed, by the CLI.
    Cli,
}

/// The identical calls in a row of one session.
#[derive(Debug, Default)]
struct Streak {
    turn_id: String,
    signature: String,
    count: u32,
}

#[derive(Debug, Default)]
struct State {
    budget_usd: Option<f64>,
    spent_usd: f64,
    /// The tokens counted since the guard started (app runs).
    tokens: Tokens,
    /// Some of what was counted was estimated, not reported.
    estimated: bool,
    /// A completion came without a price: the budget cannot be held.
    unpriced: bool,
    /// A completion came with neither usage nor an estimate.
    unmetered: bool,
    /// The price table could not be read: completions wait for it.
    prices_unavailable: bool,
    /// Completions waiting for the price table, by model (bounded by the
    /// number of models).
    pending: HashMap<String, Completion>,
    /// The budget is reached: every call is refused, and the completions
    /// whose calls were refused are counted.
    wrap_up: Option<u32>,
    /// The completions (the runtime's request ids) whose calls were refused
    /// since the wrap-up started.
    refused_requests: HashSet<String>,
    /// The turn the run's own session is in.
    turn_id: String,
    /// The run's own session as it last reported, then its parents: after a
    /// compression the live session has a new id whose parent is the old.
    own_chain: Vec<String>,
    /// The person's message waited in the queue at the last report: a stop
    /// now drops it.
    queued: bool,
    /// The guard's news that a window shows as cards, kept so a window
    /// opened later still shows them; numbered for dismissal.
    recent: VecDeque<(u64, CodeEvent)>,
    next_recent: u64,
    /// Completions since the wrap-up started.
    wrap_up_completions: u32,
    streaks: HashMap<String, Streak>,
    outputs: HashSet<String>,
    events: VecDeque<CodeEvent>,
    /// The driver should stop the turn now.
    stop: bool,
    /// What side calls hold of the budget until they settle (lot C8.3).
    reserved_usd: f64,
    /// Where a run of the CLI reads what it spent (its process ledger).
    spent_reader: Option<SpentReader>,
}

/// What a run spent, read where its budget is metered (a CLI run's process
/// ledger); an app run's guard counts its own.
#[derive(Clone)]
pub struct SpentReader(pub Arc<dyn Fn() -> f64 + Send + Sync>);

impl std::fmt::Debug for SpentReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpentReader")
    }
}

/// The guards of one run.
#[derive(Debug)]
pub struct RunGuard {
    pub run_id: String,
    pub driver: Driver,
    state: Mutex<State>,
}

/// Whether a call may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Not run; the message becomes the call's result.
    Block(String),
}

/// One call, as the plugin describes it before it runs.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Call {
    pub session_id: String,
    #[serde(default)]
    pub lineage: Vec<String>,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub tool_call_id: String,
    pub tool_name: String,
    /// The tool name and the normalized arguments, hashed by the plugin.
    pub signature: String,
    /// The completion that asked for the call (the runtime's request id).
    #[serde(default)]
    pub api_request_id: String,
    /// The call is not the run's own session's: a delegated child's (the
    /// runtime's `subagent` platform) or the runtime's background review.
    #[serde(default)]
    pub subagent: bool,
    /// The person's message waits in the gateway's queue for the session.
    #[serde(default)]
    pub queued: bool,
}

impl RunGuard {
    #[must_use]
    pub fn new(
        run_id: impl Into<String>,
        driver: Driver,
        budget_usd: Option<f64>,
        spent_usd: f64,
    ) -> Self {
        let guard = Self {
            run_id: run_id.into(),
            driver,
            state: Mutex::new(State {
                budget_usd,
                spent_usd,
                ..State::default()
            }),
        };
        if let Some(budget) = budget_usd {
            if spent_usd >= budget {
                guard.lock().wrap_up = Some(0);
            }
        }
        guard
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `call` may run, and what the run should hear of it.
    pub fn check(&self, call: &Call) -> Verdict {
        let mut state = self.lock();
        if state.wrap_up.is_some() {
            // One completion is one refusal, however many calls it asked
            // for; a call without its request id counts alone.
            let request = if call.api_request_id.is_empty() {
                format!("call:{}", call.tool_call_id)
            } else {
                call.api_request_id.clone()
            };
            if state.refused_requests.insert(request) {
                let refused = state.wrap_up.get_or_insert(0);
                *refused += 1;
                if *refused >= WRAP_UP_REFUSALS {
                    state.stop = true;
                }
            }
            return Verdict::Block(WRAP_UP_MESSAGE.to_string());
        }
        let session = call.session_id.clone();
        if REPEATABLE_TOOLS.contains(&call.tool_name.as_str()) || call.signature.is_empty() {
            // A different call: the streak is broken.
            state.streaks.remove(&session);
            return Verdict::Allow;
        }
        let streak = state.streaks.entry(session).or_default();
        if streak.turn_id == call.turn_id && streak.signature == call.signature {
            streak.count += 1;
        } else {
            *streak = Streak {
                turn_id: call.turn_id.clone(),
                signature: call.signature.clone(),
                count: 1,
            };
        }
        let count = streak.count;
        if count < LOOP_AT {
            return Verdict::Allow;
        }
        let stopped = count >= STOP_AT;
        // Said once when the repetition is refused, once more when it
        // stops the turn.
        if count == LOOP_AT || count == STOP_AT {
            state.push(CodeEvent::LoopDetected {
                call_id: Some(call.tool_call_id.clone()).filter(|id| !id.is_empty()),
                tool: call.tool_name.clone(),
                count,
                rule: IDENTICAL_CALLS.to_string(),
                stopped,
            });
        }
        if stopped {
            state.stop = true;
        }
        Verdict::Block(loop_message(&call.tool_name, count))
    }

    /// The runtime kept a call's whole output in `path`. Said once per call.
    pub fn output_saved(&self, call_id: &str, path: &str, chars: Option<u64>) {
        let mut state = self.lock();
        if call_id.is_empty() || path.is_empty() || !state.outputs.insert(call_id.to_string()) {
            return;
        }
        state.push(CodeEvent::ToolOutputSaved {
            call_id: call_id.to_string(),
            path: path.to_string(),
            chars,
        });
    }

    /// The budget is reached at `spent_usd`: from now on every call is
    /// refused with the instruction to conclude. Said once.
    pub fn reach_budget(&self, spent_usd: f64) {
        let mut state = self.lock();
        if state.wrap_up.is_some() {
            return;
        }
        state.wrap_up = Some(0);
        state.wrap_up_completions = 0;
        state.refused_requests.clear();
        let budget = state.budget_usd.unwrap_or(spent_usd);
        state.push(CodeEvent::BudgetReached {
            cost_usd: round_usd(spent_usd),
            budget_usd: budget,
        });
    }

    /// What a side call of the run cost, billed by the operator: the auto
    /// mode's judge (lot C8.1, ADR-0141). An app run counts it here; a run
    /// of the CLI meters its process ledger, which the judge feeds itself
    /// (`code::auto::arbiter::charge`).
    pub fn record_side_cost(&self, cost_usd: f64) {
        if self.driver != Driver::App || !cost_usd.is_finite() || cost_usd <= 0.0 {
            return;
        }
        let reached = {
            let mut state = self.lock();
            state.spent_usd += cost_usd;
            match state.budget_usd {
                Some(budget) if state.spent_usd >= budget && state.wrap_up.is_none() => {
                    Some(state.spent_usd)
                }
                _ => None,
            }
        };
        if let Some(spent) = reached {
            self.reach_budget(spent);
        }
    }

    /// A run of the CLI reads its spending from its ledger through `reader`.
    pub fn read_spent_with(&self, reader: SpentReader) {
        self.lock().spent_reader = Some(reader);
    }

    /// Holds up to `wanted_usd` of the budget for a side call (the code
    /// wiki's question, lot C8.3), at once and under the guard's lock, so
    /// questions asked together never pass on the same remainder: `None`
    /// when the run has less than `floor_usd` left or is wrapping up. The
    /// call then settles what it held ([`Self::settle_side`]).
    pub fn try_reserve_side(&self, wanted_usd: f64, floor_usd: f64) -> Option<f64> {
        let mut state = self.lock();
        if state.wrap_up.is_some() || state.stop || !wanted_usd.is_finite() || wanted_usd <= 0.0 {
            return None;
        }
        let spent = state
            .spent_reader
            .as_ref()
            .map_or(state.spent_usd, |reader| (reader.0)().max(state.spent_usd));
        let left = state
            .budget_usd
            .map_or(wanted_usd, |budget| budget - spent - state.reserved_usd);
        if left < floor_usd {
            return None;
        }
        let held = wanted_usd.min(left);
        state.reserved_usd += held;
        Some(held)
    }

    /// A side call held `held_usd` and cost `cost_usd`: the cost is counted
    /// first (an app run's spending; a CLI run's ledger is fed by the
    /// caller), then the hold is given back, so the budget never sees less
    /// than was spent.
    pub fn settle_side(&self, held_usd: f64, cost_usd: f64) {
        self.record_side_cost(cost_usd);
        let mut state = self.lock();
        state.reserved_usd = (state.reserved_usd - held_usd).max(0.0);
    }

    /// A completion of an app run, priced when the table is there: what
    /// waited for prices goes first. A model the table has no price for is
    /// said once and not counted.
    pub fn record_completion(&self, completion: Completion, table: Option<&Table>) {
        self.record_completion_of(true, completion, table);
    }

    /// As [`Self::record_completion`]; `own` is false for a delegated
    /// child's completion. Since C1.6's fix after C8.1's pass 8 a child's
    /// completion counts toward stopping the turn after the wrap-up as the
    /// agent's own do: one completion at most passes the cap, in all.
    pub fn record_completion_of(&self, own: bool, completion: Completion, table: Option<&Table>) {
        let _ = own;
        let reached = {
            let mut state = self.lock();
            state.count_after_wrap_up();
            let Some(table) = table else {
                // The table could not be read: the completion waits.
                let pending = state.pending.entry(completion.model.clone()).or_default();
                pending.add(&completion);
                if !state.prices_unavailable {
                    state.prices_unavailable = true;
                    state.push(CodeEvent::Error {
                        message: "The operator's prices cannot be read right now; the run's spending waits and is counted once they are back.".into(),
                        code: Some("prices_unavailable".into()),
                        recoverable: true,
                    });
                }
                return;
            };
            state.prices_unavailable = false;
            let mut all: Vec<Completion> = state.pending.drain().map(|(_, c)| c).collect();
            all.push(completion);
            let mut counted = false;
            for completion in all {
                let Some(price) = table.get(priced_model(&completion.model)) else {
                    if !state.unpriced {
                        state.unpriced = true;
                        state.push(CodeEvent::Error {
                            message: "The operator publishes no price for this model, so the run budget cannot be held.".into(),
                            code: Some("budget_unenforceable".into()),
                            recoverable: true,
                        });
                    }
                    continue;
                };
                state.spent_usd += price.cost_usd(completion.tokens);
                state.tokens.prompt += completion.tokens.prompt;
                state.tokens.completion += completion.tokens.completion;
                state.tokens.cached += completion.tokens.cached.min(completion.tokens.prompt);
                if completion.estimated && !state.estimated {
                    state.estimated = true;
                    state.push(CodeEvent::Error {
                        message: "This rail reports no usage, so the run's spending is estimated from the text sent and received.".into(),
                        code: Some("budget_estimated".into()),
                        recoverable: true,
                    });
                }
                counted = true;
            }
            if !counted {
                return;
            }
            // Cumulative, as a `usage` line always is.
            let usage = CodeEvent::Usage {
                input_tokens: state.tokens.prompt,
                output_tokens: state.tokens.completion,
                cached_tokens: state.tokens.cached,
                cost_usd: Some(round_usd(state.spent_usd)),
                budget_usd: state.budget_usd,
                estimated: state.estimated,
            };
            state.push(usage);
            match state.budget_usd {
                Some(budget) if state.spent_usd >= budget && state.wrap_up.is_none() => {
                    Some(state.spent_usd)
                }
                _ => None,
            }
        };
        if let Some(spent) = reached {
            self.reach_budget(spent);
        }
    }

    /// A completion of an app run that reported no usage and could not be
    /// estimated: the budget is not held, said once.
    pub fn record_unmetered(&self) {
        self.record_unmetered_of(true);
    }

    /// As [`Self::record_unmetered`], for the run's own session or not.
    pub fn record_unmetered_of(&self, own: bool) {
        let _ = own;
        let mut state = self.lock();
        // Pass 8: a child's completion counts as the agent's (C1.6).
        state.count_after_wrap_up();
        if !state.unmetered {
            state.unmetered = true;
            state.push(CodeEvent::Error {
                message: "This rail reports no usage, so the run budget cannot be held.".into(),
                code: Some("budget_unmetered".into()),
                recoverable: true,
            });
        }
    }

    /// How the run's spending is known.
    #[must_use]
    pub fn metering(&self) -> Metering {
        let state = self.lock();
        if state.unmetered && state.tokens == Tokens::default() {
            Metering::Unmetered
        } else if state.unpriced && state.tokens == Tokens::default() {
            Metering::Unpriced
        } else if state.prices_unavailable {
            Metering::PricesUnavailable
        } else if state.estimated {
            Metering::Estimated
        } else {
            Metering::Measured
        }
    }

    /// A new budget: a run under it again may call tools again.
    pub fn set_budget(&self, budget_usd: f64) {
        let mut state = self.lock();
        state.budget_usd = Some(budget_usd);
        if state.spent_usd < budget_usd {
            state.wrap_up = None;
            state.stop = false;
        } else if state.wrap_up.is_none() {
            drop(state);
            let spent = self.spent_usd();
            self.reach_budget(spent);
        }
    }

    #[must_use]
    pub fn budget_usd(&self) -> Option<f64> {
        self.lock().budget_usd
    }

    #[must_use]
    pub fn spent_usd(&self) -> f64 {
        self.lock().spent_usd
    }

    #[must_use]
    pub fn wrapping_up(&self) -> bool {
        self.lock().wrap_up.is_some()
    }

    #[must_use]
    pub fn unpriced(&self) -> bool {
        self.lock().unpriced
    }

    /// Whether the driver should stop the turn; asked once.
    pub fn take_stop(&self) -> bool {
        std::mem::take(&mut self.lock().stop)
    }

    /// A new turn starts: the refusals of the last one no longer count
    /// toward stopping it.
    pub fn new_turn(&self) {
        self.lock().new_turn();
    }

    /// The run's own session is in `turn_id`: a new turn starts when it
    /// changes. The budget and what was spent stay; the counts of the last
    /// turn's refusals and completions go.
    pub fn note_turn(&self, turn_id: &str) {
        let mut state = self.lock();
        if turn_id.is_empty() || state.turn_id == turn_id {
            return;
        }
        state.turn_id = turn_id.to_string();
        state.new_turn();
    }

    /// The run's own session reported, as `chain` (it, then its parents),
    /// with or without the person's message waiting in the queue.
    pub fn note_own(&self, chain: Vec<String>, queued: bool) {
        let mut state = self.lock();
        if !chain.is_empty() {
            state.own_chain = chain;
        }
        state.queued = queued;
    }

    /// The turn is being stopped: when the person's message waited in the
    /// queue, the stop drops it (the runtime clears its queue), and the
    /// person is told, once, as a card kept with the others.
    pub fn stop_drops_a_message(&self) -> Option<CodeEvent> {
        let mut state = self.lock();
        if !std::mem::take(&mut state.queued) {
            return None;
        }
        let event = CodeEvent::Error {
            message: "The turn was stopped while a message the person sent was waiting; the runtime dropped it.".into(),
            code: Some("queued_message_dropped".into()),
            recoverable: true,
        };
        state.keep_recent(event.clone());
        Some(event)
    }

    /// The sessions to look for when acting on the run's turn, the live one
    /// first: its own session as it last reported (after a compression, a
    /// new id), its parents, and `root`, the session the run follows.
    #[must_use]
    pub fn session_candidates(&self, root: &str) -> Vec<String> {
        let mut candidates = self.lock().own_chain.clone();
        if !candidates.iter().any(|id| id == root) {
            candidates.push(root.to_string());
        }
        candidates
    }

    /// The cards a window shows for this run: the guard's recent news, each
    /// with its number.
    #[must_use]
    pub fn recent(&self) -> Vec<(u64, CodeEvent)> {
        self.lock().recent.iter().cloned().collect()
    }

    /// The events since the last call.
    pub fn drain(&self) -> Vec<CodeEvent> {
        self.lock().events.drain(..).collect()
    }
}

impl State {
    /// Queues `event` for the driver, and keeps it for a later window when
    /// it is one the person is shown.
    fn push(&mut self, event: CodeEvent) {
        let card = matches!(
            event,
            CodeEvent::LoopDetected { .. }
                | CodeEvent::BudgetReached { .. }
                | CodeEvent::Error { .. }
        );
        if card {
            self.keep_recent(event.clone());
        }
        self.events.push_back(event);
    }

    fn keep_recent(&mut self, event: CodeEvent) {
        self.next_recent += 1;
        self.recent.push_back((self.next_recent, event));
        while self.recent.len() > RECENT_KEPT {
            self.recent.pop_front();
        }
    }

    /// What a new turn resets: the refusals and completions counted toward
    /// stopping the last one, its streaks, its pending stop. Not the budget,
    /// not what was spent, not whether the budget is reached.
    fn new_turn(&mut self) {
        self.stop = false;
        self.wrap_up_completions = 0;
        self.refused_requests.clear();
        if let Some(refused) = self.wrap_up.as_mut() {
            *refused = 0;
        }
        self.streaks.clear();
    }

    /// One more completion: past [`WRAP_UP_COMPLETIONS`] since the wrap-up
    /// started, the agent has not concluded and the turn is to stop.
    fn count_after_wrap_up(&mut self) {
        if self.wrap_up.is_some() {
            self.wrap_up_completions += 1;
            if self.wrap_up_completions >= WRAP_UP_COMPLETIONS {
                self.stop = true;
            }
        }
    }
}

/// How a run's spending is known (app runs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Metering {
    /// From the usage each completion reported, priced.
    #[default]
    Measured,
    /// Partly estimated from characters: the rail reports no usage.
    Estimated,
    /// Not known at all: no usage, no estimate.
    Unmetered,
    /// The model has no published price.
    Unpriced,
    /// The price table cannot be read; completions wait for it.
    PricesUnavailable,
}

/// One completion of an app run, as the plugin reported it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completion {
    pub model: String,
    pub tokens: Tokens,
    /// Estimated from characters: the completion reported no usage.
    pub estimated: bool,
}

impl Completion {
    fn add(&mut self, other: &Completion) {
        if self.model.is_empty() {
            self.model.clone_from(&other.model);
        }
        self.tokens.prompt += other.tokens.prompt;
        self.tokens.completion += other.tokens.completion;
        self.tokens.cached += other.tokens.cached;
        self.estimated |= other.estimated;
    }
}

/// One completion's token counts, as the runtime normalized them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// Prompt tokens, cached ones included.
    pub prompt: u64,
    pub completion: u64,
    pub cached: u64,
}

/// A model's prices, USD per million tokens, from the operator's table
/// (`carpe_diem::media::carpe_diem_text_pricing`).
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cached_input: Option<f64>,
}

impl Price {
    /// What `tokens` cost: cached prompt tokens at the cache rate when the
    /// model has one, as the usage panel prices a session
    /// (`src/lib/carpe-diem-text-pricing.ts`, `estimateCostUsd`).
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "token counts are far below 2^52"
    )]
    pub fn cost_usd(&self, tokens: Tokens) -> f64 {
        let cached = tokens.cached.min(tokens.prompt);
        let fresh = tokens.prompt - cached;
        let cached_rate = self.cached_input.unwrap_or(self.input);
        (fresh as f64 * self.input
            + cached as f64 * cached_rate
            + tokens.completion as f64 * self.output)
            / 1_000_000.0
    }
}

/// Dollars to the micro-dollar.
#[must_use]
pub fn round_usd(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// The model id the price table knows: the reasoning effort alias the app
/// adds to a model name (`hermes_bridge::provider_proxy`) removed.
#[must_use]
pub fn priced_model(model: &str) -> &str {
    model
        .split_once("@reasoning-effort=")
        .map_or(model, |(bare, _)| bare)
        .trim()
}

// ---------------------------------------------------------------------------
// The registry, and who hears of a guard's events
// ---------------------------------------------------------------------------

static GUARDS: LazyLock<Mutex<HashMap<String, Arc<RunGuard>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn guards() -> std::sync::MutexGuard<'static, HashMap<String, Arc<RunGuard>>> {
    GUARDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Guards `session_id`'s calls (and its children's) with `guard`.
pub fn register(session_id: &str, guard: Arc<RunGuard>) {
    guards().insert(session_id.to_string(), guard);
}

/// Stops guarding `session_id`.
pub fn unregister(session_id: &str) -> Option<Arc<RunGuard>> {
    guards().remove(session_id)
}

/// The guard of `session_id` itself.
#[must_use]
pub fn guard_for(session_id: &str) -> Option<Arc<RunGuard>> {
    guards().get(session_id).cloned()
}

/// The guard of run `run_id`, whichever session it follows: the code wiki
/// charges an agent's question to the run of its folder (lot C8.3).
#[must_use]
pub fn guard_of_run(run_id: &str) -> Option<Arc<RunGuard>> {
    guards()
        .values()
        .find(|guard| guard.run_id == run_id)
        .cloned()
}

/// The first session of `lineage` a guard follows, with its id.
fn lookup(lineage: &[String]) -> Option<(String, Arc<RunGuard>)> {
    let guards = guards();
    lineage
        .iter()
        .filter(|id| !id.is_empty())
        .find_map(|id| guards.get(id).map(|guard| (id.clone(), guard.clone())))
}

/// The id of the run whose guard follows the first session of `lineage`
/// (the code service binds a guard's routes to the runtime serving it).
#[must_use]
pub fn run_following(lineage: &[String]) -> Option<String> {
    lookup(lineage).map(|(_, guard)| guard.run_id.clone())
}

type Listener = Box<dyn Fn(&str, &Arc<RunGuard>) + Send + Sync>;

static LISTENER: OnceLock<Listener> = OnceLock::new();

/// Who hears a guard's events as they come (the app, which has no loop of
/// its own to drain them); the CLI drains its guard itself. Set once.
pub fn set_listener(listener: impl Fn(&str, &Arc<RunGuard>) + Send + Sync + 'static) {
    let _ = LISTENER.set(Box::new(listener));
}

fn notify(session_id: &str, guard: &Arc<RunGuard>) {
    if let Some(listener) = LISTENER.get() {
        listener(session_id, guard);
    }
}

// ---------------------------------------------------------------------------
// The price table, for app runs
// ---------------------------------------------------------------------------

/// The operator's prices, by model.
pub type Table = HashMap<String, Price>;
/// The table, and when it was read.
type Cached = Option<(std::time::Instant, Arc<Table>)>;

static TABLE: LazyLock<Mutex<Cached>> = LazyLock::new(|| Mutex::new(None));
/// When a read of the table last failed: it is not tried again before
/// [`TABLE_RETRY`].
static TABLE_FAILED: LazyLock<Mutex<Option<std::time::Instant>>> =
    LazyLock::new(|| Mutex::new(None));

/// How long the operator's table is reused before it is read again.
const TABLE_FRESH: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// How long after a failed read the table is tried again.
pub const TABLE_RETRY: std::time::Duration = std::time::Duration::from_secs(30);

fn table_cell() -> std::sync::MutexGuard<'static, Cached> {
    TABLE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Puts a price table in place (tests, and every read of the operator's).
pub fn set_price_table(prices: Table) {
    *table_cell() = Some((std::time::Instant::now(), Arc::new(prices)));
}

/// Whether a read may be tried now, `failed_at` being the last failure.
fn may_retry(failed_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    failed_at.is_none_or(|at| now.duration_since(at) >= TABLE_RETRY)
}

/// The operator's table, fresh enough; `None` when it cannot be read now (a
/// failure is not retried before [`TABLE_RETRY`]). A stale table is better
/// than none: it is kept when a refresh fails.
async fn price_table() -> Option<Arc<Table>> {
    let cached = table_cell().clone();
    if let Some((at, table)) = &cached {
        if at.elapsed() < TABLE_FRESH || cfg!(test) {
            return Some(table.clone());
        }
    }
    if cfg!(test) {
        return None;
    }
    let now = std::time::Instant::now();
    let failed_at = *TABLE_FAILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !may_retry(failed_at, now) {
        return cached.map(|(_, table)| table);
    }
    let Ok(rows) = crate::carpe_diem::media::carpe_diem_text_pricing().await else {
        *TABLE_FAILED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(now);
        return cached.map(|(_, table)| table);
    };
    let table: Table = rows
        .into_iter()
        .map(|row| {
            (
                row.model,
                Price {
                    input: row.input_usd_per_mtok,
                    output: row.output_usd_per_mtok,
                    cached_input: row.cached_input_usd_per_mtok,
                },
            )
        })
        .collect();
    set_price_table(table);
    table_cell().as_ref().map(|(_, table)| table.clone())
}

// ---------------------------------------------------------------------------
// The service's routes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct UsageReport {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_read_tokens: u64,
    /// The completion came without usage: the counts above, if any, are
    /// the plugin's estimate from characters.
    #[serde(default = "metered_by_default")]
    metered: bool,
    /// The completion's request id (`<turn>:api:<n>`).
    #[serde(default)]
    api_request_id: String,
    /// Not the run's own session's: a delegated child's completion, or the
    /// background review's.
    #[serde(default)]
    subagent: bool,
    /// The person's message waits in the queue.
    #[serde(default)]
    queued: bool,
}

fn metered_by_default() -> bool {
    true
}

#[derive(Deserialize)]
struct OutputReport {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    tool_call_id: String,
    path: String,
    #[serde(default)]
    chars: Option<u64>,
}

fn lineage_of(session_id: &str, lineage: &[String]) -> Vec<String> {
    let mut all = vec![session_id.to_string()];
    all.extend(lineage.iter().take(16).cloned());
    all
}

/// Answers a `/guard/...` request of the plugin; `None` for a path that is
/// not one (the service answers 404).
pub async fn route(method: &str, path: &str, body: &[u8]) -> Option<(u16, serde_json::Value)> {
    if method != "POST" {
        return None;
    }
    let answer = match path {
        "/guard/check" => {
            let Ok(call) = serde_json::from_slice::<Call>(body) else {
                return Some((400, json!({"error": "a check names a session and a call"})));
            };
            let Some((root, guard)) = lookup(&lineage_of(&call.session_id, &call.lineage)) else {
                return Some((200, json!({"tracked": false, "action": "allow"})));
            };
            if !call.subagent {
                guard.note_own(lineage_of(&call.session_id, &call.lineage), call.queued);
                guard.note_turn(&call.turn_id);
            }
            let verdict = guard.check(&call);
            notify(&root, &guard);
            match verdict {
                Verdict::Allow => json!({"tracked": true, "action": "allow"}),
                Verdict::Block(message) => {
                    json!({"tracked": true, "action": "block", "message": message})
                }
            }
        }
        "/guard/usage" => {
            let Ok(report) = serde_json::from_slice::<UsageReport>(body) else {
                return Some((400, json!({"error": "a usage report names a session"})));
            };
            let Some((root, guard)) = lookup(&lineage_of(&report.session_id, &report.lineage))
            else {
                return Some((200, json!({"tracked": false})));
            };
            // A completion comes before its calls are checked: its own turn
            // starts here (its request id is `<turn>:api:<n>`).
            if !report.subagent {
                guard.note_own(
                    lineage_of(&report.session_id, &report.lineage),
                    report.queued,
                );
                if let Some((turn, _)) = report.api_request_id.split_once(":api:") {
                    guard.note_turn(turn);
                }
            }
            let own = !report.subagent;
            // The CLI meters what the operator billed, not tokens.
            if guard.driver == Driver::App {
                let tokens = Tokens {
                    prompt: report.prompt_tokens,
                    completion: report.output_tokens,
                    cached: report.cache_read_tokens,
                };
                if !report.metered && tokens == Tokens::default() {
                    guard.record_unmetered_of(own);
                } else {
                    let table = price_table().await;
                    guard.record_completion_of(
                        own,
                        Completion {
                            model: report.model,
                            tokens,
                            estimated: !report.metered,
                        },
                        table.as_deref(),
                    );
                }
                notify(&root, &guard);
            }
            json!({"tracked": true, "wrap_up": guard.wrapping_up()})
        }
        "/guard/output" => {
            let Ok(report) = serde_json::from_slice::<OutputReport>(body) else {
                return Some((400, json!({"error": "an output names a call and a path"})));
            };
            let Some((root, guard)) = lookup(&lineage_of(&report.session_id, &report.lineage))
            else {
                return Some((200, json!({"tracked": false})));
            };
            guard.output_saved(&report.tool_call_id, &report.path, report.chars);
            notify(&root, &guard);
            json!({"tracked": true})
        }
        _ => return None,
    };
    Some((200, answer))
}
