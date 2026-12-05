//! The handshake with the surface (lot C7.5, pass 2, E2).
//!
//! The loop never makes a model's turn: it asks the window for it, through
//! the event [`super::effects::TEAM_EVENT`]. An event with no listener is
//! lost without a word, so a loop that starts before any surface listens
//! would write the line of a turn, reserve its price, and nobody would ever
//! take it: at the next launch that line is lost and counted as spent, and
//! the turn is asked again, and so on, with no call ever made.
//!
//! So nothing is reserved, and no loop starts, until a surface said it
//! listens. The surface says it with the command `code_team_loop_listen`
//! (`listening: true`), once its listener of the event is in place, and again
//! before the lease runs out ([`LEASE`], the answer says how long), as long as
//! it listens. A window reloaded or closed stops renewing: past the lease no
//! new turn goes out (the loop waits, nothing spent), and the turns already
//! out end at their own deadline ([`super::TURN_DEADLINE`]). The surface
//! says it stops listening with `listening: false`.
//!
//! The lease is memory, like what is alive (ADR-0018): after a restart no
//! surface listens, and the sweep of the launch waits for the surface's first
//! hello, which drives the running loops again.
//!
//! **One window holds the lease** (pass 3, N-E). The lease names the window
//! that said hello, by the label of the `tauri::Window` the command ran in. A
//! second window that says hello while the first one's lease runs is refused
//! (`listening: false`, `heldBy`), and the paid turn goes to the holder alone
//! (`emit_to`), so two windows never both make the one turn that was
//! reserved. A holder that closes without saying bye frees the lease when it
//! runs out. The lease is the app's, not a mandate's: every mandate's turns
//! go to the same window.
//!
//! **Who goes on after a wait** (pass 3, N-E). A drive that ends `Later` (the
//! database was busy), and a turn handed out whose deadline passes, are not
//! forgotten until a launch: each leaves a wake ([`Wakes`]) in memory, due
//! now or at the deadline. The next hello of the surface (it renews every
//! 15 s) takes what is due and drives those loops again. A wake is a hint
//! and never the truth: lost with the process, it is rebuilt by the sweep of
//! the first hello, and a drive that has nothing to do changes nothing.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// How long a hello holds. The surface renews it at a third of it.
pub const LEASE: Duration = Duration::from_secs(45);

/// The wake that stands for "every running loop": the sweep could not read
/// which ones run.
pub const ALL: &str = "*";

/// What a send says when no window holds the lease at that moment. The loop
/// reads it: a turn nobody could be handed is not a turn that failed.
pub const NO_WINDOW: &str = "No window listens to the team's turns.";

/// The window that listens, and since when.
#[derive(Clone, Debug)]
struct Lease {
    window: String,
    at: Instant,
}

/// What a hello got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hello {
    /// The window holds the lease, for [`LEASE`] from now.
    Held,
    /// Another window holds it: nothing changed.
    Taken { by: String },
}

/// The lease of the surface: one window, for a while.
#[derive(Default)]
pub struct Surface {
    lease: Mutex<Option<Lease>>,
}

impl Surface {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lease: Mutex::new(None),
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Lease>> {
        self.lease
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `window` listens at `at`: it holds the lease, or renews the one it
    /// holds, unless another window's lease still runs.
    pub fn hello_at(&self, window: &str, at: Instant) -> Hello {
        let mut slot = self.slot();
        if let Some(held) = slot.as_ref() {
            if held.window != window && at.saturating_duration_since(held.at) < LEASE {
                return Hello::Taken {
                    by: held.window.clone(),
                };
            }
        }
        *slot = Some(Lease {
            window: window.to_string(),
            at,
        });
        Hello::Held
    }

    /// `window` stops listening. Only the holder can: another window's bye
    /// changes nothing. Whether the lease was freed.
    pub fn bye(&self, window: &str) -> bool {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|held| held.window == window) {
            *slot = None;
            return true;
        }
        false
    }

    /// The window that listens at `now`, within its lease.
    #[must_use]
    pub fn holder_at(&self, now: Instant) -> Option<String> {
        self.slot()
            .as_ref()
            .filter(|held| now.saturating_duration_since(held.at) < LEASE)
            .map(|held| held.window.clone())
    }

    /// Whether a surface listened at `now`, within its lease.
    #[must_use]
    pub fn listening_at(&self, now: Instant) -> bool {
        self.holder_at(now).is_some()
    }

    /// Hands `send` the label of the window that listens: the one place a
    /// paid turn is sent from, to that window alone. An error when none
    /// listens, so nothing is sent to a window that is not there.
    ///
    /// # Errors
    ///
    /// No window listens, or `send` failed.
    pub fn deliver_at<T>(
        &self,
        now: Instant,
        send: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(window) = self.holder_at(now) else {
            return Err(NO_WINDOW.into());
        };
        send(&window)
    }

    /// What the command `code_team_loop_listen` does, at `now`: the answer
    /// the window reads, and what must be driven again because of it.
    pub fn listen(&self, window: &str, listening: bool, now: Instant, wakes: &Wakes) -> Heard {
        if !listening {
            let freed = self.bye(window);
            return Heard {
                answer: json!({"listening": false}),
                relaunch: Relaunch::Nothing,
                freed,
            };
        }
        let before = self.listening_at(now);
        match self.hello_at(window, now) {
            Hello::Taken { by } => Heard {
                answer: json!({"listening": false, "heldBy": by}),
                relaunch: Relaunch::Nothing,
                freed: false,
            },
            Hello::Held => {
                let answer = json!({
                    "listening": true,
                    "leaseSeconds": LEASE.as_secs(),
                    "window": window,
                });
                // The first hello after a launch (or after a lease that ran
                // out) takes every running loop, which waited for it.
                let relaunch = if before {
                    let due = wakes.take_due(now);
                    if due.iter().any(|mandate| mandate == ALL) {
                        Relaunch::All
                    } else if due.is_empty() {
                        Relaunch::Nothing
                    } else {
                        Relaunch::Some(due)
                    }
                } else {
                    wakes.take_due(now);
                    Relaunch::All
                };
                Heard {
                    answer,
                    relaunch,
                    freed: false,
                }
            }
        }
    }
}

/// What a hello makes the app drive again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Relaunch {
    Nothing,
    /// Every running loop.
    All,
    /// These mandates' loops: a wake of theirs came due.
    Some(Vec<String>),
}

/// The result of [`Surface::listen`].
#[derive(Clone, Debug)]
pub struct Heard {
    pub answer: Value,
    pub relaunch: Relaunch,
    /// A bye that freed the lease.
    pub freed: bool,
}

/// The loops to drive again, and when: memory, a hint to the next hello and
/// never the source of truth. Keeps the earliest time asked for a mandate.
#[derive(Default)]
pub struct Wakes {
    due: Mutex<HashMap<String, Instant>>,
}

impl Wakes {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Instant>> {
        self.due
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `mandate` is to be driven again from `when` on.
    pub fn at(&self, mandate: &str, when: Instant) {
        let mut map = self.map();
        let entry = map.entry(mandate.to_string()).or_insert(when);
        if when < *entry {
            *entry = when;
        }
    }

    /// The mandates whose wake is due at `now`, taken out.
    pub fn take_due(&self, now: Instant) -> Vec<String> {
        let mut map = self.map();
        let due: Vec<String> = map
            .iter()
            .filter(|(_, when)| **when <= now)
            .map(|(mandate, _)| mandate.clone())
            .collect();
        for mandate in &due {
            map.remove(mandate);
        }
        due
    }

    /// The loop needs no wake any more (finished, stopped, or waiting for a
    /// person who will drive it by a command).
    pub fn forget(&self, mandate: &str) {
        self.map().remove(mandate);
    }

    /// When `mandate` is due, if it is waiting for a wake.
    #[must_use]
    pub fn when(&self, mandate: &str) -> Option<Instant> {
        self.map().get(mandate).copied()
    }
}

/// The app's surface.
pub static SURFACE: Surface = Surface::new();

/// The app's wakes.
pub static WAKES: std::sync::LazyLock<Wakes> = std::sync::LazyLock::new(Wakes::new);

/// The window that listens now, if any.
#[must_use]
pub fn holder() -> Option<String> {
    SURFACE.holder_at(Instant::now())
}

/// Whether a surface listens now.
#[must_use]
pub fn listening() -> bool {
    SURFACE.listening_at(Instant::now())
}

/// Sends to the window that listens, alone: `send` is given its label.
///
/// # Errors
///
/// No window listens, or `send` failed.
pub fn deliver<T>(send: impl FnOnce(&str) -> Result<T, String>) -> Result<T, String> {
    SURFACE.deliver_at(Instant::now(), send)
}
