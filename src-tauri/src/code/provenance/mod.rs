//! The provenance journal of a code run (lot C8.2, ADR-0131).
//!
//! Every model completion's metering, tool call, write and approval of a
//! run enters a journal appended to only (`code_run_events`, migration
//! 086), each line chained to the one before it by SHA-256. A checkpoint
//! signed by this device's key closes it at the end of a run and at each
//! commit, and the journal leaves the device as the commit's git note
//! (`refs/notes/subrosa-provenance`). `subrosa-code provenance verify`
//! checks a note offline: the chain, the signature, the continuity, the
//! condensations, and that the commit's diff is what the journal recorded.
//!
//! What this proves and what it does not: Carpe Diem's TEE attests the
//! inference, not what ran on the Mac, and today the operator returns no
//! attestation receipt per completion (ADR-0128): each completion's
//! receipt is written `absent`, never deduced, and the operator's route
//! header, when one is recorded, is its declaration. The device's
//! signature covers the rest: that this device recorded these lines in
//! this order, nothing more.
//!
//! - [`canonical`]: the bytes a line is hashed over.
//! - [`format`]: lines, checkpoints, notes.
//! - [`key`]: the device's provenance key, in the keychain.
//! - [`journal`]: appending, from the run's seams.
//! - [`verify`]: the offline verifier.
//! - [`export`]: the git note.
//! - [`commit_note`]: the note of a commit made from the app, beside it.

pub mod canonical;
pub mod commit_note;
pub mod export;
pub mod format;
pub mod journal;
pub mod key;
pub mod verify;

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
pub(crate) mod tests;

use std::path::Path;

use serde::{Deserialize, Serialize};
use sqlx_sqlite::SqlitePool;
use tauri::AppHandle;

use crate::domain::types::AppError;

/// How long a signature may wait on the keychain before the checkpoint is
/// given up (a prompt no one answers must not hold a run).
const KEY_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

/// Signs a checkpoint of `run_id` with `key` (read off the async runtime,
/// bounded) and lists the key's public half in `data_dir`. Best effort:
/// a checkpoint that cannot be signed is logged, and the journal stays
/// unverified until the next one.
pub async fn seal_with(
    pool: &SqlitePool,
    data_dir: &Path,
    run_id: &str,
    key: &'static dyn key::DeviceKey,
    label: &'static str,
    seal: journal::Seal,
) -> Option<format::Line> {
    let data = data_dir.to_path_buf();
    let ready = tokio::time::timeout(
        KEY_PATIENCE,
        tokio::task::spawn_blocking(move || key::list_in(&data, label, key)),
    )
    .await;
    match ready {
        Ok(Ok(Ok(_))) => {}
        _ => {
            tracing::warn!(
                "provenance: the device key is unavailable, the checkpoint is not signed"
            );
            return None;
        }
    }
    match journal::seal(pool, run_id, key, &seal).await {
        Ok(line) => Some(line),
        Err(error) => {
            tracing::warn!(code = %error.code, "provenance: a checkpoint was not written");
            None
        }
    }
}

/// How long the app's exit waits for the runs it follows to settle.
pub const EXIT_PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

/// The app's exit (`RunEvent::Exit`, and a relaunch for an update): every
/// run this process follows is settled, its queue written, its losses
/// counted, its mark and its lock gone (third pass, N1), within
/// [`EXIT_PATIENCE`]. A run the app quits in the middle of is then not
/// taken for one whose follower died: the next launch seals it complete.
/// Called outside the async runtime (the exit's event loop).
pub fn settle_on_exit() {
    if journal::follows_any() {
        tauri::async_runtime::block_on(journal::settle_all(EXIT_PATIENCE));
    }
}

/// How long `provenance attach` waits for the keychain (a prompt the
/// person may have to answer) before it gives up, nothing attached
/// (third pass, B1).
pub const ATTACH_KEY_PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);

/// Lists `key`'s public half in `data_dir`, reading it off the async
/// runtime and waiting at most `patience`: a keychain that does not
/// answer is a refusal, never a wait without end.
pub async fn key_ready(
    data_dir: &Path,
    label: &'static str,
    key: &'static dyn key::DeviceKey,
    patience: std::time::Duration,
) -> Result<(), String> {
    let data = data_dir.to_path_buf();
    match tokio::time::timeout(
        patience,
        tokio::task::spawn_blocking(move || key::list_in(&data, label, key)),
    )
    .await
    {
        Ok(Ok(Ok(_))) => Ok(()),
        Ok(Ok(Err(error))) => Err(error.message),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!(
            "The keychain did not answer within {} s: nothing was attached. Try again, and answer its prompt if one shows.",
            patience.as_secs()
        )),
    }
}

/// The end of a run of the code CLI: its queued lines written, then a
/// `run_end` checkpoint signed by the CLI's key, when the run may use the
/// keychain (its key came from there, not from the environment or a
/// service: a run that took its key elsewhere must not touch the keychain,
/// ADR-0123).
pub async fn close_cli_run(data_dir: &Path, run_id: &str, keychain: bool) {
    close_cli_run_with(data_dir, run_id, keychain, &key::CLI, key::CLI.account()).await;
}

/// [`close_cli_run`] with the key given (a test's).
pub async fn close_cli_run_with(
    data_dir: &Path,
    run_id: &str,
    keychain: bool,
    key: &'static dyn key::DeviceKey,
    label: &'static str,
) {
    journal::settle(run_id).await;
    if !keychain {
        return;
    }
    let Ok(pool) = crate::code::runs::open_pool(data_dir).await else {
        return;
    };
    let _ = seal_with(
        &pool,
        data_dir,
        run_id,
        key,
        label,
        journal::Seal {
            kind: "run_end",
            ..journal::Seal::default()
        },
    )
    .await;
}

/// What the run bar says of a run's provenance. Every text in it that a
/// note, a repository or a run brought is escaped
/// ([`format::shown`], second pass, E1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunProvenance {
    pub run_id: Option<String>,
    /// `verified` (signed by a trusted key, complete, its diff compared, the
    /// run in the jail), `verified_outside_jail` (all that, but the journal
    /// does not say the run worked in the jail: this device's own trust was
    /// within the agent's reach), `unverified` or `none` (no journal).
    pub state: &'static str,
    /// Why it is not verified: the verifier's code and sentence.
    pub code: Option<String>,
    pub reason: Option<String>,
    pub lines: usize,
    pub checkpoints: usize,
    pub completions: usize,
    /// Every completion's receipt is absent: Carpe Diem gives none.
    pub receipts_absent: bool,
    pub commit: Option<String>,
    /// The run's engine, mode and models, as the journal records them.
    pub engine: Option<String>,
    pub mode: Option<String>,
    pub models: Vec<String>,
    /// The decisions of the rules, the hooks and the engine journaled.
    pub permissions: usize,
    /// What this journal does not record by design (`app_run`).
    pub partial: Vec<&'static str>,
    /// The chat's last commit's note, while it is written or when it was
    /// not (finishing pass, D2): a commit without a note is said.
    pub note: Option<commit_note::CommitNote>,
}

/// The run bar's account of `verdict`.
#[must_use]
pub fn provenance_of(run_id: &str, lines: usize, verdict: &verify::Verdict) -> RunProvenance {
    let mut out = RunProvenance {
        run_id: Some(run_id.to_string()),
        state: "unverified",
        receipts_absent: true,
        lines,
        ..RunProvenance::default()
    };
    match verdict {
        Ok(summary) => {
            out.state = summary.outcome();
            out.checkpoints = summary.checkpoints;
            out.completions = summary.completions;
            out.commit = summary.commit.as_deref().map(format::shown);
            out.engine = summary.engine.as_deref().map(format::shown);
            out.mode = summary.mode.as_deref().map(format::shown);
            out.models = summary.models.iter().map(|m| format::shown(m)).collect();
            out.permissions = summary.permissions;
            out.partial.clone_from(&summary.partial);
        }
        Err(fault) => {
            out.code = Some(fault.code.to_string());
            out.reason = Some(format::shown(&fault.message));
        }
    }
    out
}

/// Verifies `run_id`'s journal as it stands, against the keys `data_dir`
/// lists, and, when it ends on a commit, against that commit's diff in the
/// repository around `folder`.
pub async fn status_of(
    pool: &SqlitePool,
    data_dir: &Path,
    run_id: &str,
    folder: &Path,
) -> RunProvenance {
    let lines = match journal::lines(pool, run_id).await {
        Ok(lines) => lines,
        Err(error) => {
            return RunProvenance {
                run_id: Some(run_id.to_string()),
                state: "unverified",
                code: Some("unreadable".into()),
                reason: Some(format::shown(&error.message)),
                receipts_absent: true,
                ..RunProvenance::default()
            };
        }
    };
    if lines.is_empty() {
        return RunProvenance {
            run_id: Some(run_id.to_string()),
            state: "none",
            receipts_absent: true,
            ..RunProvenance::default()
        };
    }
    let count = lines.len();
    // A data folder that takes no lock follows and seals nothing: said as
    // such, never as a journal not signed yet (finishing pass, D3).
    if let Err(refused) = journal::require_locks(pool).await {
        return RunProvenance {
            run_id: Some(run_id.to_string()),
            state: "unverified",
            code: Some("no_locks".into()),
            reason: Some(format::shown(&refused.message)),
            lines: count,
            receipts_absent: true,
            ..RunProvenance::default()
        };
    }
    let note = format::render_note(&lines);
    let trust = verify::Trust {
        keys: key::trusted_in(data_dir)
            .iter()
            .filter_map(|k| key::decode_public(&k.public))
            .collect(),
    };
    // The diff is asked of git only for a note that passed without it,
    // and only by the exact names its signed checkpoint holds
    // (`verify::verify_with`); off the async runtime, git runs.
    let folder = folder.to_path_buf();
    let data = data_dir.to_path_buf();
    let verdict = tokio::task::spawn_blocking(move || {
        verify::verify_with(&note, &trust, None, |commit, base| {
            let repo = crate::code::git_panel::git::Repo::open(&folder, Some(&data)).ok()?;
            export::facts(&repo, commit, base).ok()
        })
    })
    .await;
    match verdict {
        Ok(verdict) => provenance_of(run_id, count, &verdict),
        Err(_) => RunProvenance {
            run_id: Some(run_id.to_string()),
            state: "unverified",
            code: Some("unreadable".into()),
            lines: count,
            receipts_absent: true,
            ..RunProvenance::default()
        },
    }
}

/// The exit of `provenance verify` for a note verified but whose run the
/// journal does not say worked in the jail (second pass, M2): not 0, so a
/// script that trusts `verify` alone never takes it for a full verdict.
pub const EXIT_OUTSIDE_JAIL: i32 = 4;

/// What `provenance verify` prints for `verdict`, one line, escaped as a
/// whole by the one escaper ([`format::shown`], second pass, E1), and its
/// exit: 0 verified, [`EXIT_OUTSIDE_JAIL`], 1 not verified.
#[must_use]
pub fn verdict_text(verdict: &verify::Verdict) -> (String, i32) {
    let summary = match verdict {
        Ok(summary) => summary,
        Err(fault) => {
            let at = match fault.seq {
                Some(seq) => format!("line {} (seq {seq})", fault.line),
                None if fault.line == 0 => "the note".to_string(),
                None => format!("line {}", fault.line),
            };
            return (
                format::shown(&format!(
                    "not verified: {at}: {} [{}]",
                    fault.message, fault.code
                )),
                1,
            );
        }
    };
    let outside = summary.outcome() != "verified";
    let keys: Vec<String> = summary
        .keys
        .iter()
        .map(|k| k.chars().take(16).collect())
        .collect();
    let word = |w: &Option<String>| w.clone().unwrap_or_else(|| "unknown".into());
    let models: Vec<&str> = summary.models.iter().map(String::as_str).collect();
    let mut text = format!(
        "{}: run {} (engine {}, mode {}, model {}), {} lines, {} checkpoints signed by {}; {} permission decisions journaled",
        if outside { "verified outside the jail" } else { "verified" },
        summary.run,
        word(&summary.engine),
        word(&summary.mode),
        if models.is_empty() { "unknown".to_string() } else { models.join(", ") },
        summary.lines,
        summary.checkpoints,
        keys.join(", "),
        summary.permissions,
    );
    if let Some(commit) = &summary.commit {
        text.push_str(&format!(
            "; commit {commit}: {} files compared, {} last changed by hand (declared), {} changed before the run",
            summary.compared, summary.by_hand, summary.before_run
        ));
    }
    text.push('.');
    if outside {
        text.push_str(match summary.sandboxed {
            Some(false) => " The run worked outside the jail",
            _ => " Nothing in the journal says the run worked in the jail",
        });
        text.push_str(": the agent could reach this device's keys and its database, so the device's own trust does not hold for it.");
    }
    if summary.partial.contains(&"app_run") {
        text.push_str(" Partial journal: the app's runs record no tool call and no completion.");
    }
    text.push_str(&format!(
        " Receipts: absent for {} completions: Carpe Diem returns none, and its TEE attests the inference, not what ran on this device, which the signature covers.",
        summary.completions
    ));
    if !summary.routes_declared.is_empty() {
        let routes: Vec<&str> = summary.routes_declared.iter().map(String::as_str).collect();
        text.push_str(&format!(
            " Routes the operator declared: {}.",
            routes.join(", ")
        ));
    }
    (
        format::shown(&text),
        if outside { EXIT_OUTSIDE_JAIL } else { 0 },
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRunProvenanceRequest {
    pub session_id: String,
}

/// The chat's run's provenance, for the run bar.
#[tauri::command]
pub async fn code_run_provenance(
    app: AppHandle,
    request: CodeRunProvenanceRequest,
) -> Result<RunProvenance, AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    let run = match crate::code::service::run_for(&request.session_id) {
        Some(live) => crate::code::runs::get(&pool, &live.run_id).await?,
        None => crate::code::runs::latest_for_session(&pool, &request.session_id).await?,
    };
    let Some(run) = run else {
        return Ok(RunProvenance {
            state: "none",
            receipts_absent: true,
            ..RunProvenance::default()
        });
    };
    let data_dir = crate::app_paths::app_data_dir(&app)
        .map_err(|error| AppError::new("code_provenance_failed", error.to_string()))?;
    let mut status = status_of(&pool, &data_dir, &run.id, Path::new(&run.folder)).await;
    status.note = commit_note::note_of(&request.session_id);
    Ok(status)
}

/// The app's seal of a run it lets go of: its queued lines written, then
/// a `run_end` checkpoint.
pub async fn seal_app_run(pool: &SqlitePool, data_dir: &Path, run_id: &str) {
    journal::settle(run_id).await;
    let _ = seal_with(
        pool,
        data_dir,
        run_id,
        &key::APP,
        key::APP.account(),
        journal::Seal {
            kind: "run_end",
            ..journal::Seal::default()
        },
    )
    .await;
}

/// The app's export at a commit made from the git panel, on a task of its
/// own (finishing pass, D2): the commit's path never waits for it, and the
/// run bar is told what came of it ([`commit_note`]).
pub fn export_app_commit_in_background(app: &AppHandle, session_id: &str, commit: &str) {
    let (work_app, told_app) = (app.clone(), app.clone());
    let (session, commit_id) = (session_id.to_string(), commit.to_string());
    let told = serde_json::json!({ "sessionId": session_id });
    commit_note::write_in_background(
        session_id,
        commit,
        async move { export_app_commit(&work_app, &session, &commit_id).await },
        move || {
            use tauri::Emitter as _;
            let _ = told_app.emit(commit_note::PROVENANCE_EVENT, told);
        },
    );
}

/// The app's export at a commit made from the git panel: the run's last
/// steps recorded first, then the `commit` checkpoint and the note. Best
/// effort: the commit stands whatever happens here; what came of the note
/// is its outcome (`Ok`, or the code of why there is none), which the run
/// bar says.
pub async fn export_app_commit(
    app: &AppHandle,
    session_id: &str,
    commit: &str,
) -> Result<(), String> {
    let pool = crate::commands::repositories(app)
        .await
        .map_err(|error| error.code)?
        .pool
        .clone();
    let data_dir =
        crate::app_paths::app_data_dir(app).map_err(|_| "code_provenance_failed".to_string())?;
    let live = crate::code::service::run_for(session_id);
    let run = match &live {
        Some(live) => crate::code::runs::get(&pool, &live.run_id)
            .await
            .ok()
            .flatten(),
        None => crate::code::runs::latest_for_session(&pool, session_id)
            .await
            .ok()
            .flatten(),
    };
    // A chat without a run has no journal: nothing to say of its note.
    let Some(run) = run else { return Ok(()) };
    if let Some(live) = live {
        // What the person changed since the last step is a `hand` step:
        // declared, before the checkpoint.
        let observed = live.clone();
        let _ = tokio::task::spawn_blocking(move || observed.observe()).await;
        for step in live.drain() {
            if crate::code::runs::put_step(&pool, &live.run_id, &step)
                .await
                .is_ok()
            {
                journal::record_step(&pool, &live, &step).await;
            }
        }
    }
    // What is queued for the run (its decisions) is written before the
    // checkpoint that covers it.
    journal::drained(&run.id, KEY_PATIENCE).await;
    let folder = std::path::PathBuf::from(&run.folder);
    let start = export::start_reader(&pool, &data_dir, &run.id, &folder).await;
    let ready = tokio::time::timeout(KEY_PATIENCE, {
        let data = data_dir.clone();
        tokio::task::spawn_blocking(move || key::list_in(&data, key::APP.account(), &key::APP))
    })
    .await;
    if !matches!(ready, Ok(Ok(Ok(_)))) {
        tracing::warn!("provenance: the device key is unavailable, the commit has no note");
        return Err("code_provenance_key_unavailable".into());
    }
    export::export_commit(&pool, &data_dir, &run.id, &folder, commit, &key::APP, start)
        .await
        .map(|_| ())
        .map_err(|error| {
            tracing::warn!(code = %error.code, "provenance: the commit's note was not written");
            error.code
        })
}
