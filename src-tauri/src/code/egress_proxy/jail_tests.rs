//! The run's network under the real jail (`sandbox-exec`, the code CLI's
//! own profile with the run's proxy): what the kernel stops, what the
//! proxy opens, and what it refuses. Each command is a child of the test,
//! bounded in time and stopped by its own pid; nothing here signals any
//! other process, and nothing touches the person's desktop.
//!
//! Ignored by default (they need `sandbox-exec`, and the declared host
//! test the network: one HTTPS request to github.com, free). Run with
//! `cargo test --features code-cli --lib code::egress_proxy::jail_tests -- --ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{RunEgress, RunProxy};

/// The CLI's profile with `proxy`, written to a file of the test.
fn profile_for(proxy: &RunProxy, dir: &Path) -> PathBuf {
    let data = dir.join("data");
    let work = dir.join("work");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let (profile, _) = crate::hermes_bridge::headless::cli_profile_with_egress_for_tests(
        &data,
        &work.canonicalize().unwrap(),
        proxy,
    )
    .unwrap();
    let path = dir.join("run.sb");
    std::fs::write(&path, profile).unwrap();
    path
}

/// Runs `program args` jailed with the run's environment; its exit code
/// and both streams. Past 40 s the child (its exact pid) is killed.
fn jailed(profile: &Path, proxy: &RunProxy, program: &str, args: &[&str]) -> (Option<i32>, String) {
    let out = tempfile::NamedTempFile::new().unwrap();
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command
        .arg("-f")
        .arg(profile)
        .arg(program)
        .args(args)
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .stdin(Stdio::null())
        .stdout(out.reopen().unwrap())
        .stderr(out.reopen().unwrap());
    for (name, value) in proxy.env() {
        command.env(name, value);
    }
    let mut child = command.spawn().unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > Duration::from_secs(40) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    (
        status,
        std::fs::read_to_string(out.path()).unwrap_or_default(),
    )
}

/// Each run's ledger, in memory.
static LEDGERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<super::MemoryLedger>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Opens `run` with a ledger in memory.
fn open(mut run: RunEgress) -> RunProxy {
    let ledger = std::sync::Arc::new(super::MemoryLedger::default());
    LEDGERS
        .lock()
        .unwrap()
        .insert(run.run_id.clone(), ledger.clone());
    run.ledger = Some(ledger);
    RunProxy::open(run).unwrap()
}

fn rows_of(run: &str) -> Vec<crate::egress_ledger::EgressEntry> {
    LEDGERS.lock().unwrap()[run].rows.lock().unwrap().clone()
}

const PROBE: &str = r#"
import socket, sys
s = socket.socket(socket.AF_INET6 if ":" in sys.argv[1] else socket.AF_INET)
s.settimeout(5)
try:
    s.connect((sys.argv[1], int(sys.argv[2])))
    print("CONNECTED")
except OSError as error:
    print("REFUSED", error.errno, error)
"#;

#[test]
#[ignore = "runs sandbox-exec"]
fn a_program_that_ignores_the_proxy_is_stopped_by_the_kernel() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = open(RunEgress {
        run_id: "jail-direct".into(),
        declared: vec!["github.com"],
        ..Default::default()
    });
    let profile = profile_for(&proxy, dir.path());
    // curl told to ignore the proxy, to an address (no name to resolve).
    let (code, output) = jailed(
        &profile,
        &proxy,
        "/usr/bin/curl",
        &[
            "--noproxy",
            "*",
            "-sS",
            "-m",
            "5",
            "-o",
            "/dev/null",
            "https://140.82.112.3",
        ],
    );
    assert_ne!(code, Some(0), "{output}");
    assert!(
        output.contains("Couldn't connect") || output.contains("Failed to connect"),
        "{output}"
    );
    // A program that never reads the proxy variables: refused by the
    // kernel (EPERM), public, private, IPv6 and mapped alike.
    for (host, port) in [
        ("140.82.112.3", "443"),
        ("192.168.1.1", "80"),
        ("2606:4700:4700::1111", "443"),
        ("::ffff:140.82.112.3", "443"),
    ] {
        let (_, output) = jailed(
            &profile,
            &proxy,
            "/usr/bin/python3",
            &["-I", "-c", PROBE, host, port],
        );
        assert!(output.contains("REFUSED 1 "), "{host}: {output}");
    }
    // The system's resolver is closed: no byte leaves in a name asked
    // for; `localhost` still resolves from the hosts file.
    let (_, output) = jailed(
        &profile,
        &proxy,
        "/usr/bin/python3",
        &["-I", "-c", "import socket\nfor h in ('github.com', 'localhost'):\n    try:\n        socket.getaddrinfo(h, 443); print(h, 'RESOLVED')\n    except OSError as e:\n        print(h, 'FAILED')"],
    );
    assert!(output.contains("github.com FAILED"), "{output}");
    assert!(output.contains("localhost RESOLVED"), "{output}");
    // The run's proxy itself is reachable from the jail.
    let (_, output) = jailed(
        &profile,
        &proxy,
        "/usr/bin/python3",
        &["-I", "-c", PROBE, "127.0.0.1", &proxy.port().to_string()],
    );
    assert!(output.contains("CONNECTED"), "{output}");
    // Of all that, only the probe of the proxy reached it: one row, the
    // connection that said nothing.
    std::thread::sleep(Duration::from_millis(300));
    let rows = rows_of("jail-direct");
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert!(
        rows[0].purpose.ends_with("refused, unreadable request"),
        "{rows:#?}"
    );
}

#[test]
#[ignore = "runs sandbox-exec and one HTTPS request to github.com"]
fn curl_through_the_proxy_reaches_a_declared_host() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = open(RunEgress {
        run_id: "jail-declared".into(),
        declared: vec!["github.com"],
        ..Default::default()
    });
    let profile = profile_for(&proxy, dir.path());
    let (code, output) = jailed(
        &profile,
        &proxy,
        "/usr/bin/curl",
        &[
            "-sS",
            "-m",
            "20",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "https://github.com/",
        ],
    );
    assert_eq!(code, Some(0), "{output}");
    assert!(
        output.starts_with('2') || output.starts_with('3'),
        "{output}"
    );
    std::thread::sleep(Duration::from_millis(300));
    let rows = rows_of("jail-declared");
    // Its decision before the connection, then its end with the bytes.
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert!(rows
        .iter()
        .all(|row| row.host == "github.com" && row.status == Some(200)));
    assert!(rows[0].purpose.ends_with("allowed, declared"), "{rows:#?}");
    assert!(rows[1].purpose.ends_with("closed, ended"), "{rows:#?}");
    assert!(rows[1].response_bytes > 0);
}

#[test]
#[ignore = "runs sandbox-exec; one name resolution"]
fn the_proxy_refuses_the_machine_its_network_and_the_cloud_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = open(RunEgress {
        run_id: "jail-refused".into(),
        declared: vec!["github.com"],
        // A public name whose address is the loopback.
        added: vec!["localtest.me".into()],
        ..Default::default()
    });
    let profile = profile_for(&proxy, dir.path());
    for url in [
        "https://127.0.0.1/",
        "https://169.254.169.254/",
        "https://[::ffff:127.0.0.1]/",
        "https://localtest.me/",
        "https://exfil.example.org/",
    ] {
        let (code, output) = jailed(
            &profile,
            &proxy,
            "/usr/bin/curl",
            &["--noproxy", "", "-sS", "-m", "10", "-o", "/dev/null", url],
        );
        assert_ne!(code, Some(0), "{url}: {output}");
        assert!(output.contains("403"), "{url}: {output}");
    }
    std::thread::sleep(Duration::from_millis(300));
    let rows = rows_of("jail-refused");
    let reasons: Vec<(String, String)> = rows
        .iter()
        .map(|row| {
            (
                row.host.clone(),
                row.purpose.rsplit(", ").next().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(rows.len(), 5, "{reasons:?}");
    assert!(
        rows.iter().all(|row| row.status == Some(403)),
        "{reasons:?}"
    );
    let reason_of = |host: &str| {
        reasons
            .iter()
            .find(|(shown, _)| shown == host)
            .map(|(_, reason)| reason.clone())
            .unwrap_or_default()
    };
    assert_eq!(reason_of("127.0.0.1"), "loopback");
    assert_eq!(reason_of("169.254.169.254"), "link-local");
    assert_eq!(reason_of("[::ffff:127.0.0.1]"), "loopback");
    assert_eq!(reason_of("exfil.example.org"), "not on the run's list");
    // Resolved by the proxy to the loopback; "unresolved" only when this
    // machine cannot resolve names at all, refused either way.
    let local = reason_of("localtest.me");
    assert!(
        local == "resolves to loopback" || local == "unresolved",
        "{local}"
    );
    eprintln!("localtest.me: {local}");
}
