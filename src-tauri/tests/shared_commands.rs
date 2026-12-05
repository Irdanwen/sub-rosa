//! `lib.rs` carries two `generate_handler!` lists — one for desktop, one for
//! mobile — because the macro cannot cfg individual entries. A command added
//! to only one of them compiles perfectly and then fails at runtime on the
//! other platform, which is exactly the kind of mistake nothing else here
//! catches: the desktop build is green, the desktop tests are green, and the
//! phone throws "command not found" the first time a user taps the button.
//!
//! AGENTS.md says every new shared command goes in both lists. This is that
//! rule, enforced.
// Integration tests fail by panicking; the production rules on unwrap and
// expect (Cargo.toml [lints]) stop at this crate boundary.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::collections::BTreeSet;

/// Commands that genuinely belong to one platform. Everything else must appear
/// in both lists.
///
/// Add to this only when a command cannot exist on the other platform — a
/// desktop tray, an iOS share sheet — never to silence a mistake.
fn platform_specific(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        // Desktop-only subsystems.
        "hermes",
        "updates::",
        "menu_bar::",
        "agent_hud::",
        // The agent browser, the chat bar and screen awareness drive a
        // desktop browser, a global shortcut and the frontmost window
        // (ADR-0094); a phone has none of them.
        "agent_browser::",
        "chat_bar::",
        "screen_awareness::",
        "meeting_hud::",
        "win_console::",
        "autostart",
        "dictation::",
        "os_accounts::",
        "theme_icon::",
        // A council issues a mandate for one agent to execute, and there is
        // no agent runtime on iOS to hand it to (ADR-0034).
        "council::",
        // Code mode reviews a working folder the desktop agent edits (ADR-0090).
        "code_review::",
        // The step timeline of a code run: a shadow git store and a runtime
        // only the desktop runs (ADR-0124), `code_timeline_restore_kept`
        // (putting back what a rewind kept aside) and
        // `code_timeline_set_aside_journal` (a stopped rewind's record that
        // cannot be read, set aside), `code_timeline_confirm_git` (the
        // person confirms the repository there) and
        // `code_timeline_discard_git` (the person removes a foreign `.git`)
        // and `code_timeline_set_aside_discard` (a record of that gesture
        // that cannot be read, set aside) included.
        "code::commands::",
        // The code wiki reads a working folder only the desktop's code mode
        // opens, and keeps it on that device (lot C8.3, ADR-0144).
        "code::wiki::",
        // Accepting a phone's approval key is the desk's own gesture, after
        // comparing fingerprints on both screens (lot C6.2, pass 2): a phone
        // accepts nothing, and the trust it writes never travels.
        "code::approvals::desk::",
        // Rules learned from a review of a working folder the desktop agent
        // edits (lot C8.5, ADR-0145): a phone reviews no change.
        "code::learned::",
        // The window takes a phone turn to hand it to a run it holds (lot
        // C6.3): only a desk runs runs.
        "code::phone::desk::",
        // The team (lots C7.1 and C7.2): its roles applied to the desktop
        // runtime's sessions, its cards children of the desktop's council
        // mandates. The phone sees the team's queue through the run's
        // sealed mirror (lot C7.6, ADR-0130), never through a command on
        // its own database.
        "code::team::",
        // The Code mode block of each message, by model family (lot C1.4).
        "code::prompts::",
        // The run's guards: its budget and a call's kept output, for a
        // runtime only the desktop runs (lot C1.6).
        "code::guard::",
        // A run's own egress proxy (lot C4.1): the network of a jail, which
        // only the desktop has.
        "code::egress_proxy::",
        // The person's lasting confirmations of a folder's checks (C1.5).
        "code::checks::",
        // The person's code rules, kept from an approval card (C3.1).
        "code::rules::",
        // What a working folder brings and the person's trust in it (C3.2):
        // Code mode and its runtime are the desktop's.
        "code::trust::",
        // Code mode's surface (palier P2): the person's terminal (C2.4), the
        // run's mode (C2.5), a file saved from the viewer and "Open in your
        // editor" (C2.6). No code run exists on a phone.
        "code::surface::",
        // A browser extension reaches the desktop app through native
        // messaging; no phone browser loads one that way (ADR-0100).
        "browser_extension::",
        // The extractor rail runs a binary the user installed; iOS cannot
        // execute one at all (ADR-0028).
        "ingest::extractor::",
        // Mobile-only subsystems.
        "audio::ios_session::",
        "dictation_mobile::",
        "agent_lite::",
        "photos_ios::",
        "share_ios::",
        "android_exports::",
        // The document camera exists on the phone only (VisionKit, ML Kit).
        "scan::",
        // The share sheet's inbox (ADR-0048): only the phone has a share
        // extension to fill it.
        "share_inbox::",
        // Shortcuts actions (App Intents) write into the same app group.
        "intent_inbox::",
        "keyboard_ios::",
        "ios_background::",
    ];
    const NAMES: &[&str] = &[
        // A trusted folder's commands and references (C3.3): Code mode's,
        // named one by one (a new one there is a new decision).
        "code::ext::tauri_commands::code_project_commands",
        "code::ext::tauri_commands::code_project_command_expand",
        "code::ext::tauri_commands::code_references_list",
        "code::ext::tauri_commands::code_references_sync",
        // A run's provenance journal, verified for the run bar (lot C8.2,
        // ADR-0131): its journal, its key and its repository are the
        // desktop's; the phone follows a run through its mirror only.
        "code::provenance::code_run_provenance",
        // A run shared as a bundle (lot C8.8, ADR-0143): the run, its
        // shadow store, its recording and the save dialog are the desktop's.
        "code::bundle::commands::code_bundle_share",
        // A run's Studio cards (lot C8.9, ADR-0148) answer a desktop code
        // run, which a phone has not.
        "code::studio::commands::code_studio_requests",
        "code::studio::commands::code_studio_answer",
        // The Shortcuts app is an iPhone app; the command only exists in the
        // phone's list.
        "open_url::open_shortcuts_app",
        "set_recording_presence_bounds",
        "open_hud_window",
        "close_hud_window",
        // Both are part of the desktop Hermes agent surface, which mobile
        // replaces with agent-lite.
        "commands::explain_agent_approval",
        "commands::save_agent_hermes_session",
        // The bundle is written where a native folder dialog says; the phone
        // has no such dialog and gets its logs through the share sheet later.
        "diagnostics::export_diagnostics",
        // Same reason: the archive is written where a save dialog says; the
        // phone imports one (pick_file works there) and exports through the
        // share sheet later.
        "archive::export_archive",
        "note_export::export_note_markdown",
        // Writes a file through the desktop save dialog; the phone has no
        // workflow canvas to export from.
        "studio_workflows::studio_workflow_export",
        // Code mode's git panel (lots C5.1 and C5.2): the person's repository
        // in the folder the desktop agent works on, and its pull requests
        // through the GitHub connector. No code run exists on a phone.
        "code::git_panel::code_git_status",
        "code::git_panel::code_git_stage",
        "code::git_panel::code_git_propose_message",
        "code::git_panel::code_git_commit",
        "code::git_panel::code_git_branch",
        "code::git_panel::code_git_stash",
        "code::git_panel::code_github_act",
        // A code task from a meeting note (lot C8.4) starts a desktop code
        // run, which a phone has not.
        "code::meeting::commands::code_meeting_propose",
        "code::meeting::commands::code_meeting_for_note",
        "code::meeting::commands::code_meeting_accept",
        "code::meeting::commands::code_meeting_bind",
        "code::meeting::commands::code_meeting_branched",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix)) || NAMES.contains(&name)
}

/// The raw entries of every `generate_handler!` list in `lib.rs`, in order.
///
/// Parsing rather than pattern-matching, because the lists carry `#[cfg(...)]`
/// attributes whose own brackets would fool a search for the first `]`.
fn handler_entries() -> Vec<Vec<String>> {
    let source = include_str!("../src/lib.rs");
    let mut lists = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find("generate_handler![") {
        let after = &rest[start + "generate_handler![".len()..];
        let end = matching_bracket(after).expect("an unterminated generate_handler!");
        lists.push(parse_entries(&after[..end]));
        rest = &after[end..];
    }
    lists
}

/// Offset of the `]` that closes a list opened just before `body`.
fn matching_bracket(body: &str) -> Option<usize> {
    let mut depth = 0_i32;
    for (index, character) in body.char_indices() {
        match character {
            '[' => depth += 1,
            ']' => {
                if depth == 0 {
                    return Some(index);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Command paths in a list body, with attributes and comments removed.
fn parse_entries(body: &str) -> Vec<String> {
    let mut entries = Vec::new();
    for line in body.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        for entry in line.split(',') {
            let entry = entry.trim();
            if entry.is_empty() || entry.starts_with('#') {
                continue;
            }
            entries.push(entry.to_string());
        }
    }
    entries
}

fn handler_lists() -> Vec<BTreeSet<String>> {
    handler_entries()
        .into_iter()
        .map(|entries| entries.into_iter().collect())
        .collect()
}

#[test]
fn both_command_lists_exist() {
    let lists = handler_lists();
    assert_eq!(
        lists.len(),
        2,
        "lib.rs should carry exactly two generate_handler! lists (desktop and mobile)"
    );
}

#[test]
fn every_shared_command_is_registered_on_both_platforms() {
    let lists = handler_lists();
    let (first, second) = (&lists[0], &lists[1]);

    let only_in_first: Vec<&String> = first
        .difference(second)
        .filter(|name| !platform_specific(name))
        .collect();
    let only_in_second: Vec<&String> = second
        .difference(first)
        .filter(|name| !platform_specific(name))
        .collect();

    assert!(
        only_in_first.is_empty() && only_in_second.is_empty(),
        "these commands are registered on one platform only. Add them to both \
         generate_handler! lists in lib.rs, or add them to `platform_specific` \
         in this test if they genuinely cannot exist on the other platform.\n\
         missing from the second list: {only_in_first:?}\n\
         missing from the first list: {only_in_second:?}"
    );
}

#[test]
fn no_command_is_registered_twice_in_the_same_list() {
    // A set hides duplicates, so compare against the raw entries: a duplicated
    // entry is the fingerprint of an edit that matched the wrong list.
    for (index, entries) in handler_entries().into_iter().enumerate() {
        let unique: BTreeSet<&String> = entries.iter().collect();
        let duplicates: Vec<&String> = entries
            .iter()
            .filter(|entry| entries.iter().filter(|other| other == entry).count() > 1)
            .collect();
        assert_eq!(
            entries.len(),
            unique.len(),
            "generate_handler! list {index} registers a command twice: {duplicates:?}"
        );
    }
}
