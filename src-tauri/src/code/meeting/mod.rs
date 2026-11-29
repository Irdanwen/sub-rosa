//! From a meeting to a pull request (lot C8.4, idea 4 of the Code plan,
//! ADR-0146).
//!
//! A meeting note's transcript gives a **meeting spec** (decisions,
//! constraints, acceptance criteria, open questions, the files it points
//! at), which the person reads, edits and accepts, on a folder they chose;
//! the run it starts is in Plan mode, the plan's approval switches it to
//! Build (lot C2.5), and the pull request opened from that chat cites the
//! note and the passage, never a word of the meeting.
//!
//! The rules, each a test and a mutant:
//!
//! - **What a meeting says is untrusted text, by structure** (second pass,
//!   M3). The whole spec, the person's edits included, reaches the run as
//!   its first message inside C8.1's untrusted labels ([`spec::render`]),
//!   delivered by the runtime and so never the person's words (no typed
//!   words are recorded for it); Auto asks the person for every action of a
//!   run born of a meeting until they write to it themselves
//!   (`auto::from_meeting`). Setting aside an item that claims an approval
//!   ([`spec::claims`]) is hygiene only. Nothing a meeting says approves a
//!   plan (only `code_plan_approve`, from the window) or starts a run.
//! - **A run born of a meeting does not see the meeting** (second pass, M1).
//!   Its runtime gets no notes' server (neither `search_meeting_notes` nor
//!   `get_note`) and no user memory: its one input is the spec the person
//!   read. Where a chat in Code mode shares the runtime that reads the notes
//!   (no runtime of its own: Windows, Linux, no jail), such a chat's
//!   messages are refused, and the panel offers nothing there.
//! - **Proposed, never applied.** The model's answer is a `proposed` row
//!   nothing can start from; only the person's gesture, the window's accept
//!   ([`commands::code_meeting_accept`], a `PersonGesture`), makes it
//!   `accepted`, by the print of what they read; the run is bound once, in
//!   Plan, on that folder, by that print ([`bind_with`]).
//! - **The meeting stays on the device.** The transcript goes to one model,
//!   in a TEE, on the person's click, each turn through the house's masker
//!   ([`propose`], second pass, M2); an item copying the meeting word for
//!   word is set aside; the run's message, the repository and the pull
//!   request get the spec and a citation by a random reference, never a
//!   turn nor the note's id. The rows are local only, keep no sentence of
//!   the meeting, and go with their note (second pass, M4, B3).
//! - **The repository's rules hold.** The run is an ordinary Code mode run
//!   (jail, the person's rules, `secret_file`); the folder's outline names
//!   no secret file by C3.5's rule ([`outline`]). Auto is never offered
//!   from here.
//! - **No silent fallback.** One model; a failure proposes nothing.

pub mod held;
pub mod outline;
pub mod prints;
pub mod propose;
pub mod spec;
pub mod store;

#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod pass2_tests;
#[cfg(test)]
mod pass3_tests;
#[cfg(test)]
mod pass4_mask_tests;
#[cfg(test)]
mod pass4_tests;
#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod tests;

pub mod commands;

use std::path::Path;

use serde::Serialize;
use sqlx_sqlite::SqlitePool;

use crate::code::auto::authority::PersonGesture;
use crate::domain::types::AppError;
use crate::longform::chunk::Turn;
use propose::{Proposer, MEETING_SPEC_PROMPT_VERSION};
use spec::{Admitted, SetAside, Spec};
use store::{NewTask, Status, Task};

/// Whether a run born of a meeting can start here: it needs a runtime of
/// its own, jailed and without the notes' server, which only macOS's jail
/// gives (second pass, B6: Linux's bubblewrap confines the rules' oracle,
/// never a chat's runtime, so Linux is refused like Windows).
#[must_use]
pub fn own_runtime_here() -> bool {
    crate::hermes_bridge::code_runtime::possible()
}

fn nonce() -> String {
    use rand::RngCore as _;
    let mut bytes = [0_u8; 12];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn new_id() -> String {
    format!("mtask_{}", uuid::Uuid::now_v7().simple())
}

/// The reference a pull request cites: random, local, nothing of the note
/// in it (second pass, B3).
fn new_reference() -> String {
    format!("mt-{}", nonce())
}

/// A proposal: the row, and the spec held in memory for the person to read.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub task: Task,
    pub proposed: Admitted,
}

/// Asks the model, once, for a spec of the meeting `turns` on `folder`
/// (canonical), and keeps it as a `proposed` task.
pub async fn propose_with(
    pool: &SqlitePool,
    proposer: &dyn Proposer,
    note_id: &str,
    title: &str,
    turns: &[Turn],
    folder: &Path,
    outline: &[String],
) -> Result<Proposal, AppError> {
    if turns.iter().all(|turn| turn.text.trim().is_empty()) {
        return Err(AppError::new(
            "code_meeting_no_transcript",
            "This note has no transcript to plan from yet.",
        ));
    }
    if propose::transcript_chars(turns) > propose::MAX_TRANSCRIPT_CHARS {
        return Err(AppError::new(
            "code_meeting_too_long",
            "This meeting is too long for one spec. Split the recording, or write the task in a chat.",
        ));
    }
    let prompt = propose::prompt(title, turns, outline, &nonce());
    let reply = proposer
        .propose(&prompt)
        .await
        .map_err(propose::Failure::error)?;
    let candidate = propose::parse(&reply.content, outline)
        .map_err(|_| propose::Failure::Unreadable.error())?;
    // Masked again before it is shown (M2): what the model wrote may still
    // carry what the masker recognises.
    let admitted = spec::masked(spec::admit(candidate, turns, outline));
    let passage = spec::passage(&admitted.spec, turns);
    let id = new_id();
    let reference = new_reference();
    let folder = folder.to_string_lossy();
    store::insert(
        pool,
        &NewTask {
            id: &id,
            note_id,
            folder: &folder,
            reference: &reference,
            passage,
            model: &reply.model,
            prompt_version: MEETING_SPEC_PROMPT_VERSION,
            cost_usd: Some(reply.cost_usd),
        },
    )
    .await?;
    let task = store::get(pool, &id)
        .await?
        .ok_or_else(|| AppError::new("code_meeting_failed", "The proposal was not kept."))?;
    held::hold(&id, admitted.clone());
    Ok(Proposal {
        task,
        proposed: admitted,
    })
}

/// What the window gets for a spec the person accepted: the run's first
/// message, rendered here, and the print to bind it by.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub task_id: String,
    pub folder: String,
    pub spec: Spec,
    /// What this acceptance set aside of the person's edits.
    pub set_aside: Vec<SetAside>,
    pub prompt: String,
    pub print: String,
}

/// The person accepts `edited` for the task: admitted again (a meeting
/// grants nothing, even through an edit), kept with its print.
pub async fn accept_with(
    pool: &SqlitePool,
    by: &PersonGesture,
    task_id: &str,
    edited: Spec,
    turns: &[Turn],
    outline: &[String],
) -> Result<Accepted, AppError> {
    let task = store::get(pool, task_id).await?.ok_or_else(|| {
        AppError::new(
            "code_meeting_unknown",
            "This spec is no longer there. Propose a new one.",
        )
    })?;
    let Admitted { spec, set_aside } = spec::masked(spec::admit(edited, turns, outline));
    if spec.is_empty() {
        return Err(AppError::new(
            "code_meeting_empty",
            "The spec has no decision, constraint or acceptance criterion to plan from.",
        ));
    }
    let print = spec::print(&spec, &task.folder, &task.note_id);
    let passage = spec::passage(&spec, turns);
    let prompt = spec::render(&spec, &nonce());
    // The spec's prints (third pass, M-a): what the person sends to the run
    // later is the spec's wherever it is the spec, whatever put it there.
    let prints = prints::SpecPrints::of(&prompt);
    store::accept(pool, task_id, by, &print, passage, &prints.to_column()).await?;
    held::hold(
        task_id,
        Admitted {
            spec: spec.clone(),
            set_aside: set_aside.clone(),
        },
    );
    Ok(Accepted {
        task_id: task.id,
        folder: task.folder,
        prompt,
        spec,
        set_aside,
        print,
    })
}

/// Binds the accepted task to the run of the chat `session_id` started for
/// it: refused unless the person accepted this print, the chat's run is
/// running, in Plan, on the task's folder, and its runtime has not started
/// yet (`runtime_started`: a runtime started unbound got the notes'
/// server). Once. A bound run is one Auto never allows on the spec's word.
pub async fn bind_with(
    pool: &SqlitePool,
    task_id: &str,
    session_id: &str,
    print: &str,
    runtime_started: bool,
) -> Result<(), AppError> {
    let task = store::get(pool, task_id).await?;
    let accepted = task.as_ref().is_some_and(|task| {
        task.status == Status::Accepted && task.print.as_deref() == Some(print)
    });
    let Some(task) = task.filter(|_| accepted) else {
        return Err(AppError::new(
            "code_meeting_not_accepted",
            "Accept the spec as it is shown before starting a run from it.",
        ));
    };
    let run = crate::code::runs::latest_for_session(pool, session_id).await?;
    let Some(run) = run.filter(|run| {
        // The row's own word, never `Mode::parse` (which reads anything
        // unknown as Plan).
        run.status == "running"
            && run.mode == crate::code::surface::modes::Mode::Plan.as_str()
            && run.folder == task.folder
    }) else {
        return Err(AppError::new(
            "code_meeting_run_refused",
            "A run from a meeting starts in Plan mode on the folder you chose. Start it again from the note.",
        ));
    };
    if runtime_started {
        return Err(AppError::new(
            "code_meeting_runtime_started",
            "This chat's runtime started before its spec was bound to it, so the spec was not sent. Start the task again from the note.",
        ));
    }
    store::launch(pool, task_id, print, &run.id, session_id).await?;
    crate::code::auto::from_meeting(&run.id);
    crate::code::auto::meeting_spec(&run.id, spec_prints_of(Some(&task)));
    Ok(())
}

/// [`bind_with`] under the lock every start of a runtime of its own takes
/// (third pass, b1): a start in progress ends before the binding reads
/// whether the chat's runtime runs (`started`, read under the lock) and the
/// task's row (read again under it); a start that comes after reads the
/// launched row. So a runtime never starts with the notes for a chat bound
/// meanwhile.
pub async fn bind_guarded(
    pool: &SqlitePool,
    task_id: &str,
    session_id: &str,
    print: &str,
    started: impl FnOnce() -> bool,
) -> Result<(), AppError> {
    let _start = crate::hermes_bridge::code_runtime::start_lock().await;
    let runtime_started = started();
    bind_with(pool, task_id, session_id, print, runtime_started).await
}

/// The spec's prints of a task's row; `None` when it has none readable
/// (Auto then counts no word sent to the run as the person's).
fn spec_prints_of(task: Option<&Task>) -> Option<prints::SpecPrints> {
    task.and_then(|task| task.spec_prints.as_deref())
        .and_then(prints::SpecPrints::from_column)
}

/// The spec's prints of the task the chat `session_id` was launched from
/// (or inherited by a branch).
pub async fn spec_prints_for_session(
    pool: &SqlitePool,
    session_id: &str,
) -> Option<prints::SpecPrints> {
    let task = store::launched_for_session(pool, session_id)
        .await
        .ok()
        .flatten();
    spec_prints_of(task.as_ref())
}

/// The prints of a run born of a meeting that has none in memory (the app
/// restarted, the run pushed out), read again from its row (fourth pass,
/// b9). A run whose row has none (its note deleted) stays without: no word
/// counts as the person's, and the run's card says so.
pub async fn spec_prints_again(pool: &SqlitePool, run_id: &str, session_id: &str) {
    let lost = crate::code::auto::state::with_run(run_id, |run| {
        run.from_meeting && run.meeting_spec.is_none()
    });
    if lost {
        let prints = spec_prints_for_session(pool, session_id).await;
        crate::code::auto::meeting_spec(run_id, prints);
    }
}

/// The chat `branch_session` is a branch of `source_session` (third pass,
/// b2): a branch of a meeting's chat inherits its origin. Said by the window
/// before the branch is opened; a branch of any other chat changes nothing.
pub async fn branched_with(
    pool: &SqlitePool,
    source_session: &str,
    branch_session: &str,
) -> Result<bool, AppError> {
    if source_session == branch_session {
        return Ok(false);
    }
    store::branch(pool, source_session, branch_session, &new_id()).await
}

/// Whether the chat `session_id` reads its spec alone (born of a meeting):
/// a row that cannot be read says yes, so its runtime opens no notes.
pub async fn chat_reads_its_spec_only(pool: &SqlitePool, session_id: &str) -> bool {
    store::is_meeting_chat(pool, session_id)
        .await
        .unwrap_or(true)
}

/// The citation the pull request of the chat `session_id` carries, when its
/// run was born of a meeting.
pub async fn citation_for_session(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<String>, AppError> {
    Ok(store::launched_for_session(pool, session_id)
        .await?
        .map(|task| spec::citation(&task.reference, &task.passage)))
}

/// `ask` for a pull request of the chat `session_id`, citing the meeting
/// its run was born of. The person sees the body on the confirmation card,
/// whose print covers it.
pub async fn cited_ask(
    pool: &SqlitePool,
    session_id: &str,
    mut ask: crate::code::git_panel::github::Ask,
) -> Result<crate::code::git_panel::github::Ask, AppError> {
    if let Some(citation) = citation_for_session(pool, session_id).await? {
        let body = ask.body.as_deref().unwrap_or_default();
        ask.body = Some(spec::with_citation(body, &citation));
    }
    Ok(ask)
}

/// The git panel's `ask` for `action` in the chat `session_id`: a pull
/// request it creates cites the meeting its run was born of; no other
/// action changes.
pub async fn ask_for_action(
    pool: &SqlitePool,
    session_id: &str,
    action: crate::code::git_panel::github::Action,
    ask: crate::code::git_panel::github::Ask,
) -> Result<crate::code::git_panel::github::Ask, AppError> {
    if action == crate::code::git_panel::github::Action::Create {
        return cited_ask(pool, session_id, ask).await;
    }
    Ok(ask)
}
