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
//!   started is still alive, it belongs to that process (and to its call,
//!   when there is exactly one);
//! - otherwise it was made by hand, and a rewind never undoes it.
//!
//! Nothing here touches the disk: the watcher and the clock are fed in, so
//! the rules are tested on their own.

use std::collections::{BTreeSet, HashMap};

/// A cap on the paths remembered between two snapshots. Past it the record
/// is dropped and the next changes are judged without it (see
/// [`Attributor::between`]).
const MAX_SEEN: usize = 50_000;

/// An open tool call.
#[derive(Clone, Debug)]
pub struct Window {
    pub call_id: String,
    pub tool_name: String,
    /// Files the call's arguments name (relative to the folder).
    pub hints: BTreeSet<String>,
    /// The folder's tree when the call began.
    pub before_tree: String,
    /// Files assigned to this call so far.
    pub files: BTreeSet<String>,
}

/// A process a call started that keeps running after the call returned.
#[derive(Clone, Debug)]
pub struct Owner {
    pub call_id: String,
    pub pid: Option<u32>,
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
    seen: HashMap<String, Seen>,
    alive: fn(u32) -> bool,
}

impl Attributor {
    pub fn new(alive: fn(u32) -> bool) -> Self {
        Self {
            windows: Vec::new(),
            owners: Vec::new(),
            seen: HashMap::new(),
            alive,
        }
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
        Some(self.windows.remove(index))
    }

    pub fn add_owner(&mut self, owner: Owner) {
        self.owners.push(owner);
    }

    /// Owners whose process still runs. One whose pid is unknown is taken
    /// as alive until the run ends: it cannot be shown dead.
    fn live_owners(&mut self) -> Vec<String> {
        let alive = self.alive;
        self.owners.retain(|owner| owner.pid.map_or(true, alive));
        let mut calls: Vec<String> = self.owners.iter().map(|o| o.call_id.clone()).collect();
        calls.dedup();
        calls
    }

    /// A write the watcher saw to `path`, judged now.
    pub fn saw(&mut self, path: String) {
        if self.seen.len() >= MAX_SEEN && !self.seen.contains_key(&path) {
            self.seen.clear();
        }
        let verdict = if self.windows.is_empty() {
            let owners = self.live_owners();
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

    /// Assigns a path that changed while calls were open to one of them.
    /// `ending` is the call whose end found the change, the default when
    /// nothing else decides.
    pub fn assign(&mut self, path: &str, ending: Option<&str>) {
        let Some(owner) = self.owner_of(path, ending) else {
            return;
        };
        if let Some(window) = self.windows.iter_mut().find(|w| w.call_id == owner) {
            window.files.insert(path.to_string());
        }
    }

    fn owner_of(&self, path: &str, ending: Option<&str>) -> Option<String> {
        match self.windows.as_slice() {
            [] => return None,
            [only] => return Some(only.call_id.clone()),
            _ => {}
        }
        let named: Vec<&Window> = self
            .windows
            .iter()
            .filter(|window| window.hints.contains(path))
            .collect();
        if let [only] = named.as_slice() {
            return Some(only.call_id.clone());
        }
        if let Some(Seen::During(calls)) = self.seen.get(path) {
            let open: Vec<&String> = calls.iter().filter(|call| self.is_open(call)).collect();
            if let [only] = open.as_slice() {
                return Some((*only).clone());
            }
        }
        ending
            .filter(|call| self.is_open(call))
            .map(str::to_string)
            .or_else(|| self.windows.last().map(|w| w.call_id.clone()))
    }

    /// Who changed a path that changed while no call was open. The watcher's
    /// verdict decides when it saw the write; without one (no watcher, or a
    /// write it missed), a background process still alive now takes it, and
    /// otherwise it is the person's.
    pub fn between(&mut self, path: &str) -> Between {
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
        if let Some(verdict) = from_watcher {
            return verdict;
        }
        let owners = self.live_owners();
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
        Window {
            call_id: call.to_string(),
            tool_name: "patch".to_string(),
            hints: hints.iter().map(|h| (*h).to_string()).collect(),
            before_tree: "t".to_string(),
            files: BTreeSet::new(),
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
        let b = att.close("b").unwrap();
        assert_eq!(b.files, ["b.rs"].map(String::from).into());
    }

    #[test]
    fn a_write_outside_every_call_is_by_hand_unless_a_process_runs() {
        let mut att = Attributor::new(never);
        att.saw("notes.md".into());
        assert_eq!(att.between("notes.md"), Between::Hand);
        assert_eq!(att.between("unseen.md"), Between::Hand);

        let mut att = Attributor::new(always);
        att.add_owner(Owner {
            call_id: "t1".into(),
            pid: Some(42),
        });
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
        let mut att = Attributor::new(never);
        // The process is dead: writes seen now are the person's, even though
        // an owner was recorded.
        att.add_owner(Owner {
            call_id: "t1".into(),
            pid: Some(42),
        });
        att.saw("late.txt".into());
        assert_eq!(att.between("late.txt"), Between::Hand);
    }
}
