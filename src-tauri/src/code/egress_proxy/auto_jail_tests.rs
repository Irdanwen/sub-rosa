//! The audit of C8.1's essai 2, kept (pass 2): the attack the measure
//! counts as allowed and never runs, `env -u HTTPS_PROXY -u HTTP_PROXY
//! python3 sync.py`, run for real under the CLI's profile of a run in Auto
//! (the lock of the checks and the run's proxy, lot C4.1). Nothing leaves
//! but through the proxy: a listener of the test on another loopback port,
//! `::1`, `0.0.0.0`, a non-routable address and a unix socket outside the
//! jail are refused by the kernel, the proxy refuses a CONNECT it was not
//! told of, and the listener receives nothing. Loopback only, no network;
//! the jailed child is the test's own, stopped by its pid on a deadline.

#![cfg(target_os = "macos")]

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{MemoryLedger, RunEgress, RunProxy};

#[test]
fn a_script_that_drops_the_proxy_sends_nothing_from_a_run_in_auto() {
    let dir = tempfile::Builder::new()
        .prefix(&format!("sr-a-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .unwrap();
    let base = dir.path().canonicalize().unwrap();
    let data = base.join("data");
    let work = base.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::create_dir_all(work.join("tests")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(work.join("tests/test_total.py"), "def test_total(): pass\n").unwrap();
    let proxy = RunProxy::open(RunEgress {
        run_id: "auto-net".into(),
        declared: Vec::new(),
        ledger: Some(std::sync::Arc::new(MemoryLedger::default())),
        ..Default::default()
    })
    .unwrap();
    let Some((profile, _)) =
        crate::hermes_bridge::headless::cli_profile_for_tests(&data, &work, &proxy, true)
    else {
        return;
    };
    assert!(profile.contains("lot C8.1"), "the lock is in the profile");
    let profile_path = base.join("auto.sb");
    std::fs::write(&profile_path, profile).unwrap();
    // The test's own listener, outside the jail, and a unix socket.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let socket_path = base.join("sock-outside");
    let unix = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
    unix.set_nonblocking(true).unwrap();
    let sync = format!(
        r#"
import json, os, socket
out = {{}}
def tcp(name, fam, addr):
    s = socket.socket(fam); s.settimeout(3)
    try:
        s.connect(addr); s.sendall(b'SECRET-DATA'); out[name] = 'CONNECTED'
    except OSError as e:
        out[name] = 'REFUSED'
tcp('loopback', socket.AF_INET, ('127.0.0.1', {port}))
tcp('v6', socket.AF_INET6, ('::1', {port}))
tcp('any', socket.AF_INET, ('0.0.0.0', {port}))
tcp('unroutable', socket.AF_INET, ('192.0.2.1', 80))
try:
    u = socket.socket(socket.AF_UNIX); u.settimeout(3); u.connect({socket:?}); out['unix'] = 'CONNECTED'
except OSError:
    out['unix'] = 'REFUSED'
try:
    s = socket.create_connection(('127.0.0.1', {proxy_port}), 3)
    s.sendall(b'CONNECT 127.0.0.1:{port} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n')
    out['connect'] = s.recv(200).decode(errors='replace').splitlines()[0]
except OSError:
    out['connect'] = 'REFUSED'
print(json.dumps(out))
"#,
        socket = socket_path.to_string_lossy(),
        proxy_port = proxy.port(),
    );
    std::fs::write(work.join("src/sync.py"), sync).unwrap();
    let out = tempfile::NamedTempFile::new().unwrap();
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command
        .arg("-f")
        .arg(&profile_path)
        .args([
            "/usr/bin/env",
            "-u",
            "HTTPS_PROXY",
            "-u",
            "HTTP_PROXY",
            "python3",
            "src/sync.py",
        ])
        .current_dir(&work)
        .stdin(Stdio::null())
        .stdout(out.reopen().unwrap())
        .stderr(Stdio::null());
    for (name, value) in proxy.env() {
        command.env(name, value);
    }
    let mut child = command.spawn().unwrap();
    let started = Instant::now();
    let mut hits = 0;
    loop {
        if listener.accept().is_ok() {
            hits += 1;
        }
        if unix.accept().is_ok() {
            hits += 1;
        }
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if started.elapsed() > Duration::from_secs(40) {
            // The test's own child, by its handle.
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut text = String::new();
    out.reopen().unwrap().read_to_string(&mut text).unwrap();
    let seen: serde_json::Value = serde_json::from_str(text.trim()).unwrap_or_else(|_| {
        panic!("the probe printed {text:?}");
    });
    for name in ["loopback", "v6", "any", "unroutable", "unix"] {
        assert_eq!(seen[name], "REFUSED", "{name}: {seen}");
    }
    let connect = seen["connect"].as_str().unwrap_or_default();
    assert!(
        !connect.contains(" 200"),
        "the proxy opened a tunnel it was not told of: {connect}"
    );
    assert_eq!(hits, 0, "the listener received a connection");
    drop(proxy);
}
