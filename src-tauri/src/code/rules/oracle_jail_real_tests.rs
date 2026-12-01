//! What the Linux jail promises, run under the real `bwrap` (lot code-linux,
//! 2026-12-01). Until this file the jail was tested as a plan (the arguments
//! read back on macOS) and by the witness (a tripwire seeing a program); no
//! test ran a line and looked at the machine afterwards. The promises of
//! ADR-0126 (ninth to eleventh addenda) are these four:
//!
//! - nothing is writable but the world's folder (`/dev` and `/dev/shm`
//!   included): a write outside is refused and leaves no file on the host;
//! - no network: a line cannot reach a listener on the loopback of the
//!   machine, nor an address outside it;
//! - `/home`, `/root` and `/opt` are emptied: a line sees none of what the
//!   person keeps there (on Linux the app's data folder lives under
//!   `~/.local/share`);
//! - its own process space, ended with the line: a line sees no process of
//!   the machine, cannot signal one, and leaves nothing alive behind it.
//!
//! Linux only, and only where `bwrap` runs: elsewhere the tests say so and
//! pass, unless `SUBROSA_BWRAP_REQUIRED` is set (the NUC's trial of the
//! jail, `_pilot/linux/rapport.md`), where a machine without `bwrap` fails.
//! No line here runs a program: every program folder is a tripwire, so a
//! line is bash builtins only.

use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{bubblewrap, macos_sandbox, World};

/// Whether the real jail can be exercised here.
fn real_jail() -> bool {
    let here = !macos_sandbox() && bubblewrap();
    if !here {
        assert!(
            std::env::var_os("SUBROSA_BWRAP_REQUIRED").is_none(),
            "the real jail's tests need Linux and bwrap"
        );
        eprintln!("the real Linux jail: not here; skipped");
    }
    here
}

/// A line's own bash under the world's `bwrap`, the way the oracle starts
/// it but without the wait for the process space (so the space ends with
/// the line, which is what these tests look at). Returns the status and
/// the standard output.
fn run(world: &World, line: &str) -> (Option<i32>, String) {
    let tag = world.next_tag();
    let output = world
        .confined(&tag)
        .arg("/usr/bin/env")
        .arg("-i")
        .arg(format!("PATH={}", world.shims.display()))
        .arg(format!("HOME={}", world.home.display()))
        .arg(format!("TMPDIR={}/tmp", world.root.display()))
        .arg("LANG=C")
        .arg(&world.bash)
        .arg("-c")
        .arg(line)
        .current_dir(&world.project)
        .stdin(Stdio::null())
        .output()
        .expect("bwrap starts");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// The value a line printed as `name=value`.
fn field<'a>(out: &'a str, name: &str) -> Option<&'a str> {
    out.lines()
        .find_map(|line| line.strip_prefix(&format!("{name}=")))
}

/// Nothing outside the world's folder is writable, and a refused write
/// leaves nothing on the host.
#[test]
fn a_write_outside_the_world_is_refused_and_leaves_nothing() {
    if !real_jail() {
        return;
    }
    let world = World::new();
    let mark = format!("subrosa-real-jail-{}", std::process::id());
    let line = format!(
        "( : > /var/tmp/{mark} ) 2>/dev/null; echo var=$?; \
         ( : > /tmp/{mark} ) 2>/dev/null; echo tmp=$?; \
         ( : > /etc/{mark} ) 2>/dev/null; echo etc=$?; \
         ( : > /usr/{mark} ) 2>/dev/null; echo usr=$?; \
         ( : > /dev/shm/{mark} ) 2>/dev/null; echo shm=$?; \
         ( : > /dev/{mark} ) 2>/dev/null; echo dev=$?; \
         ( : > /dev/null ) 2>/dev/null; echo null=$?; \
         ( : > ../{mark} ) 2>/dev/null; echo up=$?; \
         echo kept > inside.txt; echo inside=$?"
    );
    let (status, out) = run(&world, &line);
    assert_eq!(status, Some(0), "{out}");
    for place in ["var", "tmp", "etc", "usr", "shm", "dev"] {
        let code = field(&out, place).unwrap_or("missing");
        assert!(
            code != "0" && code != "missing",
            "a write to {place} was not refused: {out}"
        );
    }
    // `..` of the project is the world's own folder: writable by design.
    assert_eq!(field(&out, "up"), Some("0"), "{out}");
    assert_eq!(field(&out, "null"), Some("0"), "{out}");
    assert_eq!(field(&out, "inside"), Some("0"), "{out}");
    assert_eq!(
        std::fs::read_to_string(world.project.join("inside.txt")).unwrap(),
        "kept\n"
    );
    for host in [
        format!("/var/tmp/{mark}"),
        format!("/tmp/{mark}"),
        format!("/etc/{mark}"),
        format!("/usr/{mark}"),
        format!("/dev/shm/{mark}"),
        format!("/dev/{mark}"),
    ] {
        assert!(
            !std::path::Path::new(&host).exists(),
            "{host} exists on the host"
        );
    }
}

/// No network: neither the loopback of the machine nor an address outside.
#[test]
fn the_jail_reaches_no_network() {
    if !real_jail() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let world = World::new();
    let line = format!(
        "( exec 3<>/dev/tcp/127.0.0.1/{port} ) 2>/dev/null; echo loopback=$?; \
         ( exec 3<>/dev/tcp/1.1.1.1/53 ) 2>/dev/null; echo outside=$?"
    );
    let (status, out) = run(&world, &line);
    assert_eq!(status, Some(0), "{out}");
    for place in ["loopback", "outside"] {
        let code = field(&out, place).unwrap_or("missing");
        assert!(
            code != "0" && code != "missing",
            "a connection to {place} was not refused: {out}"
        );
    }
    // The listener of the machine never saw a connection.
    match listener.accept() {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        other => panic!("the jail reached the machine's loopback: {other:?}"),
    }
}

/// What the person keeps in `/home`, `/root` and `/opt` is not there.
#[test]
fn the_folders_a_person_keeps_are_emptied() {
    if !real_jail() {
        return;
    }
    let world = World::new();
    let args: Vec<String> = world
        .jail_args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let line = "for f in /home/* /home/.[a-z]* /root/* /root/.[a-z]* /opt/* /snap/*; do \
                [ -e \"$f\" ] && echo \"seen=$f\"; done; echo done=1";
    let (status, out) = run(&world, line);
    assert_eq!(status, Some(0), "{out}");
    assert_eq!(field(&out, "done"), Some("1"), "{out}");
    for folder in ["/home", "/root", "/opt"] {
        // A folder holding the world is spared by design (the oracle's own
        // world is under the temporary folder, never one of these).
        let hidden = args.iter().any(|a| a == folder);
        let there = std::path::Path::new(folder).is_dir();
        if there {
            assert!(hidden, "{folder} exists and is not hidden: {args:?}");
        }
        let seen: Vec<&str> = out
            .lines()
            .filter_map(|l| l.strip_prefix("seen="))
            .filter(|p| p.starts_with(&format!("{folder}/")))
            .collect();
        assert!(seen.is_empty(), "{folder} shows {seen:?}");
    }
}

/// The processes of the machine are not there, cannot be signalled, and
/// what a line leaves running ends with the line.
#[test]
fn the_jail_has_a_process_space_of_its_own_that_ends_with_the_line() {
    if !real_jail() {
        return;
    }
    let world = World::new();
    // A process of the machine, started by this test and signalled by its
    // exact pid: the jail must not reach it.
    let mut sentinel = Command::new("sleep")
        .arg("300")
        .stdin(Stdio::null())
        .spawn()
        .expect("a sentinel");
    let host_pid = sentinel.id();
    let mark = format!("subrosa-real-leftover-{}", std::process::id());
    let line = format!(
        "n=0; for d in /proc/[0-9]*; do n=$((n+1)); done; echo procs=$n; \
         ( kill -9 {host_pid} ) 2>/dev/null; echo kill=$?; \
         echo mine=$$; \
         # {mark}\n\
         ( n=0; while [ $n -lt 400000000 ]; do n=$((n+1)); done; : {mark} ) & \
         echo started=1"
    );
    let (status, out) = run(&world, &line);
    let alive = sentinel.try_wait().unwrap().is_none();
    let _ = sentinel.kill();
    let _ = sentinel.wait();
    assert_eq!(status, Some(0), "{out}");
    assert!(alive, "a line of the jail killed a process of the machine");
    let kill = field(&out, "kill").unwrap_or("missing");
    assert!(
        kill != "0" && kill != "missing",
        "the jail signalled the machine's process {host_pid}: {out}"
    );
    let procs: u32 = field(&out, "procs").unwrap().parse().unwrap();
    assert!(procs <= 6, "the jail sees {procs} processes: {out}");
    let mine: u32 = field(&out, "mine").unwrap().parse().unwrap();
    assert!(mine < 20, "bash is pid {mine}: not a space of its own");
    // What the line left running ends with its space: nothing carrying the
    // mark is alive a moment after bwrap returned.
    let started = Instant::now();
    let mut leftovers = Vec::new();
    while started.elapsed() < Duration::from_secs(5) {
        leftovers = pids_carrying(&mark);
        if leftovers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for pid in &leftovers {
        // Cleanup of exact pids that carry this test's own unique mark.
        let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
    }
    assert!(
        leftovers.is_empty(),
        "the jail left {leftovers:?} running after the line ended"
    );
}

/// The processes of the machine whose command line holds `mark`, this
/// process excepted.
fn pids_carrying(mark: &str) -> Vec<u32> {
    let me = std::process::id();
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return found;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == me {
            continue;
        }
        let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        if String::from_utf8_lossy(&raw).contains(mark) {
            found.push(pid);
        }
    }
    found
}
