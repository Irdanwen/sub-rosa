// Desktop-only surfaces: HUD windows, tray/menu bar, the Hermes agent runtime (a subprocess,
// forbidden on iOS), the dictation helper, meeting detection and the updater. iOS builds the shared core.
pub mod account;
pub mod actions;
#[cfg(desktop)]
pub mod agent_browser;
#[cfg(desktop)]
pub mod agent_hud;
pub mod agent_lite;
pub mod agent_notes;
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "android")]
pub mod android_exports;
pub mod app_paths;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple_passkey;
pub mod archive;
pub mod ask;
pub mod assignments;
pub mod assistants;
pub mod audio;
pub mod background;
pub mod bible;
#[cfg(desktop)]
pub mod browser_extension;
pub mod calendar;
pub mod carpe_diem;
#[cfg(desktop)]
pub mod chat_bar;
pub mod chat_titles;
pub mod child_env;
pub mod code;
#[cfg(desktop)]
pub mod code_review;
pub mod commands;
pub mod confined_read;
pub mod connectors;
pub mod conversation_export;
#[cfg(desktop)]
pub mod council;
pub mod data_cards;
pub mod db;
pub mod deliverables;
pub mod destinations;
pub mod diagnostics;
#[cfg(desktop)]
pub mod dictation;
#[cfg(mobile)]
pub mod dictation_mobile;
pub mod documents;
pub mod docx;
pub mod domain;
pub mod egress;
pub mod egress_ledger;
mod errands;
pub mod file_lock;
pub mod finance;
pub mod health;
#[cfg(desktop)]
pub mod hermes_bridge;
pub mod hermes_image_fit;
#[cfg(desktop)]
pub mod hermes_jail_notice;
#[cfg(desktop)]
pub mod hermes_working_dir;
pub mod http_client;
pub mod i18n;
pub mod image_refine;
pub mod ingest;
pub mod intent_inbox;
pub mod ios_background;
pub mod june_api;
#[cfg(target_os = "ios")]
pub mod keyboard_ios;
pub mod longform;
#[cfg(desktop)]
pub mod macos_menu_icons;
pub mod map_render;
#[cfg(desktop)]
pub mod meeting_detection;
#[cfg(desktop)]
pub mod meeting_hud;
pub mod memory;
#[cfg(desktop)]
pub mod menu_bar;
pub mod moments;
pub mod note_ai;
pub mod note_export;
pub mod note_processing;
pub mod open_url;
pub mod os_accounts;
pub mod path_confinement;
pub mod personal_data;
pub mod personalization;
#[cfg(target_os = "ios")]
pub mod photos_ios;
pub mod places;
pub mod projects;
pub mod protected_mode;
pub mod providers;
pub mod recording_retention;
pub mod redacted;
pub mod reflex;
pub mod reply_ratings;
pub mod research;
pub mod rewrite_stream;
pub mod saved_items;
pub mod scan;
pub mod score;
#[cfg(desktop)]
pub mod screen_awareness;
pub mod share_inbox;
#[cfg(target_os = "ios")]
pub mod share_ios;
pub mod shareable;
pub mod shotlist;
pub mod skill_packs;
pub mod spotlight;
pub mod sse_lines;
pub mod storefront;
#[cfg(desktop)]
pub mod stream_relay;
pub mod studio_actions;
pub mod studio_ai;
pub mod studio_library;
pub mod studio_project;
pub mod studio_workflows;
pub mod study;
pub mod temporary_chat;
#[cfg(test)]
mod test_python;
#[cfg(test)]
mod test_settle;
#[cfg(desktop)]
pub mod theme_icon;
pub mod timeline; // a bundle's file work builds everywhere; the desktop alone picks its folder
#[cfg(desktop)]
pub mod updates;
pub mod voice;
pub mod watch_relay;
pub mod win_console;
pub mod workflow_actions;

#[cfg(desktop)]
use serde::Deserialize;
#[cfg(desktop)]
use std::sync::Mutex;
#[cfg(target_os = "macos")]
use std::sync::OnceLock;
#[cfg(desktop)]
use tauri::{Emitter, Manager};

#[cfg(desktop)]
const CHECK_FOR_UPDATES_MENU_ID: &str = "check_for_updates";
#[cfg(desktop)]
const CHECK_FOR_UPDATES_EVENT: &str = "june://check-for-updates";
#[cfg(desktop)]
const CLOSE_TAB_MENU_ID: &str = "close_tab";
#[cfg(desktop)]
const CLOSE_TAB_EVENT: &str = "june://close-tab";
#[cfg(desktop)]
const CLOSE_WINDOW_MENU_ID: &str = "close_window_main";
#[cfg(desktop)]
const OPEN_SETTINGS_MENU_ID: &str = "open_settings";
#[cfg(desktop)]
const OPEN_SETTINGS_EVENT: &str = "june://open-settings";

#[cfg(desktop)]
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingPresenceBounds {
    // Sent by the webview on every desktop; read by the macOS first-mouse
    // hit test alone (`contains`).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    x: f64,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    y: f64,
    width: f64,
    height: f64,
}

#[cfg(desktop)]
impl RecordingPresenceBounds {
    #[cfg(target_os = "macos")]
    fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }

    fn is_valid(self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}

#[cfg(desktop)]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetRecordingPresenceBoundsRequest {
    owner_id: String,
    bounds: Option<RecordingPresenceBounds>,
}

#[cfg(desktop)]
#[derive(Debug, Clone)]
struct RegisteredRecordingPresenceBounds {
    owner_id: String,
    // Kept on every desktop, hit-tested on macOS alone.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    bounds: RecordingPresenceBounds,
}

#[cfg(desktop)]
#[derive(Default)]
struct RecordingPresenceBoundsState(Mutex<Option<RegisteredRecordingPresenceBounds>>);

/// Entry point for the iOS/Android app shells generated by `tauri ios init`.
#[cfg(mobile)]
#[tauri::mobile_entry_point]
fn mobile_entry() {
    run();
}

#[cfg(target_os = "macos")]
static MAIN_WINDOW_APP: OnceLock<tauri::AppHandle> = OnceLock::new();
#[cfg(target_os = "macos")]
static MAIN_WINDOW_NS_WINDOW: Mutex<Option<usize>> = Mutex::new(None);
#[cfg(target_os = "macos")]
static MAIN_WINDOW_SEND_EVENT_ORIGINAL: OnceLock<MainWindowSendEventImp> = OnceLock::new();
#[cfg(target_os = "macos")]
type MainWindowSendEventImp = unsafe extern "C-unwind" fn(
    &objc2::runtime::AnyObject,
    objc2::runtime::Sel,
    *mut objc2::runtime::AnyObject,
);

pub fn run() {
    diagnostics::mark("run");
    // The code service works through descriptors (ADR-0125 addendum).
    #[cfg(desktop)]
    code::confined::raise_open_file_limit();
    providers::load_local_env();
    let context = tauri::generate_context!();
    let mut builder = tauri::Builder::default();
    // The gallery streams by byte range (both shells); connector views are served apart (ADR-0092).
    builder = carpe_diem::media_protocol::register(builder);
    builder = connectors::apps::register(builder);
    #[cfg(target_os = "android")]
    {
        builder = builder
            .plugin(android::init())
            .plugin(tauri_plugin_fs::init());
    }

    // Single-instance MUST register before deep-link: a link to a running app launches
    // a second instance, whose argv (the URL on macOS) single-instance forwards, and
    // its `deep-link` feature wires it into `on_open_url`: one signal, cold or warm.
    #[cfg(desktop)]
    {
        if should_register_single_instance_plugin() {
            builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
                use tauri::Manager;
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }));
        }
    }

    let builder = builder
        // deep-link right after single-instance: their handoff (above) stays
        // adjacent; process/updater are order-independent so they follow.
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_haptics::init())
        .plugin(tauri_plugin_os::init());

    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Launch-at-login. LaunchAgent (not AppleScript): it survives macOS upgrades and shows
        // in System Settings -> General -> Login Items. Turning it on stays the person's action.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .on_menu_event(|app, event| {
            if event.id().as_ref() == CHECK_FOR_UPDATES_MENU_ID {
                let _ = app.emit(CHECK_FOR_UPDATES_EVENT, ());
                return;
            }
            if event.id().as_ref() == CLOSE_TAB_MENU_ID {
                emit_close_tab_if_main_window_focused(app);
                return;
            }
            if event.id().as_ref() == CLOSE_WINDOW_MENU_ID {
                close_main_window(app);
                return;
            }
            if event.id().as_ref() == OPEN_SETTINGS_MENU_ID {
                #[cfg(target_os = "macos")]
                show_main_window(app);
                let _ = app.emit(OPEN_SETTINGS_EVENT, ());
            }
        })
        .manage(RecordingPresenceBoundsState::default())
        .manage(hermes_bridge::HermesBridge::default())
        .invoke_handler(tauri::generate_handler![
            theme_icon::set_dock_icon,
            commands::bootstrap_app,
            commands::create_note,
            commands::list_notes,
            commands::search_everything,
            ask::ask_notes,
            ask::ask_cancel,
            ask::semantic::ask_index_status,
            ask::semantic::set_ask_settings,
            reflex::reflex_settings,
            reflex::set_reflex_settings,
            reflex::journal::reflex_journal,
            reflex::journal::reflex_undo,
            diagnostics::diagnostics_report_text,
            egress_ledger::egress_ledger,
            archive::import_archive,
            archive::export_archive,
            note_export::export_note_markdown,
            commands::list_notes_failed_in_transit,
            carpe_diem::settings::carpe_diem_probe_upstream,
            diagnostics::platform_capabilities,
            diagnostics::storage_report,
            diagnostics::purge_transcribed_recordings,
            recording_retention::recordings_retention,
            recording_retention::set_recordings_retention,
            diagnostics::export_diagnostics,
            commands::get_note,
            commands::update_note,
            commands::delete_note,
            commands::delete_notes,
            commands::create_folder,
            commands::list_folders,
            commands::delete_folder,
            commands::rename_folder,
            commands::assign_note_to_folder,
            commands::remove_note_from_folder,
            commands::list_session_folders,
            commands::assign_session_to_folder,
            commands::remove_session_from_folder,
            documents::document_extract,
            projects::project_get,
            projects::project_save,
            projects::project_file_add,
            projects::project_file_delete,
            projects::project_context,
            commands::list_dictionary_entries,
            commands::create_dictionary_entry,
            commands::update_dictionary_entry,
            commands::delete_dictionary_entry,
            commands::list_agent_tasks,
            commands::create_agent_task,
            commands::get_agent_task,
            commands::send_agent_message,
            commands::save_agent_assistant_message,
            commands::save_agent_hermes_session,
            commands::set_agent_task_model,
            commands::suggest_agent_session_title,
            commands::submit_issue_report,
            carpe_diem::issue_reports::issue_reports_get_settings,
            carpe_diem::issue_reports::issue_reports_set_github_token,
            carpe_diem::issue_reports::issue_reports_import_cli_token,
            carpe_diem::issue_reports::issue_reports_clear_github_token,
            carpe_diem::issue_reports::issue_reports_test_token,
            commands::explain_agent_approval,
            commands::cancel_agent_task,
            commands::retry_agent_task,
            commands::fork_agent_task,
            agent_lite::cancel::agent_lite_cancel,
            agent_lite::python::agent_lite_python_reply,
            agent_lite::controls::agent_lite_regenerate,
            agent_lite::controls::agent_lite_edit_last,
            agent_lite::controls::agent_lite_edit_branch,
            commands::list_agent_tool_events,
            commands::delete_agent_task,
            hermes_bridge::hermes_bridge_status,
            hermes_bridge::ensure_hermes_bridge_gateway,
            hermes_bridge::hermes_admin_request,
            hermes_bridge::hermes_mcp_oauth_login,
            hermes_bridge::hermes_reset_bundled_skill,
            hermes_bridge::hermes_skill_tap_list,
            hermes_bridge::hermes_skill_tap_add,
            hermes_bridge::hermes_skill_tap_remove,
            hermes_bridge::hermes_inspect_external_dirs,
            hermes_bridge::hermes_list_skill_bundles,
            hermes_bridge::hermes_save_skill_bundle,
            hermes_bridge::hermes_delete_skill_bundle,
            hermes_bridge::hermes_bridge_skills,
            hermes_bridge::hermes_pending_skill_writes,
            hermes_bridge::hermes_resolve_pending_skill_write,
            hermes_bridge::hermes_bridge_toolsets,
            hermes_bridge::hermes_bridge_messaging_platforms,
            hermes_bridge::hermes_bridge_filesystem_snapshot,
            hermes_bridge::download_hermes_bridge_file,
            hermes_bridge::save_hermes_bridge_file,
            hermes_bridge::copy_hermes_bridge_file_to_clipboard,
            hermes_bridge::hermes_bridge_file_preview,
            hermes_bridge::hermes_bridge_image_for_model,
            hermes_bridge::hermes_bridge_file_text,
            hermes_bridge::import_hermes_bridge_file,
            hermes_bridge::import_hermes_bridge_file_bytes,
            hermes_bridge::hermes_bridge_sessions,
            hermes_bridge::ensure_hermes_bridge_session,
            hermes_bridge::hermes_bridge_session_messages,
            hermes_bridge::delete_hermes_bridge_session,
            hermes_bridge::hermes_bridge_cron_jobs,
            hermes_bridge::hermes_bridge_reset_cron_store,
            hermes_bridge::create_hermes_bridge_cron_job,
            hermes_bridge::update_hermes_bridge_cron_job,
            hermes_bridge::hermes_bridge_cron_job_action,
            hermes_bridge::delete_hermes_bridge_cron_job,
            hermes_bridge::start_hermes_bridge,
            hermes_bridge::stop_hermes_bridge,
            hermes_working_dir::validate_agent_working_dir,
            hermes_working_dir::reveal_agent_working_dir,
            hermes_working_dir::list_agent_folder_entries,
            hermes_bridge::toggle_hermes_bridge_skill,
            hermes_bridge::get_hermes_bridge_skill,
            hermes_bridge::update_hermes_bridge_skill,
            hermes_bridge::toggle_hermes_bridge_toolset,
            hermes_bridge::update_hermes_bridge_messaging_platform,
            hermes_bridge::quarantine::hermes_quarantine_notice,
            hermes_bridge::quarantine::dismiss_hermes_quarantine_notice,
            hermes_jail_notice::hermes_jail_survivor_notice,
            hermes_jail_notice::dismiss_hermes_jail_survivor_notice,
            hermes_bridge::quarantine::restore_hermes_quarantine,
            hermes_bridge::session_owner::hermes_record_session_home,
            hermes_bridge::open_hermes_tui_debug,
            commands::get_microphone_permission_state,
            commands::check_recording_source_readiness,
            commands::open_privacy_settings,
            commands::june_open_verify_page,
            commands::june_open_community_page,
            open_url::open_external_url,
            map_render::render_map_card,
            calendar::calendar_access_state,
            calendar::calendar_request_access,
            calendar::calendar_events_between,
            calendar::calendar_match_recording,
            calendar::calendar_event,
            calendar::calendar_link_note,
            calendar::calendar_attach_note,
            assignments::assignment_delete,
            assignments::assignment_inbox,
            assignments::assignment_list,
            assignments::assignment_review,
            assignments::assignment_run_now,
            assignments::assignment_runs,
            assignments::assignment_save,
            assignments::assignment_set_paused,
            moments::daily::daily_brief_get_settings,
            moments::daily::daily_brief_prepare,
            moments::daily::daily_brief_set_settings,
            moments::daily::daily_brief_today,
            moments::daily::follow_add,
            moments::daily::follow_list,
            moments::daily::follow_remove,
            moments::moments_get_settings,
            moments::moments_set_settings,
            i18n::i18n_set_locale,
            actions::action_execute,
            assistants::assistant_list,
            assistants::assistant_save,
            assistants::assistant_delete,
            assistants::assistant_duplicate,
            assistants::assistant_reference_list,
            assistants::assistant_reference_import,
            assistants::assistant_reference_from_artifact,
            assistants::assistant_reference_add_note,
            assistants::assistant_reference_refresh_note,
            assistants::assistant_reference_delete,
            assistants::assistant_reference_read,
            assistants::runtime::assistant_chat_start,
            assistants::runtime::assistant_chat_send,
            assistants::runtime::assistant_chat_history,
            assistants::runtime::assistant_chat_definition,
            assistants::runtime::assistant_chat_list,
            assistants::runtime::assistant_chat_archive_list,
            assistants::runtime::assistant_chat_retry,
            assistants::runtime::assistant_chat_apply_revision,
            assistants::draft::assistant_draft,
            assistants::media::assistant_media_list,
            assistants::media::assistant_media_get,
            assistants::media::assistant_media_execute,
            image_refine::image_refine_estimate,
            image_refine::image_refine_pass,
            actions::action_states,
            spotlight::spotlight_get_settings,
            spotlight::spotlight_set_settings,
            places::places_get_settings,
            places::places_set_google_key,
            places::places_clear_google_key,
            places::places_photo_data_url,
            commands::start_recording,
            commands::pause_recording,
            commands::resume_recording,
            commands::get_recording_status,
            set_recording_presence_bounds,
            commands::finish_recording,
            commands::retry_processing,
            note_processing::cancel_processing,
            commands::recover_recording,
            commands::import_audio_note,
            commands::stage_imported_file,
            commands::discard_staged_import,
            egress::declared_egress,
            longform::note_summary,
            longform::note_summary_plan,
            longform::summarize_note_longform,
            longform::forget_note_summary,
            note_ai::note_rewrite,
            note_ai::cancel_note_rewrite,
            studio_ai::studio_rewrite,
            studio_ai::cancel_studio_rewrite,
            score::score_propose,
            council::council_plan,
            council::council_convene,
            council::council_cycle,
            council::council_cycles,
            council::council_cycle_for_session,
            council::council_drafts,
            council::council_answer_questions,
            council::council_update_mandate,
            council::council_bind_session,
            council::council_request_verdict,
            council::council_retake,
            council::council_verdicts,
            council::council_cycle_awaiting_verdict,
            council::council_forget,
            council::seat_models::council_get_seat_models,
            council::seat_models::council_set_seat_model,
            timeline::export_timeline_bundle,
            bible::list_bible_entries,
            bible::save_bible_entry,
            bible::delete_bible_entry,
            bible::add_bible_ref,
            bible::remove_bible_ref,
            bible::reorder_bible_refs,
            shotlist::list_films,
            shotlist::shot_list,
            shotlist::shot_list_plan,
            shotlist::build_shot_list,
            shotlist::forget_shot_list,
            ingest::preview_ingest_link,
            ingest::start_link_ingest,
            ingest::list_active_ingests,
            ingest::discard_ingest,
            ingest::extractor::ingest_extractor_status,
            ingest::extractor::ingest_set_extractor_enabled,
            dictation::dictation_settings,
            dictation::list_dictation_history,
            dictation::delete_dictation_history_item,
            dictation::set_dictation_shortcut,
            dictation::set_dictation_microphone,
            dictation::set_dictation_style,
            dictation::set_dictation_language,
            dictation::dictation_helper_command,
            dictation::dictation_hud_set_stop_bounds,
            dictation::dictation_hud_set_dismiss_bounds,
            dictation::dictation_hud_set_record_bounds,
            dictation::dictation_hud_preferred_error_placement,
            dictation::dictation_hud_set_size,
            dictation::dictation_hud_set_alpha,
            dictation::dictation_hud_show,
            dictation::dictation_hud_exit,
            dictation::dictation_hud_set_chrome,
            dictation::dictation_hud_shake,
            dictation::dictation_hotkey_status,
            dictation::latest_dictation_event,
            agent_hud::agent_hud_show,
            agent_hud::agent_hud_hide,
            agent_hud::agent_hud_set_layout,
            agent_hud::agent_hud_start_drag,
            agent_hud::agent_hud_end_drag,
            agent_hud::agent_hud_open_agent,
            agent_browser::agent_browser_status,
            agent_browser::agent_browser_settings,
            agent_browser::agent_browser_save_settings,
            agent_browser::agent_browser_answer_consent,
            agent_browser::agent_browser_stop,
            chat_bar::chat_bar_settings,
            chat_bar::chat_bar_save_settings,
            chat_bar::chat_bar_show,
            chat_bar::chat_bar_hide,
            chat_bar::chat_bar_set_height,
            chat_bar::chat_bar_open_in_app,
            screen_awareness::screen_awareness_settings,
            screen_awareness::screen_awareness_save_settings,
            screen_awareness::screen_awareness_capture,
            screen_awareness::screen_awareness_screen_permission,
            meeting_hud::meeting_hud_latest_status,
            meeting_hud::meeting_hud_reopen,
            providers::provider_model_settings,
            providers::default_chat_model,
            providers::list_venice_models,
            providers::set_venice_model,
            providers::set_venice_api_key,
            providers::clear_venice_api_key,
            providers::generate_image,
            updates::get_release_channel,
            updates::set_release_channel,
            updates::fetch_update,
            updates::install_update,
            updates::relaunch_for_update,
            memory::memory_get_settings,
            memory::memory_set_settings,
            studio_project::studio_project_list,
            studio_project::studio_project_get,
            studio_project::studio_project_save,
            studio_project::studio_project_delete,
            studio_project::studio_artifact_list,
            studio_project::studio_artifact_save,
            studio_project::studio_artifact_measure,
            studio_library::studio_library_list,
            studio_library::studio_library_mark,
            studio_library::studio_collection_save,
            studio_library::studio_collection_delete,
            studio_workflows::studio_workflow_list,
            studio_workflows::studio_workflow_save,
            studio_workflows::studio_workflow_delete,
            studio_workflows::studio_workflow_set_cover,
            studio_workflows::studio_workflow_export,
            carpe_diem::media::carpe_diem_media_save_poster,
            carpe_diem::posters::carpe_diem_media_make_poster,
            carpe_diem::media::carpe_diem_media_track_shape,
            studio_project::studio_artifact_organize,
            memory::memory_list,
            memory::memory_add,
            memory::memory_update,
            memory::memory_delete,
            memory::memory_clear,
            memory::extract::memory_extract,
            memory::sources::memory_sources_for_task,
            memory::sources::memory_sources_for_session,
            personalization::personalization_get_settings,
            personalization::personalization_set_settings,
            reply_ratings::reply_rating_set,
            reply_ratings::reply_ratings_list,
            saved_items::saved_items_list,
            saved_items::saved_item_save,
            saved_items::saved_item_remove,
            health::health_status,
            health::health_choose,
            health::health_refresh,
            health::health_set_sync,
            health::health_forget,
            health::health_days,
            finance::finance_status,
            finance::finance_set_sync,
            finance::finance_preview,
            finance::finance_import,
            finance::finance_transactions,
            finance::finance_set_category,
            finance::finance_overview,
            finance::finance_rules,
            finance::finance_rule_add,
            finance::finance_rule_remove,
            finance::finance_suggest,
            finance::finance_resolve_suggestions,
            finance::finance_forget,
            finance::finance_export,
            finance::finance_import_rules,
            research::research_start,
            connectors::connector_catalog,
            connectors::connector_list,
            connectors::connector_add,
            connectors::connector_remove,
            connectors::connector_set_enabled,
            connectors::connector_set_tool_policy,
            connectors::connector_sign_in,
            connectors::connector_sign_out,
            connectors::connector_set_token,
            connectors::connector_refresh_tools,
            connectors::calls::connector_call_get,
            connectors::calls::connector_call_decide,
            connectors::relay::connector_relay_settings,
            connectors::relay::connector_relay_set_enabled,
            connectors::apps::connector_app_get,
            connectors::apps::connector_app_call_tool,
            connectors::triggers::connector_triggers,
            connectors::triggers::connector_trigger_save,
            connectors::triggers::connector_trigger_delete,
            skill_packs::skill_pack_list,
            skill_packs::skill_pack_import,
            skill_packs::skill_pack_set_enabled,
            skill_packs::skill_pack_delete,
            research::research_plan,
            research::research_approve,
            research::research_stop,
            research::research_resume,
            research::research_get,
            research::research_list,
            research::research_delete,
            research::export::note_export_document,
            study::study_mode,
            study::study_prompt,
            study::study_cards_add,
            study::study_cards_due,
            study::study_card_review,
            study::study_cards_stats,
            study::study_card_delete,
            deliverables::commands::deliverable_path,
            deliverables::commands::deliverable_open,
            deliverables::commands::deliverable_list,
            code_review::code_review_start,
            code_review::code_review_status,
            code_review::code_review_changes,
            code_review::code_review_keep_repository,
            code_review::code_review_keep,
            code_review::code_review_revert,
            code_review::code_review_hunk,
            code::surface::terminal::code_terminal_open,
            code::surface::terminal::code_terminal_write,
            code::surface::terminal::code_terminal_resize,
            code::surface::terminal::code_terminal_close,
            code::surface::modes::code_run_mode,
            code::surface::modes::code_run_set_mode,
            code::surface::modes::code_auto_person_said,
            code::surface::modes::code_plan_read,
            code::surface::modes::code_plan_approve,
            code::meeting::commands::code_meeting_propose,
            code::meeting::commands::code_meeting_for_note,
            code::meeting::commands::code_meeting_accept,
            code::meeting::commands::code_meeting_bind,
            code::meeting::commands::code_meeting_branched,
            code::surface::files::code_file_save,
            code::surface::files::code_editors,
            code::surface::files::code_open_in_editor,
            code::git_panel::code_git_status,
            code::git_panel::code_git_stage,
            code::git_panel::code_git_propose_message,
            code::git_panel::code_git_commit,
            code::git_panel::code_git_branch,
            code::git_panel::code_git_stash,
            code::git_panel::code_github_act,
            code_review::code_review_stop,
            code::commands::code_timeline_list,
            code::commands::code_timeline_restore,
            code::commands::code_timeline_restore_kept,
            code::commands::code_timeline_set_aside_journal,
            code::commands::code_timeline_confirm_git,
            code::commands::code_timeline_discard_git,
            code::commands::code_timeline_set_aside_discard,
            code::commands::code_timeline_store_size,
            code::guard::commands::code_run_guard,
            code::guard::commands::code_run_set_budget,
            code::egress_proxy::commands::code_run_network,
            code::provenance::code_run_provenance,
            code::bundle::commands::code_bundle_share,
            code::studio::commands::code_studio_requests,
            code::studio::commands::code_studio_answer,
            code::wiki::commands::code_wiki,
            hermes_bridge::code_runtime::code_runtime_connect,
            code::egress_proxy::commands::code_run_allow_host,
            code::guard::commands::code_full_output,
            code::commands::code_timeline_turn_ended,
            code::prompts::code_prompt_block,
            code::checks::trust::code_trust_confirm,
            code::rules::commands::code_rules_keep,
            code::learned::commands::code_learned_rules,
            code::rules::commands::code_auto_verdict,
            code::trust::commands::code_project_trust_status,
            code::trust::commands::code_project_trust_decide,
            code::rules::commands::code_secret_marks,
            code::rules::commands::code_secret_marks_forget,
            code::ext::tauri_commands::code_project_commands,
            code::ext::tauri_commands::code_project_command_expand,
            code::ext::tauri_commands::code_references_list,
            code::ext::tauri_commands::code_references_sync,
            browser_extension::browser_extension_status,
            browser_extension::browser_extension_connect,
            browser_extension::browser_extension_cancel_pairing,
            browser_extension::browser_extension_forget,
            browser_extension::browser_extension_disconnect,
            conversation_export::export_conversation,
            conversation_export::data::export_chat_data,
            temporary_chat::temporary_chat_create,
            temporary_chat::temporary_chat_register,
            temporary_chat::temporary_chat_discard,
            temporary_chat::temporary_chat_sweep,
            temporary_chat::temporary_chat_sessions,
            account::account_share_conversation,
            protected_mode::protected_mode_status,
            protected_mode::protected_mode_enable,
            protected_mode::protected_mode_disable,
            protected_mode::protected_mode_verify,
            protected_mode::protected_mode_set_restrictions,
            protected_mode::protected_mode_check_model,
            voice::voice_availability,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_reply,
            voice::voice_turn_failed,
            voice::voice_set_muted,
            voice::voice_interrupt,
            voice::voice_screen_frame,
            account::account_status,
            account::conversations::account_conversations_list,
            account::conversations::account_conversation_get,
            account::conversations::account_conversation_prepare,
            account::conversations::account_conversation_bind,
            account::pairing::account_pairing_start,
            account::pairing::account_pairing_approve,
            account::pairing::account_pairing_exchange,
            account::pairing::account_pairing_cancel,
            account::pairing::account_pairing_resume,
            account::account_configure,
            account::account_login_start,
            account::account_login_exchange,
            account::login::account_login_open,
            account::login::account_login_passkey,
            account::login::account_login_cancel,
            account::login::account_login_pending,
            account::account_devices,
            account::security_events::account_security_events,
            account::account_revoke_device,
            account::account_logout,
            account::account_delete,
            account::account_vault_create,
            account::account_vault_unlock,
            account::account_vault_recovery_kit,
            account::account_vault_confirm_recovery,
            account::account_sync_set_enabled,
            account::account_sync_now,
            account::account_sync_retry_issues,
            account::account_sync_conflicts,
            account::account_sync_restore_conflict,
            account::account_sync_resolve_conflict,
            account::account_sync_conflict_preview,
            account::account_recently_deleted,
            code::mirror::code_run_mirrors_list,
            code::approvals::code_approval_requests_list,
            code::approvals::code_approval_decide,
            code::approvals::code_approval_key_enroll,
            code::approvals::code_approval_keys_list,
            code::approvals::code_approval_key_revoke,
            code::approvals::desk::code_approval_key_accept,
            code::team::commands::code_team_roles,
            code::team::commands::code_team_roster,
            code::team::commands::code_team_set_pin,
            code::team::commands::code_team_cards_create,
            code::team::commands::code_team_cards,
            code::team::commands::code_team_card_answer,
            code::team::commands::code_team_loop_start,
            code::team::commands::code_team_loop_listen,
            code::team::commands::code_team_loop_report,
            code::team::commands::code_team_loop_decide,
            code::team::commands::code_team_loop_status,
            code::team::commands::code_team_loop_quote,
            code::team::commands::code_team_loop_lane,
            code::team::commands::code_team_turn,
            code::team::commands::code_team_turn_ready,
            code::phone::code_phone_send,
            code::phone::code_phone_turns_list,
            code::phone::desk::code_phone_turn_claim,
            code::phone::desk::code_phone_turn_report,
            account::account_restore_deleted,
            account::account_storage_status,
            account::account_storage_set_sending,
            account::account_hermes_sessions_removed,
            account::account_hermes_session_forgotten,
            account::account_revoke_share,
            errands::errand_cancel,
            errands::errand_list,
            errands::errand_request,
            errands::errand_set_enabled,
            errands::errand_settings,
            account::account_share_note,
            account::account_shares,
            account::publications::account_publications,
            account::publications::account_note_publication,
            account::publications::account_publish_note,
            account::publications::account_unpublish_page,
            account::publications::account_save_site,
            account::publications::account_delete_site,
            account::publications::account_save_public_profile,
            account::publications::account_delete_public_profile,
            account::publications::account_set_public_avatar,
            account::publications::account_publish_assistant,
            account::publications::account_unpublish_assistant,
            account::spaces::commands::spaces_status,
            account::spaces::commands::spaces_set_enabled,
            account::spaces::commands::spaces_create,
            account::spaces::commands::spaces_get,
            account::spaces::commands::spaces_sync,
            account::spaces::commands::spaces_mark_read,
            account::spaces::commands::spaces_invite,
            account::spaces::commands::spaces_invitations,
            account::spaces::commands::spaces_admit,
            account::spaces::commands::spaces_revoke_invitation,
            account::spaces::commands::spaces_open_invitation,
            account::spaces::commands::spaces_accept_invitation,
            account::spaces::commands::spaces_remove_member,
            account::spaces::commands::spaces_leave,
            account::spaces::commands::spaces_delete,
            account::spaces::commands::spaces_forget,
            account::spaces::commands::spaces_set_verified,
            account::spaces::commands::spaces_save_project,
            account::spaces::commands::spaces_save_note,
            account::spaces::commands::spaces_delete_object,
            account::spaces::commands::spaces_messages,
            account::spaces::commands::spaces_new_conversation,
            account::spaces::commands::spaces_send_message,
            account::spaces::commands::spaces_retry_turn,
            account::publications::catalog_assistant_listing,
            account::publications::catalog_assistant_import,
            account::account_vault_share_carpe_diem,
            account::account_vault_restore_carpe_diem,
            carpe_diem::settings::carpe_diem_get_settings,
            carpe_diem::settings::carpe_diem_set_base_url,
            carpe_diem::settings::carpe_diem_set_api_key,
            carpe_diem::settings::carpe_diem_clear_api_key,
            carpe_diem::settings::carpe_diem_test_connection,
            carpe_diem::settings::carpe_diem_get_credits,
            carpe_diem::settings::carpe_diem_get_billing,
            carpe_diem::settings::carpe_diem_set_rail,
            carpe_diem::settings::carpe_diem_open_dashboard,
            carpe_diem::settings::carpe_diem_open_top_up,
            carpe_diem::issued::carpe_diem_issuance_status,
            carpe_diem::issued::carpe_diem_issue_key,
            carpe_diem::issued::carpe_diem_issue_poll,
            carpe_diem::issued::carpe_diem_issue_cancel,
            carpe_diem::issued::carpe_diem_revoke_issued_key,
            carpe_diem::issued::carpe_diem_issued_key_health,
            carpe_diem::low_balance::carpe_diem_low_balance,
            carpe_diem::low_balance::carpe_diem_set_low_balance,
            carpe_diem::billing::carpe_diem_credit_tiers,
            carpe_diem::billing::carpe_diem_open_checkout,
            carpe_diem::billing::carpe_diem_purchases,
            carpe_diem::billing::carpe_diem_device_key_usage,
            storefront::store_context,
            chat_titles::rename_agent_task,
            carpe_diem::cache_stats::carpe_diem_cache_stats,
            carpe_diem::sidecar::carpe_diem_sidecar_status,
            carpe_diem::sidecar::carpe_diem_restart_sidecar,
            carpe_diem::media::carpe_diem_media_request,
            carpe_diem::voices::cloned_voice_list,
            carpe_diem::voices::cloned_voice_create,
            carpe_diem::voices::cloned_voice_handle,
            carpe_diem::voices::cloned_voice_delete,
            carpe_diem::media::carpe_diem_media_catalog,
            carpe_diem::media::carpe_diem_text_pricing,
            carpe_diem::media::carpe_diem_web_pricing,
            carpe_diem::media::carpe_diem_media_save_artifact,
            carpe_diem::media::carpe_diem_media_import_staged,
            carpe_diem::media::carpe_diem_media_fetch_artifact,
            carpe_diem::media::carpe_diem_media_export_artifact,
            carpe_diem::media::carpe_diem_media_delete_artifact,
            carpe_diem::media::carpe_diem_media_read_artifact,
            carpe_diem::media::carpe_diem_media_list_artifacts,
            carpe_diem::jobs::media_job_start,
            carpe_diem::jobs::media_job_queue,
            carpe_diem::jobs::media_job_list,
            carpe_diem::jobs::media_job_stop,
            carpe_diem::jobs::media_job_dismiss,
            carpe_diem::workflow_cache::workflow_cache_get,
            carpe_diem::workflow_cache::workflow_cache_put,
            carpe_diem::workflow_cache::workflow_cache_forget,
            carpe_diem::workflow_cache::workflow_cache_known,
            carpe_diem::workflow_history::workflow_run_history,
            carpe_diem::workflow_history::workflow_run_prune,
            carpe_diem::workflow_versions::workflow_version_save,
            carpe_diem::workflow_versions::workflow_version_list,
            carpe_diem::workflow_versions::workflow_version_get,
            carpe_diem::workflow_versions::workflow_version_rename,
            carpe_diem::workflow_versions::workflow_version_delete,
            carpe_diem::workflow_runs::workflow_run_create,
            carpe_diem::workflow_runs::workflow_run_list,
            carpe_diem::workflow_runs::workflow_run_get,
            carpe_diem::workflow_runs::workflow_run_set_definition,
            carpe_diem::workflow_runs::workflow_run_set_node,
            carpe_diem::workflow_runs::workflow_run_finish,
            carpe_diem::workflow_runs::workflow_run_dismiss,
        ]);

    // Mobile invoke surface: the shared core (notes, folders, recording, agent tasks, providers,
    // Carpe Diem) without the desktop-only commands. `generate_handler!` cannot gate entries:
    // keep the desktop and mobile lists in sync when adding a shared command.
    #[cfg(mobile)]
    let builder = builder.invoke_handler(tauri::generate_handler![
        commands::bootstrap_app,
        commands::create_note,
        commands::list_notes,
        commands::search_everything,
        ask::ask_notes,
        share_inbox::import_shared_item,
        share_inbox::pending_shared_items,
        intent_inbox::take_intent,
        intent_inbox::take_pending_intents,
        open_url::open_shortcuts_app,
        ask::ask_cancel,
        ask::semantic::ask_index_status,
        ask::semantic::set_ask_settings,
        reflex::reflex_settings,
        reflex::set_reflex_settings,
        reflex::journal::reflex_journal,
        reflex::journal::reflex_undo,
        diagnostics::diagnostics_report_text,
        egress_ledger::egress_ledger,
        archive::import_archive,
        commands::list_notes_failed_in_transit,
        carpe_diem::settings::carpe_diem_probe_upstream,
        diagnostics::platform_capabilities,
        diagnostics::storage_report,
        diagnostics::purge_transcribed_recordings,
        recording_retention::recordings_retention,
        recording_retention::set_recordings_retention,
        commands::get_note,
        commands::update_note,
        commands::delete_note,
        commands::delete_notes,
        commands::create_folder,
        commands::list_folders,
        commands::delete_folder,
        commands::rename_folder,
        commands::assign_note_to_folder,
        commands::remove_note_from_folder,
        commands::list_session_folders,
        commands::assign_session_to_folder,
        commands::remove_session_from_folder,
        documents::document_extract,
        projects::project_get,
        projects::project_save,
        projects::project_file_add,
        projects::project_file_delete,
        projects::project_context,
        commands::list_dictionary_entries,
        commands::create_dictionary_entry,
        commands::update_dictionary_entry,
        commands::delete_dictionary_entry,
        commands::list_agent_tasks,
        commands::create_agent_task,
        commands::get_agent_task,
        commands::send_agent_message,
        commands::save_agent_assistant_message,
        commands::set_agent_task_model,
        commands::suggest_agent_session_title,
        commands::submit_issue_report,
        carpe_diem::issue_reports::issue_reports_get_settings,
        carpe_diem::issue_reports::issue_reports_set_github_token,
        carpe_diem::issue_reports::issue_reports_import_cli_token,
        carpe_diem::issue_reports::issue_reports_clear_github_token,
        carpe_diem::issue_reports::issue_reports_test_token,
        commands::cancel_agent_task,
        commands::retry_agent_task,
        commands::fork_agent_task,
        commands::list_agent_tool_events,
        commands::delete_agent_task,
        commands::get_microphone_permission_state,
        commands::check_recording_source_readiness,
        commands::open_privacy_settings,
        commands::june_open_verify_page,
        commands::june_open_community_page,
        open_url::open_external_url,
        map_render::render_map_card,
        calendar::calendar_access_state,
        calendar::calendar_request_access,
        calendar::calendar_events_between,
        calendar::calendar_match_recording,
        calendar::calendar_event,
        calendar::calendar_link_note,
        calendar::calendar_attach_note,
        assignments::assignment_delete,
        assignments::assignment_inbox,
        assignments::assignment_list,
        assignments::assignment_review,
        assignments::assignment_run_now,
        assignments::assignment_runs,
        assignments::assignment_save,
        assignments::assignment_set_paused,
        moments::daily::daily_brief_get_settings,
        moments::daily::daily_brief_prepare,
        moments::daily::daily_brief_set_settings,
        moments::daily::daily_brief_today,
        moments::daily::follow_add,
        moments::daily::follow_list,
        moments::daily::follow_remove,
        moments::moments_get_settings,
        moments::moments_set_settings,
        i18n::i18n_set_locale,
        actions::action_execute,
        assistants::assistant_list,
        assistants::assistant_save,
        assistants::assistant_delete,
        assistants::assistant_duplicate,
        assistants::assistant_reference_list,
        assistants::assistant_reference_import,
        assistants::assistant_reference_from_artifact,
        assistants::assistant_reference_add_note,
        assistants::assistant_reference_refresh_note,
        assistants::assistant_reference_delete,
        assistants::assistant_reference_read,
        assistants::runtime::assistant_chat_start,
        assistants::runtime::assistant_chat_send,
        assistants::runtime::assistant_chat_history,
        assistants::runtime::assistant_chat_definition,
        assistants::runtime::assistant_chat_list,
        assistants::runtime::assistant_chat_archive_list,
        assistants::runtime::assistant_chat_retry,
        assistants::runtime::assistant_chat_apply_revision,
        assistants::draft::assistant_draft,
        assistants::media::assistant_media_list,
        assistants::media::assistant_media_get,
        assistants::media::assistant_media_execute,
        image_refine::image_refine_estimate,
        image_refine::image_refine_pass,
        actions::action_states,
        spotlight::spotlight_get_settings,
        spotlight::spotlight_set_settings,
        places::places_get_settings,
        places::places_set_google_key,
        places::places_clear_google_key,
        places::places_photo_data_url,
        commands::start_recording,
        commands::pause_recording,
        commands::resume_recording,
        commands::get_recording_status,
        commands::finish_recording,
        commands::retry_processing,
        note_processing::cancel_processing,
        commands::recover_recording,
        commands::import_audio_note,
        commands::stage_imported_file,
        commands::discard_staged_import,
        egress::declared_egress,
        longform::note_summary,
        longform::note_summary_plan,
        longform::summarize_note_longform,
        longform::forget_note_summary,
        note_ai::note_rewrite,
        note_ai::cancel_note_rewrite,
        studio_ai::studio_rewrite,
        studio_ai::cancel_studio_rewrite,
        score::score_propose,
        timeline::export_timeline_bundle,
        bible::list_bible_entries,
        bible::save_bible_entry,
        bible::delete_bible_entry,
        bible::add_bible_ref,
        bible::remove_bible_ref,
        bible::reorder_bible_refs,
        shotlist::list_films,
        shotlist::shot_list,
        shotlist::shot_list_plan,
        shotlist::build_shot_list,
        shotlist::forget_shot_list,
        ingest::preview_ingest_link,
        ingest::start_link_ingest,
        ingest::list_active_ingests,
        ingest::discard_ingest,
        dictation_mobile::mobile_dictation_start,
        dictation_mobile::mobile_dictation_status,
        dictation_mobile::mobile_dictation_stop,
        dictation_mobile::mobile_dictation_cancel,
        dictation_mobile::mobile_list_dictation_history,
        dictation_mobile::mobile_delete_dictation_history_item,
        agent_lite::agent_lite_run,
        agent_lite::cancel::agent_lite_cancel,
        agent_lite::python::agent_lite_python_reply,
        agent_lite::controls::agent_lite_regenerate,
        agent_lite::controls::agent_lite_edit_last,
        agent_lite::controls::agent_lite_edit_branch,
        #[cfg(target_os = "ios")]
        photos_ios::save_to_photos,
        #[cfg(target_os = "ios")]
        share_ios::share_text,
        #[cfg(target_os = "ios")]
        share_ios::share_file,
        #[cfg(target_os = "android")]
        android_exports::save_to_photos,
        #[cfg(target_os = "android")]
        android_exports::share_text,
        #[cfg(target_os = "android")]
        android_exports::share_file,
        scan::commands::document_scan,
        scan::commands::document_scan_pdf_exists,
        scan::commands::document_scan_share,
        #[cfg(target_os = "ios")]
        audio::ios_session::set_playback_audio_session,
        providers::provider_model_settings,
        providers::default_chat_model,
        providers::list_venice_models,
        providers::set_venice_model,
        providers::set_venice_api_key,
        providers::clear_venice_api_key,
        providers::generate_image,
        memory::memory_get_settings,
        memory::memory_set_settings,
        studio_project::studio_project_list,
        studio_project::studio_project_get,
        studio_project::studio_project_save,
        studio_project::studio_project_delete,
        studio_project::studio_artifact_list,
        studio_project::studio_artifact_save,
        studio_project::studio_artifact_measure,
        studio_library::studio_library_list,
        studio_library::studio_library_mark,
        studio_library::studio_collection_save,
        studio_library::studio_collection_delete,
        studio_workflows::studio_workflow_list,
        studio_workflows::studio_workflow_save,
        studio_workflows::studio_workflow_delete,
        studio_workflows::studio_workflow_set_cover,
        carpe_diem::media::carpe_diem_media_save_poster,
        carpe_diem::posters::carpe_diem_media_make_poster,
        carpe_diem::media::carpe_diem_media_track_shape,
        studio_project::studio_artifact_organize,
        memory::memory_list,
        memory::memory_add,
        memory::memory_update,
        memory::memory_delete,
        memory::memory_clear,
        memory::extract::memory_extract,
        memory::sources::memory_sources_for_task,
        memory::sources::memory_sources_for_session,
        personalization::personalization_get_settings,
        personalization::personalization_set_settings,
        reply_ratings::reply_rating_set,
        reply_ratings::reply_ratings_list,
        saved_items::saved_items_list,
        saved_items::saved_item_save,
        saved_items::saved_item_remove,
        health::health_status,
        health::health_choose,
        health::health_refresh,
        health::health_set_sync,
        health::health_forget,
        health::health_days,
        finance::finance_status,
        finance::finance_set_sync,
        finance::finance_preview,
        finance::finance_import,
        finance::finance_transactions,
        finance::finance_set_category,
        finance::finance_overview,
        finance::finance_rules,
        finance::finance_rule_add,
        finance::finance_rule_remove,
        finance::finance_suggest,
        finance::finance_resolve_suggestions,
        finance::finance_forget,
        finance::finance_export,
        finance::finance_import_rules,
        research::research_start,
        connectors::connector_catalog,
        connectors::connector_list,
        connectors::connector_add,
        connectors::connector_remove,
        connectors::connector_set_enabled,
        connectors::connector_set_tool_policy,
        connectors::connector_sign_in,
        connectors::connector_sign_out,
        connectors::connector_set_token,
        connectors::connector_refresh_tools,
        connectors::calls::connector_call_get,
        connectors::calls::connector_call_decide,
        connectors::relay::connector_relay_settings,
        connectors::relay::connector_relay_set_enabled,
        connectors::apps::connector_app_get,
        connectors::apps::connector_app_call_tool,
        connectors::triggers::connector_triggers,
        connectors::triggers::connector_trigger_save,
        connectors::triggers::connector_trigger_delete,
        skill_packs::skill_pack_list,
        skill_packs::skill_pack_import,
        skill_packs::skill_pack_set_enabled,
        skill_packs::skill_pack_delete,
        research::research_plan,
        research::research_approve,
        research::research_stop,
        research::research_resume,
        research::research_get,
        research::research_list,
        research::research_delete,
        research::export::note_export_document,
        study::study_mode,
        study::study_prompt,
        study::study_cards_add,
        study::study_cards_due,
        study::study_card_review,
        study::study_cards_stats,
        study::study_card_delete,
        deliverables::commands::deliverable_path,
        deliverables::commands::deliverable_open,
        deliverables::commands::deliverable_list,
        conversation_export::export_conversation,
        conversation_export::data::export_chat_data,
        temporary_chat::temporary_chat_create,
        temporary_chat::temporary_chat_register,
        temporary_chat::temporary_chat_discard,
        temporary_chat::temporary_chat_sweep,
        temporary_chat::temporary_chat_sessions,
        account::account_share_conversation,
        protected_mode::protected_mode_status,
        protected_mode::protected_mode_enable,
        protected_mode::protected_mode_disable,
        protected_mode::protected_mode_verify,
        protected_mode::protected_mode_set_restrictions,
        protected_mode::protected_mode_check_model,
        voice::voice_availability,
        voice::voice_start,
        voice::voice_stop,
        voice::voice_reply,
        voice::voice_turn_failed,
        voice::voice_set_muted,
        voice::voice_interrupt,
        voice::voice_screen_frame,
        account::account_status,
        account::conversations::account_conversations_list,
        account::conversations::account_conversation_get,
        account::conversations::account_conversation_prepare,
        account::conversations::account_conversation_bind,
        account::pairing::account_pairing_start,
        account::pairing::account_pairing_approve,
        account::pairing::account_pairing_exchange,
        account::pairing::account_pairing_cancel,
        account::pairing::account_pairing_resume,
        account::account_configure,
        account::account_login_start,
        account::account_login_exchange,
        account::login::account_login_open,
        account::login::account_login_passkey,
        account::login::account_login_cancel,
        account::login::account_login_pending,
        account::account_devices,
        account::security_events::account_security_events,
        account::account_revoke_device,
        account::account_logout,
        account::account_delete,
        account::account_vault_create,
        account::account_vault_unlock,
        account::account_vault_recovery_kit,
        account::account_vault_confirm_recovery,
        account::account_sync_set_enabled,
        account::account_sync_now,
        account::account_sync_retry_issues,
        account::account_sync_conflicts,
        account::account_sync_restore_conflict,
        account::account_sync_resolve_conflict,
        account::account_sync_conflict_preview,
        account::account_recently_deleted,
        code::mirror::code_run_mirrors_list,
        code::approvals::code_approval_requests_list,
        code::approvals::code_approval_decide,
        code::approvals::code_approval_key_enroll,
        code::approvals::code_approval_keys_list,
        code::approvals::code_approval_key_revoke,
        code::phone::code_phone_send,
        code::phone::code_phone_turns_list,
        account::account_restore_deleted,
        account::account_storage_status,
        account::account_storage_set_sending,
        account::account_hermes_sessions_removed,
        account::account_hermes_session_forgotten,
        account::account_revoke_share,
        errands::errand_cancel,
        errands::errand_list,
        errands::errand_request,
        errands::errand_set_enabled,
        errands::errand_settings,
        account::account_share_note,
        account::account_shares,
        account::publications::account_publications,
        account::publications::account_note_publication,
        account::publications::account_publish_note,
        account::publications::account_unpublish_page,
        account::publications::account_save_site,
        account::publications::account_delete_site,
        account::publications::account_save_public_profile,
        account::publications::account_delete_public_profile,
        account::publications::account_set_public_avatar,
        account::publications::account_publish_assistant,
        account::publications::account_unpublish_assistant,
        account::spaces::commands::spaces_status,
        account::spaces::commands::spaces_set_enabled,
        account::spaces::commands::spaces_create,
        account::spaces::commands::spaces_get,
        account::spaces::commands::spaces_sync,
        account::spaces::commands::spaces_mark_read,
        account::spaces::commands::spaces_invite,
        account::spaces::commands::spaces_invitations,
        account::spaces::commands::spaces_admit,
        account::spaces::commands::spaces_revoke_invitation,
        account::spaces::commands::spaces_open_invitation,
        account::spaces::commands::spaces_accept_invitation,
        account::spaces::commands::spaces_remove_member,
        account::spaces::commands::spaces_leave,
        account::spaces::commands::spaces_delete,
        account::spaces::commands::spaces_forget,
        account::spaces::commands::spaces_set_verified,
        account::spaces::commands::spaces_save_project,
        account::spaces::commands::spaces_save_note,
        account::spaces::commands::spaces_delete_object,
        account::spaces::commands::spaces_messages,
        account::spaces::commands::spaces_new_conversation,
        account::spaces::commands::spaces_send_message,
        account::spaces::commands::spaces_retry_turn,
        account::publications::catalog_assistant_listing,
        account::publications::catalog_assistant_import,
        account::account_vault_share_carpe_diem,
        account::account_vault_restore_carpe_diem,
        carpe_diem::settings::carpe_diem_get_settings,
        carpe_diem::settings::carpe_diem_set_base_url,
        carpe_diem::settings::carpe_diem_set_api_key,
        carpe_diem::settings::carpe_diem_clear_api_key,
        carpe_diem::settings::carpe_diem_test_connection,
        carpe_diem::settings::carpe_diem_get_credits,
        carpe_diem::settings::carpe_diem_get_billing,
        carpe_diem::settings::carpe_diem_set_rail,
        carpe_diem::settings::carpe_diem_open_dashboard,
        carpe_diem::settings::carpe_diem_open_top_up,
        carpe_diem::issued::carpe_diem_issuance_status,
        carpe_diem::issued::carpe_diem_issue_key,
        carpe_diem::issued::carpe_diem_issue_poll,
        carpe_diem::issued::carpe_diem_issue_cancel,
        carpe_diem::issued::carpe_diem_revoke_issued_key,
        carpe_diem::issued::carpe_diem_issued_key_health,
        carpe_diem::low_balance::carpe_diem_low_balance,
        carpe_diem::low_balance::carpe_diem_set_low_balance,
        carpe_diem::billing::carpe_diem_credit_tiers,
        carpe_diem::billing::carpe_diem_open_checkout,
        carpe_diem::billing::carpe_diem_purchases,
        carpe_diem::billing::carpe_diem_device_key_usage,
        storefront::store_context,
        chat_titles::rename_agent_task,
        carpe_diem::cache_stats::carpe_diem_cache_stats,
        carpe_diem::sidecar::carpe_diem_sidecar_status,
        carpe_diem::sidecar::carpe_diem_restart_sidecar,
        carpe_diem::media::carpe_diem_media_request,
        carpe_diem::voices::cloned_voice_list,
        carpe_diem::voices::cloned_voice_create,
        carpe_diem::voices::cloned_voice_handle,
        carpe_diem::voices::cloned_voice_delete,
        carpe_diem::media::carpe_diem_media_catalog,
        carpe_diem::media::carpe_diem_text_pricing,
        carpe_diem::media::carpe_diem_web_pricing,
        carpe_diem::media::carpe_diem_media_save_artifact,
        carpe_diem::media::carpe_diem_media_import_staged,
        carpe_diem::media::carpe_diem_media_fetch_artifact,
        carpe_diem::media::carpe_diem_media_export_artifact,
        carpe_diem::media::carpe_diem_media_delete_artifact,
        carpe_diem::media::carpe_diem_media_read_artifact,
        carpe_diem::media::carpe_diem_media_list_artifacts,
        carpe_diem::jobs::media_job_start,
        carpe_diem::jobs::media_job_queue,
        carpe_diem::jobs::media_job_list,
        carpe_diem::jobs::media_job_stop,
        carpe_diem::jobs::media_job_dismiss,
        carpe_diem::workflow_cache::workflow_cache_get,
        carpe_diem::workflow_cache::workflow_cache_put,
        carpe_diem::workflow_cache::workflow_cache_forget,
        carpe_diem::workflow_cache::workflow_cache_known,
        carpe_diem::workflow_history::workflow_run_history,
        carpe_diem::workflow_history::workflow_run_prune,
        carpe_diem::workflow_versions::workflow_version_save,
        carpe_diem::workflow_versions::workflow_version_list,
        carpe_diem::workflow_versions::workflow_version_get,
        carpe_diem::workflow_versions::workflow_version_rename,
        carpe_diem::workflow_versions::workflow_version_delete,
        carpe_diem::workflow_runs::workflow_run_create,
        carpe_diem::workflow_runs::workflow_run_list,
        carpe_diem::workflow_runs::workflow_run_get,
        carpe_diem::workflow_runs::workflow_run_set_definition,
        carpe_diem::workflow_runs::workflow_run_set_node,
        carpe_diem::workflow_runs::workflow_run_finish,
        carpe_diem::workflow_runs::workflow_run_dismiss,
    ]);

    builder
        .setup(|app| {
            #[cfg(desktop)]
            {
                setup_app_menu(app)?;
                menu_bar::setup(app)?;
                // Chats that received a secret's content, read before any runtime (C3.5).
                if let Ok(dir) = app_paths::app_data_dir(app.handle()) {
                    code::rules::secret_sessions::use_dir(&dir);
                }
            }
            providers::setup(app);
            // Before anything can post a notification (ADR-0047 addendum).
            i18n::setup(app);
            // Debug-only mobile keychain self-test (needs the app's signing
            // identity, so no test binary can run it): logs a round trip.
            #[cfg(all(mobile, debug_assertions))]
            {
                let probe = keyring::Entry::new("xyz.carpediem.subrosa.keychain-probe", "probe")
                    .and_then(|entry| {
                        entry.set_password("ok")?;
                        let value = entry.get_password()?;
                        let _ = entry.delete_credential();
                        Ok(value)
                    });
                eprintln!("[subrosa] keychain probe: {probe:?}");
            }
            // Debug-only: `SUBROSA_PYTHON_SELFTEST=1` runs the phone's Python checks (ADR-0086).
            #[cfg(debug_assertions)]
            agent_lite::python::selftest::spawn_if_requested(app.handle());
            // Debug-only: `SUBROSA_VOICE_SELFTEST=1` runs the voice loop once (ADR-0093).
            #[cfg(debug_assertions)]
            voice::selftest::spawn_if_requested(app.handle());
            // Pause a recording when a call or Siri interrupts the audio session.
            #[cfg(target_os = "ios")]
            audio::ios_session::install_interruption_observer();
            // Drop WKWebView's keyboard form-assistant bar. See keyboard_ios.
            #[cfg(target_os = "ios")]
            keyboard_ios::hide_form_assistant_bar();
            // Links opened without an app handle ("Top up") reach Safari
            // through the one kept here. See open_url.
            #[cfg(target_os = "ios")]
            open_url::remember_app(app.handle());
            // Apple Watch questions (ADR-0095): activate now so a background launch gets them.
            watch_relay::setup(app.handle());
            // Carpe Diem fork: load settings, then start the june-api sidecar on Carpe Diem
            // (or mark "unconfigured"): a child process on desktop, in-process on mobile.
            carpe_diem::settings::setup(app);
            account::setup(app.handle());
            carpe_diem::sidecar::setup(app);
            diagnostics::mark("sidecar setup");
            memory::setup(app);
            personalization::setup(app);
            protected_mode::setup(app);
            ask::semantic::setup(app);
            reflex::setup(app);
            egress_ledger::spawn_flusher(app.handle());
            moments::setup(app);
            spotlight::setup(app);
            #[cfg(desktop)]
            #[cfg(desktop)]
            {
                council::seat_models::setup(app);
                browser_extension::setup(app);
                updates::setup(app);
                dictation::setup(app);
                agent_hud::setup(app);
                // After dictation: the chat bar's shortcut and screen
                // awareness both speak through its helper (ADR-0094).
                chat_bar::setup(app);
                screen_awareness::setup(app);
                meeting_detection::setup(app);
            }
            repair_agent_task_statuses_on_app_start(app);
            // Register the iOS background-execution hooks before the app finishes launching:
            // BGTaskScheduler rejects (and throws on) a launch handler registered any later.
            ios_background::setup(app.handle());
            // Work killed in transit last session: `Resumed` doesn't fire on a cold launch.
            background::sweep_detached(app.handle());
            // Assignments, the daily brief and errands while the app is open,
            // the menu bar included (ADR-0091).
            assignments::start_clock(app.handle());
            // Connector sign-ins coming back, and connector triggers (ADR-0092).
            connectors::setup(app.handle());
            #[cfg(desktop)]
            {
                hermes_bridge::start_on_app_start(app);
                meeting_hud::setup(app);
            }
            #[cfg(target_os = "macos")]
            setup_main_window_lifecycle(app);
            Ok(())
        })
        .build(context)
        // A shell that cannot build has nothing left to do but stop; there is
        // no window to show the error in yet.
        .unwrap_or_else(|error| {
            eprintln!("failed to build Sub Rosa: {error}");
            std::process::exit(1)
        })
        .run(|app, event| match event {
            // iOS suspends the process and can reclaim the loopback listener;
            // make sure the embedded backend still answers when we come back.
            #[cfg(mobile)]
            tauri::RunEvent::Resumed => {
                ios_background::note_lifecycle_change();
                carpe_diem::sidecar::ensure_alive(app);
                // Everything whose durable row outlived the suspension self-heals here: notes
                // mid-transcription, queued Studio generations, dictations, and chat turns. The
                // retries wait for the sidecar via the request-side heal.
                background::sweep_detached(app);
                // A suspension can outlast an access token. Renewing here means
                // the account screen is right the moment it is looked at.
                let handle = app.clone();
                tauri::async_runtime::spawn(async move { account::keep_alive(&handle).await });
            }
            tauri::RunEvent::Exit => {
                #[cfg(desktop)]
                {
                    dictation::stop_helper(app);
                    hermes_bridge::shutdown(app);
                    hermes_bridge::code_runtime::stop_all();
                    code::provenance::settle_on_exit(); // ADR-0131, third pass
                }
                carpe_diem::sidecar::shutdown(app);
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show_main_window(app),
            _ => {}
        });
}

#[cfg(desktop)]
fn should_register_single_instance_plugin() -> bool {
    single_instance_enabled_for_build(
        cfg!(debug_assertions),
        std::env::var_os("OS_JUNE_ENABLE_DEV_SINGLE_INSTANCE").is_some(),
    )
}

#[cfg(desktop)]
fn single_instance_enabled_for_build(debug_assertions: bool, force_dev: bool) -> bool {
    !debug_assertions || force_dev
}

#[cfg(all(test, desktop))]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(desktop)]
fn setup_app_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{
        AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu, HELP_SUBMENU_ID,
        WINDOW_SUBMENU_ID,
    };

    let handle = app.handle();
    let pkg_info = handle.package_info();
    let config = handle.config();
    let about_metadata = AboutMetadata {
        name: Some(pkg_info.name.clone()),
        version: Some(pkg_info.version.to_string()),
        copyright: config.bundle.copyright.clone(),
        authors: config
            .bundle
            .publisher
            .clone()
            .map(|publisher| vec![publisher]),
        ..Default::default()
    };

    let app_menu = Submenu::with_items(
        handle,
        pkg_info.name.clone(),
        true,
        &[
            &PredefinedMenuItem::about(handle, None, Some(about_metadata))?,
            &MenuItem::with_id(
                handle,
                CHECK_FOR_UPDATES_MENU_ID,
                "Check for Updates",
                true,
                None::<&str>,
            )?,
            &PredefinedMenuItem::separator(handle)?,
            &MenuItem::with_id(
                handle,
                OPEN_SETTINGS_MENU_ID,
                "Settings...",
                true,
                Some("CmdOrCtrl+,"),
            )?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::services(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::hide(handle, None)?,
            &PredefinedMenuItem::hide_others(handle, None)?,
            &PredefinedMenuItem::show_all(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::quit(handle, None)?,
        ],
    )?;

    let file_menu = Submenu::with_items(
        handle,
        "File",
        true,
        &[
            &MenuItem::with_id(
                handle,
                CLOSE_TAB_MENU_ID,
                "Close tab",
                true,
                Some("CmdOrCtrl+W"),
            )?,
            &MenuItem::with_id(
                handle,
                CLOSE_WINDOW_MENU_ID,
                "Close window",
                true,
                Some("CmdOrCtrl+Shift+W"),
            )?,
        ],
    )?;
    let edit_menu = Submenu::with_items(
        handle,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(handle, None)?,
            &PredefinedMenuItem::redo(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::cut(handle, None)?,
            &PredefinedMenuItem::copy(handle, None)?,
            &PredefinedMenuItem::paste(handle, None)?,
            &PredefinedMenuItem::select_all(handle, None)?,
        ],
    )?;
    let view_menu = Submenu::with_items(
        handle,
        "View",
        true,
        &[&PredefinedMenuItem::fullscreen(handle, None)?],
    )?;
    let window_menu = Submenu::with_id_and_items(
        handle,
        WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(handle, None)?,
            &PredefinedMenuItem::maximize(handle, None)?,
        ],
    )?;
    let help_menu = Submenu::with_id_and_items(handle, HELP_SUBMENU_ID, "Help", true, &[])?;

    let menu = Menu::with_items(
        handle,
        &[
            &app_menu,
            &file_menu,
            &edit_menu,
            &view_menu,
            &window_menu,
            &help_menu,
        ],
    )?;
    app.set_menu(menu)?;
    // On Windows and Linux an app menu lands on every window, not in a menu bar at the top of the
    // screen. The overlays (the HUDs, the chat bar) are borderless surfaces a few dozen pixels
    // wide, so each grew a wrapped "Sub Rosa File Edit View Window Help" bar over its own content.
    #[cfg(not(target_os = "macos"))]
    for (label, window) in handle.webview_windows() {
        if label != "main" {
            let _ = window.remove_menu();
        }
    }
    macos_menu_icons::install_settings_symbol_on_app_menu();
    Ok(())
}

fn repair_agent_task_statuses_on_app_start(app: &tauri::App) {
    let app = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        match commands::repositories(&app).await {
            Ok(repos) => {
                if let Err(error) = repos.complete_agent_tasks_with_assistant_messages().await {
                    eprintln!("failed to repair agent task statuses on app startup: {error}");
                }
            }
            Err(error) => eprintln!(
                "failed to open repositories for agent task status repair: {}",
                error.message
            ),
        }
    });
}

#[cfg(desktop)]
fn close_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        let _ = window.hide();
        #[cfg(not(target_os = "macos"))]
        let _ = window.close();
    }
}

#[cfg(desktop)]
fn emit_close_tab_if_main_window_focused(app: &tauri::AppHandle) {
    if should_emit_close_tab_event(main_window_focus_state(app)) {
        let _ = app.emit_to("main", CLOSE_TAB_EVENT, ());
    }
}

#[cfg(desktop)]
pub(crate) fn main_window_focus_state(app: &tauri::AppHandle) -> Option<bool> {
    app.get_webview_window("main")
        .and_then(|window| window.is_focused().ok())
}

#[cfg(desktop)]
fn should_emit_close_tab_event(main_window_focused: Option<bool>) -> bool {
    main_window_focused == Some(true)
}

#[cfg(desktop)]
#[tauri::command]
fn set_recording_presence_bounds(
    state: tauri::State<'_, RecordingPresenceBoundsState>,
    request: SetRecordingPresenceBoundsRequest,
) {
    if let Ok(mut current) = state.0.lock() {
        if let Some(bounds) = request.bounds.filter(|bounds| bounds.is_valid()) {
            *current = Some(RegisteredRecordingPresenceBounds {
                owner_id: request.owner_id,
                bounds,
            });
        } else if current
            .as_ref()
            .is_some_and(|registered| registered.owner_id == request.owner_id)
        {
            *current = None;
        }
    }
}

#[cfg(target_os = "macos")]
fn setup_main_window_lifecycle(app: &mut tauri::App) {
    if let Some(main_window) = app.get_webview_window("main") {
        register_main_window_lifecycle(app.handle(), &main_window);
    }
}

#[cfg(target_os = "macos")]
fn register_main_window_lifecycle(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    install_main_window_first_mouse_bridge(app, window);
    let close_window = window.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = close_window.hide();
        }
    });
}

#[cfg(target_os = "macos")]
fn install_main_window_first_mouse_bridge(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    use objc2::runtime::AnyObject;
    use objc2::sel;

    let _ = MAIN_WINDOW_APP.get_or_init(|| app.clone());
    let Ok(handle) = window.ns_window() else {
        return;
    };
    if handle.is_null() {
        return;
    }
    unsafe {
        let window = handle as *mut AnyObject;
        if let Ok(mut current_window) = MAIN_WINDOW_NS_WINDOW.lock() {
            *current_window = Some(window as usize);
        }

        if MAIN_WINDOW_SEND_EVENT_ORIGINAL.get().is_some() {
            return;
        }

        let class = objc2::ffi::object_getClass(window);
        if class.is_null() {
            return;
        }
        let class = &*class;
        let Some(method) = class.instance_method(sel!(sendEvent:)) else {
            return;
        };
        let replacement: objc2::runtime::Imp =
            std::mem::transmute(main_window_send_event as MainWindowSendEventImp);
        let original = method.set_implementation(replacement);
        let original: MainWindowSendEventImp = std::mem::transmute(original);
        let _ = MAIN_WINDOW_SEND_EVENT_ORIGINAL.set(original);
    }
}

#[cfg(target_os = "macos")]
extern "C-unwind" fn main_window_send_event(
    this: &objc2::runtime::AnyObject,
    _sel: objc2::runtime::Sel,
    event: *mut objc2::runtime::AnyObject,
) {
    use objc2::msg_send;

    const NS_EVENT_TYPE_LEFT_MOUSE_DOWN: i64 = 1;

    unsafe {
        let is_registered_main_window = MAIN_WINDOW_NS_WINDOW
            .lock()
            .ok()
            .and_then(|window| *window)
            .is_some_and(|window| {
                std::ptr::addr_eq(this, window as *const objc2::runtime::AnyObject)
            });
        if is_registered_main_window && !event.is_null() {
            let event_type: i64 = msg_send![event, type];
            if event_type == NS_EVENT_TYPE_LEFT_MOUSE_DOWN
                && main_app_inactive()
                && main_first_mouse_hits_recording_presence(this, event)
            {
                emit_recording_presence_reopen();
            }
        }

        if let Some(original) = MAIN_WINDOW_SEND_EVENT_ORIGINAL.get().copied() {
            original(this, _sel, event);
        }
    }
}

#[cfg(target_os = "macos")]
fn main_app_inactive() -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let Some(app_class) = AnyClass::get(c"NSApplication") else {
        return false;
    };
    unsafe {
        let app: *mut AnyObject = msg_send![app_class, sharedApplication];
        if app.is_null() {
            return false;
        }
        let active: bool = msg_send![app, isActive];
        !active
    }
}

#[cfg(target_os = "macos")]
unsafe fn main_first_mouse_hits_recording_presence(
    window: &objc2::runtime::AnyObject,
    event: *mut objc2::runtime::AnyObject,
) -> bool {
    use objc2::msg_send;
    use objc2_foundation::{NSPoint, NSRect};

    let Some(app) = MAIN_WINDOW_APP.get() else {
        return false;
    };
    let Some(registered) = app
        .try_state::<RecordingPresenceBoundsState>()
        .and_then(|state| state.0.lock().ok().and_then(|bounds| bounds.clone()))
    else {
        return false;
    };

    let content: *mut objc2::runtime::AnyObject = msg_send![window, contentView];
    if content.is_null() {
        return false;
    }
    let frame: NSRect = msg_send![content, frame];
    let point: NSPoint = msg_send![event, locationInWindow];
    let x = point.x;
    let y = frame.size.height - point.y;
    registered.bounds.contains(x, y)
}

#[cfg(target_os = "macos")]
fn emit_recording_presence_reopen() {
    let Some(app) = MAIN_WINDOW_APP.get() else {
        return;
    };
    let note_id = audio::capture::current_status().and_then(|status| status.note_id);
    let _ = app.emit_to(
        "main",
        "meeting-hud-action",
        serde_json::json!({ "action": "reopen", "noteId": note_id }),
    );
}

#[cfg(target_os = "macos")]
fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }

    let Some(config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
    else {
        return;
    };

    if let Ok(window) =
        tauri::WebviewWindowBuilder::from_config(app, config).and_then(|builder| builder.build())
    {
        register_main_window_lifecycle(app, &window);
        let _ = window.show();
        let _ = window.set_focus();
    }
}
