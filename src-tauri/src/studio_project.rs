//! Local Studio documents. Media bytes remain in the gallery and are referenced by id.
//! Revision checks are atomic so another window cannot silently overwrite an edit.
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{query::query, row::Row};
use sqlx_sqlite::{SqlitePool, SqliteRow};
use std::collections::{BTreeMap, HashSet};
use tauri::AppHandle;

const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const MAX_GENERATION_BYTES: usize = 256 * 1024;
const MAX_REVISION: i64 = 9_007_199_254_740_990;
const CONFLICT: &str = "studio_project_conflict";
/// A take-back that found a file in the project: the project stays.
const NOT_EMPTY: &str = "studio_project_not_empty";
const INVALID_DOCUMENT: &str = "studio_project_invalid_document";
const INVALID_ID: &str = "studio_project_invalid_id";
const STORAGE_ERROR: &str = "studio_project_storage_error";

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub archived: bool,
    pub revision: i64,
    pub updated_at: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRecord {
    #[serde(flatten)]
    pub summary: ProjectSummary,
    pub document: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProjectRequest {
    pub id: String,
    pub name: String,
    pub archived: bool,
    pub expected_revision: Option<i64>,
    pub document: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProjectRequest {
    pub id: String,
    pub expected_revision: i64,
    /// Delete only a project no file belongs to: the take-back of an
    /// "Untitled project" made for a render, which Rust may have filed into
    /// it already without touching its revision (ADR-0170).
    #[serde(default)]
    pub only_if_empty: bool,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactMetadata {
    pub id: String,
    pub title: String,
    pub project_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveArtifactRequest {
    pub id: String,
    pub title: Option<String>,
    pub project_ids: Option<Vec<String>>,
    pub generation: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeArtifactRequest {
    pub id: String,
    pub title: String,
    pub project_ids: Vec<String>,
    pub expected_project_ids: Vec<String>,
    pub expected_title: String,
}

fn storage_error(error: impl std::fmt::Display) -> String {
    tracing::error!("Studio persistence: {error}");
    STORAGE_ERROR.into()
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 256
        || id.trim() != id
        || id.chars().any(|c| c.is_control() || c == '/' || c == '\\')
    {
        return Err(INVALID_ID.into());
    }
    Ok(())
}

fn bounded_json(value: &Value, limit: usize) -> Result<String, String> {
    let json = serde_json::to_string(value).map_err(storage_error)?;
    if json.len() > limit {
        return Err(INVALID_DOCUMENT.into());
    }
    Ok(json)
}

fn summary(row: &SqliteRow) -> Result<ProjectSummary, String> {
    Ok(ProjectSummary {
        id: row.try_get("id").map_err(storage_error)?,
        name: row.try_get("name").map_err(storage_error)?,
        archived: row.try_get("archived").map_err(storage_error)?,
        revision: row.try_get("revision").map_err(storage_error)?,
        updated_at: row.try_get("updated_at").map_err(storage_error)?,
    })
}

fn record(row: &SqliteRow) -> Result<ProjectRecord, String> {
    let json: String = row.try_get("document").map_err(storage_error)?;
    Ok(ProjectRecord {
        summary: summary(row)?,
        document: serde_json::from_str(&json).map_err(storage_error)?,
    })
}

async fn pool(app: &AppHandle) -> Result<SqlitePool, String> {
    crate::commands::repositories(app)
        .await
        .map(|repos| repos.pool)
        .map_err(|_| STORAGE_ERROR.into())
}

async fn list_projects(pool: &SqlitePool) -> Result<Vec<ProjectSummary>, String> {
    query("SELECT id, name, archived, revision, updated_at FROM studio_projects ORDER BY updated_at DESC, id")
        .fetch_all(pool)
        .await
        .map_err(storage_error)?
        .iter()
        .map(summary)
        .collect()
}

async fn get_project(pool: &SqlitePool, id: &str) -> Result<Option<ProjectRecord>, String> {
    validate_id(id)?;
    query("SELECT * FROM studio_projects WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(storage_error)?
        .as_ref()
        .map(record)
        .transpose()
}

async fn save_project(
    pool: &SqlitePool,
    request: SaveProjectRequest,
) -> Result<ProjectRecord, String> {
    validate_id(&request.id)?;
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
        return Err("studio_project_invalid_name".into());
    }
    if request
        .document
        .get("schemaVersion")
        .and_then(Value::as_u64)
        != Some(1)
    {
        return Err(INVALID_DOCUMENT.into());
    }
    let document = bounded_json(&request.document, MAX_DOCUMENT_BYTES)?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let row = if let Some(revision) = request.expected_revision {
        if !(1..MAX_REVISION).contains(&revision) {
            return Err(CONFLICT.into());
        }
        query("UPDATE studio_projects SET name = ?, archived = ?, revision = revision + 1, updated_at = ?, document = ? WHERE id = ? AND revision = ? RETURNING *")
            .bind(name).bind(request.archived).bind(now).bind(document)
            .bind(request.id).bind(revision)
            .fetch_optional(pool).await.map_err(storage_error)?
    } else {
        let artifact_ids = match request.document.get("artifactIds") {
            None => vec![],
            Some(Value::Array(ids)) => ids
                .iter()
                .map(|id| {
                    let id = id.as_str().ok_or(INVALID_DOCUMENT)?;
                    validate_id(id)?;
                    Ok(id.to_owned())
                })
                .collect::<Result<Vec<_>, String>>()?,
            _ => return Err(INVALID_DOCUMENT.into()),
        };
        let mut tx = pool.begin().await.map_err(storage_error)?;
        let row = query("INSERT INTO studio_projects (id, name, archived, revision, updated_at, document) VALUES (?, ?, ?, 1, ?, ?) ON CONFLICT(id) DO NOTHING RETURNING *")
            .bind(&request.id).bind(name).bind(request.archived).bind(now).bind(document)
            .fetch_optional(&mut *tx).await.map_err(storage_error)?.ok_or(CONFLICT)?;
        for artifact_id in artifact_ids {
            let existing = query("SELECT project_ids FROM studio_artifact_metadata WHERE id = ?")
                .bind(&artifact_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage_error)?;
            let mut ids: Vec<String> = existing
                .as_ref()
                .map(|row| {
                    row.try_get::<String, _>("project_ids")
                        .map_err(storage_error)
                })
                .transpose()?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(storage_error)?
                .unwrap_or_default();
            if !ids.contains(&request.id) {
                ids.push(request.id.clone());
            }
            ids.sort();
            ids.dedup();
            if ids.len() > 100 {
                return Err(INVALID_DOCUMENT.into());
            }
            let json = serde_json::to_string(&ids).map_err(storage_error)?;
            query("INSERT INTO studio_artifact_metadata (id, title, project_ids) VALUES (?, '', ?) ON CONFLICT(id) DO UPDATE SET project_ids = excluded.project_ids")
                .bind(&artifact_id)
                .bind(json)
                .execute(&mut *tx)
                .await
                .map_err(storage_error)?;
        }
        tx.commit().await.map_err(storage_error)?;
        Some(row)
    };
    record(&row.ok_or(CONFLICT)?)
}

async fn delete_project(pool: &SqlitePool, request: DeleteProjectRequest) -> Result<(), String> {
    validate_id(&request.id)?;
    if !(1..MAX_REVISION).contains(&request.expected_revision) {
        return Err(CONFLICT.into());
    }
    let mut tx = pool.begin().await.map_err(storage_error)?;
    let row = query("SELECT revision, document FROM studio_projects WHERE id = ?")
        .bind(&request.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage_error)?
        .ok_or(CONFLICT)?;
    let revision: i64 = row.try_get("revision").map_err(storage_error)?;
    if revision != request.expected_revision {
        return Err(CONFLICT.into());
    }
    let source: String = row.try_get("document").map_err(storage_error)?;
    let document: Value = serde_json::from_str(&source).map_err(storage_error)?;
    if request.only_if_empty
        && document
            .get("artifactIds")
            .and_then(Value::as_array)
            .is_some_and(|ids| !ids.is_empty())
    {
        return Err(NOT_EMPTY.into());
    }
    if let Some(note_id) = document.get("readingNoteId").and_then(Value::as_str) {
        let running = query(
            "SELECT 1 FROM shot_lists WHERE note_id = ? AND status IN ('pending', 'running')",
        )
        .bind(note_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage_error)?;
        if running.is_some() {
            return Err("studio_project_active".into());
        }
    }
    if let Some(runs) = document.get("runs").and_then(Value::as_array) {
        for run in runs {
            if let Some(id) = run.get("id").and_then(Value::as_str) {
                let active = query("SELECT 1 FROM workflow_runs WHERE id = ? AND status IN ('running', 'awaitingGate')")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage_error)?;
                if active.is_some() {
                    return Err("studio_project_active".into());
                }
            }
        }
    }
    for row in query("SELECT id, project_ids FROM studio_artifact_metadata")
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_error)?
    {
        let id: String = row.try_get("id").map_err(storage_error)?;
        let raw: String = row.try_get("project_ids").map_err(storage_error)?;
        let mut ids: Vec<String> = serde_json::from_str(&raw).map_err(storage_error)?;
        let before = ids.len();
        ids.retain(|id| id != &request.id);
        if request.only_if_empty && ids.len() != before {
            return Err(NOT_EMPTY.into());
        }
        if ids.len() != before {
            query("UPDATE studio_artifact_metadata SET project_ids = ? WHERE id = ?")
                .bind(serde_json::to_string(&ids).map_err(storage_error)?)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage_error)?;
        }
    }
    let deleted = query("DELETE FROM studio_projects WHERE id = ? AND revision = ?")
        .bind(&request.id)
        .bind(request.expected_revision)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    if deleted.rows_affected() != 1 {
        return Err(CONFLICT.into());
    }
    if let Some(note_id) = document.get("readingNoteId").and_then(Value::as_str) {
        if document.get("noteId").and_then(Value::as_str) != Some(note_id) {
            query("DELETE FROM notes WHERE id = ?")
                .bind(note_id)
                .execute(&mut *tx)
                .await
                .map_err(storage_error)?;
        }
    }
    tx.commit().await.map_err(storage_error)?;
    Ok(())
}

fn artifact_metadata(row: &SqliteRow) -> Result<ArtifactMetadata, String> {
    let ids: String = row.try_get("project_ids").map_err(storage_error)?;
    let generation: Option<String> = row.try_get("generation").map_err(storage_error)?;
    Ok(ArtifactMetadata {
        id: row.try_get("id").map_err(storage_error)?,
        title: row.try_get("title").map_err(storage_error)?,
        project_ids: serde_json::from_str(&ids).map_err(storage_error)?,
        generation: generation
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(storage_error)?,
    })
}

async fn list_artifacts(pool: &SqlitePool) -> Result<Vec<ArtifactMetadata>, String> {
    let mut tx = pool.begin().await.map_err(storage_error)?;
    let mut artifacts: BTreeMap<String, ArtifactMetadata> = query(
        "SELECT id, title, project_ids, generation FROM studio_artifact_metadata ORDER BY id",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(storage_error)?
    .iter()
    .map(artifact_metadata)
    .map(|row| row.map(|metadata| (metadata.id.clone(), metadata)))
    .collect::<Result<_, _>>()?;
    // A project save and its detached gallery metadata write can be split by
    // termination. Show the membership recorded in the project document so a
    // later organize request can supply the correct optimistic snapshot.
    for row in query("SELECT id, document FROM studio_projects")
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_error)?
    {
        let project_id: String = row.try_get("id").map_err(storage_error)?;
        let source: String = row.try_get("document").map_err(storage_error)?;
        let document: Value = serde_json::from_str(&source).map_err(storage_error)?;
        if let Some(ids) = document["artifactIds"].as_array() {
            for id in ids.iter().filter_map(Value::as_str) {
                let metadata = artifacts
                    .entry(id.to_owned())
                    .or_insert_with(|| ArtifactMetadata {
                        id: id.to_owned(),
                        title: String::new(),
                        project_ids: Vec::new(),
                        generation: None,
                    });
                if !metadata.project_ids.contains(&project_id) {
                    metadata.project_ids.push(project_id.clone());
                }
            }
        }
    }
    for metadata in artifacts.values_mut() {
        metadata.project_ids.sort();
        metadata.project_ids.dedup();
    }
    tx.commit().await.map_err(storage_error)?;
    Ok(artifacts.into_values().collect())
}

async fn save_artifact(
    pool: &SqlitePool,
    mut request: SaveArtifactRequest,
) -> Result<ArtifactMetadata, String> {
    validate_id(&request.id)?;
    if let Some(title) = &mut request.title {
        *title = title.trim().into();
        if title.chars().count() > 500 || title.chars().any(char::is_control) {
            return Err("studio_project_invalid_name".into());
        }
    }
    if let Some(ids) = &mut request.project_ids {
        if ids.len() > 100 {
            return Err(INVALID_DOCUMENT.into());
        }
        for id in ids.iter() {
            validate_id(id)?;
        }
        ids.sort();
        ids.dedup();
    }
    let ids = request
        .project_ids
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(storage_error)?;
    // A gallery path is transient on iOS and never a persisted identity.
    if let Some(Value::Object(generation)) = &mut request.generation {
        generation.remove("path");
    }
    let mut tx = pool.begin().await.map_err(storage_error)?;
    // A file was made once. The webview stamps `createdAt` when it files the
    // generation, which for a render that landed while the app was closed is
    // the next launch: the item then jumped to the top of the gallery. The
    // earliest date on record stays, along with what was measured about the
    // file, which the webview's own record never carries.
    if let Some(Value::Object(incoming)) = &mut request.generation {
        let existing: Option<Option<String>> =
            query("SELECT generation FROM studio_artifact_metadata WHERE id = ?")
                .bind(&request.id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage_error)?
                .map(|row| row.try_get("generation"))
                .transpose()
                .map_err(storage_error)?;
        if let Some(Value::Object(current)) = existing
            .flatten()
            .and_then(|source| serde_json::from_str::<Value>(&source).ok())
        {
            let earlier = current.get("createdAt").and_then(Value::as_f64);
            let later = incoming.get("createdAt").and_then(Value::as_f64);
            if let (Some(earlier), Some(later), Some(original)) =
                (earlier, later, current.get("createdAt"))
            {
                if earlier < later {
                    incoming.insert("createdAt".into(), original.clone());
                }
            }
            for key in MEASURE_FIELDS {
                if !incoming.contains_key(*key) {
                    if let Some(value) = current.get(*key) {
                        incoming.insert((*key).to_owned(), value.clone());
                    }
                }
            }
        }
    }
    let generation = request
        .generation
        .as_ref()
        .map(|value| bounded_json(value, MAX_GENERATION_BYTES))
        .transpose()?;
    // Observing a completed job may refresh provenance without changing the
    // title and memberships the person already edited in another window.
    let row = query("INSERT INTO studio_artifact_metadata (id, title, project_ids, generation) VALUES (?, COALESCE(?, ''), COALESCE(?, '[]'), ?) ON CONFLICT(id) DO UPDATE SET title = COALESCE(?, studio_artifact_metadata.title), project_ids = COALESCE(?, studio_artifact_metadata.project_ids), generation = COALESCE(excluded.generation, studio_artifact_metadata.generation) RETURNING *")
        .bind(&request.id).bind(&request.title).bind(&ids).bind(generation)
        .bind(&request.title).bind(&ids)
        .fetch_one(&mut *tx).await.map_err(storage_error)?;
    let metadata = artifact_metadata(&row)?;
    tx.commit().await.map_err(storage_error)?;
    Ok(metadata)
}

/// Remove gallery metadata and project memberships together, so a deleted
/// file cannot leave its prompt or a phantom project attachment behind.
async fn delete_artifact_metadata(pool: &SqlitePool, id: &str) -> Result<(), String> {
    validate_id(id)?;
    let mut tx = pool.begin().await.map_err(storage_error)?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    for row in query("SELECT id, revision, document FROM studio_projects")
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_error)?
    {
        let project_id: String = row.try_get("id").map_err(storage_error)?;
        let revision: i64 = row.try_get("revision").map_err(storage_error)?;
        if !(1..MAX_REVISION).contains(&revision) {
            return Err(CONFLICT.into());
        }
        let source: String = row.try_get("document").map_err(storage_error)?;
        let mut document: Value = serde_json::from_str(&source).map_err(storage_error)?;
        let Some(artifacts) = document
            .get_mut("artifactIds")
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        let old_len = artifacts.len();
        artifacts.retain(|artifact| artifact.as_str() != Some(id));
        if artifacts.len() == old_len {
            continue;
        }
        let json = bounded_json(&document, MAX_DOCUMENT_BYTES)?;
        let updated = query("UPDATE studio_projects SET revision = revision + 1, updated_at = ?, document = ? WHERE id = ? AND revision = ?")
            .bind(&now)
            .bind(json)
            .bind(&project_id)
            .bind(revision)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        if updated.rows_affected() != 1 {
            return Err(CONFLICT.into());
        }
    }
    query("DELETE FROM studio_artifact_metadata WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    Ok(())
}

/// Files what a render was asked for, the moment its file lands.
///
/// The prompt used to reach the gallery only when the panel that queued the
/// render was open to hear it finish. A clip that landed while the phone sat
/// on another tab was adopted from the disk with no prompt, and showed as "No
/// prompt recorded" for good. Never overwrites: whatever the webview files
/// itself (a retouch's lineage, a title) is richer than the job row.
///
/// A render queued for a Studio project joins it here, in the same
/// transaction (ADR-0170): membership is the file's own metadata, so this
/// takes no project revision and cannot conflict with an open editor. A
/// project deleted while the render was on its way is not resurrected, and
/// the file stays in the gallery alone.
async fn record_landed(
    pool: &SqlitePool,
    id: &str,
    generation: &Value,
    project: Option<&str>,
) -> Result<(), String> {
    validate_id(id)?;
    let generation = bounded_json(generation, MAX_GENERATION_BYTES)?;
    let mut tx = pool.begin().await.map_err(storage_error)?;
    // Field by field, with what is stored winning: a measure filed a moment
    // earlier must not keep the prompt out, and the webview's richer record
    // must not be flattened by the job's.
    query("INSERT INTO studio_artifact_metadata (id, title, project_ids, generation) VALUES (?, '', '[]', ?) ON CONFLICT(id) DO UPDATE SET generation = CASE WHEN studio_artifact_metadata.generation IS NULL THEN excluded.generation ELSE json_patch(excluded.generation, studio_artifact_metadata.generation) END")
        .bind(id)
        .bind(generation)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    if let Some(project) = project.filter(|project| validate_id(project).is_ok()) {
        let exists = query("SELECT 1 FROM studio_projects WHERE id = ?")
            .bind(project)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage_error)?
            .is_some();
        if exists {
            let raw: String =
                query("SELECT project_ids FROM studio_artifact_metadata WHERE id = ?")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(storage_error)?
                    .try_get("project_ids")
                    .map_err(storage_error)?;
            // An unreadable membership loses the filing, not the prompt.
            let parsed: Option<Vec<String>> = serde_json::from_str(&raw).ok();
            if let Some(mut ids) = parsed.filter(|ids| !ids.iter().any(|known| known == project)) {
                ids.push(project.to_owned());
                ids.sort();
                query("UPDATE studio_artifact_metadata SET project_ids = ? WHERE id = ?")
                    .bind(serde_json::to_string(&ids).map_err(storage_error)?)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage_error)?;
            }
        }
    }
    tx.commit().await.map_err(storage_error)?;
    Ok(())
}

pub(crate) async fn record_landed_artifact(
    app: &AppHandle,
    id: &str,
    generation: &Value,
) -> Result<(), String> {
    record_landed(&pool(app).await?, id, generation, None).await
}

/// The same filing, for a render whose job row names the Studio project it
/// was queued for.
pub(crate) async fn record_landed_in_project(
    app: &AppHandle,
    id: &str,
    generation: &Value,
    project: Option<&str>,
) -> Result<(), String> {
    record_landed(&pool(app).await?, id, generation, project).await
}

/// Adds measures learned after the fact (a poster's clip length, a track's
/// waveform) to an item's generation without touching anything else in it.
pub(crate) async fn merge_measures(
    pool: &SqlitePool,
    id: &str,
    measures: &Value,
) -> Result<(), String> {
    validate_id(id)?;
    let Value::Object(measures) = measures else {
        return Err(INVALID_DOCUMENT.into());
    };
    let mut tx = pool.begin().await.map_err(storage_error)?;
    let current: Option<Option<String>> =
        query("SELECT generation FROM studio_artifact_metadata WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage_error)?
            .map(|row| row.try_get("generation"))
            .transpose()
            .map_err(storage_error)?;
    let mut generation = match current.flatten() {
        Some(source) => serde_json::from_str::<Value>(&source).map_err(storage_error)?,
        None => Value::Object(Default::default()),
    };
    let Value::Object(fields) = &mut generation else {
        return Err(INVALID_DOCUMENT.into());
    };
    for key in MEASURE_FIELDS {
        if let Some(value) = measures.get(*key) {
            fields.insert((*key).to_owned(), value.clone());
        }
    }
    let json = bounded_json(&generation, MAX_GENERATION_BYTES)?;
    query("INSERT INTO studio_artifact_metadata (id, title, project_ids, generation) VALUES (?, '', '[]', ?) ON CONFLICT(id) DO UPDATE SET generation = excluded.generation")
        .bind(id)
        .bind(json)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    Ok(())
}

/// What a measure may set: nothing that says what was asked for or by whom.
const MEASURE_FIELDS: &[&str] = &["durationMs", "width", "height", "peaks", "posterVersion"];

pub(crate) async fn delete_gallery_artifact_metadata(
    app: &AppHandle,
    id: &str,
) -> Result<(), String> {
    delete_artifact_metadata(&pool(app).await?, id).await
}

/// Keep the gallery's membership index and every project document in one
/// transaction. A failed write leaves both representations unchanged.
async fn organize_artifact(
    pool: &SqlitePool,
    mut request: OrganizeArtifactRequest,
) -> Result<ArtifactMetadata, String> {
    validate_id(&request.id)?;
    request.title = request.title.trim().into();
    if request.title.chars().count() > 500 || request.title.chars().any(char::is_control) {
        return Err("studio_project_invalid_name".into());
    }
    if request.project_ids.len() > 100 {
        return Err(INVALID_DOCUMENT.into());
    }
    for id in &request.project_ids {
        validate_id(id)?;
    }
    request.project_ids.sort();
    request.project_ids.dedup();
    if request.expected_project_ids.len() > 100 {
        return Err(INVALID_DOCUMENT.into());
    }
    for id in &request.expected_project_ids {
        validate_id(id)?;
    }
    request.expected_project_ids.sort();
    request.expected_project_ids.dedup();
    let wanted: HashSet<&str> = request.project_ids.iter().map(String::as_str).collect();
    let ids = serde_json::to_string(&request.project_ids).map_err(storage_error)?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut tx = pool.begin().await.map_err(storage_error)?;
    let projects = query("SELECT id, revision, document FROM studio_projects ORDER BY id")
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_error)?;
    let stored = query("SELECT project_ids, title FROM studio_artifact_metadata WHERE id = ?")
        .bind(&request.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage_error)?;
    if let Some(row) = &stored {
        let title: String = row.try_get("title").map_err(storage_error)?;
        if title != request.expected_title {
            return Err(CONFLICT.into());
        }
    }
    let stored_ids: Option<String> = stored
        .as_ref()
        .map(|row| row.try_get("project_ids").map_err(storage_error))
        .transpose()?;
    let mut actual: HashSet<String> = stored_ids
        .as_deref()
        .map(serde_json::from_str::<Vec<String>>)
        .transpose()
        .map_err(storage_error)?
        .unwrap_or_default()
        .into_iter()
        .collect();
    for row in &projects {
        let project_id: String = row.try_get("id").map_err(storage_error)?;
        let source: String = row.try_get("document").map_err(storage_error)?;
        let document: Value = serde_json::from_str(&source).map_err(storage_error)?;
        if document["artifactIds"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(&request.id)))
        {
            actual.insert(project_id);
        }
    }
    if actual != request.expected_project_ids.iter().cloned().collect() {
        return Err(CONFLICT.into());
    }
    for row in projects {
        let project_id: String = row.try_get("id").map_err(storage_error)?;
        let revision: i64 = row.try_get("revision").map_err(storage_error)?;
        if !(1..MAX_REVISION).contains(&revision) {
            return Err(CONFLICT.into());
        }
        let source: String = row.try_get("document").map_err(storage_error)?;
        let mut document: Value = serde_json::from_str(&source).map_err(storage_error)?;
        let object = document.as_object_mut().ok_or(INVALID_DOCUMENT)?;
        let artifacts = object
            .entry("artifactIds")
            .or_insert_with(|| Value::Array(vec![]));
        let array = artifacts.as_array_mut().ok_or(INVALID_DOCUMENT)?;
        let has = array
            .iter()
            .any(|value| value.as_str() == Some(&request.id));
        let include = wanted.contains(project_id.as_str());
        if has == include {
            continue;
        }
        if include {
            array.push(Value::String(request.id.clone()));
        } else {
            array.retain(|value| value.as_str() != Some(&request.id));
        }
        let json = bounded_json(&document, MAX_DOCUMENT_BYTES)?;
        let updated = query("UPDATE studio_projects SET revision = revision + 1, updated_at = ?, document = ? WHERE id = ? AND revision = ?")
            .bind(&now)
            .bind(json)
            .bind(&project_id)
            .bind(revision)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        if updated.rows_affected() != 1 {
            return Err(CONFLICT.into());
        }
    }
    let row = query("INSERT INTO studio_artifact_metadata (id, title, project_ids) VALUES (?, ?, ?) ON CONFLICT(id) DO UPDATE SET title = excluded.title, project_ids = excluded.project_ids RETURNING *")
        .bind(&request.id)
        .bind(&request.title)
        .bind(ids)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage_error)?;
    let metadata = artifact_metadata(&row)?;
    tx.commit().await.map_err(storage_error)?;
    Ok(metadata)
}

#[tauri::command]
pub async fn studio_project_list(app: AppHandle) -> Result<Vec<ProjectSummary>, String> {
    list_projects(&pool(&app).await?).await
}

#[tauri::command]
pub async fn studio_project_get(
    app: AppHandle,
    id: String,
) -> Result<Option<ProjectRecord>, String> {
    get_project(&pool(&app).await?, &id).await
}

#[tauri::command]
pub async fn studio_project_save(
    app: AppHandle,
    request: SaveProjectRequest,
) -> Result<ProjectRecord, String> {
    save_project(&pool(&app).await?, request).await
}

#[tauri::command]
pub async fn studio_project_delete(
    app: AppHandle,
    request: DeleteProjectRequest,
) -> Result<(), String> {
    delete_project(&pool(&app).await?, request).await
}

#[tauri::command]
pub async fn studio_artifact_list(app: AppHandle) -> Result<Vec<ArtifactMetadata>, String> {
    list_artifacts(&pool(&app).await?).await
}

#[tauri::command]
pub async fn studio_artifact_save(
    app: AppHandle,
    request: SaveArtifactRequest,
) -> Result<ArtifactMetadata, String> {
    save_artifact(&pool(&app).await?, request).await
}

/// Records what was learned about a file by looking at it: a clip's length
/// and size, a track's waveform. Measured once, then read from here.
#[tauri::command]
pub async fn studio_artifact_measure(
    app: AppHandle,
    id: String,
    measures: Value,
) -> Result<(), String> {
    merge_measures(&pool(&app).await?, &id, &measures).await
}

#[tauri::command]
pub async fn studio_artifact_organize(
    app: AppHandle,
    request: OrganizeArtifactRequest,
) -> Result<ArtifactMetadata, String> {
    organize_artifact(&pool(&app).await?, request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sqlx_sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    async fn open_database(path: &std::path::Path) -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true),
            )
            .await
            .expect("database");
        for statement in crate::db::migrations::split_sql_statements(include_str!(
            "../migrations/032_studio_projects.sql"
        )) {
            query(sqlx::sql_str::AssertSqlSafe(statement.as_str()))
                .execute(&pool)
                .await
                .expect("migration");
        }
        pool
    }

    fn request(revision: Option<i64>, document: Value) -> SaveProjectRequest {
        SaveProjectRequest {
            id: "film-one".into(),
            name: " Concert ".into(),
            archived: false,
            expected_revision: revision,
            document,
        }
    }

    #[tokio::test]
    async fn deleting_a_project_preserves_media_and_other_memberships() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(
            &pool,
            request(None, json!({"schemaVersion":1,"artifactIds":["clip.mp4"]})),
        )
        .await
        .expect("project");
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("Final take".into()),
                project_ids: Some(vec!["film-one".into(), "film-two".into()]),
                generation: Some(json!({"model":"video-model"})),
            },
        )
        .await
        .expect("metadata");
        assert_eq!(
            delete_project(
                &pool,
                DeleteProjectRequest {
                    id: "film-one".into(),
                    expected_revision: 2,
                    only_if_empty: false,
                }
            )
            .await
            .unwrap_err(),
            CONFLICT
        );
        assert!(get_project(&pool, "film-one").await.unwrap().is_some());
        delete_project(
            &pool,
            DeleteProjectRequest {
                id: "film-one".into(),
                expected_revision: 1,
                only_if_empty: false,
            },
        )
        .await
        .expect("delete");
        assert!(get_project(&pool, "film-one").await.unwrap().is_none());
        let media = list_artifacts(&pool).await.expect("media");
        assert_eq!(media[0].title, "Final take");
        assert_eq!(media[0].project_ids, vec!["film-two"]);
        assert_eq!(
            media[0].generation.as_ref().unwrap()["model"],
            "video-model"
        );
    }

    #[tokio::test]
    async fn deleting_gallery_metadata_removes_prompt_and_project_memberships() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(
            &pool,
            request(None, json!({"schemaVersion":1,"artifactIds":["clip.mp4"]})),
        )
        .await
        .unwrap();
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("Take".into()),
                project_ids: None,
                generation: Some(json!({"prompt":"private scene"})),
            },
        )
        .await
        .unwrap();

        delete_artifact_metadata(&pool, "clip.mp4").await.unwrap();
        assert!(list_artifacts(&pool).await.unwrap().is_empty());
        let project = get_project(&pool, "film-one").await.unwrap().unwrap();
        assert_eq!(project.summary.revision, 2);
        assert_eq!(project.document["artifactIds"], json!([]));
        delete_artifact_metadata(&pool, "clip.mp4").await.unwrap();
    }

    #[tokio::test]
    async fn restart_keeps_unknown_document_fields_and_provenance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("studio.sqlite");
        let pool = open_database(&path).await;
        let document =
            json!({"schemaVersion":1,"shots":[{"id":"shot","futureField":{"nested":true}}]});
        let saved = save_project(&pool, request(None, document.clone()))
            .await
            .expect("create");
        assert_eq!(saved.summary.revision, 1);
        assert_eq!(saved.summary.name, "Concert");
        let metadata = save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "artifact".into(),
                title: Some("Take 1".into()),
                project_ids: Some(vec!["film-one".into(), "film-one".into()]),
                generation: Some(
                    json!({"prompt":"concert", "model":"model", "sourceArtifactId":"reference"}),
                ),
            },
        )
        .await
        .expect("metadata");
        assert_eq!(metadata.project_ids.len(), 1);
        let observed = save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "artifact".into(),
                title: None,
                project_ids: None,
                generation: None,
            },
        )
        .await
        .expect("observe");
        assert_eq!(observed, metadata);

        pool.close().await;
        // Reopening also replays the additive migration, without changing saved data.
        let pool = open_database(&path).await;
        assert_eq!(
            get_project(&pool, "film-one").await.expect("read"),
            Some(saved)
        );
        assert_eq!(
            list_artifacts(&pool).await.expect("artifacts"),
            vec![metadata]
        );
        let renamed = save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "artifact".into(),
                title: Some("Final take".into()),
                project_ids: Some(vec![]),
                generation: None,
            },
        )
        .await
        .expect("rename");
        assert_eq!(renamed.generation.as_ref().unwrap()["prompt"], "concert");
        assert!(renamed.project_ids.is_empty());
        let refreshed = save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "artifact".into(),
                title: None,
                project_ids: None,
                generation: Some(json!({"prompt":"updated provenance"})),
            },
        )
        .await
        .expect("refresh");
        assert_eq!(refreshed.title, "Final take");
        assert!(refreshed.project_ids.is_empty());
        let adopted = save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "new-artifact".into(),
                title: None,
                project_ids: None,
                generation: None,
            },
        )
        .await
        .expect("adopt");
        assert_eq!(adopted.title, "");
        assert!(adopted.project_ids.is_empty());
    }

    #[tokio::test]
    async fn concurrent_edits_allow_one_writer_and_preserve_winner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(&pool, request(None, json!({"schemaVersion":1})))
            .await
            .expect("create");
        assert_eq!(
            save_project(&pool, request(None, json!({"schemaVersion":1})))
                .await
                .unwrap_err(),
            CONFLICT
        );
        let (a, b) = tokio::join!(
            save_project(
                &pool,
                request(Some(1), json!({"schemaVersion":1,"writer":"a"}))
            ),
            save_project(
                &pool,
                request(Some(1), json!({"schemaVersion":1,"writer":"b"}))
            )
        );
        let winner = match (a, b) {
            (Ok(saved), Err(error)) | (Err(error), Ok(saved)) => {
                assert_eq!(error, CONFLICT);
                saved
            }
            other => panic!("Expected one writer: {other:?}"),
        };
        assert_eq!(winner.summary.revision, 2);
        assert_eq!(get_project(&pool, "film-one").await.unwrap(), Some(winner));
        assert_eq!(
            save_project(&pool, request(Some(1), json!({"schemaVersion":1})))
                .await
                .unwrap_err(),
            CONFLICT
        );
    }

    #[tokio::test]
    async fn invalid_documents_cannot_replace_a_saved_project() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        let saved = save_project(&pool, request(None, json!({"schemaVersion":1})))
            .await
            .unwrap();
        for document in [
            json!({}),
            json!({"schemaVersion":2}),
            json!({"schemaVersion":1,"huge":"x".repeat(MAX_DOCUMENT_BYTES)}),
        ] {
            assert_eq!(
                save_project(&pool, request(Some(1), document))
                    .await
                    .unwrap_err(),
                INVALID_DOCUMENT
            );
        }
        let mut invalid = request(Some(1), json!({"schemaVersion":1}));
        invalid.id = "../outside".into();
        assert_eq!(save_project(&pool, invalid).await.unwrap_err(), INVALID_ID);
        assert_eq!(get_project(&pool, "film-one").await.unwrap(), Some(saved));
        assert!(get_project(&pool, "missing").await.unwrap().is_none());
        assert_eq!(list_projects(&pool).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn organizing_updates_all_memberships_and_preserves_provenance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(
            &pool,
            request(None, json!({"schemaVersion":1,"artifactIds":["clip.mp4"]})),
        )
        .await
        .unwrap();
        let mut second = request(None, json!({"schemaVersion":1,"artifactIds":[]}));
        second.id = "film-two".into();
        save_project(&pool, second).await.unwrap();
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("Old title".into()),
                project_ids: Some(vec!["film-one".into()]),
                generation: Some(json!({"prompt":"A stage"})),
            },
        )
        .await
        .unwrap();

        let metadata = organize_artifact(
            &pool,
            OrganizeArtifactRequest {
                id: "clip.mp4".into(),
                title: "  New title  ".into(),
                project_ids: vec!["film-two".into(), "film-two".into()],
                expected_project_ids: vec!["film-one".into()],
                expected_title: "Old title".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(metadata.title, "New title");
        assert_eq!(metadata.project_ids, vec!["film-two"]);
        assert_eq!(metadata.generation.unwrap()["prompt"], "A stage");
        assert_eq!(
            get_project(&pool, "film-one")
                .await
                .unwrap()
                .unwrap()
                .document["artifactIds"],
            json!([])
        );
        assert_eq!(
            get_project(&pool, "film-two")
                .await
                .unwrap()
                .unwrap()
                .document["artifactIds"],
            json!(["clip.mp4"])
        );
    }

    #[tokio::test]
    async fn gallery_recovers_membership_from_a_project_when_metadata_write_was_interrupted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(
            &pool,
            request(None, json!({"schemaVersion":1,"artifactIds":[]})),
        )
        .await
        .unwrap();
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("Original take".into()),
                project_ids: Some(vec![]),
                generation: None,
            },
        )
        .await
        .unwrap();
        save_project(
            &pool,
            request(
                Some(1),
                json!({"schemaVersion":1,"artifactIds":["clip.mp4"]}),
            ),
        )
        .await
        .unwrap();
        let listed = list_artifacts(&pool).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Original take");
        assert_eq!(listed[0].project_ids, vec!["film-one"]);
        let saved = organize_artifact(
            &pool,
            OrganizeArtifactRequest {
                id: "clip.mp4".into(),
                title: "Recovered take".into(),
                project_ids: vec![],
                expected_project_ids: listed[0].project_ids.clone(),
                expected_title: "Original take".into(),
            },
        )
        .await
        .unwrap();
        assert!(saved.project_ids.is_empty());
        assert_eq!(
            list_artifacts(&pool).await.unwrap()[0].title,
            "Recovered take"
        );
        assert_eq!(
            get_project(&pool, "film-one")
                .await
                .unwrap()
                .unwrap()
                .document["artifactIds"],
            json!([])
        );
    }

    #[tokio::test]
    async fn stale_memberships_cannot_remove_a_new_attachment_during_a_rename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(
            &pool,
            request(None, json!({"schemaVersion":1,"artifactIds":["clip.mp4"]})),
        )
        .await
        .unwrap();
        let mut second = request(None, json!({"schemaVersion":1,"artifactIds":[]}));
        second.id = "film-two".into();
        save_project(&pool, second).await.unwrap();
        organize_artifact(
            &pool,
            OrganizeArtifactRequest {
                id: "clip.mp4".into(),
                title: "First title".into(),
                project_ids: vec!["film-one".into(), "film-two".into()],
                expected_project_ids: vec!["film-one".into()],
                expected_title: "".into(),
            },
        )
        .await
        .unwrap();
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("Renamed".into()),
                project_ids: None,
                generation: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            organize_artifact(
                &pool,
                OrganizeArtifactRequest {
                    id: "clip.mp4".into(),
                    title: "First title".into(),
                    project_ids: vec!["film-one".into(), "film-two".into()],
                    expected_project_ids: vec!["film-one".into(), "film-two".into()],
                    expected_title: "First title".into(),
                },
            )
            .await
            .unwrap_err(),
            CONFLICT
        );
        assert_eq!(
            organize_artifact(
                &pool,
                OrganizeArtifactRequest {
                    id: "clip.mp4".into(),
                    title: "Stale rename".into(),
                    project_ids: vec!["film-one".into()],
                    expected_project_ids: vec!["film-one".into()],
                    expected_title: "First title".into(),
                },
            )
            .await
            .unwrap_err(),
            CONFLICT
        );
        let metadata = list_artifacts(&pool).await.unwrap();
        assert_eq!(metadata[0].title, "Renamed");
        assert_eq!(metadata[0].project_ids, vec!["film-one", "film-two"]);
    }

    #[tokio::test]
    async fn creating_a_copy_registers_its_media_without_replacing_provenance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("First take".into()),
                project_ids: Some(vec!["original".into()]),
                generation: Some(json!({"prompt":"A stage"})),
            },
        )
        .await
        .unwrap();
        save_project(
            &pool,
            request(
                None,
                json!({"schemaVersion":1,"artifactIds":["clip.mp4","still.png"]}),
            ),
        )
        .await
        .unwrap();
        let metadata = list_artifacts(&pool).await.unwrap();
        assert_eq!(metadata[0].title, "First take");
        assert_eq!(metadata[0].project_ids, vec!["film-one", "original"]);
        assert_eq!(
            metadata[0].generation.as_ref().unwrap()["prompt"],
            "A stage"
        );
        assert_eq!(metadata[1].project_ids, vec!["film-one"]);
    }

    #[tokio::test]
    async fn failed_membership_registration_rolls_back_project_creation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("First take".into()),
                project_ids: Some(vec!["original".into()]),
                generation: None,
            },
        )
        .await
        .unwrap();
        query("CREATE TRIGGER reject_membership BEFORE UPDATE ON studio_artifact_metadata WHEN NEW.id = 'clip.mp4' BEGIN SELECT RAISE(ABORT, 'blocked'); END")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            save_project(
                &pool,
                request(None, json!({"schemaVersion":1,"artifactIds":["clip.mp4"]})),
            )
            .await
            .unwrap_err(),
            STORAGE_ERROR
        );
        assert!(get_project(&pool, "film-one").await.unwrap().is_none());
        assert_eq!(
            list_artifacts(&pool).await.unwrap()[0].project_ids,
            vec!["original"]
        );
    }

    #[tokio::test]
    async fn organizing_rolls_back_all_project_updates_on_a_later_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        save_project(
            &pool,
            request(None, json!({"schemaVersion":1,"artifactIds":["clip.mp4"]})),
        )
        .await
        .unwrap();
        let mut second = request(None, json!({"schemaVersion":1,"artifactIds":[]}));
        second.id = "film-two".into();
        save_project(&pool, second).await.unwrap();
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: Some("Old title".into()),
                project_ids: Some(vec!["film-one".into()]),
                generation: None,
            },
        )
        .await
        .unwrap();
        query("CREATE TRIGGER reject_second BEFORE UPDATE ON studio_projects WHEN NEW.id = 'film-two' BEGIN SELECT RAISE(ABORT, 'blocked'); END")
            .execute(&pool)
            .await
            .unwrap();

        assert_eq!(
            organize_artifact(
                &pool,
                OrganizeArtifactRequest {
                    id: "clip.mp4".into(),
                    title: "New title".into(),
                    project_ids: vec!["film-two".into()],
                    expected_project_ids: vec!["film-one".into()],
                    expected_title: "Old title".into(),
                },
            )
            .await
            .unwrap_err(),
            STORAGE_ERROR
        );
        assert_eq!(
            get_project(&pool, "film-one")
                .await
                .unwrap()
                .unwrap()
                .document["artifactIds"],
            json!(["clip.mp4"])
        );
        assert_eq!(
            get_project(&pool, "film-two")
                .await
                .unwrap()
                .unwrap()
                .document["artifactIds"],
            json!([])
        );
        let metadata = list_artifacts(&pool).await.unwrap();
        assert_eq!(metadata[0].title, "Old title");
        assert_eq!(metadata[0].project_ids, vec!["film-one"]);
    }
    #[tokio::test]
    async fn a_landed_render_is_filed_once_and_measures_join_it() {
        let dir = tempfile::tempdir().expect("dir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        let landed =
            json!({ "id": "clip.mp4", "kind": "video", "prompt": "A tram", "model": "kling" });
        record_landed(&pool, "clip.mp4", &landed, None)
            .await
            .expect("filed");
        // The webview's own filing is richer, and a late landing never undoes it.
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: None,
                project_ids: None,
                generation: Some(json!({ "id": "clip.mp4", "kind": "video", "prompt": "A tram", "parentId": "a.mp4" })),
            },
        )
        .await
        .expect("saved");
        record_landed(&pool, "clip.mp4", &landed, None)
            .await
            .expect("filed again");
        merge_measures(
            &pool,
            "clip.mp4",
            &json!({ "durationMs": 5200, "width": 1280, "prompt": "hijack" }),
        )
        .await
        .expect("measured");
        let all = list_artifacts(&pool).await.expect("list");
        let generation = all[0].generation.clone().expect("generation");
        assert_eq!(generation["parentId"], "a.mp4");
        assert_eq!(generation["durationMs"], 5200);
        assert_eq!(generation["width"], 1280);
        // A measure cannot rewrite what was asked for.
        assert_eq!(generation["prompt"], "A tram");
    }

    #[tokio::test]
    async fn a_late_filing_keeps_the_landing_date_and_the_measures() {
        let dir = tempfile::tempdir().expect("dir");
        let pool = open_database(&dir.path().join("studio.sqlite")).await;
        let landed =
            json!({ "id": "clip.mp4", "kind": "video", "prompt": "A tram", "createdAt": 1_000 });
        record_landed(&pool, "clip.mp4", &landed, None)
            .await
            .expect("filed");
        merge_measures(&pool, "clip.mp4", &json!({ "durationMs": 5200 }))
            .await
            .expect("measured");
        // The webview files the same render at its next launch, much later.
        save_artifact(
            &pool,
            SaveArtifactRequest {
                id: "clip.mp4".into(),
                title: None,
                project_ids: None,
                generation: Some(
                    json!({ "id": "clip.mp4", "kind": "video", "prompt": "A tram", "createdAt": 9_000 }),
                ),
            },
        )
        .await
        .expect("saved");
        let all = list_artifacts(&pool).await.expect("list");
        let generation = all[0].generation.clone().expect("generation");
        assert_eq!(generation["createdAt"], 1_000);
        assert_eq!(generation["durationMs"], 5200);
    }

    /// The whole schema, migration 111 included.
    async fn migrated() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("memory db");
        crate::db::migrations::run_migrations(&pool)
            .await
            .expect("migrations");
        pool
    }

    async fn stored_members(pool: &SqlitePool, id: &str) -> Option<Vec<String>> {
        let raw: Option<String> =
            query("SELECT project_ids FROM studio_artifact_metadata WHERE id = ?")
                .bind(id)
                .fetch_optional(pool)
                .await
                .expect("read")
                .map(|row| row.get("project_ids"));
        raw.map(|raw| serde_json::from_str(&raw).expect("json"))
    }

    #[tokio::test]
    async fn a_queued_render_lands_in_its_project_without_touching_the_project() {
        let pool = migrated().await;
        let saved = save_project(&pool, request(None, json!({ "schemaVersion": 1 })))
            .await
            .expect("project");
        let landed = json!({ "id": "fox.png", "kind": "image", "prompt": "A fox" });
        record_landed(&pool, "fox.png", &landed, Some("film-one"))
            .await
            .expect("filed");
        assert_eq!(
            stored_members(&pool, "fox.png").await,
            Some(vec!["film-one".to_owned()])
        );
        // Filing it again (a resume delivering twice) adds nothing.
        record_landed(&pool, "fox.png", &landed, Some("film-one"))
            .await
            .expect("filed again");
        assert_eq!(
            stored_members(&pool, "fox.png").await,
            Some(vec!["film-one".to_owned()])
        );
        // No revision was taken: an editor open on the project saves on.
        let project = get_project(&pool, "film-one")
            .await
            .expect("get")
            .expect("there");
        assert_eq!(project.summary.revision, saved.summary.revision);
        // The gallery and the project's media both see it.
        let listed = list_artifacts(&pool).await.expect("list");
        assert_eq!(listed[0].project_ids, vec!["film-one"]);
        assert_eq!(
            listed[0].generation.as_ref().expect("generation")["prompt"],
            "A fox"
        );
    }

    /// The home takes back the "Untitled project" it made for a render that
    /// failed. Rust may have filed the render into it first without taking a
    /// revision, so the revision alone cannot tell: the take-back asks for an
    /// empty project, and a project that holds a file stays.
    #[tokio::test]
    async fn a_take_back_leaves_a_project_a_file_landed_in() {
        let pool = migrated().await;
        let saved = save_project(&pool, request(None, json!({ "schemaVersion": 1 })))
            .await
            .expect("project");
        let landed = json!({ "id": "fox.png", "kind": "image" });
        record_landed(&pool, "fox.png", &landed, Some("film-one"))
            .await
            .expect("filed");
        let take_back = || DeleteProjectRequest {
            id: "film-one".into(),
            expected_revision: saved.summary.revision,
            only_if_empty: true,
        };
        assert_eq!(
            delete_project(&pool, take_back()).await.unwrap_err(),
            NOT_EMPTY
        );
        assert!(get_project(&pool, "film-one").await.unwrap().is_some());
        assert_eq!(
            stored_members(&pool, "fox.png").await,
            Some(vec!["film-one".to_owned()])
        );
        // Emptied, the same take-back goes through.
        query("UPDATE studio_artifact_metadata SET project_ids = '[]'")
            .execute(&pool)
            .await
            .expect("empty it");
        delete_project(&pool, take_back())
            .await
            .expect("taken back");
        assert!(get_project(&pool, "film-one").await.unwrap().is_none());
        // A project whose own list names a file is not empty either.
        let listed = save_project(
            &pool,
            request(
                None,
                json!({ "schemaVersion": 1, "artifactIds": ["fox.png"] }),
            ),
        )
        .await
        .expect("project with a file");
        // Only the project's own list names it: no native membership left.
        query("UPDATE studio_artifact_metadata SET project_ids = '[]'")
            .execute(&pool)
            .await
            .expect("empty the memberships");
        let refused = delete_project(
            &pool,
            DeleteProjectRequest {
                id: "film-one".into(),
                expected_revision: listed.summary.revision,
                only_if_empty: true,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refused, NOT_EMPTY);
    }

    /// An unreadable membership loses the filing, not the prompt the file
    /// was made with.
    #[tokio::test]
    async fn an_unreadable_membership_still_records_the_generation() {
        let pool = migrated().await;
        save_project(&pool, request(None, json!({ "schemaVersion": 1 })))
            .await
            .expect("project");
        query("INSERT INTO studio_artifact_metadata (id, title, project_ids) VALUES ('fox.png', '', 'broken')")
            .execute(&pool)
            .await
            .expect("seed");
        let landed = json!({ "id": "fox.png", "kind": "image", "prompt": "A fox" });
        record_landed(&pool, "fox.png", &landed, Some("film-one"))
            .await
            .expect("recorded");
        let generation: String =
            query("SELECT generation FROM studio_artifact_metadata WHERE id = 'fox.png'")
                .fetch_one(&pool)
                .await
                .expect("row")
                .get("generation");
        assert!(generation.contains("A fox"));
    }

    #[tokio::test]
    async fn a_render_whose_project_was_deleted_stays_in_the_gallery_alone() {
        let pool = migrated().await;
        let landed = json!({ "id": "fox.png", "kind": "image", "prompt": "A fox" });
        record_landed(&pool, "fox.png", &landed, Some("film-gone"))
            .await
            .expect("filed");
        assert_eq!(stored_members(&pool, "fox.png").await, Some(vec![]));
        // An id no project can have is ignored the same way, not an error.
        record_landed(&pool, "fox.png", &landed, Some("../etc"))
            .await
            .expect("filed");
        assert_eq!(stored_members(&pool, "fox.png").await, Some(vec![]));
    }

    #[tokio::test]
    async fn the_membership_pass_copies_documents_once_and_changes_nothing_twice() {
        let pool = migrated().await;
        // Projects as a build before migration 111 left them: the membership
        // in the document only. The odd one was written by hand, saving
        // refuses it now, and the pass must step over it rather than fail.
        for (id, document) in [
            (
                "film-one",
                r#"{"schemaVersion":1,"artifactIds":["clip.mp4","fox.png"]}"#,
            ),
            (
                "film-two",
                r#"{"schemaVersion":1,"artifactIds":["clip.mp4"]}"#,
            ),
            (
                "film-odd",
                r#"{"schemaVersion":1,"artifactIds":{"a":"x.png"}}"#,
            ),
        ] {
            query("INSERT INTO studio_projects (id, name, archived, revision, updated_at, document) VALUES (?, 'Film', 0, 1, 't', ?)")
                .bind(id)
                .bind(document)
                .execute(&pool)
                .await
                .expect("project");
        }
        // One file already knew one of its projects, and one more of its own.
        query("INSERT INTO studio_artifact_metadata (id, title, project_ids) VALUES ('clip.mp4', 'Tram', '[\"film-two\",\"film-zed\"]')")
            .execute(&pool)
            .await
            .expect("seed");
        let pass = crate::db::migrations::split_sql_statements(include_str!(
            "../migrations/111_media_job_project.sql"
        ));
        for round in 0..2 {
            for statement in pass.iter().skip(1) {
                // The statements of a migration file shipped in the binary.
                query(sqlx::sql_str::AssertSqlSafe(statement.as_str()))
                    .execute(&pool)
                    .await
                    .expect("pass");
            }
            assert_eq!(
                stored_members(&pool, "clip.mp4").await,
                Some(vec![
                    "film-one".into(),
                    "film-two".into(),
                    "film-zed".into()
                ]),
                "round {round}"
            );
            assert_eq!(
                stored_members(&pool, "fox.png").await,
                Some(vec!["film-one".into()])
            );
            assert_eq!(
                stored_members(&pool, "x.png").await,
                None,
                "not an array: left alone"
            );
        }
        let title: String =
            query("SELECT title FROM studio_artifact_metadata WHERE id = 'clip.mp4'")
                .fetch_one(&pool)
                .await
                .expect("title")
                .get("title");
        assert_eq!(title, "Tram");
        // No project document was rewritten.
        let project = get_project(&pool, "film-one")
            .await
            .expect("get")
            .expect("there");
        assert_eq!(project.summary.revision, 1);
    }
}
