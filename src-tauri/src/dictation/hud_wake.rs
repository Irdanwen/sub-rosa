//! The meeting prompt's wake of the dictation HUD (macOS's meeting
//! detection alone), apart from `dictation.rs` for its size.

use super::{default_hud_position, set_window_alpha, HUD_WOKEN_FADED};
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewWindow};

/// Wake the HUD window for the meeting prompt without revealing it. The
/// webview of a long-hidden window may be suspended and slow to process the
/// detection event, but showing it eagerly at full alpha flashes a stale
/// frame — bare frost, then a clipped pill — until the webview's resize
/// lands. Show it fully transparent instead; the webview sizes the window
/// and fades it in via dictation_hud_show.
pub(crate) fn wake_hud_window(app: &AppHandle) {
    if let Some(hud) = app.get_webview_window("hud") {
        if hud.is_visible().unwrap_or(false) {
            // Already up — either with real content (leave it alone) or
            // from an earlier wake (already transparent).
            return;
        }
        // Meeting prompts always come up top-center; dictation_hud_show
        // re-centers precisely once the webview has sized the window.
        position_hud_window_top_center(&hud);
        HUD_WOKEN_FADED.store(true, std::sync::atomic::Ordering::Relaxed);
        let alpha_hud = hud.clone();
        let _ = app.run_on_main_thread(move || set_window_alpha(&alpha_hud, 0.0));
        let _ = hud.show();
    }
}

/// Meeting prompts always enter at the default top-center spot. They're
/// transient notifications, not the user's parked dictation pill, so the
/// saved drag position doesn't apply to them.
fn position_hud_window_top_center(hud: &WebviewWindow) {
    let Ok(window_size) = hud.outer_size() else {
        return;
    };
    if let Some((x, y)) = default_hud_position(hud, window_size) {
        let _ = hud.set_position(PhysicalPosition::new(x, y));
    }
}
