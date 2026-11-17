//! `subrosa-code run --engine claude-code` (lot C4.3, ADR-0128 addendum):
//! one turn of Claude Code, driven through its ACP adapter.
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
use super::run::{
    default_config_dir, listen_for_stops, prepare_state, read_prompt, resolve_key, EXIT_BUDGET,
    EXIT_COMPLETED, EXIT_FAILED, EXIT_INTERRUPTED, EXIT_USAGE,
};
use super::state::{self, RunLock, RunState};
use crate::carpe_diem::{orphan, settings};
use crate::code::acp::{self, client::Connection, permission, updates::Translator, wire};
use crate::code::anthropic_passthrough as passthrough;
use crate::code::event::{
    ApprovalDecision, ApprovalKind, CodeEvent, Engine, LineWriter, Resolver, RunMode, RunStatus,
    TurnStatus,
};
use crate::code::rules::Action;
use crate::hermes_bridge::headless::{self, engine as engine_proc};
use crate::redacted::Redacted;

const ENGINE_RECORD: &str = "claude-code.pid";
const ENGINE_MARK_RECORD: &str = "claude-code.mark";
/// How long the engine gets to answer `initialize` and `session/new`.
const HANDSHAKE: Duration = Duration::from_secs(60);
/// How often the ledger is written and the usage reported.
const TICK: Duration = Duration::from_millis(500);
/// A cancelled turn's grace before the engine is stopped.
const CANCEL_GRACE: Duration = Duration::from_secs(15);
/// The most of the folder's instructions handed to the engine.
const MAX_INSTRUCTIONS: usize = 64 * 1024;

/// The writes a call may make: a step of the timeline each.
const WRITING_TOOLS: &[&str] = &["terminal", "patch", "write_file"];

struct Out {
    lines: LineWriter,
}

impl Out {
    fn emit(&mut self, event: CodeEvent) {
        crate::code::mirror::observe(self.lines.run_id(), &event);
        let line = self.lines.line(event);
        let mut stdout = std::io::stdout().lock();
        let _ = serde_json::to_writer(&mut stdout, &line);
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
    }
}

fn record_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(headless::CODE_CLI_DIR)
}

/// What an earlier engine run left running, stopped by its record and its
/// mark (as the Hermes runs' are).
fn reap_orphans(data_dir: &Path) {
    let dir = record_dir(data_dir);
    headless::keep_failed_marks_in(&dir);
    if let Some(pid) = orphan::reap_group(&dir.join(ENGINE_RECORD)) {
        eprintln!("Stopped process {pid}, left running by an earlier engine run.");
    }
    let marks = dir.join(ENGINE_MARK_RECORD);
    if let Ok(mark) = std::fs::read_to_string(&marks) {
        headless::reap_an_earlier_run(mark.trim());
        let _ = std::fs::remove_file(&marks);
    }
}

/// The folder's own instructions, for a trusted folder: Claude Code reads
/// no settings of its own (`settingSources: []`), so its `CLAUDE.md` (or
/// `AGENTS.md`) comes through the app, bounded.
fn instructions(dir: &Path) -> Option<String> {
    ["CLAUDE.md", "AGENTS.md"].iter().find_map(|name| {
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

/// The hidden subcommand of the engine's watch.
pub(super) const WATCH_COMMAND: &str = "__engine-watch";

/// Starts the watch: this binary again, outside the jail, in a process
/// group of its own (a Ctrl-C to this one never reaches it), its input a
/// pipe this process holds. It ends when that input closes, whatever ended
/// this process, after sweeping the run `mark` (`watch_main`).
fn start_watch(data_dir: &Path, mark: &str) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt as _;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg(WATCH_COMMAND)
        .arg(mark)
        .arg(data_dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    crate::child_env::closed(&mut command);
    command.spawn()
}

/// The watch's body: waits for its input to close (its parent ended, or
/// stopped its engine), then sweeps the run by its mark, as the next run
/// would (`headless::reap_an_earlier_run`, the reaper with its belt), and
/// returns its exit code. Hang-ups and interrupts are ignored: only the
/// end of its input ends it.
pub(super) fn watch_main(args: &[String]) -> i32 {
    let (Some(mark), Some(data_dir)) = (args.first(), args.get(1)) else {
        return super::run::EXIT_USAGE;
    };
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
    headless::reap_an_earlier_run(mark);
    let marks = record_dir(Path::new(data_dir)).join(ENGINE_MARK_RECORD);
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
    if args.mode == Some(RunMode::Plan) {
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
    let mut held = Held::default();
    let finish = drive(
        &mut out, state, &args, &data_dir, &dir, &prompt, env_key, stops, &mut held,
    )
    .await;
    held.stop(&data_dir).await;
    finish.finish(out, &data_dir).await
}

/// Everything a run started, stopped whatever happened.
#[derive(Default)]
struct Held {
    engine: Option<engine_proc::EngineProcess>,
    egress: Option<crate::code::egress_proxy::RunProxy>,
    pool: Option<sqlx_sqlite::SqlitePool>,
    run_id: Option<String>,
    /// The engine's home and the run whose configuration folder it made.
    config: Option<(PathBuf, String)>,
    /// The watch that sweeps the engine's run when this process ends.
    watch: Option<std::process::Child>,
    lost: u64,
}

impl Held {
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
        if let Some(mut engine) = self.engine.take() {
            let pid = engine.pid();
            engine.shutdown();
            if let Some(pid) = pid {
                orphan::forget(&record_dir(data_dir).join(ENGINE_RECORD), pid);
            }
            let _ = std::fs::remove_file(record_dir(data_dir).join(ENGINE_MARK_RECORD));
        }
        // The engine is gone: its configuration folder goes, its
        // transcripts copied out first (`acp::config`).
        if let Some((home, run_id)) = self.config.take() {
            if let Err(error) = acp::config::finish(&home, &run_id) {
                eprintln!("The engine's configuration folder could not be removed: {error}");
            }
        }
        // The engine is stopped: its watch's input closes and it sweeps
        // what the run left, then ends; it is reaped here.
        if let Some(mut watch) = self.watch.take() {
            drop(watch.stdin.take());
            let deadline = Instant::now() + Duration::from_secs(20);
            while matches!(watch.try_wait(), Ok(None)) && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        if let Some(run_id) = &self.run_id {
            passthrough::close_run(run_id).await;
        }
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

    async fn finish(mut self, mut out: Out, data_dir: &Path) -> i32 {
        let stats = passthrough::cache_stats(&self.run_id).unwrap_or_default();
        if self.lost > 0 {
            self.status = RunStatus::Failed;
            self.reason = Some(format!(
                "{} rows of the run's egress ledger could not be written; the ledger says so.",
                self.lost
            ));
        }
        // A request that offered a tool off the closed list fails the run,
        // however its turn ended (the audit's P2-B1).
        if stats.tools_refused > 0 {
            self.status = RunStatus::Failed;
            self.reason.get_or_insert_with(|| {
                "The engine offered the model a tool this run does not allow, so the run stopped."
                    .into()
            });
        }
        if self.status == RunStatus::Completed && stats.cut_for_budget > 0 {
            self.status = RunStatus::BudgetExceeded;
        }
        out.emit(CodeEvent::Usage {
            input_tokens: stats.input_tokens
                + stats.cache_read_tokens
                + stats.cache_creation_tokens,
            output_tokens: stats.output_tokens,
            cached_tokens: stats.cache_read_tokens,
            cost_usd: Some(stats.spent_usd),
            budget_usd: Some(stats.budget_usd),
            estimated: stats.ceiling_counted > 0,
        });
        let status_text = serde_json::to_value(self.status)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "failed".into());
        let mut kept = self.state.take();
        if let Some((_, timeline)) = kept.as_mut() {
            if let Some(timeline) = timeline.take() {
                for event in timeline.finish(&status_text, stats.spent_usd).await {
                    out.emit(event);
                }
            }
        }
        let turns = kept.as_ref().map_or(0, |(state, _)| state.turns);
        if let Some(reason) = &self.reason {
            eprintln!("{reason}");
        }
        eprintln!(
            "Passthrough: {} requests, {} refused, {} counted at their ceiling, ${:.6} spent of ${:.2}.",
            stats.requests, stats.refused, stats.ceiling_counted, stats.spent_usd, stats.budget_usd
        );
        out.emit(CodeEvent::RunFinished {
            status: self.status,
            reason: self.reason,
            cost_usd: Some(stats.spent_usd),
            cost_incomplete: stats.ceiling_counted > 0,
            turns,
            remaining: None,
        });
        if let Some((mut state, _)) = kept {
            state.spent_usd = (stats.spent_usd * 1_000_000.0).round() / 1_000_000.0;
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
    if !headless::sandbox_available() {
        return Finish::failed(
            &run_id,
            "An external engine runs only under the macOS sandbox, which is not available here.",
        );
    }
    let adapter = match std::env::var_os(acp::ADAPTER_ENV) {
        Some(path) if !path.is_empty() => match acp::adapter_at(Path::new(&path)) {
            Ok(adapter) => adapter,
            Err(message) => return Finish::failed(&run_id, message),
        },
        _ => {
            return Finish::failed(
                &run_id,
                format!(
                    "Claude Code's ACP adapter is not named: install {} with npm and set {} to its folder.",
                    acp::ADAPTER_PACKAGE,
                    acp::ADAPTER_ENV
                ),
            )
        }
    };
    let Some(node) = acp::node_in(
        std::env::var_os(acp::NODE_ENV).as_deref(),
        std::env::var_os("PATH").as_deref(),
    ) else {
        return Finish::failed(
            &run_id,
            format!(
                "No `node` found: install Node.js, or name it in {}.",
                acp::NODE_ENV
            ),
        );
    };
    eprintln!(
        "Engine: {} {}, Claude Code {}.",
        acp::ADAPTER_PACKAGE,
        adapter.version,
        adapter.claude_code.as_deref().unwrap_or("unknown")
    );

    // The key, read by the CLI, held by the passthrough alone.
    let config_dir = default_config_dir().unwrap_or_else(|| data_dir.to_path_buf());
    settings::load_from_config_dir(&config_dir);
    // The passthrough's lines (what it removed from a request, what it
    // refused) on stderr: the CLI has no other log.
    passthrough::log_to_stderr();
    let Some((base_url, key)) = resolve_key(env_key) else {
        return Finish::failed(
            &run_id,
            "No Carpe Diem key: set SUBROSA_DEV_API_KEY, or store a key in Sub Rosa.",
        );
    };
    let root = settings::operator_root_of(&base_url);
    let passthrough_port = match passthrough::start_with_key(&root, key) {
        Ok(port) => port,
        Err(error) => {
            return Finish::failed(&run_id, format!("The passthrough did not start: {error}."))
        }
    };
    let grant = match passthrough::open_run(passthrough::OpenRun {
        run_id: run_id.clone(),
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
    {
        Ok(grant) => grant,
        Err(refusal) => {
            return Finish::failed(
                &run_id,
                format!(
                    "The passthrough refused to open the run: {}",
                    refusal.message
                ),
            )
        }
    };
    held.run_id = Some(run_id.clone());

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
    let engine_home = engine_proc::engine_home(data_dir);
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
    if let Err(error) = acp::diagnostics::install(&engine_home) {
        return Finish::failed(
            &run_id,
            format!("The engine's home could not be prepared: {error}."),
        );
    }

    // The engine.
    // A configuration folder of its own, new, made from the app's template
    // and removed at the end: nothing a run writes there reaches the next.
    let settings_value =
        acp::settings::injected(Some(&acp::diagnostics::command(&node, &engine_home)));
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
    let env = engine_env(&grant.engine_env(), grant.max_output, &config_dir);
    // The engine's diagnostics reach its log through a pipe the CLI copies,
    // never as a file of the data folder given to it: the jail closes that
    // folder (lot C4.1b), and Node checks its standard streams at its start
    // (a `fstat` the jail refuses on a file there aborts it).
    let log = std::fs::File::create(record_dir(data_dir).join("claude-code.log")).ok();
    let stderr = std::process::Stdio::piped();
    let Some(egress) = held.egress.as_ref() else {
        return Finish::failed(&run_id, "The run's network filter is not open.");
    };
    let started = engine_proc::start_engine(
        &engine_proc::EngineOptions {
            data_dir,
            working_dir: dir,
            program: &node,
            args: vec![adapter.entry.clone().into_os_string()],
            egress,
            passthrough_port,
            env,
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
        orphan::remember(&record_dir(data_dir).join(ENGINE_RECORD), pid);
    }
    if let Some(mark) = engine.jail_mark() {
        let _ = std::fs::write(record_dir(data_dir).join(ENGINE_MARK_RECORD), mark);
        // While this process lives, its watch waits; when it dies, however
        // it dies, the watch sweeps the engine's run by its mark (the
        // audit's M3: an engine that ignores the end of its input).
        match start_watch(data_dir, mark) {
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
    let new = connection.request(
        "session/new",
        &json!({
            "cwd": dir,
            "mcpServers": [],
            "_meta": acp::settings::session_meta(&settings_value, instructions(dir).as_deref()),
        }),
    );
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
    // The mode is Sub Rosa's (the audit's M1): a folder's own settings may
    // open the session in another one, which is set back and checked, or
    // the run does not go on.
    match acp::settings::current_mode(&opened) {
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
        None => {
            return Finish::failed(
                &run_id,
                "The engine did not say which mode its session is in, so the run did not start.",
            )
        }
    }

    // The timeline (C1.2): it fails open, as the Hermes runs'.
    let timeline =
        match super::timeline::attach_engine(data_dir, &state, dir, 0.0, "claude_code").await {
            Ok(timeline) => Some(timeline),
            Err(error) => {
                eprintln!("The step timeline is not available: {}", error.message);
                None
            }
        };
    out.emit(CodeEvent::RunStarted {
        engine: Engine::ClaudeCode,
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
        translator: Translator::new(),
        timeline,
        stepped: std::collections::HashMap::new(),
        pid,
        launch,
        engine_home,
        trusted,
        approvals: 0,
    };
    let prompt_id = connection.request(
        "session/prompt",
        &json!({"sessionId": session_id, "prompt": [{"type": "text", "text": prompt}]}),
    );
    let _ = stops.borrow_and_update();
    let mut tick = tokio::time::interval(TICK);
    let mut cancelled_at: Option<Instant> = None;
    let halt = passthrough::halted(&run.state.run_id);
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
                            if let Some(why) = mode_refused(&update) {
                                connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                                break (RunStatus::Failed, Some(why));
                            }
                            run.on_update(&update).await;
                        }
                    }
                    Some(Ok(wire::Incoming::Request { id, method, params })) => {
                        if method == "session/request_permission" {
                            let answer = run.on_permission(&params).await;
                            connection.respond(&id, &answer);
                        } else {
                            connection.refuse(&id, wire::METHOD_NOT_FOUND, "Sub Rosa does not serve this method.");
                        }
                    }
                }
            }
            () = halt.notified() => {
                // The passthrough closed the run: a request offered the
                // model a tool off the closed list (the audit's P2-B1).
                connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                break (RunStatus::Failed, Some("The engine offered the model a tool this run does not allow, so the run stopped.".into()));
            }
            _ = tick.tick() => {
                held.flush_ledger().await;
                // A request that offered the model a tool off the closed
                // list: the engine is not the one this run opened.
                if passthrough::cache_stats(&run.state.run_id).is_some_and(|stats| stats.tools_refused > 0) {
                    connection.notify("session/cancel", &json!({"sessionId": run.session_id}));
                    break (RunStatus::Failed, Some("The engine offered the model a tool this run does not allow, so the run stopped.".into()));
                }
                if held.lost > 0 {
                    break (RunStatus::Failed, Some("The run's egress ledger lost rows, so the run stopped.".into()));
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
    async fn on_permission(&mut self, params: &Value) -> Value {
        self.approvals += 1;
        let input = permission::raw_input(params);
        let call_id = params
            .pointer("/toolCall/toolCallId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // The request names its tool only for a subagent's call; the
        // adapter announces every call first (`tool_call`), by its name.
        let tool = permission::tool_name(params)
            .or_else(|| self.translator.call_name(&call_id).map(str::to_string));
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .unwrap_or_else(|| PathBuf::from("/"));
        let classified = permission::classify(tool.as_deref(), &input, &self.dir, &home);
        let (action, ruled) = match classified {
            permission::Classified::Internal => (Action::Allow, None),
            permission::Classified::Refused(reason) => {
                eprintln!("Refused {}: {reason}", tool.as_deref().unwrap_or("a tool"));
                (Action::Deny, None)
            }
            permission::Classified::Ruled(call) => {
                let rules = self.judge(&call).await;
                let hooks = self.hooks(&call, &input, rules).await;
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
        if allow {
            if let Some(call) = &ruled {
                self.before_the_call(&call_id, call).await;
            }
        }
        permission::outcome(permission::pick_option(params, allow))
    }

    /// The code rules' answer (C3.1, through the trust of C3.2), off this
    /// thread: they read files.
    async fn judge(&self, call: &permission::RuledCall) -> Action {
        let ask_value = permission::ask_of(call, &self.session_id, &self.dir, &self.state.model);
        let Ok(ask) = serde_json::from_value::<crate::code::rules::Ask>(ask_value) else {
            return Action::Deny;
        };
        let root = self.dir.clone();
        let handle = tokio::runtime::Handle::current();
        let answer = tokio::task::spawn_blocking(move || {
            let facts =
                |model: &str| handle.block_on(crate::code::rules::secrets::model_facts(model));
            crate::code::rules::answer_with(&ask, Some(&root), true, &facts)
        })
        .await;
        match answer {
            Ok(answer) => {
                let action = permission::action_of(&answer);
                if action != Action::Allow {
                    if let Some(message) = answer.get("message").and_then(Value::as_str) {
                        eprintln!("Rules: {message}");
                    }
                }
                action
            }
            Err(_) => Action::Deny,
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
        if matches!(call.rules_tool, "patch" | "write_file") {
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "engine_run_tests.rs"]
mod tests;
