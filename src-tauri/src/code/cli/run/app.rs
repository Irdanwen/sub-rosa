//! A run made inside the app (lot C7.6, pass 2): what it differs by, and the
//! call that makes it. The run itself is `execute`, in the parent.

use super::*;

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
    pub lines: Vec<String>,
}

/// Stdout's place in the app: every line the run writes, kept.
#[derive(Clone, Default)]
pub(super) struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);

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
    Ok(AppRun { lines })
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
