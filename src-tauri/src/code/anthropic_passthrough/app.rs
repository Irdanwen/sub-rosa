//! The process's passthrough (one per process): the app's, read from its
//! settings, or the code CLI's, with the key it resolved (lot C4.3). Moved
//! out of `anthropic_passthrough.rs` whole (the file-size ratchet).

use super::*;

// ---------------------------------------------------------------------------
// The app's passthrough
// ---------------------------------------------------------------------------

static SERVICE: OnceLock<Option<(Arc<Service>, u16)>> = OnceLock::new();

/// Runs opened by the app, for the stats a closed run leaves.
static CLOSED: LazyLock<Mutex<HashMap<String, PassStats>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn started() -> Option<&'static (Arc<Service>, u16)> {
    SERVICE
        .get_or_init(|| started_from(Source::Settings))
        .as_ref()
}

fn started_from(source: Source) -> Option<(Arc<Service>, u16)> {
    match start(source) {
        Ok(started) => Some(started),
        Err(error) => {
            tracing::warn!(%error, "code passthrough did not start");
            None
        }
    }
}

/// The code CLI's passthrough (lot C4.3): the operator root and the key
/// the CLI resolved (its environment or the keychain), held here and never
/// handed to the engine. Refused once the process's passthrough is
/// started, whatever its source: one process, one passthrough.
pub fn start_with_key(root: &str, key: Redacted<String>) -> Result<u16, String> {
    let mut made = false;
    let started = SERVICE.get_or_init(|| {
        made = true;
        started_from(Source::Fixed {
            root: root.trim_end_matches('/').to_string(),
            key,
        })
    });
    match (made, started) {
        (true, Some((_, port))) => Ok(*port),
        (true, None) => Err("the passthrough could not bind a local port".into()),
        (false, _) => Err("this process's passthrough was already started".into()),
    }
}

/// Whether the passthrough's log lines go to stderr too (the code CLI).
pub(super) static LOG_TO_STDERR: AtomicBool = AtomicBool::new(false);

/// The code CLI's engine runs: every log line of the passthrough on
/// stderr, which names what it removed from a request, never a value.
pub fn log_to_stderr() {
    LOG_TO_STDERR.store(true, Ordering::Relaxed);
}

/// The port of this process's passthrough, if it runs.
#[must_use]
pub fn port() -> Option<u16> {
    SERVICE
        .get()
        .and_then(Option::as_ref)
        .map(|(_, port)| *port)
}

/// Binds loopback only, then serves on a thread of its own with its own
/// small runtime, as the code service does.
fn start(source: Source) -> std::io::Result<(Arc<Service>, u16)> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let service = Service::new(source);
    let serving = service.clone();
    std::thread::Builder::new()
        .name("subrosa-code-passthrough".into())
        .spawn(move || {
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(serve(listener, serving)),
                Err(error) => tracing::warn!(%error, "code passthrough runtime did not start"),
            }
        })?;
    Ok((service, port))
}

/// Opens a run on the passthrough: its models checked against the closed
/// list (read again now), its budget against the run's bounds. The grant
/// carries the token and the engine's variables.
pub async fn open_run(open: OpenRun) -> Result<Grant, Refusal> {
    let Some((service, port)) = started() else {
        return Err(Refusal::new(
            500,
            "api_error",
            crate::tr!(
                "Sub Rosa could not open the address the engine sends its requests to. Restart the app, then try again."
            ),
        ));
    };
    service.open_run(*port, open).await
}

/// Closes a run, where the run ends (C4.3: when the engine's session ends,
/// whatever ends it): its token is refused from now on, its answers under
/// way are cut and counted, and its stats stay readable.
pub async fn close_run(run_id: &str) -> Option<PassStats> {
    let stats = started()?.0.close_run(run_id).await?;
    CLOSED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(run_id.to_string(), stats);
    Some(stats)
}

/// A new budget for a run (the run bar's setting, lot C2.5).
pub fn set_budget(run_id: &str, budget_usd: f64) -> Result<(), Refusal> {
    match started() {
        Some((service, _)) => service.set_budget(run_id, budget_usd),
        None => Err(Refusal::unauthorized()),
    }
}

/// What the passthrough counted for a run, open or closed: its spending
/// and its cache measure.
#[must_use]
pub fn cache_stats(run_id: &str) -> Option<PassStats> {
    started()
        .and_then(|(service, _)| service.run(run_id))
        .map(|run| run.stats())
        .or_else(|| {
            CLOSED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(run_id)
                .copied()
        })
}

/// Each run's halt: notified when the passthrough closes the run on its
/// own (an engine that offered the model a tool off the run's list), so
/// the run's driver stops at once, not at its next tick.
static HALTS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The halt of `run_id`, made when first asked (a permit is kept when it
/// fires before anyone waits).
#[must_use]
pub fn halted(run_id: &str) -> Arc<tokio::sync::Notify> {
    HALTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(run_id.to_string())
        .or_default()
        .clone()
}

pub(super) fn halt(run_id: &str) {
    halted(run_id).notify_one();
}
