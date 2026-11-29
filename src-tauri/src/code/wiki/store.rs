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
pub const STORE_VERSION: u32 = 5;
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
/// The first bytes of a sealed manifest, of a sealed part, of the single
/// file of shapes 1 to 4.
const INDEX_MAGIC: &[u8; 4] = b"SRWM";
const PART_MAGIC: &[u8; 4] = b"SRWP";
const OLD_MAGIC: &[u8; 4] = b"SRWK";
/// The first bytes of a part's plaintext.
const CHUNK_MAGIC: &[u8; 4] = b"SRWC";
/// A part no manifest names, older than this, is a leftover of a save
/// that stopped, and is removed.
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

/// Where the manifest of the wiki of `folder` lives under `data_dir`.
#[must_use]
pub fn path_of(data_dir: &Path, folder: &Path) -> PathBuf {
    data_dir
        .join(DIR_NAME)
        .join(format!("{}.wiki", folder_id(folder)))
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

fn read_index(data_dir: &Path, folder: &Path, key: &[u8; 32]) -> Option<Index> {
    let bytes = std::fs::read(path_of(data_dir, folder)).ok()?;
    let plain = open_envelopes(
        key,
        &index_label(&folder_id(folder)),
        INDEX_MAGIC,
        &bytes,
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
    let index = read_index(data_dir, folder, &key)?;
    let id = folder_id(folder);
    let dir = data_dir.join(DIR_NAME);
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
    Some(wiki)
}

/// Whether the wiki of `folder` is kept in a shape before this one (the
/// single sealed file of shapes 1 to 4, or a manifest of another shape):
/// it is read again, and that reading is paid (sixth pass, M9).
#[must_use]
pub fn older_shape(data_dir: &Path, folder: &Path) -> bool {
    let mut head = [0u8; 4];
    let opened = std::fs::File::open(path_of(data_dir, folder))
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head));
    if opened.is_ok() && &head == OLD_MAGIC {
        return true;
    }
    std::fs::read(manifest_path(data_dir, folder))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value.get("version").and_then(serde_json::Value::as_u64))
        .is_some_and(|version| version < u64::from(STORE_VERSION))
}

/// Each part the manifest of `folder` names: its key, its file, its size.
#[cfg(test)]
pub fn part_files(
    data_dir: &Path,
    folder: &Path,
    key: &dyn WikiKey,
) -> Vec<(String, PathBuf, u64)> {
    let Some(index) = key
        .key()
        .ok()
        .and_then(|key| read_index(data_dir, folder, &key))
    else {
        return Vec::new();
    };
    let dir = data_dir.join(DIR_NAME);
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
    let dir = data_dir.join(DIR_NAME);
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
    let dir = data_dir.join(DIR_NAME);
    create_private_dir(&dir)?;
    let previous = read_index(data_dir, folder, &key).unwrap_or_default();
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
            if kept.digest == digest && kept.pages == pages && on_disk {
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
    if let Err(error) = replace(&path_of(data_dir, folder), folder, &sealed) {
        undo(&written_now);
        return Err(error);
    }
    saved.written += sealed.len() as u64;
    let manifest = serde_json::to_vec(&Manifest::of(wiki, folder, &index)).map_err(failed)?;
    #[cfg(test)]
    hook(data_dir, Write::State)?;
    replace(&manifest_path(data_dir, folder), folder, &manifest)?;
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
pub fn probe(data_dir: &Path, folder: &Path) -> Result<(), String> {
    let dir = data_dir.join(DIR_NAME);
    create_private_dir(&dir).map_err(|error| error.message)?;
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

#[cfg(target_os = "macos")]
fn disk_free(at: &Path) -> Result<u64, String> {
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
/// passage and per claim: paths, numbers, hashes and escapes.
const PASSAGE_OVERHEAD: u64 = 512;
const CLAIM_OVERHEAD: u64 = 1024;
/// What the sealing adds, per envelope, and the part's own header.
const SEAL_OVERHEAD: u64 = 64;
/// The most claims one page keeps (`read::MAX_CLAIMS_PER_PAGE`).
pub const MAX_CLAIMS_PER_PAGE: usize = 64;
/// The most bytes a page's summary and sentences take: what the replies of
/// its calls may write, at most 8 bytes a token.
fn page_text_bound(calls: usize) -> u64 {
    (calls as u64) * u64::from(super::read::MAX_TOKENS) * 8
}

/// The bytes one vector takes in a part.
#[must_use]
pub fn vector_bytes() -> u64 {
    4 + (EXPECTED_DIMENSION as u64) * 4
}

/// The most a part of file `path` holding `text` takes once read and
/// embedded, sealed: its passages, each with its text and a vector, its
/// state, its page (its summary and its sentences, each with a vector).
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
    let plain = (text.len() as u64).saturating_mul(2)
        + passages as u64 * (PASSAGE_OVERHEAD + vector_bytes() + path.len() as u64)
        + derived_page_bound(calls)
        + 1024;
    plain + SEAL_OVERHEAD * (plain / PART_BYTES as u64 + 2)
}

/// The most a page written by `calls` calls takes, sealed.
#[must_use]
pub fn derived_page_bound(calls: usize) -> u64 {
    page_text_bound(calls) + MAX_CLAIMS_PER_PAGE as u64 * (CLAIM_OVERHEAD + vector_bytes()) + 4096
}

/// The most the manifests take for a wiki of `parts` parts: the sealed
/// one (each part's entry) and the state beside it.
#[must_use]
pub fn manifest_bound(parts: usize, paths_bytes: u64) -> u64 {
    (parts as u64) * 1024 + paths_bytes * 2 + 64 * 1024
}

/// What the kept wiki of `folder` takes on disk now (0: none): its
/// manifest, its state and every part of it in the store's folder.
#[must_use]
pub fn disk_bytes(data_dir: &Path, folder: &Path) -> u64 {
    let id = folder_id(folder);
    let Ok(listing) = std::fs::read_dir(data_dir.join(DIR_NAME)) else {
        return 0;
    };
    listing
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&id))
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

/// Forgets the wiki of `folder`: its manifest, its state, its parts.
pub fn forget(data_dir: &Path, folder: &Path) -> Result<bool, AppError> {
    let _ = std::fs::remove_file(manifest_path(data_dir, folder));
    let id = folder_id(folder);
    if let Ok(listing) = std::fs::read_dir(data_dir.join(DIR_NAME)) {
        for entry in listing.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if part_name_is_ours(&name, &id) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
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
    /// Each part's file, its size and how many pages it holds: `status`
    /// without the key tells a part gone or of another size (sixth pass,
    /// M9). A part of the right size but other bytes is told with the key.
    #[serde(default)]
    pub parts: Vec<(String, u64, usize)>,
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
    /// The manifest of `wiki`, kept under `index`.
    #[must_use]
    fn of(wiki: &Wiki, folder: &Path, index: &Index) -> Self {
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
            parts: index
                .chunks
                .values()
                .map(|part| (part.file.clone(), part.bytes, part.pages.len()))
                .collect(),
        }
    }

    /// How many parts it names are missing or of another size under
    /// `data_dir`, and the pages they hold.
    #[must_use]
    pub fn missing(&self, data_dir: &Path) -> (usize, usize) {
        let dir = data_dir.join(DIR_NAME);
        self.parts
            .iter()
            .filter(|(file, bytes, _)| {
                file.contains('/')
                    || !std::fs::symlink_metadata(dir.join(file))
                        .is_ok_and(|meta| meta.is_file() && meta.len() == *bytes)
            })
            .fold((0, 0), |(parts, pages), (_, _, held)| {
                (parts + 1, pages + held)
            })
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
