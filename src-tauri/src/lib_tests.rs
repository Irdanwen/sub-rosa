//! The app's own small tests of `lib.rs` (single instance, the close-tab
//! menu), in a file of their own so `lib.rs` stays under the file-size
//! ratchet (a pure move, merge of P5, 2026-11-16).

use super::{should_emit_close_tab_event, single_instance_enabled_for_build};

#[test]
fn single_instance_is_disabled_for_dev_builds_by_default() {
    assert!(!single_instance_enabled_for_build(true, false));
}

#[test]
fn single_instance_can_be_forced_on_for_dev_builds() {
    assert!(single_instance_enabled_for_build(true, true));
}

#[test]
fn single_instance_remains_enabled_for_release_builds() {
    assert!(single_instance_enabled_for_build(false, false));
}

#[test]
fn close_tab_menu_emits_only_when_main_window_focus_is_known_true() {
    assert!(should_emit_close_tab_event(Some(true)));
    assert!(!should_emit_close_tab_event(Some(false)));
    assert!(!should_emit_close_tab_event(None));
}
