//! Where the person's answers about a folder are kept (lot C3.2): a file of
//! the app's data folder, beside the code rules and the checks'
//! confirmations, outside the runtime's jail and never in the folder itself.
//! One answer a folder: the fingerprint it was given for, and whether the
//! person trusted the folder or chose to keep it read only.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file, in the app's data folder (the runtime's home's parent).
pub const FILE_NAME: &str = "code-project-trust.json";
/// The most folders remembered; the oldest answers go first.
pub const MAX_PROJECTS: usize = 1024;
/// The largest file read back.
const MAX_FILE: u64 = 1024 * 1024;

/// The person's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Trusted,
    ReadOnly,
}

/// One folder's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The folder, canonical.
    pub folder: String,
    pub fingerprint: String,
    pub choice: Choice,
    pub at: String,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    projects: Vec<Record>,
}

/// Every answer in `file`; an absent, unreadable or oversized file holds
/// none (nothing is trusted).
#[must_use]
pub fn read(file: &Path) -> Vec<Record> {
    let Ok(meta) = std::fs::metadata(file) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Vec::new();
    }
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<File>(&text).ok())
        .map(|file| file.projects)
        .unwrap_or_default()
}

/// The answer for `folder` (canonical), if any.
#[must_use]
pub fn find(file: &Path, folder: &Path) -> Option<Record> {
    let folder = folder.to_string_lossy();
    read(file)
        .into_iter()
        .rev()
        .find(|record| record.folder == folder)
}

/// Whether `file` would sit inside `folder`: the answer is never kept in
/// the folder it is about, where the folder's own content (or the agent)
/// could write it.
fn inside(file: &Path, folder: &Path) -> bool {
    let parent = file.parent().unwrap_or(file);
    let parent: PathBuf = parent
        .canonicalize()
        .unwrap_or_else(|_| parent.to_path_buf());
    let folder = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    parent.starts_with(&folder)
}

/// Keeps `choice` for `folder` (canonical) at `fingerprint` in `file`, in
/// place of any earlier answer for it. Owner only, replaced atomically.
pub fn record(
    file: &Path,
    folder: &Path,
    fingerprint: &str,
    choice: Choice,
) -> Result<Record, String> {
    if inside(file, folder) {
        return Err("the answer would be kept inside the folder it is about".to_string());
    }
    let folder_text = folder.to_string_lossy().into_owned();
    let mut projects = read(file);
    projects.retain(|record| record.folder != folder_text);
    let record = Record {
        folder: folder_text,
        fingerprint: fingerprint.to_string(),
        choice,
        at: chrono::Utc::now().to_rfc3339(),
    };
    projects.push(record.clone());
    if projects.len() > MAX_PROJECTS {
        let extra = projects.len() - MAX_PROJECTS;
        projects.drain(..extra);
    }
    let body = serde_json::to_string_pretty(&File { projects }).map_err(|e| e.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let temp = file.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, body).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temp, file).map_err(|error| error.to_string())?;
    Ok(record)
}
