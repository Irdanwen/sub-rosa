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

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a hello holds. The surface renews it at a third of it.
pub const LEASE: Duration = Duration::from_secs(45);

static HEARD: Mutex<Option<Instant>> = Mutex::new(None);

fn heard() -> std::sync::MutexGuard<'static, Option<Instant>> {
    HEARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A surface listens: the lease starts again from `at`.
pub fn hello_at(at: Instant) {
    *heard() = Some(at);
}

/// A surface listens now. Returns the lease it holds.
pub fn hello() -> Duration {
    hello_at(Instant::now());
    LEASE
}

/// The surface stops listening.
pub fn bye() {
    *heard() = None;
}

/// Whether a surface listened at `now`, within its lease.
#[must_use]
pub fn listening_at(now: Instant) -> bool {
    heard().is_some_and(|at| now.saturating_duration_since(at) < LEASE)
}

/// Whether a surface listens now.
#[must_use]
pub fn listening() -> bool {
    listening_at(Instant::now())
}
