//! The run's guards (lot C1.6, ADR-0124 addendum 2026-10-31): what stops a
//! code run from burning credits on a repetition or past its budget, and
//! what tells the person where a tool's whole output went.
//!
//! The runtime already has loop guardrails of its own (Hermes'
//! `agent/tool_guardrails.py`): it counts identical calls that FAIL and
//! read-only calls that return the same result again, and can block the
//! next one and stop the turn. The app switches its hard stops on
//! ([`CONFIG_BLOCK`]). What it does not catch is a run of identical calls
//! that succeed (the same command, the same write), which is what this
//! module adds, with the run budget and the full outputs:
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
//!   The CLI meters what the operator billed; the app prices the tokens each
//!   completion reported with the operator's price table (`usage` route),
//!   since one app process serves every chat and its ledger cannot be split
//!   by run.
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

pub mod commands;
pub mod output;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::json;

use crate::code::event::CodeEvent;

/// The runtime's own loop guardrails, rendered into the `config.yaml` of
/// every runtime the app or the CLI starts: warnings as the runtime ships
/// them, and its hard stops switched on, at the third identical call of a
/// kind it watches (two identical failures, or two identical results of a
/// read-only call, then the third is refused and the turn stops). Its
/// count of failures of one tool whatever the arguments keeps its default.
pub const CONFIG_BLOCK: &str = "tool_loop_guardrails:\n  warnings_enabled: true\n  hard_stop_enabled: true\n  warn_after:\n    exact_failure: 2\n    same_tool_failure: 3\n    idempotent_no_progress: 2\n  hard_stop_after:\n    exact_failure: 2\n    same_tool_failure: 8\n    idempotent_no_progress: 2\n";

/// The identical calls in a row at which the last one is refused.
pub const LOOP_AT: u32 = 3;
/// The identical calls in a row at which the turn is stopped: the agent was
/// refused twice and went on.
pub const STOP_AT: u32 = 5;
/// After the budget is reached, the refused calls at which the turn is
/// stopped: the agent was told to conclude and went on calling tools.
pub const WRAP_UP_REFUSALS: u32 = 3;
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
        "Not run: this is call number {count} in a row to {tool} with exactly the same arguments, and running it again will not give a different result. Use the result you already have, change the arguments or the approach, or stop and say what is blocking you."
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
    /// A completion came without a price: the budget cannot be held.
    unpriced: bool,
    /// The budget is reached: every call is refused (and counted).
    wrap_up: Option<u32>,
    streaks: HashMap<String, Streak>,
    outputs: HashSet<String>,
    events: VecDeque<CodeEvent>,
    /// The driver should stop the turn now.
    stop: bool,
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
        if let Some(refused) = state.wrap_up.as_mut() {
            *refused += 1;
            if *refused >= WRAP_UP_REFUSALS {
                state.stop = true;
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
            state.events.push_back(CodeEvent::LoopDetected {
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

    /// The runtime's own guardrail refused a call (and stops the turn).
    pub fn engine_refused(&self, call_id: &str, tool: &str, code: &str, count: u32) {
        self.lock().events.push_back(CodeEvent::LoopDetected {
            call_id: Some(call_id.to_string()).filter(|id| !id.is_empty()),
            tool: tool.to_string(),
            count,
            rule: code.to_string(),
            stopped: true,
        });
    }

    /// The runtime kept a call's whole output in `path`. Said once per call.
    pub fn output_saved(&self, call_id: &str, path: &str, chars: Option<u64>) {
        let mut state = self.lock();
        if call_id.is_empty() || path.is_empty() || !state.outputs.insert(call_id.to_string()) {
            return;
        }
        state.events.push_back(CodeEvent::ToolOutputSaved {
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
        let budget = state.budget_usd.unwrap_or(spent_usd);
        state.events.push_back(CodeEvent::BudgetReached {
            cost_usd: round_usd(spent_usd),
            budget_usd: budget,
        });
    }

    /// A completion's tokens, priced (app runs). `price` is `None` when the
    /// operator's table has no price for the model: the budget cannot be
    /// held, said once, and nothing is counted.
    pub fn record_usage(&self, tokens: Tokens, price: Option<&Price>) {
        let reached = {
            let mut state = self.lock();
            let Some(price) = price else {
                if !state.unpriced {
                    state.unpriced = true;
                    state.events.push_back(CodeEvent::Error {
                        message: "The operator publishes no price for this model, so the run budget cannot be held.".into(),
                        code: Some("budget_unenforceable".into()),
                        recoverable: true,
                    });
                }
                return;
            };
            state.spent_usd += price.cost_usd(tokens);
            state.tokens.prompt += tokens.prompt;
            state.tokens.completion += tokens.completion;
            state.tokens.cached += tokens.cached.min(tokens.prompt);
            // Cumulative, as a `usage` line always is.
            let usage = CodeEvent::Usage {
                input_tokens: state.tokens.prompt,
                output_tokens: state.tokens.completion,
                cached_tokens: state.tokens.cached,
                cost_usd: Some(round_usd(state.spent_usd)),
                budget_usd: state.budget_usd,
            };
            state.events.push_back(usage);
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
        let mut state = self.lock();
        state.stop = false;
        if let Some(refused) = state.wrap_up.as_mut() {
            *refused = 0;
        }
        state.streaks.clear();
    }

    /// The events since the last call.
    pub fn drain(&self) -> Vec<CodeEvent> {
        self.lock().events.drain(..).collect()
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

/// The first session of `lineage` a guard follows, with its id.
fn lookup(lineage: &[String]) -> Option<(String, Arc<RunGuard>)> {
    let guards = guards();
    lineage
        .iter()
        .filter(|id| !id.is_empty())
        .find_map(|id| guards.get(id).map(|guard| (id.clone(), guard.clone())))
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

type Table = HashMap<String, Price>;
/// The table, and when it was read.
type Cached = Option<(std::time::Instant, Arc<Table>)>;

static TABLE: LazyLock<Mutex<Cached>> = LazyLock::new(|| Mutex::new(None));

/// How long the operator's table is reused before it is read again.
const TABLE_FRESH: std::time::Duration = std::time::Duration::from_secs(15 * 60);

fn table_cell() -> std::sync::MutexGuard<'static, Cached> {
    TABLE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Puts a price table in place (tests, and every read of the operator's).
pub fn set_price_table(prices: Table) {
    *table_cell() = Some((std::time::Instant::now(), Arc::new(prices)));
}

async fn price_table() -> Option<Arc<Table>> {
    if let Some((at, table)) = table_cell().as_ref() {
        if at.elapsed() < TABLE_FRESH || cfg!(test) {
            return Some(table.clone());
        }
    }
    let rows = crate::carpe_diem::media::carpe_diem_text_pricing()
        .await
        .ok()?;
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

#[derive(Deserialize)]
struct EngineReport {
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    #[serde(default)]
    tool_call_id: String,
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    count: u32,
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
            // The CLI meters what the operator billed, not tokens.
            if guard.driver == Driver::App {
                let tokens = Tokens {
                    prompt: report.prompt_tokens,
                    completion: report.output_tokens,
                    cached: report.cache_read_tokens,
                };
                let table = price_table().await;
                let price = table
                    .as_ref()
                    .and_then(|table| table.get(priced_model(&report.model)));
                guard.record_usage(tokens, price);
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
        "/guard/engine" => {
            let Ok(report) = serde_json::from_slice::<EngineReport>(body) else {
                return Some((400, json!({"error": "a refusal names a session"})));
            };
            let Some((root, guard)) = lookup(&lineage_of(&report.session_id, &report.lineage))
            else {
                return Some((200, json!({"tracked": false})));
            };
            guard.engine_refused(
                &report.tool_call_id,
                &report.tool_name,
                &report.code,
                report.count,
            );
            notify(&root, &guard);
            json!({"tracked": true})
        }
        _ => return None,
    };
    Some((200, answer))
}
