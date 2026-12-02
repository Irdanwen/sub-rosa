//! How the loop's events reach a window (lot C7.5, pass 4, N-H).
//!
//! The sending sits behind a small trait so that what the app promises, a
//! paid turn to the window that holds the lease and to it alone, a finish to
//! that window or to all when none holds it, is a test and not a reading.
//! [`TauriWire`] is the app's; the tests give a double that records.

use std::time::Instant;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use super::effects::TEAM_EVENT;
use super::surface::Surface;
use super::turns::TurnRequest;

/// What can be said to the windows of the app.
pub trait Wire {
    /// `payload` to the window labelled `window`, alone.
    ///
    /// # Errors
    ///
    /// The window could not be told.
    fn send_to(&self, window: &str, event: &str, payload: &Value) -> Result<(), String>;

    /// `payload` to every window.
    ///
    /// # Errors
    ///
    /// The windows could not be told.
    fn broadcast(&self, event: &str, payload: &Value) -> Result<(), String>;
}

/// The app's windows.
pub struct TauriWire(pub AppHandle);

impl Wire for TauriWire {
    fn send_to(&self, window: &str, event: &str, payload: &Value) -> Result<(), String> {
        self.0
            .emit_to(window, event, payload)
            .map_err(|error| error.to_string())
    }

    fn broadcast(&self, event: &str, payload: &Value) -> Result<(), String> {
        self.0
            .emit(event, payload)
            .map_err(|error| error.to_string())
    }
}

/// A paid turn, to the window that holds the lease at `now`, alone: a paid
/// turn made by two windows would be one reservation and two calls.
///
/// # Errors
///
/// No window holds the lease ([`super::surface::NO_WINDOW`]), or the window
/// could not be told.
pub fn send_turn<W: Wire>(
    wire: &W,
    surface: &Surface,
    now: Instant,
    turn: &TurnRequest,
) -> Result<(), String> {
    let payload = serde_json::to_value(turn).map_err(|error| error.to_string())?;
    surface.deliver_at(now, |window| wire.send_to(window, TEAM_EVENT, &payload))
}

/// The end of a loop: said to the window that listens, and when none does, to
/// all (it is only an event, and nothing is paid for it).
///
/// # Errors
///
/// The windows could not be told.
pub fn send_finish<W: Wire>(
    wire: &W,
    surface: &Surface,
    now: Instant,
    mandate_id: &str,
) -> Result<(), String> {
    let event = json!({"finished": true, "mandateId": mandate_id});
    match surface.holder_at(now) {
        Some(window) => wire.send_to(&window, TEAM_EVENT, &event),
        None => wire.broadcast(TEAM_EVENT, &event),
    }
}
