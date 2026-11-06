//! Who wrote what (ADR-0124, lot C1.2).
//!
//! The snapshots say *what* changed between two points; this says *who*. A
//! tool call opens a window when it begins and closes it when it ends. The
//! folder's watcher reports every write it sees, and each report is judged
//! at the moment it arrives:
//!
//! - inside an open window, it belongs to the call (or, when calls run in
//!   parallel, to the one whose arguments name the file, else to the calls
//!   open at that moment);
//! - outside every window, while a background process an earlier call
//!   started is alive, or has lived since the last call ended, it belongs
//!   to that process (and to its call, when there is exactly one): one that
//!   died before the write was judged may still have made it;
//! - otherwise it was made by hand, and a rewind never undoes it. A process
//!   nothing follows (one that escaped its guards) cannot be told from the
//!   person: the change is the person's, which a rewind never undoes
//!   either, the prudent side for what may be their work.
//!
//! A file given to a call is *certain* unless one of these says otherwise,
//! and *uncertain* then: a `patch` or `write_file` names the files it
//! writes, so another file changing during it was not its doing; a guess
//! between parallel calls is a guess; a write during a call while a
//! background process lives may be the process's; and a file the call did
//! not name, changed during a call that lasted more than
//! [`super::LONG_CALL`] (30 s), may be the person's, who had time to save
//! it meanwhile. Under 30 s, a file a shell or a script changed is the
//! call's. A rewind undoes only certain changes unless asked (ADR-0124
//! addendum).
//!
//! Nothing here touches the disk: the watcher, the clock and the process
//! table are fed in, so the rules are tested on their own.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// A cap on the paths remembered between two snapshots. Past it the record
/// is dropped and the next changes are judged without it (see
/// [`Attributor::between`]).
const MAX_SEEN: usize = 50_000;
/// How long a background process whose pid is unknown is taken as alive
/// after its call returned.
pub const OWNER_TTL: Duration = Duration::from_secs(30 * 60);
/// The tools that name every file they write in their arguments.
const PRECISE_TOOLS: &[&str] = &["patch", "write_file"];

/// An open tool call.
#[derive(Clone, Debug)]
pub struct Window {
    pub call_id: String,
    pub tool_name: String,
    /// The session the call runs in (a delegated child has its own).
    pub session_id: String,
    /// The runtime process that reported it, when it said.
    pub runtime_pid: Option<u32>,
    pub opened: Instant,
    /// Files the call's arguments name (relative to the folder).
    pub hints: BTreeSet<String>,
    /// The folder's tree when the call began.
    pub before_tree: String,
    /// Files assigned to this call so far.
    pub files: BTreeSet<String>,
    /// Of `files`, those the call may not have written (see the module).
    pub uncertain: BTreeSet<String>,
}

impl Window {
    #[must_use]
    pub fn new(call_id: &str, tool_name: &str, before_tree: &str) -> Self {
        Self {
            call_id: call_id.to_string(),
            tool_name: tool_name.to_string(),
            session_id: String::new(),
            runtime_pid: None,
            opened: Instant::now(),
            hints: BTreeSet::new(),
            before_tree: before_tree.to_string(),
            files: BTreeSet::new(),
            uncertain: BTreeSet::new(),
        }
    }

    fn precise(&self) -> bool {
        PRECISE_TOOLS.contains(&self.tool_name.as_str()) && !self.hints.is_empty()
    }
}

/// A process a call started that keeps running after the call returned.
#[derive(Clone, Debug)]
pub struct Owner {
    pub call_id: String,
    pub pid: Option<u32>,
    /// When its call returned.
    pub since: Instant,
}

/// What the watcher thought of the last write it saw to a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// During these calls.
    During(Vec<String>),
    /// While these background owners were alive (their call ids).
    Background(Vec<String>),
    /// Outside every call, no background process alive.
    Hand,
}

/// Who changed a path that changed between two calls.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Between {
    Hand,
    /// A background process; its call when it is known.
    Background(Option<String>),
}

pub struct Attributor {
    windows: Vec<Window>,
    owners: Vec<Owner>,
    /// The calls whose background process lived since the last call ended
    /// (dead since or not): until the next call begins, a change between
    /// calls is theirs, never the person's.
    lived: Vec<String>,
    /// When each followed process was first seen dead, by its call: a
    /// write made after that is not its own (P1).
    died: Vec<(String, std::time::SystemTime)>,
    seen: HashMap<String, Seen>,
    alive: fn(u32) -> bool,
    owner_ttl: Duration,
}

impl Attributor {
    pub fn new(alive: fn(u32) -> bool) -> Self {
        Self {
            windows: Vec::new(),
            owners: Vec::new(),
            lived: Vec::new(),
            died: Vec::new(),
            seen: HashMap::new(),
            alive,
            owner_ttl: OWNER_TTL,
        }
    }

    /// How long a process without a pid is taken as alive.
    pub fn set_owner_ttl(&mut self, ttl: Duration) {
        self.owner_ttl = ttl;
    }

    pub fn has_open_windows(&self) -> bool {
        !self.windows.is_empty()
    }

    pub fn is_open(&self, call_id: &str) -> bool {
        self.windows.iter().any(|window| window.call_id == call_id)
    }

    pub fn open(&mut self, window: Window) {
        self.windows.retain(|open| open.call_id != window.call_id);
        self.windows.push(window);
    }

    pub fn close(&mut self, call_id: &str) -> Option<Window> {
        let index = self
            .windows
            .iter()
            .position(|window| window.call_id == call_id)?;
        let window = self.windows.remove(index);
        // A new time between calls starts: the processes alive now live in
        // it, and so does one this very call left (it outlived its call,
        // even if it is already gone).
        if self.windows.is_empty() {
            let left = self
                .owners
                .iter()
                .any(|owner| owner.call_id == window.call_id);
            let mut lived = self.live_owners();
            if left && !lived.contains(&window.call_id) {
                lived.push(window.call_id.clone());
            }
            self.died.retain(|(call, _)| lived.contains(call));
            self.lived = lived;
        }
        Some(window)
    }

    pub fn add_owner(&mut self, owner: Owner) {
        if self.windows.is_empty() && !self.lived.contains(&owner.call_id) {
            self.lived.push(owner.call_id.clone());
        }
        self.owners.push(owner);
    }

    /// Owners whose process still runs. One whose pid is unknown cannot be
    /// shown dead: it is taken as alive for [`OWNER_TTL`] after its call.
    fn live_owners(&mut self) -> Vec<String> {
        let (alive, ttl) = (self.alive, self.owner_ttl);
        let now = std::time::SystemTime::now();
        let mut died: Vec<String> = Vec::new();
        self.owners.retain(|owner| {
            let lives = match owner.pid {
                Some(pid) => alive(pid),
                None => owner.since.elapsed() < ttl,
            };
            if !lives {
                died.push(owner.call_id.clone());
            }
            lives
        });
        for call in died {
            if !self.died.iter().any(|(known, _)| *known == call) {
                self.died.push((call, now));
            }
        }
        let mut calls: Vec<String> = self.owners.iter().map(|o| o.call_id.clone()).collect();
        calls.dedup();
        calls
    }

    /// The owners alive now, or that lived since the last call ended
    /// (between calls only: during a call, what lives now), but not one seen
    /// dead before `written` (a write made after it died is not its own).
    fn lived_owners(&mut self, written: Option<std::time::SystemTime>) -> Vec<String> {
        let mut calls = self.live_owners();
        if self.windows.is_empty() {
            for call in &self.lived {
                let dead_before = written.is_some_and(|written| {
                    self.died
                        .iter()
                        .any(|(dead, at)| dead == call && *at < written)
                });
                if !calls.contains(call) && !dead_before {
                    calls.push(call.clone());
                }
            }
        }
        calls
    }

    /// A write the watcher saw to `path`, judged now.
    pub fn saw(&mut self, path: String) {
        if self.seen.len() >= MAX_SEEN && !self.seen.contains_key(&path) {
            self.seen.clear();
        }
        let verdict = if self.windows.is_empty() {
            let owners = self.lived_owners(Some(std::time::SystemTime::now()));
            if owners.is_empty() {
                Seen::Hand
            } else {
                Seen::Background(owners)
            }
        } else {
            Seen::During(self.windows.iter().map(|w| w.call_id.clone()).collect())
        };
        self.seen.insert(path, verdict);
    }

    /// Whether a background process is alive or may be.
    pub fn has_live_owners(&mut self) -> bool {
        !self.live_owners().is_empty()
    }

    /// Assigns a path that changed while calls were open to one of them.
    /// `ending` is the call whose end found the change, the default when
    /// nothing else decides.
    pub fn assign(&mut self, path: &str, ending: Option<&str>) {
        let Some((owner, guessed)) = self.owner_of(path, ending) else {
            return;
        };
        let background = !self.live_owners().is_empty();
        if let Some(window) = self.windows.iter_mut().find(|w| w.call_id == owner) {
            let named = window.hints.contains(path);
            let long = window.opened.elapsed() >= super::LONG_CALL;
            let uncertain = guessed
                || (window.precise() && !named)
                || (background && !named)
                || (long && !named);
            window.files.insert(path.to_string());
            if uncertain {
                window.uncertain.insert(path.to_string());
            }
        }
    }

    /// The call a path goes to, and whether that was a guess.
    fn owner_of(&self, path: &str, ending: Option<&str>) -> Option<(String, bool)> {
        match self.windows.as_slice() {
            [] => return None,
            [only] => return Some((only.call_id.clone(), false)),
            _ => {}
        }
        let named: Vec<&Window> = self
            .windows
            .iter()
            .filter(|window| window.hints.contains(path))
            .collect();
        if let [only] = named.as_slice() {
            return Some((only.call_id.clone(), false));
        }
        if let Some(Seen::During(calls)) = self.seen.get(path) {
            let open: Vec<&String> = calls.iter().filter(|call| self.is_open(call)).collect();
            if let [only] = open.as_slice() {
                return Some(((*only).clone(), false));
            }
        }
        ending
            .filter(|call| self.is_open(call))
            .map(str::to_string)
            .or_else(|| self.windows.last().map(|w| w.call_id.clone()))
            .map(|call| (call, true))
    }

    /// Open calls that should have ended: open longer than `ttl`, or
    /// reported by a runtime process that no longer runs.
    pub fn stale(&self, ttl: Duration) -> Vec<String> {
        self.windows
            .iter()
            .filter(|window| {
                window.opened.elapsed() >= ttl
                    || window.runtime_pid.is_some_and(|pid| !(self.alive)(pid))
            })
            .map(|window| window.call_id.clone())
            .collect()
    }

    /// The open calls of `session_id` (none of them is still running once
    /// that session's turn has ended).
    pub fn open_in(&self, session_id: &str) -> Vec<String> {
        self.windows
            .iter()
            .filter(|window| window.session_id == session_id)
            .map(|window| window.call_id.clone())
            .collect()
    }

    /// Every open call.
    pub fn open_calls(&self) -> Vec<String> {
        self.windows.iter().map(|w| w.call_id.clone()).collect()
    }

    pub fn open_count(&self) -> usize {
        self.windows.len()
    }

    /// Who changed a path that changed while no call was open. The watcher's
    /// verdict decides when it saw the write; without one (no watcher, or a
    /// write it missed), a background process still alive now takes it, and
    /// otherwise it is the person's.
    #[cfg(test)]
    pub fn between(&mut self, path: &str) -> Between {
        self.between_at(path, None)
    }

    /// [`Self::between`], knowing when the file was last written (its
    /// mtime): a process seen dead before that did not write it.
    pub fn between_at(&mut self, path: &str, written: Option<std::time::SystemTime>) -> Between {
        let from_watcher = match self.seen.get(path) {
            Some(Seen::Hand) => Some(Between::Hand),
            Some(Seen::Background(owners)) => Some(Between::Background(match owners.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            })),
            // A write seen during a call that has since ended was in that
            // call's step; this later change was not seen.
            Some(Seen::During(_)) | None => None,
        };
        let owners = self.lived_owners(written);
        // The watcher saw no process alive, but one lived since the last
        // call: the write may be its own.
        if from_watcher == Some(Between::Hand) && !owners.is_empty() {
            return Between::Background(match owners.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            });
        }
        if let Some(verdict) = from_watcher {
            return verdict;
        }
        match owners.as_slice() {
            [] => Between::Hand,
            [only] => Between::Background(Some(only.clone())),
            _ => Between::Background(None),
        }
    }

    /// Forgets the watcher's verdicts once a snapshot has used them.
    pub fn forget_seen(&mut self) {
        self.seen.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(call: &str, hints: &[&str]) -> Window {
        let mut window = Window::new(call, "patch", "t");
        window.hints = hints.iter().map(|h| (*h).to_string()).collect();
        window
    }

    fn owner(call: &str, pid: Option<u32>) -> Owner {
        Owner {
            call_id: call.to_string(),
            pid,
            since: Instant::now(),
        }
    }

    fn always(_: u32) -> bool {
        true
    }

    fn never(_: u32) -> bool {
        false
    }

    #[test]
    fn one_open_call_takes_every_change() {
        let mut att = Attributor::new(never);
        att.open(window("a", &[]));
        att.assign("x.rs", None);
        assert_eq!(att.close("a").unwrap().files.len(), 1);
    }

    #[test]
    fn parallel_calls_split_by_their_arguments_then_by_the_watcher() {
        let mut att = Attributor::new(never);
        att.open(window("a", &["a.rs"]));
        att.open(window("b", &["b.rs"]));
        att.saw("gen.txt".into());
        att.assign("b.rs", Some("a"));
        att.assign("a.rs", Some("a"));
        att.assign("gen.txt", Some("a"));
        let a = att.close("a").unwrap();
        assert_eq!(a.files, ["a.rs", "gen.txt"].map(String::from).into());
        // A patch named a.rs: the generated file was not its doing for sure.
        assert_eq!(a.uncertain, ["gen.txt"].map(String::from).into());
        let b = att.close("b").unwrap();
        assert_eq!(b.files, ["b.rs"].map(String::from).into());
        assert!(b.uncertain.is_empty());
    }

    #[test]
    fn a_write_during_a_call_while_a_process_lives_is_uncertain() {
        let mut att = Attributor::new(always);
        att.add_owner(owner("t0", Some(42)));
        let mut shell = Window::new("t1", "terminal", "t");
        shell.hints = BTreeSet::new();
        att.open(shell);
        att.assign("out.log", Some("t1"));
        let shell = att.close("t1").unwrap();
        assert_eq!(shell.uncertain, ["out.log"].map(String::from).into());

        // Alone, a shell's writes are its own.
        let mut att = Attributor::new(never);
        att.open(Window::new("t2", "terminal", "t"));
        att.assign("out.log", Some("t2"));
        assert!(att.close("t2").unwrap().uncertain.is_empty());
    }

    #[test]
    fn a_file_a_long_call_did_not_name_is_uncertain() {
        let mut att = Attributor::new(never);
        let mut long = Window::new("t1", "terminal", "t");
        long.opened = Instant::now()
            .checked_sub(super::super::LONG_CALL + Duration::from_secs(1))
            .expect("the machine has been up for more than half a minute");
        att.open(long);
        att.assign("notes.md", Some("t1"));
        assert_eq!(
            att.close("t1").unwrap().uncertain,
            ["notes.md"].map(String::from).into()
        );
        // A short call keeps what it changed.
        att.open(Window::new("t2", "terminal", "t"));
        att.assign("out.txt", Some("t2"));
        assert!(att.close("t2").unwrap().uncertain.is_empty());
    }

    #[test]
    fn a_call_left_open_goes_stale_with_its_runtime_or_its_age() {
        let mut att = Attributor::new(never);
        let mut call = Window::new("c1", "terminal", "t");
        call.runtime_pid = Some(4242);
        att.open(call);
        att.open(Window::new("c2", "terminal", "t"));
        // c1's runtime is gone; c2 said no pid and is young.
        assert_eq!(att.stale(Duration::from_secs(3600)), vec!["c1"]);
        assert_eq!(att.stale(Duration::ZERO), vec!["c1", "c2"]);
    }

    #[test]
    fn a_process_without_a_pid_is_alive_for_a_while_only() {
        let mut att = Attributor::new(never);
        att.add_owner(owner("t1", None));
        assert_eq!(
            att.between("late.txt"),
            Between::Background(Some("t1".into()))
        );
        att.set_owner_ttl(Duration::ZERO);
        // It lived since the last call: still its own until a call ends.
        assert_eq!(
            att.between("late.txt"),
            Between::Background(Some("t1".into()))
        );
        att.open(Window::new("c2", "terminal", "t"));
        att.close("c2");
        assert_eq!(att.between("late.txt"), Between::Hand);
    }

    /// Alert 2: a process a call left, dead before the write is judged, or
    /// before the watcher saw it, lived since that call: the change between
    /// calls is the background's (uncertain), never the person's. After the
    /// next call ends without one, the hand is the person's again.
    #[test]
    fn a_process_that_lived_since_the_last_call_takes_the_change() {
        let mut att = Attributor::new(never);
        att.open(Window::new("c1", "terminal", "t"));
        att.add_owner(owner("c1", Some(42)));
        att.close("c1");
        att.saw("out.log".into());
        assert_eq!(
            att.between("out.log"),
            Between::Background(Some("c1".into()))
        );
        assert_eq!(
            att.between("unseen.log"),
            Between::Background(Some("c1".into()))
        );
        att.open(Window::new("c2", "patch", "t"));
        att.close("c2");
        att.saw("notes.md".into());
        assert_eq!(att.between("notes.md"), Between::Hand);
    }

    #[test]
    fn a_write_outside_every_call_is_by_hand_unless_a_process_runs() {
        let mut att = Attributor::new(never);
        att.saw("notes.md".into());
        assert_eq!(att.between("notes.md"), Between::Hand);
        assert_eq!(att.between("unseen.md"), Between::Hand);

        let mut att = Attributor::new(always);
        att.add_owner(owner("t1", Some(42)));
        att.saw("out.log".into());
        assert_eq!(
            att.between("out.log"),
            Between::Background(Some("t1".into()))
        );
        // Unseen, while the process runs: still the process.
        assert_eq!(
            att.between("other.log"),
            Between::Background(Some("t1".into()))
        );
    }

    #[test]
    fn the_verdict_is_the_one_made_when_the_write_was_seen() {
        let mut att = Attributor::new(always);
        // Seen during a call: the call's, whatever lives after it.
        att.open(Window::new("c1", "terminal", "t"));
        att.saw("in.txt".into());
        att.close("c1");
        att.add_owner(owner("c1", Some(42)));
        assert_eq!(
            att.between("in.txt"),
            Between::Background(Some("c1".into()))
        );
        // Seen while the process runs: the process's, even after it died.
        att.saw("late.txt".into());
        att.alive = never;
        assert_eq!(
            att.between("late.txt"),
            Between::Background(Some("c1".into()))
        );
    }
}
