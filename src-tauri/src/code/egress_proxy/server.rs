//! One run's proxy on the loopback: a `CONNECT` tunnel to port 443, or a
//! plain HTTP request to port 80, each judged before a byte leaves.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use super::host::{self, Target};
use super::{masking, policy, tls, Net, Row, RunState};

/// The longest request head read.
const MAX_HEAD: usize = 16 * 1024;
/// How long a client has to say what it wants, then to greet in TLS.
const HEAD_DEADLINE: Duration = Duration::from_secs(10);
/// How long a resolution or a connection may take.
const NET_DEADLINE: Duration = Duration::from_secs(10);
/// A tunnel that carries nothing either way for this long is closed.
const IDLE: Duration = Duration::from_secs(300);
/// Connections served at once; past it, refused.
const CONNECTIONS: usize = 64;

pub(super) async fn serve(listener: std::net::TcpListener, run: Arc<RunState>, net: Arc<dyn Net>) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let places = Arc::new(tokio::sync::Semaphore::new(CONNECTIONS));
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                let (run, net) = (run.clone(), net.clone());
                let Ok(place) = places.clone().try_acquire_owned() else {
                    tokio::spawn(async move {
                        let mut stream = stream;
                        let _ = reply(&mut stream, 503, "too many connections").await;
                    });
                    continue;
                };
                tokio::spawn(async move {
                    handle(stream, &run, net.as_ref()).await;
                    drop(place);
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// A request head: its first line's three words, its header lines, and
/// what came after it.
struct Head {
    method: String,
    target: String,
    text: String,
    rest: Vec<u8>,
}

async fn read_head(stream: &mut TcpStream) -> Option<Head> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if bytes.len() > MAX_HEAD {
            return None;
        }
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    };
    let text = std::str::from_utf8(&bytes[..end]).ok()?.to_string();
    let first = text.lines().next()?;
    let mut words = first.split(' ');
    let method = words.next()?.to_string();
    let target = words.next()?.to_string();
    let version = words.next()?;
    if words.next().is_some() || !version.starts_with("HTTP/1.") {
        return None;
    }
    Some(Head {
        method,
        target,
        rest: bytes[end..].to_vec(),
        text,
    })
}

/// The header values named `name` (case folded).
fn headers<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    text.lines().skip(1).filter_map(move |line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// Whether the head carries the run's token as its proxy password, compared
/// in constant time. Only one `Proxy-Authorization` is read: two refuse.
fn authorized(text: &str, run: &RunState) -> bool {
    use base64::Engine as _;
    use subtle::ConstantTimeEq as _;
    let mut values = headers(text, "proxy-authorization");
    let (Some(value), None) = (values.next(), values.next()) else {
        return false;
    };
    let Some((scheme, data)) = value.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return false;
    }
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(data.trim()) else {
        return false;
    };
    let Some(colon) = decoded.iter().position(|b| *b == b':') else {
        return false;
    };
    bool::from(decoded[colon + 1..].ct_eq(run.token.expose_str().as_bytes()))
}

async fn reply(stream: &mut TcpStream, status: u16, reason: &str) -> std::io::Result<()> {
    let phrase = match status {
        200 => "Connection established",
        400 => "Bad Request",
        407 => "Proxy Authentication Required",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Forbidden",
    };
    let body = format!("Sub Rosa refused this connection for the run: {reason}.\n");
    let mut text = format!("HTTP/1.1 {status} {phrase}\r\n");
    if status == 407 {
        text.push_str("Proxy-Authenticate: Basic realm=\"subrosa\"\r\n");
    }
    if status != 200 {
        text.push_str(&format!(
            "X-Subrosa-Egress: refused\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
    } else {
        text.push_str("\r\n");
    }
    stream.write_all(text.as_bytes()).await?;
    stream.flush().await
}

/// A connection's row in the making.
struct Ledger<'a> {
    run: &'a RunState,
    started: Instant,
    at: String,
    host: String,
    port: u16,
    method: &'static str,
}

impl Ledger<'_> {
    fn write(&self, allowed: bool, reason: &'static str, status: u16, sent: u64, received: u64) {
        self.run.note(&Row {
            at: self.at.clone(),
            host: self.host.clone(),
            port: self.port,
            method: self.method,
            allowed,
            reason,
            status,
            sent,
            received,
            duration_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
    }

    async fn refuse(&self, stream: &mut TcpStream, status: u16, reason: &'static str) {
        self.write(false, reason, status, 0, 0);
        let _ = reply(stream, status, reason).await;
    }
}

async fn handle(mut stream: TcpStream, run: &RunState, net: &dyn Net) {
    let started = Instant::now();
    let at = chrono::Utc::now().to_rfc3339();
    let head = tokio::time::timeout(HEAD_DEADLINE, read_head(&mut stream))
        .await
        .ok()
        .flatten();
    let mut ledger = Ledger {
        run,
        started,
        at,
        host: "-".into(),
        port: 0,
        method: "?",
    };
    let Some(head) = head else {
        ledger.refuse(&mut stream, 400, "unreadable request").await;
        return;
    };
    let tunnel = head.method == "CONNECT";
    ledger.method = if tunnel {
        "CONNECT"
    } else {
        known_method(&head.method)
    };
    // Where it wants to go, read before anything else so the row names it.
    let parsed = if tunnel {
        host::split_authority(&head.target).map(|(host, port)| (host.to_string(), port))
    } else {
        plain_target(&head.target)
    };
    let Some((raw_host, port)) = parsed else {
        ledger.refuse(&mut stream, 400, "not a proxy request").await;
        return;
    };
    ledger.port = port;
    let Some(target) = host::normalize(&raw_host) else {
        ledger.host = raw_host.chars().take(80).collect();
        ledger.refuse(&mut stream, 400, "malformed host").await;
        return;
    };
    ledger.host = target.shown();
    if !authorized(&head.text, run) {
        ledger.refuse(&mut stream, 407, "no valid run token").await;
        return;
    }
    if run.is_closed() {
        ledger.refuse(&mut stream, 403, "run closed").await;
        return;
    }
    let judged = super::lock(&run.list).judge(&target, port, tunnel);
    let reason = match judged {
        Ok(reason) => reason,
        Err(reason) => {
            ledger.refuse(&mut stream, 403, reason).await;
            return;
        }
    };
    // A plain request is read before anything leaves: a stand-in in its
    // head (or in a `Basic` value) is refused here.
    if !tunnel {
        let mut scanner = masking::Scanner::default();
        let mut seen = scanner.feed(head.text.as_bytes());
        for decoded in masking::decoded_basic(&head.text) {
            let mut inner = masking::Scanner::default();
            if inner.feed(&decoded) {
                seen = true;
                scanner = inner;
            }
        }
        if seen {
            let why = masking::refusal(
                &run.masked,
                scanner.found().unwrap_or_default(),
                &ledger.host,
            );
            ledger.refuse(&mut stream, 403, why).await;
            return;
        }
    }
    // Resolved once, by the proxy; the connection goes to an address judged
    // here and to nothing a second answer would say.
    let addresses = match &target {
        Target::Ip(ip) => vec![*ip],
        Target::Name(name) => {
            match tokio::time::timeout(NET_DEADLINE, net.resolve(name, port)).await {
                Ok(Ok(addresses)) => addresses,
                _ => Vec::new(),
            }
        }
    };
    if let Err(reason) = policy::judge_resolved(&addresses) {
        ledger.refuse(&mut stream, 403, reason).await;
        return;
    }
    // And never this machine, nor its link, whatever their range: the
    // interfaces are read now, and unreadable they refuse.
    let networks = net.local_networks().ok();
    if let Err(reason) = policy::judge_local(&addresses, networks.as_deref()) {
        ledger.refuse(&mut stream, 403, reason).await;
        return;
    }
    if tunnel {
        tunnel_to(stream, &ledger, &target, &addresses, head.rest, net, reason).await;
    } else {
        forward(stream, &ledger, &head, &addresses, net, reason).await;
    }
}

fn known_method(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        _ => "OTHER",
    }
}

/// The host and port of an absolute `http://` request target; `None` for
/// anything else (`https://` goes through `CONNECT`, a target with a user
/// in it is refused).
fn plain_target(target: &str) -> Option<(String, u16)> {
    let url = url::Url::parse(target).ok()?;
    if url.scheme() != "http" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = match url.host()? {
        url::Host::Domain(name) => name.to_string(),
        url::Host::Ipv4(ip) => ip.to_string(),
        url::Host::Ipv6(ip) => format!("[{ip}]"),
    };
    Some((host, url.port_or_known_default()?))
}

async fn connect_judged(net: &dyn Net, addresses: &[IpAddr], port: u16) -> Option<TcpStream> {
    for ip in addresses {
        let address = SocketAddr::new(*ip, port);
        if let Ok(Ok(stream)) = tokio::time::timeout(NET_DEADLINE, net.connect(address)).await {
            return Some(stream);
        }
    }
    None
}

async fn tunnel_to(
    mut client: TcpStream,
    ledger: &Ledger<'_>,
    target: &Target,
    addresses: &[IpAddr],
    early: Vec<u8>,
    net: &dyn Net,
    reason: &'static str,
) {
    if reply(&mut client, 200, "").await.is_err() {
        return;
    }
    // The greeting, read before the host is contacted: a tunnel opened for
    // one name that greets another is refused without a byte sent.
    let mut hello = early;
    let mut chunk = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + HEAD_DEADLINE;
    let named = loop {
        match tls::read(&hello) {
            tls::Hello::Incomplete if hello.len() < tls::MAX_HELLO => {}
            tls::Hello::Names(name) => break Some(name),
            _ => break None,
        }
        match tokio::time::timeout_at(deadline, client.read(&mut chunk)).await {
            Ok(Ok(read)) if read > 0 => hello.extend_from_slice(&chunk[..read]),
            _ => break None,
        }
    };
    let expected = match target {
        Target::Name(name) => Some(name.as_str()),
        Target::Ip(_) => None,
    };
    match (named.as_deref(), expected) {
        (Some(named), Some(expected)) if named == expected => {}
        (None, _) => {
            ledger.write(false, "no readable TLS name", 403, 0, 0);
            return;
        }
        _ => {
            ledger.write(false, "TLS name differs from the host", 403, 0, 0);
            return;
        }
    }
    let Some(mut upstream) = connect_judged(net, addresses, ledger.port).await else {
        ledger.write(false, "unreachable", 502, 0, 0);
        return;
    };
    if upstream.write_all(&hello).await.is_err() {
        ledger.write(false, "unreachable", 502, 0, 0);
        return;
    }
    let (sent, received, _) = pump(client, upstream, None, None).await;
    ledger.write(true, reason, 200, sent + hello.len() as u64, received);
}

/// The head of a plain request as it leaves: the path alone on its first
/// line, the proxy's own headers and the connection's options removed, and
/// one request per connection.
fn outgoing_head(head: &Head) -> Option<String> {
    let url = url::Url::parse(&head.target).ok()?;
    let mut path = url.path().to_string();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let mut out = format!("{} {path} HTTP/1.1\r\n", head.method);
    for line in head.text.lines().skip(1) {
        let Some((name, _)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "proxy-authorization" | "proxy-connection" | "connection" | "keep-alive" | "host"
        ) {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    // The host the request was judged for, whatever `Host` the client
    // wrote: a shared server reached for one name never serves another.
    let host = url.host_str()?;
    match url.port() {
        Some(port) => out.push_str(&format!("Host: {host}:{port}\r\n")),
        None => out.push_str(&format!("Host: {host}\r\n")),
    }
    out.push_str("Connection: close\r\n\r\n");
    Some(out)
}

/// The length of a plain request's body: its one `Content-Length`, or none.
/// `None` for a body the proxy cannot bound (`Transfer-Encoding`, two
/// lengths, a length that is not a number): what follows the body would
/// otherwise reach the host as a second request the proxy never judged.
fn body_length(head: &Head) -> Option<u64> {
    if headers(&head.text, "transfer-encoding").next().is_some() {
        return None;
    }
    let mut lengths = headers(&head.text, "content-length");
    match (lengths.next(), lengths.next()) {
        (None, _) => Some(0),
        (Some(value), None) if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
            value.parse().ok()
        }
        _ => None,
    }
}

async fn forward(
    mut client: TcpStream,
    ledger: &Ledger<'_>,
    head: &Head,
    addresses: &[IpAddr],
    net: &dyn Net,
    reason: &'static str,
) {
    let Some(outgoing) = outgoing_head(head) else {
        ledger.refuse(&mut client, 400, "not a proxy request").await;
        return;
    };
    let Some(length) = body_length(head) else {
        ledger
            .refuse(&mut client, 400, "a body the proxy cannot bound")
            .await;
        return;
    };
    // Only the body of this one request goes: bytes after it are dropped.
    let early_len = head
        .rest
        .len()
        .min(usize::try_from(length).unwrap_or(usize::MAX));
    let early = &head.rest[..early_len];
    let mut scanner = masking::Scanner::default();
    if scanner.feed(early) {
        let why = masking::refusal(
            &ledger.run.masked,
            scanner.found().unwrap_or_default(),
            &ledger.host,
        );
        ledger.refuse(&mut client, 403, why).await;
        return;
    }
    let Some(mut upstream) = connect_judged(net, addresses, ledger.port).await else {
        ledger.refuse(&mut client, 502, "unreachable").await;
        return;
    };
    if upstream.write_all(outgoing.as_bytes()).await.is_err()
        || upstream.write_all(early).await.is_err()
    {
        ledger.write(false, "unreachable", 502, 0, 0);
        return;
    }
    let base = (outgoing.len() + early.len()) as u64;
    let left = length - early.len() as u64;
    let (sent, received, found) = pump(client, upstream, Some(scanner), Some(left)).await;
    match found {
        Some(seen) => {
            let why = masking::refusal(&ledger.run.masked, &seen, &ledger.host);
            ledger.write(false, why, 403, base + sent, received);
        }
        None => ledger.write(true, reason, 200, base + sent, received),
    }
}

/// The copy itself, both ways until the far side ends or nothing moves for
/// `IDLE`. With a scanner, what the client sends is read for a stand-in,
/// and the connection is cut, both ways, the moment one is seen. Returns
/// the bytes each way and the stand-in seen, if any.
async fn pump(
    client: TcpStream,
    upstream: TcpStream,
    mut scanner: Option<masking::Scanner>,
    mut left: Option<u64>,
) -> (u64, u64, Option<Vec<u8>>) {
    let sent = std::sync::atomic::AtomicU64::new(0);
    let received = std::sync::atomic::AtomicU64::new(0);
    let (mut client_read, mut client_write) = client.into_split();
    let (mut upstream_read, mut upstream_write) = upstream.into_split();
    let outbound = async {
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            // A plain request's body is bounded: once it is sent, nothing
            // more of the client goes (the answer still comes back).
            let room = match left {
                Some(0) => return None,
                Some(left) => buffer
                    .len()
                    .min(usize::try_from(left).unwrap_or(usize::MAX)),
                None => buffer.len(),
            };
            let read = match tokio::time::timeout(IDLE, client_read.read(&mut buffer[..room])).await
            {
                Ok(Ok(read)) if read > 0 => read,
                _ => break,
            };
            if let Some(left) = left.as_mut() {
                *left -= read as u64;
            }
            if let Some(scanner) = scanner.as_mut() {
                if scanner.feed(&buffer[..read]) {
                    return scanner.found().map(<[u8]>::to_vec);
                }
            }
            if upstream_write.write_all(&buffer[..read]).await.is_err() {
                break;
            }
            sent.fetch_add(read as u64, std::sync::atomic::Ordering::Relaxed);
        }
        let _ = upstream_write.shutdown().await;
        None
    };
    let inbound = async {
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            let read = match tokio::time::timeout(IDLE, upstream_read.read(&mut buffer)).await {
                Ok(Ok(read)) if read > 0 => read,
                _ => break,
            };
            if client_write.write_all(&buffer[..read]).await.is_err() {
                break;
            }
            received.fetch_add(read as u64, std::sync::atomic::Ordering::Relaxed);
        }
        let _ = client_write.shutdown().await;
    };
    tokio::pin!(outbound);
    tokio::pin!(inbound);
    // The far side's end ends the connection; the client's end of what it
    // sends only half-closes it (the answer still comes).
    let mut client_done = false;
    loop {
        tokio::select! {
            found = &mut outbound, if !client_done => {
                if found.is_some() {
                    return (sent.load(std::sync::atomic::Ordering::Relaxed), received.load(std::sync::atomic::Ordering::Relaxed), found);
                }
                client_done = true;
            }
            () = &mut inbound => break,
        }
    }
    (
        sent.load(std::sync::atomic::Ordering::Relaxed),
        received.load(std::sync::atomic::Ordering::Relaxed),
        None,
    )
}
