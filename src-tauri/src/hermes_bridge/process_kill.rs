//! Stopping a runtime and every process it started (JUN-338, lot X1).
//!
//! **Unix.** One `killpg(2)`, SIGKILL, to the group a child leads (it was
//! started in a session of its own, `sandbox_profile::own_session`, so its
//! pid is its group). Never `/bin/kill -KILL -<pid>`: procps-ng 4.0.2
//! (Debian 12) took that for every process of the account, and a test
//! killed them all, twice (2026-11-28). The group is refused when it is 1 or
//! less (`killpg(0)` is the caller's own group, 1 is init's, and nothing
//! below), when it does not fit a `pid_t` (it would wrap negative), and when
//! it is the app's own group: macOS and Linux alike, the same code.
//!
//! **Windows** has no process groups: `TerminateProcess` on the tree,
//! walked from one snapshot of the processes (`CreateToolhelp32Snapshot`).
//! A process is a child when its parent's pid names the parent AND it
//! started no earlier than the parent, so a reused pid is never taken for a
//! child; each is opened, its start read again on the handle that ends it.
//! Refused the same way: the idle and System processes (pid 4 or less), the
//! app itself, and any tree the app belongs to. What it cannot reach: a
//! process whose parent ended before the stop, which Windows ties to no
//! tree (a Job Object would hold it; none is made here, so the stop is the
//! tree as it stands).

/// Why a stop was refused.
#[cfg_attr(windows, allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Init, the kernel's own processes, "every process" (`-1` and below).
    System,
    /// The app's own group, or a tree the app belongs to.
    Own,
    /// A pid that does not fit the system's type.
    OutOfRange,
}

/// The group to signal for the leader `pid`, or why not: never 1 or less,
/// never `own_group` (the app's).
#[cfg(unix)]
pub(crate) fn group_of(pid: u32, own_group: libc::pid_t) -> Result<libc::pid_t, Refused> {
    let group = libc::pid_t::try_from(pid).map_err(|_| Refused::OutOfRange)?;
    if group <= 1 {
        return Err(Refused::System);
    }
    if group == own_group {
        return Err(Refused::Own);
    }
    Ok(group)
}

/// Best-effort SIGKILL to the process group `pid` leads, and to what its
/// jail started outside the group (ADR-0140, D5). Only meaningful for a
/// child started in its own session (`sandbox_profile::own_session`).
#[cfg(unix)]
pub(crate) fn kill_process_group(pid: u32) {
    // What a jailed runtime started outside its group, gathered while the
    // parent links still lead there (ADR-0140, D5).
    let doomed = super::jail_reaper::doomed_with(pid);
    // SAFETY: getpgrp(2) only reads and cannot fail.
    let own = unsafe { libc::getpgrp() };
    match group_of(pid, own) {
        Ok(group) => {
            // SAFETY: killpg(2) on a group checked above: above 1, not the
            // app's own.
            let _ = unsafe { libc::killpg(group, libc::SIGKILL) };
        }
        Err(refused) => {
            tracing::warn!(pid, ?refused, "a process-group stop was refused");
        }
    }
    let _ = doomed.kill();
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

/// `TerminateProcess` on the tree `pid` leads (see the module): the root
/// first, so it starts nothing more, then each child, each checked again
/// to be the process the snapshot saw.
#[cfg(windows)]
pub(crate) fn kill_process_group(pid: u32) {
    // SAFETY: GetCurrentProcessId only reads.
    let own = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    let entries = windows_tree::snapshot();
    match tree_of(&entries, pid, own) {
        Ok(tree) => {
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
