//! Other repositories as references (lot C3.3): the `references` key of a
//! trusted folder's `opencode.json` (or `.jsonc`, at its top or in
//! `.opencode/`), `{ alias: {path} | {repository, branch} }`.
//!
//! A `path` names a folder on the disk; a `repository` is copied (a
//! shallow `git clone` of an `https` address, nothing else) into the app's
//! cache, outside the folder and outside what the jail may write, and made
//! read-only. Cited `@alias/file`, a reference is a path out of the
//! project: reading it passes the code rules' `external_directory`, as any
//! other.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::Digest as _;

use crate::code::trust::Inventory;

/// The cache folder, in the app's data folder.
pub const CACHE_DIR: &str = "code-references";
/// The longest a copy may take.
const CLONE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// The files whose `references` count, spelled as the disk answered to
/// them (top-level files are compared case-blind: missing one only reads
/// fewer references).
const TOP_FILES: &[&str] = &["opencode.json", "opencode.jsonc"];
const AGENT_FILES: &[&str] = &[".opencode/opencode.json", ".opencode/opencode.jsonc"];

/// One reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub alias: String,
    /// `path` or `repository`.
    pub kind: &'static str,
    /// What the file says (a path, or the address and branch).
    pub source: String,
    /// The folder it is read from, once it exists.
    pub root: Option<String>,
    pub ready: bool,
    #[serde(skip)]
    pub repository: Option<(String, Option<String>)>,
}

fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 40
        && alias
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Whether `url` may be copied: `https`, a host, no credentials, nothing
/// that git would read as an option.
#[must_use]
pub fn allowed_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed.host_str().is_some_and(|host| !host.is_empty())
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && !url.starts_with('-')
}

fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 200
        && !branch.starts_with('-')
        && !branch.contains("..")
        && branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
}

/// Where a repository reference is cached.
#[must_use]
pub fn cache_for(data_dir: &Path, url: &str, branch: Option<&str>) -> PathBuf {
    let digest = sha2::Sha256::digest(format!("{url}\n{}", branch.unwrap_or("")).as_bytes());
    let name: String = digest
        .iter()
        .take(10)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    data_dir.join(CACHE_DIR).join(name)
}

/// The references a trusted folder declares, resolved against `root`
/// (paths) and `data_dir` (the cache). An entry Sub Rosa cannot read is
/// left out.
#[must_use]
pub fn list(granted: &Inventory, root: &Path, data_dir: &Path) -> Vec<Reference> {
    let mut found: BTreeMap<String, Reference> = BTreeMap::new();
    for item in &granted.items {
        let top =
            !item.path.contains('/') && TOP_FILES.contains(&item.path.to_lowercase().as_str());
        let nested = item
            .known_path
            .as_deref()
            .is_some_and(|known| AGENT_FILES.contains(&known));
        if !top && !nested {
            continue;
        }
        let Some(text) = granted
            .bytes(&item.path)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
        else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(
            &crate::code::trust::inventory::strip_json_comments(text),
        ) else {
            continue;
        };
        let Some(map) = value
            .get("references")
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        for (alias, entry) in map {
            if !valid_alias(alias) || found.contains_key(alias) {
                continue;
            }
            if let Some(reference) = read_entry(alias, entry, root, data_dir) {
                found.insert(alias.clone(), reference);
            }
        }
    }
    found.into_values().collect()
}

fn read_entry(
    alias: &str,
    entry: &serde_json::Value,
    root: &Path,
    data_dir: &Path,
) -> Option<Reference> {
    let entry = entry.as_object()?;
    if let Some(path) = entry.get("path").and_then(serde_json::Value::as_str) {
        let folder = if Path::new(path).is_absolute() {
            PathBuf::from(path)
        } else {
            root.join(path)
        };
        let resolved = folder.canonicalize().ok().filter(|folder| folder.is_dir());
        return Some(Reference {
            alias: alias.to_string(),
            kind: "path",
            source: path.to_string(),
            ready: resolved.is_some(),
            root: resolved.map(|folder| folder.to_string_lossy().into_owned()),
            repository: None,
        });
    }
    let url = entry
        .get("repository")
        .and_then(serde_json::Value::as_str)?;
    let branch = match entry.get("branch") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(branch)) if valid_branch(branch) => Some(branch.clone()),
        Some(_) => return None,
    };
    if !allowed_url(url) {
        return None;
    }
    let cache = cache_for(data_dir, url, branch.as_deref());
    let ready = cache.join(".git").is_dir();
    Some(Reference {
        alias: alias.to_string(),
        kind: "repository",
        source: match &branch {
            Some(branch) => format!("{url} ({branch})"),
            None => url.to_string(),
        },
        root: ready.then(|| cache.to_string_lossy().into_owned()),
        ready,
        repository: Some((url.to_string(), branch)),
    })
}

/// The folders of the references that are ready, by alias.
#[must_use]
pub fn folders(references: &[Reference]) -> BTreeMap<String, PathBuf> {
    references
        .iter()
        .filter_map(|reference| {
            reference
                .root
                .as_ref()
                .map(|root| (reference.alias.clone(), PathBuf::from(root)))
        })
        .collect()
}

/// Copies every repository reference not cached yet. Returns how many
/// could not be copied.
pub fn sync(references: &[Reference], data_dir: &Path) -> usize {
    let mut failed = 0;
    for reference in references {
        let Some((url, branch)) = &reference.repository else {
            continue;
        };
        if reference.ready {
            continue;
        }
        let dest = cache_for(data_dir, url, branch.as_deref());
        if clone_into(url, branch.as_deref(), &dest, "https", None).is_err() {
            failed += 1;
        }
    }
    failed
}

/// A shallow copy of `url` (`branch`) into `dest`, by git with no system
/// or global configuration, no hooks, no links, no prompt, and only the
/// `protocol` given; then every file and folder of it made read-only.
/// `home` is the `HOME` git sees (the person's when none: tests give one
/// whose configuration would run something, which must stay unread).
pub(crate) fn clone_into(
    url: &str,
    branch: Option<&str>,
    dest: &Path,
    protocol: &str,
    home: Option<&Path>,
) -> Result<(), String> {
    let parent = dest.parent().ok_or("no cache folder")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temp = parent.join(format!(".clone-{}", uuid::Uuid::new_v4().simple()));
    let mut command = std::process::Command::new("git");
    command
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "core.symlinks=false"])
        .args(["-c", "protocol.allow=never"])
        .arg("-c")
        .arg(format!("protocol.{protocol}.allow=always"))
        .args(["clone", "--depth", "1", "--single-branch", "--no-tags"]);
    if let Some(branch) = branch {
        command.args(["--branch", branch]);
    }
    command
        .arg("--")
        .arg(url)
        .arg(&temp)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        // Never read: a talkative server must not fill a pipe nobody empties.
        .stderr(std::process::Stdio::null());
    if let Some(home) = home {
        command.env("HOME", home).env_remove("XDG_CONFIG_HOME");
    }
    let child = command.spawn().map_err(|error| error.to_string())?;
    let finished = wait_within(child, CLONE_TIMEOUT);
    if !finished {
        let _ = std::fs::remove_dir_all(&temp);
        return Err("the copy did not finish in time".to_string());
    }
    if !temp.join(".git").is_dir() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err("the copy failed".to_string());
    }
    read_only(&temp);
    std::fs::rename(&temp, dest).map_err(|error| {
        let _ = std::fs::remove_dir_all(&temp);
        error.to_string()
    })
}

/// Waits for the app's own `child`, stopping it past `limit`. Whether it
/// ended successfully.
fn wait_within(mut child: std::process::Child, limit: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Every file and folder under `dir` without its write bits.
fn read_only(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                read_only(&path);
            }
            if !meta.file_type().is_symlink() {
                let mode = meta.permissions().mode() & !0o222;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
            }
        }
        if let Ok(meta) = std::fs::metadata(dir) {
            let mode = meta.permissions().mode() & !0o222;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}
