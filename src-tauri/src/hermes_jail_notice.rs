//! The one sentence the person reads when the jail's sweep could not stop a
//! process a sandboxed session started (ADR-0140, addendum 2026-11-10). The
//! sweep keeps that process's mark and tries again before the next jailed
//! spawn; this only says so, once per run of the app.

use std::sync::atomic::{AtomicBool, Ordering};
// The sweep that raises the notice is macOS's (`jail_reaper`'s kept marks).
#[cfg(target_os = "macos")]
use tauri::Emitter;

/// The event the banner listens to.
pub const JAIL_SURVIVOR_EVENT: &str = "subrosa://jail-survivor";

/// Whether the notice waits to be read (a window that opens shows it).
static PENDING: AtomicBool = AtomicBool::new(false);
/// Whether an open window was told already in this run: said once.
#[cfg(target_os = "macos")]
static TOLD: AtomicBool = AtomicBool::new(false);

/// A sweep failed: the notice waits, and an open window is told, once.
#[cfg(target_os = "macos")]
pub(crate) fn raise() {
    PENDING.store(true, Ordering::SeqCst);
    if TOLD.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(app) = crate::carpe_diem::sidecar::app_handle() {
        let _ = app.emit(JAIL_SURVIVOR_EVENT, ());
    }
}

/// Whether the notice waits to be read (a window opened after the sweep).
#[tauri::command]
pub fn hermes_jail_survivor_notice() -> bool {
    PENDING.load(Ordering::SeqCst)
}

/// The person read it.
#[tauri::command]
pub fn dismiss_hermes_jail_survivor_notice() {
    PENDING.store(false, Ordering::SeqCst);
}
