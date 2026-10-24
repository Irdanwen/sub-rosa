//! The step timeline of a CLI run (ADR-0124): its rows in the app's
//! database, its live record in the code service while the runtime runs, a
//! `step.recorded` line for each step, and the `steps` and `rewind`
//! subcommands that read it back and return the folder to a step.

use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sqlx_sqlite::SqlitePool;

use super::args::TimelineArgs;
use super::state::{RunLock, RunState};
use crate::code::event::{CodeEvent, EditDetail, RunMode};
use crate::code::runs::{self, NewRun, Source};
use crate::code::service;
use crate::code::timeline::{self, Attribution, RunTimeline, Store};
use crate::domain::types::AppError;

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::new("code_timeline_failed", error.to_string()))?
}

/// A run's timeline while the CLI drives it.
pub(super) struct CliTimeline {
    pool: SqlitePool,
    run: Arc<RunTimeline>,
    data_dir: Option<std::path::PathBuf>,
    session_id: Option<String>,
    /// What the run had spent when a step last took its cost.
    costed_at: f64,
}

/// How long a run waits for its folder's lock (another process's
/// maintenance holds it for the length of a `gc`).
const LOCK_PATIENCE: Duration = Duration::from_secs(15);

/// A maintenance pass over every store of the data folder; the runs this
/// process follows are never dropped.
async fn maintain(data_dir: &Path) {
    let root = timeline::store_root(data_dir);
    let _ = blocking(move || timeline::maintain(&root, &service::live_run_ids())).await;
}

/// Opens the run's row and timeline (step 0 the first time) and has the
/// code service follow the run's session. Refused while another process
/// (the app) follows the folder: the run then goes on untracked.
pub(super) async fn attach(
    data_dir: &Path,
    state: &RunState,
    dir: &Path,
    spent_usd: f64,
) -> Result<CliTimeline, AppError> {
    maintain(data_dir).await;
    let root = timeline::store_root(data_dir);
    let folder = dir.to_path_buf();
    let store = blocking(move || Store::open(&root, &folder)).await?;
    let probe = store.dir().to_path_buf();
    let held = blocking(move || timeline::lock::acquire_waiting(&probe, LOCK_PATIENCE)).await?;
    let pool = runs::open_pool(data_dir).await?;
    let mode = match state.mode {
        RunMode::Build => "build",
        RunMode::Plan => "plan",
    };
    runs::create(
        &pool,
        &NewRun {
            id: &state.run_id,
            folder: &dir.to_string_lossy(),
            session_id: state.hermes_session_id.as_deref(),
            engine: "hermes",
            mode,
            model: Some(&state.model),
            budget_usd: Some(state.budget_usd),
            source: Source::Cli,
        },
    )
    .await?;
    runs::set_status(&pool, &state.run_id, "running", None).await?;
    let steps = runs::steps(&pool, &state.run_id).await?;
    let run_id = state.run_id.clone();
    let run = Arc::new(
        blocking(move || {
            if steps.is_empty() {
                RunTimeline::start(&run_id, store)
            } else {
                RunTimeline::with_steps(&run_id, store, steps)
            }
        })
        .await?,
    );
    let holding = run.clone();
    blocking(move || holding.hold(LOCK_PATIENCE)).await?;
    drop(held);
    run.watch();
    let session_id = state.hermes_session_id.clone();
    if let Some(session) = &session_id {
        runs::set_session(&pool, &state.run_id, session).await?;
        service::register(session, run.clone());
    }
    let mut timeline = CliTimeline {
        pool,
        run,
        data_dir: Some(data_dir.to_path_buf()),
        session_id,
        costed_at: spent_usd,
    };
    // Step 0 is written, not reported: it changed nothing.
    timeline.flush(spent_usd).await;
    Ok(timeline)
}

impl CliTimeline {
    /// Adds what the timeline knows to an event: the strategy the plugin
    /// recomputed for a replacement.
    pub(super) fn decorate(&self, event: CodeEvent) -> CodeEvent {
        let CodeEvent::ToolCompleted {
            call_id,
            name,
            kind,
            ok,
            mut detail,
            summary,
            error,
            duration_ms,
        } = event
        else {
            return event;
        };
        if let Some(strategy) = self.run.strategy_for(&call_id) {
            let edit = detail.edit.get_or_insert_with(EditDetail::default);
            if edit.strategy.is_none() {
                edit.strategy = Some(strategy);
            }
        }
        CodeEvent::ToolCompleted {
            call_id,
            name,
            kind,
            ok,
            detail,
            summary,
            error,
            duration_ms,
        }
    }

    /// Writes the steps recorded since the last call and returns their
    /// `step.recorded` events. What the run spent since the last costed step
    /// goes to the first step of an engine's own.
    pub(super) async fn flush(&mut self, spent_usd: f64) -> Vec<CodeEvent> {
        let mut events = Vec::new();
        for mut step in self.run.drain() {
            if matches!(
                step.attribution,
                Attribution::Tool | Attribution::Background
            ) && step.cost_usd.is_none()
            {
                let cost = (spent_usd - self.costed_at).max(0.0);
                step.cost_usd = Some((cost * 1_000_000.0).round() / 1_000_000.0);
                self.costed_at = spent_usd;
            }
            if let Err(error) = runs::put_step(&self.pool, &self.run.run_id, &step).await {
                eprintln!("A step of the timeline was not saved: {}", error.message);
            }
            if step.attribution != Attribution::Start {
                events.push(CodeEvent::StepRecorded {
                    step_id: step.step_id(),
                    call_id: step.tool_call_id.clone(),
                    files: step.files.clone(),
                    attribution: Some(step.attribution.as_str().to_string()),
                });
            }
        }
        events
    }

    /// The end of an invocation: what background processes wrote after the
    /// last call is recorded, the service lets go of the session, and the
    /// run's row says how it ended.
    pub(super) async fn finish(mut self, status: &str, spent_usd: f64) -> Vec<CodeEvent> {
        let run = self.run.clone();
        // The runtime that ran this invocation's calls is going: a call it
        // left open lost its end.
        if let Err(error) = blocking(move || {
            run.close_orphans()?;
            run.observe()
        })
        .await
        {
            eprintln!(
                "The timeline's last step was not recorded: {}",
                error.message
            );
        }
        if let Some(session) = &self.session_id {
            service::unregister(session);
        }
        self.run.close();
        let events = self.flush(spent_usd).await;
        let _ = runs::set_status(&self.pool, &self.run.run_id, status, Some(spent_usd)).await;
        if let Some(data_dir) = self.data_dir.take() {
            maintain(&data_dir).await;
        }
        events
    }
}

/// `subrosa-code steps <run_id>`: one JSON line per step.
pub(super) async fn list(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let pool = runs::open_pool(data_dir)
        .await
        .map_err(|error| error.message)?;
    let run = runs::get(&pool, &args.run_id)
        .await
        .map_err(|error| error.message)?
        .ok_or_else(|| format!("No run `{}` in the timeline.", args.run_id))?;
    let steps = runs::steps(&pool, &run.id)
        .await
        .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    for step in steps {
        let _ = serde_json::to_writer(&mut out, &step);
        let _ = out.write_all(b"\n");
    }
    Ok(())
}

/// `subrosa-code rewind <run_id> --step <n>`: the folder back to step `n`,
/// except what was changed by hand since (and what is uncertain, unless
/// `--include-uncertain`). Refused while a run holds the data folder, or
/// while another process (the app) follows the run's folder.
pub(super) async fn rewind(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let _lock = RunLock::acquire(data_dir)?;
    let to = args
        .step
        .ok_or_else(|| "`rewind` needs `--step <n>`.".to_string())?;
    let pool = runs::open_pool(data_dir)
        .await
        .map_err(|error| error.message)?;
    let run = runs::get(&pool, &args.run_id)
        .await
        .map_err(|error| error.message)?
        .ok_or_else(|| format!("No run `{}` in the timeline.", args.run_id))?;
    let folder = crate::hermes_working_dir::validate_working_dir_at(&run.folder, Some(data_dir))
        .map_err(|error| error.message)?
        .path;
    let root = timeline::store_root(data_dir);
    let (store, held) = blocking(move || {
        let store = Store::open(&root, &folder)?;
        let held = timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?;
        Ok((store, held))
    })
    .await
    .map_err(|error| error.message)?;
    // Read once the folder is this process's: no other can add a step now.
    let steps = runs::steps(&pool, &run.id)
        .await
        .map_err(|error| error.message)?;
    let run_id = run.id.clone();
    let timeline = Arc::new(
        blocking(move || RunTimeline::with_steps(&run_id, store, steps))
            .await
            .map_err(|error| error.message)?,
    );
    let rewinding = timeline.clone();
    let include = args.include_uncertain;
    let report = blocking(move || rewinding.rewind(to, include))
        .await
        .map_err(|error| error.message)?;
    for step in timeline.drain() {
        runs::put_step(&pool, &run.id, &step)
            .await
            .map_err(|error| error.message)?;
    }
    drop(held);
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut out, &report);
    let _ = out.write_all(b"\n");
    Ok(())
}
