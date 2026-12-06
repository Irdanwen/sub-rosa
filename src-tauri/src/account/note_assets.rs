//! Images of a note ride the encrypted file lane (ADR-0171). The service
//! sees an `artifact` object and opaque chunks, as for any other file, so
//! nothing changed on its side.
//!
//! A picture leaves when a note on this device cites it and the account has
//! no record of it yet. The record (`note_assets`) gets a random id each time
//! a device puts the picture in the account: the file is named by its bytes,
//! the record by the act. Taken out on one device and still cited on
//! another, it is simply put back under a new record, rather than fighting
//! the tombstone of the old one.
//!
//! A record deleted elsewhere never deletes the file here
//! (`sync_deletions`): only `crate::note_assets::collect`, which reads this
//! device's own notes, removes a picture.
use super::*;
use std::path::Path;

/// How many pictures one pass registers, like the gallery's inventory.
const PER_PASS: usize = 20;

/// Queues every cited picture the account does not hold yet.
pub(super) async fn inventory(pool: &SqlitePool, dir: &Path) -> Result<(), AppError> {
    let bound: Option<String> = query("SELECT account_id FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?
        .get("account_id");
    if bound.is_none() {
        return Ok(());
    }
    let held: std::collections::HashSet<String> = query("SELECT file_name FROM note_assets")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|row| row.get::<String, _>("file_name"))
        .collect();
    let mut cited: Vec<String> = crate::note_assets::cited(pool)
        .await?
        .into_iter()
        .filter(|name| !held.contains(name))
        .collect();
    cited.sort();
    for name in cited.into_iter().take(PER_PASS) {
        // A picture cited here but not on this device yet arrives with its
        // record; there is nothing of it to send.
        let Ok(meta) = tokio::fs::metadata(dir.join(&name)).await else {
            continue;
        };
        register(pool, &name, &meta).await?;
    }
    Ok(())
}

async fn register(
    pool: &SqlitePool,
    name: &str,
    meta: &std::fs::Metadata,
) -> Result<bool, AppError> {
    if !crate::note_assets::is_valid_id(name)
        || !meta.is_file()
        || meta.len() == 0
        || meta.len() > crate::note_assets::MAX_BYTES
    {
        return Ok(false);
    }
    let format = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let id = uuid::Uuid::new_v4().to_string();
    let mut tx = pool.begin().await?;
    if query("SELECT 1 FROM note_assets WHERE file_name=? LIMIT 1")
        .bind(name)
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        return Ok(false);
    }
    query("INSERT INTO note_assets(id,file_name,format,bytes,created_at) VALUES(?,?,?,?,?)")
        .bind(&id)
        .bind(name)
        .bind(format)
        .bind(meta.len() as i64)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
    // The file is named, never pathed: the folder is resolved afresh before
    // the upload, as an iOS container moves on reinstall.
    query("INSERT OR IGNORE INTO account_file_uploads(artifact_id,manifest_id,bytes,modified,source_kind,source_path,source_format) VALUES(?,?,?,?,'note',?,?)")
        .bind(&id)
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(meta.len() as i64)
        .bind(super::files::modified(meta)?)
        .bind(name)
        .bind(format)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// The picture a record names, checked: a name the app could have written,
/// in the one folder pictures live in.
pub(super) async fn file_of(
    pool: &SqlitePool,
    root: &Path,
    record: &str,
) -> Result<Option<std::path::PathBuf>, AppError> {
    let name: Option<String> = query("SELECT file_name FROM note_assets WHERE id=?")
        .bind(record)
        .fetch_optional(pool)
        .await?
        .map(|row| row.get("file_name"));
    Ok(name
        .filter(|name| crate::note_assets::is_valid_id(name))
        .map(|name| root.join(crate::note_assets::DIR).join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: &str = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png";

    async fn bound() -> SqlitePool {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        query("UPDATE account_sync_control SET account_id='acct' WHERE id=1")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    async fn cite(pool: &SqlitePool, note: &str, picture: &str) {
        query("INSERT INTO notes(id,title,edited_content,created_at,updated_at) VALUES(?,'t',?,'now','now')")
            .bind(note)
            .bind(format!("Before\n\n![a caption](note-asset:{picture}){{width=50%}}"))
            .execute(pool)
            .await
            .unwrap();
    }

    async fn n(pool: &SqlitePool, sql: &'static str) -> i64 {
        query(sql).fetch_one(pool).await.unwrap().get::<i64, _>("n")
    }

    /// A picture a note cites leaves once: a record the other devices
    /// receive, and an upload naming the file alone.
    #[tokio::test]
    async fn a_cited_picture_is_queued_once_and_an_uncited_one_not_at_all() {
        let pool = bound().await;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PICTURE), b"png bytes").unwrap();
        let loose = "a1b2c3d4-e5f6-5789-8abc-def012345678.jpg";
        std::fs::write(dir.path().join(loose), b"jpg bytes").unwrap();
        // Cited here, not on this device yet: nothing to send.
        let elsewhere = "0b7c1d2e-1111-5222-8333-444455556666.webp";
        cite(&pool, "n1", PICTURE).await;
        cite(&pool, "n2", elsewhere).await;

        inventory(&pool, dir.path()).await.unwrap();
        inventory(&pool, dir.path()).await.unwrap();

        let record = query("SELECT id,file_name,format,bytes FROM note_assets")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(record.len(), 1);
        assert_eq!(record[0].get::<String, _>("file_name"), PICTURE);
        assert_eq!(record[0].get::<String, _>("format"), "png");
        assert_eq!(record[0].get::<i64, _>("bytes"), 9);
        let id: String = record[0].get("id");
        let upload = query("SELECT source_kind,source_path,source_format FROM account_file_uploads WHERE artifact_id=?")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(upload.get::<String, _>("source_kind"), "note");
        assert_eq!(upload.get::<String, _>("source_path"), PICTURE);
        assert_eq!(upload.get::<String, _>("source_format"), "png");
        let outgoing = query("SELECT kind,body FROM account_sync_outbox WHERE object_id=?")
            .bind(&id)
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(outgoing.len(), 1);
        assert_eq!(outgoing[0].get::<String, _>("kind"), "artifact");
        let body: Value = serde_json::from_str(&outgoing[0].get::<String, _>("body")).unwrap();
        assert_eq!(body["table"], "note_assets");
        assert_eq!(body["row"]["file_name"], PICTURE);
    }

    /// Nothing leaves before the person turned the account on.
    #[tokio::test]
    async fn nothing_is_queued_on_a_device_with_no_account() {
        let pool = bound().await;
        query("UPDATE account_sync_control SET account_id=NULL WHERE id=1")
            .execute(&pool)
            .await
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PICTURE), b"png bytes").unwrap();
        cite(&pool, "n1", PICTURE).await;
        inventory(&pool, dir.path()).await.unwrap();
        assert_eq!(n(&pool, "SELECT count(*) AS n FROM note_assets").await, 0);
    }

    /// A record received from another device is something to download, and
    /// the transfer is counted until it lands.
    #[tokio::test]
    async fn a_received_record_is_downloaded_into_the_pictures_folder() {
        let pool = bound().await;
        let record = uuid::Uuid::new_v4().to_string();
        query("INSERT INTO note_assets(id,file_name,format,bytes,created_at) VALUES(?,?,?,?,?)")
            .bind(&record)
            .bind(PICTURE)
            .bind("png")
            .bind(4096)
            .bind("now")
            .execute(&pool)
            .await
            .unwrap();
        query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,4096,'png','[]','now','note')")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&record)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            super::super::files::pending_bytes(&pool).await.unwrap(),
            4096
        );
        let root = tempfile::tempdir().unwrap();
        let target = file_of(&pool, root.path(), &record).await.unwrap().unwrap();
        assert_eq!(
            target,
            root.path().join(crate::note_assets::DIR).join(PICTURE)
        );
        // A record naming anything else names no file at all.
        query("UPDATE note_assets SET file_name='../../escape.png' WHERE id=?")
            .bind(&record)
            .execute(&pool)
            .await
            .unwrap();
        assert!(file_of(&pool, root.path(), &record)
            .await
            .unwrap()
            .is_none());
    }

    /// Another device took the picture out of the account: the record and
    /// any transfer of it go, the file stays for this device's own notes to
    /// decide about.
    #[tokio::test]
    async fn a_record_deleted_elsewhere_never_deletes_the_file_here() {
        let pool = bound().await;
        let record = uuid::Uuid::new_v4().to_string();
        let manifest = uuid::Uuid::new_v4().to_string();
        query("INSERT INTO note_assets(id,file_name,format,bytes,created_at) VALUES(?,?,'png',9,'now')")
            .bind(&record)
            .bind(PICTURE)
            .execute(&pool)
            .await
            .unwrap();
        query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,9,'png','[]','now','note')")
            .bind(&manifest)
            .bind(&record)
            .execute(&pool)
            .await
            .unwrap();
        query("INSERT INTO account_file_downloads(manifest_id,next_chunk,completed) VALUES(?,0,0)")
            .bind(&manifest)
            .execute(&pool)
            .await
            .unwrap();
        query("INSERT INTO account_file_uploads(artifact_id,manifest_id,bytes,modified,source_kind,source_path,source_format) VALUES(?,?,9,'1','note',?,'png')")
            .bind(&record)
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(PICTURE)
            .execute(&pool)
            .await
            .unwrap();
        let mut conn = pool.acquire().await.unwrap();
        query("UPDATE account_sync_control SET applying=1 WHERE id=1")
            .execute(&mut *conn)
            .await
            .unwrap();
        super::super::sync_deletions::delete_locally(&mut conn, "note_assets", &record)
            .await
            .unwrap();
        drop(conn);
        assert_eq!(n(&pool, "SELECT count(*) AS n FROM note_assets").await, 0);
        assert_eq!(
            n(&pool, "SELECT count(*) AS n FROM account_file_downloads").await,
            0
        );
        assert_eq!(
            n(&pool, "SELECT count(*) AS n FROM account_file_uploads").await,
            0
        );
        let queued: Vec<(String, String)> =
            query("SELECT lane,path FROM account_sync_removed_files")
                .fetch_all(&pool)
                .await
                .unwrap()
                .into_iter()
                .map(|row| (row.get("lane"), row.get("path")))
                .collect();
        assert_eq!(
            queued,
            vec![("staging".to_string(), format!("{manifest}.part"))]
        );
    }

    /// The device that removes an uncited picture takes it out of the
    /// account: its record and manifest leave as tombstones.
    #[tokio::test]
    async fn removing_a_picture_tombstones_its_record_and_manifest() {
        let pool = bound().await;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PICTURE), b"png bytes").unwrap();
        cite(&pool, "n1", PICTURE).await;
        inventory(&pool, dir.path()).await.unwrap();
        let record: String = query("SELECT id FROM note_assets")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("id");
        let manifest = uuid::Uuid::new_v4().to_string();
        query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,9,'png','[]','now','note')")
            .bind(&manifest)
            .bind(&record)
            .execute(&pool)
            .await
            .unwrap();
        crate::note_assets::forget(&pool, PICTURE).await.unwrap();
        for object in [&record, &manifest] {
            let tombstones = query(
                "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=? AND deleted=1",
            )
            .bind(object)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n");
            assert_eq!(tombstones, 1, "{object}");
        }
        assert_eq!(
            n(&pool, "SELECT count(*) AS n FROM account_file_uploads").await,
            0
        );
    }
}
