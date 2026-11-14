//! The council's capture of the working folder (ADR-0124, addenda
//! "the base is the app's capture" and "git under its own profile",
//! 2026-11-01).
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

use crate::code::timeline::shadow::Frozen;
use crate::code::timeline::Store;

/// How many entries the manifest of what was left out keeps.
const MANIFEST_CAP: usize = 20_000;
/// How many files of a repository that appeared are listed, and how much
/// of them is read to hash it.
const APPEARED_FILES_CAP: usize = 200;
const APPEARED_BYTES_CAP: u64 = 64 * 1024 * 1024;

/// A file as it stood: its size, its modification time, its inode, and when
/// its inode last changed (`ctime`, set by the kernel on any write or
/// rename, never by the agent: a rewrite of the same size whose `mtime` is
/// set back still changes it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    pub path: String,
    pub size: u64,
    pub modified: u128,
    pub inode: u64,
    pub changed: u128,
}

/// What the bind recorded, besides the pinned tree.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Bound {
    pub tree: String,
    pub nested: Vec<String>,
    /// What was left out, file by file, as it stood (`Stamp`).
    pub manifest: Vec<Stamp>,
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

/// Marks the sitting for `mandate` ended (its verdict settled) or open
/// again (a retake): a capture is pruned only once its sitting ended, its
/// retention counted from then. Best-effort.
pub fn settle(folder: &Path, data_dir: &Path, mandate: &str, ended: bool) {
    if let Ok(store) = store_for(folder, data_dir) {
        store.settle_council(&pin_name(mandate), ended);
    }
}

/// The pin a sitting keeps its base under.
pub(crate) fn pin_name(mandate: &str) -> String {
    let hash = crate::code::timeline::shadow::sha_hex(mandate.as_bytes());
    format!("council/{}", &hash[..32])
}

fn nanos(time: Option<std::time::SystemTime>) -> u128 {
    time.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos())
}

/// What was left out at the bind, file by file (`Frozen::files`, then the
/// folders left out whole, walked through descriptors, rebuilt folders
/// skipped), each with its [`Stamp`]; capped.
fn manifest(folder: &Path, frozen: &Frozen) -> (Vec<Stamp>, bool) {
    use crate::code::confined::{Kind, Root, Visit};
    let mut entries = Vec::new();
    let mut cut = false;
    // A folder on the way refused (a link, or anything but a folder) leaves
    // its files unstamped: the manifest then says it is incomplete rather
    // than passing the gap for a folder with nothing in it.
    let mut refused = false;
    let Ok(root) = Root::open(folder) else {
        return (entries, true);
    };
    // Each folder holding frozen files is listed once (its descriptor
    // opened without following a link).
    let mut by_folder: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for path in &frozen.files {
        let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", path));
        by_folder.entry(parent).or_default().insert(leaf);
    }
    for (parent, leaves) in by_folder {
        let holder = if parent.is_empty() {
            Root::open(folder).ok()
        } else {
            root.folder(parent).unwrap_or_else(|_| {
                refused = true;
                None
            })
        };
        let Some(holder) = holder else {
            continue;
        };
        let _ = holder.visit(|found| {
            if entries.len() >= MANIFEST_CAP {
                cut = true;
                return Visit::Stop;
            }
            // The frozen list holds git's names (NFC on macOS).
            let name = crate::code::confined::nfc(&found.name);
            if leaves.contains(name.as_str()) && matches!(found.kind, Kind::File | Kind::Link) {
                entries.push(Stamp {
                    path: if parent.is_empty() {
                        name
                    } else {
                        format!("{parent}/{name}")
                    },
                    size: found.size,
                    modified: nanos(found.modified),
                    inode: found.inode,
                    changed: nanos(found.status_changed),
                });
            }
            Visit::Skip
        });
        if cut {
            break;
        }
    }
    for whole in &frozen.whole {
        let leaf = whole.rsplit('/').next().unwrap_or(whole);
        if cut || crate::code::timeline::shadow::is_rebuilt(leaf) {
            continue;
        }
        let inside = match root.folder(whole) {
            Ok(Some(inside)) => inside,
            Ok(None) => continue,
            Err(_) => {
                refused = true;
                continue;
            }
        };
        let _ = inside.visit(|found| {
            if entries.len() >= MANIFEST_CAP {
                cut = true;
                return Visit::Stop;
            }
            if crate::code::timeline::shadow::is_rebuilt(found.leaf()) {
                return Visit::Skip;
            }
            if matches!(found.kind, Kind::File | Kind::Link) {
                entries.push(Stamp {
                    path: format!("{whole}/{}", crate::code::confined::nfc(&found.name)),
                    size: found.size,
                    modified: nanos(found.modified),
                    inode: found.inode,
                    changed: nanos(found.status_changed),
                });
            }
            Visit::Descend
        });
    }
    (entries, cut || refused)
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
    /// The changed paths, as git names them (`diff-tree -z`), unquoted.
    pub names: Vec<String>,
    pub stat: Option<String>,
    pub patch: Option<String>,
    pub appeared: Vec<Appeared>,
    /// Names, among what was left out at the bind, that changed since.
    pub ignored_changed: Vec<String>,
    pub manifest_cut: bool,
    /// What the capture of now could not record: folders left out whole at
    /// the bind (more files than can be listed; the rebuilt folders are not
    /// named), folders past what a snapshot looks into, files git refused,
    /// large files ignored since (`Store::snapshot_frozen`).
    pub left_out: Vec<crate::code::timeline::LeftOut>,
    /// What the app could not read of the person's global git configuration
    /// (their global ignore file decides what the capture leaves out).
    pub notes: Vec<String>,
    /// Changed names the person's own global ignore file names: recorded
    /// (a rule written since hides nothing), their content never sent
    /// (ADR-0140, third addendum; addendum 2026-11-07).
    pub withheld: Vec<String>,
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
    let taken = now.map_err(failed)?;
    let now = taken.tree;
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
    let names: Vec<String> = changes.keys().cloned().collect();
    let withheld = ignored_by_the_person(&store, &names).into_iter().collect();
    Ok(Compared {
        changed: changes.len(),
        names,
        stat,
        patch,
        appeared,
        ignored_changed: manifest_changes(&bound.manifest, &now_manifest),
        manifest_cut: bound.manifest_cut || now_cut,
        left_out: taken.left_out,
        notes: crate::code::repo_git::global_problems(),
        withheld,
    })
}

/// Of `names`, those the person's own global ignore file names (read by the
/// app, `repo_git::global_excludes`), as git matches it, and by nothing
/// else: matched over an empty folder of the store's (no `.gitignore` the
/// agent wrote is read, no repository rule). Fails closed: when git cannot
/// tell, every name is withheld.
fn ignored_by_the_person(store: &Store, names: &[String]) -> BTreeSet<String> {
    use crate::code::repo_git::{bare_in, output_within, Jail, GIT_LIMIT};
    let Some(global) =
        crate::code::repo_git::global_excludes().filter(|text| !text.trim().is_empty())
    else {
        return BTreeSet::new();
    };
    if names.is_empty() {
        return BTreeSet::new();
    }
    let every = || names.iter().cloned().collect::<BTreeSet<String>>();
    let place = store.dir().join("person-excludes");
    let (tree, git_dir, file) = (
        place.join("tree"),
        place.join("git"),
        place.join("excludes"),
    );
    if std::fs::create_dir_all(&tree).is_err() || std::fs::write(&file, &global).is_err() {
        return every();
    }
    if !git_dir.join("HEAD").is_file() {
        let mut init = bare_in(&git_dir, &[], Jail::none());
        init.args(["init", "--bare", "-q"]);
        if !output_within(&mut init, None, GIT_LIMIT, 1024 * 1024)
            .is_ok_and(|out| out.status.success())
        {
            return every();
        }
    }
    let file_text = file.to_string_lossy().into_owned();
    let mut check = bare_in(
        &git_dir,
        &[
            ("core.excludesFile", file_text.as_str()),
            ("core.bare", "false"),
        ],
        Jail::none().reading(&tree).reading(&place),
    );
    check.env("GIT_WORK_TREE", &tree).current_dir(&tree).args([
        "check-ignore",
        "-z",
        "--stdin",
        "--no-index",
    ]);
    let mut input = Vec::new();
    for name in names {
        input.extend_from_slice(b"./");
        input.extend_from_slice(name.as_bytes());
        input.push(0);
    }
    match output_within(&mut check, Some(&input), GIT_LIMIT, 16 * 1024 * 1024) {
        // 1: nothing ignored.
        Ok(out) if out.status.success() || out.status.code() == Some(1) => out
            .stdout
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .map(|name| {
                let name = String::from_utf8_lossy(name);
                name.strip_prefix("./").unwrap_or(&name).to_string()
            })
            .collect(),
        _ => every(),
    }
}

/// Every folder under `folder` that holds a `.git` entry (a folder, a file,
/// a link), walked through descriptors, outside what was left out at the
/// bind and the rebuilt folders.
fn repositories_in(folder: &Path, frozen: &Frozen) -> BTreeSet<String> {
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
        if frozen.covers(&crate::code::confined::nfc(&entry.name)) {
            return Visit::Skip;
        }
        if entry.kind == Kind::Folder
            && root
                .kind(&format!("{}/.git", entry.name))
                .is_ok_and(|kind| kind != Kind::Missing)
        {
            found.insert(crate::code::confined::nfc(&entry.name));
            return Visit::Skip;
        }
        Visit::Descend
    });
    found
}

/// The names added, removed or changed between two manifests.
fn manifest_changes(before: &[Stamp], after: &[Stamp]) -> Vec<String> {
    let before: BTreeMap<&str, &Stamp> = before
        .iter()
        .map(|stamp| (stamp.path.as_str(), stamp))
        .collect();
    let after: BTreeMap<&str, &Stamp> = after
        .iter()
        .map(|stamp| (stamp.path.as_str(), stamp))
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
    let root = match Root::open(store.folder()).map(|root| root.folder(path)) {
        Ok(Ok(Some(root))) => root,
        // Gone since: nothing to list.
        Ok(Ok(None)) => {
            return Appeared {
                path: path.to_string(),
                files,
                cut,
            }
        }
        // Refused (a link on the way, or the store unreadable): the
        // listing says it is incomplete rather than empty.
        Ok(Err(_)) | Err(_) => {
            return Appeared {
                path: path.to_string(),
                files,
                cut: true,
            }
        }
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
            found_files.push((crate::code::confined::nfc(&found.name), found.size));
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
/// of well-known configuration (`.gitignore`, `.gitattributes`, ...). And,
/// first, whatever the app's one list names (`path_confinement::
/// is_secret_file`, ADR-0140): `*.env`, `*.tfvars`, `*.ppk`, `.azure`...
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
    // The app's one list first (ADR-0140): whatever it names is a secret
    // here too; the shapes below only widen it.
    if crate::path_confinement::is_secret_file(std::path::Path::new(path)) {
        return true;
    }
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

/// A path as git writes it in a diff header (`quote_c_style`, with
/// `core.quotepath=false`): quoted, with C escapes, when it holds a quote, a
/// backslash or a control character.
fn header_path(prefix: &str, path: &str) -> String {
    let full = format!("{prefix}{path}");
    if !full
        .bytes()
        .any(|byte| byte == b'"' || byte == b'\\' || byte < 0x20 || byte == 0x7f)
    {
        return full;
    }
    let mut out = String::from("\"");
    for ch in full.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{07}' => out.push_str("\\a"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0b}' => out.push_str("\\v"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            ch if (ch as u32) < 0x20 || ch == '\u{7f}' => {
                out.push_str(&format!("\\{:03o}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// The patch with the content of every file shaped like a secret taken
/// out; returns it and the names taken out. Which files are secrets is
/// decided from the changed paths git listed (`names`, from `diff-tree -z`,
/// unquoted), never from the patch text. Each section is matched to a
/// listed path by its whole header, exactly as git writes it for that path
/// (quoted or not), so a name holding ` b/` or a quote cannot mislead it;
/// a section whose header matches no listed path is taken out too (failing
/// closed), named by its header.
#[must_use]
pub fn without_secrets(patch: &str, names: &[String]) -> (String, Vec<String>) {
    without_sections(patch, names, &[])
}

/// [`without_secrets`], the names in `withheld` taken out as well.
#[must_use]
pub fn without_sections(
    patch: &str,
    names: &[String],
    withheld: &[String],
) -> (String, Vec<String>) {
    let header = |name: &str| {
        format!(
            "diff --git {} {}",
            header_path("a/", name),
            header_path("b/", name)
        )
    };
    let known: BTreeMap<String, &String> = names.iter().map(|name| (header(name), name)).collect();
    let mut taken: Vec<String> = Vec::new();
    let mut kept = String::with_capacity(patch.len());
    let mut skipping = false;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            let line = line.trim_end_matches('\n');
            skipping = match known.get(line) {
                Some(name) if !shaped_like_a_secret(name) && !withheld.contains(name) => false,
                Some(name) => {
                    taken.push((*name).clone());
                    true
                }
                None => {
                    taken.push(line.trim_start_matches("diff --git ").to_string());
                    true
                }
            };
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
        let (kept, taken) = without_secrets(patch, &["lib.rs".to_string(), ".env".to_string()]);
        assert!(kept.contains("+b"));
        assert!(!kept.contains("stolen"));
        assert_eq!(taken, vec![".env"]);
    }

    /// A name holding ` b/` cannot make a secret's header read as a plain
    /// file's, nor a plain file's as a secret's: `y b/.env` is a secret in
    /// the folder `y b`, `x b/y.rs` a plain file whose header reads, to a
    /// split on ` b/`, like one for `y.rs b/x b/y.rs`.
    #[test]
    fn a_name_holding_b_slash_misleads_nothing() {
        let names = vec!["x b/y.rs".to_string(), "y b/.env".to_string()];
        let patch = "diff --git a/x b/y.rs b/x b/y.rs\n+plain\ndiff --git a/y b/.env b/y b/.env\n+KEY=stolen\n";
        let (kept, taken) = without_secrets(patch, &names);
        assert!(kept.contains("+plain"), "{kept}");
        assert!(!kept.contains("stolen"), "{kept}");
        assert_eq!(taken, vec!["y b/.env"]);
    }

    /// A name git quotes (a quote, a tab in it) is matched by its quoted
    /// header: a secret's section is taken out under its own name, a plain
    /// file's is shown.
    #[test]
    fn a_quoted_name_is_matched_by_its_quoted_header() {
        let names = vec![
            "conf/.env \"prod\"".to_string(),
            "keys/a\tb.pem".to_string(),
            "src/say \"hi\".rs".to_string(),
        ];
        let patch = "diff --git \"a/conf/.env \\\"prod\\\"\" \"b/conf/.env \\\"prod\\\"\"\n+TOKEN=one\ndiff --git \"a/keys/a\\tb.pem\" \"b/keys/a\\tb.pem\"\n+TOKEN=two\ndiff --git \"a/src/say \\\"hi\\\".rs\" \"b/src/say \\\"hi\\\".rs\"\n+plain\n";
        let (kept, taken) = without_secrets(patch, &names);
        assert!(!kept.contains("TOKEN"), "{kept}");
        assert!(kept.contains("+plain"), "{kept}");
        assert_eq!(taken, vec!["conf/.env \"prod\"", "keys/a\tb.pem"]);
    }

    /// A section whose header matches no listed path is taken out, never
    /// shown on a guess.
    #[test]
    fn an_unmatched_section_is_taken_out() {
        let names = vec!["lib.rs".to_string()];
        let patch = "diff --git a/lib.rs b/lib.rs\n+ok\ndiff --git a/.env b/.env\n+KEY=stolen\n";
        let (kept, taken) = without_secrets(patch, &names);
        assert!(kept.contains("+ok"));
        assert!(!kept.contains("stolen"), "{kept}");
        assert_eq!(taken, vec!["a/.env b/.env"]);
    }
}
