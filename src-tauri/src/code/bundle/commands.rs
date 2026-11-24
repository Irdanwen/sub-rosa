//! "Share the run" in the run bar (lot C8.8, ADR-0143): the bundle of the
//! chat's run, written where the person picks in the native save dialog
//! (spec/no-write-path-over-ipc.md: no destination comes from the page), its
//! key handed back once to be shown and given out of band.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::code::provenance::{format, key};
use crate::domain::types::AppError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRunRequest {
    pub run_id: String,
}

/// What sharing gave.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedRun {
    /// The person closed the save dialog: nothing was written.
    pub cancelled: bool,
    pub file_name: Option<String>,
    /// The bundle's key, shown once.
    pub key: Option<String>,
    pub bundle: Option<String>,
    pub completions: usize,
    pub turns: u32,
    /// The secret files left out.
    pub withheld: Vec<String>,
    pub not_text: Vec<String>,
    pub carried: usize,
    /// This device's provenance key, for the recipient's `--signer`.
    pub signer: Option<String>,
    pub fingerprint: Option<String>,
}

fn refused(refusal: &super::Refusal) -> AppError {
    AppError::new(
        format!("code_bundle_{}", refusal.code),
        refusal.message.clone(),
    )
}

/// Makes the bundle of `run_id`, signed with this device's provenance key,
/// and writes it where the person picks.
#[tauri::command]
pub async fn code_bundle_share(
    app: AppHandle,
    request: ShareRunRequest,
) -> Result<SharedRun, AppError> {
    crate::code::cli::args::parse_run_id(&request.run_id)
        .map_err(|message| AppError::new("code_bundle_no_run", message))?;
    let data_dir = crate::app_paths::app_data_dir(&app)
        .map_err(|error| AppError::new("code_bundle_no_data", error.to_string()))?;
    crate::code::provenance::key_ready(
        &data_dir,
        key::APP.account(),
        &key::APP,
        crate::code::provenance::ATTACH_KEY_PATIENCE,
    )
    .await
    .map_err(|message| AppError::new("code_bundle_key_unavailable", message))?;
    let shared = super::export::export(&data_dir, &request.run_id, &key::APP, &[])
        .await
        .map_err(|r| refused(&r))?;
    let Some(path) = pick(&app, &request.run_id).await? else {
        return Ok(SharedRun {
            cancelled: true,
            ..SharedRun::default()
        });
    };
    std::fs::write(&path, &shared.file)
        .map_err(|error| AppError::new("code_bundle_write_failed", error.to_string()))?;
    let public = key::decode_public(&shared.manifest.signer);
    Ok(SharedRun {
        cancelled: false,
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
        key: Some(shared.key.text().to_string()),
        bundle: Some(shared.bundle),
        completions: shared.manifest.completions.len(),
        turns: shared.manifest.turns,
        withheld: shared.manifest.withheld.clone(),
        not_text: shared.manifest.not_text.clone(),
        carried: shared.carried.len(),
        signer: Some(shared.manifest.signer.clone()),
        fingerprint: public.map(|p| format::fingerprint(&p)),
    })
}

/// The native save dialog, awaited off the main thread.
async fn pick(app: &AppHandle, run_id: &str) -> Result<Option<std::path::PathBuf>, AppError> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(format!("{run_id}.subrosa-bundle"))
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let picked = rx
        .await
        .map_err(|error| AppError::new("code_bundle_write_failed", error.to_string()))?;
    Ok(picked.and_then(|path| path.into_path().ok()))
}
