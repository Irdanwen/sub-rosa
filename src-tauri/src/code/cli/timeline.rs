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
use crate::code::event::{CodeEvent, EditDetail, RunMode, StepUncertainty};
use crate::code::runs::{self, NewRun, Source};
use crate::code::service;
use crate::code::timeline::{self, Attribution, RunTimeline, Store};
use crate::domain::types::AppError;

fn why_of(why: crate::code::timeline::LeftOutWhy) -> String {
    serde_json::to_value(why)
        .ok()
        .and_then(|why| why.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// What a snapshot could not record, as an event carries it: at most
/// [`timeline::REASONS_CAP`] paths, then one entry (`.`, `more`) saying how
/// many more (the whole list is the step's snapshot's, in the store).
pub(super) fn capped_left_out(behind: &[crate::code::timeline::LeftOut]) -> Vec<StepUncertainty> {
    let mut list: Vec<StepUncertainty> = behind
        .iter()
        .take(timeline::REASONS_CAP)
        .map(|left| StepUncertainty {
            path: left.path.clone(),
            why: why_of(left.why),
            caught_up: false,
            partial: false,
            more: 0,
        })
        .collect();
    if behind.len() > timeline::REASONS_CAP {
        list.push(StepUncertainty {
            path: ".".to_string(),
            why: why_of(crate::code::timeline::LeftOutWhy::More),
            caught_up: false,
            partial: false,
            more: u32::try_from(behind.len() - timeline::REASONS_CAP).unwrap_or(u32::MAX),
        });
    }
    list
}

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
    /// The last `left_out` the stream carried, and the step that carried
    /// it: a step whose list is the same names that step instead.
    sent_left_out: Option<(Arc<Vec<crate::code::timeline::LeftOut>>, String)>,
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
    attach_engine(data_dir, state, dir, spent_usd, "hermes").await
}

/// The run's row, written before its first tool whether or not its
/// timeline attaches (lot C6.4): with its sandbox mark, its mirror forced
/// out, and its phases followed. Every run of the CLI has one, so a phone
/// that follows a run without a sandbox is told so from the first moment.
/// An error refuses the run.
pub(super) async fn register(
    data_dir: &Path,
    state: &RunState,
    dir: &Path,
    engine: &str,
    sandboxed: bool,
) -> Result<(), AppError> {
    let pool = runs::open_pool(data_dir).await?;
    // A data folder that takes no file lock cannot follow the run's
    // journal: refused at its launch (lot C8.2, finishing, D3).
    crate::code::provenance::journal::require_locks(&pool).await?;
    let mode = match state.mode {
        RunMode::Build => "build",
        RunMode::Plan => "plan",
        RunMode::Auto => "auto",
    };
    runs::create(
        &pool,
        &NewRun {
            id: &state.run_id,
            folder: &dir.to_string_lossy(),
            session_id: state.hermes_session_id.as_deref(),
            engine,
            mode,
            model: Some(&state.model),
            budget_usd: Some(state.budget_usd),
            source: Source::Cli,
        },
    )
    .await?;
    runs::set_status(&pool, &state.run_id, "running", None).await?;
    runs::set_sandboxed(&pool, &state.run_id, sandboxed).await?;
    // Its provenance journal follows its events (lot C8.2).
    crate::code::provenance::journal::follow(pool.clone(), state.run_id.clone()).await;
    crate::code::mirror::follow_phases(pool, state.run_id.clone());
    Ok(())
}

/// [`attach`] for a run of `engine` (`claude_code`, lot C4.3): its row
/// names the engine.
pub(super) async fn attach_engine(
    data_dir: &Path,
    state: &RunState,
    dir: &Path,
    spent_usd: f64,
    engine: &str,
) -> Result<CliTimeline, AppError> {
    maintain(data_dir).await;
    let root = timeline::store_root(data_dir);
    let folder = dir.to_path_buf();
    let store = blocking(move || Store::open(&root, &folder)).await?;
    let probe = store.dir().to_path_buf();
    let held = blocking(move || timeline::lock::acquire_waiting(&probe, LOCK_PATIENCE)).await?;
    let pool = runs::open_pool(data_dir).await?;
    crate::code::provenance::journal::require_locks(&pool).await?;
    let mode = match state.mode {
        RunMode::Build => "build",
        RunMode::Plan => "plan",
        RunMode::Auto => "auto",
    };
    runs::create(
        &pool,
        &NewRun {
            id: &state.run_id,
            folder: &dir.to_string_lossy(),
            session_id: state.hermes_session_id.as_deref(),
            engine,
            mode,
            model: Some(&state.model),
            budget_usd: Some(state.budget_usd),
            source: Source::Cli,
        },
    )
    .await?;
    runs::set_status(&pool, &state.run_id, "running", None).await?;
    // The phases the run's events report reach its mirror (lot C6.1).
    crate::code::mirror::follow_phases(pool.clone(), state.run_id.clone());
    crate::code::provenance::journal::follow(pool.clone(), state.run_id.clone()).await;
    let steps = runs::steps(&pool, &state.run_id).await?;
    let run_id = state.run_id.clone();
    // The lock taken before the snapshot of step 0 is the run's: no other
    // process records the folder between the two.
    let opened = blocking(move || {
        let run = if steps.is_empty() {
            RunTimeline::start(&run_id, store)?
        } else {
            RunTimeline::with_steps(&run_id, store, steps)?
        };
        run.adopt(held);
        Ok(Arc::new(run))
    })
    .await;
    let run = match opened {
        Ok(run) => run,
        Err(error) => {
            // No `running` row is left behind a start that did not happen.
            let _ = runs::set_status(&pool, &state.run_id, "failed", None).await;
            return Err(error);
        }
    };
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
        sent_left_out: None,
    };
    // Step 0 is written, not reported: it changed nothing.
    timeline.flush(spent_usd).await;
    Ok(timeline)
}

impl CliTimeline {
    /// A call of an external engine begins (lot C4.3): the client opens
    /// its window right before it lets the call run, as the Hermes plugin
    /// does through the code service. Whether the timeline follows it.
    pub(super) async fn begin_call(
        &self,
        call_id: &str,
        tool_name: &str,
        session_id: &str,
        pid: Option<u32>,
        paths: Vec<String>,
    ) -> bool {
        let run = self.run.clone();
        let call = timeline::CallBegin {
            call_id: call_id.to_string(),
            tool_name: tool_name.to_string(),
            session_id: session_id.to_string(),
            runtime_pid: pid,
            args_digest: None,
            paths: paths.into_iter().take(64).collect(),
            strategy: None,
        };
        blocking(move || run.begin(call)).await.unwrap_or(false)
    }

    /// The call's end: what it wrote is its step.
    pub(super) async fn end_call(&self, call_id: &str, tool_name: &str) {
        let run = self.run.clone();
        let call = timeline::CallEnd {
            call_id: call_id.to_string(),
            tool_name: Some(tool_name.to_string()),
            background: None,
        };
        if let Err(error) = blocking(move || run.end(call)).await {
            eprintln!("A step of the timeline was not recorded: {}", error.message);
        }
    }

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
        let reasons = self.run.reasons();
        let repeats = self.run.repeats();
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
            match runs::put_step(&self.pool, &self.run.run_id, &step).await {
                // Its write enters the provenance journal (lot C8.2).
                // Through the run's queue: the object reads and the append
                // leave the run's path (second pass, B2).
                Ok(()) => {
                    crate::code::provenance::journal::record_step_queued(
                        &self.pool, &self.run, &step,
                    )
                    .await;
                }
                Err(error) => eprintln!("A step of the timeline was not saved: {}", error.message),
            }
            if step.attribution != Attribution::Start {
                let count = repeats.get(&step.n).copied();
                events.push(self.step_event(&step, &reasons, count));
            }
        }
        // An empty, partial step more calls were counted on since: its event
        // again, with how many it stands for now.
        for (step, count) in self.run.take_repeated() {
            if events.iter().any(|event| {
                matches!(event, CodeEvent::StepRecorded { step_id, .. } if *step_id == step.step_id())
            }) {
                continue;
            }
            events.push(self.step_event(&step, &reasons, Some(count)));
        }
        events
    }

    /// The `step.recorded` event of `step`.
    fn step_event(
        &mut self,
        step: &crate::code::timeline::Step,
        reasons: &std::collections::BTreeMap<u32, Vec<crate::code::timeline::Uncertainty>>,
        repeats: Option<u32>,
    ) -> CodeEvent {
        // What the snapshot behind THIS step could not record, sent when it
        // changed; otherwise the step that last sent it.
        let behind = self.run.left_out_of(step.n).unwrap_or_default();
        let (left_out, left_out_as) = match &self.sent_left_out {
            Some((sent, step_id)) if **sent == *behind => (Vec::new(), Some(step_id.clone())),
            _ => {
                let list = capped_left_out(&behind);
                if !behind.is_empty() {
                    self.sent_left_out = Some((Arc::clone(&behind), step.step_id()));
                }
                (list, None)
            }
        };
        CodeEvent::StepRecorded {
            step_id: step.step_id(),
            call_id: step.tool_call_id.clone(),
            files: step.files.clone(),
            attribution: Some(step.attribution.as_str().to_string()),
            uncertain: step.uncertain.clone(),
            uncertain_because: reasons
                .get(&step.n)
                .map(|reasons| {
                    reasons
                        .iter()
                        .map(|reason| StepUncertainty {
                            path: reason.path.clone(),
                            why: why_of(reason.why),
                            caught_up: reason.caught_up,
                            partial: reason.partial,
                            more: reason.more,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            left_out,
            left_out_as,
            repeats,
        }
    }

    /// The run's timeline itself (the clean verdict reads its start and
    /// its store, lot C8.1 pass 3).
    pub(super) fn run_timeline(&self) -> Arc<RunTimeline> {
        self.run.clone()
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
            crate::code::service::forget_run_spawn(&run.run_id);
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

/// The store of a run's folder.
async fn store_of(args: &TimelineArgs, data_dir: &Path) -> Result<Store, String> {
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
    // The person's git folder as the run found it when it opened.
    let run_id = run.id.clone();
    blocking(move || Store::open(&root, &folder).map(|store| store.for_run(&run_id)))
        .await
        .map_err(|error| error.message)
}

/// `subrosa-code timeline kept <run_id>`: the versions kept aside in the
/// store of the run's folder, one JSON line each (id, name, when).
pub(super) async fn kept(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let store = store_of(args, data_dir).await?;
    let kept = blocking(move || store.kept())
        .await
        .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    for one in kept {
        let _ = serde_json::to_writer(&mut out, &one);
        let _ = out.write_all(b"\n");
    }
    Ok(())
}

/// `subrosa-code timeline restore-kept <run_id> --kept <id>`: a version kept
/// aside put back at its name, by the rewind's way (what stands there is
/// kept aside first). Refused while another process follows the folder.
pub(super) async fn restore_kept(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let _lock = RunLock::acquire(data_dir)?;
    let id = args
        .kept
        .clone()
        .ok_or_else(|| "`timeline restore-kept` needs `--kept <id>`.".to_string())?;
    let store = store_of(args, data_dir).await?;
    let (name, saved) = blocking(move || {
        let held = timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?;
        let restored = store.restore_kept(&id);
        drop(held);
        restored
    })
    .await
    .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(
        &mut out,
        &serde_json::json!({ "restored": name, "keptFromName": saved }),
    );
    let _ = out.write_all(b"\n");
    Ok(())
}

/// `subrosa-code timeline set-aside-journal <run_id>`: the records of
/// stopped rewinds of the run's folder that cannot be read go aside in the
/// store, so its rewind works again. Under the data folder's run lock and
/// the folder's lock, like `restore-kept`.
pub(super) async fn set_aside_journal(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let _lock = RunLock::acquire(data_dir)?;
    let store = store_of(args, data_dir).await?;
    let moved = blocking(move || {
        let held = timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?;
        let moved = timeline::set_aside_journals(&store);
        drop(held);
        moved
    })
    .await
    .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(
        &mut out,
        &serde_json::json!({
            "setAside": moved
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
        }),
    );
    let _ = out.write_all(b"\n");
    Ok(())
}

/// `subrosa-code timeline set-aside-discard <run_id> <id>`: the record of
/// a `discard-git` that cannot be read goes aside in the store; what it
/// covered is an ordinary folder at the next snapshot, and the folder's
/// rewind takes away and puts back again. Under the data folder's run lock
/// and the folder's lock.
pub(super) async fn set_aside_discard(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let _lock = RunLock::acquire(data_dir)?;
    let store = store_of(args, data_dir).await?;
    let id = args.path.clone().unwrap_or_default();
    let moved = blocking(move || {
        let held = timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?;
        let moved = store.set_aside_discard(&id);
        drop(held);
        moved
    })
    .await
    .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(
        &mut out,
        &serde_json::json!({
            "setAside": moved
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
        }),
    );
    let _ = out.write_all(b"\n");
    Ok(())
}

/// `subrosa-code timeline confirm-git <run_id>`: the repository at `.git`
/// in the run's folder now, and each nested repository's, are the
/// person's: their identities are kept for the folder. Under the data
/// folder's run lock and the folder's lock.
pub(super) async fn confirm_git(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let _lock = RunLock::acquire(data_dir)?;
    let store = store_of(args, data_dir).await?;
    let known = blocking(move || {
        let held = timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?;
        let known = store.confirm_git();
        drop(held);
        known
    })
    .await
    .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(
        &mut out,
        &serde_json::json!({
            "confirmed": known.top.is_some(),
            "nested": known.nested.keys().collect::<Vec<_>>(),
        }),
    );
    let _ = out.write_all(b"\n");
    Ok(())
}

/// `subrosa-code timeline discard-git <run_id> <path>`: the person's
/// gesture on a `.git` that appeared during the work and is not theirs (a
/// rewind never removes one): archived with the run, then removed. Refused
/// for a repository of theirs. Under the data folder's run lock and the
/// folder's lock.
pub(super) async fn discard_git(args: &TimelineArgs, data_dir: &Path) -> Result<(), String> {
    let _lock = RunLock::acquire(data_dir)?;
    let store = store_of(args, data_dir).await?;
    let run_id = args.run_id.clone();
    let path = args.path.clone().unwrap_or_default();
    let unknown_origin = args.unknown_origin;
    let discarded = blocking(move || {
        let held = timeline::lock::acquire_waiting(store.dir(), LOCK_PATIENCE)?;
        let discarded = timeline::discard_git(&store, &run_id, &path, unknown_origin);
        drop(held);
        discarded
    })
    .await
    .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(
        &mut out,
        &serde_json::json!({
            "discarded": discarded.path,
            "archive": discarded.archive,
            "whole": discarded.whole,
            "kept": discarded.kept,
            "elsewhere": discarded.elsewhere,
            "leftAt": discarded.left_at,
        }),
    );
    let _ = out.write_all(b"\n");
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
    let keep_moved = args.keep_moved_repos;
    let report = blocking(move || rewinding.rewind_with(to, include, keep_moved))
        .await
        .map_err(|error| error.message)?;
    for step in timeline.drain() {
        runs::put_step(&pool, &run.id, &step)
            .await
            .map_err(|error| error.message)?;
        crate::code::provenance::journal::record_step(&pool, &timeline, &step).await;
    }
    drop(held);
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut out, &report);
    let _ = out.write_all(b"\n");
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::code::cli::state::new_run_id;

    /// A run starts only with its folder's lock in hand, taken before step
    /// 0 is snapshotted and kept by the run: while another process follows
    /// the folder, the start is refused and leaves no `running` row behind;
    /// once it has gone, the start holds the lock until the run finishes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_starts_with_its_folders_lock_or_not_at_all() {
        if !crate::test_python::python3_available("the CLI timeline's lock test") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        let store = Store::open(&timeline::store_root(&data), &folder).unwrap();
        let mut holder = std::process::Command::new("python3")
            .args([
                "-c",
                "import fcntl, sys\nf = open(sys.argv[1], 'a')\nfcntl.flock(f, fcntl.LOCK_EX)\nprint('held', flush=True)\nsys.stdin.read()\n",
            ])
            .arg(store.dir().join("live.lock"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(holder.stdout.take().unwrap()),
            &mut line,
        )
        .unwrap();
        let state = RunState::new(
            new_run_id(),
            folder.clone(),
            "m".into(),
            RunMode::Build,
            1.0,
        );
        let refused = match attach(&data, &state, &folder, 0.0).await {
            Ok(_) => panic!("the start went through while another process held the folder"),
            Err(error) => error,
        };
        assert_eq!(refused.code, "code_timeline_folder_busy");
        let pool = runs::open_pool(&data).await.unwrap();
        assert!(
            runs::get(&pool, &state.run_id).await.unwrap().is_none(),
            "no orphan row"
        );
        drop(holder.stdin.take());
        holder.wait().unwrap();

        let attached = attach(&data, &state, &folder, 0.0).await.unwrap();
        assert!(timeline::lock::held_here(store.dir()));
        assert!(
            attached.run.started_under_lock(),
            "step 0 was taken without the folder's lock"
        );
        let row = runs::get(&pool, &state.run_id).await.unwrap().unwrap();
        assert_eq!(row.status, "running");
        attached.finish("completed", 0.0).await;
        assert!(!timeline::lock::held_here(store.dir()));
    }

    /// A start whose step 0 cannot be taken leaves its row `failed`, never
    /// `running`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_that_cannot_snapshot_leaves_a_failed_row() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        let store = Store::open(&timeline::store_root(&data), &folder).unwrap();
        // An index git cannot read: every snapshot of the store fails.
        let index = store.dir().join("index");
        let _ = std::fs::remove_file(&index);
        std::fs::create_dir_all(&index).unwrap();
        let state = RunState::new(
            new_run_id(),
            folder.clone(),
            "m".into(),
            RunMode::Build,
            1.0,
        );
        assert!(attach(&data, &state, &folder, 0.0).await.is_err());
        let pool = runs::open_pool(&data).await.unwrap();
        let row = runs::get(&pool, &state.run_id).await.unwrap().unwrap();
        assert_eq!(row.status, "failed");
        assert!(
            !timeline::lock::held_here(store.dir()),
            "the lock went with the failed start"
        );
    }

    /// A call whose snapshot could not be taken (injected) still
    /// sends a `step.recorded` line with no file, saying why and what was
    /// not recorded; the next one, once git works, says which files are
    /// uncertain. Every line reads back as a `CodeEventLine`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_step_with_no_file_reaches_the_stream_with_its_reasons() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        let state = RunState::new(
            new_run_id(),
            folder.clone(),
            "m".into(),
            RunMode::Build,
            1.0,
        );
        let mut attached = attach(&data, &state, &folder, 0.0).await.unwrap();
        let begin = |id: &str| timeline::CallBegin {
            call_id: id.to_string(),
            tool_name: "terminal".to_string(),
            session_id: "s".to_string(),
            ..timeline::CallBegin::default()
        };
        let end = |id: &str| timeline::CallEnd {
            call_id: id.to_string(),
            tool_name: None,
            background: None,
        };
        let fails = |on: bool| {
            let mut faults = crate::code::timeline::shadow::checked::TEST_SNAPSHOT_FAULT
                .lock()
                .unwrap();
            if on {
                faults.insert(
                    folder.clone(),
                    crate::code::timeline::shadow::checked::SnapshotFault::Fails,
                );
            } else {
                faults.remove(&folder);
            }
        };
        attached.run.begin(begin("c1")).unwrap();
        std::fs::write(folder.join("a.txt"), "changed\n").unwrap();
        fails(true);
        let ended = attached.run.end(end("c1"));
        fails(false);
        ended.unwrap().expect("a step with no file");
        let first = attached.flush(0.0).await;
        attached.run.begin(begin("c2")).unwrap();
        std::fs::write(folder.join("b.txt"), "b\n").unwrap();
        attached.run.end(end("c2")).unwrap().expect("a step");
        let second = attached.flush(0.0).await;
        let lines: Vec<serde_json::Value> = first
            .iter()
            .chain(second.iter())
            .enumerate()
            .map(|(seq, event)| {
                let line = crate::code::event::CodeEventLine {
                    schema: crate::code::event::CODE_EVENT_SCHEMA_VERSION,
                    run_id: state.run_id.clone(),
                    seq: seq as u64 + 1,
                    at: "2026-11-02T00:00:00.000Z".into(),
                    event: event.clone(),
                };
                let text = serde_json::to_string(&line).unwrap();
                let back: crate::code::event::CodeEventLine = serde_json::from_str(&text).unwrap();
                assert_eq!(back, line);
                serde_json::from_str(&text).unwrap()
            })
            .collect();
        let empty = lines
            .iter()
            .find(|line| line["type"] == "step.recorded" && line["files"] == serde_json::json!([]))
            .expect("the step with no file is in the stream");
        assert!(
            empty["uncertain_because"]
                .as_array()
                .is_some_and(|why| why.iter().any(|item| item["why"] == "failed")),
            "{empty}"
        );
        assert!(
            empty["left_out"]
                .as_array()
                .is_some_and(|left| left.iter().any(|item| item["path"] == ".")),
            "{empty}"
        );
        let late = lines
            .iter()
            .find(|line| {
                line["type"] == "step.recorded"
                    && line["files"]
                        .as_array()
                        .is_some_and(|files| files.iter().any(|file| file == "a.txt"))
            })
            .expect("the late change is in the stream");
        assert!(
            late["uncertain"]
                .as_array()
                .is_some_and(|files| files.iter().any(|file| file == "a.txt")),
            "{late}"
        );
        attached.finish("completed", 0.0).await;
    }

    /// F5: each `step.recorded` line carries what the snapshot behind ITS
    /// step left out, sent when it changes and named by step otherwise,
    /// even when several steps go out in one flush.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn each_step_carries_what_its_own_snapshot_left_out() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let folder = base.join("project");
        std::fs::create_dir_all(folder.join("box")).unwrap();
        std::fs::write(folder.join("box/a.txt"), "a\n").unwrap();
        let state = RunState::new(
            new_run_id(),
            folder.clone(),
            "m".into(),
            RunMode::Build,
            1.0,
        );
        let mut attached = attach(&data, &state, &folder, 0.0).await.unwrap();
        let call = |id: &str, file: &str| {
            attached
                .run
                .begin(timeline::CallBegin {
                    call_id: id.to_string(),
                    tool_name: "terminal".to_string(),
                    session_id: "s".to_string(),
                    ..timeline::CallBegin::default()
                })
                .unwrap();
            std::fs::write(folder.join(file), "x\n").unwrap();
            attached
                .run
                .end(timeline::CallEnd {
                    call_id: id.to_string(),
                    tool_name: None,
                    background: None,
                })
                .unwrap()
                .expect("a step");
        };
        std::fs::set_permissions(folder.join("box"), std::fs::Permissions::from_mode(0o000))
            .unwrap();
        call("c1", "one.rs");
        call("c2", "two.rs");
        std::fs::set_permissions(folder.join("box"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        call("c3", "three.rs");
        let events = attached.flush(0.0).await;
        let steps: Vec<serde_json::Value> = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .filter(|event| event["type"] == "step.recorded")
            .collect();
        let of = |file: &str| {
            steps
                .iter()
                .find(|step| {
                    step["files"]
                        .as_array()
                        .is_some_and(|files| files.iter().any(|name| name == file))
                })
                .unwrap_or_else(|| panic!("{file}: {steps:?}"))
                .clone()
        };
        let one = of("one.rs");
        let two = of("two.rs");
        let three = of("three.rs");
        assert!(
            one["left_out"]
                .as_array()
                .is_some_and(|left| left.iter().any(|item| item["path"] == "box")),
            "{one}"
        );
        assert_eq!(two["left_out_as"], one["step_id"], "{two}");
        assert!(three.get("left_out").is_none(), "{three}");
        assert!(three.get("left_out_as").is_none(), "{three}");
        attached.finish("completed", 0.0).await;
    }

    /// G6: an event names at most fifty of what a snapshot left out, then
    /// how many more, under its own reason (`more`).
    #[test]
    fn what_an_event_names_left_out_is_capped() {
        let behind: Vec<crate::code::timeline::LeftOut> = (0..120)
            .map(|index| crate::code::timeline::LeftOut {
                path: format!("d{index:03}"),
                why: crate::code::timeline::LeftOutWhy::NotAdded,
            })
            .collect();
        let list = capped_left_out(&behind);
        assert_eq!(list.len(), timeline::REASONS_CAP + 1);
        let last = list.last().unwrap();
        assert_eq!(
            (last.path.as_str(), last.why.as_str(), last.more),
            (".", "more", 70)
        );
        assert_eq!(capped_left_out(&behind[..3]).len(), 3);
    }

    /// G5: an empty, partial step more calls were counted on is sent again,
    /// same step, with how many it stands for.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_repeated_step_is_sent_again_with_its_count() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let folder = base.join("project");
        std::fs::create_dir_all(folder.join("box")).unwrap();
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        let state = RunState::new(
            new_run_id(),
            folder.clone(),
            "m".into(),
            RunMode::Build,
            1.0,
        );
        let mut attached = attach(&data, &state, &folder, 0.0).await.unwrap();
        let run = Arc::clone(&attached.run);
        let call = |id: &str| {
            run.begin(timeline::CallBegin {
                call_id: id.to_string(),
                tool_name: "read_file".to_string(),
                session_id: "s".to_string(),
                ..timeline::CallBegin::default()
            })
            .unwrap();
            run.end(timeline::CallEnd {
                call_id: id.to_string(),
                tool_name: None,
                background: None,
            })
            .unwrap()
        };
        std::fs::set_permissions(folder.join("box"), std::fs::Permissions::from_mode(0o000))
            .unwrap();
        call("c1");
        let partial = call("c2").expect("an empty, partial step");
        let _ = attached.flush(0.0).await;
        assert_eq!(call("c3"), Some(partial));
        assert_eq!(call("c4"), Some(partial));
        let events = attached.flush(0.0).await;
        std::fs::set_permissions(folder.join("box"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let again: Vec<serde_json::Value> = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .filter(|event| event["type"] == "step.recorded")
            .collect();
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0]["step_id"], format!("step-{partial}"));
        assert_eq!(again[0]["repeats"], 2, "{again:?}");
        attached.finish("completed", 0.0).await;
    }

    /// Lot C8.2, finishing, D3: a data folder that takes no file lock is
    /// refused at the run's launch, the timeline's start and the run's row
    /// alike, with the sentence that says why, and no row is left behind.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_data_folder_without_locks_refuses_the_run_at_its_launch() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        let pool = runs::open_pool(&data).await.unwrap();
        crate::code::provenance::journal::pretend_lockless_for_tests(&pool);
        let state = RunState::new(
            new_run_id(),
            folder.clone(),
            "m".into(),
            RunMode::Build,
            1.0,
        );
        let Err(refused) = attach(&data, &state, &folder, 0.0).await else {
            panic!("a run started in a folder without locks");
        };
        assert_eq!(
            refused.code,
            crate::code::provenance::journal::NO_LOCKS_CODE
        );
        assert!(refused.message.contains("does not take file locks"));
        let refused = register(&data, &state, &folder, "hermes", true)
            .await
            .unwrap_err();
        assert_eq!(
            refused.code,
            crate::code::provenance::journal::NO_LOCKS_CODE
        );
        assert!(
            runs::get(&pool, &state.run_id).await.unwrap().is_none(),
            "no row"
        );
    }
}
