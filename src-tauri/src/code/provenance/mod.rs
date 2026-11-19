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

pub mod canonical;
pub mod export;
pub mod format;
pub mod journal;
pub mod key;
pub mod verify;

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod tests;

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
    key: &'static key::Keychain,
    seal: journal::Seal,
) -> Option<format::Line> {
    let data = data_dir.to_path_buf();
    let label = key.account();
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

/// The end of a run of the code CLI: its queued lines written, then a
/// `run_end` checkpoint signed by the CLI's key, when the run may use the
/// keychain (its key came from there, not from the environment or a
/// service: a run that took its key elsewhere must not touch the keychain,
/// ADR-0123).
pub async fn close_cli_run(data_dir: &Path, run_id: &str, keychain: bool) {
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
        &key::CLI,
        journal::Seal {
            kind: "run_end",
            ..journal::Seal::default()
        },
    )
    .await;
}

/// What the run bar says of a run's provenance.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunProvenance {
    pub run_id: Option<String>,
    /// `verified`, `unverified` or `none` (the run has no journal).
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
    let mut out = RunProvenance {
        run_id: Some(run_id.to_string()),
        state: "unverified",
        receipts_absent: true,
        ..RunProvenance::default()
    };
    let lines = match journal::lines(pool, run_id).await {
        Ok(lines) => lines,
        Err(error) => {
            out.code = Some("unreadable".into());
            out.reason = Some(error.message);
            return out;
        }
    };
    if lines.is_empty() {
        out.state = "none";
        return out;
    }
    out.lines = lines.len();
    let note = format::render_note(&lines);
    let trust = verify::Trust {
        keys: key::trusted_in(data_dir)
            .iter()
            .filter_map(|k| key::decode_public(&k.public))
            .collect(),
    };
    let last = lines.last().cloned();
    let commit = last
        .as_ref()
        .filter(|l| l.kind == "checkpoint")
        .and_then(|l| l.body.get("commit"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let base = last
        .as_ref()
        .and_then(|l| l.body.get("base"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let facts = match &commit {
        Some(commit) => {
            let folder = folder.to_path_buf();
            let data = data_dir.to_path_buf();
            let commit = commit.clone();
            tokio::task::spawn_blocking(move || {
                let repo = crate::code::git_panel::git::Repo::open(&folder, Some(&data)).ok()?;
                export::facts(&repo, &commit, base.as_deref()).ok()
            })
            .await
            .ok()
            .flatten()
        }
        None => None,
    };
    let expect = verify::Expect {
        commit: commit.clone(),
        facts,
    };
    match verify::verify(&note, &trust, &expect) {
        Ok(summary) => {
            out.state = "verified";
            out.checkpoints = summary.checkpoints;
            out.completions = summary.completions;
            out.commit = summary.commit;
        }
        Err(fault) => {
            out.code = Some(fault.code.to_string());
            out.reason = Some(fault.message);
        }
    }
    out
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
    Ok(status_of(&pool, &data_dir, &run.id, Path::new(&run.folder)).await)
}

/// The app's seal of a run it lets go of: a `run_end` checkpoint.
pub async fn seal_app_run(pool: &SqlitePool, data_dir: &Path, run_id: &str) {
    let _ = seal_with(
        pool,
        data_dir,
        run_id,
        &key::APP,
        journal::Seal {
            kind: "run_end",
            ..journal::Seal::default()
        },
    )
    .await;
}

/// The app's export at a commit made from the git panel: the run's last
/// steps recorded first, then the `commit` checkpoint and the note. Best
/// effort: the commit stands whatever happens here, and the run bar's
/// provenance says what came of it.
pub async fn export_app_commit(app: &AppHandle, session_id: &str, commit: &str) {
    let Ok(repos) = crate::commands::repositories(app).await else {
        return;
    };
    let pool = repos.pool.clone();
    let Ok(data_dir) = crate::app_paths::app_data_dir(app) else {
        return;
    };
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
    let Some(run) = run else { return };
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
    let folder = std::path::PathBuf::from(&run.folder);
    let start = export::start_reader(&pool, &data_dir, &run.id, &folder).await;
    let ready = tokio::time::timeout(KEY_PATIENCE, {
        let data = data_dir.clone();
        tokio::task::spawn_blocking(move || key::list_in(&data, key::APP.account(), &key::APP))
    })
    .await;
    if !matches!(ready, Ok(Ok(Ok(_)))) {
        tracing::warn!("provenance: the device key is unavailable, the commit has no note");
        return;
    }
    if let Err(error) =
        export::export_commit(&pool, &data_dir, &run.id, &folder, commit, &key::APP, start).await
    {
        tracing::warn!(code = %error.code, "provenance: the commit's note was not written");
    }
}
