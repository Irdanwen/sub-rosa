//! Bounded encrypted audio transfers. Chunk ciphertext and its immutable UUID
//! are durable before upload, so retries after lost responses send identical
//! bytes. Downloads commit chunk offsets and rename only after all hashes pass.
use super::*;
use crate::app_paths::{app_data_dir, AppPaths};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
pub(super) const CHUNK_BYTES: usize = 1024 * 1024;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const ASSISTANT_SCAN_LIMIT: usize = 256;
const ASSISTANT_STAGE_LIMIT: usize = 20;
static ASSISTANT_SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Chunk {
    pub(super) id: String,
    pub(super) bytes: u64,
    pub(super) sha256: String,
}
fn file_error() -> AppError {
    error("sync_file_unavailable")
}
pub(super) fn blob_aad(s: &Session, id: &str) -> String {
    format!("subrosa:blob:v1:{}:{id}", s.account.id)
}
pub(super) fn digest(bytes: &[u8]) -> String {
    crypto::encode(&Sha256::digest(bytes))
}
pub(super) fn modified(meta: &std::fs::Metadata) -> Result<String, AppError> {
    Ok(meta
        .modified()
        .map_err(|_| file_error())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| file_error())?
        .as_nanos()
        .to_string())
}
async fn blob(s: &Session, id: &str, bytes: Option<Vec<u8>>) -> Result<Vec<u8>, AppError> {
    uuid::Uuid::parse_str(id).map_err(|_| file_error())?;
    let client = crate::http_client::account();
    let started = Instant::now();
    let method_name = if bytes.is_some() { "PUT" } else { "GET" };
    let request_bytes = bytes.as_ref().map_or(0, |v| v.len() as u64);
    // Built the same way each time it is sent: a throttled chunk is re-sent
    // with its bytes and its content type, or it is not re-sent at all.
    let request = || {
        let req = client
            .request(
                if bytes.is_some() {
                    reqwest::Method::PUT
                } else {
                    reqwest::Method::GET
                },
                format!("{}/api/v1/blobs/{id}", s.base),
            )
            .timeout(Duration::from_secs(25))
            .bearer_auth(s.token.expose_str());
        match &bytes {
            Some(bytes) => req
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(bytes.clone()),
            None => req,
        }
    };
    let mut response = request()
        .send()
        .await
        .map_err(|_| error("account_network"))?;
    if response.status().as_u16() == 429 {
        // A throttle, not an allowance: the service says so with a short
        // retry window. One more try here beats parking the file ten minutes.
        tokio::time::sleep(Duration::from_secs(2)).await;
        response = request()
            .send()
            .await
            .map_err(|_| error("account_network"))?;
    }
    let status = response.status();
    let mut output = Vec::new();
    let mut body_error = None;
    if status.is_success() {
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if output.len() + chunk.len() > 2 * CHUNK_BYTES {
                        body_error = Some(error("sync_blob_invalid"));
                        break;
                    }
                    output.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(_) => {
                    body_error = Some(error("account_network"));
                    break;
                }
            }
        }
    }
    // Ledgered before the status is judged: a refused chunk is the one entry
    // a person diagnosing a stalled file lane needs to see.
    crate::egress_ledger::record(crate::egress_ledger::EgressEntry {
        at: chrono::Utc::now().to_rfc3339(),
        host: reqwest::Url::parse(&s.base)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default(),
        purpose: "account synchronization".into(),
        method: method_name.into(),
        request_bytes,
        response_bytes: output.len() as u64,
        status: Some(status.as_u16()),
        duration_ms: started.elapsed().as_millis() as u64,
        model: None,
        note_id: None,
    });
    if let Some(failure) = body_error {
        return Err(failure);
    }
    if !status.is_success() {
        return Err(error(blob_failure_code(status.as_u16())));
    }
    Ok(output)
}
/// Sends one sealed chunk.
pub(super) async fn put_chunk(s: &Session, id: &str, sealed: Vec<u8>) -> Result<(), AppError> {
    blob(s, id, Some(sealed)).await.map(|_| ())
}
/// What a refused chunk means to the lane. The service answers 404 when it has
/// no record of the blob, and 503 when object storage would not serve it,
/// which in practice is a storage allowance spent for the day; 429 and 403
/// are the same message from a proxy in front of it.
fn blob_failure_code(status: u16) -> &'static str {
    match status {
        404 => "sync_blob_missing",
        // The account is full for files (ADR-0110): the lane waits for room
        // rather than parking each file in turn.
        413 => "account_storage_full",
        // The id holds other bytes: another device's copy of the same file.
        409 => "sync_chunk_taken",
        403 | 429 | 503 => "sync_storage_limited",
        _ => "sync_blob_request_failed",
    }
}
/// How much of a pass the file lane may spend once the journal is done, and
/// how much of the pass's deadline must remain before one more request is
/// started: a request has 25 seconds of its own, and the pass must not be
/// cut mid-write.
const LANE_BUDGET: Duration = Duration::from_secs(12);
const LANE_MARGIN: Duration = Duration::from_secs(30);

pub(super) async fn step(
    app: &AppHandle,
    pool: &SqlitePool,
    s: &Session,
    key: &[u8; 32],
    deadline: Instant,
) -> Result<(), AppError> {
    let root = app_data_dir(app).map_err(|_| file_error())?;
    let paths = AppPaths::from_data_dir(root.clone()).map_err(|_| file_error())?;
    sync::reconcile_issues(pool).await?;
    query("DELETE FROM account_file_uploads WHERE source_kind='audio' AND NOT EXISTS(SELECT 1 FROM audio_artifacts a WHERE a.id=artifact_id)").execute(pool).await?;
    // Once every app reads compact copies, a recording leaves in its compact
    // form through `compaction`, not here (ADR-0110); and a person may keep
    // this device's recordings on it.
    let stage_audio = !storage::format_v2(pool).await? && storage::sending(pool, "audio").await?;
    // Existing remote metadata has an empty path. A local valid artifact is an
    // immutable finalized recording, never the file currently being recorded.
    let rows = if !stage_audio {
        Vec::new()
    } else {
        query("SELECT a.id,a.path FROM audio_artifacts a WHERE a.path<>'' AND a.status='valid' AND a.purged_at IS NULL AND NOT EXISTS(SELECT 1 FROM account_file_uploads u WHERE u.artifact_id=a.id) AND NOT EXISTS(SELECT 1 FROM account_file_manifests m WHERE m.artifact_id=a.id) AND NOT EXISTS(SELECT 1 FROM account_sync_issues i WHERE i.lane='upload' AND i.item_id=a.id) LIMIT 20").fetch_all(pool).await?
    };
    for row in rows {
        let artifact: String = row.get("id");
        let path: String = row.get("path");
        let Ok(path) = paths.contained_recording_file(&path) else {
            sync::record_issue(pool, "upload", &artifact, "sync_file_unavailable").await?;
            continue;
        };
        let Ok(meta) = tokio::fs::metadata(&path).await else {
            sync::record_issue(pool, "upload", &artifact, "sync_file_unavailable").await?;
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            sync::record_issue(pool, "upload", &artifact, "sync_file_too_large").await?;
            continue;
        }
        if meta.len() == 0 {
            continue;
        }
        query("INSERT OR IGNORE INTO account_file_uploads(artifact_id,manifest_id,bytes,modified) VALUES(?,?,?,?)").bind(row.get::<String,_>("id")).bind(uuid::Uuid::new_v4().to_string()).bind(meta.len() as i64).bind(modified(&meta)?).execute(pool).await?;
    }
    // One bounded chunk in each direction per sweep. Durable rows retain the
    // remainder across an iOS suspension without trusting a JavaScript future.
    let gallery = crate::carpe_diem::media::artifacts_dir(app)?;
    let references = crate::assistants::references_dir(app)?;
    remove_queued_files(app, pool, &paths, &gallery, &references).await?;
    stage_assistant_files(pool, &references).await?;
    let inventory = super::studio::inventory(app, pool, &gallery).await;
    // Pictures the notes cite (ADR-0171). Best effort, like the gallery's:
    // the next pass looks again.
    if let Err(failure) =
        super::note_assets::inventory(pool, &root.join(crate::note_assets::DIR)).await
    {
        tracing::debug!(code=%failure.code, "note pictures not queued");
    }
    // Chunks move until the lane's budget or the pass's deadline is spent
    // (ADR-0109): a recording is minutes of audio, not one megabyte a pass.
    // The first chunk in each direction always goes, so a slow link still
    // makes progress. Durable rows retain the remainder across an iOS
    // suspension without trusting a JavaScript future.
    let started = Instant::now();
    // One direction per iteration, so an iteration costs one request at most
    // and the deadline test between two of them is honest.
    let mut upload_turn = true;
    let mut idle_turns = 0;
    // A full account stops sending, not fetching: the downloads go on.
    let mut sending = !storage::files_held(pool).await?;
    loop {
        let mut moved = false;
        if upload_turn && sending {
            if let Some(row) = next_upload(pool).await? {
                let artifact: String = row.get("artifact_id");
                match upload_one(pool, s, key, &paths, &gallery).await {
                    Ok(()) => moved = true,
                    Err(failure) if failure.code == "account_storage_full" => {
                        storage::hold_files(pool).await?;
                        sending = false;
                    }
                    Err(failure) if sync::isolatable_file_error(&failure.code) => {
                        sync::record_issue(pool, "upload", &artifact, &failure.code).await?;
                    }
                    Err(failure) => return Err(failure),
                }
            }
        } else if let Some(row) = next_download(pool).await? {
            let manifest: String = row.get("id");
            match download_one(pool, s, key, &root, &gallery).await {
                Ok(()) => moved = true,
                Err(failure) if sync::isolatable_file_error(&failure.code) => {
                    sync::record_issue(pool, "download", &manifest, &failure.code).await?;
                }
                Err(failure) => return Err(failure),
            }
        }
        upload_turn = !upload_turn;
        idle_turns = if moved { 0 } else { idle_turns + 1 };
        let now = Instant::now();
        if idle_turns >= 2
            || now.duration_since(started) >= LANE_BUDGET
            || now + LANE_MARGIN >= deadline
        {
            break;
        }
    }
    inventory?;
    Ok(())
}
/// Files a remote deletion orphaned (ADR-0072). The apply path only knows
/// table rows; this lane knows where recordings, the gallery and assistant
/// references live, and resolves those roots afresh on every pass because iOS
/// moves its container on reinstall. A file already gone is done; one that
/// cannot be removed right now stays queued for the next pass.
async fn remove_queued_files(
    app: &AppHandle,
    pool: &SqlitePool,
    paths: &AppPaths,
    gallery: &std::path::Path,
    references: &std::path::Path,
) -> Result<(), AppError> {
    let rows = query("SELECT id,lane,path FROM account_sync_removed_files ORDER BY id LIMIT 50")
        .fetch_all(pool)
        .await?;
    for row in rows {
        let id: i64 = row.get("id");
        let lane: String = row.get("lane");
        let path: String = row.get("path");
        let result = match lane.as_str() {
            "recording" => paths.remove_recording_file(&path),
            "studio" => {
                let name = std::path::Path::new(&path);
                if name.components().count() != 1 {
                    Ok(())
                } else {
                    let home = super::studio::folder(
                        gallery,
                        name.extension()
                            .and_then(|v| v.to_str())
                            .unwrap_or_default(),
                    );
                    let target = home.join(name);
                    ensure_contained(&home, &target)
                        .map_err(|_| std::io::Error::other("outside gallery"))
                        .and_then(|_| {
                            // Its poster goes with it (a missing one is the
                            // common case).
                            let poster = gallery
                                .join(crate::carpe_diem::media::POSTERS_DIR)
                                .join(format!("{}.jpg", name.to_string_lossy()));
                            let _ = std::fs::remove_file(poster);
                            std::fs::remove_file(&target)
                        })
                }
            }
            // A download that was under way for a file deleted elsewhere.
            "staging" => {
                let name = std::path::Path::new(&path);
                if name.components().count() != 1 {
                    Ok(())
                } else {
                    let staging = paths.data_dir.join("account-sync-staging");
                    let target = staging.join(name);
                    ensure_contained(&staging, &target)
                        .map_err(|_| std::io::Error::other("outside staging"))
                        .and_then(|_| std::fs::remove_file(&target))
                }
            }
            "assistant" => match crate::assistants::reference_file(references, &path) {
                Ok(target) => std::fs::remove_file(target),
                Err(_) => Ok(()),
            },
            // A chat deleted elsewhere: the desktop's runtime still lists it
            // until the workspace is told (ADR-0108). The row stays until the
            // workspace says it forgot the session (`hermes_session_forgotten`):
            // an event into a webview that is not mounted yet would be lost.
            "hermes-session" => {
                use tauri::Emitter as _;
                let _ = app.emit(
                    "subrosa://hermes-session-removed",
                    json!({"session_id":path}),
                );
                continue;
            }
            _ => Ok(()),
        };
        match result {
            Ok(()) => {}
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {}
            Err(failure) => {
                tracing::debug!(lane, error=%failure, "orphaned file removal deferred");
                continue;
            }
        }
        query("DELETE FROM account_sync_removed_files WHERE id=?")
            .bind(id)
            .execute(pool)
            .await?;
    }
    Ok(())
}
// Keep the scan budget independent of the upload budget: remote metadata can
// arrive long before its file. Keyset progress prevents absent rows at the
// head of the queue from starving later local references on every sweep.
async fn stage_assistant_files(
    pool: &SqlitePool,
    references: &std::path::Path,
) -> Result<(), AppError> {
    let _scan = ASSISTANT_SCAN.lock().await;
    let mut cursor: String =
        query("SELECT upload_cursor FROM assistant_reference_progress WHERE id=1")
            .fetch_one(pool)
            .await?
            .get("upload_cursor");
    let mut scanned = 0;
    let mut staged = 0;
    while scanned < ASSISTANT_SCAN_LIMIT && staged < ASSISTANT_STAGE_LIMIT {
        let candidates=query("WITH refs AS (SELECT id,file_name,format FROM assistant_references UNION SELECT id,file_name,format FROM project_files UNION SELECT json_extract(j.value,'$.id'),json_extract(j.value,'$.file_name'),json_extract(j.value,'$.format') FROM assistant_conversations c,json_each(c.snapshot_json,'$.references') j) SELECT id,file_name,format FROM refs r WHERE id>? AND file_name IS NOT NULL AND NOT EXISTS(SELECT 1 FROM account_file_uploads u WHERE u.artifact_id=r.id) AND NOT EXISTS(SELECT 1 FROM account_file_manifests m WHERE m.artifact_id=r.id) ORDER BY id LIMIT 32")
            .bind(cursor.as_str()).fetch_all(pool).await?;
        if candidates.is_empty() {
            save_assistant_scan_cursor(pool, "").await?;
            break;
        }
        for row in candidates {
            if scanned >= ASSISTANT_SCAN_LIMIT || staged >= ASSISTANT_STAGE_LIMIT {
                break;
            }
            cursor = row.get("id");
            scanned += 1;
            let name: String = row.get("file_name");
            let Ok(path) = crate::assistants::reference_file(references, &name) else {
                continue;
            };
            let Ok(meta) = tokio::fs::metadata(&path).await else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > 20 * 1024 * 1024 {
                continue;
            }
            let result = query("INSERT OR IGNORE INTO account_file_uploads(artifact_id,manifest_id,bytes,modified,source_kind,source_path,source_format) VALUES(?,?,?,?,'assistant',?,?)")
                .bind(cursor.as_str()).bind(uuid::Uuid::new_v4().to_string()).bind(meta.len() as i64).bind(modified(&meta)?).bind(name).bind(row.get::<String,_>("format")).execute(pool).await?;
            staged += result.rows_affected() as usize;
        }
        // Staged rows are already durable. A suspension can repeat at most
        // this page, while a completed scan always resumes after its last id.
        save_assistant_scan_cursor(pool, &cursor).await?;
    }
    Ok(())
}
async fn save_assistant_scan_cursor(pool: &SqlitePool, cursor: &str) -> Result<(), AppError> {
    query("UPDATE assistant_reference_progress SET upload_cursor=? WHERE id=1")
        .bind(cursor)
        .execute(pool)
        .await?;
    Ok(())
}

// Metadata can outlive the owning assistant. Skip such work without deleting
// its transfer state: a later synced snapshot can make it relevant again.
// A project's files ride this lane too (ADR-0085): same directory, same kind.
const ASSISTANT_OWNERS: &str = "WITH assistant_owners AS (SELECT id FROM assistant_references UNION SELECT id FROM project_files UNION SELECT json_extract(j.value,'$.id') AS id FROM assistant_conversations c,json_each(c.snapshot_json,'$.references') j)";
const ASSISTANT_UPLOAD_ELIGIBLE: &str =
    "(u.source_kind<>'assistant' OR u.artifact_id IN (SELECT id FROM assistant_owners))";
const ASSISTANT_DOWNLOAD_ELIGIBLE: &str = "(m.source_kind<>'assistant' OR (m.artifact_id IN (SELECT id FROM assistant_owners) AND NOT EXISTS(SELECT 1 FROM account_file_uploads u WHERE u.artifact_id=m.artifact_id)))";

/// Retained orphan transfer rows may become useful when metadata arrives, but
/// must not report waiting work or trigger a sign-out warning in the meantime.
/// Keep the existing audio/studio count semantics; assistant rows use exactly
/// the ownership and upload-suppression predicates used by their selectors.
pub(super) async fn pending_transfers(pool: &SqlitePool) -> Result<i64, AppError> {
    Ok(query(sqlx::sql_str::AssertSqlSafe(format!("{ASSISTANT_OWNERS} SELECT (SELECT count(*) FROM account_file_uploads u WHERE u.completed=0 AND {ASSISTANT_UPLOAD_ELIGIBLE})+(SELECT count(*) FROM account_file_downloads d LEFT JOIN account_file_manifests m ON m.id=d.manifest_id WHERE d.completed=0 AND (m.source_kind IS NULL OR {ASSISTANT_DOWNLOAD_ELIGIBLE})) AS n")))
        .fetch_one(pool).await?.get("n"))
}

/// Whether the lane has anything to do: a recording not yet staged, a chunk
/// to send or fetch, a file to remove. Read by the tick that wakes the
/// driver, so it costs four indexed queries and no network.
pub(super) async fn has_work(pool: &SqlitePool, sending: bool) -> Result<bool, AppError> {
    if query("SELECT 1 FROM account_sync_removed_files WHERE lane<>'hermes-session' LIMIT 1")
        .fetch_optional(pool)
        .await?
        .is_some()
    {
        return Ok(true);
    }
    if sending
        && storage::sending(pool, "audio").await?
        && query("SELECT 1 FROM audio_artifacts a WHERE a.path<>'' AND a.status='valid' AND a.purged_at IS NULL AND NOT EXISTS(SELECT 1 FROM account_file_uploads u WHERE u.artifact_id=a.id) AND NOT EXISTS(SELECT 1 FROM account_file_manifests m WHERE m.artifact_id=a.id) AND NOT EXISTS(SELECT 1 FROM account_sync_issues i WHERE i.lane='upload' AND i.item_id=a.id) LIMIT 1")
            .fetch_optional(pool)
            .await?
            .is_some()
    {
        return Ok(true);
    }
    Ok((sending && next_upload(pool).await?.is_some()) || next_download(pool).await?.is_some())
}

/// Bytes still to move in either direction, for the status line.
pub(super) async fn pending_bytes(pool: &SqlitePool) -> Result<i64, AppError> {
    Ok(query("SELECT COALESCE((SELECT SUM(MAX(bytes-next_offset,0)) FROM account_file_uploads WHERE completed=0),0)+COALESCE((SELECT SUM(MAX(m.bytes-MIN(COALESCE(d.next_chunk,0)*1048576,m.bytes),0)) FROM account_file_manifests m LEFT JOIN account_file_downloads d ON d.manifest_id=m.id LEFT JOIN audio_artifacts a ON a.id=m.artifact_id WHERE COALESCE(d.completed,0)=0 AND ((m.source_kind='audio' AND a.path='') OR (m.source_kind IN ('studio','assistant','note') AND NOT EXISTS(SELECT 1 FROM account_file_uploads u WHERE u.artifact_id=m.artifact_id)))),0) AS n")
        .fetch_one(pool)
        .await?
        .get::<i64, _>("n"))
}

async fn next_upload(pool: &SqlitePool) -> Result<Option<sqlx_sqlite::SqliteRow>, AppError> {
    Ok(query(sqlx::sql_str::AssertSqlSafe(format!("{ASSISTANT_OWNERS} SELECT u.*,COALESCE(a.path,u.source_path) AS path,COALESCE(a.format,u.source_format) AS format FROM account_file_uploads u LEFT JOIN audio_artifacts a ON a.id=u.artifact_id WHERE u.completed=0 AND (a.id IS NOT NULL OR u.source_kind IN ('studio','assistant','note')) AND {ASSISTANT_UPLOAD_ELIGIBLE} AND NOT EXISTS(SELECT 1 FROM account_sync_issues i WHERE i.lane='upload' AND i.item_id=u.artifact_id) ORDER BY u.rowid LIMIT 1")))
        .fetch_optional(pool).await?)
}
async fn next_download(pool: &SqlitePool) -> Result<Option<sqlx_sqlite::SqliteRow>, AppError> {
    Ok(query(sqlx::sql_str::AssertSqlSafe(format!("{ASSISTANT_OWNERS} SELECT m.*,COALESCE(d.next_chunk,0) AS next_chunk FROM account_file_manifests m LEFT JOIN audio_artifacts a ON a.id=m.artifact_id LEFT JOIN account_file_downloads d ON d.manifest_id=m.id WHERE ((m.source_kind='audio' AND a.path='') OR (m.source_kind IN ('studio','assistant','note') AND NOT EXISTS(SELECT 1 FROM account_file_uploads u WHERE u.artifact_id=m.artifact_id))) AND COALESCE(d.completed,0)=0 AND {ASSISTANT_DOWNLOAD_ELIGIBLE} AND NOT EXISTS(SELECT 1 FROM account_sync_issues i WHERE i.lane='download' AND i.item_id=m.id) ORDER BY (m.source_kind='audio') DESC,m.created_at DESC,m.rowid DESC LIMIT 1")))
        .fetch_optional(pool).await?)
}

pub(super) async fn upload_one(
    pool: &SqlitePool,
    s: &Session,
    key: &[u8; 32],
    paths: &AppPaths,
    gallery: &std::path::Path,
) -> Result<(), AppError> {
    let Some(row) = next_upload(pool).await? else {
        return Ok(());
    };
    let artifact: String = row.get("artifact_id");
    let source_kind: String = row.get("source_kind");
    let raw: String = row.get("path");
    let path = if source_kind == "assistant" {
        crate::assistants::reference_file(&paths.data_dir.join("assistant-references"), &raw)?
    } else if source_kind == "studio" {
        let file = std::path::Path::new(&raw);
        if file.components().count() != 1 {
            return Err(file_error());
        }
        let path = super::studio::folder(gallery, &row.get::<String, _>("format"))
            .join(file)
            .canonicalize()
            .map_err(|_| file_error())?;
        if !path.starts_with(gallery.canonicalize().map_err(|_| file_error())?) {
            return Err(file_error());
        }
        path
    } else if source_kind == "note" {
        // An image of a note: a name the app wrote, in its one folder.
        if !crate::note_assets::is_valid_id(&raw) {
            return Err(file_error());
        }
        paths.data_dir.join(crate::note_assets::DIR).join(&raw)
    } else {
        paths
            .contained_recording_file(raw)
            .map_err(|_| file_error())?
    };
    let meta = tokio::fs::metadata(&path).await.map_err(|_| file_error())?;
    let total: i64 = row.get("bytes");
    let offset: i64 = row.get("next_offset");
    if total < 0
        || offset < 0
        || offset > total
        || meta.len() != total as u64
        || modified(&meta)? != row.get::<String, _>("modified")
    {
        return Err(error("sync_file_changed"));
    }
    let pending: Option<String> = row.get("pending_blob_id");
    let mut chunks: Vec<Chunk> =
        serde_json::from_str(&row.get::<String, _>("chunks_json")).map_err(|_| file_error())?;
    // The envelope is chosen once, before the first chunk, and kept: a file
    // is never half text, half binary. Binary once every app reads it
    // (ADR-0110), with chunk ids derived from the manifest.
    let mut envelope: i64 = row.get("envelope");
    // A recording never: its compact form goes through `compaction`, and a
    // derived chunk id is what marks a file as compact.
    if offset == 0
        && pending.is_none()
        && chunks.is_empty()
        && source_kind != "audio"
        && storage::format_v2(pool).await?
    {
        envelope = 2;
        query("UPDATE account_file_uploads SET envelope=2 WHERE artifact_id=?")
            .bind(&artifact)
            .execute(pool)
            .await?;
    }
    // The gate closed under a binary upload (an older app joined): it starts
    // over in the envelope every app reads, and what it sent is released.
    if envelope == 2 && !storage::format_v2(pool).await? {
        let mut tx = pool.begin().await?;
        for blob_id in chunks.iter().map(|c| c.id.clone()) {
            query("INSERT OR IGNORE INTO account_blob_releases(blob_id,reason,not_before) VALUES(?,'restarted upload',?)")
                .bind(blob_id)
                .bind(storage::now() + 3600)
                .execute(&mut *tx)
                .await?;
        }
        query("UPDATE account_file_uploads SET manifest_id=?,next_offset=0,chunks_json='[]',pending_blob_id=NULL,pending_ciphertext=NULL,pending_bytes=NULL,pending_digest=NULL,envelope=1 WHERE artifact_id=?")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&artifact)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(());
    }
    let (id, ciphertext, size, hash) = if let Some(id) = pending {
        (
            id,
            if envelope == 2 {
                row.get::<Vec<u8>, _>("pending_ciphertext")
            } else {
                row.get::<String, _>("pending_ciphertext").into_bytes()
            },
            row.get::<i64, _>("pending_bytes"),
            row.get::<String, _>("pending_digest"),
        )
    } else {
        let mut file = tokio::fs::File::open(&path)
            .await
            .map_err(|_| file_error())?;
        file.seek(std::io::SeekFrom::Start(offset as u64))
            .await
            .map_err(|_| file_error())?;
        let mut clear = Zeroizing::new(vec![0; CHUNK_BYTES.min((total - offset) as usize)]);
        file.read_exact(&mut clear)
            .await
            .map_err(|_| file_error())?;
        let hash = digest(&clear);
        let size = clear.len() as i64;
        let (id, ciphertext) = if envelope == 2 {
            let id =
                super::compaction::chunk_id(&row.get::<String, _>("manifest_id"), chunks.len());
            let sealed = crypto::seal_binary(key, &blob_aad(s, &id), &clear)?;
            query("UPDATE account_file_uploads SET pending_blob_id=?,pending_ciphertext=?,pending_bytes=?,pending_digest=? WHERE artifact_id=?").bind(&id).bind(&sealed).bind(size).bind(&hash).bind(&artifact).execute(pool).await?;
            (id, sealed)
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            let sealed = crypto::seal(key, &blob_aad(s, &id), &clear)?;
            query("UPDATE account_file_uploads SET pending_blob_id=?,pending_ciphertext=?,pending_bytes=?,pending_digest=? WHERE artifact_id=?").bind(&id).bind(&sealed).bind(size).bind(&hash).bind(&artifact).execute(pool).await?;
            (id, sealed.into_bytes())
        };
        (id, ciphertext, size, hash)
    };
    put_chunk(s, &id, ciphertext).await?;
    chunks.push(Chunk {
        id,
        bytes: size as u64,
        sha256: hash,
    });
    let chunks_json = serde_json::to_string(&chunks).map_err(|_| file_error())?;
    let mut tx = pool.begin().await?;
    let advanced = query("UPDATE account_file_uploads SET next_offset=?,chunks_json=?,pending_blob_id=NULL,pending_ciphertext=NULL,pending_bytes=NULL,pending_digest=NULL,completed=? WHERE artifact_id=?").bind(offset+size).bind(&chunks_json).bind(offset+size==total).bind(&artifact).execute(&mut *tx).await?.rows_affected();
    // The upload row can vanish mid-upload: the file was deleted and its
    // record tombstoned. A manifest written then would describe a file no
    // device holds, and park forever on every other one.
    if advanced == 1 && offset + size == total {
        query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,?,?,?,?,?)").bind(row.get::<String,_>("manifest_id")).bind(&artifact).bind(total).bind(row.get::<String,_>("format")).bind(&chunks_json).bind(chrono::Utc::now().to_rfc3339()).bind(&source_kind).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
fn manifest_chunks(raw: &str, total: i64) -> Result<Vec<Chunk>, AppError> {
    if total <= 0 || total as u64 > MAX_FILE_BYTES {
        return Err(error("sync_blob_invalid"));
    }
    let chunks: Vec<Chunk> = serde_json::from_str(raw).map_err(|_| error("sync_blob_invalid"))?;
    if chunks.is_empty() || chunks.len() > 2048 {
        return Err(error("sync_blob_invalid"));
    }
    let mut ids = std::collections::HashSet::new();
    let mut bytes = 0_u64;
    for c in &chunks {
        if uuid::Uuid::parse_str(&c.id).is_err()
            || !ids.insert(&c.id)
            || c.bytes == 0
            || c.bytes > CHUNK_BYTES as u64
            || c.sha256.len() != 43
        {
            return Err(error("sync_blob_invalid"));
        }
        bytes = bytes
            .checked_add(c.bytes)
            .ok_or_else(|| error("sync_blob_invalid"))?;
    }
    if bytes != total as u64 {
        return Err(error("sync_blob_invalid"));
    }
    Ok(chunks)
}
pub(super) async fn download_one(
    pool: &SqlitePool,
    s: &Session,
    key: &[u8; 32],
    root: &std::path::Path,
    gallery: &std::path::Path,
) -> Result<(), AppError> {
    let Some(row) = next_download(pool).await? else {
        return Ok(());
    };
    let id: String = row.get("id");
    uuid::Uuid::parse_str(&id).map_err(|_| file_error())?;
    let chunks = manifest_chunks(&row.get::<String, _>("chunks_json"), row.get("bytes"))?;
    let current: i64 = row.get("next_chunk");
    if current < 0 || current as usize >= chunks.len() {
        return Err(error("sync_blob_invalid"));
    }
    // A Studio file this device already holds, under a manifest that was
    // replaced by its compact copy (ADR-0110): the bytes are the same, so
    // nothing is fetched twice.
    if current == 0 && row.get::<String, _>("source_kind") == "studio" {
        let format: String = row.get("format");
        let artifact: String = row.get("artifact_id");
        if let Ok(extension) = super::studio::extension(&format) {
            let held =
                super::studio::folder(gallery, &format).join(format!("{artifact}.{extension}"));
            if tokio::fs::metadata(&held)
                .await
                .is_ok_and(|m| m.len() == row.get::<i64, _>("bytes") as u64)
            {
                query("INSERT INTO account_file_downloads(manifest_id,next_chunk,completed) VALUES(?,?,1) ON CONFLICT(manifest_id) DO UPDATE SET next_chunk=excluded.next_chunk,completed=1")
                    .bind(&id)
                    .bind(chunks.len() as i64)
                    .execute(pool)
                    .await?;
                return Ok(());
            }
        }
    }
    // An image of a note this device already holds: imported here too, or
    // put back in the account under a new record. Its name is its bytes.
    if current == 0 && row.get::<String, _>("source_kind") == "note" {
        let artifact: String = row.get("artifact_id");
        if let Some(held) = super::note_assets::file_of(pool, root, &artifact).await? {
            if tokio::fs::metadata(&held)
                .await
                .is_ok_and(|m| m.len() == row.get::<i64, _>("bytes") as u64)
            {
                query("INSERT INTO account_file_downloads(manifest_id,next_chunk,completed) VALUES(?,?,1) ON CONFLICT(manifest_id) DO UPDATE SET next_chunk=excluded.next_chunk,completed=1")
                    .bind(&id)
                    .bind(chunks.len() as i64)
                    .execute(pool)
                    .await?;
                return Ok(());
            }
        }
    }
    // Two chunks in flight (ADR-0109): the second is fetched while the first
    // travels, and written only when the first was good, so progress stays
    // contiguous. Not more: the service holds a request slot for the whole
    // of a chunk's object-storage read, and a phone and a desktop share them.
    let chunk = &chunks[current as usize];
    let following = chunks.get(current as usize + 1);
    let (first, second) = tokio::join!(blob(s, &chunk.id, None), async {
        match following {
            Some(next) => blob(s, &next.id, None).await.ok(),
            None => None,
        }
    });
    let open = |piece: &Chunk, encrypted: Vec<u8>| -> Result<Zeroizing<Vec<u8>>, AppError> {
        let clear = crypto::open_chunk(key, &blob_aad(s, &piece.id), &encrypted)?;
        if clear.len() as u64 != piece.bytes || digest(&clear) != piece.sha256 {
            return Err(error("sync_blob_invalid"));
        }
        Ok(clear)
    };
    let clear = open(chunk, first?)?;
    let second = match (following, second) {
        (Some(next), Some(encrypted)) => open(next, encrypted).ok(),
        _ => None,
    };
    let studio = row.get::<String, _>("source_kind") == "studio";
    let assistant = row.get::<String, _>("source_kind") == "assistant";
    let note = row.get::<String, _>("source_kind") == "note";
    if assistant && row.get::<i64, _>("bytes") > 20 * 1024 * 1024 {
        return Err(file_error());
    }
    if note && row.get::<i64, _>("bytes") as u64 > crate::note_assets::MAX_BYTES {
        return Err(file_error());
    }
    let dir = if assistant {
        root.join("assistant-references")
    } else if note {
        root.join(crate::note_assets::DIR)
    } else if studio {
        // An Office file goes back in the documents folder (ADR-0090).
        super::studio::folder(gallery, &row.get::<String, _>("format"))
    } else {
        root.join("recordings").join("synced")
    };
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|_| file_error())?;
    // No remote path or extension is ever accepted. The container remains
    // sniffable by the existing audio decoder regardless of the .audio suffix.
    let artifact: String = row.get("artifact_id");
    uuid::Uuid::parse_str(&artifact).map_err(|_| file_error())?;
    let extension = if assistant {
        crate::assistants::reference_extension(&row.get::<String, _>("format"))?.to_owned()
    } else if note {
        // The name below carries its own extension.
        String::new()
    } else if studio {
        super::studio::extension(&row.get::<String, _>("format"))?
    } else {
        "audio".into()
    };
    let target = if assistant {
        let reference = query("SELECT file_name FROM assistant_references WHERE id=? UNION SELECT json_extract(j.value,'$.file_name') FROM assistant_conversations c,json_each(c.snapshot_json,'$.references') j WHERE json_extract(j.value,'$.id')=? UNION SELECT file_name FROM project_files WHERE id=? LIMIT 1")
            .bind(&artifact)
            .bind(&artifact)
            .bind(&artifact)
            .fetch_optional(pool)
            .await?
            .ok_or_else(file_error)?;
        let file_name = reference
            .get::<Option<String>, _>("file_name")
            .ok_or_else(file_error)?;
        crate::assistants::reference_file(&dir, &file_name)?
    } else if note {
        super::note_assets::file_of(pool, root, &artifact)
            .await?
            .ok_or_else(file_error)?
    } else {
        dir.join(format!(
            "{}.{extension}",
            if studio { &artifact } else { &id }
        ))
    };
    let staging = root.join("account-sync-staging");
    tokio::fs::create_dir_all(&staging)
        .await
        .map_err(|_| file_error())?;
    let partial = staging.join(format!("{id}.part"));
    ensure_contained(&staging, &partial)?;
    ensure_contained(&dir, &target)?;
    let offset: u64 = chunks[..current as usize].iter().map(|c| c.bytes).sum();
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&partial)
        .await
        .map_err(|_| file_error())?;
    let len = file.metadata().await.map_err(|_| file_error())?.len();
    if len < offset {
        query("UPDATE account_file_downloads SET next_chunk=0 WHERE manifest_id=?")
            .bind(&id)
            .execute(pool)
            .await?;
        return Ok(());
    }
    file.set_len(offset).await.map_err(|_| file_error())?;
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|_| file_error())?;
    file.write_all(&clear).await.map_err(|_| file_error())?;
    let mut advanced = 1;
    if let Some(second) = &second {
        file.write_all(second).await.map_err(|_| file_error())?;
        advanced = 2;
    }
    file.sync_all().await.map_err(|_| file_error())?;
    drop(file);
    let current = current + advanced - 1;
    let done = current as usize + 1 == chunks.len();
    if done {
        tokio::fs::rename(&partial, &target)
            .await
            .map_err(|_| file_error())?;
    }
    let mut tx = pool.begin().await?;
    query("INSERT INTO account_file_downloads(manifest_id,next_chunk,completed) VALUES(?,?,?) ON CONFLICT(manifest_id) DO UPDATE SET next_chunk=excluded.next_chunk,completed=excluded.completed").bind(&id).bind(current+1).bind(done).execute(&mut *tx).await?;
    if done {
        query("UPDATE account_sync_control SET applying=1 WHERE id=1")
            .execute(&mut *tx)
            .await?;
        query("UPDATE audio_artifacts SET path=? WHERE id=? AND path=''")
            .bind(target.to_string_lossy().as_ref())
            .bind(row.get::<String, _>("artifact_id"))
            .execute(&mut *tx)
            .await?;
        query("UPDATE account_sync_control SET applying=0 WHERE id=1")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    // A picture from another device arrives without its poster (posters stay
    // where they were made). Made here, off the webview, one at a time, so a
    // gallery that just received hundreds does not decode them all in the
    // page the moment it opens. Detached and best-effort: a poster lost to a
    // suspension is made on demand by the tile that finds none.
    if done && studio && crate::carpe_diem::posters::is_picture(&target.to_string_lossy()) {
        let (pool, gallery) = (pool.clone(), gallery.to_path_buf());
        let name = target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        tauri::async_runtime::spawn(async move {
            if let Err(failure) =
                crate::carpe_diem::posters::file_poster(&pool, &gallery, &name).await
            {
                tracing::debug!(code=%failure.code, "synchronized picture poster deferred");
            }
        });
    }
    Ok(())
}
fn ensure_contained(dir: &std::path::Path, path: &PathBuf) -> Result<(), AppError> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(file_error());
    }
    if path.parent() != Some(dir) {
        return Err(file_error());
    }
    Ok(())
}
/// Runtime sessions of chats deleted elsewhere, still to be forgotten by the
/// desktop workspace (ADR-0108).
pub(super) async fn hermes_sessions_removed(pool: &SqlitePool) -> Result<Vec<String>, AppError> {
    Ok(query("SELECT path FROM account_sync_removed_files WHERE lane='hermes-session' ORDER BY id LIMIT 50")
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| row.get::<String, _>("path"))
        .collect())
}
pub(super) async fn hermes_session_forgotten(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<(), AppError> {
    query("DELETE FROM account_sync_removed_files WHERE lane='hermes-session' AND path=?")
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn blocked_file_transfer_does_not_hold_up_other_files() {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        for id in ["missing", "available"] {
            query("INSERT INTO account_file_uploads(artifact_id,manifest_id,bytes,modified,source_kind,source_path,source_format) VALUES(?,?,1,'now','studio','file.mp4','mp4')")
                .bind(id).bind(format!("manifest-{id}")).execute(&pool).await.unwrap();
        }
        sync::record_issue(&pool, "upload", "missing", "sync_file_unavailable")
            .await
            .unwrap();
        let next = next_upload(&pool).await.unwrap().unwrap();
        assert_eq!(next.get::<String, _>("artifact_id"), "available");
        sync::retry_issues(&pool).await.unwrap();
        let next = next_upload(&pool).await.unwrap().unwrap();
        assert_eq!(next.get::<String, _>("artifact_id"), "missing");
    }

    #[tokio::test]
    async fn missing_assistant_files_do_not_starve_later_uploads() {
        let directory = tempfile::tempdir().unwrap();
        let options = sqlx_sqlite::SqliteConnectOptions::new()
            .filename(directory.path().join("sync.sqlite"))
            .create_if_missing(true);
        let mut pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        query("INSERT INTO assistants(id,name,created_at,updated_at) VALUES('reader','Reader','now','now')")
            .execute(&pool).await.unwrap();
        let mut delayed = String::new();
        for index in 0..=ASSISTANT_SCAN_LIMIT {
            let name = format!("{}.txt", uuid::Uuid::new_v4());
            if index == 0 {
                delayed = name.clone();
            }
            query("INSERT INTO assistant_references(id,assistant_id,name,format,file_name,created_at,updated_at) VALUES(?,'reader','Remote','txt',?,'now','now')")
                .bind(format!("remote-{index:04}")).bind(name).execute(&pool).await.unwrap();
        }
        for index in 0..25 {
            let name = format!("{}.txt", uuid::Uuid::new_v4());
            std::fs::write(directory.path().join(&name), "Local reference").unwrap();
            query("INSERT INTO assistant_references(id,assistant_id,name,format,file_name,created_at,updated_at) VALUES(?,'reader','Local','txt',?,'now','now')")
                .bind(format!("z-local-{index:04}")).bind(name).execute(&pool).await.unwrap();
        }
        // Deleted profiles can still own a file through their saved chat.
        let name = format!("{}.txt", uuid::Uuid::new_v4());
        std::fs::write(directory.path().join(&name), "Saved chat reference").unwrap();
        query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at) VALUES('chat','Chat','Hello','completed','custom_assistant','now','now')")
            .execute(&pool).await.unwrap();
        query("INSERT INTO assistant_conversations(task_id,assistant_id,snapshot_json,created_at) VALUES('chat','deleted',?,'now')")
            .bind(json!({"references":[{"id":"z-snapshot","file_name":name,"format":"txt"}]}).to_string())
            .execute(&pool).await.unwrap();
        for expected in [0_i64, 20, 26] {
            stage_assistant_files(&pool, directory.path())
                .await
                .unwrap();
            let count: i64 = query("SELECT count(*) AS count FROM account_file_uploads")
                .fetch_one(&pool)
                .await
                .unwrap()
                .get("count");
            assert_eq!(count, expected);
            // A cold launch owns no Rust cursor or connection from the last pass.
            pool.close().await;
            pool = sqlx_sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options.clone())
                .await
                .unwrap();
            crate::db::migrations::run_migrations(&pool).await.unwrap();
        }
        let cursor: String =
            query("SELECT upload_cursor FROM assistant_reference_progress WHERE id=1")
                .fetch_one(&pool)
                .await
                .unwrap()
                .get("upload_cursor");
        assert!(cursor.is_empty());
        std::fs::write(directory.path().join(delayed), "Arrived after metadata").unwrap();
        stage_assistant_files(&pool, directory.path())
            .await
            .unwrap();
        let row=query("SELECT source_kind,source_path,bytes FROM account_file_uploads WHERE artifact_id='remote-0000'")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(row.get::<String, _>("source_kind"), "assistant");
        assert_eq!(row.get::<i64, _>("bytes"), 22);
        // Subsequent scans retain the same durable staging rows, never duplicates.
        for _ in 0..3 {
            stage_assistant_files(&pool, directory.path())
                .await
                .unwrap();
        }
        let count: i64 = query("SELECT count(*) AS count FROM account_file_uploads")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("count");
        assert_eq!(count, 27);
        pool.close().await;
    }

    #[tokio::test]
    async fn transfer_selection_skips_deleted_assistant_owners_without_losing_pending_metadata() {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        query("INSERT INTO assistants(id,name,created_at,updated_at) VALUES('reader','Reader','now','now')")
            .execute(&pool).await.unwrap();
        for id in ["deleted", "live"] {
            query("INSERT INTO assistant_references(id,assistant_id,name,format,file_name,created_at,updated_at) VALUES(?,'reader','Reference','txt','missing.txt','now','now')")
                .bind(id).execute(&pool).await.unwrap();
        }
        query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at) VALUES('chat','Chat','Hello','completed','custom_assistant','now','now')")
            .execute(&pool).await.unwrap();
        query("INSERT INTO assistant_conversations(task_id,assistant_id,snapshot_json,created_at) VALUES('chat','reader',?,'now')")
            .bind(json!({"references":[{"id":"snapshot","file_name":"missing.txt","format":"txt"}]}).to_string())
            .execute(&pool).await.unwrap();
        for id in ["deleted", "live", "snapshot", "studio"] {
            let kind = if id == "studio" {
                "studio"
            } else {
                "assistant"
            };
            query("INSERT INTO account_file_uploads(artifact_id,manifest_id,bytes,modified,source_kind,source_path,source_format) VALUES(?,?,1,'now',?,'missing.txt','txt')")
                .bind(id).bind(format!("manifest-{id}")).bind(kind).execute(&pool).await.unwrap();
        }
        query("DELETE FROM assistant_references WHERE id='deleted'")
            .execute(&pool)
            .await
            .unwrap();
        for id in ["live", "snapshot", "studio"] {
            let row = next_upload(&pool).await.unwrap().unwrap();
            assert_eq!(row.get::<String, _>("artifact_id"), id);
            query("UPDATE account_file_uploads SET completed=1 WHERE artifact_id=?")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        assert!(next_upload(&pool).await.unwrap().is_none());
        query("DELETE FROM account_file_uploads")
            .execute(&pool)
            .await
            .unwrap();
        for id in ["deleted", "live", "snapshot", "studio"] {
            let kind = if id == "studio" {
                "studio"
            } else {
                "assistant"
            };
            query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,1,'txt','[]','now',?)")
                .bind(format!("manifest-{id}")).bind(id).bind(kind).execute(&pool).await.unwrap();
        }
        // Newest first: the file a person just made is the one they want on
        // the other device.
        for id in ["studio", "snapshot", "live"] {
            let row = next_download(&pool).await.unwrap().unwrap();
            assert_eq!(row.get::<String, _>("artifact_id"), id);
            query("DELETE FROM account_file_manifests WHERE artifact_id=?")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        assert!(next_download(&pool).await.unwrap().is_none());
        // Metadata arriving after the manifest re-enables its existing row.
        query("INSERT INTO assistant_references(id,assistant_id,name,format,file_name,created_at,updated_at) VALUES('deleted','reader','Returned','txt','missing.txt','now','now')")
            .execute(&pool).await.unwrap();
        assert_eq!(
            next_download(&pool)
                .await
                .unwrap()
                .unwrap()
                .get::<String, _>("artifact_id"),
            "deleted"
        );
    }

    #[tokio::test]
    async fn pending_counts_only_eligible_assistant_transfers_and_preserves_other_kinds() {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        query("INSERT INTO assistants(id,name,created_at,updated_at) VALUES('reader','Reader','now','now')")
            .execute(&pool).await.unwrap();
        for id in ["up-live", "down-live"] {
            query("INSERT INTO assistant_references(id,assistant_id,name,format,file_name,created_at,updated_at) VALUES(?,'reader','Reference','txt','missing.txt','now','now')")
                .bind(id).execute(&pool).await.unwrap();
        }
        query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at) VALUES('chat','Chat','Hello','completed','custom_assistant','now','now')")
            .execute(&pool).await.unwrap();
        query("INSERT INTO assistant_conversations(task_id,assistant_id,snapshot_json,created_at) VALUES('chat','reader',?,'now')")
            .bind(json!({"references":[{"id":"up-snapshot"},{"id":"down-snapshot"}]}).to_string())
            .execute(&pool).await.unwrap();
        for kind in ["orphan", "live", "snapshot", "audio", "studio"] {
            let source = if matches!(kind, "audio" | "studio") {
                kind
            } else {
                "assistant"
            };
            query("INSERT INTO account_file_uploads(artifact_id,manifest_id,bytes,modified,source_kind) VALUES(?,?,1,'now',?)")
                .bind(format!("up-{kind}")).bind(format!("upload-{kind}")).bind(source).execute(&pool).await.unwrap();
            query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,1,'txt','[]','now',?)")
                .bind(format!("download-{kind}")).bind(format!("down-{kind}")).bind(source).execute(&pool).await.unwrap();
            query("INSERT INTO account_file_downloads(manifest_id) VALUES(?)")
                .bind(format!("download-{kind}"))
                .execute(&pool)
                .await
                .unwrap();
        }
        // A duplicate download suppressed by its upload is not eligible work.
        query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES('duplicate','up-live',1,'txt','[]','now','assistant')")
            .execute(&pool).await.unwrap();
        query("INSERT INTO account_file_downloads(manifest_id) VALUES('duplicate')")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(pending_transfers(&pool).await.unwrap(), 8);
        // No files exist locally. Arrival of ownership metadata alone makes
        // the retained assistant work count again, as it does for selection.
        for id in ["up-orphan", "down-orphan"] {
            query("INSERT INTO assistant_references(id,assistant_id,name,format,file_name,created_at,updated_at) VALUES(?,'reader','Arrived','txt','missing.txt','now','now')")
                .bind(id).execute(&pool).await.unwrap();
        }
        assert_eq!(pending_transfers(&pool).await.unwrap(), 10);
        query("DELETE FROM assistant_references WHERE id IN ('up-live','down-live')")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(pending_transfers(&pool).await.unwrap(), 8);
        query("UPDATE account_file_uploads SET completed=1")
            .execute(&pool)
            .await
            .unwrap();
        query("UPDATE account_file_downloads SET completed=1")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(pending_transfers(&pool).await.unwrap(), 0);
    }

    #[test]
    fn manifest_rejects_amplification_duplicate_ids_and_false_lengths() {
        let id = uuid::Uuid::new_v4().to_string();
        let c = json!({"id":id,"bytes":10,"sha256":crypto::encode(&[0;32])});
        assert!(manifest_chunks(&json!([c]).to_string(), 10).is_ok());
        assert!(manifest_chunks(&json!([c, c]).to_string(), 20).is_err());
        assert!(manifest_chunks(&json!([c]).to_string(), 11).is_err());
        assert!(manifest_chunks("[]", 10).is_err());
    }
}
