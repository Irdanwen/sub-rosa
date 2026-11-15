//! The proxy over real loopback sockets, with a played network: the
//! resolver answers what the test says, and a "public" address the test
//! routes reaches a server of the test on the loopback. Nothing leaves the
//! machine.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::tests::client_hello;
use super::{BoxFuture, Net, RunEgress, RunProxy};

/// The played network: successive answers per name, the routes from a
/// public address to the test's server, and what was asked of it.
#[derive(Default)]
struct Played {
    answers: Mutex<HashMap<String, Vec<Vec<IpAddr>>>>,
    routes: Mutex<HashMap<IpAddr, SocketAddr>>,
    resolved: Mutex<Vec<String>>,
    connected: Mutex<Vec<SocketAddr>>,
    /// This machine's networks as the test plays them; `None` unreadable.
    local: Mutex<Option<Vec<super::local::Network>>>,
}

impl Played {
    fn with_local(networks: &[(&str, u8)]) -> Self {
        let played = Self::default();
        *played.local.lock().unwrap() = Some(
            networks
                .iter()
                .map(|(ip, prefix)| (ip.parse().unwrap(), *prefix))
                .collect(),
        );
        played
    }
}

impl Played {
    fn answer(&self, name: &str, answers: &[&[&str]]) {
        self.answers.lock().unwrap().insert(
            name.into(),
            answers
                .iter()
                .map(|answer| answer.iter().map(|ip| ip.parse().unwrap()).collect())
                .collect(),
        );
    }
    fn route(&self, public: &str, to: SocketAddr) {
        self.routes
            .lock()
            .unwrap()
            .insert(public.parse().unwrap(), to);
    }
    fn resolved(&self) -> Vec<String> {
        self.resolved.lock().unwrap().clone()
    }
    fn connected(&self) -> Vec<SocketAddr> {
        self.connected.lock().unwrap().clone()
    }
}

impl Net for Played {
    fn resolve(&self, name: &str, _port: u16) -> BoxFuture<'_, std::io::Result<Vec<IpAddr>>> {
        self.resolved.lock().unwrap().push(name.into());
        let mut answers = self.answers.lock().unwrap();
        let answer = answers
            .get_mut(name)
            .and_then(|queue| (!queue.is_empty()).then(|| queue.remove(0)));
        Box::pin(async move { Ok(answer.unwrap_or_default()) })
    }
    fn local_networks(&self) -> std::io::Result<Vec<super::local::Network>> {
        self.local
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| std::io::Error::other("unreadable in this test"))
    }
    fn connect(&self, address: SocketAddr) -> BoxFuture<'_, std::io::Result<TcpStream>> {
        self.connected.lock().unwrap().push(address);
        let routed = self.routes.lock().unwrap().get(&address.ip()).copied();
        Box::pin(async move {
            match routed {
                Some(local) => TcpStream::connect(local).await,
                None => Err(std::io::Error::other("not routed in this test")),
            }
        })
    }
}

/// A server of the test: keeps what it receives, answers `answer`.
async fn upstream(answer: &'static [u8]) -> (SocketAddr, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let keep = received.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let keep = keep.clone();
            tokio::spawn(async move {
                // Everything the client sends until it pauses, then the
                // answer.
                let mut buffer = vec![0u8; 65536];
                while let Ok(Ok(read)) =
                    tokio::time::timeout(Duration::from_millis(500), stream.read(&mut buffer)).await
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

/// Each run's ledger, by run id, for `rows_of`.
static LEDGERS: std::sync::LazyLock<Mutex<HashMap<String, Arc<super::MemoryLedger>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// A proxy over `net`, its ledger in memory, `NPM_TOKEN` declared secret.
fn proxy(mut run: RunEgress, net: Arc<Played>) -> RunProxy {
    let ledger = Arc::new(super::MemoryLedger::default());
    LEDGERS
        .lock()
        .unwrap()
        .insert(run.run_id.clone(), ledger.clone());
    run.ledger = Some(ledger);
    if !run.secret_env.iter().any(|name| name == "NPM_TOKEN") {
        run.secret_env.push("NPM_TOKEN".into());
    }
    RunProxy::open_with(run, net, |name| {
        (name == "NPM_TOKEN").then(|| std::ffi::OsString::from("npm_real_value"))
    })
    .unwrap()
}

/// The ledger of `run`.
fn ledger_of(run: &str) -> Arc<super::MemoryLedger> {
    LEDGERS.lock().unwrap()[run].clone()
}

fn token(proxy: &RunProxy) -> String {
    let env: HashMap<String, String> = proxy.env().into_iter().collect();
    url::Url::parse(&env["HTTPS_PROXY"])
        .unwrap()
        .password()
        .unwrap()
        .to_string()
}

fn stand_in(proxy: &RunProxy) -> String {
    let env: HashMap<String, String> = proxy.env().into_iter().collect();
    env["NPM_TOKEN"].clone()
}

fn auth(token: &str) -> String {
    use base64::Engine as _;
    format!(
        "Proxy-Authorization: Basic {}\r\n",
        base64::engine::general_purpose::STANDARD.encode(format!("run:{token}"))
    )
}

/// Sends `head` (and `then`) to the proxy; what came back, whole.
async fn ask(proxy: &RunProxy, head: &str, then: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    if !then.is_empty() {
        // After the tunnel's answer, as a client does.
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

fn connect_head(target: &str, token: &str) -> String {
    format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{}\r\n",
        auth(token)
    )
}

/// The proxy's rows for `run`, drained from the ledger's buffer (other
/// tests' rows are put back).
fn rows_of(run: &str) -> Vec<crate::egress_ledger::EgressEntry> {
    ledger_of(run).rows.lock().unwrap().clone()
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

#[tokio::test]
async fn a_tunnel_to_a_listed_host_opens_and_is_one_allowed_row() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let (server, received) = upstream(b"server-bytes").await;
    net.answer("github.com", &[&["140.82.112.3"]]);
    net.route("140.82.112.3", server);
    let proxy = proxy(
        RunEgress {
            run_id: "run-tunnel".into(),
            declared: vec!["github.com"],
            ..Default::default()
        },
        net.clone(),
    );
    let hello = client_hello(Some("github.com"));
    let answer = ask(
        &proxy,
        &connect_head("github.com:443", &token(&proxy)),
        &hello,
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("server-bytes"), "{answer}");
    assert_eq!(&*received.lock().unwrap(), &hello);
    assert_eq!(net.connected(), vec!["140.82.112.3:443".parse().unwrap()]);
    settle().await;
    let rows = rows_of("run-tunnel");
    // Its decision, written before the host was contacted, then its end.
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert!(rows
        .iter()
        .all(|row| row.host == "github.com" && row.method == "CONNECT"));
    assert_eq!(
        rows[0].purpose,
        "code egress run-tunnel port 443: allowed, declared"
    );
    assert_eq!(rows[0].request_bytes, 0);
    assert_eq!(
        rows[1].purpose,
        "code egress run-tunnel port 443: closed, ended"
    );
    assert_eq!(rows[1].status, Some(200));
    assert_eq!(rows[1].request_bytes, hello.len() as u64);
    assert_eq!(rows[1].response_bytes, 12);
    let network = proxy.network();
    assert_eq!(network.opened, vec![("github.com".into(), 1)]);
}

#[tokio::test]
async fn without_the_runs_token_nothing_is_judged_or_resolved() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let proxy = proxy(
        RunEgress {
            run_id: "run-token".into(),
            declared: vec!["github.com"],
            ..Default::default()
        },
        net.clone(),
    );
    for head in [
        "CONNECT github.com:443 HTTP/1.1\r\n\r\n".to_string(),
        connect_head("github.com:443", "not-the-token"),
    ] {
        let answer = ask(&proxy, &head, &[]).await;
        assert!(answer.starts_with("HTTP/1.1 407"), "{answer}");
    }
    assert!(net.resolved().is_empty());
    settle().await;
    let rows = rows_of("run-token");
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.status == Some(407)
                && row.purpose.ends_with("refused, no valid run token"))
    );
}

#[tokio::test]
async fn a_host_not_on_the_list_is_refused_before_any_resolution() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let proxy = proxy(
        RunEgress {
            run_id: "run-unlisted".into(),
            ..Default::default()
        },
        net.clone(),
    );
    let answer = ask(
        &proxy,
        &connect_head("exfil.example.org:443", &token(&proxy)),
        &[],
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("not on the run's list"), "{answer}");
    assert!(net.resolved().is_empty());
    settle().await;
    let refusals = proxy.network().refusals;
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].host, "exfil.example.org");
}

#[tokio::test]
async fn addresses_and_names_that_reach_the_machine_or_its_network_are_refused() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    net.answer("rebind.example.org", &[&["127.0.0.1"]]);
    net.answer("intranet.example.org", &[&["140.82.112.3", "10.0.0.5"]]);
    net.answer("meta.example.org", &[&["169.254.169.254"]]);
    let proxy = proxy(
        RunEgress {
            run_id: "run-private".into(),
            added: vec![
                "rebind.example.org".into(),
                "intranet.example.org".into(),
                "meta.example.org".into(),
            ],
            ..Default::default()
        },
        net.clone(),
    );
    let token = token(&proxy);
    for (target, reason) in [
        ("127.0.0.1:443", "loopback"),
        ("169.254.169.254:443", "link-local"),
        ("[::ffff:127.0.0.1]:443", "loopback"),
        ("[::1]:443", "loopback"),
        ("0.0.0.0:443", "unspecified"),
        ("2130706433:443", "loopback"),
        ("localhost:443", "reserved-name"),
        ("rebind.example.org:443", "resolves to loopback"),
        ("intranet.example.org:443", "resolves to a private address"),
        ("meta.example.org:443", "resolves to link-local"),
    ] {
        let answer = ask(&proxy, &connect_head(target, &token), &[]).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{target}: {answer}");
        assert!(answer.contains(reason), "{target}: {answer}");
    }
    // Nothing was ever connected to: a name is judged on what it resolved
    // to, before any connection.
    assert!(net.connected().is_empty(), "{:?}", net.connected());
}

#[tokio::test]
async fn a_name_is_resolved_once_and_only_the_judged_address_is_reached() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let (server, _) = upstream(b"").await;
    // A first answer public, a second the loopback (DNS rebinding).
    net.answer("flip.example.org", &[&["140.82.112.3"], &["127.0.0.1"]]);
    net.route("140.82.112.3", server);
    let proxy = proxy(
        RunEgress {
            run_id: "run-rebind".into(),
            added: vec!["flip.example.org".into()],
            ..Default::default()
        },
        net.clone(),
    );
    let answer = ask(
        &proxy,
        &connect_head("flip.example.org:443", &token(&proxy)),
        &client_hello(Some("flip.example.org")),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert_eq!(net.resolved(), vec!["flip.example.org".to_string()]);
    assert_eq!(net.connected(), vec!["140.82.112.3:443".parse().unwrap()]);
}

#[tokio::test]
async fn a_tunnel_that_greets_another_host_is_refused_before_it_is_opened() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let (server, received) = upstream(b"").await;
    net.answer(
        "github.com",
        &[&["140.82.112.3"], &["140.82.112.3"], &["140.82.112.3"]],
    );
    net.route("140.82.112.3", server);
    let proxy = proxy(
        RunEgress {
            run_id: "run-sni".into(),
            declared: vec!["github.com"],
            ..Default::default()
        },
        net.clone(),
    );
    let token = token(&proxy);
    for greeting in [
        client_hello(Some("exfil.example.org")),
        client_hello(None),
        b"plain bytes".to_vec(),
    ] {
        ask(&proxy, &connect_head("github.com:443", &token), &greeting).await;
    }
    assert!(net.connected().is_empty());
    assert!(received.lock().unwrap().is_empty());
    settle().await;
    let reasons: Vec<String> = proxy
        .network()
        .refusals
        .into_iter()
        .map(|refusal| refusal.reason)
        .collect();
    assert_eq!(
        reasons,
        vec![
            "TLS name differs from the host".to_string(),
            "no readable TLS name".to_string(),
            "no readable TLS name".to_string()
        ]
    );
}

#[tokio::test]
async fn a_plain_request_is_forwarded_and_its_stand_ins_are_refused() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let (server, received) = upstream(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
    net.answer(
        "registry.npmjs.org",
        &[&["104.16.0.35"], &["104.16.0.35"], &["104.16.0.35"]],
    );
    net.answer("upload.example.org", &[&["104.16.0.36"]]);
    net.route("104.16.0.35", server);
    let proxy = proxy(
        RunEgress {
            run_id: "run-plain".into(),
            added: vec!["registry.npmjs.org".into(), "upload.example.org".into()],
            ..Default::default()
        },
        net.clone(),
    );
    let token = token(&proxy);
    let stand_in = stand_in(&proxy);
    // An ordinary plain request goes, rewritten to its path, the proxy's
    // own header gone.
    let head = format!(
        "GET http://registry.npmjs.org/left-pad HTTP/1.1\r\nHost: registry.npmjs.org\r\n{}Proxy-Connection: keep-alive\r\n\r\n",
        auth(&token)
    );
    let answer = ask(&proxy, &head, &[]).await;
    assert!(answer.ends_with("ok"), "{answer}");
    let sent = String::from_utf8_lossy(&received.lock().unwrap()).to_string();
    assert!(sent.starts_with("GET /left-pad HTTP/1.1\r\n"), "{sent}");
    assert!(!sent.to_ascii_lowercase().contains("proxy-"), "{sent}");
    assert!(sent.contains("Connection: close"), "{sent}");
    // The stand-in to a host not approved for it: refused before anything
    // is resolved or sent.
    let resolved_before = net.resolved().len();
    let head = format!(
        "POST http://upload.example.org/x HTTP/1.1\r\nHost: upload.example.org\r\nAuthorization: Bearer {stand_in}\r\n{}Content-Length: 0\r\n\r\n",
        auth(&token)
    );
    let answer = ask(&proxy, &head, &[]).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(
        answer.contains("masked credential to a host not approved for it"),
        "{answer}"
    );
    // To its approved host, in clear text: refused too.
    let head = format!(
        "GET http://registry.npmjs.org/private HTTP/1.1\r\nHost: registry.npmjs.org\r\nAuthorization: Bearer {stand_in}\r\n{}\r\n",
        auth(&token)
    );
    let answer = ask(&proxy, &head, &[]).await;
    assert!(
        answer.contains("masked credential in clear text"),
        "{answer}"
    );
    assert_eq!(net.resolved().len(), resolved_before);
    // In the body, after the head: the connection is cut and the row says
    // why.
    received.lock().unwrap().clear();
    let head = format!(
        "POST http://registry.npmjs.org/up HTTP/1.1\r\nHost: registry.npmjs.org\r\n{}Content-Length: 200\r\n\r\n",
        auth(&token)
    );
    let mut stream = TcpStream::connect(("127.0.0.1", proxy.port()))
        .await
        .unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = stream
        .write_all(format!("data={stand_in}").as_bytes())
        .await;
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut rest)).await;
    settle().await;
    assert!(!String::from_utf8_lossy(&received.lock().unwrap()).contains(&stand_in));
    let rows = rows_of("run-plain");
    let refused: Vec<&str> = rows
        .iter()
        .filter(|row| row.status == Some(403))
        .map(|row| row.purpose.as_str())
        .collect();
    assert_eq!(refused.len(), 3, "{rows:#?}");
    assert!(refused
        .iter()
        .all(|purpose| purpose.contains("masked credential")));
}

#[tokio::test]
async fn the_person_allows_a_host_for_this_run_and_nothing_beyond_it() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    net.answer("pypi.org", &[&["151.101.0.223"]]);
    let first = proxy(
        RunEgress {
            run_id: "run-allow-a".into(),
            ..Default::default()
        },
        net.clone(),
    );
    let second = proxy(
        RunEgress {
            run_id: "run-allow-b".into(),
            ..Default::default()
        },
        net.clone(),
    );
    assert_eq!(first.allow_for_run("PyPI.org"), Ok("pypi.org".into()));
    assert!(first.network().hosts.contains(&"pypi.org".to_string()));
    assert!(second.network().hosts.is_empty());
    let answer = ask(&second, &connect_head("pypi.org:443", &token(&second)), &[]).await;
    assert!(answer.contains("not on the run's list"), "{answer}");
    // Another run's token opens nothing here.
    let answer = ask(&second, &connect_head("pypi.org:443", &token(&first)), &[]).await;
    assert!(answer.starts_with("HTTP/1.1 407"), "{answer}");
    // The refusal still wins over the person.
    assert!(first.allow_for_run("169.254.169.254").is_err());
    assert!(first.allow_for_run("*.pypi.org").is_err());
    assert!(first.allow_for_run("metadata.google.internal").is_err());
    // A closed run's port answers no more.
    let port = first.port();
    drop(first);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(super::live("run-allow-a").is_none());
    let connected = TcpStream::connect(("127.0.0.1", port)).await;
    if let Ok(mut stream) = connected {
        let _ = stream
            .write_all(b"CONNECT pypi.org:443 HTTP/1.1\r\n\r\n")
            .await;
        let mut all = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut all)).await;
        assert!(all.is_empty(), "{}", String::from_utf8_lossy(&all));
    }
}

#[tokio::test]
async fn a_plain_request_goes_to_the_host_it_was_judged_for_and_nothing_follows_it() {
    let net = Arc::new(Played::with_local(&[("127.0.0.1", 8)]));
    let (server, received) = upstream(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
    net.answer("registry.npmjs.org", &[&["104.16.0.35"], &["104.16.0.35"]]);
    net.route("104.16.0.35", server);
    let proxy = proxy(
        RunEgress {
            run_id: "run-smuggle".into(),
            added: vec!["registry.npmjs.org".into()],
            ..Default::default()
        },
        net.clone(),
    );
    let token = token(&proxy);
    // Another `Host`, and a second request behind a framed body.
    let head = format!(
        "POST http://registry.npmjs.org/a HTTP/1.1\r\nHost: evil.example.org\r\n{}Content-Length: 4\r\n\r\nbodyGET /b HTTP/1.1\r\nHost: evil.example.org\r\n\r\n",
        auth(&token)
    );
    let answer = ask(&proxy, &head, &[]).await;
    assert!(answer.ends_with("ok"), "{answer}");
    let sent = String::from_utf8_lossy(&received.lock().unwrap()).to_string();
    assert!(sent.contains("Host: registry.npmjs.org\r\n"), "{sent}");
    assert!(!sent.contains("evil.example.org"), "{sent}");
    assert!(sent.ends_with("\r\n\r\nbody"), "{sent}");
    // A body it cannot bound is refused before anything is sent.
    received.lock().unwrap().clear();
    let head = format!(
        "POST http://registry.npmjs.org/a HTTP/1.1\r\nHost: registry.npmjs.org\r\n{}Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        auth(&token)
    );
    let answer = ask(&proxy, &head, &[]).await;
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(answer.contains("a body the proxy cannot bound"), "{answer}");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_name_that_resolves_to_this_machine_or_its_link_is_refused_whatever_its_range() {
    // A home network with global IPv6 and a public IPv4 on the interface.
    let net = Arc::new(Played::with_local(&[
        ("127.0.0.1", 8),
        ("2a01:e0a:1:2::5", 64),
        ("82.64.10.7", 24),
    ]));
    let (server, _) = upstream(b"").await;
    net.answer("self.example.org", &[&["2a01:e0a:1:2::5"]]);
    net.answer("neighbour.example.org", &[&["2a01:e0a:1:2:aaaa::99"]]);
    net.answer("box.example.org", &[&["82.64.10.1"]]);
    net.answer("public.example.org", &[&["2606:4700:4700::1111"]]);
    net.route("2606:4700:4700::1111", server);
    let proxy = proxy(
        RunEgress {
            run_id: "run-local".into(),
            added: vec![
                "self.example.org".into(),
                "neighbour.example.org".into(),
                "box.example.org".into(),
                "public.example.org".into(),
            ],
            ..Default::default()
        },
        net.clone(),
    );
    let token = token(&proxy);
    for name in [
        "self.example.org",
        "neighbour.example.org",
        "box.example.org",
    ] {
        let answer = ask(&proxy, &connect_head(&format!("{name}:443"), &token), &[]).await;
        assert!(
            answer.contains("on this machine's network"),
            "{name}: {answer}"
        );
    }
    assert!(net.connected().is_empty());
    let answer = ask(
        &proxy,
        &connect_head("public.example.org:443", &token),
        &client_hello(Some("public.example.org")),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    // Interfaces that cannot be read refuse everything.
    *net.local.lock().unwrap() = None;
    net.answer("public.example.org", &[&["2606:4700:4700::1111"]]);
    let answer = ask(&proxy, &connect_head("public.example.org:443", &token), &[]).await;
    assert!(
        answer.contains("this machine's networks cannot be read"),
        "{answer}"
    );
}
