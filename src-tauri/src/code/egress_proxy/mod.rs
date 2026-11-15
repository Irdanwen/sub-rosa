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
//! - Every connection is one row of the egress ledger (host, port, run,
//!   decision and reason, the bytes each way, never a byte of content).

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
#[cfg(target_os = "macos")]
mod jail_tests;
#[cfg(test)]
mod server_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use serde::Serialize;

use crate::redacted::Redacted;

pub(crate) use policy::RunList;

/// What a run's proxy is opened with.
#[derive(Clone, Debug, Default)]
pub struct RunEgress {
    pub run_id: String,
    /// Rows of `DECLARED_EGRESS` (as written there) that serve the run.
    pub declared: Vec<&'static str>,
    /// Exact host names the person allowed for this run.
    pub added: Vec<String>,
    /// Credential variables the person declares, with the hosts approved
    /// for each, masked beside the defaults.
    pub masked: Vec<(String, Vec<String>)>,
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
    /// network is not this run's: the app's shared runtime), `noSandbox`.
    pub state: &'static str,
    /// What the run may open: declared entries, then the person's.
    pub hosts: Vec<String>,
    /// Hosts opened, with how many connections each.
    pub opened: Vec<(String, u64)>,
    /// The most recent refusals, newest last.
    pub refusals: Vec<Refused>,
}

/// How many refusals a run keeps for its card.
const REFUSALS_KEPT: usize = 20;

/// The state of one run's proxy, shared by its connections.
pub(crate) struct RunState {
    pub(crate) run_id: String,
    pub(crate) token: Redacted<String>,
    pub(crate) list: Mutex<RunList>,
    pub(crate) masked: Vec<masking::Masked>,
    opened: Mutex<BTreeMap<String, u64>>,
    refused: Mutex<VecDeque<Refused>>,
    closed: AtomicBool,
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

    /// One connection's decision: kept for the card, and a ledger row.
    pub(crate) fn note(&self, row: &Row) {
        if row.allowed {
            *lock(&self.opened).entry(row.host.clone()).or_default() += 1;
        } else {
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
        crate::egress_ledger::record(row.entry(&self.run_id));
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
        }
    }
}

/// One connection, as the ledger keeps it.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) at: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) method: &'static str,
    pub(crate) allowed: bool,
    pub(crate) reason: &'static str,
    pub(crate) status: u16,
    pub(crate) sent: u64,
    pub(crate) received: u64,
    pub(crate) duration_ms: u64,
}

/// The purpose a proxy row carries: the run, the port, the decision and
/// its reason. Distinct from the passthrough's `code run <id>` rows, which
/// the C4.2 measure counts.
pub(crate) fn purpose(run_id: &str, port: u16, allowed: bool, reason: &str) -> String {
    let decision = if allowed { "allowed" } else { "refused" };
    format!("code egress {run_id} port {port}: {decision}, {reason}")
}

impl Row {
    fn entry(&self, run_id: &str) -> crate::egress_ledger::EgressEntry {
        crate::egress_ledger::EgressEntry {
            at: self.at.clone(),
            host: self.host.clone(),
            purpose: purpose(run_id, self.port, self.allowed, self.reason),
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

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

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

/// A run's proxy, open while this lives. Dropping it closes the run (its
/// token is refused from then on) and stops its listener.
pub struct RunProxy {
    state: Arc<RunState>,
    port: u16,
    stop: Arc<tokio::sync::Notify>,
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
    /// and a runtime of its own. Refused when a declared entry is not a row
    /// of `DECLARED_EGRESS`, or an addition is not an exact public name.
    pub fn open(run: RunEgress) -> Result<Self, OpenRefused> {
        Self::open_with(run, Arc::new(SystemNet), |name| {
            std::env::var_os(name).is_some()
        })
    }

    pub(crate) fn open_with(
        run: RunEgress,
        net: Arc<dyn Net>,
        present: impl Fn(&str) -> bool,
    ) -> Result<Self, OpenRefused> {
        let mut list = RunList::from_declared(&run.declared).ok_or_else(|| {
            OpenRefused("a host the run names is not declared in egress.rs".into())
        })?;
        for host in &run.added {
            list.add(host)
                .map_err(|reason| OpenRefused(format!("{host} cannot be allowed: {reason}")))?;
        }
        let mut names: Vec<(String, Vec<String>)> = masking::DEFAULT_MASKED
            .iter()
            .map(|(name, hosts)| {
                (
                    (*name).to_string(),
                    hosts.iter().map(|h| (*h).to_string()).collect(),
                )
            })
            .collect();
        for (name, hosts) in &run.masked {
            if !masking::maskable(name) {
                return Err(OpenRefused(format!(
                    "{name} is not a variable that can be masked"
                )));
            }
            names.retain(|(known, _)| known != name);
            names.push((name.clone(), hosts.clone()));
        }
        let state = Arc::new(RunState {
            run_id: run.run_id.clone(),
            token: Redacted::new(random_hex(24)),
            list: Mutex::new(list),
            masked: masking::stand_ins(&names, present),
            opened: Mutex::new(BTreeMap::new()),
            refused: Mutex::new(VecDeque::new()),
            closed: AtomicBool::new(false),
        });
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .map_err(|error| OpenRefused(format!("the run's proxy could not listen: {error}")))?;
        let port = listener
            .local_addr()
            .map_err(|error| OpenRefused(error.to_string()))?
            .port();
        let stop = Arc::new(tokio::sync::Notify::new());
        let (serving, stopping) = (state.clone(), stop.clone());
        std::thread::Builder::new()
            .name("subrosa-code-egress".into())
            .spawn(move || {
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime.block_on(async move {
                        tokio::select! {
                            () = server::serve(listener, serving, net) => {}
                            () = stopping.notified() => {}
                        }
                    }),
                    Err(error) => tracing::warn!(%error, "a run's egress proxy did not start"),
                }
            })
            .map_err(|error| OpenRefused(error.to_string()))?;
        lock(&RUNS).insert(run.run_id, Arc::downgrade(&state));
        Ok(Self { state, port, stop })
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

    /// What the run's runtime is started with: the proxy for every
    /// protocol in both cases, the loopback left out (the kernel bounds it
    /// by port), Node told to read them, and each masked credential's
    /// stand-in in place of its value.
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
}

impl Drop for RunProxy {
    fn drop(&mut self) {
        self.state.closed.store(true, Ordering::SeqCst);
        self.stop.notify_one();
        let mut runs = lock(&RUNS);
        if runs
            .get(&self.state.run_id)
            .is_some_and(|known| known.as_ptr() == Arc::as_ptr(&self.state))
        {
            runs.remove(&self.state.run_id);
        }
    }
}

/// The live run `run_id`'s proxy state in this process, if any.
pub(crate) fn live(run_id: &str) -> Option<Arc<RunState>> {
    lock(&RUNS).get(run_id).and_then(Weak::upgrade)
}

/// Writes the ledger rows buffered in this process to the app's database
/// (the code CLI has no app to flush them): `Err` with the rows' count
/// when they could not be written.
pub async fn flush_ledger(pool: &sqlx_sqlite::SqlitePool) -> Result<usize, usize> {
    let (entries, _) = crate::egress_ledger::drain();
    let mut written = 0;
    for entry in &entries {
        let done = sqlx::query::query(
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
        .execute(pool)
        .await;
        if done.is_ok() {
            written += 1;
        }
    }
    if written == entries.len() {
        Ok(written)
    } else {
        Err(entries.len() - written)
    }
}
