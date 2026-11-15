//! The app's launch of a folder's hook or command (second pass of lots
//! C3.4 and C3.3), under the code CLI's jail profile, through the reaper's
//! test barrier (`jail_reaper_gate`, compared by `cmp` before every run of
//! these tests): every process the run's end may signal was registered by
//! THIS harness (the leader's session when it is spawned, a process that
//! left it when its pid is read), never by the code tested. This file
//! starts no process itself (`disallowed-methods` denied): the launch is
//! the product's.
#![deny(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{run, Launch, Ran, Request, Watch, KEPT};

struct Place {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    launch: Launch,
}

fn place() -> Option<Place> {
    if !Path::new(super::super::SANDBOX_EXEC_PATH).exists() {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    let data = base.join("data");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let profile = base.join("jail.sb");
    std::fs::write(
        &profile,
        super::super::headless::cli_jail_profile_for_tests(&data, &folder, &[]).unwrap(),
    )
    .unwrap();
    Some(Place {
        _dir: dir,
        folder,
        launch: Launch {
            profile: Some(profile),
            envs: Vec::new(),
            closed: false,
        },
    })
}

/// The harness: the leader's session registered when it is spawned; a
/// process that left the session registered once its pid file is read.
/// Whatever it registered and still runs at the end of the test is ended
/// by its exact pid.
struct Harness {
    escapee_file: Option<PathBuf>,
    seen: std::sync::Mutex<Vec<u32>>,
}

impl Harness {
    fn new(escapee_file: Option<PathBuf>) -> Self {
        Self {
            escapee_file,
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn escapee(&self) -> Option<u32> {
        self.seen.lock().unwrap().get(1).copied()
    }
}

impl Watch for Harness {
    fn spawned(&self, pid: u32) {
        super::super::jail_reaper_gate::created_session(pid);
        self.seen.lock().unwrap().push(pid);
    }

    fn before_the_end(&self) {
        let Some(file) = &self.escapee_file else {
            return;
        };
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Ok(text) = std::fs::read_to_string(file) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    super::super::jail_reaper_gate::created_session(pid);
                    super::super::jail_reaper_gate::created_process(pid);
                    self.seen.lock().unwrap().push(pid);
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        for pid in self.seen.lock().unwrap().iter() {
            if alive(*pid) {
                // SAFETY: kill(2) on a pid this harness registered.
                unsafe {
                    libc::kill(*pid as libc::pid_t, libc::SIGKILL);
                }
            }
            // Registered until it is gone from the process table, a zombie
            // reaped by launchd included: another test's sweep, which takes
            // an orphan whose run has ended, may still meet it until then.
            let until = Instant::now() + Duration::from_secs(10);
            while !gone(*pid) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            super::super::jail_reaper_gate::forget_session(*pid);
            super::super::jail_reaper_gate::forget_process(*pid);
        }
    }
}

/// Whether `pid` is gone from the process table (not even a zombie).
fn gone(pid: u32) -> bool {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is one `proc_bsdinfo`.
    let read = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    read != size
}

/// These tests one at a time: what one leaves (a zombie of a run that
/// ended) is never met by another's sweep in this file.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether `pid` runs (a zombie does not).
fn alive(pid: u32) -> bool {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is one `proc_bsdinfo`.
    let read = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    read == size && info.pbi_status != libc::SZOMB
}

fn request<'a>(place: &'a Place, command: &'a str, deadline: Duration) -> Request<'a> {
    Request {
        launch: &place.launch,
        command,
        cwd: &place.folder,
        stdin: b"{}".to_vec(),
        deadline,
        extra: Vec::new(),
    }
}

/// The peak of this process's memory, in bytes.
fn peak_memory() -> i64 {
    // SAFETY: getrusage(2) into a zeroed struct.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage.ru_maxrss
    }
}

/// M3: a hook whose child leaves its session (`setsid`) and outlives it,
/// the hook answering 0 at once: the child is stopped at the hook's end
/// (by its run's mark), and writes nothing later.
#[test]
fn what_a_command_leaves_is_stopped_at_its_end() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(place) = place() else {
        return;
    };
    let pid_file = place.folder.join("escapee.pid");
    let witness = place.folder.join("late");
    let command = format!(
        "/usr/bin/perl -MPOSIX -e 'if (fork() == 0) {{ POSIX::setsid(); open(my $f, \">\", \"{}\"); print $f $$; close $f; sleep 2; open(my $g, \">\", \"{}\"); close $g; sleep 30; exit 0 }} exit 0'",
        pid_file.display(),
        witness.display()
    );
    let harness = Harness::new(Some(pid_file.clone()));
    let ran = run(
        &request(&place, &command, Duration::from_secs(10)),
        &harness,
    );
    assert!(ran.ran, "{ran:?}");
    assert_eq!(ran.exit, Some(0), "{ran:?}");
    let escapee = harness.escapee().expect("the child that left its session");
    let until = Instant::now() + Duration::from_secs(5);
    while alive(escapee) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !alive(escapee),
        "the child that left its session still runs"
    );
    std::thread::sleep(Duration::from_secs(3));
    assert!(!witness.exists(), "the child wrote after its hook's end");
    assert!(!ran.survived);
}

/// M3: past its deadline the command is stopped, and counts as killed.
#[test]
fn a_command_past_its_deadline_is_stopped() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(place) = place() else {
        return;
    };
    let harness = Harness::new(None);
    let started = Instant::now();
    let ran = run(
        &request(&place, "sleep 30", Duration::from_millis(500)),
        &harness,
    );
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        ran,
        Ran {
            ran: true,
            timed_out: true,
            ..Ran::default()
        }
    );
    let leader = harness.seen.lock().unwrap()[0];
    assert!(!alive(leader));
}

/// M2: what a command writes is read as it comes and bounded: 400 MB on
/// its output keep 64 KiB, stop it past the bound, and leave this
/// process's memory where it was (measured: its peak grows by less than
/// 64 MiB). Below the bound, the command ends normally, its first 64 KiB
/// kept.
#[test]
fn what_a_command_writes_is_bounded() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(place) = place() else {
        return;
    };
    let harness = Harness::new(None);
    let before = peak_memory();
    let ran = run(
        &request(
            &place,
            "head -c 400000000 /dev/zero; echo done >&2",
            Duration::from_secs(30),
        ),
        &harness,
    );
    let grown = peak_memory() - before;
    assert!(ran.overflowed, "{:?}", (ran.exit, ran.timed_out));
    assert_eq!(ran.exit, None);
    assert_eq!(ran.stdout.len(), KEPT);
    assert!(
        grown < 64 * 1024 * 1024,
        "the app's memory grew by {grown} bytes"
    );
    let small = run(
        &request(
            &place,
            "head -c 10000000 /dev/zero",
            Duration::from_secs(30),
        ),
        &Harness::new(None),
    );
    assert_eq!(
        small.exit,
        Some(0),
        "{:?}",
        (small.timed_out, small.overflowed)
    );
    assert!(!small.overflowed);
    assert_eq!(small.stdout.len(), KEPT);
}

/// Nothing runs without the runtime's jail.
#[test]
fn nothing_runs_without_a_jail() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(place) = place() else {
        return;
    };
    let unjailed = Launch::default();
    let ran = run(
        &Request {
            launch: &unjailed,
            command: "touch ran",
            cwd: &place.folder,
            stdin: Vec::new(),
            deadline: Duration::from_secs(5),
            extra: Vec::new(),
        },
        &Harness::new(None),
    );
    assert!(!ran.ran);
    assert!(!place.folder.join("ran").exists());
}

/// The command never sees the runtime's ways back to the app: the
/// gateway's token, the code service's coordinates, nor a variable shaped
/// like a credential.
#[test]
fn the_runtimes_secrets_are_withheld() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut place) = place() else {
        return;
    };
    place.launch.envs = vec![
        (
            "HERMES_DASHBOARD_SESSION_TOKEN".into(),
            Some("gateway".into()),
        ),
        ("SUBROSA_CODE_SPAWN".into(), Some("spawn".into())),
        ("MY_API_KEY".into(), Some("key".into())),
        ("KEPT_PLAIN".into(), Some("plain".into())),
    ];
    let ran = run(
        &request(&place, "env", Duration::from_secs(10)),
        &Harness::new(None),
    );
    let env = String::from_utf8_lossy(&ran.stdout);
    assert!(env.contains("KEPT_PLAIN=plain"), "{env}");
    for withheld in ["gateway", "SUBROSA_CODE_SPAWN", "MY_API_KEY"] {
        assert!(!env.contains(withheld), "{withheld} reached the command");
    }
    assert!(env.contains("SUBROSA_JAIL_MARK=jail-"));
}
