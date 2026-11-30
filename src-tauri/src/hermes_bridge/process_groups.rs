//! The process groups the app started itself (lot X1, third pass): the only
//! groups [`super::kill_process_group`] may signal on macOS and Linux.
//!
//! A closed list, not a list of exclusions. Each process `spawn_held`
//! starts in a group of its own (`sandbox_profile::own_session`, or a
//! `process_group(0)`) is written here, by its group, with its leader's pid
//! and the moment that leader started, read from the process table. A stop
//! is refused for any group not written here (`NotHeld`), and for one whose
//! leader is no longer the process written (`LeaderChanged`: the pid was
//! given again). A group leaves the list at its end: a thread per held
//! group waits for its leader to end without reaping it (`waitid`,
//! `WNOWAIT`, so its owner still reaps it and its pid cannot be given
//! again meanwhile), stops what the group still holds (a child the leader
//! left running, lot X1 B-G), then takes the group out.
//!
//! The walk of the app's ancestors (`process_kill::ancestor_groups`) stays
//! as a second guard; nothing depends on it any more: a terminal whose
//! parent cannot be read, an ancestor that changes its group, an orphan
//! adopted by init or a chain past the walk's bound are all refused here,
//! because none of them is a group the app started.
//!
//! A leader its owner reaps before the watching thread saw it end (a kill
//! then a wait, at a deadline) still takes its group: no process runs
//! under its pid any more, and the group's number names no other group
//! while this one holds processes. One window stays, said rather than
//! hidden: a pid given again to a process before the watch looked is
//! another leader, refused; that group's last processes then live on until
//! they end.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::Refused;

/// A held group: its leader, and when that leader started (the system's
/// own clock of process starts, compared only with itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub leader: libc::pid_t,
    pub started: u64,
}

/// The groups held now, by group.
fn table() -> MutexGuard<'static, HashMap<libc::pid_t, Held>> {
    static TABLE: OnceLock<Mutex<HashMap<libc::pid_t, Held>>> = OnceLock::new();
    TABLE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// When `pid` started, an ended process not yet reaped included, or `None`
/// when the system does not say (Linux: field 22 of `/proc/<pid>/stat`, in
/// clock ticks since boot).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn started_of(pid: libc::pid_t) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = &stat[stat.rfind(')')? + 1..];
    // After the name: state (field 3) first, so field 22 is the 20th.
    after.split_whitespace().nth(19)?.parse().ok()
}

/// When `pid` started, in microseconds (macOS: `proc_pidinfo`, its BSD
/// info; the argument 1 finds an ended process not yet reaped too).
#[cfg(target_os = "macos")]
pub(super) fn started_of(pid: libc::pid_t) -> Option<u64> {
    // SAFETY: an all-zero `proc_bsdinfo` is a valid value of a plain C struct.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: the buffer is one `proc_bsdinfo`, of `size` bytes.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            1,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if read != size || info.pbi_pid != u32::try_from(pid).ok()? {
        return None;
    }
    info.pbi_start_tvsec
        .checked_mul(1_000_000)?
        .checked_add(info.pbi_start_tvusec)
}

/// No process table here: nothing is ever held, every stop is refused.
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
pub(super) fn started_of(_pid: libc::pid_t) -> Option<u64> {
    None
}

/// Writes the group `child` leads, when it leads one, and watches for its
/// end. Called by `spawn_held` once the child runs.
pub(super) fn hold(child: &std::process::Child) {
    let Ok(pid) = libc::pid_t::try_from(child.id()) else {
        return;
    };
    // SAFETY: getpgid(2) only reads; the child is not reaped (its `Child`
    // is still held), so its pid is still its own.
    if unsafe { libc::getpgid(pid) } != pid {
        return;
    }
    let Some(started) = started_of(pid) else {
        tracing::warn!(
            pid,
            "a group's leader start could not be read: it is not held"
        );
        return;
    };
    let held = Held {
        leader: pid,
        started,
    };
    table().insert(pid, held);
    let watched = std::thread::Builder::new()
        .name("group-end".into())
        .spawn(move || {
            wait_for_end(pid);
            super::stop_ended(pid, held);
        });
    if let Err(error) = watched {
        tracing::warn!(pid, %error, "a group's end cannot be watched; its stop still holds");
    }
}

/// Returns once `pid`, a child of this process, has ended (or is no
/// longer a child of it), leaving it to be reaped by its owner.
fn wait_for_end(pid: libc::pid_t) {
    let Ok(id) = libc::id_t::try_from(pid) else {
        return;
    };
    loop {
        // SAFETY: an all-zero `siginfo_t` is a valid value of a plain C struct.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waitid(2) on one pid, into a struct this frame owns;
        // WNOWAIT leaves the child waitable by its owner.
        let done =
            unsafe { libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) };
        if done == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return;
        }
    }
}

/// Whether the stop of `group` may go: it is held, and its leader is
/// still the process written.
pub(super) fn check(group: libc::pid_t) -> Result<Held, Refused> {
    let held = table().get(&group).copied().ok_or(Refused::NotHeld)?;
    if started_of(held.leader) != Some(held.started) {
        return Err(Refused::LeaderChanged);
    }
    Ok(held)
}

/// Whether `held` is still the group `group` once its leader ended: the
/// leader is the one written (ended, not yet reaped), or its owner reaped
/// it before the watch saw its end and no process runs under its pid. The
/// group's number then still names this group while it holds processes: a
/// pid is never given while a group of that number exists (POSIX), and
/// macOS and Linux give pids again only once they cycled through the rest.
/// A process that runs under that pid since is another one: refused.
pub(super) fn ended(group: libc::pid_t, held: Held) -> bool {
    if table().get(&group) != Some(&held) {
        return false;
    }
    match started_of(held.leader) {
        None => true,
        Some(started) => started == held.started,
    }
}

/// Takes `group` out of the list, when it is still `held` (a group written
/// again since, by a reused pid, stays).
pub(super) fn release(group: libc::pid_t, held: Held) {
    let mut table = table();
    if table.get(&group) == Some(&held) {
        table.remove(&group);
    }
}

/// Writes the group `pid` leads, for a runtime an earlier run of the app
/// started and recorded (its ownership record, checked by the caller on
/// the process's start and group): no thread watches it, it is not this
/// process's child. What was written, when it was not held already.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn adopt(pid: u32) -> Option<(libc::pid_t, Held)> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    // SAFETY: getpgid(2) only reads.
    if pid <= 1 || unsafe { libc::getpgid(pid) } != pid {
        return None;
    }
    let held = Held {
        leader: pid,
        started: started_of(pid)?,
    };
    let mut table = table();
    if table.contains_key(&pid) {
        return None;
    }
    table.insert(pid, held);
    Some((pid, held))
}

/// Whether `group` is held now (tests).
#[cfg(test)]
pub(crate) fn held(group: u32) -> bool {
    libc::pid_t::try_from(group).is_ok_and(|group| table().contains_key(&group))
}

/// Writes `pid` as the leader of a held group of its number, started when
/// it started (tests: a stop that reaches `killpg`).
#[cfg(test)]
pub(crate) fn write_for_tests(pid: u32) -> Held {
    let pid = libc::pid_t::try_from(pid).unwrap_or(0);
    let held = Held {
        leader: pid,
        started: started_of(pid).unwrap_or(0),
    };
    table().insert(pid, held);
    held
}

/// Writes `group` as led by a process that started at another moment than
/// its leader did: a pid given again, as the stop finds it (tests).
#[cfg(test)]
pub(crate) fn write_another_start_for_tests(group: u32) {
    let group = libc::pid_t::try_from(group).unwrap_or(0);
    if let Some(held) = table().get_mut(&group) {
        held.started = held.started.wrapping_sub(1);
    }
}
