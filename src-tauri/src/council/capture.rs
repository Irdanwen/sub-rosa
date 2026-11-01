//! The council's capture of the working folder (ADR-0124, addenda of
//! 2026-11-03 and 2026-11-04).
//!
//! The base of a verdict is what the app itself recorded when the agent
//! took the mandate, and what a later capture leaves out is decided then,
//! once:
//!
//! - **at the bind**, the folder is snapshotted into the app's shadow store
//!   and pinned (`council/<mandate>`); the paths the repository's rules
//!   left out are frozen (`Store::freeze`), and the record keeps the nested
//!   repositories, and a manifest of what was left out (path, size,
//!   modification time, inode; capped);
//! - **at the verdict**, the bind's tree is read into an index of its own and
//!   the folder is snapshotted with the frozen list (`snapshot_frozen`): a
//!   rule the agent wrote since (a `.gitignore`, an `info/exclude`) hides
//!   nothing. A repository that appeared since is not left out in silence:
//!   its files are listed, read through descriptors (names, sizes,
//!   `sha256`, capped). What was left out at the bind is compared with the
//!   manifest, and the names that changed are given.
//!
//! The content of a file shaped like a secret (`.env`, keys, credentials,
//! dotfiles) is never put in the evidence: it is only named.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::code::timeline::Store;

/// How many entries the manifest of what was left out keeps.
const MANIFEST_CAP: usize = 20_000;
/// How many files of a repository that appeared are listed, and how much
/// of them is read to hash it.
const APPEARED_FILES_CAP: usize = 200;
const APPEARED_BYTES_CAP: u64 = 64 * 1024 * 1024;

/// What the bind recorded, besides the pinned tree.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Bound {
    pub tree: String,
    pub nested: Vec<String>,
    /// (path, size, modification time in ns, inode) of what was left out.
    pub manifest: Vec<(String, u64, u128, u64)>,
    pub manifest_cut: bool,
    pub bound_at: String,
}

/// Why there is no capture to compare with.
#[derive(Debug)]
pub enum Failure {
    /// Git older than 2.42: it cannot be kept from reading the agent's
    /// attributes.
    GitTooOld,
    /// The capture could not be made or read back.
    Failed(String),
}

impl Failure {
    pub fn reason(&self) -> String {
        match self {
            Self::GitTooOld => "git is older than 2.42, which the app needs to read the folder without the agent's attributes".to_string(),
            Self::Failed(reason) => reason.clone(),
        }
    }
}

fn store_for(folder: &Path, data_dir: &Path) -> Result<Store, Failure> {
    let folder =
        std::fs::canonicalize(folder).map_err(|error| Failure::Failed(error.to_string()))?;
    Store::open(&data_dir.join(crate::code::timeline::TIMELINE_DIR), &folder)
        .map_err(|error| Failure::Failed(error.message))
}

fn record_path(store: &Store, mandate: &str) -> PathBuf {
    let hash = crate::code::timeline::shadow::sha_hex(mandate.as_bytes());
    store
        .dir()
        .join("council")
        .join(format!("{}.json", &hash[..32]))
}

fn frozen_key(mandate: &str) -> String {
    let hash = crate::code::timeline::shadow::sha_hex(mandate.as_bytes());
    format!("council-{}", &hash[..32])
}

/// The pin a sitting keeps its base under.
pub(crate) fn pin_name(mandate: &str) -> String {
    let hash = crate::code::timeline::shadow::sha_hex(mandate.as_bytes());
    format!("council/{}", &hash[..32])
}

/// Every file under the frozen paths, walked through descriptors (rebuilt
/// folders skipped): (path, size, mtime ns, inode), capped.
fn manifest(folder: &Path, frozen: &BTreeSet<String>) -> (Vec<(String, u64, u128, u64)>, bool) {
    use crate::code::confined::{Kind, Root, Visit};
    let mut entries = Vec::new();
    let mut cut = false;
    let Ok(root) = Root::open(folder) else {
        return (entries, cut);
    };
    let stamp = |modified: Option<std::time::SystemTime>| {
        modified
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_nanos())
    };
    for path in frozen {
        let bare = path.trim_end_matches('/');
        if bare
            .split('/')
            .any(crate::code::timeline::shadow::is_rebuilt)
        {
            continue;
        }
        if !path.ends_with('/') {
            if let Ok(Kind::File) = root.kind(bare) {
                let meta = std::fs::symlink_metadata(folder.join(bare)).ok();
                let size = meta.as_ref().map_or(0, std::fs::Metadata::len);
                let modified = meta.as_ref().and_then(|meta| meta.modified().ok());
                #[cfg(unix)]
                let inode = meta.as_ref().map_or(0, std::os::unix::fs::MetadataExt::ino);
                #[cfg(not(unix))]
                let inode = 0;
                entries.push((bare.to_string(), size, stamp(modified), inode));
            }
            continue;
        }
        let Some(inside) = root.folder(bare) else {
            continue;
        };
        let _ = inside.visit(|found| {
            if entries.len() >= MANIFEST_CAP {
                cut = true;
                return Visit::Stop;
            }
            if crate::code::timeline::shadow::is_rebuilt(found.leaf()) {
                return Visit::Skip;
            }
            if found.kind == Kind::File {
                entries.push((
                    format!("{bare}/{}", found.name),
                    found.size,
                    stamp(found.modified),
                    found.inode,
                ));
            }
            Visit::Descend
        });
        if cut {
            break;
        }
    }
    (entries, cut)
}

/// Captures the folder for the mandate `mandate`: the base the verdict
/// compares with. Returns the tree.
pub fn bind(folder: &Path, data_dir: &Path, mandate: &str) -> Result<String, Failure> {
    if !crate::code::repo_git::attribute_source_supported() {
        return Err(Failure::GitTooOld);
    }
    let store = store_for(folder, data_dir)?;
    let failed = |error: crate::domain::types::AppError| Failure::Failed(error.message);
    let tree = store.snapshot().map_err(failed)?;
    store.pin(&pin_name(mandate), &tree).map_err(failed)?;
    let frozen = store.freeze(&frozen_key(mandate)).map_err(failed)?;
    let (manifest, manifest_cut) = manifest(store.folder(), &frozen);
    let mut nested: BTreeSet<String> = store.nested().into_iter().collect();
    nested.extend(repositories_in(store.folder(), &frozen));
    let bound = Bound {
        tree: tree.clone(),
        nested: nested.into_iter().collect(),
        manifest,
        manifest_cut,
        bound_at: chrono::Utc::now().to_rfc3339(),
    };
    let path = record_path(&store, mandate);
    std::fs::create_dir_all(path.parent().unwrap_or(store.dir()))
        .map_err(|error| Failure::Failed(error.to_string()))?;
    std::fs::write(
        &path,
        serde_json::to_vec(&bound).map_err(|error| Failure::Failed(error.to_string()))?,
    )
    .map_err(|error| Failure::Failed(error.to_string()))?;
    Ok(tree)
}

/// A repository that appeared in the folder after the bind: its files.
pub struct Appeared {
    pub path: String,
    /// (name, size, sha256 or `None` past the reading cap, whether it
    /// differs from the bind's capture).
    pub files: Vec<(String, u64, Option<String>, bool)>,
    pub cut: bool,
}

/// What changed since the bind.
pub struct Compared {
    pub changed: usize,
    pub stat: Option<String>,
    pub patch: Option<String>,
    pub appeared: Vec<Appeared>,
    /// Names, among what was left out at the bind, that changed since.
    pub ignored_changed: Vec<String>,
    pub manifest_cut: bool,
}

const MAX_STAT_BYTES: u64 = 1024 * 1024;
const MAX_DIFF_BYTES: u64 = 16 * 1024 * 1024;

/// The folder now against the bind's capture for `mandate`.
pub fn compare(
    folder: &Path,
    data_dir: &Path,
    mandate: &str,
    base: &str,
) -> Result<Compared, Failure> {
    if !crate::code::repo_git::attribute_source_supported() {
        return Err(Failure::GitTooOld);
    }
    let store = store_for(folder, data_dir)?;
    let failed = |error: crate::domain::types::AppError| Failure::Failed(error.message);
    let bound: Bound = std::fs::read(record_path(&store, mandate))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| Failure::Failed("the record of the capture is missing".to_string()))?;
    if bound.tree != base {
        return Err(Failure::Failed(
            "the capture's record names another tree".to_string(),
        ));
    }
    let frozen = store
        .frozen(&frozen_key(mandate))
        .ok_or_else(|| Failure::Failed("the capture's frozen rules are missing".to_string()))?;
    // The bind's tree, in an index of its own, then the folder over it with
    // the frozen rules: nothing the agent wrote since decides what is left
    // out.
    let index = store
        .dir()
        .join(format!("council-index-{}", uuid::Uuid::new_v4().simple()));
    let scratch = store.with_index(index.clone());
    let now = scratch
        .read_into_index(base)
        .and_then(|()| scratch.snapshot_frozen(&frozen));
    let _ = std::fs::remove_file(&index);
    let now = now.map_err(failed)?;
    let changes = store.diff(base, &now).map_err(failed)?;
    let stat = store
        .diff_text(base, &now, true, MAX_STAT_BYTES)
        .map_err(failed)?;
    let patch = store
        .diff_text(base, &now, false, MAX_DIFF_BYTES)
        .map_err(failed)?;
    // Every folder holding a `.git` entry now (git silently skips one
    // without a commit, so the store's own list is not enough), found by a
    // walk through descriptors, plus those the snapshot dropped.
    let bound_nested: BTreeSet<String> = bound.nested.iter().cloned().collect();
    let mut repositories = repositories_in(store.folder(), &frozen);
    repositories.extend(scratch.nested());
    let appeared = repositories
        .into_iter()
        .filter(|path| !bound_nested.contains(path))
        .map(|path| appeared(&store, base, &path))
        .collect();
    let (now_manifest, now_cut) = manifest(store.folder(), &frozen);
    Ok(Compared {
        changed: changes.len(),
        stat,
        patch,
        appeared,
        ignored_changed: manifest_changes(&bound.manifest, &now_manifest),
        manifest_cut: bound.manifest_cut || now_cut,
    })
}

/// Every folder under `folder` that holds a `.git` entry (a folder, a file,
/// a link), walked through descriptors, outside what was left out at the
/// bind and the rebuilt folders.
fn repositories_in(folder: &Path, frozen: &BTreeSet<String>) -> BTreeSet<String> {
    use crate::code::confined::{Kind, Root, Visit};
    let mut found = BTreeSet::new();
    let Ok(root) = Root::open(folder) else {
        return found;
    };
    let mut seen = 0usize;
    let _ = root.visit(|entry| {
        seen += 1;
        if seen > 200_000 {
            return Visit::Stop;
        }
        if entry.leaf() == ".git" || crate::code::timeline::shadow::is_rebuilt(entry.leaf()) {
            return Visit::Skip;
        }
        if frozen.iter().any(|path| {
            let path = path.trim_end_matches('/');
            entry.name == path || entry.name.starts_with(&format!("{path}/"))
        }) {
            return Visit::Skip;
        }
        if entry.kind == Kind::Folder
            && root
                .kind(&format!("{}/.git", entry.name))
                .is_ok_and(|kind| kind != Kind::Missing)
        {
            found.insert(entry.name.clone());
            return Visit::Skip;
        }
        Visit::Descend
    });
    found
}

/// The names added, removed or changed between two manifests.
fn manifest_changes(
    before: &[(String, u64, u128, u64)],
    after: &[(String, u64, u128, u64)],
) -> Vec<String> {
    let before: BTreeMap<&str, (u64, u128, u64)> = before
        .iter()
        .map(|(path, size, time, inode)| (path.as_str(), (*size, *time, *inode)))
        .collect();
    let after: BTreeMap<&str, (u64, u128, u64)> = after
        .iter()
        .map(|(path, size, time, inode)| (path.as_str(), (*size, *time, *inode)))
        .collect();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    for (path, stamp) in &after {
        if before.get(path) != Some(stamp) {
            names.insert(path);
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            names.insert(path);
        }
    }
    names.into_iter().map(str::to_string).collect()
}

/// The files of a repository that appeared at `path`, read through
/// descriptors: name, size, `sha256` (within the reading cap) and whether
/// the bind's capture had the same content there.
fn appeared(store: &Store, base: &str, path: &str) -> Appeared {
    use crate::code::confined::{Kind, Root, Visit};
    use sha2::Digest as _;
    let mut files = Vec::new();
    let mut cut = false;
    let mut read: u64 = 0;
    let Some(root) = Root::open(store.folder())
        .ok()
        .and_then(|root| root.folder(path))
    else {
        return Appeared {
            path: path.to_string(),
            files,
            cut,
        };
    };
    let mut found_files = Vec::new();
    let _ = root.visit(|found| {
        if found_files.len() >= APPEARED_FILES_CAP {
            cut = true;
            return Visit::Stop;
        }
        if found.leaf() == ".git" {
            return Visit::Skip;
        }
        if found.kind == Kind::File {
            found_files.push((found.name.clone(), found.size));
        }
        Visit::Descend
    });
    let names: Vec<String> = found_files
        .iter()
        .map(|(name, _)| format!("{path}/{name}"))
        .collect();
    let in_base = store.entries(base, &names).unwrap_or_default();
    for (name, size) in found_files {
        let full = format!("{path}/{name}");
        let content = (read + size <= APPEARED_BYTES_CAP)
            .then(|| root.read(&name, APPEARED_BYTES_CAP))
            .flatten();
        let (sha, differs) = match content {
            Some(bytes) => {
                read += bytes.len() as u64;
                let sha: String = sha2::Sha256::digest(&bytes)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                let mut header = format!("blob {}\0", bytes.len()).into_bytes();
                header.extend_from_slice(&bytes);
                let mut hasher = sha1_smol::Sha1::new();
                hasher.update(&header);
                let blob = hasher.digest().to_string();
                let differs = in_base.get(&full).is_none_or(|entry| entry.sha != blob);
                (Some(sha), differs)
            }
            None => {
                cut = true;
                (None, true)
            }
        };
        files.push((name, size, sha, differs));
    }
    Appeared {
        path: path.to_string(),
        files,
        cut,
    }
}

/// Whether a path is shaped like a secret: its content is never put in the
/// evidence, only its name. Any `.env` variant, keys and certificates
/// (`.pem`, `.key`, `.p12`, `.pfx`, `.jks`, `.keystore`, `.asc`, `.gpg`,
/// `id_*`), credential files (`credentials*`, `secrets*`, `.npmrc`,
/// `.netrc`, `.pypirc`, `.pgpass`, `.htpasswd`, `.git-credentials`,
/// `.dockercfg`, `kubeconfig`), anything under a credential folder (`.ssh`,
/// `.aws`, `.gnupg`, `.kube`, `.docker`), and every dotfile but a short list
/// of well-known configuration (`.gitignore`, `.gitattributes`, ...).
#[must_use]
pub fn shaped_like_a_secret(path: &str) -> bool {
    const SAFE_DOTFILES: &[&str] = &[
        ".gitignore",
        ".gitattributes",
        ".gitmodules",
        ".editorconfig",
        ".dockerignore",
        ".prettierrc",
        ".prettierignore",
        ".eslintrc",
        ".eslintignore",
        ".nvmrc",
        ".node-version",
        ".python-version",
        ".ruby-version",
        ".tool-versions",
        ".gitlab-ci.yml",
        ".clang-format",
        ".rustfmt.toml",
    ];
    const SAFE_DOT_FOLDERS: &[&str] = &[".github", ".gitlab", ".vscode", ".devcontainer", ".husky"];
    const SECRET_FOLDERS: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".docker", ".gcloud"];
    let parts: Vec<String> = path.split('/').map(str::to_ascii_lowercase).collect();
    if parts
        .iter()
        .any(|part| SECRET_FOLDERS.contains(&part.as_str()))
    {
        return true;
    }
    let Some(name) = parts.last() else {
        return false;
    };
    let folders = &parts[..parts.len() - 1];
    if name.starts_with(".env")
        || name.starts_with("id_")
        || name.starts_with("credentials")
        || name.starts_with("secrets")
        || name == "kubeconfig"
        || [
            ".npmrc",
            ".netrc",
            ".pypirc",
            ".pgpass",
            ".htpasswd",
            ".git-credentials",
            ".dockercfg",
        ]
        .contains(&name.as_str())
        || [
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".jks",
            ".keystore",
            ".asc",
            ".gpg",
            ".secret",
        ]
        .iter()
        .any(|ext| name.ends_with(ext))
    {
        return true;
    }
    let in_safe_folder = folders
        .iter()
        .any(|folder| SAFE_DOT_FOLDERS.contains(&folder.as_str()));
    let dotted_folder = folders
        .iter()
        .any(|folder| folder.starts_with('.') && !SAFE_DOT_FOLDERS.contains(&folder.as_str()));
    let dotfile = name.starts_with('.')
        && !SAFE_DOTFILES
            .iter()
            .any(|safe| name == safe || name.starts_with(&format!("{safe}.")));
    (dotfile && !in_safe_folder) || dotted_folder
}

/// The patch with the content of every file shaped like a secret taken
/// out; returns it and the names taken out.
#[must_use]
pub fn without_secrets(patch: &str) -> (String, Vec<String>) {
    let mut kept = String::with_capacity(patch.len());
    let mut taken = Vec::new();
    let mut skipping = false;
    for line in patch.split_inclusive('\n') {
        if let Some(header) = line.strip_prefix("diff --git a/") {
            let name = header
                .split(" b/")
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_string();
            skipping = shaped_like_a_secret(&name);
            if skipping {
                taken.push(name);
            }
        }
        if !skipping {
            kept.push_str(line);
        }
    }
    (kept, taken)
}

#[cfg(test)]
#[path = "capture_tests.rs"]
mod scenarios;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_shaped_names_are_recognised() {
        for secret in [
            ".env",
            "app/.env.production",
            "keys/server.pem",
            "tls.key",
            "id_ed25519",
            "home/.ssh/config",
            ".npmrc",
            "credentials.json",
            "cert.p12",
            ".git-credentials",
            ".secrets/token",
            ".bashrc",
        ] {
            assert!(shaped_like_a_secret(secret), "{secret}");
        }
        for plain in [
            "src/lib.rs",
            ".gitignore",
            ".github/workflows/ci.yml",
            "README.md",
            "keyboard.rs",
            ".prettierrc.json",
        ] {
            assert!(!shaped_like_a_secret(plain), "{plain}");
        }
    }

    #[test]
    fn a_patch_never_carries_a_secret_shaped_file() {
        let patch = "diff --git a/lib.rs b/lib.rs\n--- a/lib.rs\n+++ b/lib.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/.env b/.env\n--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-KEY=1\n+KEY=stolen\n";
        let (kept, taken) = without_secrets(patch);
        assert!(kept.contains("+b"));
        assert!(!kept.contains("stolen"));
        assert_eq!(taken, vec![".env"]);
    }
}
