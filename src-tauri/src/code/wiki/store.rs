//! The wiki of one working folder, on this device only, sealed at rest
//! (lot C8.3, ADR-0144).
//!
//! **Shape 5 (sixth pass, M9): a sealed manifest and sealed parts.** The
//! wiki is no longer one sealed JSON. Under `<data>/code-wiki/`, named by
//! a hash of the folder's path so the folder of the data lists no project:
//!
//! - one **part** per file of the folder (its state, its passages, its
//!   page) and one per page of a folder or of the architecture,
//!   `<id>.<random>.part`. A part holds its JSON (no vector in it) and its
//!   vectors as a binary blob, little-endian `f32` (the pattern of
//!   `memory/recall.rs`), sealed with the account's envelope
//!   (`account::crypto::seal_binary`, AES-256-GCM) under the key of
//!   [`super::key`], its additional data naming the folder, the part and
//!   the file it was written to (new at every write): a part taken from
//!   another folder, put in another's place, or an older version of
//!   itself, does not open. A part holds at most [`MAX_CHUNK_BYTES`].
//! - one **manifest**, `<id>.wiki`, sealed the same way: the wiki's own
//!   fields and, for each part, its file, its size, the digest of what it
//!   holds (a part whose content did not change is not written again), and
//!   the pages in it.
//!
//! A save writes only the parts whose content changed, each written beside
//! its place and renamed, then the manifest, written beside its place and
//! renamed over it, last: until that rename, the wiki on disk is the last
//! one, whole. The parts the new manifest no longer names are removed
//! after it. A manifest that names a part missing, of another size, of
//! other bytes, or that does not open, says so: the pages it held are to
//! review ([`Wiki::damaged`]), never given, and read again at the next
//! reading.
//!
//! A manifest that does not open (another key, a damaged file, an older
//! shape, such as the single file of shapes 1 to 4) is a wiki that is not
//! there: it is read again, and that reading is paid ([`older_shape`]).
//!
//! Beside them, `<id>.state` ([`Manifest`]) says what `status` needs without
//! the key (second pass, B3): how many pages, what reading cost, a digest
//! of each file's path and content, never a name or a line, and each
//! part's file and size, so a part gone is seen without the key.
//!
//! Before anything is paid (sixth pass, B23), the free space of the
//! store's disk is read (`statvfs`, [`free_bytes`]) and compared with what
//! the save will write ([`chunk_bound`]); nothing is written to find out.
//!
//! **Shape 6 (seventh pass).** Every key keeps its wikis in a folder of its
//! own, `<data>/code-wiki/<k + 16 hex>/`, named by an HMAC of its key
//! ([`key_dir`], M11): the app's and the CLI's keys never write in the same
//! place, and a key never removes a file of another key's folder. A wiki of
//! an older shape, kept at `<data>/code-wiki/<id>.wiki` (shapes 1 to 5), is
//! never touched: it is said ([`older_shape`]) and left. One writer at a
//! time per wiki, across processes: a load that leads to a save, and the
//! save, hold `<id>.lock` in the key's folder ([`try_lock`], `flock` on
//! Unix, `LockFileEx` on Windows, through `std::fs::File::try_lock`, M10).
//! A part a load found damaged is written again by the next save
//! ([`Wiki::rewrite`], B26). The state in clear names no file, even by a
//! digest: its counts and its parts, sorted by their random names (B29).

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
/// 5 (sixth pass, M9): a sealed manifest and sealed parts, the vectors in
/// binary.
/// 6 (seventh pass, M11, B29): a folder per key, a state in clear that
/// names no file.
pub const STORE_VERSION: u32 = 6;
/// The folder of the data that holds the wikis.
pub const DIR_NAME: &str = "code-wiki";
/// The most one sealed envelope holds (the envelope opens up to 8 MiB).
const PART_BYTES: usize = 6 * 1024 * 1024;
/// The most envelopes the manifest holds.
const MAX_INDEX_PARTS: usize = 16;
/// The most envelopes one part holds: one. On this repository's copy
/// (3 978 files, 43.3 MiB of text, measured 2026-11-29) the largest part
/// written takes 0.8 MiB and the largest part's bound, as it is asked
/// before anything is paid, 3.3 MiB; 6 MiB refuses only files of very
/// short lines (a 192 KiB file of one-letter lines takes 10.8 MiB).
const MAX_CHUNK_PARTS: usize = 1;
/// The most one part of the wiki holds (one file's, or one page's): 6 MiB.
pub const MAX_CHUNK_BYTES: u64 = (PART_BYTES * MAX_CHUNK_PARTS) as u64;
/// The dimension of the vectors the estimates assume (BGE-M3).
pub const EXPECTED_DIMENSION: usize = 1024;
/// The first bytes of a sealed manifest, of a sealed part.
const INDEX_MAGIC: &[u8; 4] = b"SRWM";
const PART_MAGIC: &[u8; 4] = b"SRWP";
/// The first bytes of a part's plaintext.
const CHUNK_MAGIC: &[u8; 4] = b"SRWC";
/// A part no manifest names, older than this, is a leftover of a save
/// that stopped, and is removed. Kept although a save holds the wiki's
/// lock (seventh pass, M10): a lock taken on a file system whose `flock`
/// is local to one machine (some network homes) does not keep out a
/// writer elsewhere, and its fresh parts are not yet named; an hour is a
/// second belt, independent of the lock.
const LEFTOVER_AGE: std::time::Duration = std::time::Duration::from_secs(3600);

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
    /// Its vector, when embedded: kept in its part's binary blob, never in
    /// JSON (sixth pass, M9).
    #[serde(skip)]
    pub vector: Option<Vec<f32>>,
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
    /// The passage's vector, when embedded: kept in its part's binary
    /// blob, never in JSON (sixth pass, M9).
    #[serde(skip)]
    pub vector: Option<Vec<f32>>,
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
    /// The pages of the parts the manifest names that were missing or did
    /// not open when it was loaded: to review, never given, read again at
    /// the next reading (sixth pass, M9).
    #[serde(skip)]
    pub damaged: Vec<String>,
    /// How many parts were missing or did not open.
    #[serde(skip)]
    pub damaged_parts: usize,
    /// The parts a load found missing or damaged, by key, with the file the
    /// manifest named: the next save writes them again, even when what they
    /// hold did not change (seventh pass, B26).
    #[serde(skip)]
    pub rewrite: BTreeMap<String, String>,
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

/// The name of the folder where the wikis sealed with `key` live: `k` and
/// the first 8 bytes of an HMAC of the key, hex (seventh pass, M11). It
/// tells nothing of the key, and two keys never share one.
#[must_use]
pub fn key_dir(key: &[u8; 32]) -> String {
    let mac = crate::account::spaces::hpke::hmac_sha256(key, b"subrosa-code-wiki-owner:v1");
    let hex: String = mac
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("k{hex}")
}

fn is_key_dir(name: &str) -> bool {
    name.len() == 17
        && name.starts_with('k')
        && name[1..]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// The folder of the wikis sealed with `key` under `data_dir`.
#[must_use]
pub fn dir_of(data_dir: &Path, key: &[u8; 32]) -> PathBuf {
    data_dir.join(DIR_NAME).join(key_dir(key))
}

/// The folder of the wikis of `key`, if it hands its key without asking
/// anything, or failing that the one its program last wrote in (`account`,
/// [`remember_owner`]): what `status` may read without a keychain.
#[must_use]
pub fn owner_dir(data_dir: &Path, key: &dyn WikiKey) -> Option<PathBuf> {
    if let Some(bytes) = key.held() {
        return Some(dir_of(data_dir, &bytes));
    }
    let account = key.account()?;
    let named = std::fs::read_to_string(pointer_path(data_dir, account)).ok()?;
    let named = named.trim();
    is_key_dir(named).then(|| data_dir.join(DIR_NAME).join(named))
}

fn pointer_path(data_dir: &Path, account: &str) -> PathBuf {
    data_dir.join(DIR_NAME).join(format!("{account}.owner"))
}

/// Writes which folder `account`'s key keeps its wikis in, so `status`
/// finds them without asking the keychain. It names a folder, never a key.
pub fn remember_owner(data_dir: &Path, account: &str, key: &[u8; 32]) -> Result<(), AppError> {
    let name = key_dir(key);
    let path = pointer_path(data_dir, account);
    if std::fs::read_to_string(&path).is_ok_and(|kept| kept.trim() == name) {
        return Ok(());
    }
    replace(&path, Path::new(account), name.as_bytes())
}

/// Where the manifest of the wiki of `folder` lives in the key's folder.
fn manifest_at(dir: &Path, folder: &Path) -> PathBuf {
    dir.join(format!("{}.wiki", folder_id(folder)))
}

/// Where the manifest of the wiki of `folder` sealed with `key` lives.
#[must_use]
pub fn path_of(data_dir: &Path, folder: &Path, key: &dyn WikiKey) -> PathBuf {
    let key = key.key().map(|key| *key).unwrap_or([0; 32]);
    manifest_at(&dir_of(data_dir, &key), folder)
}

/// Where the wiki of `folder` was kept in shapes 1 to 5, before a key had
/// its folder: never written, never removed (seventh pass, M11).
#[must_use]
pub fn legacy_path_of(data_dir: &Path, folder: &Path) -> PathBuf {
    data_dir
        .join(DIR_NAME)
        .join(format!("{}.wiki", folder_id(folder)))
}

/// The other keys' folders under `data_dir` that keep a wiki of `folder`
/// (another program's, or a key made again): never opened, never touched,
/// counted so the person is told (seventh pass, M11).
#[must_use]
pub fn other_wikis(data_dir: &Path, folder: &Path, own: Option<&Path>) -> usize {
    let Ok(listing) = std::fs::read_dir(data_dir.join(DIR_NAME)) else {
        return 0;
    };
    listing
        .flatten()
        .filter(|entry| is_key_dir(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .filter(|dir| own != Some(dir.as_path()))
        .filter(|dir| manifest_at(dir, folder).is_file())
        .count()
}

// ---------------------------------------------------------------------------
// Envelopes
// ---------------------------------------------------------------------------

/// `plain` sealed in envelopes of at most [`PART_BYTES`], each one's
/// additional data `<label>:<index>/<count>`, behind `magic`.
fn seal_envelopes(
    key: &[u8; 32],
    label: &str,
    magic: &[u8; 4],
    plain: &[u8],
    max_parts: usize,
) -> Result<Vec<u8>, AppError> {
    let parts: Vec<&[u8]> = if plain.is_empty() {
        vec![plain]
    } else {
        plain.chunks(PART_BYTES).collect()
    };
    if parts.len() > max_parts {
        return Err(AppError::new(
            "code_wiki_too_large",
            "This folder's wiki is too large to keep.",
        ));
    }
    let mut out = Vec::with_capacity(plain.len() + 64 * parts.len());
    out.extend_from_slice(magic);
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    for (index, part) in parts.iter().enumerate() {
        let sealed = crate::account::crypto::seal_binary(
            key,
            &format!("{label}:{index}/{}", parts.len()),
            part,
        )?;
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

/// What [`seal_envelopes`] sealed, or `None`.
fn open_envelopes(
    key: &[u8; 32],
    label: &str,
    magic: &[u8; 4],
    bytes: &[u8],
    max_parts: usize,
) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    let mut rest = bytes;
    if take(&mut rest, 4)? != magic {
        return None;
    }
    let count = word(&mut rest)?;
    if count == 0 || count > max_parts {
        return None;
    }
    let mut plain = zeroize::Zeroizing::new(Vec::new());
    for index in 0..count {
        let length = word(&mut rest)?;
        let sealed = take(&mut rest, length)?;
        let part =
            crate::account::crypto::open_chunk(key, &format!("{label}:{index}/{count}"), sealed)
                .ok()?;
        plain.extend_from_slice(&part);
    }
    rest.is_empty().then_some(plain)
}

fn index_label(id: &str) -> String {
    format!("subrosa-code-wiki-manifest:v{STORE_VERSION}:{id}")
}

/// A part's additional data: the folder, the part, and the file it was
/// written to. A file's name is new at every write, so an older envelope of
/// the same part, put in the place of the one the manifest names, does not
/// open: nothing needs hashing to tell it (sixth pass, M9).
fn part_label(id: &str, chunk: &str, file: &str) -> String {
    format!(
        "subrosa-code-wiki-part:v{STORE_VERSION}:{id}:{}:{file}",
        super::source::hash(chunk.as_bytes())
    )
}

// ---------------------------------------------------------------------------
// Parts
// ---------------------------------------------------------------------------

/// The key of the part a page lives in: a file's page in its file's part.
fn chunk_of_page(page: &Page) -> String {
    page.id.clone()
}

/// The key of the part of file `path`.
#[must_use]
pub fn chunk_of_file(path: &str) -> String {
    format!("file:{path}")
}

#[derive(Default)]
struct Chunk<'a> {
    state: Option<&'a FileState>,
    passages: Vec<&'a Passage>,
    pages: Vec<&'a Page>,
}

/// The wiki cut in its parts, by key.
fn chunks_of(wiki: &Wiki) -> BTreeMap<String, Chunk<'_>> {
    let mut out: BTreeMap<String, Chunk<'_>> = BTreeMap::new();
    for (path, state) in &wiki.files {
        out.entry(chunk_of_file(path)).or_default().state = Some(state);
    }
    for passage in &wiki.passages {
        out.entry(chunk_of_file(&passage.path))
            .or_default()
            .passages
            .push(passage);
    }
    for page in &wiki.pages {
        out.entry(chunk_of_page(page)).or_default().pages.push(page);
    }
    out
}

#[derive(Serialize)]
struct ChunkOut<'a> {
    state: Option<&'a FileState>,
    passages: &'a [&'a Passage],
    pages: &'a [&'a Page],
    /// The vector of each passage: its index in the blob.
    passage_vectors: Vec<Option<u32>>,
    /// The vector of each claim of each page.
    claim_vectors: Vec<Vec<Option<u32>>>,
}

#[derive(Deserialize)]
struct ChunkIn {
    state: Option<FileState>,
    passages: Vec<Passage>,
    pages: Vec<Page>,
    passage_vectors: Vec<Option<u32>>,
    claim_vectors: Vec<Vec<Option<u32>>>,
}

/// A part's plaintext: `SRWC`, the JSON's length and the JSON, then the
/// count of vectors and each one, its dimension and its components as
/// little-endian `f32`.
fn encode<'a>(chunk: &Chunk<'a>) -> Result<zeroize::Zeroizing<Vec<u8>>, AppError> {
    let mut vectors: Vec<&'a [f32]> = Vec::new();
    let mut slot = |vector: &'a Option<Vec<f32>>| {
        vector.as_ref().map(|vector| {
            vectors.push(vector);
            (vectors.len() - 1) as u32
        })
    };
    let passage_vectors: Vec<Option<u32>> =
        chunk.passages.iter().map(|p| slot(&p.vector)).collect();
    let claim_vectors: Vec<Vec<Option<u32>>> = chunk
        .pages
        .iter()
        .map(|page| page.claims.iter().map(|c| slot(&c.vector)).collect())
        .collect();
    let json = serde_json::to_vec(&ChunkOut {
        state: chunk.state,
        passages: &chunk.passages,
        pages: &chunk.pages,
        passage_vectors,
        claim_vectors,
    })
    .map_err(failed)?;
    let blob: usize = vectors.iter().map(|v| 4 + v.len() * 4).sum();
    let mut out = zeroize::Zeroizing::new(Vec::with_capacity(12 + json.len() + blob));
    out.extend_from_slice(CHUNK_MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&(vectors.len() as u32).to_le_bytes());
    for vector in vectors {
        out.extend_from_slice(&(vector.len() as u32).to_le_bytes());
        push_f32s(&mut out, vector);
    }
    Ok(out)
}

/// `values` as little-endian `f32` (`memory/recall.rs`'s encoding), copied
/// whole where the machine is little-endian.
fn push_f32s(out: &mut Vec<u8>, values: &[f32]) {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: the bytes of a live `f32` slice, read for the length of
        // the slice; on a little-endian machine they are its encoding.
        let bytes = unsafe {
            std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values))
        };
        out.extend_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    out.extend_from_slice(&crate::memory::recall::encode_embedding(values));
}

/// The `f32` values [`push_f32s`] wrote (`bytes` a multiple of 4).
fn read_f32s(bytes: &[u8]) -> Vec<f32> {
    #[cfg(target_endian = "little")]
    {
        let mut out = vec![0f32; bytes.len() / 4];
        // SAFETY: `out` holds exactly `bytes.len() / 4 * 4` bytes, its own,
        // and the two do not overlap; any bit pattern is an `f32`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                out.as_mut_ptr().cast::<u8>(),
                out.len() * 4,
            );
        }
        out
    }
    #[cfg(not(target_endian = "little"))]
    crate::memory::recall::decode_embedding(bytes)
}

/// What [`encode`] wrote, its vectors put back in place.
fn decode(plain: &[u8]) -> Option<ChunkIn> {
    let mut rest = plain;
    if take(&mut rest, 4)? != CHUNK_MAGIC {
        return None;
    }
    let length = word(&mut rest)?;
    let mut chunk: ChunkIn = serde_json::from_slice(take(&mut rest, length)?).ok()?;
    let count = word(&mut rest)?;
    let mut vectors = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        let dimension = word(&mut rest)?;
        let bytes = take(&mut rest, dimension.checked_mul(4)?)?;
        vectors.push(Some(read_f32s(bytes)));
    }
    if !rest.is_empty()
        || chunk.passage_vectors.len() != chunk.passages.len()
        || chunk.claim_vectors.len() != chunk.pages.len()
    {
        return None;
    }
    let mut give = |slot: Option<u32>| -> Option<Option<Vec<f32>>> {
        match slot {
            None => Some(None),
            Some(index) => vectors.get_mut(index as usize)?.take().map(Some),
        }
    };
    for (passage, slot) in chunk.passages.iter_mut().zip(chunk.passage_vectors.clone()) {
        passage.vector = give(slot)?;
    }
    for (page, slots) in chunk.pages.iter_mut().zip(chunk.claim_vectors.clone()) {
        if slots.len() != page.claims.len() {
            return None;
        }
        for (claim, slot) in page.claims.iter_mut().zip(slots) {
            claim.vector = give(slot)?;
        }
    }
    Some(chunk)
}

/// What the manifest keeps of a part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PartRef {
    /// Its file's name in the store's folder.
    file: String,
    /// Its sealed size.
    bytes: u64,
    /// The SHA-256 of its plaintext: a part whose content did not change
    /// is not written again.
    digest: String,
    /// The ids of the pages it holds.
    pages: Vec<String>,
}

/// The sealed manifest.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Index {
    version: u32,
    folder: String,
    prompt_version: String,
    spent_usd: f64,
    chunks: BTreeMap<String, PartRef>,
    /// The pages' order, and the files' order of the passages.
    page_order: Vec<String>,
    passage_order: Vec<String>,
}

/// The manifest of `folder` in `dir`: `Ok(None)` when none is kept,
/// `Err(())` when one is there that does not open with `key`.
fn read_index_at(dir: &Path, folder: &Path, key: &[u8; 32]) -> Result<Option<Index>, ()> {
    let bytes = match std::fs::read(manifest_at(dir, folder)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    open_index(&bytes, folder, key).map(Some).ok_or(())
}

#[cfg(test)]
fn read_index(data_dir: &Path, folder: &Path, key: &[u8; 32]) -> Option<Index> {
    read_index_at(&dir_of(data_dir, key), folder, key)
        .ok()
        .flatten()
}

fn open_index(bytes: &[u8], folder: &Path, key: &[u8; 32]) -> Option<Index> {
    let plain = open_envelopes(
        key,
        &index_label(&folder_id(folder)),
        INDEX_MAGIC,
        bytes,
        MAX_INDEX_PARTS,
    )?;
    let index: Index = serde_json::from_slice(&plain).ok()?;
    (index.version == STORE_VERSION && Path::new(&index.folder) == folder).then_some(index)
}

/// Whether the part `name` is a name this store gives a part of `id`:
/// `<id>.<hex>.part`, nothing else (no folder, no link to elsewhere).
fn part_name_is_ours(name: &str, id: &str) -> bool {
    name.strip_prefix(id)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".part"))
        .is_some_and(|middle| !middle.is_empty() && middle.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The part `chunk` the manifest names, if it is there, whole, and holds
/// what the manifest says it holds.
fn open_part(dir: &Path, id: &str, key: &[u8; 32], chunk: &str, part: &PartRef) -> Option<ChunkIn> {
    if !part_name_is_ours(&part.file, id) {
        return None;
    }
    let bytes = read_nofollow(&dir.join(&part.file))?;
    if bytes.len() as u64 != part.bytes {
        return None;
    }
    let plain = open_envelopes(
        key,
        &part_label(id, chunk, &part.file),
        PART_MAGIC,
        &bytes,
        MAX_CHUNK_PARTS,
    )?;
    let body = decode(&plain)?;
    // What it holds is its key's: its file's state and passages, and the
    // pages the manifest names.
    let file = chunk.strip_prefix("file:");
    let holds_its_own = body.state.is_none() || file.is_some();
    let passages_its_own = body.passages.iter().all(|p| Some(p.path.as_str()) == file);
    let pages: Vec<String> = body.pages.iter().map(chunk_of_page).collect();
    let pages_its_own = pages.iter().all(|page| page == chunk) && pages == part.pages;
    (holds_its_own && passages_its_own && pages_its_own).then_some(body)
}

/// The stored wiki of `folder`, if its manifest opens. A part it names
/// that is missing or does not open leaves its pages out, counted in
/// [`Wiki::damaged`].
#[must_use]
pub fn load(data_dir: &Path, folder: &Path, key: &dyn WikiKey) -> Option<Wiki> {
    let key = key.key().ok()?;
    load_checked(data_dir, folder, &key).ok().flatten()
}

/// A manifest kept in the key's own folder that does not open with it:
/// damaged, or written by a key that is gone. It is never written over nor
/// removed but by the person's `forget` (seventh pass, M11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unopened;

/// The stored wiki of `folder` sealed with `key`: `Ok(None)` when none is
/// kept, `Err(Unopened)` when its manifest is there and does not open.
pub fn load_checked(
    data_dir: &Path,
    folder: &Path,
    key: &[u8; 32],
) -> Result<Option<Wiki>, Unopened> {
    let dir = dir_of(data_dir, key);
    let Some(index) = read_index_at(&dir, folder, key).map_err(|()| Unopened)? else {
        return Ok(None);
    };
    let key = *key;
    let id = folder_id(folder);
    let mut wiki = Wiki {
        version: index.version,
        folder: index.folder.clone(),
        prompt_version: index.prompt_version.clone(),
        spent_usd: index.spent_usd,
        ..Wiki::default()
    };
    let mut passages: BTreeMap<String, Vec<Passage>> = BTreeMap::new();
    let mut pages: BTreeMap<String, Page> = BTreeMap::new();
    for (chunk, part) in &index.chunks {
        let Some(body) = open_part(&dir, &id, &key, chunk, part) else {
            wiki.damaged_parts += 1;
            wiki.damaged.extend(part.pages.iter().cloned());
            wiki.rewrite.insert(chunk.clone(), part.file.clone());
            continue;
        };
        if let (Some(state), Some(path)) = (body.state, chunk.strip_prefix("file:")) {
            wiki.files.insert(path.to_string(), state);
        }
        if let Some(path) = chunk.strip_prefix("file:") {
            if !body.passages.is_empty() {
                passages.insert(path.to_string(), body.passages);
            }
        }
        for page in body.pages {
            pages.insert(page.id.clone(), page);
        }
    }
    if wiki.damaged_parts > 0 {
        // Counted, never named (the kind of failure, not the file).
        eprintln!(
            "code wiki: {} part(s) of a kept wiki are missing or damaged",
            wiki.damaged_parts
        );
    }
    for path in &index.passage_order {
        if let Some(list) = passages.remove(path) {
            wiki.passages.extend(list);
        }
    }
    for list in passages.into_values() {
        wiki.passages.extend(list);
    }
    for id in &index.page_order {
        if let Some(page) = pages.remove(id) {
            wiki.pages.push(page);
        }
    }
    wiki.pages.extend(pages.into_values());
    Ok(Some(wiki))
}

/// Whether the wiki of `folder` is kept in a shape before this one (the
/// single sealed file of shapes 1 to 4, or a manifest of another shape):
/// it is read again, and that reading is paid (sixth pass, M9).
#[must_use]
///
/// Since shape 6 a wiki lives in its key's folder, so anything kept at the
/// older place (`<data>/code-wiki/<id>.wiki`, any shape) is older: it is
/// never opened, written over nor removed, only said (seventh pass, M11).
pub fn older_shape(data_dir: &Path, folder: &Path) -> bool {
    legacy_path_of(data_dir, folder).is_file()
}

/// Each part the manifest of `folder` names: its key, its file, its size.
#[cfg(test)]
pub fn part_files(
    data_dir: &Path,
    folder: &Path,
    key: &dyn WikiKey,
) -> Vec<(String, PathBuf, u64)> {
    let Some((index, dir)) = key.key().ok().and_then(|key| {
        read_index(data_dir, folder, &key).map(|index| (index, dir_of(data_dir, &key)))
    }) else {
        return Vec::new();
    };
    index
        .chunks
        .into_iter()
        .map(|(chunk, part)| (chunk, dir.join(&part.file), part.bytes))
        .collect()
}

/// Where the time of a load and of a save goes, phase by phase (the
/// measure of point 1, sixth pass): no write.
#[cfg(test)]
pub fn timings(data_dir: &Path, folder: &Path, wiki: &Wiki, key: &dyn WikiKey) -> String {
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let key = key.key().unwrap();
    let id = folder_id(folder);
    let dir = dir_of(data_dir, &key);
    let t = std::time::Instant::now();
    let index = read_index(data_dir, folder, &key).unwrap();
    let index_ms = ms(t);
    let (mut read_ms, mut open_ms, mut decode_ms) = (0.0, 0.0, 0.0);
    for (chunk, part) in &index.chunks {
        let t = std::time::Instant::now();
        let bytes = read_nofollow(&dir.join(&part.file)).unwrap();
        read_ms += ms(t);
        let t = std::time::Instant::now();
        let plain = open_envelopes(
            &key,
            &part_label(&id, chunk, &part.file),
            PART_MAGIC,
            &bytes,
            MAX_CHUNK_PARTS,
        )
        .unwrap();
        open_ms += ms(t);
        let t = std::time::Instant::now();
        let _ = decode(&plain).unwrap();
        decode_ms += ms(t);
    }
    let (mut encode_ms, mut digest_ms, mut seal_ms) = (0.0, 0.0, 0.0);
    let t = std::time::Instant::now();
    let chunks = chunks_of(wiki);
    let cut_ms = ms(t);
    for (chunk, content) in &chunks {
        let t = std::time::Instant::now();
        let plain = encode(content).unwrap();
        encode_ms += ms(t);
        let t = std::time::Instant::now();
        let _ = super::source::hash(&plain);
        digest_ms += ms(t);
        let t = std::time::Instant::now();
        let _ = seal_envelopes(
            &key,
            &part_label(&id, chunk, "x"),
            PART_MAGIC,
            &plain,
            MAX_CHUNK_PARTS,
        );
        seal_ms += ms(t);
    }
    format!(
        "load: manifest {index_ms:.0} ms, read {read_ms:.0} ms, open {open_ms:.0} ms, decode {decode_ms:.0} ms; save: cut {cut_ms:.0} ms, encode {encode_ms:.0} ms, digest {digest_ms:.0} ms, seal {seal_ms:.0} ms"
    )
}

/// What a save wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// Bytes written: the parts written again, the manifest, the state.
    pub written: u64,
    /// Parts written again, and parts kept as they were.
    pub parts_written: usize,
    pub parts_kept: usize,
}

/// What a test sees of a save's writes, in their order: a part, the
/// manifest, the state; an `Err` makes that write fail.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    Part,
    Manifest,
    State,
}

#[cfg(test)]
type WriteHook = Box<dyn FnMut(Write) -> Result<(), String> + Send>;

#[cfg(test)]
static WRITE_HOOKS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, WriteHook>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Sets the hook of the saves under `data_dir` (a test's own folder).
#[cfg(test)]
pub fn on_write(data_dir: &Path, hook: Option<WriteHook>) {
    let mut hooks = WRITE_HOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match hook {
        Some(hook) => {
            hooks.insert(data_dir.to_path_buf(), hook);
        }
        None => {
            hooks.remove(data_dir);
        }
    }
}

#[cfg(test)]
fn hook(data_dir: &Path, write: Write) -> Result<(), AppError> {
    let mut hooks = WRITE_HOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match hooks.get_mut(data_dir) {
        Some(hook) => hook(write).map_err(failed),
        None => Ok(()),
    }
}

/// Writes the wiki of `folder`, sealed, owner only: the parts whose content
/// changed, each beside its place and renamed; then the manifest, beside
/// its place and renamed over the last, last; then the [`Manifest`]; then
/// the parts no manifest names any more go.
pub fn save(
    data_dir: &Path,
    folder: &Path,
    wiki: &Wiki,
    key: &dyn WikiKey,
) -> Result<Saved, AppError> {
    let key = key.key()?;
    let id = folder_id(folder);
    let dir = dir_of(data_dir, &key);
    create_private_dir(&dir)?;
    // A manifest of its folder that does not open is never written over
    // (seventh pass, M11): the caller refused before anything was paid.
    let previous = read_index_at(&dir, folder, &key)
        .map_err(|()| unopened_error())?
        .unwrap_or_default();
    let mut index = Index {
        version: STORE_VERSION,
        folder: folder.to_string_lossy().into_owned(),
        prompt_version: wiki.prompt_version.clone(),
        spent_usd: wiki.spent_usd,
        chunks: BTreeMap::new(),
        page_order: wiki.pages.iter().map(|page| page.id.clone()).collect(),
        passage_order: Vec::new(),
    };
    let mut seen_path = BTreeSet::new();
    for passage in &wiki.passages {
        if seen_path.insert(passage.path.as_str()) {
            index.passage_order.push(passage.path.clone());
        }
    }
    let mut saved = Saved::default();
    let mut written_now: Vec<PathBuf> = Vec::new();
    let undo = |written: &[PathBuf]| {
        for path in written {
            let _ = std::fs::remove_file(path);
        }
    };
    for (chunk, content) in chunks_of(wiki) {
        let plain = encode(&content)?;
        let digest = super::source::hash(&plain);
        let pages: Vec<String> = content
            .pages
            .iter()
            .map(|page| chunk_of_page(page))
            .collect();
        if let Some(kept) = previous.chunks.get(&chunk) {
            let on_disk = std::fs::symlink_metadata(dir.join(&kept.file))
                .is_ok_and(|meta| meta.is_file() && meta.len() == kept.bytes);
            // A part the load found damaged is written again, even when what
            // it holds did not change (seventh pass, B26).
            let damaged = wiki.rewrite.get(&chunk) == Some(&kept.file);
            if kept.digest == digest && kept.pages == pages && on_disk && !damaged {
                index.chunks.insert(chunk, kept.clone());
                saved.parts_kept += 1;
                continue;
            }
        }
        if plain.len() as u64 > MAX_CHUNK_BYTES {
            undo(&written_now);
            return Err(AppError::new(
                "code_wiki_too_large",
                "A part of this folder's wiki is too large to keep.",
            ));
        }
        let file = format!("{id}.{}.part", uuid::Uuid::new_v4().simple());
        let sealed = match seal_envelopes(
            &key,
            &part_label(&id, &chunk, &file),
            PART_MAGIC,
            &plain,
            MAX_CHUNK_PARTS,
        ) {
            Ok(sealed) => sealed,
            Err(error) => {
                undo(&written_now);
                return Err(error);
            }
        };
        let path = dir.join(&file);
        #[cfg(test)]
        if let Err(error) = hook(data_dir, Write::Part) {
            undo(&written_now);
            return Err(error);
        }
        if let Err(error) = replace(&path, folder, &sealed) {
            undo(&written_now);
            return Err(error);
        }
        written_now.push(path);
        saved.written += sealed.len() as u64;
        saved.parts_written += 1;
        index.chunks.insert(
            chunk,
            PartRef {
                file,
                bytes: sealed.len() as u64,
                digest,
                pages,
            },
        );
    }
    sync_dir(&dir);
    // The manifest last: until it is renamed in place, the wiki on disk is
    // the last one, whole.
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(&index).map_err(failed)?);
    let sealed = match seal_envelopes(
        &key,
        &index_label(&id),
        INDEX_MAGIC,
        &plain,
        MAX_INDEX_PARTS,
    ) {
        Ok(sealed) => sealed,
        Err(error) => {
            undo(&written_now);
            return Err(error);
        }
    };
    #[cfg(test)]
    if let Err(error) = hook(data_dir, Write::Manifest) {
        undo(&written_now);
        return Err(error);
    }
    if let Err(error) = replace(&manifest_at(&dir, folder), folder, &sealed) {
        undo(&written_now);
        return Err(error);
    }
    saved.written += sealed.len() as u64;
    let manifest = serde_json::to_vec(&Manifest::of(wiki, &index)).map_err(failed)?;
    #[cfg(test)]
    hook(data_dir, Write::State)?;
    replace(&state_at(&dir, folder), folder, &manifest)?;
    saved.written += manifest.len() as u64;
    // The parts the new manifest does not name: those the last one named,
    // and the leftovers of saves that stopped.
    let named: BTreeSet<&str> = index
        .chunks
        .values()
        .map(|part| part.file.as_str())
        .collect();
    for part in previous.chunks.values() {
        if !named.contains(part.file.as_str()) && part_name_is_ours(&part.file, &id) {
            let _ = std::fs::remove_file(dir.join(&part.file));
        }
    }
    remove_leftovers(&dir, &id, &named, LEFTOVER_AGE);
    Ok(saved)
}

/// The refusal of a manifest that does not open (seventh pass, M11).
#[must_use]
pub fn unopened_error() -> AppError {
    AppError::new(
        "code_wiki_unopened",
        crate::tr!(
            "The kept wiki of this folder cannot be opened with this device's key, so it is left as it is and nothing is read or paid. Forget the folder's wiki to read it again."
        ),
    )
}

/// Removes the parts of `id` no manifest names (`named`), older than `age`.
fn remove_leftovers(dir: &Path, id: &str, named: &BTreeSet<&str>, age: std::time::Duration) {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in listing.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let leftover = part_name_is_ours(&name, id)
            || (name.starts_with(&format!(".{id}.")) && name.ends_with(".tmp"));
        if !leftover || named.contains(name.as_str()) {
            continue;
        }
        let old = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|elapsed| elapsed >= age);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Puts `bytes` at `path`, written beside it and renamed over it.
fn replace(path: &Path, folder: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let dir = path.parent().ok_or_else(|| failed("no folder"))?;
    create_private_dir(dir)?;
    let temporary = dir.join(format!(
        ".{}.{}.tmp",
        folder_id(folder),
        uuid::Uuid::new_v4().simple()
    ));
    if let Err(error) = write_private(&temporary, bytes) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        failed(error)
    })
}

fn sync_dir(dir: &Path) {
    if let Ok(handle) = std::fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

// ---------------------------------------------------------------------------
// Before anything is paid
// ---------------------------------------------------------------------------

/// Whether the store of the wikis under `data_dir` can be written: an empty
/// file made beside the wiki's place under a name of its own, renamed as a
/// save renames, then removed. No byte is written (sixth pass, B23): the
/// room is [`free_bytes`]'s question. `Err` with the cause (fourth pass,
/// B14). Its name is its own, so trials made together never meet and need
/// no lock (fifth pass, M8).
pub fn probe(dir: &Path, folder: &Path) -> Result<(), String> {
    create_private_dir(dir).map_err(|error| error.message)?;
    let id = folder_id(folder);
    let unique = uuid::Uuid::new_v4().simple();
    let temporary = dir.join(format!(".{id}.{unique}.probe.tmp"));
    let path = dir.join(format!(".{id}.{unique}.probe"));
    let made = open_private(&temporary)
        .and_then(|file| file.sync_all().map_err(failed))
        .and_then(|()| std::fs::rename(&temporary, &path).map_err(failed));
    if let Err(error) = made {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.message);
    }
    std::fs::remove_file(&path).map_err(|error| error.to_string())
}

/// The file a writer of the wiki of `folder` holds in `dir` (seventh pass,
/// M10). It is never removed: removing a lock file another process holds
/// open would let a third one lock a new file of the same name.
#[must_use]
pub fn lock_path(dir: &Path, folder: &Path) -> PathBuf {
    dir.join(format!("{}.lock", folder_id(folder)))
}

/// Takes the wiki's lock unless another holder has it (`Ok(None)`): an
/// exclusive `flock` on Unix, `LockFileEx` on Windows
/// (`std::fs::File::try_lock`). It is given back when the file returned is
/// dropped, or when the process ends, however it ends.
pub fn try_lock(dir: &Path, folder: &Path) -> Result<Option<std::fs::File>, String> {
    create_private_dir(dir).map_err(|error| error.message)?;
    let file = open_lock(&lock_path(dir, folder)).map_err(|error| error.to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error.to_string()),
    }
}

#[cfg(unix)]
fn open_lock(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

#[cfg(not(unix))]
fn open_lock(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
static FAKE_FREE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, u64>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Makes [`free_bytes`] answer `bytes` for the store under `data_dir` (a
/// test's own folder): a disk as full as a test wants, nothing filled.
#[cfg(test)]
pub fn fake_free(data_dir: &Path, bytes: Option<u64>) {
    let mut fake = FAKE_FREE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match bytes {
        Some(bytes) => {
            fake.insert(data_dir.to_path_buf(), bytes);
        }
        None => {
            fake.remove(data_dir);
        }
    }
}

/// The bytes this process may still write on the disk of the store under
/// `data_dir` (`statfs`/`statvfs`: the blocks free to a user, times their
/// size).
pub fn free_bytes(data_dir: &Path) -> Result<u64, String> {
    #[cfg(test)]
    if let Some(bytes) = FAKE_FREE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(data_dir)
    {
        return Ok(*bytes);
    }
    let dir = data_dir.join(DIR_NAME);
    let at = if dir.is_dir() {
        dir
    } else {
        data_dir.to_path_buf()
    };
    disk_free(&at)
}

#[cfg(test)]
thread_local! {
    /// Where this thread last read a disk's free space (seventh pass, B30:
    /// the free space is the store's disk's, never another's).
    pub static STATFS_AT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn statfs_seen(_at: &Path) {
    #[cfg(test)]
    STATFS_AT.with(|seen| *seen.borrow_mut() = Some(_at.to_path_buf()));
}

#[cfg(target_os = "macos")]
fn disk_free(at: &Path) -> Result<u64, String> {
    statfs_seen(at);
    use std::os::unix::ffi::OsStrExt as _;
    let path = std::ffi::CString::new(at.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: a NUL-terminated path and a structure of the size statfs writes.
    if unsafe { libc::statfs(path.as_ptr(), &raw mut info) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(info.f_bavail.saturating_mul(u64::from(info.f_bsize)))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn disk_free(at: &Path) -> Result<u64, String> {
    statfs_seen(at);
    use std::os::unix::ffi::OsStrExt as _;
    let path = std::ffi::CString::new(at.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let mut info: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a NUL-terminated path and a structure of the size statvfs writes.
    if unsafe { libc::statvfs(path.as_ptr(), &raw mut info) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    #[allow(clippy::unnecessary_cast)]
    Ok((info.f_bavail as u64).saturating_mul(info.f_frsize as u64))
}

#[cfg(windows)]
fn disk_free(at: &Path) -> Result<u64, String> {
    statfs_seen(at);
    use std::os::windows::ffi::OsStrExt as _;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = at.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0u64;
    // SAFETY: a NUL-terminated wide path alive for the whole call, and a
    // u64 the call writes.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&raw mut available), None, None) }
        .map_err(|error| error.to_string())?;
    Ok(available)
}

#[cfg(not(any(unix, windows)))]
fn disk_free(_: &Path) -> Result<u64, String> {
    Err("the free space of this disk cannot be read here".to_string())
}

/// The most bytes this process may write in one file (`RLIMIT_FSIZE`).
#[must_use]
pub fn largest_file_allowed() -> u64 {
    #[cfg(unix)]
    {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: a structure of the size getrlimit writes.
        if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) } == 0
            && limit.rlim_cur != libc::RLIM_INFINITY
        {
            #[allow(clippy::unnecessary_cast)]
            return limit.rlim_cur as u64;
        }
    }
    u64::MAX
}

/// The JSON a vector-free part takes beside its text, at most, per
/// passage and per claim: numbers, hashes and the JSON's own marks; the
/// paths are counted apart, as written (seventh pass, B27).
const PASSAGE_OVERHEAD: u64 = 512;
const CLAIM_OVERHEAD: u64 = 1024;
/// What the sealing adds, per envelope, and the part's own header.
const SEAL_OVERHEAD: u64 = 64;
/// The most claims one page keeps (`read::MAX_CLAIMS_PER_PAGE`).
pub const MAX_CLAIMS_PER_PAGE: usize = 64;
/// The most bytes a page's summary and sentences take: what the replies of
/// its calls may write, at most 8 bytes a token. The one part of a bound
/// not counted from what is written: a model's reply is not known before
/// it is paid.
fn page_text_bound(calls: usize) -> u64 {
    (calls as u64) * u64::from(super::read::MAX_TOKENS) * 8
}

/// The bytes `text` takes written in JSON, its quotes and escapes counted
/// as `serde_json` writes them (seventh pass, B27).
#[must_use]
pub fn json_len(text: &str) -> u64 {
    serde_json::to_string(text).map_or(text.len() as u64 * 6 + 2, |json| json.len() as u64)
}

/// The bytes one vector takes in a part.
#[must_use]
pub fn vector_bytes() -> u64 {
    4 + (EXPECTED_DIMENSION as u64) * 4
}

/// The most a part of file `path` holding `text` takes once read and
/// embedded, sealed: its passages, each with its text and a vector, its
/// state, and its page when it will have one (`read::needs_page`, seventh
/// pass, B28): its summary and its sentences, each with a vector.
///
/// Asked of every file before anything is paid, so first without parsing
/// the file: every passage but the last has at least `index::MIN_LINES`
/// lines, and two parts of a map pass hold together at least
/// `read::PART_CHARS` characters. Only a file past the bound that way is
/// cut, its definitions found, for its exact count of passages.
#[must_use]
pub fn chunk_bound(path: &str, text: &str) -> u64 {
    let lines = text.lines().count();
    let calls = if text.len() <= super::read::PART_CHARS {
        1
    } else {
        2 * text.len() / super::read::PART_CHARS + 1
    };
    let quick = bound_of(path, text, lines / super::index::MIN_LINES + 1, calls);
    if quick <= MAX_CHUNK_BYTES {
        return quick;
    }
    let passages = super::index::cut(text, &super::read::definition_starts(path, text)).len();
    bound_of(path, text, passages, calls)
}

fn bound_of(path: &str, text: &str, passages: usize, calls: usize) -> u64 {
    let page = if super::read::needs_page(text) {
        page_plain_bound(calls, std::iter::once(path))
    } else {
        0
    };
    let plain = json_len(text).saturating_mul(2)
        + passages as u64 * (PASSAGE_OVERHEAD + vector_bytes() + json_len(path))
        + page
        + 1024;
    plain + SEAL_OVERHEAD * (plain / PART_BYTES as u64 + 2)
}

/// The most a page written by `calls` calls from `sources` (the files it
/// keeps with their fingerprints) takes, sealed: its text, its sentences
/// each with a vector and a citation of one of its sources, and every
/// source as written (seventh pass, B27: a folder's page keeps each of its
/// files, the architecture every file of the repository).
#[must_use]
pub fn page_bound<'a>(calls: usize, sources: impl IntoIterator<Item = &'a str>) -> u64 {
    let plain = page_plain_bound(calls, sources);
    plain + SEAL_OVERHEAD * (plain / PART_BYTES as u64 + 2)
}

fn page_plain_bound<'a>(calls: usize, sources: impl IntoIterator<Item = &'a str>) -> u64 {
    let (listed, longest) = listed(sources);
    page_text_bound(calls)
        + MAX_CLAIMS_PER_PAGE as u64 * (CLAIM_OVERHEAD + vector_bytes() + longest)
        + listed
        + 4 * longest
        + 4096
}

/// Each source as a page keeps it (its path, its fingerprint of 64 hex
/// characters, the JSON's marks), and the longest path, as written.
fn listed<'a>(sources: impl IntoIterator<Item = &'a str>) -> (u64, u64) {
    sources.into_iter().fold((0, 0), |(listed, longest), path| {
        let written = json_len(path);
        (listed + written + 64 + 8, longest.max(written))
    })
}

/// What a page is expected to take, sealed: what the room of a reading
/// counts for it (seventh pass, B28), never a bound. A page is expected to
/// keep [`EXPECTED_CLAIMS_PER_PAGE`] sentences of [`EXPECTED_CLAIM_BYTES`],
/// each with its vector, and a summary of [`EXPECTED_SUMMARY_BYTES`].
///
/// Why an expectation and not the bound: the bound of a page counts 64
/// sentences and every token its calls may write, eight times what pages
/// hold, and on this repository it asked 13 times what a reading writes
/// (4 059 MiB for 306). What a reading writes is otherwise known before
/// anything is paid (a file's part as it is encoded now, a vector for each
/// one it will embed): only the pages are not. A reading short of room
/// stops at its first save that fails and loses only the pages since its
/// last one (fifth pass, B18, tested), so the room asks what is expected,
/// with a margin of two on the sentences (the measure's realistic wiki
/// keeps 8, and a page at most 64), and a single part's bound is asked
/// apart, against what a part holds and `RLIMIT_FSIZE`.
#[must_use]
pub fn page_estimate<'a>(sources: impl IntoIterator<Item = &'a str>) -> u64 {
    let (listed, longest) = listed(sources);
    let plain = EXPECTED_SUMMARY_BYTES
        + EXPECTED_CLAIMS_PER_PAGE as u64
            * (EXPECTED_CLAIM_BYTES + CLAIM_JSON_BYTES + vector_bytes() + 8 + longest)
        + listed
        + 4 * longest
        + 512;
    plain + SEAL_OVERHEAD * (plain / PART_BYTES as u64 + 2)
}

/// The sentences a page is expected to keep (twice the measure's 8).
pub const EXPECTED_CLAIMS_PER_PAGE: usize = 16;
/// A sentence's expected text, in bytes.
pub const EXPECTED_CLAIM_BYTES: u64 = 320;
/// A page's expected summary, in bytes.
pub const EXPECTED_SUMMARY_BYTES: u64 = 1536;
/// A sentence's citation and marks in JSON beside its path: its line, the
/// line's hash and the file's fingerprint (64 hex characters each).
const CLAIM_JSON_BYTES: u64 = 220;

/// The size, before sealing, of each part of `wiki` among `keys` as a save
/// would write it now (absent: the wiki has no such part yet).
#[must_use]
pub fn plain_sizes(wiki: &Wiki, keys: &BTreeSet<String>) -> BTreeMap<String, u64> {
    chunks_of(wiki)
        .into_iter()
        .filter(|(key, _)| keys.contains(key))
        .filter_map(|(key, chunk)| encode(&chunk).ok().map(|plain| (key, plain.len() as u64)))
        .collect()
}

/// What a sealed part takes beside its plaintext.
#[must_use]
pub fn sealed_size(plain: u64) -> u64 {
    plain + SEAL_OVERHEAD * (plain / PART_BYTES as u64 + 2)
}

/// The size of the part `key` of `wiki` sealed as a save would seal it
/// (a test's measure of what is really written, B27).
#[cfg(test)]
pub fn sealed_part_size(wiki: &Wiki, key: &str) -> Option<u64> {
    let chunks = chunks_of(wiki);
    let plain = encode(chunks.get(key)?).ok()?;
    seal_envelopes(
        &[7; 32],
        &part_label("x", key, "y"),
        PART_MAGIC,
        &plain,
        MAX_CHUNK_PARTS,
    )
    .ok()
    .map(|sealed| sealed.len() as u64)
}

/// The most the manifests take for a wiki of `parts` parts: the sealed
/// one (each part's entry) and the state beside it.
#[must_use]
pub fn manifest_bound(parts: usize, paths_bytes: u64) -> u64 {
    (parts as u64) * 1024 + paths_bytes * 2 + 64 * 1024
}

/// What the kept wiki of `folder` takes on disk now in the key's folder
/// `dir` (0: none): its manifest, its state and every part of it.
#[must_use]
pub fn disk_bytes(dir: &Path, folder: &Path) -> u64 {
    let id = folder_id(folder);
    let Ok(listing) = std::fs::read_dir(dir) else {
        return 0;
    };
    listing
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&id))
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

/// Forgets the wiki of `folder` in the key's folder `dir`: its manifest,
/// its state, its parts, a manifest that does not open included (the
/// person asked). Another key's folder, and the older place, are never
/// touched (seventh pass, M11).
pub fn forget(dir: &Path, folder: &Path) -> Result<bool, AppError> {
    let _ = std::fs::remove_file(state_at(dir, folder));
    let id = folder_id(folder);
    if let Ok(listing) = std::fs::read_dir(dir) {
        for entry in listing.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if part_name_is_ours(&name, &id) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    match std::fs::remove_file(manifest_at(dir, folder)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed(error)),
    }
}

/// What forgetting the other keys' wikis of a folder did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Others {
    /// Wikis removed, one for each other key's folder that kept one.
    pub forgotten: usize,
    /// Wikis left because another process was writing them at that moment.
    pub busy: usize,
}

/// Forgets the wikis of `folder` the other keys' folders keep (another
/// program's, or a key made again), `own` excepted: the manifest, the
/// state and the parts of each, as [`forget`] removes one. It is the
/// person's to ask and nothing calls it on its own (eighth pass, B32). A
/// wiki another process holds the lock of is left, and counted. The older
/// place and the other folders of the same key are never touched.
pub fn forget_others(
    data_dir: &Path,
    folder: &Path,
    own: Option<&Path>,
) -> Result<Others, AppError> {
    let mut done = Others::default();
    let Ok(listing) = std::fs::read_dir(data_dir.join(DIR_NAME)) else {
        return Ok(done);
    };
    let mut dirs: Vec<PathBuf> = listing
        .flatten()
        .filter(|entry| is_key_dir(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .filter(|dir| own != Some(dir.as_path()))
        .filter(|dir| manifest_at(dir, folder).is_file())
        .collect();
    dirs.sort();
    for dir in dirs {
        match try_lock(&dir, folder) {
            Ok(Some(_held)) => {
                if forget(&dir, folder)? {
                    done.forgotten += 1;
                }
            }
            Ok(None) => done.busy += 1,
            Err(cause) => return Err(failed(cause)),
        }
    }
    Ok(done)
}

/// What `status` knows of a wiki without its key: counts, and its parts,
/// never a file, not even by a digest (seventh pass, B29). Whoever could
/// tell a file from the state without the key could confirm it as well:
/// a guessed path, a known content. So a file's standing is the key's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub pages: usize,
    pub spent_usd: f64,
    /// Each part's file, its size rounded up to a whole [`SIZE_BLOCK`] and
    /// how many pages it holds, in the order of the files' names (random at
    /// every write), never the order of the paths: `status` without the key
    /// tells a part gone or of another size by a block or more (sixth pass,
    /// M9; seventh pass, B29, B31). A part of the same block but other
    /// bytes is told with the key.
    #[serde(default)]
    pub parts: Vec<(String, u64, usize)>,
}

/// The block the state in clear rounds a part's size up to (eighth pass,
/// B31). An exact size confirms a file guessed whole: the same path and
/// content sealed by anyone's key weigh as many bytes. A block of 4 KiB, a
/// file system's own, hides every small file among the others of its block,
/// and `status` still sees a part that grew or shrank by a block, or went.
pub const SIZE_BLOCK: u64 = 4096;

/// `bytes` rounded up to the next multiple of [`SIZE_BLOCK`].
#[must_use]
pub fn block_up(bytes: u64) -> u64 {
    bytes.div_ceil(SIZE_BLOCK).saturating_mul(SIZE_BLOCK)
}

impl Manifest {
    /// The manifest of `wiki`, kept under `index`.
    #[must_use]
    fn of(wiki: &Wiki, index: &Index) -> Self {
        let mut parts: Vec<(String, u64, usize)> = index
            .chunks
            .values()
            .map(|part| (part.file.clone(), block_up(part.bytes), part.pages.len()))
            .collect();
        parts.sort();
        Self {
            version: STORE_VERSION,
            pages: wiki.pages.len(),
            spent_usd: wiki.spent_usd,
            parts,
        }
    }

    /// How many parts it names are missing or of another size in the key's
    /// folder `dir`, and the pages they hold.
    #[must_use]
    pub fn missing(&self, dir: &Path) -> (usize, usize) {
        self.parts
            .iter()
            .filter(|(file, bytes, _)| {
                file.contains('/')
                    || !std::fs::symlink_metadata(dir.join(file))
                        .is_ok_and(|meta| meta.is_file() && block_up(meta.len()) == *bytes)
            })
            .fold((0, 0), |(parts, pages), (_, _, held)| {
                (parts + 1, pages + held)
            })
    }
}

fn state_at(dir: &Path, folder: &Path) -> PathBuf {
    dir.join(format!("{}.state", folder_id(folder)))
}

/// Where the state of the wiki of `folder` sealed with `key` lives.
#[must_use]
pub fn manifest_path(data_dir: &Path, folder: &Path, key: &dyn WikiKey) -> PathBuf {
    let key = key.key().map(|key| *key).unwrap_or([0; 32]);
    state_at(&dir_of(data_dir, &key), folder)
}

/// The state of `folder` in the key's folder `dir`, if one of this shape
/// is kept.
#[must_use]
pub fn load_manifest(dir: &Path, folder: &Path) -> Option<Manifest> {
    let bytes = std::fs::read(state_at(dir, folder)).ok()?;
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

/// A part's bytes, never through a link.
#[cfg(unix)]
fn read_nofollow(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(not(unix))]
fn read_nofollow(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    std::fs::read(path).ok()
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    use std::io::Write as _;
    let mut file = open_private(path)?;
    file.write_all(bytes).map_err(failed)?;
    file.sync_all().map_err(failed)
}
