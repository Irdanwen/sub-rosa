//! The wiki of one working folder, on this device only, sealed at rest
//! (lot C8.3, ADR-0144).
//!
//! One file per folder, `<data>/code-wiki/<id>.wiki`, named by a hash of
//! the folder's path so the folder of the data lists no project. Its bytes
//! are the wiki's JSON cut in parts, each sealed with the account's
//! envelope (`account::crypto::seal_binary`, AES-256-GCM) under the key of
//! [`super::key`], each part's additional data naming the folder, the
//! part's index and the count: a part moved, dropped or taken from another
//! folder's file does not open. The file is written beside its place and
//! renamed over it, owner only.
//!
//! A file that does not open (another key, a damaged file, an older
//! shape) is a wiki that is not there: it is read again, never trusted.
//!
//! Beside it, `<id>.state` ([`Manifest`]) says what `status` needs without
//! the key (second pass, B3): how many pages, what reading cost, and a
//! digest of each file's path and content, never a name or a line. Who
//! holds a file of the folder can confirm it was read; nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::key::WikiKey;
use crate::domain::types::AppError;

/// The shape of the stored wiki; another is read as no wiki.
/// 2 (second pass): a citation keeps its context.
/// 3 (fourth pass, M4): a citation keeps its whole window.
/// 4 (fifth pass, M6 and M7): a citation keeps its file's fingerprint, a
/// page the files it was written from.
pub const STORE_VERSION: u32 = 4;
/// The folder of the data that holds the wikis.
pub const DIR_NAME: &str = "code-wiki";
/// The most one sealed part holds (the envelope opens up to 8 MiB).
const PART_BYTES: usize = 6 * 1024 * 1024;
/// The most parts a file holds: a wiki past 96 MiB is refused.
const MAX_PARTS: usize = 16;

/// A file of the folder as the wiki last saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    /// SHA-256 of its bytes, hex.
    pub hash: String,
    pub lines: usize,
    /// The hash its passages were cut from (`None`: not indexed).
    #[serde(default)]
    pub indexed: Option<String>,
    /// The hash its page was read from (`None`: not read).
    #[serde(default)]
    pub read: Option<String>,
}

/// Where a sentence of the wiki comes from: a line of a file, and what
/// that line said when it was cited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cite {
    pub path: String,
    /// 1-based.
    pub line: usize,
    /// SHA-256 of the line, trimmed, hex: part of what a folder's page is
    /// written from (`read::digest_of`), never a way to find the line.
    pub line_hash: String,
    /// SHA-256 of the whole file the line was read from, hex (the
    /// fingerprint `FileState::hash` keeps): a citation is valid only while
    /// its file has this fingerprint (`cite::check_fingerprint`, fifth
    /// pass, M6).
    pub file: String,
}

/// One sentence of a page, with its citation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub text: String,
    pub cite: Cite,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<String>,
}

/// What a page is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageKind {
    /// One file (a map pass).
    File,
    /// A folder of the repository (a reduce pass over its files' pages).
    Module,
    /// The whole repository: its architecture and how to do common tasks.
    Architecture,
}

/// A page of the wiki.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// `file:<path>`, `module:<folder>` or `architecture`.
    pub id: String,
    pub kind: PageKind,
    pub title: String,
    pub summary: String,
    pub claims: Vec<Claim>,
    /// A hash of what the page was written from: a module whose files'
    /// pages did not change is not written again.
    pub from: String,
    /// Every file the page was written from, with its fingerprint then
    /// (fifth pass, M7): a file's page, its file; a folder's, its files'
    /// pages' files; the architecture, its pages' files. A page is worth
    /// no more than its worst source (`read::standing`).
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
}

/// A passage of a file, the unit the index ranks and an answer cites.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    pub path: String,
    /// 1-based, inclusive.
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// The passage's vector (`super::index::quantize`), when embedded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<String>,
}

/// The wiki of one folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wiki {
    pub version: u32,
    /// The folder's canonical path.
    pub folder: String,
    /// The prompts' version the pages were written with.
    pub prompt_version: String,
    pub files: BTreeMap<String, FileState>,
    pub passages: Vec<Passage>,
    pub pages: Vec<Page>,
    /// What reading it cost so far, in dollars.
    #[serde(default)]
    pub spent_usd: f64,
}

impl Wiki {
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self {
            version: STORE_VERSION,
            folder: folder.to_string_lossy().into_owned(),
            prompt_version: super::prompts::CODE_WIKI_PROMPT_VERSION.to_string(),
            ..Self::default()
        }
    }
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_wiki_store", error.to_string())
}

/// The id of a folder's wiki: a hash of its path, never the path.
#[must_use]
pub fn folder_id(folder: &Path) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(folder.as_os_str().as_encoded_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Where the wiki of `folder` lives under `data_dir`.
#[must_use]
pub fn path_of(data_dir: &Path, folder: &Path) -> PathBuf {
    data_dir
        .join(DIR_NAME)
        .join(format!("{}.wiki", folder_id(folder)))
}

fn aad(id: &str, index: usize, count: usize) -> String {
    format!("subrosa-code-wiki:v{STORE_VERSION}:{id}:{index}/{count}")
}

/// The wiki sealed as bytes.
pub fn seal(wiki: &Wiki, folder: &Path, key: &dyn WikiKey) -> Result<Vec<u8>, AppError> {
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(wiki).map_err(failed)?);
    let parts: Vec<&[u8]> = if plain.is_empty() {
        vec![&plain[..]]
    } else {
        plain.chunks(PART_BYTES).collect()
    };
    if parts.len() > MAX_PARTS {
        return Err(AppError::new(
            "code_wiki_too_large",
            "This folder's wiki is too large to keep.",
        ));
    }
    let key = key.key()?;
    let id = folder_id(folder);
    let mut out = Vec::with_capacity(plain.len() + 64 * parts.len());
    out.extend_from_slice(b"SRWK");
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    for (index, part) in parts.iter().enumerate() {
        let sealed =
            crate::account::crypto::seal_binary(&key, &aad(&id, index, parts.len()), part)?;
        out.extend_from_slice(&(sealed.len() as u32).to_le_bytes());
        out.extend_from_slice(&sealed);
    }
    Ok(out)
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    if bytes.len() < count {
        return None;
    }
    let (head, rest) = bytes.split_at(count);
    *bytes = rest;
    Some(head)
}

fn word(bytes: &mut &[u8]) -> Option<usize> {
    let raw: [u8; 4] = take(bytes, 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(raw) as usize)
}

/// The wiki of `folder` in `bytes`; `None` when they do not open as one.
#[must_use]
pub fn open(bytes: &[u8], folder: &Path, key: &dyn WikiKey) -> Option<Wiki> {
    let key = key.key().ok()?;
    let id = folder_id(folder);
    let mut rest = bytes;
    if take(&mut rest, 4)? != b"SRWK" {
        return None;
    }
    let count = word(&mut rest)?;
    if count == 0 || count > MAX_PARTS {
        return None;
    }
    let mut plain = zeroize::Zeroizing::new(Vec::new());
    for index in 0..count {
        let length = word(&mut rest)?;
        let sealed = take(&mut rest, length)?;
        let part =
            crate::account::crypto::open_chunk(&key, &aad(&id, index, count), sealed).ok()?;
        plain.extend_from_slice(&part);
    }
    if !rest.is_empty() {
        return None;
    }
    let wiki: Wiki = serde_json::from_slice(&plain).ok()?;
    (wiki.version == STORE_VERSION && Path::new(&wiki.folder) == folder).then_some(wiki)
}

/// The stored wiki of `folder`, if one opens.
#[must_use]
pub fn load(data_dir: &Path, folder: &Path, key: &dyn WikiKey) -> Option<Wiki> {
    let bytes = std::fs::read(path_of(data_dir, folder)).ok()?;
    open(&bytes, folder, key)
}

/// Writes the wiki of `folder`, sealed, owner only, replacing the last;
/// then its [`Manifest`].
pub fn save(
    data_dir: &Path,
    folder: &Path,
    wiki: &Wiki,
    key: &dyn WikiKey,
) -> Result<(), AppError> {
    let bytes = seal(wiki, folder, key)?;
    replace(&path_of(data_dir, folder), folder, &bytes)?;
    let manifest = serde_json::to_vec(&Manifest::of(wiki, folder)).map_err(failed)?;
    replace(&manifest_path(data_dir, folder), folder, &manifest)
}

/// Puts `bytes` at `path`, written beside it and renamed over it.
fn replace(path: &Path, folder: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let dir = path.parent().ok_or_else(|| failed("no folder"))?;
    create_private_dir(dir)?;
    let temporary = dir.join(format!(
        ".{}.{}.tmp",
        folder_id(folder),
        rand::random::<u32>()
    ));
    write_private(&temporary, bytes)?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        failed(error)
    })
}

/// Whether the wiki of `folder` can be kept under `data_dir`: a trial
/// write of `bytes` bytes (the size the wiki is expected to take,
/// [`expected_bytes`]), beside its place and renamed as a save is, then
/// removed. `Err` with the cause (fourth pass, B14; fifth pass, B18).
///
/// Its name is its own (the folder's id and a random part), so trials of
/// questions asked together never meet, and it needs no lock (fifth pass,
/// M8).
pub fn probe(data_dir: &Path, folder: &Path, bytes: u64) -> Result<(), String> {
    let dir = data_dir.join(DIR_NAME);
    create_private_dir(&dir).map_err(|error| error.message)?;
    let id = folder_id(folder);
    let unique = uuid::Uuid::new_v4().simple();
    let temporary = dir.join(format!(".{id}.{unique}.probe.tmp"));
    let path = dir.join(format!(".{id}.{unique}.probe"));
    let written = write_zeros(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, &path).map_err(failed));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.message);
    }
    std::fs::remove_file(&path).map_err(|error| error.to_string())
}

/// Most bytes a trial write takes: the most a wiki may hold, and a bit.
const MAX_PROBE_BYTES: u64 = (PART_BYTES * MAX_PARTS) as u64 + 1024 * 1024;

/// What the wiki of a folder is expected to take once kept: what it takes
/// now (`existing`), or what a wiki of `text_bytes` of text in `files`
/// files takes (its passages hold the text, their vectors about as much,
/// and each file a page), whichever is larger, and room for the manifest.
#[must_use]
pub fn expected_bytes(existing: u64, text_bytes: u64, files: usize) -> u64 {
    let fresh = text_bytes
        .saturating_mul(2)
        .saturating_add((files as u64).saturating_mul(4096));
    existing
        .max(fresh)
        .saturating_add(64 * 1024)
        .min(MAX_PROBE_BYTES)
}

/// What the kept wiki of `folder` takes on disk now (0: none).
#[must_use]
pub fn kept_bytes(data_dir: &Path, folder: &Path) -> u64 {
    [path_of(data_dir, folder), manifest_path(data_dir, folder)]
        .iter()
        .filter_map(|path| std::fs::symlink_metadata(path).ok())
        .map(|meta| meta.len())
        .sum()
}

/// Writes `bytes` zero bytes to the new file `path`, owner only, synced.
fn write_zeros(path: &Path, bytes: u64) -> Result<(), AppError> {
    use std::io::Write as _;
    let mut file = open_private(path)?;
    let chunk = vec![0u8; 64 * 1024];
    let mut left = bytes;
    while left > 0 {
        let now = left.min(chunk.len() as u64) as usize;
        file.write_all(&chunk[..now]).map_err(failed)?;
        left -= now as u64;
    }
    file.sync_all().map_err(failed)
}

/// Forgets the wiki of `folder`, and its manifest.
pub fn forget(data_dir: &Path, folder: &Path) -> Result<bool, AppError> {
    let _ = std::fs::remove_file(manifest_path(data_dir, folder));
    match std::fs::remove_file(path_of(data_dir, folder)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed(error)),
    }
}

/// What `status` knows of a wiki without its key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub pages: usize,
    pub spent_usd: f64,
    /// [`digest`] of each file read into a page, with the content read.
    pub read: BTreeSet<String>,
    /// [`digest`] of each file the wiki knows, without content.
    pub known: BTreeSet<String>,
    /// For each page of a folder or of the architecture, its sources: the
    /// [`digest`] of each one's path, and of its path with the fingerprint
    /// the page was written from. `status` without the key tells by them a
    /// page whose source changed or left (fifth pass, M7).
    #[serde(default)]
    pub derived: Vec<Vec<(String, String)>>,
}

/// A digest of a file of `folder`: its path, and the hash of its content
/// when one is given.
#[must_use]
pub fn digest(folder: &Path, path: &str, content: Option<&str>) -> String {
    super::source::hash(
        format!(
            "subrosa-code-wiki-state\0{}\0{path}\0{}",
            folder_id(folder),
            content.unwrap_or("")
        )
        .as_bytes(),
    )
}

impl Manifest {
    /// The manifest of `wiki`.
    #[must_use]
    pub fn of(wiki: &Wiki, folder: &Path) -> Self {
        Self {
            version: STORE_VERSION,
            pages: wiki.pages.len(),
            spent_usd: wiki.spent_usd,
            read: wiki
                .files
                .iter()
                .filter_map(|(path, state)| {
                    state
                        .read
                        .as_deref()
                        .map(|hash| digest(folder, path, Some(hash)))
                })
                .collect(),
            known: wiki
                .files
                .keys()
                .map(|path| digest(folder, path, None))
                .collect(),
            derived: wiki
                .pages
                .iter()
                .filter(|page| page.kind != PageKind::File)
                .map(|page| {
                    page.sources
                        .iter()
                        .map(|(path, fingerprint)| {
                            (
                                digest(folder, path, None),
                                digest(folder, path, Some(fingerprint)),
                            )
                        })
                        .collect()
                })
                .collect(),
        }
    }
}

/// Where the manifest of `folder` lives under `data_dir`.
#[must_use]
pub fn manifest_path(data_dir: &Path, folder: &Path) -> PathBuf {
    data_dir
        .join(DIR_NAME)
        .join(format!("{}.state", folder_id(folder)))
}

/// The manifest of `folder`, if one of this shape is kept.
#[must_use]
pub fn load_manifest(data_dir: &Path, folder: &Path) -> Option<Manifest> {
    let bytes = std::fs::read(manifest_path(data_dir, folder)).ok()?;
    serde_json::from_slice::<Manifest>(&bytes)
        .ok()
        .filter(|manifest| manifest.version == STORE_VERSION)
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::DirBuilderExt as _;
    match std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
    {
        Ok(()) => Ok(()),
        Err(error) => Err(failed(error)),
    }
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), AppError> {
    std::fs::create_dir_all(dir).map_err(failed)
}

#[cfg(unix)]
fn open_private(path: &Path) -> Result<std::fs::File, AppError> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(failed)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> Result<std::fs::File, AppError> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(failed)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    use std::io::Write as _;
    let mut file = open_private(path)?;
    file.write_all(bytes).map_err(failed)?;
    file.sync_all().map_err(failed)
}
