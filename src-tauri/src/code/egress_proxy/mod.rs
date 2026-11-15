//! The egress proxy of a code run (lot C4.1, ADR-0127).
//!
//! A run whose jail is its own (the code CLI's runtime, the folder's
//! commands it runs, an external engine) reaches the network through one
//! proxy, opened for it on `127.0.0.1` with a port and a token of its own,
//! and through nothing else: its Seatbelt profile allows only loopback
//! ports the app names (`profile::network_section`), so a program that
//! ignores `HTTPS_PROXY` is stopped by the kernel, not by its manners.
//!
//! - The proxy opens only the run's list: the declared hosts
//!   (`egress::DECLARED_EGRESS`) that serve the run, and the exact names the
//!   person adds for this run. The refusal always wins (`policy`).
//! - A name is resolved by the proxy and the addresses it resolved to are
//!   judged; the connection goes to one of those very addresses, so a
//!   second answer of the resolver (rebinding) never reaches anything.
//! - A tunnel (`CONNECT`, port 443) must greet the host it was opened for
//!   (`tls`); a plain request (port 80) is read, and a credential's
//!   stand-in in it is refused (`masking`).
//! - The egress ledger is complete by construction (ADR-0127 addendum):
//!   a connection opens only once its decision row (host, port, run,
//!   decision, reason) is written, and a second row at its end adds the
//!   bytes and the duration; every refusal has its row; a ledger that
//!   cannot be written refuses every connection; what could not be written
//!   is counted (`lost`) and fails the run. Never a byte of content.

pub(crate) mod address;
pub mod commands;
pub(crate) mod host;
pub(crate) mod local;
pub(crate) mod masking;
pub(crate) mod policy;
pub(crate) mod profile;
mod server;
pub(crate) mod tls;

#[cfg(test)]
mod audit_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod jail_tests;
#[cfg(test)]
mod ledger_retry_tests;
#[cfg(test)]
mod server_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use serde::Serialize;

use crate::egress_ledger::EgressEntry;
use crate::redacted::Redacted;

pub(crate) use policy::RunList;

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Where a run's ledger rows are written, synchronously: `write` returns
/// once the rows are stored, or an error when they cannot be.
pub trait LedgerSink: Send + Sync + 'static {
    fn write<'a>(&'a self, rows: &'a [EgressEntry]) -> BoxFuture<'a, Result<(), String>>;
}

/// The app's database (`egress_ledger`, migration 021), one transaction
/// per batch.
pub struct PoolLedger(pub sqlx_sqlite::SqlitePool);

impl LedgerSink for PoolLedger {
    fn write<'a>(&'a self, rows: &'a [EgressEntry]) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut transaction = self.0.begin().await.map_err(|error| error.to_string())?;
            for entry in rows {
                sqlx::query::query(
                    "INSERT INTO egress_ledger (at, host, purpose, method, request_bytes, response_bytes, status, duration_ms, model, note_id)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&entry.at)
                .bind(&entry.host)
                .bind(&entry.purpose)
                .bind(&entry.method)
                .bind(i64::try_from(entry.request_bytes).unwrap_or(i64::MAX))
                .bind(i64::try_from(entry.response_bytes).unwrap_or(i64::MAX))
                .bind(entry.status.map(i64::from))
                .bind(i64::try_from(entry.duration_ms).unwrap_or(i64::MAX))
                .bind(&entry.model)
                .bind(&entry.note_id)
                .execute(&mut *transaction)
                .await
                .map_err(|error| error.to_string())?;
            }
            transaction
                .commit()
                .await
                .map_err(|error| error.to_string())
        })
    }
}

/// A ledger in memory, for tests: every row kept, or every write refused.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryLedger {
    pub(crate) rows: Mutex<Vec<EgressEntry>>,
    pub(crate) refuse: AtomicBool,
}

#[cfg(test)]
impl LedgerSink for MemoryLedger {
    fn write<'a>(&'a self, rows: &'a [EgressEntry]) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self.refuse.load(Ordering::SeqCst) {
                return Err("refused by the test".into());
            }
            lock(&self.rows).extend_from_slice(rows);
            Ok(())
        })
    }
}

/// What a run's proxy is opened with.
#[derive(Clone, Default)]
pub struct RunEgress {
    pub run_id: String,
    /// Rows of `DECLARED_EGRESS` (as written there) that serve the run.
    pub declared: Vec<&'static str>,
    /// Exact host names the person allowed for this run.
    pub added: Vec<String>,
    /// Variables of the person's environment the person declares for this
    /// run, passed as they are.
    pub pass_env: Vec<String>,
    /// Variables the person declares secret for this run: passed as a
    /// stand-in, never their value.
    pub secret_env: Vec<String>,
    /// Where the rows go. None: the run does not open.
    pub ledger: Option<Arc<dyn LedgerSink>>,
}

/// Why a run's proxy did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRefused(pub String);

/// One refusal, as a card shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Refused {
    pub at: String,
    pub host: String,
    pub port: u16,
    pub reason: String,
}

/// A run's network, as the card reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunNetwork {
    pub run_id: Option<String>,
    /// `filtered` (a proxy of its own), `unfiltered` (jailed, but the
    /// network is not this run's: the app's shared runtime), `noSandbox`
    /// (the session runs without the jail, or the machine has none).
    pub state: &'static str,
    /// What the run may open: declared entries, then the person's.
    pub hosts: Vec<String>,
    /// Hosts opened, with how many connections each.
    pub opened: Vec<(String, u64)>,
    /// The most recent refusals, newest last.
    pub refusals: Vec<Refused>,
    /// The ledger cannot be written: every connection is refused.
    pub ledger_unavailable: bool,
    /// Rows that could not be written.
    pub lost: u64,
}

/// How many refusals a run keeps for its card.
const REFUSALS_KEPT: usize = 20;
/// How many rows wait for the writer at once; past it a connection waits
/// for its turn (it never opens before its row is written).
const LEDGER_QUEUE: usize = 1024;
/// How long the end of a run waits for its connections to write their last
/// row.
const CLOSE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

type Pending = (EgressEntry, tokio::sync::oneshot::Sender<bool>);

/// The state of one run's proxy, shared by its connections.
pub(crate) struct RunState {
    pub(crate) run_id: String,
    pub(crate) token: Redacted<String>,
    pub(crate) list: Mutex<RunList>,
    pub(crate) masked: Vec<masking::Masked>,
    passed: Vec<(String, String)>,
    opened: Mutex<BTreeMap<String, u64>>,
    refused: Mutex<VecDeque<Refused>>,
    closed: AtomicBool,
    /// A write failed: from then on every connection is refused.
    broken: AtomicBool,
    /// Rows that could not be written.
    lost: AtomicU64,
    writer: tokio::sync::mpsc::Sender<Pending>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl RunState {
    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn ledger_broken(&self) -> bool {
        self.broken.load(Ordering::SeqCst)
    }

    /// Writes one row and waits until it is stored: `true` then. `false`
    /// when it could not be (the row is counted lost, and the ledger is
    /// broken from then on).
    pub(crate) async fn record(&self, row: &Row) -> bool {
        if row.decision == Decision::Allowed {
            *lock(&self.opened).entry(row.host.clone()).or_default() += 1;
        } else if row.decision == Decision::Refused {
            let mut refused = lock(&self.refused);
            if refused.len() >= REFUSALS_KEPT {
                refused.pop_front();
            }
            refused.push_back(Refused {
                at: row.at.clone(),
                host: row.host.clone(),
                port: row.port,
                reason: row.reason.to_string(),
            });
        }
        let (done, written) = tokio::sync::oneshot::channel();
        let stored = self
            .writer
            .send((row.entry(&self.run_id), done))
            .await
            .is_ok()
            && written.await.unwrap_or(false);
        if !stored {
            self.lost.fetch_add(1, Ordering::SeqCst);
            self.broken.store(true, Ordering::SeqCst);
        }
        stored
    }

    fn network(&self) -> RunNetwork {
        RunNetwork {
            run_id: Some(self.run_id.clone()),
            state: "filtered",
            hosts: lock(&self.list).shown(),
            opened: lock(&self.opened)
                .iter()
                .map(|(host, count)| (host.clone(), *count))
                .collect(),
            refusals: lock(&self.refused).iter().cloned().collect(),
            ledger_unavailable: self.ledger_broken(),
            lost: self.lost.load(Ordering::SeqCst),
        }
    }
}

/// How long a batch of rows waits for a busy database before the rows count
/// lost and the run's network closes (audit of C4.1, a reader held a few
/// seconds): each try is itself bounded by the pool's busy timeout (5 s).
pub(crate) const LEDGER_RETRY_FOR: std::time::Duration = std::time::Duration::from_secs(20);

/// Whether a ledger write failed because the database was busy (another
/// connection's lock): worth another try. Any other failure is final.
pub(crate) fn busy(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("database is locked")
        || error.contains("database table is locked")
        || error.contains("database is busy")
}

/// Stores `rows`, trying again with a growing delay while the database is
/// busy, until `retry_for` has gone by: `false` then (the rows are lost
/// and the run fails closed), or at once for any other failure. A batch
/// is one transaction, rolled back when it fails: a new try writes it
/// whole, never twice.
pub(crate) async fn write_with_retry(
    sink: &dyn LedgerSink,
    rows: &[EgressEntry],
    retry_for: std::time::Duration,
) -> bool {
    let deadline = std::time::Instant::now() + retry_for;
    let mut delay = std::time::Duration::from_millis(50);
    loop {
        match sink.write(rows).await {
            Ok(()) => return true,
            Err(error) if busy(&error) && std::time::Instant::now() + delay < deadline => {
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(std::time::Duration::from_secs(2));
            }
            Err(_) => return false,
        }
    }
}

/// The ledger's database in WAL mode, when it is not already: a reader
/// (the app, a backup, the person inspecting it) then no longer holds the
/// row's commit back. Best effort: the switch needs the database alone
/// for a moment, and a database another process holds stays as it is
/// (the writes then try again while it is busy).
pub(crate) async fn prefer_wal(pool: &sqlx_sqlite::SqlitePool) {
    let mode: Result<(String,), _> = sqlx::query_as::query_as("PRAGMA journal_mode")
        .fetch_one(pool)
        .await;
    if mode.is_ok_and(|(mode,)| mode.eq_ignore_ascii_case("wal")) {
        return;
    }
    let switched: Result<(String,), _> = sqlx::query_as::query_as("PRAGMA journal_mode = WAL")
        .fetch_one(pool)
        .await;
    match switched {
        Ok((mode,)) if mode.eq_ignore_ascii_case("wal") => {}
        Ok((mode,)) => eprintln!("the egress ledger's database stays in {mode} mode"),
        Err(error) => eprintln!("the egress ledger's database stays as it is: {error}"),
    }
}

/// The writer: takes the waiting rows in batches, stores them, and tells
/// each connection whether its row is stored.
async fn write_rows(mut queue: tokio::sync::mpsc::Receiver<Pending>, sink: Arc<dyn LedgerSink>) {
    while let Some(first) = queue.recv().await {
        let mut batch = vec![first];
        while batch.len() < 256 {
            match queue.try_recv() {
                Ok(next) => batch.push(next),
                Err(_) => break,
            }
        }
        let rows: Vec<EgressEntry> = batch.iter().map(|(row, _)| row.clone()).collect();
        let stored = write_with_retry(&*sink, &rows, LEDGER_RETRY_FOR).await;
        for (_, done) in batch {
            let _ = done.send(stored);
        }
    }
}

/// What a row says of its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Opened: written before the connection is.
    Allowed,
    /// Refused: written before the answer.
    Refused,
    /// The end of an opened connection: its bytes and duration.
    Closed,
}

impl Decision {
    fn word(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Refused => "refused",
            Self::Closed => "closed",
        }
    }
}

/// One row, as the ledger keeps it.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) at: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) method: &'static str,
    pub(crate) decision: Decision,
    pub(crate) reason: &'static str,
    pub(crate) status: u16,
    pub(crate) sent: u64,
    pub(crate) received: u64,
    pub(crate) duration_ms: u64,
}

/// The purpose a proxy row carries: the run, the port, the decision and
/// its reason. Distinct from the passthrough's `code run <id>` rows, which
/// the C4.2 measure counts.
pub(crate) fn purpose(run_id: &str, port: u16, decision: &str, reason: &str) -> String {
    format!("code egress {run_id} port {port}: {decision}, {reason}")
}

impl Row {
    fn entry(&self, run_id: &str) -> EgressEntry {
        EgressEntry {
            at: self.at.clone(),
            host: self.host.clone(),
            purpose: purpose(run_id, self.port, self.decision.word(), self.reason),
            method: self.method.to_string(),
            request_bytes: self.sent,
            response_bytes: self.received,
            status: Some(self.status),
            duration_ms: self.duration_ms,
            model: None,
            note_id: None,
        }
    }
}

/// How the proxy resolves a name and opens a connection. The app's is the
/// system's; a test's plays the network (`cfg(test)` only, so no build
/// carries a way around the judgment).
pub(crate) trait Net: Send + Sync + 'static {
    fn resolve(&self, name: &str, port: u16) -> BoxFuture<'_, std::io::Result<Vec<IpAddr>>>;
    fn connect(&self, address: SocketAddr)
        -> BoxFuture<'_, std::io::Result<tokio::net::TcpStream>>;
    /// This machine's networks, read again at each judgment.
    fn local_networks(&self) -> std::io::Result<Vec<local::Network>>;
}

/// The system's resolver and sockets.
pub(crate) struct SystemNet;

impl Net for SystemNet {
    fn resolve(&self, name: &str, port: u16) -> BoxFuture<'_, std::io::Result<Vec<IpAddr>>> {
        let name = name.to_string();
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), port)).await?;
            let mut addresses: Vec<IpAddr> = found.map(|address| address.ip()).collect();
            addresses.dedup();
            Ok(addresses)
        })
    }
    fn connect(
        &self,
        address: SocketAddr,
    ) -> BoxFuture<'_, std::io::Result<tokio::net::TcpStream>> {
        Box::pin(tokio::net::TcpStream::connect(address))
    }
    fn local_networks(&self) -> std::io::Result<Vec<local::Network>> {
        local::networks()
    }
}

/// The runs whose proxy lives in this process, by run id, for the card.
static RUNS: LazyLock<Mutex<HashMap<String, Weak<RunState>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `n` random bytes in hex.
pub(crate) fn random_hex(n: usize) -> String {
    use rand::RngCore as _;
    let mut bytes = vec![0u8; n];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A run's proxy, open while this lives. Closing it (`close`, or dropping
/// it) ends every connection still open, waits for their last rows, then
/// stops the listener; from then on the run's token is refused.
pub struct RunProxy {
    state: Arc<RunState>,
    port: u16,
    stop: tokio::sync::watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for RunProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunProxy")
            .field("run_id", &self.state.run_id)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// The address every client of the run is pointed at.
const NO_PROXY: &str = "127.0.0.1,localhost,::1";

impl RunProxy {
    /// Opens the run's proxy on a free loopback port, serving on a thread
    /// and a runtime of its own. Refused without a ledger, when a declared
    /// entry is not a row of `DECLARED_EGRESS`, an addition is not an exact
    /// public name, or a declared variable is not one that may be passed.
    pub fn open(run: RunEgress) -> Result<Self, OpenRefused> {
        Self::open_with(run, Arc::new(SystemNet), |name| std::env::var_os(name))
    }

    pub(crate) fn open_with(
        run: RunEgress,
        net: Arc<dyn Net>,
        read: impl Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Result<Self, OpenRefused> {
        let sink = run
            .ledger
            .clone()
            .ok_or_else(|| OpenRefused("the run has no egress ledger".into()))?;
        let mut list = RunList::from_declared(&run.declared).ok_or_else(|| {
            OpenRefused("a host the run names is not declared in egress.rs".into())
        })?;
        for host in &run.added {
            list.add(host)
                .map_err(|reason| OpenRefused(format!("{host} cannot be allowed: {reason}")))?;
        }
        for name in run.pass_env.iter().chain(&run.secret_env) {
            if !masking::maskable(name) {
                return Err(OpenRefused(format!(
                    "{name} is not a variable that can be declared for a run"
                )));
            }
        }
        let mut passed = Vec::new();
        for name in &run.pass_env {
            if run.secret_env.contains(name) {
                continue;
            }
            // Passed as written only when it is text with no provider key
            // in it (`child_env`'s rule for any value).
            if let Some(value) = read(name).and_then(|value| value.into_string().ok()) {
                if !crate::child_env::holds_provider_key(&value) {
                    passed.push((name.clone(), value));
                }
            }
        }
        let secrets: Vec<(String, Vec<String>)> = run
            .secret_env
            .iter()
            .map(|name| (name.clone(), masking::approved_for(name)))
            .collect();
        let (writer, queue) = tokio::sync::mpsc::channel(LEDGER_QUEUE);
        let state = Arc::new(RunState {
            run_id: run.run_id.clone(),
            token: Redacted::new(random_hex(24)),
            list: Mutex::new(list),
            masked: masking::stand_ins(&secrets, |name| read(name).is_some()),
            passed,
            opened: Mutex::new(BTreeMap::new()),
            refused: Mutex::new(VecDeque::new()),
            closed: AtomicBool::new(false),
            broken: AtomicBool::new(false),
            lost: AtomicU64::new(0),
            writer,
        });
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .map_err(|error| OpenRefused(format!("the run's proxy could not listen: {error}")))?;
        let port = listener
            .local_addr()
            .map_err(|error| OpenRefused(error.to_string()))?
            .port();
        let (stop, stopping) = tokio::sync::watch::channel(false);
        let serving = state.clone();
        let thread = std::thread::Builder::new()
            .name("subrosa-code-egress".into())
            .spawn(move || {
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime.block_on(async move {
                        let writer = tokio::spawn(write_rows(queue, sink));
                        server::serve(listener, serving, net, stopping).await;
                        writer.abort();
                    }),
                    Err(error) => tracing::warn!(%error, "a run's egress proxy did not start"),
                }
            })
            .map_err(|error| OpenRefused(error.to_string()))?;
        lock(&RUNS).insert(run.run_id, Arc::downgrade(&state));
        Ok(Self {
            state,
            port,
            stop,
            thread: Some(thread),
        })
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.state.run_id
    }

    /// The proxy's address with the run's token, as clients read it.
    fn url(&self) -> String {
        format!(
            "http://run:{}@127.0.0.1:{}",
            self.state.token.expose_str(),
            self.port
        )
    }

    /// What the run's runtime is started with, beside the closed list of
    /// the person's environment: the proxy for every protocol in both
    /// cases, the loopback left out (the kernel bounds it by port), Node
    /// told to read them, the variables the person declared for the run,
    /// and each secret's stand-in in place of its value.
    #[must_use]
    pub fn env(&self) -> Vec<(String, String)> {
        let url = self.url();
        let mut env: Vec<(String, String)> = [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ]
        .iter()
        .map(|name| ((*name).to_string(), url.clone()))
        .collect();
        env.push(("NO_PROXY".into(), NO_PROXY.into()));
        env.push(("no_proxy".into(), NO_PROXY.into()));
        env.push(("NODE_USE_ENV_PROXY".into(), "1".into()));
        env.extend(self.state.passed.iter().cloned());
        for masked in &self.state.masked {
            env.push((masked.name.clone(), masked.stand_in.clone()));
        }
        env
    }

    /// Allows `host` for this run only. Refused for a wildcard, an address,
    /// or a reserved name; the judgment still refuses what it resolves to
    /// when that is not public.
    pub fn allow_for_run(&self, host: &str) -> Result<String, String> {
        lock(&self.state.list)
            .add(host)
            .map_err(|reason| reason.to_string())
    }

    #[must_use]
    pub fn network(&self) -> RunNetwork {
        self.state.network()
    }

    /// Rows that could not be written so far.
    #[must_use]
    pub fn lost(&self) -> u64 {
        self.state.lost.load(Ordering::SeqCst)
    }

    /// Ends the run's network: every connection still open is closed and
    /// its last row written (for `CLOSE_GRACE` at most), then the listener
    /// stops. Returns the rows that could not be written over the run.
    pub fn close(mut self) -> u64 {
        self.shut();
        self.lost()
    }

    fn shut(&mut self) {
        self.state.closed.store(true, Ordering::SeqCst);
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let mut runs = lock(&RUNS);
        if runs
            .get(&self.state.run_id)
            .is_some_and(|known| known.as_ptr() == Arc::as_ptr(&self.state))
        {
            runs.remove(&self.state.run_id);
        }
    }
}

impl Drop for RunProxy {
    fn drop(&mut self) {
        self.shut();
    }
}

/// The live run `run_id`'s proxy state in this process, if any.
pub(crate) fn live(run_id: &str) -> Option<Arc<RunState>> {
    lock(&RUNS).get(run_id).and_then(Weak::upgrade)
}

/// A row saying how many rows of the run could not be written, for the
/// end of a run that lost some: the P4 gate fails on it.
#[must_use]
pub fn lost_row(run_id: &str, lost: u64) -> EgressEntry {
    EgressEntry {
        at: chrono::Utc::now().to_rfc3339(),
        host: "-".into(),
        purpose: format!("code egress {run_id} lost: {lost} rows could not be written"),
        method: "-".into(),
        request_bytes: 0,
        response_bytes: 0,
        status: None,
        duration_ms: 0,
        model: None,
        note_id: None,
    }
}
