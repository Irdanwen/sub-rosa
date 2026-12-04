//! Images of a note (ADR-0171).
//!
//! A note cites a picture as `note-asset:<id>` in its markdown, and the id is
//! all the note stores: a UUID derived from the picture's bytes, a dot and
//! its extension. The file sits in `$APPDATA/note-assets/<id>`. Three things
//! follow from that, and they are the reason for the shape:
//!
//! - **Nothing absolute is ever written down.** iOS moves the app's container
//!   on a reinstall, so a stored path is a broken picture waiting to happen.
//!   An id is resolved against the data folder every time it is read.
//! - **The same picture is one file.** Pasting it twice, in two notes, or on
//!   two devices gives the same id, so nothing is copied twice and two
//!   devices that imported it apart agree on its name.
//! - **The notes say what is in use.** There is no reference count to drift:
//!   a picture is kept for as long as a note on this device cites it, and the
//!   markdown is read to find out. A note in "Recently deleted" is no longer
//!   on the device (its last revision is sealed in the journal), so an
//!   uncited picture waits longer than that list keeps anything: restored
//!   from there, a note finds its pictures where it left them.
//!
//! The webview reads a picture through the `subrosa-media:` scheme
//! (`/note-asset/<id>`), which the CSP already allows and which serves
//! nothing but a well-formed id from this one folder. The account carries the
//! bytes through its encrypted file lane (`account::note_assets`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{query::query, row::Row};
use sqlx_sqlite::SqlitePool;
use tauri::{AppHandle, Manager, Runtime};

use crate::domain::types::AppError;

/// The folder under the app data directory.
pub const DIR: &str = "note-assets";

/// The largest picture a note keeps. A photo from a phone is a few
/// megabytes; past this it is a file to attach, not a picture to read.
pub const MAX_BYTES: u64 = 25 * 1024 * 1024;

/// The formats a note shows, by the extension its id carries. Every webview
/// the app runs in draws these four without help.
pub const FORMATS: [&str; 4] = ["png", "jpg", "webp", "gif"];

/// The namespace the ids are derived in. Fixed forever: changing it would
/// give every existing picture a second name.
const NAMESPACE: uuid::Uuid = uuid::Uuid::from_u128(0x6e6f_7465_6173_5365_8074_0000_0000_0171);

/// How long a picture no note cites is kept before it is removed: a day
/// longer than "Recently deleted" lists a note, counted from the deletion,
/// which is never later than the moment this device found the picture
/// uncited. The list reads its notes from sealed journal revisions this pass
/// cannot open, so the guarantee is held by time rather than by reading.
const ORPHAN_GRACE_DAYS: i64 = crate::account::RECENTLY_DELETED_DAYS + 1;

/// A partial write left by a crash is swept after this long.
const STALE_PART_SECONDS: u64 = 24 * 3600;

/// What an import hands back to the editor.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteAsset {
    pub id: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

fn unsupported() -> AppError {
    AppError::new(
        "note_asset_unsupported",
        "This picture cannot go in a note. Use a PNG, JPEG, WebP or GIF image.",
    )
}

fn too_large() -> AppError {
    AppError::new(
        "note_asset_too_large",
        "This picture is larger than 25 MB. Use a smaller one.",
    )
}

fn unavailable() -> AppError {
    AppError::new(
        "note_asset_unavailable",
        "The picture could not be read. Try again.",
    )
}

/// The folder, resolved against the data directory as it is today.
pub fn dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, AppError> {
    app.path()
        .app_data_dir()
        .map(|data| data.join(DIR))
        .map_err(|_| unavailable())
}

/// What the bytes are, read from the bytes, never from a name or a type the
/// caller claims.
pub(crate) fn format_of(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some("png"),
        image::ImageFormat::Jpeg => Some("jpg"),
        image::ImageFormat::WebP => Some("webp"),
        image::ImageFormat::Gif => Some("gif"),
        _ => None,
    }
}

/// The id of a picture: a UUID derived from its SHA-256, and its extension.
pub(crate) fn id_for(bytes: &[u8], format: &str) -> String {
    let digest = Sha256::digest(bytes);
    format!("{}.{format}", uuid::Uuid::new_v5(&NAMESPACE, &digest))
}

/// A name this module could have written: a lowercase hyphenated UUID, a dot,
/// one of [`FORMATS`]. Anything else is refused wherever an id arrives from
/// outside, so it can never climb out of the folder.
pub fn is_valid_id(id: &str) -> bool {
    let Some((stem, extension)) = id.split_once('.') else {
        return false;
    };
    FORMATS.contains(&extension)
        && uuid::Uuid::parse_str(stem).is_ok_and(|uuid| uuid.hyphenated().to_string() == stem)
}

/// Keeps a picture: written once under its id, atomically, and measured.
pub(crate) fn store(dir: &Path, bytes: &[u8]) -> Result<NoteAsset, AppError> {
    if bytes.is_empty() {
        return Err(unavailable());
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }
    let format = format_of(bytes).ok_or_else(unsupported)?;
    let id = id_for(bytes, format);
    std::fs::create_dir_all(dir).map_err(|_| unavailable())?;
    let target = dir.join(&id);
    // Same bytes, same name: a picture already kept is not written again.
    if !target.is_file() {
        let partial = dir.join(format!(".{}.part", uuid::Uuid::new_v4()));
        std::fs::write(&partial, bytes).map_err(|_| unavailable())?;
        std::fs::rename(&partial, &target).map_err(|_| {
            let _ = std::fs::remove_file(&partial);
            unavailable()
        })?;
    }
    let size = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok());
    Ok(NoteAsset {
        id,
        width: size.map(|(width, _)| width),
        height: size.map(|(_, height)| height),
    })
}

/// Every picture a piece of markdown cites, valid ids only.
pub fn cited_in(markdown: &str) -> impl Iterator<Item = &str> {
    markdown
        .match_indices("note-asset:")
        .filter_map(move |(at, prefix)| {
            let rest = &markdown[at + prefix.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
                .unwrap_or(rest.len());
            let id = &rest[..end];
            is_valid_id(id).then_some(id)
        })
}

/// Every picture a note on this device cites. A note in "Recently deleted"
/// is not here to read; [`ORPHAN_GRACE_DAYS`] covers it.
pub(crate) async fn cited(pool: &SqlitePool) -> Result<HashSet<String>, AppError> {
    let rows = query(
        "SELECT generated_content, edited_content FROM notes \
         WHERE generated_content LIKE '%note-asset:%' OR edited_content LIKE '%note-asset:%'",
    )
    .fetch_all(pool)
    .await?;
    let mut ids = HashSet::new();
    for row in rows {
        for column in ["generated_content", "edited_content"] {
            if let Some(body) = row.get::<Option<String>, _>(column) {
                ids.extend(cited_in(&body).map(str::to_owned));
            }
        }
    }
    Ok(ids)
}

/// Whether a note's text may be somewhere this device cannot read yet: a
/// revision parked as a conflict is sealed, so what it cites is unknown, and
/// nothing is removed while one waits.
async fn notes_in_doubt(pool: &SqlitePool) -> Result<bool, AppError> {
    Ok(
        query("SELECT 1 FROM account_sync_conflicts WHERE resolved=0 AND kind='note' LIMIT 1")
            .fetch_optional(pool)
            .await?
            .is_some(),
    )
}

/// Removes the pictures no note has cited for [`ORPHAN_GRACE_DAYS`], and
/// returns how many.
///
/// A picture is first marked when found uncited, and removed only when it is
/// still uncited that long after: a note restored from "Recently deleted", a
/// note on its way from another device, an import whose note was not saved
/// yet, or an undo after a delete all cite it again in that time, and a cited
/// picture loses its mark.
/// Removing it here also takes its record out of the account, which other
/// devices take as "no longer in the account", never as "delete your copy":
/// each device removes a picture only by this same test, against its own
/// notes (`account::sync_deletions`).
pub(crate) async fn collect(
    pool: &SqlitePool,
    dir: &Path,
    now: DateTime<Utc>,
) -> Result<usize, AppError> {
    if notes_in_doubt(pool).await? {
        return Ok(0);
    }
    let cited = cited(pool).await?;
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(_) => return Err(unavailable()),
    };
    let mut present = HashSet::new();
    let mut removed = 0;
    while let Some(entry) = entries.next_entry().await.map_err(|_| unavailable())? {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') && name.ends_with(".part") {
            let stale = entry
                .metadata()
                .await
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age.as_secs() > STALE_PART_SECONDS);
            if stale {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
            continue;
        }
        if !is_valid_id(&name) {
            continue;
        }
        present.insert(name.clone());
        if cited.contains(&name) {
            query("DELETE FROM note_asset_orphans WHERE file_name=?")
                .bind(&name)
                .execute(pool)
                .await?;
            continue;
        }
        let since: Option<String> = query("SELECT since FROM note_asset_orphans WHERE file_name=?")
            .bind(&name)
            .fetch_optional(pool)
            .await?
            .map(|row| row.get("since"));
        let Some(since) = since.and_then(|s| DateTime::parse_from_rfc3339(&s).ok()) else {
            query("INSERT OR REPLACE INTO note_asset_orphans(file_name,since) VALUES(?,?)")
                .bind(&name)
                .bind(now.to_rfc3339())
                .execute(pool)
                .await?;
            continue;
        };
        if now - since.with_timezone(&Utc) < chrono::Duration::days(ORPHAN_GRACE_DAYS) {
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => continue,
        }
        forget(pool, &name).await?;
        removed += 1;
    }
    // A mark whose file is gone (removed above, or never downloaded) marks
    // nothing.
    for row in query("SELECT file_name FROM note_asset_orphans")
        .fetch_all(pool)
        .await?
    {
        let name: String = row.get("file_name");
        if !present.contains(&name) {
            query("DELETE FROM note_asset_orphans WHERE file_name=?")
                .bind(&name)
                .execute(pool)
                .await?;
        }
    }
    Ok(removed)
}

/// Takes a removed picture out of the file lane and out of the account: its
/// records, a pending upload, its manifests and any download of them. Each
/// deletion leaves as a tombstone through the outbox triggers.
pub(crate) async fn forget(pool: &SqlitePool, file_name: &str) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    for statement in [
        "DELETE FROM note_asset_orphans WHERE file_name = ?",
        "DELETE FROM account_file_uploads WHERE artifact_id IN (SELECT id FROM note_assets WHERE file_name = ?)",
        "DELETE FROM account_file_downloads WHERE manifest_id IN (SELECT m.id FROM account_file_manifests m JOIN note_assets n ON n.id = m.artifact_id WHERE n.file_name = ?)",
        "DELETE FROM account_file_manifests WHERE artifact_id IN (SELECT id FROM note_assets WHERE file_name = ?)",
        "DELETE FROM note_assets WHERE file_name = ?",
    ] {
        query(statement).bind(file_name).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

static LAST_COLLECT: AtomicI64 = AtomicI64::new(0);

/// The sweep's turn: at most once an hour, best effort.
pub async fn tick(app: &AppHandle) {
    let now = Utc::now();
    let last = LAST_COLLECT.load(Ordering::Relaxed);
    if now.timestamp() - last < 3600 {
        return;
    }
    LAST_COLLECT.store(now.timestamp(), Ordering::Relaxed);
    let Ok(repos) = crate::commands::repositories(app).await else {
        return;
    };
    let Ok(folder) = dir(app) else {
        return;
    };
    match collect(&repos.pool, &folder, now).await {
        Ok(0) => {}
        Ok(count) => tracing::info!(count, "note pictures no note cites were removed"),
        Err(error) => tracing::debug!(code = %error.code, "note pictures not collected"),
    }
}

async fn store_off_thread(app: &AppHandle, bytes: Vec<u8>) -> Result<NoteAsset, AppError> {
    let folder = dir(app)?;
    tauri::async_runtime::spawn_blocking(move || store(&folder, &bytes))
        .await
        .map_err(|_| unavailable())?
}

/// Picks a picture with the system dialog and keeps it. The path never
/// reaches the webview: the dialog is Rust's, and so is the read.
#[tauri::command]
pub async fn note_asset_pick_file(app: AppHandle) -> Result<Option<NoteAsset>, AppError> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"])
        .pick_file(move |path| {
            let _ = tx.send(path);
        });
    let Some(picked) = rx.await.map_err(|_| unavailable())? else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|_| unavailable())?;
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| unavailable())?;
    if meta.len() > MAX_BYTES {
        return Err(too_large());
    }
    let bytes = tokio::fs::read(&path).await.map_err(|_| unavailable())?;
    store_off_thread(&app, bytes).await.map(Some)
}

/// Keeps a picture pasted or dropped into a note, sent as base64 (a `data:`
/// URL is accepted as it comes off a clipboard).
#[tauri::command]
pub async fn note_asset_import_bytes(app: AppHandle, data: String) -> Result<NoteAsset, AppError> {
    use base64::Engine as _;
    let encoded = data
        .split_once(";base64,")
        .map_or(data.as_str(), |(_, rest)| rest);
    // Base64 is four characters for three bytes: refuse before decoding.
    if encoded.len() as u64 > MAX_BYTES / 3 * 4 + 4 {
        return Err(too_large());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| unavailable())?;
    store_off_thread(&app, bytes).await
}

/// Keeps a copy of a Studio gallery picture. A copy, not a link: deleting it
/// from the gallery must not empty a note.
#[tauri::command]
pub async fn note_asset_import_artifact(
    app: AppHandle,
    file_name: String,
) -> Result<NoteAsset, AppError> {
    let name = crate::carpe_diem::media_protocol::file_name_of(&format!("/{file_name}"))
        .ok_or_else(unsupported)?;
    let path = crate::carpe_diem::media::artifacts_dir(&app)?.join(name);
    let meta = tokio::fs::metadata(&path).await.map_err(|_| {
        AppError::new(
            "note_asset_not_found",
            "That picture is no longer in the gallery.",
        )
    })?;
    if meta.len() > MAX_BYTES {
        return Err(too_large());
    }
    let bytes = tokio::fs::read(&path).await.map_err(|_| unavailable())?;
    store_off_thread(&app, bytes).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest PNG: one transparent pixel.
    const PIXEL_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    async fn pool() -> SqlitePool {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        pool
    }

    async fn note(pool: &SqlitePool, id: &str, body: &str) {
        query("INSERT INTO notes(id,title,edited_content,created_at,updated_at) VALUES(?,'t',?,'now','now')")
            .bind(id)
            .bind(body)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn delete(pool: &SqlitePool, id: &str) {
        let mut tx = pool.begin().await.unwrap();
        crate::db::repositories::delete_note_records(&mut tx, id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    #[test]
    fn a_picture_is_named_by_its_bytes_and_its_format_never_by_a_claim() {
        let dir = tempfile::tempdir().unwrap();
        let first = store(dir.path(), PIXEL_PNG).unwrap();
        assert!(is_valid_id(&first.id), "{}", first.id);
        assert!(first.id.ends_with(".png"));
        assert_eq!((first.width, first.height), (Some(1), Some(1)));
        // The same bytes again: the same name, one file.
        assert_eq!(store(dir.path(), PIXEL_PNG).unwrap().id, first.id);
        let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        // Other bytes: another name.
        let mut other = PIXEL_PNG.to_vec();
        other.extend_from_slice(b"trailing");
        assert_ne!(store(dir.path(), &other).unwrap().id, first.id);
    }

    #[test]
    fn what_is_not_a_picture_the_webview_draws_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for bytes in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..],
            b"%PDF-1.7",
            b"just text",
        ] {
            assert_eq!(
                store(dir.path(), bytes).unwrap_err().code,
                "note_asset_unsupported"
            );
        }
        assert_eq!(
            store(dir.path(), b"").unwrap_err().code,
            "note_asset_unavailable"
        );
        let huge = vec![0u8; MAX_BYTES as usize + 1];
        assert_eq!(
            store(dir.path(), &huge).unwrap_err().code,
            "note_asset_too_large"
        );
    }

    #[test]
    fn only_a_name_this_module_writes_is_an_id() {
        assert!(is_valid_id("3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png"));
        for refused in [
            "3F2B8C1E-7A4D-5E6F-9A0B-1C2D3E4F5A6B.png",
            "3f2b8c1e7a4d5e6f9a0b1c2d3e4f5a6b.png",
            "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.svg",
            "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png.exe",
            "../3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png",
            "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b",
            ".png",
            "",
        ] {
            assert!(!is_valid_id(refused), "{refused}");
        }
    }

    #[test]
    fn the_markdown_says_which_pictures_are_cited() {
        let a = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png";
        let b = "a1b2c3d4-e5f6-5789-8abc-def012345678.jpg";
        let body = format!(
            "![x](note-asset:{a}){{width=60%}}\n\n> ![y](note-asset:{b})\n\nnote-asset:../etc and note-asset:"
        );
        let cited: Vec<_> = cited_in(&body).collect();
        assert_eq!(cited, vec![a, b]);
    }

    #[tokio::test]
    async fn a_picture_a_note_cites_is_never_removed() {
        let pool = pool().await;
        let dir = tempfile::tempdir().unwrap();
        let kept = store(dir.path(), PIXEL_PNG).unwrap().id;
        note(&pool, "n1", &format!("![](note-asset:{kept})")).await;
        let later = Utc::now() + chrono::Duration::days(400);
        for now in [Utc::now(), later] {
            assert_eq!(collect(&pool, dir.path(), now).await.unwrap(), 0);
        }
        assert!(dir.path().join(&kept).is_file());
    }

    /// "Recently deleted" lists a note for thirty days after its deletion,
    /// and restores it from a sealed revision. The pictures it cited outlast
    /// the list, so a restore never finds a hole.
    #[tokio::test]
    async fn a_picture_outlasts_the_recently_deleted_list_of_the_note_that_cited_it() {
        const _: () = assert!(ORPHAN_GRACE_DAYS > crate::account::RECENTLY_DELETED_DAYS);
        let pool = pool().await;
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), PIXEL_PNG).unwrap().id;
        let body = format!("![](note-asset:{id})");
        note(&pool, "n1", &body).await;
        let deleted = Utc::now();
        delete(&pool, "n1").await;
        // Every pass while the note can still be restored keeps the picture.
        for day in [0, 1, 7, 29, crate::account::RECENTLY_DELETED_DAYS] {
            let now = deleted + chrono::Duration::days(day);
            assert_eq!(
                collect(&pool, dir.path(), now).await.unwrap(),
                0,
                "day {day}"
            );
        }
        assert!(dir.path().join(&id).is_file());
        // Restored on the last day: cited again, the mark goes.
        note(&pool, "n1", &body).await;
        let restored = deleted + chrono::Duration::days(crate::account::RECENTLY_DELETED_DAYS);
        collect(&pool, dir.path(), restored).await.unwrap();
        let marks = query("SELECT count(*) AS n FROM note_asset_orphans")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n");
        assert_eq!(marks, 0);
        assert!(dir.path().join(&id).is_file());
    }

    #[tokio::test]
    async fn an_uncited_picture_goes_once_the_grace_is_over() {
        let pool = pool().await;
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), PIXEL_PNG).unwrap().id;
        let start = Utc::now();
        // Found uncited: marked, not removed.
        assert_eq!(collect(&pool, dir.path(), start).await.unwrap(), 0);
        // A day short of the grace, still kept.
        assert_eq!(
            collect(
                &pool,
                dir.path(),
                start + chrono::Duration::days(ORPHAN_GRACE_DAYS - 1)
            )
            .await
            .unwrap(),
            0
        );
        assert!(dir.path().join(&id).is_file());
        // The grace over, gone, and its mark with it.
        assert_eq!(
            collect(
                &pool,
                dir.path(),
                start + chrono::Duration::days(ORPHAN_GRACE_DAYS)
            )
            .await
            .unwrap(),
            1
        );
        assert!(!dir.path().join(&id).exists());
        let marks = query("SELECT count(*) AS n FROM note_asset_orphans")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n");
        assert_eq!(marks, 0);
    }

    #[tokio::test]
    async fn citing_a_picture_again_clears_its_mark() {
        let pool = pool().await;
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), PIXEL_PNG).unwrap().id;
        let start = Utc::now();
        collect(&pool, dir.path(), start).await.unwrap();
        // The undo, or the note arriving from another device.
        note(&pool, "n1", &format!("![](note-asset:{id})")).await;
        collect(&pool, dir.path(), start + chrono::Duration::days(3))
            .await
            .unwrap();
        query("DELETE FROM notes").execute(&pool).await.unwrap();
        // Uncited again: the grace starts over.
        let again = start + chrono::Duration::days(ORPHAN_GRACE_DAYS + 1);
        assert_eq!(collect(&pool, dir.path(), again).await.unwrap(), 0);
        assert!(dir.path().join(&id).is_file());
    }

    #[tokio::test]
    async fn nothing_is_removed_while_a_note_waits_in_a_conflict() {
        let pool = pool().await;
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), PIXEL_PNG).unwrap().id;
        let start = Utc::now();
        collect(&pool, dir.path(), start).await.unwrap();
        query("INSERT INTO account_sync_conflicts(id,object_id,kind,ciphertext,deleted,created_at) VALUES('c','n','note','sealed',0,'now')")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            collect(&pool, dir.path(), start + chrono::Duration::days(400))
                .await
                .unwrap(),
            0
        );
        assert!(dir.path().join(&id).is_file());
    }
}
