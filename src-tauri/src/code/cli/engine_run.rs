//! `subrosa-code run --engine claude-code|opencode` (lots C4.3 and C4.4,
//! ADR-0128 addenda): one turn of an external engine, driven through ACP.
//! Claude Code reaches its model through the passthrough (`/v1/messages`);
//! opencode through the run's completion proxy (lot C4.1b) and the run's
//! own backend, with an [`EngineGate`] of its closed lists. The rest (the
//! jail, the egress proxy, the trust, the rules, the timeline, the watch)
//! is one path for both.
//!
//! What the run is, in order, each step refusing to go on when it fails:
//! the passthrough opened on the key the CLI resolved (the engine gets the
//! run's token, never the key), the run's egress proxy and its ledger
//! (ADR-0127), the folder's trust, the timeline (C1.2), then the engine
//! under the jail. Its permission requests are judged by the code rules,
//! the trust and the project's hooks (one action, refusing first); its
//! writes are observed by the timeline, a step per call it let run.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::args::{ApprovalPolicy, RunArgs};
use super::budget::{round_usd, BudgetMeter};
use super::run::{
    default_config_dir, listen_for_stops, model_context_length, prepare_state, read_prompt,
    resolve_key, start_backend, unenforceable, BACKEND_RECORD, EXIT_BUDGET, EXIT_COMPLETED,
    EXIT_FAILED, EXIT_INTERRUPTED, EXIT_USAGE,
};
use super::state::{self, RunLock, RunState};
use crate::carpe_diem::{cache_stats, orphan, settings};
use crate::code::acp::{self, client::Connection, permission, updates::Translator, wire};
use crate::code::anthropic_passthrough as passthrough;
use crate::code::event::{
    ApprovalDecision, ApprovalKind, CodeEvent, Engine, LineWriter, Resolver, RunMode, RunStatus,
    TurnStatus,
};
use crate::code::rules::Action;
use crate::hermes_bridge::headless::{self, engine as engine_proc, EngineGate};
use crate::redacted::Redacted;

/// Which engine a run drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Flavor {
    ClaudeCode,
    Opencode,
}

impl Flavor {
    pub(super) fn of(engine: Engine) -> Option<Self> {
        match engine {
            Engine::ClaudeCode => Some(Self::ClaudeCode),
            Engine::Opencode => Some(Self::Opencode),
            Engine::Hermes => None,
        }
    }

    /// Its name: its home, its profile, its records and its log.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => engine_proc::CLAUDE_CODE,
            Self::Opencode => engine_proc::OPENCODE,
        }
    }

    fn engine(self) -> Engine {
        match self {
            Self::ClaudeCode => Engine::ClaudeCode,
            Self::Opencode => Engine::Opencode,
        }
    }

    /// Its name in the timeline's steps.
    fn timeline_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::Opencode => "opencode",
        }
    }
}

/// An engine's pid record and mark record, by its name.
fn engine_record(name: &str) -> String {
    format!("{name}.pid")
}

fn engine_mark_record(name: &str) -> String {
    format!("{name}.mark")
}
/// How long the engine gets to answer `initialize` and `session/new`.
const HANDSHAKE: Duration = Duration::from_secs(60);
/// How often the ledger is written and the usage reported.
const TICK: Duration = Duration::from_millis(500);
/// How long a permission request waits for its call's whole input
/// (opencode may ask before announcing it) before it is refused.
const INPUT_WAIT: Duration = Duration::from_secs(10);
/// A cancelled turn's grace before the engine is stopped.
const CANCEL_GRACE: Duration = Duration::from_secs(15);
/// The most of the folder's instructions handed to the engine, in
/// characters (the learned rules' card says when a line is past it, lot
/// C8.5, third pass, B1).
pub(crate) const MAX_INSTRUCTIONS: usize = 64 * 1024;
/// The folder's instruction files, the first one there read alone.
pub(crate) const INSTRUCTION_FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

/// The writes a call may make: a step of the timeline each.
const WRITING_TOOLS: &[&str] = &["terminal", "patch", "write_file"];

struct Out {
    lines: LineWriter,
}

impl Out {
    fn emit(&mut self, event: CodeEvent) {
        crate::code::mirror::observe(self.lines.run_id(), &event);
        crate::code::provenance::journal::observe(self.lines.run_id(), &event);
        let line = self.lines.line(event);
        // One buffer, one write: a line never interleaves with another.
        let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
        bytes.push(b'\n');
        let mut out = super::sink::Out;
        let _ = out.write_all(&bytes);
        let _ = out.flush();
    }
}

fn record_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(headless::CODE_CLI_DIR)
}

/// What an earlier engine run left running, of either engine, and the
/// backend an opencode run started, stopped by their records and marks
/// (as the Hermes runs' are).
fn reap_orphans(data_dir: &Path) {
    let dir = record_dir(data_dir);
    headless::keep_failed_marks_in(&dir);
    for name in engine_proc::ENGINE_NAMES {
        if let Some(pid) = orphan::reap_group(&dir.join(engine_record(name))) {
            eprintln!("Stopped process {pid}, left running by an earlier engine run.");
        }
        let marks = dir.join(engine_mark_record(name));
        if let Ok(mark) = std::fs::read_to_string(&marks) {
            headless::reap_an_earlier_run(mark.trim());
            let _ = std::fs::remove_file(&marks);
        }
    }
    if let Some(pid) = orphan::reap_group(&dir.join(BACKEND_RECORD)) {
        eprintln!("Stopped process {pid}, left running by an earlier code run.");
    }
}

/// The folder's own instructions, for a trusted folder: Claude Code reads
/// no settings of its own (`settingSources: []`), so its `CLAUDE.md` (or
/// `AGENTS.md`) comes through the app, bounded.
fn instructions(dir: &Path) -> Option<String> {
    INSTRUCTION_FILES.iter().find_map(|name| {
        let text = crate::code::checks::read_small(&dir.join(name))?;
        let text: String = text.chars().take(MAX_INSTRUCTIONS).collect();
        Some(format!(
            "The project's instructions, from its {name} (the folder is trusted):\n\n{text}"
        ))
    })
}

/// The engine's environment beyond the closed list: the passthrough's grant
/// (the run's token, never the key), the switches that turn its own
/// traffic and the tools off its list off, its output limit, and its
/// configuration folder (with its shell's temp folder inside). Never a
/// name of `NEVER_PASSED` (the spawn checks it again).
pub(super) fn engine_env(
    grant: &[(&'static str, String)],
    max_output: u64,
    config_dir: &Path,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = grant
        .iter()
        .map(|(name, value)| ((*name).to_string(), value.clone()))
        .collect();
    for (name, value) in acp::settings::TRAFFIC_OFF
        .iter()
        .chain(acp::settings::TOOLS_OFF)
    {
        env.push(((*name).to_string(), (*value).to_string()));
    }
    if max_output > 0 {
        env.push((
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS".into(),
            max_output.to_string(),
        ));
    }
    env.push((
        "CLAUDE_CONFIG_DIR".into(),
        config_dir.to_string_lossy().into_owned(),
    ));
    env.push((
        "CLAUDE_CODE_TMPDIR".into(),
        config_dir.join("tmp").to_string_lossy().into_owned(),
    ));
    env.retain(|(name, _)| !acp::settings::NEVER_PASSED.contains(&name.as_str()));
    env
}

/// Why a session update stops the run, if it does: a mode other than
/// the one Sub Rosa set (`bypassPermissions` above all), wherever the
/// update names it.
pub(super) fn mode_refused(update: &Value) -> Option<String> {
    if update.get("sessionUpdate").and_then(Value::as_str) != Some("current_mode_update") {
        return None;
    }
    if acp::settings::offers_bypass(update) {
        return Some(
            "The engine switched to bypassPermissions, which Sub Rosa refuses, so the run stopped."
                .into(),
        );
    }
    match acp::settings::current_mode(update) {
        Some(acp::settings::SESSION_MODE) => None,
        other => Some(format!(
            "The engine switched its session to {} mode, which Sub Rosa did not open, so the run stopped.",
            other.unwrap_or("another").chars().take(40).collect::<String>()
        )),
    }
}

/// The runs a watch is started for: the external engines, and Hermes'
/// (`hermes.mark`, the CLI's runtime). A closed list.
pub(super) const WATCHED: &[&str] = &[
    engine_proc::CLAUDE_CODE,
    engine_proc::OPENCODE,
    "hermes",
    ACP_SESSION_WATCH,
];

/// The watch of an editor session's runtime (lot C8.7): its fourth
/// argument is the session's id, whose backend record it reaps too.
pub(super) const ACP_SESSION_WATCH: &str = "hermes-acp";

/// The hidden subcommand of the engine's watch.
pub(super) const WATCH_COMMAND: &str = "__engine-watch";

/// Starts the watch: this binary again, outside the jail, in a process
/// group of its own (a Ctrl-C to this one never reaches it), its input a
/// pipe this process holds. It ends when that input closes, whatever ended
/// this process, after sweeping the run `mark` (`watch_main`).
#[cfg(unix)]
pub(super) fn start_watch(
    data_dir: &Path,
    mark: &str,
    name: &str,
) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt as _;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg(WATCH_COMMAND)
        .arg(mark)
        .arg(data_dir)
        .arg(name)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    crate::child_env::closed(&mut command);
    command.spawn()
}

/// Windows has no process group to start the watch in, and no jail to
/// watch (an engine runs only under the macOS one): an error, never a
/// watch that would not hold (lot X1).
#[cfg(not(unix))]
pub(super) fn start_watch(
    _data_dir: &Path,
    _mark: &str,
    _name: &str,
) -> std::io::Result<std::process::Child> {
    Err(crate::hermes_bridge::process_kill::not_on_windows())
}

/// The watch of an editor session `id`'s runtime (lot C8.7).
#[cfg(unix)]
pub(super) fn start_watch_of_session(
    data_dir: &Path,
    mark: &str,
    id: &str,
) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt as _;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg(WATCH_COMMAND)
        .arg(mark)
        .arg(data_dir)
        .arg(ACP_SESSION_WATCH)
        .arg(id)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    crate::child_env::closed(&mut command);
    command.spawn()
}

/// Ends a watch whose run stopped in order: its input closes, it finds
/// nothing left, and it ends; it is reaped here (20 s at most).
pub(super) async fn end_watch(watch: Option<std::process::Child>) {
    if let Some(mut watch) = watch {
        drop(watch.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(20);
        while matches!(watch.try_wait(), Ok(None)) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// The same for an external engine's run (lot C4.4): its scope as above,
/// and `gate`, its closed lists of tools and models.
async fn cli_engine_completion_proxy(
    data_dir: &Path,
    run_id: &str,
    model: String,
    context_length: Option<i64>,
    gate: std::sync::Arc<headless::EngineGate>,
) -> Result<headless::HeadlessProxy, crate::domain::types::AppError> {
    let home = headless::code_hermes_home(data_dir);
    crate::hermes_bridge::code_runtime::file_run_home(run_id, &home);
    let scope = headless::RunScope {
        home: home.to_string_lossy().into_owned(),
        sessions: Vec::new(),
    };
    headless::start_gated_completion_proxy(None, model, context_length, Some(scope), Some(gate))
        .await
}

/// The watch's body: waits for its input to close (its parent ended, or
/// stopped its engine), then sweeps the run by its mark, as the next run
/// would (`headless::reap_an_earlier_run`, the reaper with its belt), and
/// returns its exit code. Hang-ups and interrupts are ignored: only the
/// end of its input ends it.
pub(super) fn watch_main(args: &[String]) -> i32 {
    // No watch on Windows (`start_watch`): said, and a failure (lot X1).
    #[cfg(not(unix))]
    {
        let _ = args;
        eprintln!("{}", crate::hermes_bridge::process_kill::not_on_windows());
        super::run::EXIT_FAILED
    }
    #[cfg(unix)]
    watch_body(args)
}

/// [`watch_main`] on macOS and Linux.
#[cfg(unix)]
fn watch_body(args: &[String]) -> i32 {
    let (Some(mark), Some(data_dir)) = (args.first(), args.get(1)) else {
        return super::run::EXIT_USAGE;
    };
    // The engine's name, from the closed list (an earlier CLI passed none:
    // Claude Code's).
    let name = args.get(2).map_or(engine_proc::CLAUDE_CODE, String::as_str);
    if !WATCHED.contains(&name) {
        return super::run::EXIT_USAGE;
    }
    if !mark.starts_with("jail-")
        || !mark
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return super::run::EXIT_USAGE;
    }
    // SAFETY: setting a signal's disposition to "ignore" has no other
    // effect; done before any other thread starts.
    #[allow(unsafe_code)]
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
    }
    let mut sink = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::stdin().lock(), &mut sink);
    headless::keep_failed_marks_in(&record_dir(Path::new(data_dir)));
    // An editor session's watch knows no other session's run: its sweep
    // takes its own run's orphans alone (lot C8.7, second pass).
    if name == ACP_SESSION_WATCH {
        headless::take_only_own_runs();
    }
    headless::reap_an_earlier_run(mark);
    // The run's backend, which holds the key (the audit's M4): by its
    // record, the exact pid and executable it was started as, and only once
    // launchd adopted it (its CLI is gone). A run that ended in order
    // stopped it and dropped the record before closing this watch.
    if let Some(pid) = orphan::reap_group(&record_dir(Path::new(data_dir)).join(BACKEND_RECORD)) {
        eprintln!("Stopped the backend {pid} of a code run whose CLI died.");
    }
    // An editor session's backend, by its own record (lot C8.7).
    if name == ACP_SESSION_WATCH {
        if let Some(id) = args.get(3).filter(|id| headless::acp_id_admissible(id)) {
            let record = super::acp_engine::backend_record(Path::new(data_dir), id);
            if let Some(pid) = orphan::reap_group(&record) {
                eprintln!("Stopped the backend {pid} of an editor session whose process died.");
            }
        }
    }
    let marks = record_dir(Path::new(data_dir)).join(engine_mark_record(name));
    if std::fs::read_to_string(&marks).is_ok_and(|kept| kept.trim() == mark) {
        let _ = std::fs::remove_file(&marks);
    }
    super::run::EXIT_COMPLETED
}

/// The engine run's state while it lives.
struct EngineRun<'a> {
    out: &'a mut Out,
    state: RunState,
    args: RunArgs,
    dir: PathBuf,
    session_id: String,
    translator: Translator,
    timeline: Option<super::timeline::CliTimeline>,
    /// Calls let run with a step open, by call id: their rules' tool name.
    stepped: std::collections::HashMap<String, &'static str>,
    pid: Option<u32>,
    launch: crate::hermes_bridge::jailed_run::Launch,
    engine_home: PathBuf,
    trusted: bool,
    approvals: u64,
    flavor: Flavor,
    /// opencode asks once per call and once more before a call reaches
    /// outside the folder: both are the same call, judged once.
    decided: std::collections::HashMap<String, bool>,
}

pub(super) async fn run(args: RunArgs, env_key: Option<Redacted<String>>) -> i32 {
    let Some(data_dir) = args.data_dir.clone().or_else(super::default_data_dir) else {
        eprintln!("The app's data folder cannot be found here; pass --data-dir.");
        return EXIT_USAGE;
    };
    let data_dir = match headless::checked_data_dir(&data_dir, args.dir.as_deref()) {
        Ok(data_dir) => data_dir,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    if args.resume.is_some() {
        eprintln!("An engine run cannot be resumed yet: start a new run.");
        return EXIT_USAGE;
    }
    if matches!(args.mode, Some(RunMode::Plan | RunMode::Auto)) {
        eprintln!("An engine run works in build mode only for now.");
        return EXIT_USAGE;
    }
    let prompt = match read_prompt(&args.prompt) {
        Ok(prompt) => prompt,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    let stops = listen_for_stops();
    let _lock = match RunLock::acquire(&data_dir) {
        Ok(lock) => lock,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_FAILED;
        }
    };
    reap_orphans(&data_dir);
    let (state, _) = match prepare_state(&args, &data_dir) {
        Ok(prepared) => prepared,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    let dir = state.dir.clone();
    let mut out = Out {
        lines: LineWriter::new(state.run_id.clone(), state.last_seq),
    };
    let Some(flavor) = Flavor::of(args.engine) else {
        return EXIT_USAGE;
    };
    let mut held = Held {
        flavor: Some(flavor),
        ..Held::default()
    };
    // A run whose key came from the keychain may sign its journal there;
    // one that took it from elsewhere never touches the keychain (ADR-0123).
    let keychain = env_key.is_none();
    let finish = drive(
        &mut out, state, &args, &data_dir, &dir, &prompt, env_key, stops, &mut held,
    )
    .await;
    held.stop(&data_dir).await;
    let spend = held.spend(&finish.run_id);
    let run_id = finish.run_id.clone();
    let code = finish.finish(out, &data_dir, spend).await;
    crate::code::provenance::close_cli_run(&data_dir, &run_id, keychain).await;
    code
}

/// What a run spent and what its model gates refused, whichever engine:
/// the passthrough's figures (Claude Code), or the operator's metering of
/// the run's backend and the gate's refusals (opencode).
#[derive(Debug, Default)]
struct Spend {
    input_tokens: u64,
    output_tokens: u64,
    cached_tokens: u64,
    spent_usd: f64,
    budget_usd: f64,
    /// A part of the cost is not known exactly (a ceiling counted, an
    /// answer cut, a completion without its usage).
    estimated: bool,
    tools_refused: u64,
    /// The budget stopped an answer, or was reached.
    budget_reached: bool,
    line: String,
}

/// Everything a run started, stopped whatever happened.
#[derive(Default)]
struct Held {
    flavor: Option<Flavor>,
    engine: Option<engine_proc::EngineProcess>,
    egress: Option<crate::code::egress_proxy::RunProxy>,
    pool: Option<sqlx_sqlite::SqlitePool>,
    /// The passthrough's run (Claude Code).
    run_id: Option<String>,
    /// The engine's home and the run whose configuration folder it made.
    config: Option<(PathBuf, String)>,
    /// The watch that sweeps the engine's run when this process ends.
    watch: Option<std::process::Child>,
    /// opencode: the run's backend, its completion proxy, its gate, and the
    /// meter of what the operator billed through them.
    backend: Option<std::process::Child>,
    completion: Option<headless::HeadlessProxy>,
    gate: Option<Arc<EngineGate>>,
    meter: Option<BudgetMeter>,
    budget_usd: f64,
    /// The key from the CLI's environment, taken once by whoever holds it.
    key: Option<Redacted<String>>,
    lost: u64,
}

impl Held {
    fn take_key(&mut self) -> Option<Redacted<String>> {
        self.key.take()
    }

    /// Writes what the passthrough recorded to the ledger; rows the buffer
    /// dropped are counted lost (the ledger is the gate's measure).
    async fn flush_ledger(&mut self) {
        let (rows, dropped) = crate::egress_ledger::drain();
        self.lost += dropped;
        if rows.is_empty() {
            return;
        }
        let Some(pool) = &self.pool else {
            self.lost += rows.len() as u64;
            return;
        };
        let sink = crate::code::egress_proxy::PoolLedger(pool.clone());
        if crate::code::egress_proxy::LedgerSink::write(&sink, &rows)
            .await
            .is_err()
        {
            self.lost += rows.len() as u64;
        }
    }

    async fn stop(&mut self, data_dir: &Path) {
        let name = self.flavor.map_or(engine_proc::CLAUDE_CODE, Flavor::name);
        if let Some(mut engine) = self.engine.take() {
            let pid = engine.pid();
            engine.shutdown();
            if let Some(pid) = pid {
                orphan::forget(&record_dir(data_dir).join(engine_record(name)), pid);
            }
            let _ = std::fs::remove_file(record_dir(data_dir).join(engine_mark_record(name)));
        }
        // The engine is gone: its configuration folder goes, what a resume
        // would need copied out first (`acp::config`, `acp::opencode`).
        if let Some((home, run_id)) = self.config.take() {
            let removed = match self.flavor {
                Some(Flavor::Opencode) => acp::opencode::finish(&home, &run_id),
                _ => acp::config::finish(&home, &run_id),
            };
            if let Err(error) = removed {
                eprintln!("The engine's configuration folder could not be removed: {error}");
            }
        }
        if let Some(mut backend) = self.backend.take() {
            let pid = backend.id();
            headless::kill_group(pid);
            let _ = backend.kill();
            let _ = backend.wait();
            orphan::forget(&record_dir(data_dir).join(BACKEND_RECORD), pid);
        }
        // The engine is stopped: its watch's input closes and it sweeps
        // what the run left, then ends; it is reaped here.
        end_watch(self.watch.take()).await;
        if let Some(run_id) = &self.run_id {
            passthrough::close_run(run_id).await;
        }
        // The engine is stopped: nothing more reaches its completion proxy.
        self.completion = None;
        if let Some(egress) = self.egress.take() {
            let run_id = egress.run_id().to_string();
            let lost = tokio::task::block_in_place(|| egress.close());
            if lost > 0 {
                self.lost += lost;
                crate::egress_ledger::record(crate::code::egress_proxy::lost_row(&run_id, lost));
            }
        }
        self.flush_ledger().await;
    }

    /// What the run spent, from the meter its engine uses.
    fn spend(&self, run_id: &str) -> Spend {
        if let Some(meter) = &self.meter {
            // Each completion on stderr: the run's side of the pairing with
            // the operator's usage ledger (the P4 gate's measure).
            for (n, turn) in cache_stats::kept().iter().enumerate() {
                eprintln!(
                    "Completion {}: {} input tokens ({} cached), {} output tokens, ${:.6}.",
                    n + 1,
                    turn.prompt_tokens,
                    turn.cached_tokens,
                    turn.completion_tokens,
                    turn.cost_usdc_micro as f64 / 1_000_000.0
                );
            }
            let stats = cache_stats::snapshot();
            let base = meter.report_baseline();
            return Spend {
                input_tokens: stats.prompt_tokens.saturating_sub(base.prompt_tokens),
                output_tokens: stats.completion_tokens.saturating_sub(base.completion_tokens),
                cached_tokens: stats.cached_tokens.saturating_sub(base.cached_tokens),
                spent_usd: meter.spent_usd(stats),
                budget_usd: self.budget_usd,
                estimated: meter.cost_incomplete(stats)
                    || meter.unpriced(stats)
                    || meter.unmetered(stats),
                tools_refused: self.gate.as_ref().map_or(0, |gate| gate.refused()),
                budget_reached: meter.exhausted(stats),
                line: format!(
                    "Completion proxy: {} completions, {} refused by the run's lists, ${:.6} spent of ${:.2}.",
                    stats.turns.saturating_sub(base.turns),
                    self.gate.as_ref().map_or(0, |gate| gate.refused()),
                    meter.spent_usd(stats),
                    self.budget_usd
                ),
            };
        }
        let stats = passthrough::cache_stats(run_id).unwrap_or_default();
        Spend {
            input_tokens: stats.input_tokens + stats.cache_read_tokens + stats.cache_creation_tokens,
            output_tokens: stats.output_tokens,
            cached_tokens: stats.cache_read_tokens,
            spent_usd: stats.spent_usd,
            budget_usd: stats.budget_usd,
            estimated: stats.ceiling_counted > 0,
            tools_refused: stats.tools_refused,
            budget_reached: stats.cut_for_budget > 0,
            line: format!(
                "Passthrough: {} requests, {} refused, {} counted at their ceiling, ${:.6} spent of ${:.2}.",
                stats.requests, stats.refused, stats.ceiling_counted, stats.spent_usd, stats.budget_usd
            ),
        }
    }
}

/// How the run ended.
struct Finish {
    status: RunStatus,
    reason: Option<String>,
    state: Option<(RunState, Option<super::timeline::CliTimeline>)>,
    run_id: String,
    lost: u64,
}

impl Finish {
    fn failed(run_id: &str, reason: impl Into<String>) -> Self {
        Self {
            status: RunStatus::Failed,
            reason: Some(reason.into()),
            state: None,
            run_id: run_id.to_string(),
            lost: 0,
        }
    }

    async fn finish(mut self, mut out: Out, data_dir: &Path, spend: Spend) -> i32 {
        if self.lost > 0 {
            self.status = RunStatus::Failed;
            self.reason = Some(format!(
                "{} rows of the run's egress ledger could not be written; the ledger says so.",
                self.lost
            ));
        }
        // A request that offered a tool off the closed list fails the run,
        // however its turn ended (the audit's P2-B1).
        if spend.tools_refused > 0 {
            self.status = RunStatus::Failed;
            self.reason.get_or_insert_with(|| {
                "The engine offered the model a tool this run does not allow, so the run stopped."
                    .into()
            });
        }
        if self.status == RunStatus::Completed && spend.budget_reached {
            self.status = RunStatus::BudgetExceeded;
        }
        out.emit(CodeEvent::Usage {
            input_tokens: spend.input_tokens,
            output_tokens: spend.output_tokens,
            cached_tokens: spend.cached_tokens,
            cost_usd: Some(round_usd(spend.spent_usd)),
            budget_usd: Some(spend.budget_usd),
            estimated: spend.estimated,
        });
        let status_text = serde_json::to_value(self.status)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "failed".into());
        let mut kept = self.state.take();
        if let Some((_, timeline)) = kept.as_mut() {
            if let Some(timeline) = timeline.take() {
                for event in timeline.finish(&status_text, spend.spent_usd).await {
                    out.emit(event);
                }
            }
        }
        let turns = kept.as_ref().map_or(0, |(state, _)| state.turns);
        if let Some(reason) = &self.reason {
            eprintln!("{reason}");
        }
        eprintln!("{}", spend.line);
        out.emit(CodeEvent::RunFinished {
            status: self.status,
            reason: self.reason,
            cost_usd: Some(round_usd(spend.spent_usd)),
            cost_incomplete: spend.estimated,
            turns,
            remaining: None,
        });
        if let Some((mut state, _)) = kept {
            state.spent_usd = round_usd(spend.spent_usd);
            state.status = Some(self.status);
            state.last_seq = out.lines.last_seq();
            if let Err(error) = state::save(data_dir, &mut state) {
                eprintln!("The run's state could not be saved: {error}");
            }
        }
        match self.status {
            RunStatus::Completed => EXIT_COMPLETED,
            RunStatus::BudgetExceeded => EXIT_BUDGET,
            RunStatus::Interrupted => EXIT_INTERRUPTED,
            RunStatus::Failed => EXIT_FAILED,
        }
    }
}

/// What the engine is started with, by engine.
struct Launched {
    program: PathBuf,
    args: Vec<std::ffi::OsString>,
    /// The loopback port it reaches its model on.
    model_port: u16,
    env: Vec<(String, String)>,
    /// Claude Code's session options (its injected settings).
    session_meta: Option<Value>,
}

/// Finds Claude Code's adapter and `node`, opens the passthrough with the
/// key, and its run (lot C4.3).
async fn prepare_claude(
    held: &mut Held,
    state: &RunState,
    run_id: &str,
) -> Result<(PathBuf, Vec<std::ffi::OsString>, u16, passthrough::Grant), String> {
    // Named, or found on the PATH (lot C4.5).
    let adapter = match acp::engines::adapter_dir(
        std::env::var_os(acp::ADAPTER_ENV),
        std::env::var_os("PATH").as_deref(),
    ) {
        Some(dir) => acp::adapter_at(&dir)?,
        None => {
            return Err(format!(
                "Claude Code's ACP adapter is not installed: install {} with npm, or set {} to its folder.",
                acp::ADAPTER_PACKAGE,
                acp::ADAPTER_ENV
            ))
        }
    };
    let Some(node) = acp::node_in(
        std::env::var_os(acp::NODE_ENV).as_deref(),
        std::env::var_os("PATH").as_deref(),
    ) else {
        return Err(format!(
            "No `node` found: install Node.js, or name it in {}.",
            acp::NODE_ENV
        ));
    };
    eprintln!(
        "Engine: {} {}, Claude Code {}.",
        acp::ADAPTER_PACKAGE,
        adapter.version,
        adapter.claude_code.as_deref().unwrap_or("unknown")
    );
    // The passthrough's lines (what it removed from a request, what it
    // refused) on stderr: the CLI has no other log.
    passthrough::log_to_stderr();
    let Some((base_url, key)) = resolve_key(held.take_key()) else {
        return Err(
            "No Carpe Diem key: set SUBROSA_DEV_API_KEY, or store a key in Sub Rosa.".into(),
        );
    };
    let root = settings::operator_root_of(&base_url);
    let port = passthrough::start_with_key(&root, key)
        .map_err(|error| format!("The passthrough did not start: {error}."))?;
    let grant = passthrough::open_run(passthrough::OpenRun {
        run_id: run_id.to_string(),
        model: state.model.clone(),
        small_fast_model: None,
        budget_usd: Some(state.budget_usd),
        low_balance_usd: None,
        // The closed list of tools (the audit's E1): a request that offers
        // the model any other is refused, and the run stops on it.
        tools: Some(
            acp::settings::ENGINE_TOOLS
                .iter()
                .map(|tool| (*tool).to_string())
                .collect(),
        ),
    })
    .await
    .map_err(|refusal| {
        format!(
            "The passthrough refused to open the run: {}",
            refusal.message
        )
    })?;
    held.run_id = Some(run_id.to_string());
    Ok((node, vec![adapter.entry.into_os_string()], port, grant))
}

/// Finds opencode, starts the run's backend with the key (the engine never
/// sees it) and the run's completion proxy with its gate (lot C4.4).
async fn prepare_opencode(
    held: &mut Held,
    state: &RunState,
    data_dir: &Path,
    run_id: &str,
) -> Result<(acp::opencode::Located, u16, String, acp::opencode::Limits), String> {
    let located = acp::opencode::locate(
        std::env::var_os(acp::opencode::BINARY_ENV).as_deref(),
        std::env::var_os("PATH").as_deref(),
    )?;
    // The machine's own opencode configuration would be read after the
    // app's: no run while one exists (and the jail refuses to read it).
    if let Some(refusal) = acp::opencode::managed_refusal(Path::new("/")) {
        return Err(refusal);
    }
    // A model opencode gives `apply_patch` would stop at its first request.
    if acp::opencode::offers_apply_patch(&state.model) {
        return Err(format!(
            "opencode gives {} the apply_patch tool, which Sub Rosa does not allow yet: pick another model, or another engine.",
            state.model.chars().take(80).collect::<String>()
        ));
    }
    eprintln!(
        "Engine: opencode {} ({}).",
        located
            .version
            .as_deref()
            .unwrap_or("version said at its start"),
        located.binary.display()
    );
    crate::protected_mode::load_from_config_dir(
        &default_config_dir().unwrap_or_else(|| data_dir.to_path_buf()),
    );
    let Some((base_url, key)) = resolve_key(held.take_key()) else {
        return Err(
            "No Carpe Diem key: set SUBROSA_DEV_API_KEY, or store a key in Sub Rosa.".into(),
        );
    };
    // The `/v1` rail, as a Hermes run's: the operator reports each
    // completion's cost there, which the run budget meters.
    let rail = settings::catalog_base_url_of(&base_url);
    let backend = start_backend(data_dir, &rail, key.expose_str()).await?;
    orphan::remember(&record_dir(data_dir).join(BACKEND_RECORD), backend.id());
    held.backend = Some(backend);
    drop(key);
    let limits = acp::opencode::Limits::from_window(model_context_length(&state.model).await);
    let gate = EngineGate::new(
        acp::opencode::ENGINE_TOOLS
            .iter()
            .map(|tool| (*tool).to_string())
            .collect(),
        vec![state.model.clone()],
    );
    held.gate = Some(gate.clone());
    cache_stats::keep_each();
    held.meter = Some(BudgetMeter::new(
        state.budget_usd,
        0.0,
        cache_stats::snapshot(),
    ));
    held.budget_usd = state.budget_usd;
    let proxy = cli_engine_completion_proxy(
        data_dir,
        run_id,
        state.model.clone(),
        i64::try_from(limits.context).ok(),
        gate,
    )
    .await
    .map_err(|error| error.message)?;
    let (port, token) = (proxy.port, proxy.token.clone());
    held.completion = Some(proxy);
    Ok((located, port, token, limits))
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn drive(
    out: &mut Out,
    mut state: RunState,
    args: &RunArgs,
    data_dir: &Path,
    dir: &Path,
    prompt: &str,
    env_key: Option<Redacted<String>>,
    mut stops: tokio::sync::watch::Receiver<u32>,
    held: &mut Held,
) -> Finish {
    let run_id = state.run_id.clone();
    let flavor = held.flavor.unwrap_or(Flavor::ClaudeCode);
    if !headless::sandbox_available() {
        return Finish::failed(
            &run_id,
            "An external engine runs only under the macOS sandbox, which is not available here.",
        );
    }
    // A prompt that opens with `/` would run one of opencode's commands,
    // which may name their own agent or model: refused (lot C4.4).
    if flavor == Flavor::Opencode && prompt.trim_start().starts_with('/') {
        return Finish::failed(
            &run_id,
            "A prompt for opencode cannot start with `/` (its commands are not run here): reword it.",
        );
    }
    // The key, read by the CLI, held by the passthrough or the backend
    // alone; the engine gets the run's token.
    settings::load_from_config_dir(&default_config_dir().unwrap_or_else(|| data_dir.to_path_buf()));
    held.key = env_key;
    let mut claude_grant = None;
    let mut opencode_proxy = None;
    let (program, program_args, model_port) = match flavor {
        Flavor::ClaudeCode => match prepare_claude(held, &state, &run_id).await {
            Ok((program, program_args, port, grant)) => {
                claude_grant = Some(grant);
                (program, program_args, port)
            }
            Err(message) => return Finish::failed(&run_id, message),
        },
        Flavor::Opencode => match prepare_opencode(held, &state, data_dir, &run_id).await {
            Ok((located, port, token, limits)) => {
                opencode_proxy = Some((port, token, limits));
                (located.binary, Vec::new(), port)
            }
            Err(message) => return Finish::failed(&run_id, message),
        },
    };

    // The ledger and the run's proxy (ADR-0127): no ledger, no run.
    let pool = match crate::code::runs::open_pool(data_dir).await {
        Ok(pool) => pool,
        Err(error) => {
            return Finish::failed(
                &run_id,
                format!(
                    "The run's egress ledger cannot be written, so the run did not start: {}",
                    error.message
                ),
            )
        }
    };
    held.pool = Some(pool.clone());
    let ledger: Arc<dyn crate::code::egress_proxy::LedgerSink> =
        Arc::new(crate::code::egress_proxy::PoolLedger(pool));
    match crate::code::egress_proxy::RunProxy::open(crate::code::egress_proxy::RunEgress {
        run_id: run_id.clone(),
        declared: Vec::new(),
        added: args.allow_hosts.clone(),
        pass_env: args.pass_env.clone(),
        secret_env: args.mask_env.clone(),
        ledger: Some(ledger),
    }) {
        Ok(egress) => held.egress = Some(egress),
        Err(refused) => {
            return Finish::failed(
                &run_id,
                format!("The run's network filter could not open: {}.", refused.0),
            )
        }
    }

    // The folder's trust (C3.2), in the CLI's store, beside the Hermes
    // runs': the rules (C3.1) and hooks (C3.4) read it there.
    let engine_home = engine_proc::engine_home_named(data_dir, flavor.name());
    crate::code::checks::trust::use_home(&engine_home);
    crate::code::rules::use_home(&engine_home);
    crate::code::trust::use_home(&engine_home);
    let store = crate::code::trust::store_path();
    if args.trust_folder {
        if let Some(store) = store.as_deref() {
            let status = crate::code::trust::status_with(dir, Some(store));
            if let Err(message) = crate::code::trust::decide_with(
                dir,
                store,
                &status.inventory.fingerprint,
                crate::code::trust::Choice::Trusted,
            ) {
                return Finish::failed(
                    &run_id,
                    format!("The folder cannot be trusted: {message}."),
                );
            }
        }
    }
    let status = crate::code::trust::status_with(dir, store.as_deref());
    let trusted = status.state == crate::code::trust::State::Trusted;
    if !trusted {
        return Finish::failed(
            &run_id,
            "An external engine works only in a folder you trust for now: pass --trust-folder after reading what it brings.",
        );
    }

    let mut own_port = None;
    // The engine's configuration: a folder of its own, new, made by the app
    // and removed at the end: nothing a run writes there reaches the next.
    let launched = match (flavor, claude_grant, opencode_proxy) {
        (Flavor::ClaudeCode, Some(grant), _) => {
            if let Err(error) = acp::diagnostics::install(&engine_home) {
                return Finish::failed(
                    &run_id,
                    format!("The engine's home could not be prepared: {error}."),
                );
            }
            let settings_value =
                acp::settings::injected(Some(&acp::diagnostics::command(&program, &engine_home)));
            let config_dir = match acp::config::prepare(&engine_home, &run_id, &settings_value) {
                Ok(dir) => dir,
                Err(error) => {
                    return Finish::failed(
                        &run_id,
                        format!("The engine's configuration folder could not be made: {error}."),
                    )
                }
            };
            held.config = Some((engine_home.clone(), run_id.clone()));
            Launched {
                program,
                args: program_args,
                model_port,
                env: engine_env(&grant.engine_env(), grant.max_output, &config_dir),
                session_meta: Some(acp::settings::session_meta(
                    &settings_value,
                    instructions(dir).as_deref(),
                )),
            }
        }
        (Flavor::Opencode, _, Some((port, token, limits))) => {
            // Its local server's port, picked free here and granted in its
            // jail, and a password of the run's (no other process drives it).
            let Some(server_port) = std::net::TcpListener::bind(("127.0.0.1", 0))
                .and_then(|listener| listener.local_addr())
                .ok()
                .map(|addr| addr.port())
            else {
                return Finish::failed(&run_id, "No free local port for the engine's server.");
            };
            own_port = Some(server_port);
            let folders =
                match acp::opencode::prepare(&engine_home, &run_id, instructions(dir).as_deref()) {
                    Ok(folders) => folders,
                    Err(error) => {
                        return Finish::failed(
                            &run_id,
                            format!(
                                "The engine's configuration folder could not be made: {error}."
                            ),
                        )
                    }
                };
            held.config = Some((engine_home.clone(), run_id.clone()));
            let config = acp::opencode::config(&state.model, port, &token, limits);
            let password = crate::hermes_bridge::random_token();
            Launched {
                program,
                args: acp::opencode::arguments(server_port),
                model_port,
                env: acp::opencode::engine_env(&config, &folders, &password),
                session_meta: None,
            }
        }
        _ => return Finish::failed(&run_id, "The engine could not be prepared."),
    };
    // The engine's diagnostics reach its log through a pipe the CLI copies,
    // never as a file of the data folder given to it: the jail closes that
    // folder (lot C4.1b), and Node checks its standard streams at its start
    // (a `fstat` the jail refuses on a file there aborts it).
    let log =
        std::fs::File::create(record_dir(data_dir).join(format!("{}.log", flavor.name()))).ok();
    let stderr = std::process::Stdio::piped();
    let Some(egress) = held.egress.as_ref() else {
        return Finish::failed(&run_id, "The run's network filter is not open.");
    };
    let started = engine_proc::start_engine(
        &engine_proc::EngineOptions {
            name: flavor.name(),
            data_dir,
            working_dir: dir,
            program: &launched.program,
            args: launched.args.clone(),
            egress,
            passthrough_port: launched.model_port,
            own_port,
            env: launched.env,
        },
        stderr,
    );
    let mut engine = match started {
        Ok(engine) => engine,
        Err(error) => return Finish::failed(&run_id, error.message),
    };
    if let Some(mut from) = engine.take_stderr() {
        // Drained to its end whatever happens to the log, so the engine
        // never blocks on a full pipe.
        std::thread::spawn(move || match log {
            Some(mut log) => {
                let _ = std::io::copy(&mut from, &mut log);
            }
            None => {
                let _ = std::io::copy(&mut from, &mut std::io::sink());
            }
        });
    }
    if let Some(pid) = engine.pid() {
        orphan::remember(
            &record_dir(data_dir).join(engine_record(flavor.name())),
            pid,
        );
    }
    if let Some(mark) = engine.jail_mark() {
        let _ = std::fs::write(
            record_dir(data_dir).join(engine_mark_record(flavor.name())),
            mark,
        );
        // While this process lives, its watch waits; when it dies, however
        // it dies, the watch sweeps the engine's run by its mark (the
        // audit's M3: an engine that ignores the end of its input).
        match start_watch(data_dir, mark, flavor.name()) {
            Ok(watch) => held.watch = Some(watch),
            Err(error) => {
                held.engine = Some(engine);
                return Finish::failed(
                    &run_id,
                    format!("The engine's watch could not start, so the run did not: {error}."),
                );
            }
        }
    }
    let Some((stdin, stdout)) = engine.take_pipes() else {
        held.engine = Some(engine);
        return Finish::failed(&run_id, "The engine's pipes could not be opened.");
    };
    let pid = engine.pid();
    let launch = engine.launch.clone();
    held.engine = Some(engine);
    let mut connection = Connection::start(stdin, stdout);

    // The handshake.
    let init = connection.request(
        "initialize",
        &json!({
            "protocolVersion": acp::PROTOCOL_VERSION,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            "clientInfo": {"name": "sub-rosa", "version": env!("CARGO_PKG_VERSION")},
        }),
    );
    let answer = match await_response(&mut connection, init).await {
        Ok(answer) => answer,
        Err(message) => {
            return Finish::failed(
                &run_id,
                format!("The engine did not start its session: {message}"),
            )
        }
    };
    if answer.get("protocolVersion").and_then(Value::as_u64) != Some(acp::PROTOCOL_VERSION) {
        return Finish::failed(&run_id, "The engine speaks another version of ACP.");
    }
    // opencode's version, by its own word, before anything else.
    if flavor == Flavor::Opencode {
        if let Some(refusal) = acp::opencode::agent_refusal(&answer) {
            return Finish::failed(&run_id, refusal);
        }
    }
    let mut new_params = json!({"cwd": dir, "mcpServers": []});
    if let Some(meta) = &launched.session_meta {
        new_params["_meta"] = meta.clone();
    }
    let new = connection.request("session/new", &new_params);
    let opened = match await_response(&mut connection, new).await {
        Ok(opened) => opened,
        Err(message) => {
            return Finish::failed(
                &run_id,
                format!("The engine did not open its session: {message}"),
            )
        }
    };
    // The bypass mode is refused: offered at all, the run does not go on.
    if acp::settings::offers_bypass(&opened) {
        return Finish::failed(
            &run_id,
            "The engine offered to skip its permissions (bypassPermissions), which Sub Rosa refuses, so the run stopped.",
        );
    }
    let Some(session_id) = opened
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Finish::failed(&run_id, "The engine opened no session.");
    };
    match flavor {
        // opencode's mode and model are the app's (lot C4.4): its one agent,
        // its one model, nothing else offered, or the run does not start.
        Flavor::Opencode => {
            if let Some(refusal) = acp::opencode::session_refusal(&opened, &state.model) {
                return Finish::failed(&run_id, refusal);
            }
        }
        // The mode is Sub Rosa's (the audit's M1): a folder's own settings
        // may open the session in another one, which is set back and
        // checked, or the run does not go on.
        Flavor::ClaudeCode => match acp::settings::current_mode(&opened) {
            Some(acp::settings::SESSION_MODE) => {}
            Some(other) => {
                eprintln!(
                    "The engine opened its session in {other} mode; Sub Rosa sets it back to default."
                );
                let set = connection.request(
                    "session/set_mode",
                    &json!({"sessionId": session_id, "modeId": acp::settings::SESSION_MODE}),
                );
                if let Err(message) = await_response(&mut connection, set).await {
                    return Finish::failed(
                        &run_id,
                        format!("The engine's session could not be set to the default mode ({message}), so the run did not start."),
                    );
                }
            }
            None => return Finish::failed(
                &run_id,
                "The engine did not say which mode its session is in, so the run did not start.",
            ),
        },
    }

    // The run's row and its sandbox mark first (lot C6.4): an engine runs
    // only under the macOS jail, and its mirror says so from the start.
    if let Err(error) =
        super::timeline::register(data_dir, &state, dir, flavor.timeline_name(), true).await
    {
        return Finish::failed(
            &run_id,
            format!(
                "The run's record could not be written, so the run did not start: {}",
                error.message
            ),
        );
    }
    // The timeline (C1.2): it fails open, as the Hermes runs'.
    let timeline =
        match super::timeline::attach_engine(data_dir, &state, dir, 0.0, flavor.timeline_name())
            .await
        {
            Ok(timeline) => Some(timeline),
            Err(error) => {
                eprintln!("The step timeline is not available: {}", error.message);
                None
            }
        };
    out.emit(CodeEvent::RunStarted {
        engine: flavor.engine(),
        model: state.model.clone(),
        mode: RunMode::Build,
        dir: dir.to_string_lossy().into_owned(),
        budget_usd: Some(state.budget_usd),
        spent_usd: None,
        resumed: false,
        sandboxed: true,
        session_id: Some(session_id.clone()),
    });
    state.turns += 1;
    let turn_id = format!("turn-{}", state.turns);
    out.emit(CodeEvent::TurnStarted {
        turn_id: turn_id.clone(),
    });
    let mut run = EngineRun {
        out,
        state,
        args: args.clone(),
        dir: dir.to_path_buf(),
        session_id: session_id.clone(),
        translator: match flavor {
            Flavor::ClaudeCode => Translator::new(),
            Flavor::Opencode => Translator::named_by_title(),
        },
        timeline,
        stepped: std::collections::HashMap::new(),
        pid,
        launch,
        engine_home,
        trusted,
        approvals: 0,
        flavor,
        decided: std::collections::HashMap::new(),
    };
    let prompt_id = connection.request(
        "session/prompt",
        &json!({"sessionId": session_id, "prompt": [{"type": "text", "text": prompt}]}),
    );
    let _ = stops.borrow_and_update();
    let mut tick = tokio::time::interval(TICK);
    let mut cancelled_at: Option<Instant> = None;
    // Permission requests waiting for their call's whole input (opencode).
    let mut deferred: Vec<(Value, Value, Instant)> = Vec::new();
    // The model's gate halting the run: the passthrough's (a tool off the
    // closed list, the audit's P2-B1) or the completion proxy's (a tool or
    // a model off its lists, lot C4.4).
    let mut halt: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
        match held.gate.clone() {
            Some(gate) => Box::pin(async move { gate.halted().await }),
            None => {
                let notify = passthrough::halted(&run.state.run_id);
                Box::pin(async move { notify.notified().await })
            }
        };
    let (status, reason) = loop {
        tokio::select! {
            message = connection.next() => {
                match message {
                    None => break (RunStatus::Failed, Some("The engine closed its output in the middle of the turn.".to_string())),
                    Some(Err(error)) => break (RunStatus::Failed, Some(format!("The engine wrote what is not ACP ({error:?}), so the run stopped."))),
                    Some(Ok(wire::Incoming::Response { id, outcome })) if id == prompt_id => {
                        break match outcome {
                            Ok(result) => {
                                let stop = result.get("stopReason").and_then(Value::as_str).unwrap_or("end_turn");
                                match stop {
                                    "end_turn" => (RunStatus::Completed, None),
                                    "cancelled" => (RunStatus::Interrupted, Some("The turn was stopped.".into())),
                                    "max_tokens" | "max_turn_requests" | "refusal" => (RunStatus::Completed, Some(format!("The engine ended the turn: {stop}."))),
                                    other => (RunStatus::Failed, Some(format!("The engine ended the turn: {other}."))),
                                }
                            }
                            Err(error) => (RunStatus::Failed, Some(format!("The engine's turn failed: {}", error.message))),
                        };
                    }
                    Some(Ok(wire::Incoming::Response { .. })) => {}
                    Some(Ok(wire::Incoming::Notification { method, params })) => {
                        if method == "session/update" {
                            let update = params.get("update").cloned().unwrap_or(Value::Null);
                            let refused = match flavor {
                                Flavor::ClaudeCode => mode_refused(&update),
                                Flavor::Opencode => acp::opencode::update_refusal(&update, &run.state.model),
                            };
                            if let Some(why) = refused {
                                connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                                break (RunStatus::Failed, Some(why));
                            }
                            run.on_update(&update).await;
                            // A request that waited for this call's input.
                            let ready: Vec<(Value, Value)> = {
                                let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut deferred)
                                    .into_iter()
                                    .partition(|(_, params, _)| !run.input_pending(params));
                                deferred = waiting;
                                ready.into_iter().map(|(id, params, _)| (id, params)).collect()
                            };
                            for (id, params) in ready {
                                let answer = run.on_permission(&params).await;
                                connection.respond(&id, &answer);
                            }
                        }
                    }
                    Some(Ok(wire::Incoming::Request { id, method, params })) => {
                        if method == "session/request_permission" {
                            // opencode may ask before the call's whole input
                            // is announced: the request waits for it.
                            if run.input_pending(&params) {
                                deferred.push((id, params, Instant::now()));
                                continue;
                            }
                            let answer = run.on_permission(&params).await;
                            connection.respond(&id, &answer);
                        } else {
                            connection.refuse(&id, wire::METHOD_NOT_FOUND, "Sub Rosa does not serve this method.");
                        }
                    }
                }
            }
            () = &mut halt => {
                connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                break (RunStatus::Failed, Some(match flavor {
                    Flavor::ClaudeCode => "The engine offered the model a tool this run does not allow, so the run stopped.".into(),
                    Flavor::Opencode => "The engine asked its model for a tool or a model this run does not allow, so the run stopped.".into(),
                }));
            }
            _ = tick.tick() => {
                held.flush_ledger().await;
                // A request that offered the model a tool off the closed
                // list: the engine is not the one this run opened.
                let refused = match &held.gate {
                    Some(gate) => gate.refused() > 0,
                    None => passthrough::cache_stats(&run.state.run_id).is_some_and(|stats| stats.tools_refused > 0),
                };
                if refused {
                    connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                    break (RunStatus::Failed, Some("The engine offered the model a tool this run does not allow, so the run stopped.".into()));
                }
                // opencode's budget: what the operator metered on the run's
                // backend, a stop line as for a Hermes run (ADR-0124).
                if let Some(meter) = held.meter.as_mut() {
                    let stats = cache_stats::snapshot();
                    if let Some(usage) = meter.report(stats) {
                        run.out.emit(usage);
                    }
                    if meter.exhausted(stats) {
                        connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                        break (RunStatus::BudgetExceeded, Some(format!(
                            "The run budget of ${:.2} was reached (spent ${:.4}).",
                            meter.limit_usd(),
                            meter.spent_usd(stats)
                        )));
                    }
                    if let Some(message) = unenforceable(meter, stats) {
                        connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                        break (RunStatus::Failed, Some(message.to_string()));
                    }
                }
                if held.lost > 0 {
                    break (RunStatus::Failed, Some("The run's egress ledger lost rows, so the run stopped.".into()));
                }
                // A request whose call never said its input: refused.
                let (late, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut deferred)
                    .into_iter()
                    .partition(|(_, _, at)| at.elapsed() > INPUT_WAIT);
                deferred = waiting;
                for (id, params, _) in late {
                    eprintln!("Refused a call whose input never came.");
                    connection.respond(&id, &permission::outcome(permission::pick_option(&params, false)));
                }
                if cancelled_at.is_some_and(|at| at.elapsed() > CANCEL_GRACE) {
                    break (RunStatus::Interrupted, Some("The turn did not stop in time, so the engine was stopped.".into()));
                }
            }
            changed = stops.changed() => {
                if changed.is_err() { continue; }
                let count = *stops.borrow_and_update();
                if count >= 2 {
                    break (RunStatus::Interrupted, Some("The run was stopped at once.".into()));
                }
                connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                cancelled_at.get_or_insert_with(Instant::now);
            }
        }
    };
    for event in run.translator.end_turn() {
        run.out.emit(event);
    }
    // A call left open loses its end: the timeline records what it wrote.
    let open: Vec<(String, &'static str)> = run.stepped.drain().collect();
    if let Some(timeline) = &run.timeline {
        for (call_id, tool) in open {
            timeline.end_call(&call_id, tool).await;
        }
    }
    run.flush_steps().await;
    let turn_status = match status {
        RunStatus::Completed | RunStatus::BudgetExceeded => TurnStatus::Completed,
        RunStatus::Interrupted => TurnStatus::Interrupted,
        RunStatus::Failed => TurnStatus::Failed,
    };
    run.out.emit(CodeEvent::TurnFinished {
        turn_id,
        status: turn_status,
    });
    eprintln!("Permissions asked: {}.", run.approvals);
    Finish {
        status,
        reason,
        state: Some((run.state, run.timeline)),
        run_id,
        lost: 0,
    }
}

/// The response to request `id`, answering what the engine asks in the
/// meantime with a refusal (nothing is granted before the session is).
async fn await_response(connection: &mut Connection, id: u64) -> Result<Value, String> {
    let deadline = tokio::time::Instant::now() + HANDSHAKE;
    loop {
        let message = tokio::time::timeout_at(deadline, connection.next())
            .await
            .map_err(|_| "no answer in time".to_string())?;
        match message {
            None => return Err("the engine closed its output".into()),
            Some(Err(error)) => return Err(format!("unreadable output ({error:?})")),
            Some(Ok(wire::Incoming::Response { id: got, outcome })) if got == id => {
                return outcome.map_err(|error| error.message)
            }
            Some(Ok(wire::Incoming::Request { id, method, .. })) => {
                if method == "session/request_permission" {
                    connection.respond(&id, &permission::outcome(None));
                } else {
                    connection.refuse(&id, wire::METHOD_NOT_FOUND, "Not now.");
                }
            }
            Some(Ok(_)) => {}
        }
    }
}

impl EngineRun<'_> {
    async fn on_update(&mut self, update: &Value) {
        let events = self.translator.update(update);
        let mut ended = Vec::new();
        for event in events {
            if let CodeEvent::ToolCompleted { call_id, .. } = &event {
                if let Some(tool) = self.stepped.remove(call_id) {
                    ended.push((call_id.clone(), tool));
                }
            }
            self.out.emit(event);
        }
        if let Some(timeline) = &self.timeline {
            for (call_id, tool) in &ended {
                timeline.end_call(call_id, tool).await;
            }
        }
        if !ended.is_empty() {
            self.flush_steps().await;
        }
    }

    async fn flush_steps(&mut self) {
        let spent =
            passthrough::cache_stats(&self.state.run_id).map_or(0.0, |stats| stats.spent_usd);
        if let Some(timeline) = self.timeline.as_mut() {
            for event in timeline.flush(spent).await {
                self.out.emit(event);
            }
        }
    }

    /// One permission: the rules, the hooks, one action; asked, the run's
    /// standing policy answers (no one is there); allowed, a write opens a
    /// step and an edit gets its diagnostics plan first.
    /// Whether a permission request must wait: opencode's, for a call not
    /// yet announced whole (its name and its input's required key), and not
    /// already judged.
    fn input_pending(&self, params: &Value) -> bool {
        if self.flavor != Flavor::Opencode {
            return false;
        }
        let call_id = params
            .pointer("/toolCall/toolCallId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        !self.decided.contains_key(call_id)
            && !acp::opencode::input_complete(
                self.translator.call_name(call_id),
                self.translator.call_input(call_id),
            )
    }

    async fn on_permission(&mut self, params: &Value) -> Value {
        let call_id = params
            .pointer("/toolCall/toolCallId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // opencode asks twice for a call that reaches outside the folder
        // (`external_directory`, then the tool): one call, one judgment.
        if let Some(allow) = self.decided.get(&call_id).copied() {
            return permission::outcome(permission::pick_option(params, allow));
        }
        self.approvals += 1;
        let (tool, input) = match self.flavor {
            // The request names its tool only for a subagent's call; the
            // adapter announces every call first (`tool_call`), by its name.
            Flavor::ClaudeCode => (
                permission::tool_name(params)
                    .or_else(|| self.translator.call_name(&call_id).map(str::to_string)),
                permission::raw_input(params),
            ),
            // opencode's requests carry neither the tool nor its whole input
            // (a read's is `{}`): the call as announced is judged, its input
            // the last whole one the session gave (lot C4.4). None: refused.
            Flavor::Opencode => (
                self.translator.call_name(&call_id).map(str::to_string),
                self.translator
                    .call_input(&call_id)
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
        };
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .unwrap_or_else(|| PathBuf::from("/"));
        let classified = match self.flavor {
            Flavor::ClaudeCode => permission::classify(tool.as_deref(), &input, &self.dir, &home),
            Flavor::Opencode => acp::opencode::classify(tool.as_deref(), &input, &self.dir, &home),
        };
        let run_id = self.out.lines.run_id().to_string();
        let journal = |judge: &'static str, action: Action, by: Option<&'static str>| {
            crate::code::provenance::journal::decided(
                &run_id,
                crate::code::provenance::journal::Decision {
                    judge,
                    action: action.as_str(),
                    by,
                    call_id: Some(call_id.clone()).filter(|id| !id.is_empty()),
                    rule_key: None,
                    tool: tool.clone(),
                    trusted: None,
                    auto: None,
                },
            );
        };
        let (action, ruled) = match classified {
            permission::Classified::Internal => (Action::Allow, None),
            permission::Classified::Refused(reason) => {
                eprintln!("Refused {}: {reason}", tool.as_deref().unwrap_or("a tool"));
                (Action::Deny, None)
            }
            permission::Classified::Ruled(call) => {
                let rules = self.judge(&call).await;
                let hooks = self.hooks(&call, &input, rules).await;
                // The rules' and the hooks' decisions enter the provenance
                // journal (lot C8.2, second pass, M4).
                journal("rules", rules, None);
                journal("hooks", hooks, None);
                // A path the rules may have read otherwise than the engine
                // will: asked, whatever they said.
                let doubt = if let Some(why) = &call.uncertain {
                    eprintln!("Asked: {why}");
                    Action::Ask
                } else {
                    Action::Allow
                };
                (permission::combine(&[rules, hooks, doubt]), Some(call))
            }
        };
        let allow = match action {
            Action::Allow => true,
            Action::Deny => false,
            Action::Ask => {
                let request_id = format!("perm-{}", self.approvals);
                self.out.emit(CodeEvent::ApprovalRequested {
                    request_id: request_id.clone(),
                    kind: ApprovalKind::Command,
                    command: ruled.as_ref().and_then(|call| {
                        call.command.clone().or_else(|| call.paths.first().cloned())
                    }),
                    description: params
                        .pointer("/toolCall/title")
                        .and_then(Value::as_str)
                        .map(|title| title.chars().take(500).collect()),
                    choices: vec!["once".into(), "deny".into()],
                    rule: tool.clone(),
                });
                let decision = if self.args.approvals == ApprovalPolicy::Once {
                    ApprovalDecision::Once
                } else {
                    ApprovalDecision::Deny
                };
                self.out.emit(CodeEvent::ApprovalResolved {
                    request_id,
                    decision,
                    by: Resolver::Policy,
                });
                decision == ApprovalDecision::Once
            }
        };
        // The engine's request and the answer it gets: one `permission`
        // line, whoever answered.
        let by = match (&ruled, action) {
            (None, _) => Some("classifier"),
            (Some(_), Action::Ask) => Some("policy"),
            (Some(_), _) => None,
        };
        crate::code::provenance::journal::engine_answered(
            &run_id,
            allow,
            by,
            Some(call_id.clone()),
            tool.clone(),
        );
        if allow {
            if let Some(call) = &ruled {
                self.before_the_call(&call_id, call).await;
            }
        }
        if self.flavor == Flavor::Opencode && !call_id.is_empty() {
            self.decided.insert(call_id, allow);
        }
        permission::outcome(permission::pick_option(params, allow))
    }

    /// The code rules' answer (C3.1, through the trust of C3.2), off this
    /// thread: they read files.
    async fn judge(&self, call: &permission::RuledCall) -> Action {
        let ask_value = permission::ask_of(call, &self.session_id, &self.dir, &self.state.model);
        match rules_answer(ask_value, self.dir.clone()).await {
            Some(answer) => {
                let action = permission::action_of(&answer);
                if action != Action::Allow {
                    if let Some(message) = answer.get("message").and_then(Value::as_str) {
                        eprintln!("Rules: {message}");
                    }
                }
                action
            }
            None => Action::Deny,
        }
    }

    /// The project's `PreToolUse` hooks (C3.4), run in the engine's jail,
    /// over the rules' answer.
    async fn hooks(&self, call: &permission::RuledCall, input: &Value, floor: Action) -> Action {
        let ask = crate::code::ext::hooks::RunAsk {
            session_id: self.session_id.clone(),
            lineage: Vec::new(),
            event: "PreToolUse".into(),
            tool_name: Some(call.rules_tool.to_string()),
            floor: Some(floor.as_str().to_string()),
            payload: [("tool_input".to_string(), input.clone())]
                .into_iter()
                .collect(),
        };
        let root = self.dir.clone();
        let launch = self.launch.clone();
        let answer = tokio::task::spawn_blocking(move || {
            crate::code::ext::hooks::run_answer(&ask, Some(&root), Some(&launch))
        })
        .await;
        answer.map_or(Action::Deny, |answer| permission::action_of(&answer))
    }

    /// An allowed call: the diagnostics plan of an edit, then its step.
    async fn before_the_call(&mut self, call_id: &str, call: &permission::RuledCall) {
        if self.flavor == Flavor::ClaudeCode && matches!(call.rules_tool, "patch" | "write_file") {
            if let Some(file) = call.paths.first() {
                if let Some(plan) = crate::code::checks::formatter_for(&self.dir, Path::new(file)) {
                    if acp::diagnostics::plannable(&plan, self.trusted) {
                        let _ = acp::diagnostics::write_plan(&self.engine_home, call_id, &plan);
                    }
                }
            }
        }
        if !WRITING_TOOLS.contains(&call.rules_tool) || call_id.is_empty() {
            return;
        }
        if let Some(timeline) = &self.timeline {
            if timeline
                .begin_call(
                    call_id,
                    call.rules_tool,
                    &self.session_id,
                    self.pid,
                    call.paths.clone(),
                )
                .await
            {
                self.stepped.insert(call_id.to_string(), call.rules_tool);
            }
        }
    }
}

/// The code rules' answer to one call of an engine (`ask_value`, as
/// `permission::ask_of` writes it), off this thread: they read files.
/// `None`: the question could not be read, or the answer was lost.
pub(super) async fn rules_answer(ask_value: Value, root: PathBuf) -> Option<Value> {
    let ask = serde_json::from_value::<crate::code::rules::Ask>(ask_value).ok()?;
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let facts = |model: &str| handle.block_on(crate::code::rules::secrets::model_facts(model));
        crate::code::rules::answer_with(&ask, Some(&root), true, &facts)
    })
    .await
    .ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "engine_run_tests.rs"]
mod tests;
