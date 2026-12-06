//! The durable-work sweep: everything that must finish even if the app is
//! suspended, killed, or reinstalled between the start and the end of it.
//!
//! iOS gives no guarantee that a running future survives the user locking the
//! screen ([`crate::ios_background`] buys a window, not immortality), and the
//! webview is frozen outright while the app is away — so nothing long-running
//! may live in a JavaScript promise or in a bare tokio task. The rule this
//! module enforces is:
//!
//! > Every operation that can outlast a foreground session writes a row first,
//! > and the row — not the task — is the source of truth.
//!
//! [`sweep`] re-drives all of those rows. It runs on cold launch, on
//! `RunEvent::Resumed`, and from the iOS BGTaskScheduler launch handlers, so a
//! generation queued before locking the phone lands whether the user comes back
//! in ten seconds or tomorrow. Every step is idempotent: sweeping twice must
//! never duplicate work.
//!
//! The module is cross-platform on purpose. Desktop has no suspension problem,
//! but it does get killed, and the same sweep turns "the app quit mid-render"
//! into "the render finished on next launch".

use tauri::AppHandle;

/// Re-drive every durable queue. Safe to call concurrently with itself; each
/// queue de-duplicates its own in-flight work.
pub async fn sweep(app: &AppHandle) {
    // What the other devices did while this one was away, first: a person
    // who opens the phone after the Mac expects the Mac's work to be there,
    // and nothing below depends on it.
    crate::account::sync::resume(app).await;
    crate::account::poke();
    // A sign-out made offline, told to the account service now so the device
    // stops being listed and its Carpe Diem key is retired.
    crate::account::resume_farewell(app).await;
    // Recordings past the age the person chose, here and in the account
    // (ADR-0112). After the pull, so a choice made on another device applies.
    crate::recording_retention::tick(app).await;
    // Pictures no note has cited for a week (ADR-0171). After the pull, so a
    // note that arrived from another device counts.
    crate::note_assets::tick(app).await;
    // A reading of the balance at launch and resume feeds the low-balance
    // alert, which has no timer of its own; only when it is on.
    if crate::carpe_diem::low_balance::enabled(app) {
        let _ = crate::carpe_diem::settings::carpe_diem_get_credits().await;
    }
    // Notes killed in transit (recorded audio is on disk, the note row is
    // stuck in `transcribing`/`generating`). Mobile only: desktop is not
    // suspended out from under a running pipeline, and auto-retrying there
    // would change how the existing "retry processing" affordance behaves.
    #[cfg(mobile)]
    crate::commands::resume_interrupted_processing(app);
    // Studio generations already queued (and paid for) upstream: poll, download
    // and file them in the gallery.
    crate::carpe_diem::jobs::resume_all(app).await;
    crate::assistants::resume_unfinished(app).await;
    // A project's files, read once like assistant references (ADR-0085).
    crate::projects::files::resume_unfinished(app).await;
    crate::assistants::media::resume(app).await;
    // A dictation whose transcription never came back.
    #[cfg(mobile)]
    crate::dictation_mobile::resume_pending(app).await;
    // Assignments and scheduled tasks (ADR-0091): close the runs that
    // finished, run the slot that came due while the app was away, once and
    // late. Before the chat resume, so a run's turn is resumed with its own
    // tools rather than a chat's.
    crate::assignments::tick(app).await;
    crate::moments::daily::tick(app).await;
    // Connector triggers get their first look at a launch or a resume
    // (ADR-0092); the minute clock takes over while the app stays open.
    crate::connectors::triggers::tick(app).await;
    // A chat turn cut off between the user's message and the reply.
    crate::agent_lite::resume_interrupted_turns(app).await;
    // A question asked from the Apple Watch whose answer has not reached the
    // wrist yet (ADR-0095). After the chat resume, which may have just
    // written it.
    #[cfg(target_os = "ios")]
    crate::watch_relay::deliver_pending(app).await;
    // A chat whose first reply landed but whose title never came back.
    crate::chat_titles::resume_pending(app).await;
    // A shared project's unsent writes and assistant replies (ADR-0098).
    crate::account::spaces::resume(app).await;
    // A link the user pasted whose download never finished. Cross-platform:
    // the desktop gets killed mid-download too.
    crate::ingest::resume_unfinished(app).await;
    // A link one of your devices asked another to fetch. After the ingest
    // sweep on purpose: an errand that started before the app died is
    // finished by that queue, and this pass only has to notice and close it.
    crate::errands::run_pending(app).await;
    // A connector call a browser tab is waiting for (ADR-0107).
    crate::connectors::relay::run_pending(app).await;
    // A long-form summary is a dozen model calls over several minutes, which
    // on iOS is several lifetimes of a foreground session. Cross-platform on
    // purpose: the desktop gets killed too.
    crate::longform::resume_unfinished(app).await;
    crate::shotlist::resume_unfinished(app).await;
    // A deep research run is minutes of searches and reads: a row per step.
    crate::research::resume_unfinished(app).await;
    // A sitting spans several model calls and a cycle spans an agent run that
    // can last an hour. Desktop-only, because a mandate has nothing to be
    // handed to on iOS (ADR-0034).
    #[cfg(desktop)]
    crate::council::resume_unfinished(app).await;
    // A verdict is its own unit of work, owned by its own row: a cycle parked
    // in `reviewing` is driven from here and from nowhere else, or one verdict
    // runs twice and bills for both.
    #[cfg(desktop)]
    crate::council::verdict::resume_unfinished(app).await;
    // The homes of Code mode runs an app that was killed left behind, their
    // conversations given back first (lot C4.1b, third pass, B2).
    #[cfg(desktop)]
    crate::hermes_bridge::code_runtime::sweep_left_homes(app).await;
    // A team's loop is rows (lot C7.5): a line its dead process left open is
    // lost and counted, one it had answered has its step made again.
    #[cfg(desktop)]
    crate::code::team::orchestrator::resume_unfinished(app).await;
    // The moments the app speaks first: schedule the briefs for the meetings
    // ahead, deliver the ones that came due while we were away. A row, never
    // a timer — which is exactly why it belongs in this sweep.
    crate::moments::tick(app).await;
    // Keep the system index honest about what exists. Cheap (titles and
    // dates unless the user opted the body in) and idempotent.
    crate::spotlight::reindex_all(app).await;
    // Passages and their vectors for "Ask your notes" (ADR-0046): cut what
    // changed, embed what is pending, a bounded amount per pass.
    crate::ask::semantic::catch_up(app).await;
}

/// Fire-and-forget [`sweep`], for call sites that are not async (app setup, the
/// `Resumed` run event).
pub fn sweep_detached(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        sweep(&app).await;
    });
}

/// Whether anything is waiting on us right now. Deliberately cheap and
/// in-memory: iOS asks this while handling a lifecycle notification, and
/// waking the app up for a background window that finds nothing to do costs
/// future scheduling priority.
pub fn has_pending_work() -> bool {
    crate::ios_background::work_in_flight()
        || crate::carpe_diem::jobs::has_active()
        // A scheduled task or assignment this phone runs: iOS may wake the
        // app now and then to look, opportunistically (ADR-0091).
        || crate::assignments::has_scheduled_work()
        // Changes waiting to leave this phone (ADR-0109): a background window
        // is worth asking for when the outbox is not empty.
        || crate::account::local_work()
}

/// Agent tasks a past session left queued or running, whose last message
/// is already the assistant's, are marked complete, once per launch (moved
/// here from `lib.rs` as it was, to keep that file under its held size).
pub(crate) fn repair_agent_task_statuses_on_app_start(app: &tauri::App) {
    let app = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        match crate::commands::repositories(&app).await {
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
