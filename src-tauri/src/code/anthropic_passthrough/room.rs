//! The waiting room of the passthrough's connections (ADR-0128, third
//! addendum): who may wait to say who they are, and who goes when it is
//! full.

use std::sync::{Arc, Mutex};

use super::WAITING_CONNECTIONS;

/// The connections still sending their head, oldest first. A full room
/// closes its oldest to let a newcomer in: a flood of silent connections
/// reopened in a loop only ever evicts itself, and the engine's connection,
/// whose head comes at once, is read before its turn to go comes. A
/// connection leaves the room as soon as its head is read, so one that has
/// presented its token is never evicted.
#[derive(Default)]
pub(crate) struct Room {
    waiting: Mutex<Waiting>,
}

/// The last id given, and the connections still waiting, oldest first.
type Waiting = (
    u64,
    std::collections::VecDeque<(u64, Arc<tokio::sync::Notify>)>,
);

/// A connection's place in the [`Room`], given up when dropped.
pub(crate) struct Seat {
    room: Arc<Room>,
    id: u64,
    pub(super) evicted: Arc<tokio::sync::Notify>,
}

impl Room {
    fn lock(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A seat for a newcomer, the oldest waiting connection evicted first
    /// when the room is full.
    pub(crate) fn enter(self: &Arc<Self>) -> Seat {
        let mut room = self.lock();
        while room.1.len() >= WAITING_CONNECTIONS {
            if let Some((_, evicted)) = room.1.pop_front() {
                evicted.notify_one();
            }
        }
        room.0 += 1;
        let id = room.0;
        let evicted = Arc::new(tokio::sync::Notify::new());
        room.1.push_back((id, evicted.clone()));
        Seat {
            room: self.clone(),
            id,
            evicted,
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let id = self.id;
        self.room.lock().1.retain(|(waiting, _)| *waiting != id);
    }
}
