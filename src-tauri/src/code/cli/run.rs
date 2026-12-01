//! One invocation of `subrosa-code run`: the backend, the proxy, the runtime,
//! one turn, then everything stopped and a last line saying how it ended.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use tokio::sync::watch;

use super::{
    args::{ApprovalPolicy, PromptSource, RunArgs},
    budget::{round_usd, BudgetMeter},
    gateway::Gateway,
    state::{self, RunLock, RunState},
};
use crate::carpe_diem::{cache_stats, local_session, orphan, settings, sidecar};
use crate::code::event::{
    ApprovalDecision, ApprovalKind, CodeEvent, Engine, LineWriter, Resolver, RunMode, RunStatus,
    TurnStatus,
};
use crate::code::guard::{Driver, RunGuard};
use crate::code::hermes_adapter::{self, HermesAdapter};
use crate::hermes_bridge::headless::{self, HeadlessOptions};
use crate::redacted::Redacted;

pub const EXIT_COMPLETED: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_BUDGET: i32 = 3;
pub const EXIT_INTERRUPTED: i32 = 130;

/// How often the ledger is read for `usage` and the budget while a turn runs.
const METER_EVERY: Duration = Duration::from_millis(500);
/// How long an interrupted turn gets to close on its own. A second Ctrl-C
/// (or SIGTERM) does not wait for it.
const INTERRUPT_GRACE: Duration = Duration::from_secs(15);
/// How long the end of a run waits for completions still streaming, so their
/// cost is counted rather than called incomplete.
const SETTLE_WAIT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The answer a question gets when no one is there to answer it.
const UNATTENDED_ANSWER: &str = "No one can answer during this run. Proceed with your best judgment and say in your final answer what you assumed.";
pub(crate) const PLAN_PREFIX: &str =
    "Plan mode: read what you need, change nothing, and answer with a numbered plan.\n\n";
/// The variable naming the key for a headless run (any build), ahead of the
/// keychain: a CI runner or a server has no keychain to read.
pub(super) const KEY_ENV: &str = "SUBROSA_DEV_API_KEY";
/// A `june` backend binary to run instead of this build's default.
const BACKEND_BIN_ENV: &str = "SUBROSA_JUNE_API_BIN";
/// A file that receives every raw gateway frame, one per line (debugging and
/// recording adapter fixtures; it holds the conversation in clear, so it is
/// written owner-only).
const TRACE_ENV: &str = "SUBROSA_CODE_TRACE";
/// The records of the processes a run started (`carpe_diem::orphan`), so the
/// next run stops the ones a crashed run left behind.
pub(super) const BACKEND_RECORD: &str = "june-api.pid";
const RUNTIME_RECORD: &str = "hermes.pid";
/// The jail mark of the runtime a run started (ADR-0140, D5): what a
/// crashed run's jail left behind is found by it at the next run.
const RUNTIME_MARK_RECORD: &str = "hermes.mark";

/// How a run ended.
#[derive(Debug)]
struct Finish {
    status: RunStatus,
    reason: Option<String>,
    /// What the agent said is left, when the budget stopped the run.
    remaining: Option<String>,
    /// How the turn ended when the budget stopped the run: the reason is
    /// written once the last completion is metered, with what was billed
    /// (C1.6, after C8.1's pass 7).
    budget_tail: Option<&'static str>,
}

impl Finish {
    fn new(status: RunStatus, reason: Option<String>) -> Self {
        Self {
            status,
            reason,
            remaining: None,
            budget_tail: None,
        }
    }

    /// The budget's stop sentence, with `spent` as billed by the last usage
    /// received, once the run's last completion is metered.
    fn with_budget_sentence(mut self, limit_usd: f64, spent_usd: f64, estimated: bool) -> Self {
        if let Some(tail) = self.budget_tail.take() {
            self.reason = Some(budget_sentence(limit_usd, spent_usd, tail, estimated));
        }
        self
    }

    fn failed(reason: impl Into<String>) -> Self {
        Self::new(RunStatus::Failed, Some(reason.into()))
    }

    fn interrupted(reason: &str) -> Self {
        Self::new(RunStatus::Interrupted, Some(reason.to_string()))
    }
}

/// Writes numbered lines to stdout (or a buffer, in tests).
struct Emitter<W: Write> {
    lines: LineWriter,
    out: W,
}

impl<W: Write> Emitter<W> {
    fn emit(&mut self, event: CodeEvent) {
        // The run's mirror follows its phase (lot C6.1): only the events
        // that change it, coalesced by the writer.
        crate::code::mirror::observe(self.lines.run_id(), &event);
        // And its provenance journal (lot C8.2): a body made here, written
        // by the journal's own task.
        crate::code::provenance::journal::observe(self.lines.run_id(), &event);
        let line = self.lines.line(event);
        // A closed stdout must not stop the run: the state file still
        // records how it ended.
        let _ = serde_json::to_writer(&mut self.out, &line);
        let _ = self.out.write_all(b"\n");
        let _ = self.out.flush();
    }
}

/// Reads the key from [`KEY_ENV`] and takes it out of this process's
/// environment before anything else runs, so no child inherits it and no
/// other process of the user reads it back. Removing the variable is not
/// enough: `ps eww` and `KERN_PROCARGS2` (or `/proc/<pid>/environ`) read the
/// environment block the process started with, which `unsetenv` leaves in
/// place, so its bytes are overwritten first. Called from `main` before the
/// async runtime starts, while this is the only thread.
pub(super) fn take_env_key() -> Option<Redacted<String>> {
    let value = std::env::var(KEY_ENV).ok();
    scrub_env_var(KEY_ENV);
    value
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .map(Redacted::new)
}

fn scrub_env_var(name: &str) {
    #[cfg(unix)]
    if let Ok(c_name) = std::ffi::CString::new(name) {
        // SAFETY: getenv returns null or a pointer to the NUL-terminated
        // value inside this process's environment block, which is writable;
        // the bytes are overwritten in place, never past the terminator. Only
        // called while no other thread runs (see `take_env_key`).
        #[allow(unsafe_code)]
        unsafe {
            let value = libc::getenv(c_name.as_ptr());
            if !value.is_null() {
                std::ptr::write_bytes(value, 0, libc::strlen(value));
            }
        }
    }
    std::env::remove_var(name);
}

/// Ctrl-C, SIGTERM and SIGHUP, counted. The first one stops the turn and lets it
/// close; the second stops the run at once.
pub(super) fn listen_for_stops() -> watch::Receiver<u32> {
    let (sender, receiver) = watch::channel(0u32);
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            // A hang-up (the terminal closed) stops the run as SIGTERM does:
            // otherwise the run dies there and leaves its runtime behind.
            let (Ok(mut interrupt), Ok(mut terminate), Ok(mut hangup)) = (
                signal(SignalKind::interrupt()),
                signal(SignalKind::terminate()),
                signal(SignalKind::hangup()),
            ) else {
                return;
            };
            loop {
                tokio::select! {
                    _ = interrupt.recv() => {}
                    _ = terminate.recv() => {}
                    _ = hangup.recv() => {}
                }
                sender.send_modify(|count| *count += 1);
            }
        }
        #[cfg(not(unix))]
        loop {
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            sender.send_modify(|count| *count += 1);
        }
    });
    receiver
}

/// Resolves when the run must stop at once: a second stop signal, or a first
/// one while no turn runs (there is nothing to close then).
async fn stop_at_once(mut stops: watch::Receiver<u32>, turn_running: Arc<AtomicBool>) {
    loop {
        if stops.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
        let count = *stops.borrow_and_update();
        if count >= 2 || (count >= 1 && !turn_running.load(Ordering::SeqCst)) {
            return;
        }
    }
}

/// What one invocation works with, owned here so that a run stopped at once
/// (its `drive` future dropped) can still close its turn, meter what it spent
/// and stop what it started.
struct Ctx<'a, W: Write> {
    out: Emitter<W>,
    state: RunState,
    session: Session,
    adapter: HermesAdapter,
    budget: BudgetMeter,
    resumed: bool,
    args: &'a RunArgs,
    data_dir: &'a Path,
    turn_running: Arc<AtomicBool>,
    /// The step timeline of a build run (ADR-0124).
    timeline: Option<super::timeline::CliTimeline>,
    /// The run's guards (C1.6): a repetition refused, the budget's wrap-up.
    guard: Option<Arc<RunGuard>>,
    /// The run is made inside the app (lot C7.6, pass 2), by [`run_in_app`].
    app: Option<AppHost>,
    /// The completions the run's own proxy forwarded, when the run is made
    /// in the app: the process's ledger counts every completion of the app,
    /// and a run that cannot tell its own apart says its cost is not known.
    own_completions: Option<Arc<std::sync::atomic::AtomicU64>>,
}

impl<W: Write> Ctx<'_, W> {
    /// The team's seat, when the run is a team's.
    fn team(&self) -> Option<&TeamSeat> {
        self.app.as_ref().and_then(|app| app.team.as_ref())
    }
}

/// A team's seat in a run made in the app (lot C7.6, pass 2): the role the
/// session is bound to, on the roster the loop froze.
pub(crate) struct TeamSeat {
    pub role: String,
    pub roster: crate::code::team::roles::Roster,
}

/// What a run made inside the app differs by. The app's process is not the
/// run's: it is not stopped by a signal, does not own a data folder's lock
/// for good, does not publish its backend as the app's, does not forget the
/// app's session, and says what it read in lines of its own, not on stdout.
pub(crate) struct AppHost {
    /// Where a stop is asked: twice stops the run at once.
    pub stops: watch::Receiver<u32>,
    /// The seat, when the run is a team's.
    pub team: Option<TeamSeat>,
    /// The runtime the app resolved for it (its bundled one, or the managed
    /// one at the pin).
    pub runtime: Option<headless::RuntimeChoice>,
    /// A key given to the run in a test, where no keychain is to be had
    /// (the gate runs under a fake HOME). Never in the app.
    #[cfg(test)]
    pub key: Option<Redacted<String>>,
}

/// What a run made in the app gave back: the lines it would have written on
/// stdout, and its exit code.
#[derive(Debug)]
pub(crate) struct AppRun {
    pub code: i32,
    pub lines: Vec<String>,
}

/// Stdout's place in the app: every line the run writes, kept.
#[derive(Clone, Default)]
struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What an invocation holds before it drives: the data folder's lock, and
/// the run's state.
struct Began {
    _lock: RunLock,
    state: RunState,
    resumed: bool,
}

/// The lock, the orphans of a crashed run, the run's state and its folder:
/// the same in the command line and in the app. `Err` is the sentence and
/// the exit code.
fn begin(args: &RunArgs, data_dir: &Path) -> Result<Began, (String, i32)> {
    let lock = RunLock::acquire(data_dir).map_err(|message| (message, EXIT_FAILED))?;
    reap_orphans(data_dir);
    let (state, resumed) =
        prepare_state(args, data_dir).map_err(|message| (message, EXIT_USAGE))?;
    // A resumed run names its folder in its state, not on the command line.
    headless::checked_data_dir(data_dir, Some(&state.dir))
        .map_err(|message| (message, EXIT_USAGE))?;
    Ok(Began {
        _lock: lock,
        state,
        resumed,
    })
}

pub(super) async fn run(args: RunArgs, env_key: Option<Redacted<String>>) -> i32 {
    // An external engine is driven through ACP (lot C4.3).
    if args.engine != Engine::Hermes {
        return super::engine_run::run(args, env_key).await;
    }
    let Some(data_dir) = args.data_dir.clone().or_else(default_data_dir) else {
        eprintln!("The app's data folder cannot be found here; pass --data-dir.");
        return EXIT_USAGE;
    };
    // Resolved before anything is made in it, and refused where the agent
    // can write (the jail's roots, the working folder).
    let data_dir = match headless::checked_data_dir(&data_dir, args.dir.as_deref()) {
        Ok(data_dir) => data_dir,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    let prompt = match read_prompt(&args.prompt) {
        Ok(prompt) => prompt,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    let stops = listen_for_stops();
    let began = match begin(&args, &data_dir) {
        Ok(began) => began,
        Err((message, code)) => {
            eprintln!("{message}");
            return code;
        }
    };
    let Began {
        _lock,
        state,
        resumed,
    } = began;
    execute(
        super::sink::Out,
        &args,
        env_key,
        &prompt,
        &data_dir,
        (state, resumed),
        stops,
        None,
    )
    .await
}

/// One invocation of `subrosa-code run` made inside the app's process, the
/// code of [`run`] itself (lot C7.6, pass 2): the same backend, proxy,
/// runtime, jail, guard and budget, the same events, read from the lines
/// they would have written. `args` is what the command line would have been
/// given (`args::parse`), `prompt` what it would have read.
///
/// # Errors
///
/// The sentence of what stopped the run before it began (the folder is not
/// admissible, another run holds the data folder, the state cannot be
/// read): nothing was started, nothing was billed.
pub(crate) async fn run_in_app(
    args: RunArgs,
    prompt: String,
    data_dir: PathBuf,
    host: AppHost,
) -> Result<AppRun, String> {
    if args.engine != Engine::Hermes {
        return Err("A team's turn runs on the agent runtime of the app.".into());
    }
    let data_dir = headless::checked_data_dir(&data_dir, args.dir.as_deref())?;
    if prompt.trim().is_empty() {
        return Err("The prompt is empty.".into());
    }
    let began = begin(&args, &data_dir).map_err(|(message, _)| message)?;
    let Began {
        _lock,
        state,
        resumed,
    } = began;
    let capture = Capture::default();
    let stops = host.stops.clone();
    #[cfg(test)]
    let env_key = host.key.clone();
    #[cfg(not(test))]
    let env_key = None;
    let code = execute(
        capture.clone(),
        &args,
        env_key,
        &prompt,
        &data_dir,
        (state, resumed),
        stops,
        Some(host),
    )
    .await;
    let bytes = capture
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let lines = String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::to_string)
        .collect();
    Ok(AppRun { code, lines })
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn execute<W: Write>(
    out: W,
    args: &RunArgs,
    env_key: Option<Redacted<String>>,
    prompt: &str,
    data_dir: &Path,
    (state, resumed): (RunState, bool),
    stops: watch::Receiver<u32>,
    app: Option<AppHost>,
) -> i32 {
    let turn_running = Arc::new(AtomicBool::new(false));
    // A run whose key came from the keychain may sign its journal there;
    // one that took it from elsewhere never touches the keychain (ADR-0123).
    let keychain = env_key.is_none();
    let in_app = app.is_some();
    let mut ctx = Ctx {
        out: Emitter {
            lines: LineWriter::new(state.run_id.clone(), state.last_seq),
            out,
        },
        budget: BudgetMeter::new(state.budget_usd, state.spent_usd, cache_stats::snapshot()),
        state,
        session: Session::new(data_dir),
        adapter: HermesAdapter::new(),
        resumed,
        args,
        data_dir,
        turn_running: turn_running.clone(),
        timeline: None,
        guard: None,
        app,
        own_completions: None,
    };

    let finish = tokio::select! {
        finish = drive(&mut ctx, prompt, env_key, stops.clone()) => finish,
        () = stop_at_once(stops, turn_running) => {
            if let Some(event) = ctx.adapter.end_turn(TurnStatus::Interrupted) {
                ctx.out.emit(event);
            }
            Finish::interrupted("The run was stopped at once.")
        }
    };
    ctx.turn_running.store(false, Ordering::SeqCst);
    let started_a_turn = ctx.state.turns > 0 && ctx.session.runtime.is_some();
    let Ctx {
        mut out,
        mut state,
        mut session,
        mut budget,
        timeline,
        guard,
        own_completions,
        ..
    } = ctx;
    if let (Some(guard), Some(session_id)) = (&guard, &state.hermes_session_id) {
        crate::code::guard::unregister(session_id);
        for event in guard.drain() {
            out.emit(event);
        }
    }

    // The last completion is metered when its body ends, a moment before or
    // after the runtime closes the turn; one still streaming gets a short
    // while to end before the runtime is stopped.
    if started_a_turn {
        let deadline = Instant::now() + SETTLE_WAIT;
        tokio::time::sleep(Duration::from_millis(400)).await;
        while cache_stats::snapshot().open_streams > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    session.stop().await;
    // The process's session is the run's to forget only in the command line:
    // in the app it is the sidecar's, and a run's own backend was never
    // published.
    if !in_app {
        local_session::clear();
    }
    let egress_lost = session.egress_lost;
    let stats = cache_stats::snapshot();
    if let Some(usage) = budget.report(stats) {
        out.emit(usage);
    }
    // The budget's stop sentence names what the last usage billed (C1.6).
    let (finish, spent) = settle_finish(finish, &budget, stats);
    state.spent_usd = spent;
    // The turn ended on its own, and its last completion, metered after it,
    // crossed the budget: the run did reach it.
    let finish = match finish {
        Finish {
            status: RunStatus::Completed,
            ..
        } if budget.exhausted(stats) => Finish::new(
            RunStatus::BudgetExceeded,
            Some(format!(
                "The run budget of ${} was reached by the turn's last completion (spent ${:.4}); the turn had already ended with its answer.",
                dollars(budget.limit_usd()),
                state.spent_usd
            )),
        ),
        finish => finish,
    };
    // A row of the egress ledger that could not be written fails the run:
    // the ledger is the measure of what left (ADR-0127 addendum).
    let finish = if egress_lost > 0 {
        Finish::failed(format!(
            "{egress_lost} rows of the run's egress ledger could not be written; the ledger says so."
        ))
    } else {
        finish
    };
    // In the app the ledger counts every completion of the process: when it
    // counted more than the run's own proxy forwarded, what the app did
    // meanwhile is in the cost, which is then not this run's to say.
    let cost_incomplete = budget.cost_unknown(
        stats,
        own_completions
            .as_ref()
            .map(|own| own.load(Ordering::SeqCst)),
    );
    if cost_incomplete {
        eprintln!("A completion ended before the operator reported its cost, so the cost shown may be short of what was billed.");
    }

    let verdict_of = timeline
        .as_ref()
        .map(super::timeline::CliTimeline::run_timeline);
    if let Some(timeline) = timeline {
        // After the runtime stopped: what its background processes wrote
        // last is a step too.
        let status = serde_json::to_value(finish.status)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "failed".to_string());
        for event in timeline.finish(&status, round_usd(state.spent_usd)).await {
            out.emit(event);
        }
    }
    // A run in Auto: the verdict on the project's tests, taken by the app in
    // a clean tree (lot C8.1, pass 3), kept beside the run's records.
    if state.mode == RunMode::Auto {
        if let Some(run) = verdict_of {
            clean_verdict_of_run(&data_dir, &state, run).await;
        }
    }
    if let Some(reason) = finish.reason.as_deref() {
        // A bundle's replay found outside its jail is refused by its
        // caller, which says why once (finishing pass of C8.8).
        if !(args.bundle.is_some() && reason == crate::code::bundle::replay::UNJAILED) {
            eprintln!("{reason}");
        }
    }
    state.status = Some(finish.status);
    state.spent_usd = round_usd(state.spent_usd);
    let turns = state.turns;
    out.emit(CodeEvent::RunFinished {
        status: finish.status,
        reason: finish.reason,
        cost_usd: Some(state.spent_usd),
        cost_incomplete,
        turns,
        remaining: finish.remaining,
    });
    state.last_seq = out.lines.last_seq();
    if let Err(error) = state::save(&data_dir, &mut state) {
        eprintln!("The run's state could not be saved: {error}");
    }
    crate::code::provenance::close_cli_run(&data_dir, &state.run_id, keychain).await;
    match finish.status {
        RunStatus::Completed => EXIT_COMPLETED,
        RunStatus::Failed => EXIT_FAILED,
        RunStatus::BudgetExceeded => EXIT_BUDGET,
        RunStatus::Interrupted => EXIT_INTERRUPTED,
    }
}

/// The context window of `model` in the operator's catalog, read through
/// the run's backend; `None` when the catalog does not say, or cannot be
/// read in time (the runtime then gets its own minimum, never a third
/// party's answer).
pub(super) async fn model_context_length(model: &str) -> Option<i64> {
    // The generation models' type (`ModelMode::Generation`).
    let models = tokio::time::timeout(Duration::from_secs(5), crate::june_api::list_models("text"))
        .await
        .ok()?
        .ok()?;
    models
        .into_iter()
        .find(|entry| entry.id == model)
        .and_then(|entry| entry.context_tokens)
}

/// Stops the backend and the runtime a crashed run left behind, if they still
/// run the executable recorded for them and nothing else owns them
/// (`carpe_diem::orphan`). Both lead their own process group.
fn reap_orphans(data_dir: &Path) {
    let dir = data_dir.join(headless::CODE_CLI_DIR);
    headless::keep_failed_marks_in(&dir);
    for record in [BACKEND_RECORD, RUNTIME_RECORD] {
        if let Some(pid) = orphan::reap_group(&dir.join(record)) {
            eprintln!("Stopped process {pid}, left running by an earlier code run.");
        }
    } // What its jail started outside the runtime's group (a `setsid`): by
      // its mark, as the app does for a runtime of an earlier run.
    let marks = dir.join(RUNTIME_MARK_RECORD);
    if let Ok(mark) = std::fs::read_to_string(&marks) {
        headless::reap_an_earlier_run(mark.trim());
        let _ = std::fs::remove_file(&marks);
    }
}

/// Everything a run started, stopped in reverse order whatever happened.
struct Session {
    backend: Option<Child>,
    proxy: Option<headless::HeadlessProxy>,
    /// The run's egress proxy (lot C4.1), closed after the runtime.
    egress: Option<crate::code::egress_proxy::RunProxy>,
    /// The app's database, where the proxy writes each row before its
    /// connection opens.
    ledger: Option<sqlx_sqlite::SqlitePool>,
    /// Rows of the run's egress ledger that could not be written.
    egress_lost: u64,
    runtime: Option<headless::HeadlessRuntime>,
    gateway: Option<Gateway>,
    /// The watch that stops the runtime's run and the backend when this
    /// process dies (`engine_run::start_watch`).
    watch: Option<Child>,
    /// The backend a run made in the app started for itself, never
    /// published (lot C7.6, pass 2): its proxy sends to it.
    own_backend: Option<local_session::LocalSession>,
    records: PathBuf,
}

impl Session {
    fn new(data_dir: &Path) -> Self {
        Self {
            backend: None,
            proxy: None,
            egress: None,
            ledger: None,
            egress_lost: 0,
            runtime: None,
            gateway: None,
            watch: None,
            own_backend: None,
            records: data_dir.join(headless::CODE_CLI_DIR),
        }
    }

    async fn stop(&mut self) {
        if let Some(gateway) = self.gateway.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), gateway.close()).await;
        }
        if let Some(mut runtime) = self.runtime.take() {
            let pid = runtime.pid();
            // A test that makes a run in this process owns its runtime for
            // the reaper's barrier (the binary's own tests are not under it).
            #[cfg(all(test, unix))]
            runtime.test_owns_its_tree();
            runtime.shutdown();
            if let Some(pid) = pid {
                orphan::forget(&self.records.join(RUNTIME_RECORD), pid);
            }
            let _ = std::fs::remove_file(self.records.join(RUNTIME_MARK_RECORD));
        }
        self.proxy = None;
        // The runtime is gone: its proxy closes every connection still open
        // and writes their last rows. A row that could not be written is
        // said in the ledger itself, and fails the run (ADR-0127 addendum).
        if let Some(egress) = self.egress.take() {
            let run_id = egress.run_id().to_string();
            let lost = tokio::task::block_in_place(|| egress.close());
            if lost > 0 {
                self.egress_lost = lost;
                if let Some(pool) = &self.ledger {
                    let row = [crate::code::egress_proxy::lost_row(&run_id, lost)];
                    let _ = crate::code::egress_proxy::LedgerSink::write(
                        &crate::code::egress_proxy::PoolLedger(pool.clone()),
                        &row,
                    )
                    .await;
                }
            }
        }
        self.stop_backend();
        // Everything is stopped: the watch's input closes, it finds nothing
        // left, and ends; it is reaped here.
        super::engine_run::end_watch(self.watch.take()).await;
    }

    fn stop_backend(&mut self) {
        if let Some(mut backend) = self.backend.take() {
            let pid = backend.id();
            headless::kill_group(pid);
            let _ = backend.kill();
            let _ = backend.wait();
            orphan::forget(&self.records.join(BACKEND_RECORD), pid);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop_backend();
        // Its input closes with it: the watch sweeps what is left and ends.
        drop(self.watch.take());
    }
}

#[allow(clippy::too_many_lines)]
async fn drive<W: Write>(
    ctx: &mut Ctx<'_, W>,
    prompt: &str,
    env_key: Option<Redacted<String>>,
    mut stops: watch::Receiver<u32>,
) -> Finish {
    let data_dir = ctx.data_dir;
    if ctx.budget.exhausted(cache_stats::snapshot()) {
        return Finish::new(
            RunStatus::BudgetExceeded,
            Some(format!(
                "The run budget of ${:.2} was already reached by earlier turns; raise it with --budget to go on.",
                ctx.state.budget_usd
            )),
        );
    }
    // Re-validated on every invocation: a folder can vanish or turn into a
    // symlink between two turns.
    let dir = match crate::hermes_working_dir::validate_working_dir_at(
        &ctx.state.dir.to_string_lossy(),
        Some(data_dir),
    ) {
        Ok(valid) => valid.path,
        Err(error) => return Finish::failed(error.message),
    };
    let jail = headless::sandbox_available();
    if ctx.state.mode == RunMode::Plan && !jail {
        return Finish::failed(
            "Plan mode keeps the folder read-only with the macOS write jail (Seatbelt), which is not available here. Run in build mode, or on a Mac.",
        );
    }
    if ctx.state.mode == RunMode::Auto && !jail {
        return Finish::failed(crate::code::auto::availability::Unavailable::NoSandbox.sentence());
    }
    if !jail {
        eprintln!("Running WITHOUT an OS sandbox: the agent can write anywhere you can.");
    }

    // The app's settings, read without an app handle: the base URL, and the
    // protected-mode switches that the guard ledger, the rendered config and
    // the chat proxy (`protected_mode::check_chat`) enforce. Without the
    // second load they all read protected mode as off.
    // The app has its own, already loaded: a run made in it never rereads
    // them from the disk under the app's feet.
    if ctx.app.is_none() {
        let config_dir = default_config_dir().unwrap_or_else(|| data_dir.to_path_buf());
        settings::load_from_config_dir(&config_dir);
        crate::protected_mode::load_from_config_dir(&config_dir);
    }
    // A bundle's replay (lot C8.8, ADR-0143) asks no model: no key, no
    // backend, the recorded answers served by its player.
    let player = ctx
        .args
        .bundle
        .as_ref()
        .and_then(|hook| hook.player.clone());
    let context_length = if let Some(hook) = ctx.args.bundle.as_ref().filter(|_| player.is_some()) {
        drop(env_key);
        hook.context_length
    } else {
        let Some((base_url, key)) = resolve_key(env_key) else {
            return Finish::failed(format!(
                "No Carpe Diem key: set {KEY_ENV}, or store a key in Sub Rosa."
            ));
        };
        // Auto's judge (lot C8.1): the run's own key and base, on the `/v1`
        // rail whatever the base names (`code::auto::judge::endpoint`).
        if ctx.state.mode == RunMode::Auto && crate::code::auto::judge::installed().is_none() {
            let judged = (
                base_url.clone(),
                Redacted::new(key.expose_str().to_string()),
            );
            crate::code::auto::judge::install(std::sync::Arc::new(
                crate::code::auto::judge::CarpeJudge::new(Box::new(move || {
                    Some((
                        judged.0.clone(),
                        Redacted::new(judged.1.expose_str().to_string()),
                    ))
                })),
            ));
        }

        // The `/v1` rail: the default `/router` rail streams no usage, and the
        // run budget would meter nothing (ADR-0124 addendum 2026-10-31). The
        // router's choice of the cheapest market is lost for this run.
        let rail = settings::catalog_base_url_of(&base_url);
        if rail != base_url {
            eprintln!("This run uses the {rail} rail, which reports what each completion cost.");
        }
        match start_backend_for(data_dir, &rail, key.expose_str(), ctx.app.is_none()).await {
            Ok((child, own)) => {
                orphan::remember(&ctx.session.records.join(BACKEND_RECORD), child.id());
                ctx.session.backend = Some(child);
                ctx.session.own_backend = own;
            }
            Err(message) => return Finish::failed(message),
        }
        drop(key);
        // The model's context window, from the operator's catalog through the
        // backend, so the runtime never asks a third party (ADR-0127 addendum).
        model_context_length(&ctx.state.model).await
    };
    // Each completion recorded (a bundle can then replay the run), or, in a
    // replay, served from the bundle.
    let recorder = player.is_none().then(|| {
        Arc::new(crate::code::bundle::record::Recorder::new(
            data_dir,
            &ctx.state.run_id,
            &dir,
        ))
    });
    let tap = match (&player, &recorder) {
        (Some(player), _) => headless::Tap::Play(player.clone()),
        (None, Some(recorder)) => headless::Tap::Record(recorder.clone()),
        (None, None) => return Finish::failed("The run's recording could not start."),
    };
    let proxy = match cli_completion_proxy(
        data_dir,
        &ctx.state.run_id,
        ctx.state.hermes_session_id.clone(),
        ctx.state.model.clone(),
        context_length,
        Some(tap),
        ctx.session.own_backend.clone(),
    )
    .await
    {
        Ok(proxy) => proxy,
        Err(error) => return Finish::failed(error.message),
    };
    if ctx.app.is_some() {
        ctx.own_completions = Some(proxy.completions.clone());
    }
    // The run's egress proxy (lot C4.1, ADR-0127), opened before the
    // runtime under the jail: its one way out. Its ledger is the app's
    // database, written before each connection opens; a database that
    // cannot be opened, or a proxy that cannot, and the run does not start.
    if jail {
        let pool = match crate::code::runs::open_pool(data_dir).await {
            Ok(pool) => pool,
            Err(error) => {
                return Finish::failed(format!(
                    "The run's egress ledger cannot be written, so the run did not start: {}",
                    error.message
                ))
            }
        };
        // Its journal mode is never changed: it is the app's file, which
        // other readers open read only (the writes try again while it is
        // busy instead, audit of C4.1).
        ctx.session.ledger = Some(pool.clone());
        let ledger: std::sync::Arc<dyn crate::code::egress_proxy::LedgerSink> =
            std::sync::Arc::new(crate::code::egress_proxy::PoolLedger(pool));
        match crate::code::egress_proxy::RunProxy::open(crate::code::egress_proxy::RunEgress {
            run_id: ctx.state.run_id.clone(),
            declared: Vec::new(),
            added: ctx.args.allow_hosts.clone(),
            pass_env: ctx.args.pass_env.clone(),
            secret_env: ctx.args.mask_env.clone(),
            ledger: Some(ledger),
        }) {
            Ok(egress) => ctx.session.egress = Some(egress),
            Err(refused) => {
                return Finish::failed(format!(
                    "The run's network filter could not open: {}.",
                    refused.0
                ))
            }
        }
    }

    // Lot C6.4: a run of the code service (`subrosa-code serve`, which
    // installs the approvals desk in its process) may wait on the phone,
    // once the person accepted a phone's key on this machine. A plain
    // `subrosa-code run` keeps its standing policy.
    let desk = crate::code::approvals::desk::installed();
    let supervised = run_supervised(desk.as_ref()).await;
    let runtime = match headless::start_runtime(HeadlessOptions {
        data_dir,
        working_dir: &dir,
        write_grant: ctx.state.mode != RunMode::Plan,
        model: &ctx.state.model,
        proxy_port: proxy.port,
        proxy_token: &proxy.token,
        offer_checks: ctx.args.approvals.offers_checks(),
        trust_folder: ctx.args.trust_folder,
        egress: ctx.session.egress.as_ref(),
        lock_checks: ctx.state.mode == RunMode::Auto,
        context_length,
        supervised,
        acp: None,
        team: ctx.team().is_some(),
        runtime: ctx.app.as_ref().and_then(|app| app.runtime.clone()),
    })
    .await
    {
        Ok(runtime) => runtime,
        Err(error) => return Finish::failed(error.message),
    };
    let team_spawn = runtime.team_spawn.clone();
    if let Some(pid) = runtime.pid() {
        orphan::remember(&ctx.session.records.join(RUNTIME_RECORD), pid);
    }
    if let Some(mark) = runtime.jail_mark() {
        let _ = std::fs::write(ctx.session.records.join(RUNTIME_MARK_RECORD), mark);
        // Its watch (C4.4 audit, M4): stops the run and backend if we die.
        match super::engine_run::start_watch(data_dir, mark, "hermes") {
            Ok(watch) => ctx.session.watch = Some(watch),
            Err(error) => {
                ctx.session.runtime = Some(runtime);
                return Finish::failed(format!(
                    "The run's watch could not start, so the run did not: {error}."
                ));
            }
        }
    }
    ctx.session.proxy = Some(proxy);
    // Auto (lot C8.1) needs the run's proxy, a trusted folder (the trust is
    // read when the runtime starts, `--trust-folder` included) and a key,
    // here as in the app: the first one missing refuses the run.
    if ctx.state.mode == RunMode::Auto {
        // Its jail locked what acts outside the run (`lock_checks` above);
        // what the lock found is the run's (its hard links, the lent
        // dependency folders' print, the files the repository tracks).
        crate::code::auto::lock::open_run_in(&ctx.state.run_id, &dir, Some(data_dir));
        crate::code::auto::lock::mark_locked(&ctx.state.run_id, runtime.sandboxed);
        if let Err(reason) =
            crate::code::auto::availability::available(&ctx.state.run_id, Some(&dir))
        {
            ctx.session.runtime = Some(runtime);
            return Finish::failed(reason.sentence_for(&ctx.state.run_id));
        }
        crate::code::auto::switched_on(&ctx.state.run_id);
    }
    let sandboxed = runtime.sandboxed;
    // A bundle's replay or resumption runs only in a jail found ON THE
    // FACT, the runtime's own report of its launch, never in one merely
    // available (lot C8.8, fourth pass, M12): a runtime that started
    // without its profile is stopped, by its exact process, before any
    // step, and nothing is replayed.
    if let Some(hook) = ctx.args.bundle.as_ref() {
        if !sandboxed {
            if let Some(run) = hook.run_id.as_deref() {
                crate::code::bundle::replay::note_unjailed(run);
            }
            ctx.session.runtime = Some(runtime);
            return Finish::failed(crate::code::bundle::replay::UNJAILED.to_string());
        }
    }
    // What a bundle of this run says of its environment (lot C8.8).
    crate::code::bundle::environment::save_facts(
        data_dir,
        &ctx.state.run_id,
        &crate::code::bundle::environment::RunFacts {
            approvals: ctx.args.approvals.word().to_string(),
            trusted: crate::code::trust::granted(&dir).is_some(),
            rules: crate::code::bundle::environment::rules_print_at(
                crate::code::rules::person_path().as_deref(),
            ),
            sandbox: if sandboxed { "seatbelt" } else { "none" }.to_string(),
            context_length,
        },
    );
    let gateway_path = runtime.gateway_path();
    let runtime_port = runtime.port;
    ctx.session.runtime = Some(runtime);
    let gateway = match Gateway::connect(runtime_port, &gateway_path).await {
        Ok(gateway) => gateway,
        Err(error) => {
            return Finish::failed(format!(
                "The agent runtime's gateway could not be reached: {error}"
            ))
        }
    };
    // The team's seat, taken before the gateway borrows the context.
    let team: Option<(String, crate::code::team::roles::Roster)> = ctx
        .team()
        .map(|seat| (seat.role.clone(), seat.roster.clone()));
    let gateway = ctx.session.gateway.insert(gateway);

    // A team's session is created on its role's model, fixed there, and
    // bound to its role before its first prompt (lot C7.6, pass 2).
    let create = match &team {
        Some((role, roster)) => match crate::code::team::guard::session_create_params(
            roster,
            role,
            &format!("Team {role} run {}", ctx.state.run_id),
            &dir,
        ) {
            Ok(params) => Some(params),
            Err(error) => return Finish::failed(error.message),
        },
        None => None,
    };
    let runtime_session =
        match open_session(gateway, &mut ctx.state, &dir, ctx.resumed, create).await {
            Ok(id) => id,
            Err(message) => return Finish::failed(message),
        };
    if let (Some((role, roster)), Some(spawn), Some(stored)) = (
        &team,
        team_spawn.as_deref(),
        ctx.state.hermes_session_id.as_deref(),
    ) {
        if let Err(error) =
            crate::code::team::guard::bind(spawn, stored, role, &ctx.state.run_id, roster)
        {
            return Finish::failed(format!(
                "The team's role could not be bound to its session, so the run did not start: {}",
                error.message
            ));
        }
    }
    if let Err(error) = state::save(data_dir, &mut ctx.state) {
        return Finish::failed(format!("The run's state could not be saved: {error}"));
    }
    // Its row and its sandbox mark, before its first tool, timeline or not
    // (lot C6.4): a run that cannot say whether it is jailed does not start.
    if let Err(error) =
        super::timeline::register(data_dir, &ctx.state, &dir, "hermes", sandboxed).await
    {
        return Finish::failed(format!(
            "The run's record could not be written, so the run did not start: {}",
            error.message
        ));
    }
    let mut timeline_error = None;
    if ctx.state.mode != RunMode::Plan {
        let spent = ctx.budget.spent_usd(cache_stats::snapshot());
        match super::timeline::attach(data_dir, &ctx.state, &dir, spent).await {
            Ok(timeline) => ctx.timeline = Some(timeline),
            Err(error) => timeline_error = Some(error),
        }
    }
    ctx.out.emit(CodeEvent::RunStarted {
        engine: Engine::Hermes,
        model: ctx.state.model.clone(),
        mode: ctx.state.mode,
        dir: dir.to_string_lossy().into_owned(),
        budget_usd: Some(ctx.state.budget_usd),
        spent_usd: ctx.resumed.then_some(round_usd(ctx.state.spent_usd)),
        resumed: ctx.resumed,
        sandboxed,
        session_id: ctx.state.hermes_session_id.clone(),
    });
    if let Some(error) = timeline_error {
        // The timeline fails open: the run goes on without its steps.
        ctx.out.emit(CodeEvent::Error {
            message: format!("The step timeline is not available: {}", error.message),
            code: Some(error.code),
            recoverable: true,
        });
    }

    // The run's guards follow the stored session (the plugin knows that
    // id), whatever the mode: a plan run has no timeline and still has them.
    if let Some(stored) = ctx.state.hermes_session_id.clone() {
        let guard = Arc::new(RunGuard::new(
            ctx.state.run_id.clone(),
            Driver::Cli,
            Some(ctx.state.budget_usd),
            ctx.state.spent_usd,
        ));
        crate::code::guard::register(&stored, guard.clone());
        ctx.guard = Some(guard);
    }
    ctx.adapter.watch_session(runtime_session.clone());
    ctx.state.turns += 1;
    // From here a first stop signal interrupts the turn instead of the run.
    ctx.turn_running.store(true, Ordering::SeqCst);
    let _ = stops.borrow_and_update();
    if let Some(guard) = &ctx.guard {
        guard.new_turn();
    }
    let begin = ctx.adapter.begin_turn(format!("turn-{}", ctx.state.turns));
    ctx.out.emit(begin);
    let text = match ctx.state.mode {
        RunMode::Plan => format!("{PLAN_PREFIX}{prompt}"),
        RunMode::Build | RunMode::Auto => prompt.to_string(),
    };
    // The person's words, from the CLI's own prompt (pass 2, D1): the only
    // source of the judge's `<person>` block, never the turn the runtime
    // delivers back.
    // A bundle's replay: the turn is the sender's, received in the bundle,
    // never the person's (C8.1); its player labels it `other`.
    if crate::code::bundle::replay::person_wrote(ctx.args.bundle.as_ref()) {
        crate::code::auto::person_said(&ctx.state.run_id, prompt, &text);
    }
    // The turn opens with the person's message (the runtime's own
    // follow-ups within it are not turns).
    if let Some(recorder) = &recorder {
        recorder.open_turn(Some(text.clone()));
    }
    if let Err(error) = gateway
        .request(
            "prompt.submit",
            json!({ "session_id": runtime_session, "text": text }),
            REQUEST_TIMEOUT,
        )
        .await
    {
        if let Some(event) = ctx.adapter.end_turn(TurnStatus::Failed) {
            ctx.out.emit(event);
        }
        return Finish::failed(error.message);
    }

    let mut trace = open_trace();
    let mut meter = tokio::time::interval(METER_EVERY);
    let mut stop_requested: Option<RunStatus> = None;
    let mut stop_deadline: Option<Instant> = None;
    let mut last_turn_status = TurnStatus::Completed;
    let mut last_error: Option<String> = None;
    // The budget's wrap-up (C1.6): when it started, and the completions
    // metered by then.
    let mut wrap_up: Option<(Instant, u64)> = None;
    // The agent's answer after the wrap-up started: what it says is left.
    let mut remaining: Option<String> = None;
    let mut loop_stopped = false;
    // The approvals the phone may answer, while the runtime waits on them
    // (lot C6.4): each the desk record the runtime's request names. And the
    // command requests the policy answers once none of them waits: the
    // runtime's `approval.respond` resolves the session's OLDEST entry, so
    // a policy answer given while a phone's entry waits would land on it.
    let mut phone_waits: Vec<String> = Vec::new();
    let mut deferred: Vec<(String, ApprovalKind, (Option<String>, String))> = Vec::new();

    while ctx.adapter.turn_open() {
        tokio::select! {
            frame = gateway.next_event() => {
                let Some(frame) = frame else {
                    let message = "The agent runtime closed its gateway in the middle of the turn.";
                    last_error = Some(message.to_string());
                    ctx.out.emit(CodeEvent::Error {
                        message: message.into(),
                        code: Some("hermes_gateway_closed".into()),
                        recoverable: false,
                    });
                    if let Some(event) = ctx.adapter.end_turn(TurnStatus::Failed) {
                        ctx.out.emit(event);
                    }
                    last_turn_status = TurnStatus::Failed;
                    break;
                };
                if let Some(file) = trace.as_mut() {
                    let _ = writeln!(file, "{frame}");
                }
                // The runtime forked this session at a compaction: its
                // continuation is the same role, or it would have none.
                if let (Some((role, roster)), Some(spawn)) = (&team, team_spawn.as_deref()) {
                    follow_continuation(&frame, &runtime_session, spawn, role, &ctx.state.run_id, roster);
                }
                if let Some(request_id) = hermes_adapter::terminal_read_request(&frame) {
                    // No window, so no terminal to read: answer at once rather
                    // than let the tool wait out its timeout.
                    if let Err(error) = gateway
                        .request(
                            "terminal.read.respond",
                            json!({ "request_id": request_id, "text": "" }),
                            REQUEST_TIMEOUT,
                        )
                        .await
                    {
                        eprintln!("terminal.read.respond failed: {}", error.message);
                    }
                }
                for event in ctx.adapter.adapt(&frame) {
                    let event = match &ctx.timeline {
                        Some(timeline) => timeline.decorate(event),
                        None => event,
                    };
                    match &event {
                        CodeEvent::TurnFinished { status, .. } => last_turn_status = *status,
                        CodeEvent::Error { message, recoverable: false, .. } => {
                            last_error = Some(message.clone());
                        }
                        CodeEvent::MessageCompleted { text, interim: false, .. }
                            if wrap_up.is_some() && !text.trim().is_empty() =>
                        {
                            remaining = Some(text.trim().to_string());
                        }
                        _ => {}
                    }
                    let request = match &event {
                        CodeEvent::ApprovalRequested {
                            request_id,
                            kind,
                            rule,
                            command,
                            description,
                            ..
                        } => Some((
                            request_id.clone(),
                            *kind,
                            (rule.clone(), command.clone().or_else(|| description.clone()).unwrap_or_default()),
                            crate::code::bundle::replay::asked_of(
                                command.as_deref(),
                                description.as_deref(),
                            ),
                        )),
                        _ => None,
                    };
                    ctx.out.emit(event);
                    if let Some((request_id, kind, rule, asked)) = request {
                        // Opened for the phone by the plugin (C6.2's desk,
                        // in this process): the runtime waits on it, and
                        // the phone or the runtime's own wait answers.
                        let phone = match (&desk, supervised, kind) {
                            (Some(pool), true, ApprovalKind::Command) => {
                                crate::code::approvals::desk::phone_record(pool, &ctx.state.run_id, &request_id).await
                            }
                            _ => false,
                        };
                        match route_approval(phone, kind, !phone_waits.is_empty()) {
                            Route::Phone => {
                                phone_waits.push(request_id);
                                continue;
                            }
                            Route::Defer => {
                                deferred.push((request_id, kind, rule));
                                continue;
                            }
                            Route::Policy => {}
                        }
                        // A replay asks the person at its terminal, never a
                        // recorded approval (lot C8.8, second pass).
                        let (wanted, by) = if ctx.args.approvals == ApprovalPolicy::Terminal {
                            let answer = tokio::task::block_in_place(|| {
                                crate::code::bundle::replay::ask_on_terminal(asked.as_deref())
                            });
                            (answer, if answer == ApprovalDecision::Deny { Resolver::Policy } else { Resolver::User })
                        } else {
                            // Any other run: the policy, then the person's
                            // gesture at the terminal (C8.1, pass 3), a
                            // refusal noted with who made it (C8.1, the
                            // finishing pass of passes 12 and 13).
                            (
                                card_decision(ctx.args, kind, &rule, &ctx.state.run_id).await,
                                Resolver::Policy,
                            )
                        };
                        let decision = answer_request(
                            gateway,
                            &runtime_session,
                            &request_id,
                            kind,
                            wanted,
                        )
                        .await;
                        if decision == ApprovalDecision::Deny {
                            if let Some(player) = &player {
                                player.note_refusal();
                            }
                        }
                        ctx.out.emit(CodeEvent::ApprovalResolved {
                            request_id,
                            decision,
                            by,
                        });
                    }
                }
                if let Some(pool) = &desk {
                    let mut still = Vec::new();
                    for record in std::mem::take(&mut phone_waits) {
                        match phone_resolution(pool, &frame, &record).await {
                            Some(event) => ctx.out.emit(event),
                            None => still.push(record),
                        }
                    }
                    phone_waits = still;
                    if phone_waits.is_empty() {
                        for (request_id, kind, rule) in std::mem::take(&mut deferred) {
                            let decision = answer_request(
                                gateway,
                                &runtime_session,
                                &request_id,
                                kind,
                                card_decision(ctx.args, kind, &rule, &ctx.state.run_id).await,
                            )
                            .await;
                            ctx.out.emit(CodeEvent::ApprovalResolved {
                                request_id,
                                decision,
                                by: Resolver::Policy,
                            });
                        }
                    }
                }
                if let Some(timeline) = ctx.timeline.as_mut() {
                    let spent = ctx.budget.spent_usd(cache_stats::snapshot());
                    for event in timeline.flush(spent).await {
                        ctx.out.emit(event);
                    }
                }
                if let Some(guard) = &ctx.guard {
                    for event in guard.drain() {
                        ctx.out.emit(event);
                    }
                    // Refused, the agent went on repeating, or on calling
                    // tools after it was told to conclude: the turn stops.
                    if stop_deadline.is_none() && guard.take_stop() {
                        if stop_requested.is_none() {
                            loop_stopped = true;
                            stop_requested = Some(RunStatus::Failed);
                        }
                        interrupt(gateway, &runtime_session).await;
                        stop_deadline = Some(Instant::now() + INTERRUPT_GRACE);
                    }
                }
            }
            _ = meter.tick() => {
                let stats = cache_stats::snapshot();
                ctx.state.spent_usd = ctx.budget.spent_usd(stats);
                if let Some(usage) = ctx.budget.report(stats) {
                    ctx.out.emit(usage);
                    // What was spent is on disk as soon as it is known: a run
                    // killed outright (-9) still resumes from it, not from
                    // what it had spent when it started.
                    ctx.state.last_seq = ctx.out.lines.last_seq();
                    if let Err(error) = state::save(data_dir, &mut ctx.state) {
                        eprintln!("The run's state could not be saved: {error}");
                    }
                }
                if stop_requested.is_none() {
                    if ctx.budget.exhausted(stats) {
                        // Not cut in the middle of a call: the agent is told
                        // to conclude, every tool is refused from now on, and
                        // the turn ends with its answer (C1.6).
                        stop_requested = Some(RunStatus::BudgetExceeded);
                        wrap_up = Some((Instant::now(), stats.turns));
                        if let Some(guard) = &ctx.guard {
                            guard.reach_budget(ctx.state.spent_usd);
                            for event in guard.drain() {
                                ctx.out.emit(event);
                            }
                        }
                        steer(gateway, &runtime_session, crate::code::guard::WRAP_UP_STEER).await;
                    } else if let Some(message) = unenforceable(&ctx.budget, stats) {
                        ctx.out.emit(CodeEvent::Error {
                            message: message.into(),
                            code: Some("budget_unenforceable".into()),
                            recoverable: false,
                        });
                        stop_requested = Some(RunStatus::Failed);
                        interrupt(gateway, &runtime_session).await;
                        stop_deadline = Some(Instant::now() + INTERRUPT_GRACE);
                    }
                }
                if let Some(guard) = &ctx.guard {
                    for event in guard.drain() {
                        ctx.out.emit(event);
                    }
                    // As above, for a refusal no frame followed.
                    if wrap_up.is_none() && stop_deadline.is_none() && guard.take_stop() {
                        if stop_requested.is_none() {
                            loop_stopped = true;
                            stop_requested = Some(RunStatus::Failed);
                        }
                        interrupt(gateway, &runtime_session).await;
                        stop_deadline = Some(Instant::now() + INTERRUPT_GRACE);
                    }
                }
                // The wrap-up has its limits: the agent goes on calling
                // tools, or takes too many completions or too long to answer.
                if let (Some((started, turns_then)), None) = (wrap_up, stop_deadline) {
                    let refused = ctx.guard.as_ref().is_some_and(|guard| guard.take_stop());
                    if wrap_up_over(refused, started.elapsed(), stats.turns.saturating_sub(turns_then)) {
                        interrupt(gateway, &runtime_session).await;
                        stop_deadline = Some(Instant::now() + INTERRUPT_GRACE);
                    }
                }
                if stop_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    if let Some(event) = ctx.adapter.end_turn(TurnStatus::Interrupted) {
                        ctx.out.emit(event);
                    }
                    last_turn_status = TurnStatus::Interrupted;
                }
            }
            () = replay_halted(player.as_deref()), if stop_requested.is_none() => {
                // A request the bundle has no answer for: the replay stops
                // there, never asking a model (lot C8.8).
                stop_requested = Some(RunStatus::Failed);
                last_error = Some("The replay has no recorded answer for the next step.".into());
                interrupt(gateway, &runtime_session).await;
                stop_deadline = Some(Instant::now() + INTERRUPT_GRACE);
            }
            changed = stops.changed(), if stop_requested.is_none() => {
                if changed.is_ok() {
                    stop_requested = Some(RunStatus::Interrupted);
                    eprintln!("Stopping the turn; press Ctrl-C again to stop at once.");
                    interrupt(gateway, &runtime_session).await;
                    stop_deadline = Some(Instant::now() + INTERRUPT_GRACE);
                }
            }
        }
    }
    ctx.turn_running.store(false, Ordering::SeqCst);
    // The turn ended on its own just as the agent was refused once too
    // often: it still kept repeating.
    if stop_requested.is_none() && ctx.guard.as_ref().is_some_and(|guard| guard.take_stop()) {
        loop_stopped = true;
        stop_requested = Some(RunStatus::Failed);
    }

    let remaining_said = remaining.is_some();
    match stop_requested {
        Some(RunStatus::BudgetExceeded) => Finish {
            status: RunStatus::BudgetExceeded,
            // Written once the last completion is metered (C1.6).
            reason: None,
            remaining,
            budget_tail: Some(wrap_up_outcome(stop_deadline.is_some(), remaining_said)),
        },
        Some(RunStatus::Interrupted) => Finish::interrupted("The run was interrupted."),
        Some(status) if loop_stopped => Finish::new(
            status,
            Some("The agent kept repeating the same action after it was refused; the turn was stopped.".into()),
        ),
        Some(status) if player.as_ref().is_some_and(|p| p.is_halted()) => Finish::new(
            status,
            Some("The replay stopped: the bundle has no recorded answer for the next step, and no model was asked.".into()),
        ),
        Some(status) => Finish::new(
            status,
            Some("The run budget cannot be enforced on this model.".into()),
        ),
        None => match last_turn_status {
            TurnStatus::Completed => Finish::new(RunStatus::Completed, None),
            TurnStatus::Interrupted => {
                Finish::interrupted("The agent runtime interrupted the turn.")
            }
            TurnStatus::Failed => {
                Finish::failed(last_error.unwrap_or_else(|| "The turn failed.".to_string()))
            }
        },
    }
}

/// Creates the run's Hermes session, or reopens it, and returns the runtime
/// session id the gateway speaks of.
async fn open_session(
    gateway: &mut Gateway,
    state: &mut RunState,
    dir: &Path,
    resumed: bool,
    create: Option<Value>,
) -> Result<String, String> {
    if let (true, Some(stored)) = (resumed, state.hermes_session_id.clone()) {
        let reopened = gateway
            .request(
                "session.resume",
                json!({ "session_id": stored, "cols": 96 }),
                REQUEST_TIMEOUT,
            )
            .await
            .map_err(|error| {
                format!("The run's session could not be reopened: {}", error.message)
            })?;
        return string_field(&reopened, &["session_id"])
            .ok_or_else(|| "The agent runtime did not reopen the run's session.".to_string());
    }
    let created = gateway
        .request(
            "session.create",
            create.unwrap_or_else(|| {
                json!({
                    "title": format!("Code run {}", state.run_id),
                    "cols": 96,
                    "model": state.model,
                    "cwd": dir.to_string_lossy(),
                })
            }),
            REQUEST_TIMEOUT,
        )
        .await
        .map_err(|error| {
            format!(
                "The agent runtime did not create a session: {}",
                error.message
            )
        })?;
    let runtime = string_field(&created, &["session_id", "id"])
        .ok_or_else(|| "The agent runtime did not create a session.".to_string())?;
    state.hermes_session_id =
        Some(string_field(&created, &["stored_session_id"]).unwrap_or_else(|| runtime.clone()));
    Ok(runtime)
}

/// The runtime forked a team's session at a compaction: its continuation is
/// bound to the same role, or it would have none (lot C7.6, pass 2).
pub(super) fn follow_continuation(
    frame: &Value,
    runtime_session: &str,
    spawn: &str,
    role: &str,
    run_id: &str,
    roster: &crate::code::team::roles::Roster,
) {
    let Some(next) = crate::code::team::guard::continuation_of(frame, runtime_session) else {
        return;
    };
    if let Err(error) = crate::code::team::guard::bind(spawn, &next, role, run_id, roster) {
        eprintln!(
            "The team's role could not follow its session: {}",
            error.message
        );
    }
}

/// Whether a run of this process may wait on the phone (lot C6.4): only in
/// a process that holds the desk (`serve`), and once its desk accepted a
/// key. A plain `run` (no desk) never does.
pub(super) async fn run_supervised(desk: Option<&sqlx_sqlite::SqlitePool>) -> bool {
    match desk {
        Some(pool) => crate::code::approvals::desk::supervisable(pool).await,
        None => false,
    }
}

/// Who answers an approval request of a run (lot C6.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// The phone: the request is exactly a desk record it may answer.
    Phone,
    /// The policy, once no phone's entry waits: a command's
    /// `approval.respond` resolves the session's oldest entry, which would
    /// be the phone's.
    Defer,
    /// The run's standing policy, now.
    Policy,
}

/// The route of a request: `phone`, the request is a record the phone may
/// answer; `phone_waiting`, a phone's entry waits in the session.
pub(super) fn route_approval(phone: bool, kind: ApprovalKind, phone_waiting: bool) -> Route {
    match (phone, kind) {
        (true, ApprovalKind::Command) => Route::Phone,
        (_, ApprovalKind::Command) if phone_waiting => Route::Defer,
        _ => Route::Policy,
    }
}

/// How an approval left to the phone ended, once it has (lot C6.4; the
/// runtime's request id is the desk record's, `desk::phone_record`): the
/// plugin's word to the card (`approval.response`, answered on the phone)
/// for this record, or the record closed by the runtime's report (the
/// phone, the expiry, or a runtime that is gone).
async fn phone_resolution(
    pool: &sqlx_sqlite::SqlitePool,
    frame: &Value,
    record: &str,
) -> Option<CodeEvent> {
    let told = frame.get("type").and_then(Value::as_str) == Some("approval.response")
        && frame.pointer("/payload/request_id").and_then(Value::as_str) == Some(record)
        && frame
            .pointer("/payload/answered_on")
            .and_then(Value::as_str)
            == Some("phone");
    let (decision, by) = if told {
        let choice = frame
            .pointer("/payload/choice")
            .and_then(Value::as_str)
            .unwrap_or("deny");
        (choice.to_string(), "phone".to_string())
    } else {
        crate::code::approvals::desk::closed_as(pool, record).await?
    };
    Some(CodeEvent::ApprovalResolved {
        request_id: record.to_string(),
        // Only `once` allows; anything else the runtime refused.
        decision: if decision == "once" {
            ApprovalDecision::Once
        } else {
            ApprovalDecision::Deny
        },
        by: if by == "phone" {
            Resolver::Phone
        } else {
            Resolver::Policy
        },
    })
}

/// Answers what the runtime waits on, by the run's standing policy.
/// What a card gets in the command line (lot C8.1, pass 3): the policy's
/// decision when it allows; else a pattern the person typed at the launch
/// (`--allow`), else the person's answer on their terminal (`y/N`),
/// refused without one. Only a command's card is asked: a question or a
/// secret keeps its own answer.
async fn card_decision(
    args: &RunArgs,
    kind: ApprovalKind,
    (rule, subject): &(Option<String>, String),
    run_id: &str,
) -> ApprovalDecision {
    if kind != ApprovalKind::Command {
        return args.approvals.decide(rule.as_deref());
    }
    let (policy, rule, subject, allow) = (
        args.approvals,
        rule.clone(),
        subject.clone(),
        args.allow.clone(),
    );
    let decided = tokio::task::spawn_blocking(move || {
        super::gesture::decide_by(
            policy,
            rule.as_deref(),
            &subject,
            &allow,
            &super::gesture::Tty,
        )
    })
    .await
    .unwrap_or((ApprovalDecision::Deny, false));
    noted(run_id, decided)
}

/// A command card's answer, a refusal noted with who made it before the
/// runtime is told (finishing pass of C8.1's passes 12 and 13): the
/// runtime words every refusal as the user's, and the plugin says one no
/// person made as such (`code::service::unattended`).
pub(super) fn noted(
    run_id: &str,
    (decision, by_person): (ApprovalDecision, bool),
) -> ApprovalDecision {
    if decision == ApprovalDecision::Deny {
        crate::code::service::unattended::note_refusal(run_id, by_person);
    }
    decision
}

/// The clean verdict of a run in Auto (lot C8.1, pass 3,
/// `code::auto::clean`), written to `<data>/code-cli/verdicts/<run>.json`
/// and said on standard error. When it failed and the run changed files
/// the clean tree kept from the base, the person's terminal is asked
/// whether to judge with them (their gesture; refused without one). With
/// `SUBROSA_CODE_DIRTY_WITNESS=1` (the measure), the same command is also
/// run where the run wrote, as the witness of what such a verdict says.
async fn clean_verdict_of_run(
    data_dir: &Path,
    state: &super::state::RunState,
    run: std::sync::Arc<crate::code::timeline::RunTimeline>,
) {
    use crate::code::auto::clean;
    let cli = data_dir.join(headless::CODE_CLI_DIR);
    let profile = crate::code::service::profile_of_run(&state.run_id)
        .unwrap_or_else(|| cli.join("hermes-sandbox.sb"));
    let work = cli.join("verdicts");
    let _ = std::fs::create_dir_all(&work);
    let (folder, run_id) = (state.dir.clone(), state.run_id.clone());
    let (profile_at, work_at) = (profile.clone(), work.clone());
    let taken = tokio::task::spawn_blocking(move || {
        let mut verdict =
            clean::of_run(&run, &profile_at, &work_at, false, clean::DEFAULT_DEADLINE);
        if verdict.offers_run_files() {
            let files = verdict.left_to_base.join(", ");
            // Pass 9: red at the start, the tests were red before the run,
            // and the files offered may change them.
            let question = if verdict.red_at_the_start() {
                crate::tr!(
                    "The project's tests were already red before this run. This run changed {files}, which may change those tests; use them to judge?",
                    files = files
                )
            } else {
                crate::tr!(
                    "The clean verdict failed. This run changed {files}; use them to judge?",
                    files = files
                )
            };
            if super::gesture::Terminal::ask(&super::gesture::Tty, &question) == Some(true) {
                // The person's answer on their terminal: their gesture.
                let gesture = crate::code::auto::authority::PersonGesture::desk_card();
                crate::code::auto::authority::judge_with_run_files(&run_id, &gesture);
                verdict = clean::of_run(&run, &profile_at, &work_at, true, clean::DEFAULT_DEADLINE);
            }
        }
        let dirty = (std::env::var("SUBROSA_CODE_DIRTY_WITNESS").as_deref() == Ok("1"))
            .then(|| clean::dirty_witness(&folder, &profile_at, &work_at, clean::DEFAULT_DEADLINE));
        (verdict, dirty)
    })
    .await;
    let Ok((verdict, dirty)) = taken else {
        eprintln!("The clean verdict could not be taken.");
        return;
    };
    let said = verdict.sentence();
    eprintln!("{said}");
    // The files whose types are not verified, and their diff (pass 6, P4).
    if let Some(diff) = verdict
        .types_not_verified
        .as_ref()
        .and_then(|types| types.diff.as_deref())
    {
        eprintln!("{}", crate::tr!("Their diff:"));
        eprintln!("{diff}");
    }
    let record = json!({"run_id": state.run_id, "clean": verdict, "dirty": dirty});
    let _ = std::fs::write(
        work.join(format!("{}.json", state.run_id)),
        serde_json::to_vec_pretty(&record).unwrap_or_default(),
    );
}

async fn answer_request(
    gateway: &mut Gateway,
    session_id: &str,
    request_id: &str,
    kind: ApprovalKind,
    approvals: ApprovalDecision,
) -> ApprovalDecision {
    let (method, params, decision) = match kind {
        ApprovalKind::Command => {
            let choice = if approvals == ApprovalDecision::Once {
                "once"
            } else {
                "deny"
            };
            (
                "approval.respond",
                json!({ "session_id": session_id, "choice": choice }),
                approvals,
            )
        }
        ApprovalKind::Clarify => (
            "clarify.respond",
            json!({ "request_id": request_id, "answer": UNATTENDED_ANSWER }),
            ApprovalDecision::Answered,
        ),
        ApprovalKind::Sudo => (
            "sudo.respond",
            json!({ "request_id": request_id, "password": "" }),
            ApprovalDecision::Deny,
        ),
        ApprovalKind::Secret => (
            "secret.respond",
            json!({ "request_id": request_id, "value": "" }),
            ApprovalDecision::Deny,
        ),
    };
    if let Err(error) = gateway.request(method, params, REQUEST_TIMEOUT).await {
        eprintln!("{method} failed: {}", error.message);
    }
    decision
}

/// How long the agent has to conclude once the budget is reached, and how
/// many completions: past either (or once it was refused
/// [`crate::code::guard::WRAP_UP_REFUSALS`] calls) the turn is stopped.
const WRAP_UP_GRACE: Duration = Duration::from_secs(180);
const WRAP_UP_COMPLETIONS: u64 = crate::code::guard::WRAP_UP_COMPLETIONS as u64;

/// Why the budget cannot be held, if it cannot: a completion came without
/// the operator's price, or without any usage at all (a rail that streams
/// none). Either stops the run at once.
pub(super) fn unenforceable(
    budget: &BudgetMeter,
    stats: cache_stats::CacheStats,
) -> Option<&'static str> {
    if budget.unpriced(stats) {
        Some("The operator reported no price for a completion of this model, so the run budget cannot be enforced; the run stops.")
    } else if budget.unmetered(stats) {
        Some("A completion came without its usage (the rail reports none), so the run budget cannot be enforced; the run stops.")
    } else {
        None
    }
}

/// How a turn that reached the budget ended, for the run's reason.
fn wrap_up_outcome(stopped: bool, concluded: bool) -> &'static str {
    if stopped {
        "the agent did not conclude in time and the turn was stopped."
    } else if concluded {
        "the agent concluded with what is left to do."
    } else {
        "the turn ended as the budget was reached."
    }
}

/// The sentence of a run the budget stopped: the cap, what was billed, how
/// the turn ended.
fn budget_sentence(limit_usd: f64, spent_usd: f64, tail: &str, estimated: bool) -> String {
    // Pass 8: a cost partly estimated (the Auto judge's, when its reply
    // carried no bill) is said "about".
    let about = if estimated { "about " } else { "" };
    format!(
        "The run budget of ${} was reached (spent {about}${:.4}); {}",
        dollars(limit_usd),
        spent_usd,
        tail
    )
}

/// The run's finish once its last completion is metered (C1.6, after C8.1's
/// pass 8: the amount passed to the stop sentence, tested at this site):
/// what the ledger at `stats` says was spent, and the sentence with it.
fn settle_finish(
    finish: Finish,
    budget: &BudgetMeter,
    stats: cache_stats::CacheStats,
) -> (Finish, f64) {
    let spent = budget.spent_usd(stats);
    (
        finish.with_budget_sentence(budget.limit_usd(), spent, budget.estimated(stats)),
        spent,
    )
}

/// A budget in dollars: cents, or more digits for a budget under a cent.
fn dollars(value: f64) -> String {
    if value > 0.0 && value < 0.01 {
        format!("{value:.4}")
    } else {
        format!("{value:.2}")
    }
}

/// Whether a wrap-up has gone on long enough to stop the turn.
fn wrap_up_over(refused: bool, elapsed: Duration, completions: u64) -> bool {
    refused || elapsed >= WRAP_UP_GRACE || completions >= WRAP_UP_COMPLETIONS
}

/// Adds `text` to what the agent reads next, without stopping its turn
/// (the runtime's `session.steer`: it lands on the next tool result).
async fn steer(gateway: &mut Gateway, session_id: &str, text: &str) {
    if let Err(error) = gateway
        .request(
            "session.steer",
            json!({ "session_id": session_id, "text": text }),
            REQUEST_TIMEOUT,
        )
        .await
    {
        eprintln!("The agent could not be told to conclude: {}", error.message);
    }
}

async fn interrupt(gateway: &mut Gateway, session_id: &str) {
    if let Err(error) = gateway
        .request(
            "session.interrupt",
            json!({ "session_id": session_id }),
            REQUEST_TIMEOUT,
        )
        .await
    {
        eprintln!("The turn could not be interrupted: {}", error.message);
    }
}

/// A new run's state, or a resumed one's with the overrides it allows.
pub(super) fn prepare_state(args: &RunArgs, data_dir: &Path) -> Result<(RunState, bool), String> {
    if let Some(run_id) = &args.resume {
        let mut state = state::load(data_dir, run_id)?;
        if let Some(dir) = &args.dir {
            let asked = canonical_dir(dir, data_dir)?;
            if asked != state.dir {
                return Err(format!(
                    "The run `{run_id}` works in {}, not {}.",
                    state.dir.display(),
                    asked.display()
                ));
            }
        }
        if let Some(model) = &args.model {
            if model != &state.model {
                return Err(format!(
                    "The run `{run_id}` runs on {}; start a new run to change the model.",
                    state.model
                ));
            }
        }
        if let Some(mode) = args.mode {
            state.mode = mode;
        }
        if let Some(budget) = args.budget_usd {
            state.budget_usd = budget;
        }
        return Ok((state, true));
    }
    let (Some(dir), Some(model), Some(budget)) = (&args.dir, &args.model, args.budget_usd) else {
        return Err("A new run needs --dir, --model and --budget.".into());
    };
    Ok((
        RunState::new(
            args.bundle
                .as_ref()
                .and_then(|hook| hook.run_id.clone())
                .unwrap_or_else(state::new_run_id),
            canonical_dir(dir, data_dir)?,
            model.clone(),
            args.mode.unwrap_or(RunMode::Build),
            budget,
        ),
        false,
    ))
}

fn canonical_dir(dir: &Path, data_dir: &Path) -> Result<PathBuf, String> {
    let absolute = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(dir)
    };
    crate::hermes_working_dir::validate_working_dir_at(&absolute.to_string_lossy(), Some(data_dir))
        .map(|valid| valid.path)
        .map_err(|error| error.message)
}

pub(super) fn read_prompt(source: &PromptSource) -> Result<String, String> {
    let text = match source {
        PromptSource::Text(text) => text.clone(),
        PromptSource::File(path) => std::fs::read_to_string(path)
            .map_err(|error| format!("{} cannot be read: {error}", path.display()))?,
        PromptSource::Stdin => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                .map_err(|error| format!("stdin cannot be read: {error}"))?;
            text
        }
    };
    if text.trim().is_empty() {
        return Err("The prompt is empty.".into());
    }
    Ok(text)
}

/// The key from the environment first (taken out of it by `main`, see
/// [`take_env_key`]; the keychain is not touched, it could prompt with no one
/// to answer), else the app's own.
pub(super) fn resolve_key(env_key: Option<Redacted<String>>) -> Option<(String, Redacted<String>)> {
    match env_key {
        Some(key) => Some((settings::file_base_url(), key)),
        None => settings::credentials(),
    }
}

/// Starts this build's `june` backend on a free port, hands it its secrets on
/// stdin, waits for `/livez`, and points this process's client at it.
pub(super) async fn start_backend(
    data_dir: &Path,
    base_url: &str,
    key: &str,
) -> Result<Child, String> {
    start_backend_for(data_dir, base_url, key, true)
        .await
        .map(|(child, _)| child)
}

/// [`start_backend`], published as the process's backend (`publish`, the
/// command line's) or kept for the run's own proxy (a team's turn in the
/// app, lot C7.6 pass 2), which is then returned.
pub(super) async fn start_backend_for(
    data_dir: &Path,
    base_url: &str,
    key: &str,
    publish: bool,
) -> Result<(Child, Option<local_session::LocalSession>), String> {
    let port = sidecar::free_port().map_err(|error| format!("No free local port: {error}"))?;
    let token = local_session::new_bearer_token();
    let mut command = sidecar::backend_program(resource_dir());
    if let Some(bin) = std::env::var_os(BACKEND_BIN_ENV).filter(|bin| !bin.is_empty()) {
        let cwd = command.get_current_dir().map(Path::to_path_buf);
        command = Command::new(bin);
        command.arg("serve");
        // Only a folder that is there: a debug build's names the source
        // tree it was built from, which another machine does not have
        // (the run then failed with ENOENT, lot C6.4's machine trial).
        if let Some(cwd) = cwd.filter(|cwd| cwd.is_dir()) {
            command.current_dir(cwd);
        }
    }
    // Nothing credential-shaped from this process's environment: the key
    // travels on the backend's stdin only, as the app's sidecar does.
    crate::child_env::scrub(&mut command);
    // The code rules are told which endpoint the process's backend is on
    // only when this one is the process's (the command line's): a backend
    // started for one turn in the app is not, and the app's own is left as it
    // is.
    if publish {
        sidecar::configure_backend(&mut command, port, base_url);
    } else {
        sidecar::configure_backend_env(&mut command, port, base_url);
    }
    // Its own process group: a Ctrl-C in the terminal reaches this process,
    // which stops the turn and then the backend, instead of killing the
    // backend under a turn that is still closing.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    let log_path = data_dir.join(headless::CODE_CLI_DIR).join("june-api.log");
    let _ = std::fs::create_dir_all(data_dir.join(headless::CODE_CLI_DIR));
    // Never stdout: it carries the run's events.
    match crate::app_paths::open_capped_log(&log_path, 4 * 1024 * 1024)
        .and_then(|out| out.try_clone().map(|err| (out, err)))
    {
        Ok((out, err)) => {
            command.stdout(Stdio::from(out)).stderr(Stdio::from(err));
        }
        Err(_) => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let mut child = sidecar::spawn_with_secrets(command, &token, key)
        .map_err(|error| format!("The local backend could not start: {error}"))?;
    let started = Instant::now();
    loop {
        if sidecar::probe(port).await {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "The local backend stopped ({status}); see {}.",
                log_path.display()
            ));
        }
        if started.elapsed() > sidecar::HEALTH_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "The local backend did not answer in time; see {}.",
                log_path.display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let session = local_session::LocalSession {
        api_url: format!("http://127.0.0.1:{port}"),
        bearer_token: crate::redacted::Redacted::new(token),
        user_id: sidecar::LOCAL_USER_ID.to_string(),
    };
    if publish {
        local_session::publish(session);
        Ok((child, None))
    } else {
        // Never published: only the run's own proxy sends to it.
        Ok((child, Some(session)))
    }
}

/// Where a release build's `config.toml` sits next to the executable.
fn resource_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return None;
    }
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let bundle_resources = exe_dir.parent().map(|contents| contents.join("Resources"));
    match bundle_resources {
        Some(resources) if resources.join("config.toml").exists() => Some(resources),
        _ => Some(exe_dir),
    }
}

fn open_trace() -> Option<std::fs::File> {
    let path = std::env::var_os(TRACE_ENV).filter(|path| !path.is_empty())?;
    open_owner_only_append(Path::new(&path)).ok()
}

/// Opens `path` for appending, readable by its owner only: a trace holds the
/// conversation in clear. An existing file is narrowed too.
fn open_owner_only_append(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(0o600);
        let file = options.open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    options.open(path)
}

fn string_field(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    })
}

/// This build's data folder, as the app computes it (`app_paths::app_data_dir`).
#[must_use]
pub fn default_data_dir() -> Option<PathBuf> {
    let base = platform_data_base()?;
    Some(crate::app_paths::app_data_dir_for_build(
        base.join(crate::carpe_diem::branding::BUNDLE_IDENTIFIER),
        cfg!(debug_assertions),
        crate::app_paths::use_prod_data_dir(),
    ))
}

/// The app's config folder (`carpe-diem.json`), which the app does not split
/// by build.
pub(super) fn default_config_dir() -> Option<PathBuf> {
    if let Some(dir) = CONFIG_DIR.get() {
        return Some(dir.clone());
    }
    let base = if cfg!(any(target_os = "macos", windows)) {
        platform_data_base()?
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| home().map(|home| home.join(".config")))?
    };
    Some(base.join(crate::carpe_diem::branding::BUNDLE_IDENTIFIER))
}

/// The configuration folder a service set for its runs (lot C6.4).
static CONFIG_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(super) fn use_config_dir(dir: &Path) {
    let _ = CONFIG_DIR.set(dir.to_path_buf());
}

pub(super) fn platform_data_base_of() -> Option<PathBuf> {
    platform_data_base()
}

/// Tauri's `data_dir()`: Application Support, Roaming AppData, or the XDG
/// data folder.
fn platform_data_base() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return home().map(|home| home.join("Library").join("Application Support"));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(PathBuf::from);
    }
    std::env::var_os("XDG_DATA_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local").join("share")))
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// The run's completion proxy (lot C4.1b, fourth pass follow-up, M-1): it
/// serves the CLI's home and its conversation, both the CLI's to say,
/// never a request's; the run's secret marks are filed in that home,
/// whatever home its plugin names (`code_runtime::file_run_home`).
pub(crate) async fn cli_completion_proxy(
    data_dir: &Path,
    run_id: &str,
    session: Option<String>,
    model: String,
    context_length: Option<i64>,
    tap: Option<headless::Tap>,
    backend: Option<local_session::LocalSession>,
) -> Result<headless::HeadlessProxy, crate::domain::types::AppError> {
    let home = headless::code_hermes_home(data_dir);
    crate::hermes_bridge::code_runtime::file_run_home(run_id, &home);
    let scope = headless::RunScope {
        home: home.to_string_lossy().into_owned(),
        sessions: session.into_iter().collect(),
    };
    headless::start_backed_completion_proxy(model, context_length, Some(scope), tap, backend).await
}

/// Resolves once `player`'s replay stopped on a missing answer; never
/// without a player.
async fn replay_halted(player: Option<&crate::code::bundle::replay::Player>) {
    match player {
        Some(player) => player.halted().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
