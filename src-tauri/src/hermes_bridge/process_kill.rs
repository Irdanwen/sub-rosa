//! Stopping a runtime and every process it started (JUN-338, lot X1).
//!
//! **Unix.** One `killpg(2)`, SIGKILL, to the group a child leads (it was
//! started in a session of its own, `sandbox_profile::own_session`, so its
//! pid is its group). Never `/bin/kill -KILL -<pid>`: procps-ng 4.0.2
//! (Debian 12) took that for every process of the account, and a test
//! killed them all, twice (2026-11-28). Only a group the app started
//! itself is ever signalled (lot X1, third pass): [`spawn_held`] writes it
//! in a closed list with its leader's start (`process_groups`), and a stop
//! is refused for a group not in it, or whose leader is no longer the
//! process written; a held group whose leader ends alone is stopped then,
//! and leaves the list. As a second guard, nothing depending on it, a
//! group is refused when it is 1 or less (`killpg(0)` is the caller's own
//! group, 1 is init's, and nothing below), when it does not fit a `pid_t`
//! (it would wrap negative), when it is the app's own group, and when it is
//! the group of one of the app's ancestors (its parent, its parent's
//! parent, up to init or 64 of them: the terminal or the launcher that
//! started it): macOS and Linux alike. A `killpg` that fails is logged with
//! its group and its errno.
//!
//! **Windows** has no process groups: every process the app starts for a
//! run ([`spawn_held`]) is created suspended, put in a Job Object of its own
//! marked `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, then let run, so what it
//! starts is in the job before it can start anything, and no flag lets a
//! process leave it. The stop ends the job, a process whose parent already
//! ended included (a `start /b`, a shell's `&`); a crash of the app closes
//! the job and ends them as well. Then, as a second line, `TerminateProcess`
//! on the tree, walked from one snapshot of the processes
//! (`CreateToolhelp32Snapshot`), for a process started some other way: a
//! process is a child when its parent's pid names the parent AND it started
//! no earlier than the parent, so a reused pid is never taken for a child;
//! each is opened, its start read again on the handle that ends it. Refused
//! the same way: the idle and System processes (pid 4 or less), the app
//! itself, and any tree the app belongs to.

/// Why a stop was refused.
#[cfg_attr(windows, allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Init, the kernel's own processes, "every process" (`-1` and below).
    System,
    /// The app's own group, or a tree the app belongs to.
    Own,
    /// The group of one of the app's ancestors (its parent's, and up).
    Ancestor,
    /// A pid that does not fit the system's type.
    OutOfRange,
    /// A group or tree the app did not start itself, or whose end was
    /// already seen.
    NotHeld,
    /// Its leader is no longer the process the app started: a pid given
    /// again.
    LeaderChanged,
}

#[cfg(unix)]
#[path = "process_groups.rs"]
pub(crate) mod groups;

/// The group to signal for the leader `pid`, or why not: never 1 or less,
/// never `own_group` (the app's), never one of `ancestors` (the groups of
/// the app's ancestors, [`ancestor_groups`]).
#[cfg(unix)]
pub(crate) fn group_of(
    pid: u32,
    own_group: libc::pid_t,
    ancestors: &[libc::pid_t],
) -> Result<libc::pid_t, Refused> {
    let group = libc::pid_t::try_from(pid).map_err(|_| Refused::OutOfRange)?;
    if group <= 1 {
        return Err(Refused::System);
    }
    if group == own_group {
        return Err(Refused::Own);
    }
    if ancestors.contains(&group) {
        return Err(Refused::Ancestor);
    }
    Ok(group)
}

/// How far up the app's ancestors are walked: far past any real chain (a
/// launcher, a terminal, its shells), and a bound on a table that changes
/// while it is read.
#[cfg(unix)]
const MAX_ANCESTORS: usize = 64;

/// The groups of the app's ancestors, its parent's first, up to init. A
/// parent that cannot be read ends the chain (the process is gone, or the
/// system does not say): what was read is still refused.
#[cfg(unix)]
pub(crate) fn ancestor_groups() -> Vec<libc::pid_t> {
    let mut groups = Vec::new();
    for (_, group) in ancestor_chain() {
        if group > 0 && !groups.contains(&group) {
            groups.push(group);
        }
    }
    groups
}

/// The app's ancestors, its parent first, each with its group: up to the
/// first whose parent is init (or none), [`MAX_ANCESTORS`] at most.
#[cfg(unix)]
pub(crate) fn ancestor_chain() -> Vec<(libc::pid_t, libc::pid_t)> {
    let mut chain = Vec::new();
    // SAFETY: getppid(2) only reads and cannot fail.
    let mut pid = unsafe { libc::getppid() };
    while pid > 1 && chain.len() < MAX_ANCESTORS {
        // SAFETY: getpgid(2) only reads; -1 when the process is gone.
        chain.push((pid, unsafe { libc::getpgid(pid) }));
        match parent_of(pid) {
            Some(parent) if parent != pid => pid = parent,
            _ => break,
        }
    }
    chain
}

/// The parent of `pid`, as the process table says (macOS): its short BSD
/// info, which macOS gives for a process of another user too (`login`,
/// root's, between a terminal and its shell), where the full one is
/// refused (lot X1, third pass, M-A).
#[cfg(target_os = "macos")]
fn parent_of(pid: libc::pid_t) -> Option<libc::pid_t> {
    // SAFETY: an all-zero `proc_bsdshortinfo` is a valid value of a plain C struct.
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdshortinfo>()).ok()?;
    // SAFETY: the buffer is one `proc_bsdshortinfo`, of `size` bytes.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdshortinfo).cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    libc::pid_t::try_from(info.pbsi_ppid).ok()
}

/// The parent of `pid`, from `/proc/<pid>/stat` (Linux): the fourth field,
/// read after the name's closing parenthesis (a name may hold one).
#[cfg(any(target_os = "linux", target_os = "android"))]
fn parent_of(pid: libc::pid_t) -> Option<libc::pid_t> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok()
}

/// No process table to read here: the chain is the parent alone.
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "linux", target_os = "android"))
))]
fn parent_of(_pid: libc::pid_t) -> Option<libc::pid_t> {
    None
}

/// The group a stop of `pid` signals, or why not, sending nothing: the
/// second guard (1 or less, out of range, the app's own group, an
/// ancestor's), then the closed list of the groups the app started.
#[cfg(unix)]
pub(crate) fn decide(pid: u32) -> Result<libc::pid_t, Refused> {
    let group = second_guard(pid)?;
    groups::check(group)?;
    Ok(group)
}

/// The second guard alone, on the real process: the app's own group
/// (`getpgrp`) and its ancestors' ([`ancestor_groups`]).
#[cfg(unix)]
fn second_guard(pid: u32) -> Result<libc::pid_t, Refused> {
    // SAFETY: getpgrp(2) only reads and cannot fail.
    let own = unsafe { libc::getpgrp() };
    let ancestors = ancestor_groups();
    group_of(pid, own, &ancestors)
}

/// The leader of the held `group` ended alone: what the group still holds
/// is stopped, when it is still that group, and the group leaves the list.
#[cfg(unix)]
fn stop_ended(group: libc::pid_t, held: groups::Held) {
    let still = u32::try_from(group)
        .ok()
        .and_then(|pid| decide(pid).ok())
        .is_some_and(|_| groups::check(group) == Ok(held));
    if still {
        // SAFETY: killpg(2) on a group the app started, its leader ended
        // but not reaped: its pid is not given again.
        if unsafe { libc::killpg(group, libc::SIGKILL) } == -1 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                tracing::warn!(
                    pgid = group,
                    errno = error.raw_os_error().unwrap_or(0),
                    "an ended group's stop failed: {error}"
                );
            }
        }
    }
    groups::release(group, held);
}

/// Runs `stop` with the group `pid` leads held, for a runtime an earlier
/// run of the app started and recorded (its record checked by the caller
/// on the process's start and group), then lets the group go.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn while_adopted<T>(pid: u32, stop: impl FnOnce() -> T) -> T {
    let adopted = groups::adopt(pid);
    let done = stop();
    if let Some((group, held)) = adopted {
        groups::release(group, held);
    }
    done
}

/// Best-effort SIGKILL to the process group `pid` leads, and to what its
/// jail started outside the group (ADR-0140, D5). Only meaningful for a
/// child started in its own session (`sandbox_profile::own_session`).
#[cfg(unix)]
pub(crate) fn kill_process_group(pid: u32) {
    // What a jailed runtime started outside its group, gathered while the
    // parent links still lead there (ADR-0140, D5).
    let doomed = super::jail_reaper::doomed_with(pid);
    match decide(pid) {
        Ok(group) => {
            // SAFETY: killpg(2) on a group checked above: one the app
            // started, its leader the one it started, above 1, not the
            // app's own, not an ancestor's.
            if unsafe { libc::killpg(group, libc::SIGKILL) } == -1 {
                let error = std::io::Error::last_os_error();
                tracing::warn!(
                    pgid = group,
                    errno = error.raw_os_error().unwrap_or(0),
                    "a process-group stop failed: {error}"
                );
            }
        }
        Err(refused) => {
            tracing::warn!(pid, ?refused, "a process-group stop was refused");
        }
    }
    let _ = doomed.kill();
}

/// Spawns `command`, held for its stop: on Windows in a Job Object of its
/// own (see the module); on macOS and Linux, the group it leads
/// (`sandbox_profile::own_session`) is written in the closed list of the
/// groups the app started (`process_groups`), the only ones it stops.
///
/// # Errors
/// When it does not start, or (Windows) when it cannot be put in its job:
/// then it is ended before it ran, never left to run outside it.
pub(crate) fn spawn_held(
    command: &mut std::process::Command,
) -> std::io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        windows_job::spawn(command)
    }
    #[cfg(not(windows))]
    {
        let child = command.spawn()?;
        #[cfg(unix)]
        groups::hold(&child);
        Ok(child)
    }
}

/// One process of a snapshot: its pid, its parent's, and when it started
/// (`None` when it cannot be read: never taken for a child).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub pid: u32,
    pub parent: u32,
    pub started: Option<u64>,
}

/// The tree `root` leads in `entries`, `root` first, or why not: never the
/// idle or System process (pid 4 or less), never `own` (the app) nor a tree
/// that holds it. A child names its parent and started no earlier than it;
/// a root that is not there is an empty tree.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn tree_of(entries: &[Entry], root: u32, own: u32) -> Result<Vec<u32>, Refused> {
    if root <= 4 {
        return Err(Refused::System);
    }
    if root == own {
        return Err(Refused::Own);
    }
    let Some(first) = entries.iter().find(|entry| entry.pid == root) else {
        return Ok(Vec::new());
    };
    if first.started.is_none() {
        return Ok(Vec::new());
    }
    let mut tree = vec![*first];
    let mut at = 0;
    while let Some(parent) = tree.get(at).copied() {
        at += 1;
        for entry in entries {
            let child = entry.parent == parent.pid
                && entry.pid != parent.pid
                && entry
                    .started
                    .zip(parent.started)
                    .is_some_and(|(c, p)| c >= p)
                && !tree.iter().any(|known| known.pid == entry.pid);
            if child {
                tree.push(*entry);
            }
        }
    }
    if tree.iter().any(|entry| entry.pid == own) {
        return Err(Refused::Own);
    }
    Ok(tree.into_iter().map(|entry| entry.pid).collect())
}

/// The stop on Windows (see the module): `pid`'s job, when the app made
/// one, then `TerminateProcess` on the tree it leads, the root first, so it
/// starts nothing more, then each child, each checked again to be the
/// process the snapshot saw.
#[cfg(windows)]
pub(crate) fn kill_process_group(pid: u32) {
    // SAFETY: GetCurrentProcessId only reads.
    let own = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    let entries = windows_tree::snapshot();
    match tree_of(&entries, pid, own) {
        Ok(tree) => {
            windows_job::stop(pid);
            for member in tree {
                let started = entries
                    .iter()
                    .find(|entry| entry.pid == member)
                    .and_then(|entry| entry.started);
                windows_tree::terminate(member, started);
            }
        }
        Err(refused) => {
            tracing::warn!(pid, ?refused, "a process-tree stop was refused");
        }
    }
}

#[cfg(windows)]
mod windows_job {
    use std::collections::HashMap;
    use std::os::windows::io::AsRawHandle as _;
    use std::os::windows::process::CommandExt as _;
    use std::sync::{Mutex, OnceLock};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
        TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Threading::{
        OpenThread, ResumeThread, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
    };

    /// No console window for what a run starts (`win_console`): the flags
    /// are set whole here, so this one stays.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// A job, closed when dropped: closing it ends every process still in
    /// it (`KILL_ON_JOB_CLOSE`).
    struct Job(HANDLE);

    // SAFETY: a job handle is a kernel handle, valid from any thread; it is
    // only used under the registry's lock or by its single owner.
    unsafe impl Send for Job {}

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle `new_job` opened, closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    impl Job {
        /// How many processes are still in the job; 1 when it cannot be
        /// read, so a job is never closed on a guess (closing ends what
        /// it holds).
        fn active(&self) -> u32 {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            let size = u32::try_from(std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>())
                .unwrap_or(0);
            // SAFETY: one accounting struct of `size` bytes this frame owns.
            let read = unsafe {
                QueryInformationJobObject(
                    Some(self.0),
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size,
                    None,
                )
            };
            if read.is_ok() {
                info.ActiveProcesses
            } else {
                1
            }
        }
    }

    /// The jobs of the processes the app started, by the pid of the one it
    /// started (its root).
    fn jobs() -> std::sync::MutexGuard<'static, HashMap<u32, Job>> {
        static JOBS: OnceLock<Mutex<HashMap<u32, Job>>> = OnceLock::new();
        JOBS.get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A new job that ends what it holds when it is closed.
    fn new_job() -> windows::core::Result<Job> {
        // SAFETY: an unnamed job with the default security.
        let job = Job(unsafe { CreateJobObjectW(None, PCWSTR::null()) }?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size =
            u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
        // SAFETY: one limits struct of `size` bytes this frame owns.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size,
            )
        }?;
        Ok(job)
    }

    /// Lets every thread of the suspended process `pid` run (it has one,
    /// its first); an error when none could be.
    fn resume(pid: u32) -> std::io::Result<()> {
        // SAFETY: a snapshot handle, closed below.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }?;
        let mut entry = THREADENTRY32 {
            dwSize: u32::try_from(std::mem::size_of::<THREADENTRY32>()).unwrap_or(0),
            ..Default::default()
        };
        let mut resumed = 0;
        // SAFETY: an entry sized as the API asks, on the snapshot above.
        let mut more = unsafe { Thread32First(snap, &mut entry) }.is_ok();
        while more {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: a handle to resume one thread, closed at once.
                if let Ok(thread) =
                    unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
                {
                    // SAFETY: the thread handle opened just above.
                    if unsafe { ResumeThread(thread) } != u32::MAX {
                        resumed += 1;
                    }
                    // SAFETY: as above.
                    let _ = unsafe { CloseHandle(thread) };
                }
            }
            // SAFETY: as for the first entry.
            more = unsafe { Thread32Next(snap, &mut entry) }.is_ok();
        }
        // SAFETY: the snapshot handle opened above.
        let _ = unsafe { CloseHandle(snap) };
        if resumed == 0 {
            return Err(std::io::Error::other(
                "no thread of the process could be resumed",
            ));
        }
        Ok(())
    }

    /// Why a run's process was not started: it could not be held.
    fn not_held(error: impl std::fmt::Display) -> std::io::Error {
        std::io::Error::other(crate::tr!(
            "The run's processes could not be held together for their stop, so it was not started: {error}",
            error = error
        ))
    }

    /// Starts `command` suspended, puts it in a job of its own, then lets
    /// it run. A process that cannot be put in its job is ended before it
    /// ran.
    pub(super) fn spawn(
        command: &mut std::process::Command,
    ) -> std::io::Result<std::process::Child> {
        let job = new_job().map_err(not_held)?;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED.0);
        let mut child = command.spawn()?;
        let process = HANDLE(child.as_raw_handle());
        // SAFETY: the job above and the process this call created, still
        // suspended, by the handle its `Child` holds.
        let held = unsafe { AssignProcessToJobObject(job.0, process) }
            .map_err(std::io::Error::from)
            .and_then(|()| resume(child.id()));
        if let Err(error) = held {
            let _ = child.kill();
            let _ = child.wait();
            return Err(not_held(error));
        }
        let mut jobs = jobs();
        // A job left with nothing in it goes (closing it ends nothing); one
        // of a reused pid is replaced, which ends what it still held.
        jobs.retain(|_, job| job.active() > 0);
        jobs.insert(child.id(), job);
        Ok(child)
    }

    /// Ends the job of the process `pid` the app started, when it made one,
    /// and everything in it.
    pub(super) fn stop(pid: u32) {
        let Some(job) = jobs().remove(&pid) else {
            return;
        };
        // SAFETY: the job's own handle; what it ends is only what the app
        // put in it, and what that started.
        if let Err(error) = unsafe { TerminateJobObject(job.0, 1) } {
            tracing::warn!(pid, %error, "a run's job could not be ended; closing it ends it");
        }
        drop(job);
    }
}

#[cfg(windows)]
mod windows_tree {
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_TERMINATE,
    };

    use super::Entry;

    /// When the process behind `handle` started, in 100 ns since 1601.
    fn started_of(handle: HANDLE) -> Option<u64> {
        let (mut created, mut exited, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: four FILETIMEs this frame owns, a handle opened for query.
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) }
            .ok()?;
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }

    /// Every process of the machine now, with its start where it can be read.
    pub(super) fn snapshot() -> Vec<super::Entry> {
        let mut entries = Vec::new();
        // SAFETY: a snapshot handle, closed below.
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return entries;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(0),
            ..Default::default()
        };
        // SAFETY: an entry sized as the API asks, on the snapshot above.
        let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
        while more {
            let pid = entry.th32ProcessID;
            // SAFETY: a query handle, closed at once.
            let started = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
                .ok()
                .and_then(|handle| {
                    let started = started_of(handle);
                    // SAFETY: the handle opened just above.
                    let _ = unsafe { CloseHandle(handle) };
                    started
                });
            entries.push(Entry {
                pid,
                parent: entry.th32ParentProcessID,
                started,
            });
            // SAFETY: as for the first entry.
            more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
        }
        // SAFETY: the snapshot handle opened above.
        let _ = unsafe { CloseHandle(snap) };
        entries
    }

    /// Ends `pid` if it is still the process that started at `started`.
    pub(super) fn terminate(pid: u32, started: Option<u64>) {
        // SAFETY: a handle to end and query one process, closed below.
        let Ok(handle) = (unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        }) else {
            return;
        };
        if started.is_some() && started_of(handle) == started {
            // SAFETY: the process the snapshot saw, by the handle that holds it.
            let _ = unsafe { TerminateProcess(handle, 1) };
        }
        // SAFETY: the handle opened above.
        let _ = unsafe { CloseHandle(handle) };
    }
}

/// What a function that exists only on macOS and Linux says on Windows,
/// in the person's language: never a pretend success.
#[must_use]
#[cfg_attr(unix, allow(dead_code))]
pub(crate) fn not_on_windows() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        crate::tr!("This is not available on Windows: it needs the process groups and file locks of macOS and Linux."),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#[path = "process_kill_tests.rs"]
mod tests;
