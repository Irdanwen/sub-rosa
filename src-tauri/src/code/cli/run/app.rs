//! A run made inside the app (lot C7.6, pass 2): what it differs by, and the
//! call that makes it. The run itself is `execute`, in the parent.

use super::*;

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
    ledger: Option<cache_stats::RunLedger>,
) -> Result<headless::HeadlessProxy, crate::domain::types::AppError> {
    let home = headless::code_hermes_home(data_dir);
    crate::hermes_bridge::code_runtime::file_run_home(run_id, &home);
    let scope = headless::RunScope {
        home: home.to_string_lossy().into_owned(),
        sessions: session.into_iter().collect(),
    };
    headless::start_backed_completion_proxy(
        model,
        context_length,
        Some(scope),
        tap,
        backend,
        ledger,
    )
    .await
}

/// What the run's completions cost so far (lot C7.6, pass 3, D3): in the
/// app the run's own ledger, so that a chat answering meanwhile is not in
/// its cost; on the command line the process's, which is the run's.
pub(super) fn stats_of(ledger: &Option<cache_stats::RunLedger>) -> cache_stats::CacheStats {
    ledger
        .as_ref()
        .map_or_else(cache_stats::snapshot, cache_stats::run_snapshot)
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
    /// How many completions the run's own proxy forwarded to the model, said
    /// by `execute` when the run ends (lot C7.6, pass 4, M1): a run that
    /// forwarded none cannot have been billed, whatever else it says.
    pub forwarded: Arc<std::sync::atomic::AtomicU64>,
    /// A key given to the run in a test, where no keychain is to be had
    /// (the gate runs under a fake HOME). Never in the app.
    #[cfg(test)]
    pub key: Option<Redacted<String>>,
}

/// What a run made in the app gave back: the lines it would have written on
/// stdout, and its exit code.
#[derive(Debug)]
pub(crate) struct AppRun {
    pub lines: Vec<String>,
    /// The completions the run sent to the model (lot C7.6, pass 4, M1).
    pub forwarded: u64,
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
    if prompt.trim().is_empty() {
        return Err("The prompt is empty.".into());
    }
    let data_dir = headless::checked_data_dir(&data_dir, args.dir.as_deref())?;
    let began = begin(&args, &data_dir).map_err(|(message, _)| message)?;
    let Began {
        _lock,
        state,
        resumed,
    } = began;
    let capture = Capture::default();
    let stops = host.stops.clone();
    let forwarded = host.forwarded.clone();

    #[cfg(test)]
    let env_key = host.key.clone();
    #[cfg(not(test))]
    let env_key = None;
    let _exit = execute(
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
    Ok(AppRun {
        lines,
        forwarded: forwarded.load(std::sync::atomic::Ordering::SeqCst),
    })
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
    match crate::code::team::guard::bind(spawn, &next, role, run_id, roster) {
        Ok(_) => crate::code::team::guard::followed(run_id),
        Err(error) => eprintln!(
            "The team's role could not follow its session: {}",
            error.message
        ),
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
