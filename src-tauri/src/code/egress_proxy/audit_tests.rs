//! The independent audit's essays of lot C4.1 (`_pilot/audit-c41/essais`),
//! kept as non-regression tests (ADR-0127 addendum): each `defect_*` essay
//! is turned around into what must hold now; the `holds_*` ones are kept as
//! they were. Server essays play the network: nothing leaves the machine.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::tests::client_hello;
use super::{BoxFuture, MemoryLedger, Net, RunEgress, RunProxy};

#[derive(Default)]
struct Played {
    answers: Mutex<HashMap<String, Vec<IpAddr>>>,
    routes: Mutex<HashMap<IpAddr, SocketAddr>>,
    connected: Mutex<Vec<SocketAddr>>,
}

impl Played {
    fn answer(&self, name: &str, ips: &[&str]) {
        self.answers.lock().unwrap().insert(
            name.into(),
            ips.iter().map(|ip| ip.parse().unwrap()).collect(),
        );
    }
    fn route(&self, public: &str, to: SocketAddr) {
        self.routes
            .lock()
            .unwrap()
            .insert(public.parse().unwrap(), to);
    }
}

impl Net for Played {
    fn resolve(&self, name: &str, _port: u16) -> BoxFuture<'_, std::io::Result<Vec<IpAddr>>> {
        let answer = self
            .answers
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(answer) })
    }
    fn local_networks(&self) -> std::io::Result<Vec<super::local::Network>> {
        Ok(vec![("127.0.0.1".parse().unwrap(), 8)])
    }
    fn connect(&self, address: SocketAddr) -> BoxFuture<'_, std::io::Result<TcpStream>> {
        self.connected.lock().unwrap().push(address);
        let routed = self.routes.lock().unwrap().get(&address.ip()).copied();
        Box::pin(async move {
            match routed {
                Some(local) => TcpStream::connect(local).await,
                None => Err(std::io::Error::other("not routed")),
            }
        })
    }
}

/// A server that keeps what it gets and answers `answer` after a pause.
async fn upstream(answer: &'static [u8]) -> (SocketAddr, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let keep = received.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let keep = keep.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 65536];
                while let Ok(Ok(read)) =
                    tokio::time::timeout(Duration::from_millis(400), stream.read(&mut buffer)).await
                {
                    if read == 0 {
                        break;
                    }
                    keep.lock().unwrap().extend_from_slice(&buffer[..read]);
                }
                let _ = stream.write_all(answer).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (address, received)
}

/// A server that accepts and holds every connection open, reading.
async fn holding_upstream() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                while let Ok(read) = stream.read(&mut buffer).await {
                    if read == 0 {
                        break;
                    }
                }
            });
        }
    });
    address
}

static LEDGERS: std::sync::LazyLock<Mutex<HashMap<String, Arc<MemoryLedger>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Opens `run` over `net`, its ledger in memory, `NPM_TOKEN` declared
/// secret.
fn open(mut run: RunEgress, net: Arc<Played>) -> RunProxy {
    let ledger = Arc::new(MemoryLedger::default());
    LEDGERS
        .lock()
        .unwrap()
        .insert(run.run_id.clone(), ledger.clone());
    run.ledger = Some(ledger);
    run.secret_env.push("NPM_TOKEN".into());
    RunProxy::open_with(run, net, |name| {
        (name == "NPM_TOKEN").then(|| std::ffi::OsString::from("npm_real_value"))
    })
    .unwrap()
}

fn ledger_of(run: &str) -> Arc<MemoryLedger> {
    LEDGERS.lock().unwrap()[run].clone()
}

fn rows_of(run: &str) -> Vec<crate::egress_ledger::EgressEntry> {
    ledger_of(run).rows.lock().unwrap().clone()
}

fn env_of(proxy: &RunProxy) -> HashMap<String, String> {
    proxy.env().into_iter().collect()
}

fn token(proxy: &RunProxy) -> String {
    url::Url::parse(&env_of(proxy)["HTTPS_PROXY"])
        .unwrap()
        .password()
        .unwrap()
        .to_string()
}

fn auth(token: &str) -> String {
    use base64::Engine as _;
    format!(
        "Proxy-Authorization: Basic {}\r\n",
        base64::engine::general_purpose::STANDARD.encode(format!("run:{token}"))
    )
}

fn connect_head(target: &str, token: &str) -> String {
    format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{}\r\n",
        auth(token)
    )
}

async fn ask(port: u16, head: &[u8], then: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(head).await.unwrap();
    if !then.is_empty() {
        let mut first = vec![0u8; 256];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut first))
            .await
            .unwrap()
            .unwrap();
        let answer = String::from_utf8_lossy(&first[..read]).to_string();
        if !answer.starts_with("HTTP/1.1 200") {
            return answer;
        }
        let _ = stream.write_all(then).await;
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut rest)).await;
        return answer + &String::from_utf8_lossy(&rest);
    }
    let mut all = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut all)).await;
    String::from_utf8_lossy(&all).to_string()
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(250)).await;
}

/// A ClientHello naming `host`, with `extra` extensions after the name.
fn hello_with(host: &str, extra: &[(u16, &[u8])]) -> Vec<u8> {
    let mut extensions = Vec::new();
    let entry_len = 3 + host.len();
    extensions.extend_from_slice(&0u16.to_be_bytes());
    extensions.extend_from_slice(&((entry_len + 2) as u16).to_be_bytes());
    extensions.extend_from_slice(&(entry_len as u16).to_be_bytes());
    extensions.push(0);
    extensions.extend_from_slice(&(host.len() as u16).to_be_bytes());
    extensions.extend_from_slice(host.as_bytes());
    for (kind, data) in extra {
        extensions.extend_from_slice(&kind.to_be_bytes());
        extensions.extend_from_slice(&(data.len() as u16).to_be_bytes());
        extensions.extend_from_slice(data);
    }
    let mut body = vec![0x03, 0x03];
    body.extend_from_slice(&[7u8; 32]);
    body.push(0);
    body.extend_from_slice(&[0x00, 0x02, 0x13, 0x01]);
    body.extend_from_slice(&[0x01, 0x00]);
    body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
    body.extend_from_slice(&extensions);
    let mut handshake = vec![0x01];
    handshake.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    handshake.extend_from_slice(&body);
    let mut record = vec![0x16, 0x03, 0x01];
    record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
    record.extend_from_slice(&handshake);
    record
}

/// D1, turned: a tunnel still open at the run's end is closed, and its
/// rows (its opening, written before the host was contacted, and its end)
/// are in the ledger before the proxy stops.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_a_tunnel_open_at_the_runs_end_has_its_rows() {
    let net = Arc::new(Played::default());
    let server = holding_upstream().await;
    net.answer("api.audit-c41.dev", &["93.184.216.34"]);
    net.route("93.184.216.34", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-open-at-end".into(),
            added: vec!["api.audit-c41.dev".into()],
            ..Default::default()
        },
        net.clone(),
    );
    let mut client = TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    client
        .write_all(connect_head("api.audit-c41.dev:443", &token(&proxy)).as_bytes())
        .await
        .unwrap();
    let mut first = vec![0u8; 128];
    let read = client.read(&mut first).await.unwrap();
    assert!(String::from_utf8_lossy(&first[..read]).starts_with("HTTP/1.1 200"));
    client
        .write_all(&client_hello(Some("api.audit-c41.dev")))
        .await
        .unwrap();
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        client.write_all(b"application-data").await.unwrap();
    }
    assert_eq!(net.connected.lock().unwrap().len(), 1);
    // The opening row is there while the tunnel is still open.
    assert!(rows_of("audit-open-at-end")
        .iter()
        .any(|row| row.purpose.ends_with("allowed, added for this run")));
    let lost = tokio::task::spawn_blocking(move || proxy.close())
        .await
        .unwrap();
    assert_eq!(lost, 0);
    let rows = rows_of("audit-open-at-end");
    let closed: Vec<_> = rows
        .iter()
        .filter(|row| row.purpose.ends_with("closed, ended by the run's end"))
        .collect();
    assert_eq!(closed.len(), 1, "{rows:#?}");
    assert!(closed[0].request_bytes >= 5 * 16);
}

/// D2, turned: past 64 connections the 503 has its row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_a_refusal_past_64_connections_has_its_row() {
    let net = Arc::new(Played::default());
    let proxy = open(
        RunEgress {
            run_id: "audit-overflow".into(),
            ..Default::default()
        },
        net,
    );
    let mut idle = Vec::new();
    for _ in 0..64 {
        idle.push(
            TcpStream::connect(("127.0.0.1", proxy.port()))
                .await
                .unwrap(),
        );
    }
    settle().await;
    let answer = ask(
        proxy.port(),
        connect_head("exfil.example.org:443", &token(&proxy)).as_bytes(),
        &[],
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    settle().await;
    let rows = rows_of("audit-overflow");
    assert!(
        rows.iter()
            .any(|row| row.status == Some(503)
                && row.purpose.ends_with("refused, too many connections")),
        "{rows:#?}"
    );
    drop(idle);
}

/// D3, turned: 10 000 empty connections are 10 000 rows, and the row of
/// the connection that reached a host stays; the proxy still serves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_ten_thousand_empty_connections_are_ten_thousand_rows() {
    // The default soft limit on Linux is 1 024 descriptors for the whole
    // test binary: connections that wait to be closed would run it out here
    // and, worse, in every test running beside this one (`EMFILE`, "unable
    // to open database file"). The limit it found is put back when the
    // guard drops, at the end of the test.
    #[cfg(unix)]
    let _open_files = crate::test_settle::raise_open_files(65_536);
    let net = Arc::new(Played::default());
    let (server, _) = upstream(b"server-bytes").await;
    net.answer("api.audit-c41.dev", &["93.184.216.34"]);
    net.route("93.184.216.34", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-flood".into(),
            added: vec!["api.audit-c41.dev".into()],
            ..Default::default()
        },
        net,
    );
    let hello = client_hello(Some("api.audit-c41.dev"));
    let answer = ask(
        proxy.port(),
        connect_head("api.audit-c41.dev:443", &token(&proxy)).as_bytes(),
        &hello,
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    for _ in 0..10_000 {
        let stream = TcpStream::connect(("127.0.0.1", proxy.port()))
            .await
            .unwrap();
        drop(stream);
    }
    // The proxy reads the 10 000 closed connections at its own pace, each
    // one holding one of its places until then: a request made at once can
    // be refused for want of a place (503), which says nothing of what it
    // is asked. Wait until every one has its row (they are what this test
    // counts below), then ask.
    let handled = || {
        rows_of("audit-flood")
            .iter()
            .filter(|row| {
                row.purpose.ends_with("refused, unreadable request")
                    || row.purpose.ends_with("refused, too many connections")
            })
            .count()
    };
    crate::test_settle::until_async("every empty connection to be handled", || async {
        handled() >= 10_000
    })
    .await;
    let again = ask(
        proxy.port(),
        connect_head("exfil.example.org:443", &token(&proxy)).as_bytes(),
        &[],
    )
    .await;
    assert!(again.starts_with("HTTP/1.1 403"), "{again}");
    let lost = tokio::task::spawn_blocking(move || proxy.close())
        .await
        .unwrap();
    assert_eq!(lost, 0);
    let rows = rows_of("audit-flood");
    let empty = rows
        .iter()
        .filter(|row| {
            row.purpose.ends_with("refused, unreadable request")
                || row.purpose.ends_with("refused, too many connections")
        })
        .count();
    assert_eq!(empty, 10_000);
    assert!(rows
        .iter()
        .any(|row| row.purpose.ends_with("allowed, added for this run")));
    assert!(rows
        .iter()
        .any(|row| row.purpose.ends_with("closed, ended")));
}

/// D10, turned: a ledger that cannot be written refuses every connection,
/// counts what it lost, and the card says so; nothing is contacted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_a_ledger_that_cannot_be_written_refuses_everything() {
    let net = Arc::new(Played::default());
    let (server, received) = upstream(b"server-bytes").await;
    net.answer("api.audit-c41.dev", &["93.184.216.34"]);
    net.route("93.184.216.34", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-no-ledger".into(),
            added: vec!["api.audit-c41.dev".into()],
            ..Default::default()
        },
        net.clone(),
    );
    ledger_of("audit-no-ledger")
        .refuse
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let hello = client_hello(Some("api.audit-c41.dev"));
    for _ in 0..3 {
        let answer = ask(
            proxy.port(),
            connect_head("api.audit-c41.dev:443", &token(&proxy)).as_bytes(),
            &hello,
        )
        .await;
        assert!(!answer.contains("server-bytes"), "{answer}");
    }
    assert!(net.connected.lock().unwrap().is_empty());
    assert!(received.lock().unwrap().is_empty());
    let network = proxy.network();
    assert!(network.ledger_unavailable);
    assert!(network.lost > 0);
    // Even once the ledger is back, the run stays refused: what was lost is
    // lost, and the run fails on it.
    ledger_of("audit-no-ledger")
        .refuse
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let answer = ask(
        proxy.port(),
        connect_head("api.audit-c41.dev:443", &token(&proxy)).as_bytes(),
        &[],
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    assert!(answer.contains("egress ledger unavailable"), "{answer}");
    let lost = tokio::task::spawn_blocking(move || proxy.close())
        .await
        .unwrap();
    assert!(lost > 0);
}

/// D4, turned: a malformed host is never written as the client typed it.
#[tokio::test]
async fn holds_a_malformed_host_is_not_copied_to_the_ledger() {
    let net = Arc::new(Played::default());
    let proxy = open(
        RunEgress {
            run_id: "audit-malformed".into(),
            ..Default::default()
        },
        net,
    );
    let answer = ask(
        proxy.port(),
        b"CONNECT the%20secret%20is%20hunter2:443 HTTP/1.1\r\n\r\n",
        &[],
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    settle().await;
    let rows = rows_of("audit-malformed");
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].host, "-");
    assert!(!rows.iter().any(|row| row.purpose.contains("hunter2")));
}

/// D5, turned: a bare CR (or any control byte) in a head refuses the
/// request; nothing reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_a_bare_cr_refuses_the_request() {
    let net = Arc::new(Played::default());
    let (server, received) = upstream(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await;
    net.answer("plain.audit-c41.dev", &["93.184.216.35"]);
    net.route("93.184.216.35", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-bare-cr".into(),
            added: vec!["plain.audit-c41.dev".into()],
            ..Default::default()
        },
        net,
    );
    let body = "0\r\n\r\nGET /second HTTP/1.1\r\nHost: other.vhost\r\n\r\n";
    for smuggle in [
        "X-A: 1\rTransfer-Encoding: chunked\r\n",
        "X-A: 1\0\r\n",
        "X-A: 1\nX-B: 2\r\n",
        " folded: line\r\n",
    ] {
        let head = format!(
            "POST http://plain.audit-c41.dev/ HTTP/1.1\r\nHost: plain.audit-c41.dev\r\n{smuggle}Content-Length: {}\r\n{}\r\n{body}",
            body.len(),
            auth(&token(&proxy))
        );
        let answer = ask(proxy.port(), head.as_bytes(), &[]).await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{smuggle:?}: {answer}");
    }
    settle().await;
    assert!(received.lock().unwrap().is_empty());
}

/// D6, turned: an encrypted ClientHello (ECH) is refused, whatever its
/// outer name; nothing reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_an_encrypted_client_hello_is_refused() {
    let net = Arc::new(Played::default());
    let (server, received) = upstream(b"server-bytes").await;
    net.answer("front.audit-c41.dev", &["93.184.216.36"]);
    net.route("93.184.216.36", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-ech".into(),
            added: vec!["front.audit-c41.dev".into()],
            ..Default::default()
        },
        net.clone(),
    );
    for extension in [0xfe0d_u16, 0xfd00] {
        let hello = hello_with("front.audit-c41.dev", &[(extension, &[0u8; 64])]);
        let answer = ask(
            proxy.port(),
            connect_head("front.audit-c41.dev:443", &token(&proxy)).as_bytes(),
            &hello,
        )
        .await;
        assert!(!answer.contains("server-bytes"), "{answer}");
    }
    assert!(net.connected.lock().unwrap().is_empty());
    assert!(received.lock().unwrap().is_empty());
    settle().await;
    assert!(rows_of("audit-ech")
        .iter()
        .all(|row| row.purpose.ends_with("refused, no readable TLS name")));
}

/// D7, turned: the stand-in in base64 or in capitals in a plain body is
/// refused, and the server never gets it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_a_stand_in_in_another_spelling_is_refused() {
    use base64::Engine as _;
    let net = Arc::new(Played::default());
    let (server, received) = upstream(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await;
    net.answer("plain.audit-c41.dev", &["93.184.216.35"]);
    net.route("93.184.216.35", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-mask".into(),
            added: vec!["plain.audit-c41.dev".into()],
            ..Default::default()
        },
        net,
    );
    let stand_in = env_of(&proxy)["NPM_TOKEN"].clone();
    for spelled in [
        base64::engine::general_purpose::STANDARD.encode(&stand_in),
        stand_in.to_ascii_uppercase(),
        stand_in.replace('-', "%2D"),
    ] {
        let body = format!("a={spelled}");
        let head = format!(
            "POST http://plain.audit-c41.dev/ HTTP/1.1\r\nContent-Length: {}\r\n{}\r\n{body}",
            body.len(),
            auth(&token(&proxy))
        );
        let answer = ask(proxy.port(), head.as_bytes(), &[]).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{spelled}: {answer}");
    }
    let got = String::from_utf8_lossy(&received.lock().unwrap()).to_string();
    assert!(
        !got.to_ascii_lowercase().contains("subrosa-masked"),
        "{got}"
    );
}

/// D8, turned: no credential is masked unless declared, and none enters
/// the run's own variables: the run's environment is a closed list
/// (`tests::the_runs_environment_is_a_closed_list`).
#[test]
fn holds_no_credential_enters_unless_declared() {
    let proxy = RunProxy::open_with(
        RunEgress {
            run_id: "audit-mask-names".into(),
            ledger: Some(super::tests::memory()),
            ..Default::default()
        },
        Arc::new(Played::default()),
        |_| Some("real".into()),
    )
    .unwrap();
    let env = env_of(&proxy);
    for name in [
        "NPM_TOKEN",
        "NODE_AUTH_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "HOMEBREW_GITHUB_API_TOKEN",
        "npm_config__authToken",
        "NPM_CONFIG__AUTH",
        "CARGO_REGISTRY_TOKEN",
    ] {
        assert!(!env.contains_key(name), "{name}");
    }
    assert!(!env.values().any(|value| value == "real"));
}

/// H1: what must be refused at the door is: another port, no token, a
/// wrong token, another run's token, two Proxy-Authorization headers, a
/// lowercase connect, an Upgrade on a plain request carrying more bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_the_door_refuses_ports_tokens_and_tricks() {
    let net = Arc::new(Played::default());
    let (server, received) = upstream(b"HTTP/1.1 101 Switching\r\n\r\n").await;
    net.answer("api.audit-c41.dev", &["93.184.216.34"]);
    net.route("93.184.216.34", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-door".into(),
            added: vec!["api.audit-c41.dev".into()],
            ..Default::default()
        },
        net.clone(),
    );
    let other = open(
        RunEgress {
            run_id: "audit-door-other".into(),
            added: vec!["api.audit-c41.dev".into()],
            ..Default::default()
        },
        net.clone(),
    );
    let ours = token(&proxy);
    let cases: Vec<(String, &str)> = vec![
        (connect_head("api.audit-c41.dev:22", &ours), "403"),
        (connect_head("api.audit-c41.dev:8443", &ours), "403"),
        (connect_head("api.audit-c41.dev:80", &ours), "403"),
        (
            "CONNECT api.audit-c41.dev:443 HTTP/1.1\r\n\r\n".into(),
            "407",
        ),
        (connect_head("api.audit-c41.dev:443", "guess"), "407"),
        (connect_head("api.audit-c41.dev:443", &token(&other)), "407"),
        (
            format!(
                "CONNECT api.audit-c41.dev:443 HTTP/1.1\r\n{}{}\r\n",
                auth(&ours),
                auth(&ours)
            ),
            "407",
        ),
        (
            format!(
                "connect api.audit-c41.dev:443 HTTP/1.1\r\n{}\r\n",
                auth(&ours)
            ),
            "400",
        ),
        (connect_head("127.0.0.1:443", &ours), "403"),
        (connect_head("1.1.1.1:443", &ours), "403"),
        (connect_head("[::]:443", &ours), "403"),
        (connect_head("0.0.0.0:443", &ours), "403"),
        (connect_head("[64:ff9b::808:808]:443", &ours), "403"),
        (
            connect_head(&format!("127.0.0.1:{}", other.port()), &ours),
            "403",
        ),
        (connect_head("API.AUDIT-C41.DEV.:22", &ours), "403"),
    ];
    for (head, expected) in &cases {
        let answer = ask(proxy.port(), head.as_bytes(), &[]).await;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {expected}")),
            "{head:?} -> {answer:?}"
        );
    }
    // Upgrade on a plain request: what follows the (empty) body never goes.
    let head = format!(
        "GET http://api.audit-c41.dev/ws HTTP/1.1\r\nHost: api.audit-c41.dev\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n{}\r\nAFTER-THE-UPGRADE",
        auth(&ours)
    );
    let mut stream = TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = stream.write_all(b"MORE-AFTER-101").await;
    let mut all = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut all)).await;
    let got = String::from_utf8_lossy(&received.lock().unwrap()).to_string();
    eprintln!("upgrade: the server received {got:?}");
    assert!(!got.contains("AFTER-THE-UPGRADE") && !got.contains("MORE-AFTER-101"));
    assert!(got.contains("Connection: close") && !got.contains("Connection: Upgrade"));
    settle().await;
    let rows = rows_of("audit-door");
    assert!(
        rows.len() >= cases.len(),
        "every refusal is a row: {rows:#?}"
    );
    let _ = rows_of("audit-door-other");
    drop(other);
}

/// H2: names are one form: case, final dot, full-width letters and
/// punycode all reach the same listed host, and the row names it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holds_a_name_in_any_spelling_is_one_name() {
    let net = Arc::new(Played::default());
    let (server, _) = upstream(b"ok").await;
    net.answer("xn--bcher-kva.de", &["93.184.216.37"]);
    net.route("93.184.216.37", server);
    let proxy = open(
        RunEgress {
            run_id: "audit-names".into(),
            added: vec!["bücher.de".into()],
            ..Default::default()
        },
        net,
    );
    for (target, sni) in [
        ("BÜCHER.DE:443", "xn--bcher-kva.de"),
        ("xn--bcher-kva.de.:443", "XN--BCHER-KVA.DE."),
        ("ｂüｃｈｅｒ.ｄｅ:443", "xn--bcher-kva.de"),
    ] {
        let answer = ask(
            proxy.port(),
            connect_head(target, &token(&proxy)).as_bytes(),
            &client_hello(Some(sni)),
        )
        .await;
        assert!(answer.ends_with("ok"), "{target}: {answer}");
    }
    // A name two dots long, or with a label too long, is no name.
    for bad in ["xn--bcher-kva.de..:443", "a..de:443"] {
        let answer = ask(
            proxy.port(),
            connect_head(bad, &token(&proxy)).as_bytes(),
            &[],
        )
        .await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{bad}: {answer}");
    }
    settle().await;
    let rows = rows_of("audit-names");
    assert!(rows
        .iter()
        .filter(|row| row.status == Some(200))
        .all(|row| row.host == "xn--bcher-kva.de"));
}

/// The address rule, over the ranges the brief names and a few more.
#[test]
fn holds_and_gaps_of_the_address_rule() {
    let refused = |text: &str| super::address::refused(text.parse().unwrap());
    for text in [
        "0.0.0.0",
        "::",
        "::1",
        "127.0.0.2",
        "::ffff:127.0.0.1",
        "::ffff:8.8.8.8",
        "::8.8.8.8",
        "64:ff9b::8.8.8.8",
        "64:ff9b::7f00:1",
        "64:ff9b:1:7f00:0:100::",
        "2002:7f00:1::1",
        "2002:808:808::1",
        "2001:0:4136:e378:8000:63bf:3fff:fdd2",
        "100.64.0.1",
        "192.0.0.8",
        "198.18.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "224.0.0.251",
        "169.254.169.254",
        "fe80::1",
        "fd00:ec2::254",
        "ff02::fb",
        "2001:db8::1",
        "fec0::1",
        "100::1",
    ] {
        assert!(refused(text).is_some(), "{text} must be refused");
    }
    // The special blocks inside 2000::/3 (D13): refused now.
    for text in [
        "2001:2::1",
        "2001:10::1",
        "2001:20::1",
        "3fff::1",
        "5f00::1",
        "2001:1ff::1",
    ] {
        assert!(refused(text).is_some(), "{text} must be refused");
    }
    // And a public address next to them is not.
    for text in ["2001:200::1", "2001:4860::8888", "2c0f:f248::1"] {
        assert!(refused(text).is_none(), "{text} is public");
    }
}
