//! Reading a repository into its wiki (lot C8.3, ADR-0144): the map-reduce
//! of the long-form summary (ADR-0027), over files instead of turns.
//!
//! - **Map**: one call per file (a long file in parts that end on a
//!   passage's end), its lines numbered; the page is a summary and facts,
//!   each fact with the number of the line that shows it. A number outside
//!   what the call was shown drops the fact: the app owns the line.
//! - **Reduce**: a folder's page from its files' pages, and the
//!   architecture page ("how to do X" included) from the folders' pages;
//!   a fact is kept only with a source copied from what the call was given.
//! - **Fingerprints**: a file is read again only when its hash changed
//!   since its page was written; a folder's page only when one of its
//!   files' pages changed; the architecture only when a folder's did. A
//!   file gone takes its page and passages with it.
//! - **Rows first**: the wiki is saved every few files, so a reading
//!   stopped halfway resumes where it was, buying nothing twice. A save
//!   that fails stops the reading there: nothing more is bought that could
//!   not be kept (fifth pass, B18).
//! - **Sources** (fifth pass, M7): every page keeps the files it was
//!   written from, with their fingerprints, and is worth no more than its
//!   worst one ([`standing`]): a source changed puts it to review, a source
//!   gone from the snapshot (removed, marked, of several names, unreadable)
//!   withholds it from everyone until it is written again.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use super::cite::{self, Written};
use super::index;
use super::model::{Embedder, Reader};
use super::prompts;
use super::source;
use super::store::{Cite, Claim, Page, PageKind, Wiki};
use crate::code::structure::{lang::Lang, symbols};
use crate::domain::types::AppError;

/// Largest part of a file one map call reads, in characters.
pub(super) const PART_CHARS: usize = 16_000;
/// Fewest non-blank lines a file needs to get a page of its own.
const MIN_LINES_FOR_PAGE: usize = 3;
/// Most tokens a reading's call may write: the TEE models reason before
/// they write, and on a file of a few hundred lines the reasoning alone can
/// take 1 500 tokens (measured on 2026-11-27: at 2 000 the reply was cut,
/// at 6 000 it ended by itself at 1 318). A reply is billed by what it
/// writes, not by this bound.
pub const MAX_TOKENS: u32 = 6_000;
/// Map calls in flight at once.
const CONCURRENCY: usize = 6;
/// Pages written between two saves.
const SAVE_EVERY: usize = 8;
/// Most characters a reduce call is given.
const REDUCE_CHARS: usize = 48_000;
/// Texts embedded per call, and most passages embedded per refresh.
const EMBED_BATCH: usize = 64;
pub const MAX_EMBEDDED_PER_READ: usize = 6_000;
/// Most texts embedded before one answer: about 30 s and a few cents at
/// most; the rest of a large folder is embedded by the next questions.
pub const MAX_EMBEDDED_PER_ASK: usize = 1_024;

/// The text of every file the wiki takes, by path.
pub type Snapshot = BTreeMap<String, String>;

/// The lines where definitions begin in `text` (good places to cut).
#[must_use]
pub fn definition_starts(path: &str, text: &str) -> Vec<usize> {
    let Some(lang) = Lang::from_path(Path::new(path)) else {
        return Vec::new();
    };
    if matches!(lang, Lang::Json | Lang::Css | Lang::Html) {
        return Vec::new();
    }
    symbols::definitions(lang, text)
        .into_iter()
        .map(|symbol| symbol.start_line)
        .collect()
}

/// What changed in the folder since the wiki last indexed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Files whose passages were cut again (new or changed).
    pub cut: Vec<String>,
    /// Files gone since.
    pub removed: Vec<String>,
}

/// Brings the wiki's file states and passages to `snapshot`: a file whose
/// hash did not change is left as it is.
pub fn update_index(wiki: &mut Wiki, snapshot: &Snapshot) -> Changes {
    let mut changes = Changes::default();
    let gone: Vec<String> = wiki
        .files
        .keys()
        .filter(|path| !snapshot.contains_key(*path))
        .cloned()
        .collect();
    for path in &gone {
        wiki.files.remove(path);
        wiki.passages.retain(|passage| &passage.path != path);
        let id = format!("file:{path}");
        wiki.pages.retain(|page| page.id != id);
        changes.removed.push(path.clone());
    }
    for (path, text) in snapshot {
        let hash = source::hash(text.as_bytes());
        let state = wiki.files.entry(path.clone()).or_default();
        state.hash.clone_from(&hash);
        state.lines = text.lines().count();
        if state.indexed.as_deref() == Some(hash.as_str()) {
            continue;
        }
        state.indexed = Some(hash);
        wiki.passages.retain(|passage| &passage.path != path);
        wiki.passages.extend(index::passages_of(
            path,
            text,
            &definition_starts(path, text),
        ));
        changes.cut.push(path.clone());
    }
    changes
}

/// The files whose page is older than the file (or missing while the wiki
/// was read), as of `snapshot`: what a stale wiki says.
#[must_use]
pub fn stale(wiki: &Wiki, snapshot: &Snapshot) -> Vec<String> {
    if !wiki.pages.iter().any(|page| page.kind == PageKind::File) {
        return Vec::new();
    }
    let mut out: Vec<String> = snapshot
        .iter()
        .filter(|(path, text)| {
            needs_page(text)
                && wiki
                    .files
                    .get(*path)
                    .and_then(|state| state.read.as_deref())
                    != Some(source::hash(text.as_bytes()).as_str())
        })
        .map(|(path, _)| path.clone())
        .collect();
    for path in wiki
        .files
        .keys()
        .filter(|path| !snapshot.contains_key(*path))
    {
        out.push(path.clone());
    }
    out.sort();
    out.dedup();
    out
}

/// The fingerprint of every file of `snapshot`, by path.
#[must_use]
pub fn fingerprints(snapshot: &Snapshot) -> BTreeMap<String, String> {
    snapshot
        .iter()
        .map(|(path, text)| (path.clone(), source::hash(text.as_bytes())))
        .collect()
}

/// What a page is worth against the files as they are now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Every source is as the page was written from.
    Current,
    /// Every source is there, one changed since: to review.
    Review,
    /// A source is not in the snapshot any more (or the page names none):
    /// never given, to the person or to a model, until written again.
    Withheld,
}

/// The page's [`Standing`] against `now` ([`fingerprints`]).
#[must_use]
pub fn standing(page: &Page, now: &BTreeMap<String, String>) -> Standing {
    if page.sources.is_empty() {
        return Standing::Withheld;
    }
    let mut changed = false;
    for (path, fingerprint) in &page.sources {
        match now.get(path) {
            None => return Standing::Withheld,
            Some(current) if current != fingerprint => changed = true,
            Some(_) => {}
        }
    }
    if changed {
        Standing::Review
    } else {
        Standing::Current
    }
}

pub(super) fn needs_page(text: &str) -> bool {
    text.lines().filter(|line| !line.trim().is_empty()).count() >= MIN_LINES_FOR_PAGE
}

/// What a text sent to a model or an embedder may carry: masked by the
/// one masker of the code mode, Auto's judge's (`code::auto::mask`, lot
/// C8.1: key shapes, private key blocks, `AKIA…`, passwords by where they
/// stand, words of high entropy), line for line, so the numbers stay true.
#[must_use]
pub fn outgoing(text: &str) -> String {
    crate::code::auto::mask::mask_lines(text)
}

/// What embedding `text` is estimated to cost: a token per 3.5
/// characters, at the embedding price doubled (as `model` estimates it).
#[must_use]
pub fn embedding_estimate(text: &str) -> f64 {
    (text.len() as f64 / 3.5 + 8.0) * 0.0825 * 2.0 / 1_000_000.0
}

/// What [`embed_missing`] would send, in order: the documents without a
/// vector, at most `limit`, within `max_usd`, each with its outgoing text.
/// Nothing is paid to know it, so the store's room is asked of it before
/// anything is (sixth pass, B23).
#[must_use]
pub fn embedding_plan(
    wiki: &Wiki,
    snapshot: &Snapshot,
    limit: usize,
    max_usd: Option<f64>,
) -> Vec<(index::Doc, String)> {
    let now = fingerprints(snapshot);
    let mut order: Vec<(usize, index::Doc)> = Vec::new();
    let mut seen_in_file: HashMap<&str, usize> = HashMap::new();
    for doc in index::docs(wiki) {
        match doc {
            index::Doc::Passage(i) => {
                let passage = &wiki.passages[i];
                let current = wiki.files.get(&passage.path).map(|state| &state.hash);
                if now
                    .get(&passage.path)
                    .is_none_or(|now| Some(now) != current)
                {
                    continue;
                }
                let rank = seen_in_file.entry(passage.path.as_str()).or_insert(0);
                *rank += 1;
                if passage.vector.is_none() {
                    order.push((*rank, doc));
                }
            }
            index::Doc::Claim(p, c) => {
                if standing(&wiki.pages[p], &now) == Standing::Withheld {
                    continue;
                }
                if wiki.pages[p].claims[c].vector.is_none() {
                    order.push((0, doc));
                }
            }
        }
    }
    order.sort();
    let mut estimate = 0.0;
    order
        .into_iter()
        .take(limit)
        .map(|(_, doc)| (doc, outgoing(&index::text_of(wiki, doc))))
        .take_while(|(_, text)| {
            estimate += embedding_estimate(text);
            max_usd.is_none_or(|max| estimate <= max)
        })
        .collect()
}

/// Embeds what has no vector yet, at most `limit` texts, the pages'
/// sentences first, then the passages spread over the files (every file's
/// first passage before any file's second), so a bounded pass covers the
/// whole folder thinly rather than its first folders fully; returns what
/// it cost. Stops at the first failure: what is not embedded is still
/// found by its words. Nothing of a file out of `snapshot`, nor of a page
/// withheld ([`standing`]), is ever sent.
pub async fn embed_missing(
    wiki: &mut Wiki,
    snapshot: &Snapshot,
    embedder: &dyn Embedder,
    limit: usize,
    max_usd: Option<f64>,
) -> (usize, f64) {
    let wanted = embedding_plan(wiki, snapshot, limit, max_usd);
    let mut done = 0;
    let mut cost = 0.0;
    for batch in wanted.chunks(EMBED_BATCH) {
        let texts: Vec<String> = batch.iter().map(|(_, text)| text.clone()).collect();
        let Ok((vectors, spent)) = embedder.embed(&texts).await else {
            break;
        };
        cost += spent;
        for ((doc, _), vector) in batch.iter().zip(vectors.iter()) {
            let kept = Some(vector.clone());
            match *doc {
                index::Doc::Passage(i) => wiki.passages[i].vector = kept,
                index::Doc::Claim(p, c) => wiki.pages[p].claims[c].vector = kept,
            }
            done += 1;
        }
    }
    wiki.spent_usd += cost;
    (done, cost)
}

/// A page's text as a model wrote it: its summary and its facts, each
/// fact kept only when `resolve` turns one of its citations into a line
/// the model was shown.
#[must_use]
pub fn parse_page(
    content: &str,
    resolve: &dyn Fn(&Written) -> Option<Cite>,
) -> (String, Vec<Claim>) {
    let mut summary = String::new();
    let mut claims = Vec::new();
    let mut in_summary = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("SUMMARY:") {
            summary = rest.trim().to_string();
            in_summary = true;
            continue;
        }
        if trimmed.starts_with('-') || trimmed.starts_with('*') || trimmed.starts_with('•') {
            in_summary = false;
            let Some(cite) = cite::written(trimmed).iter().find_map(resolve) else {
                continue;
            };
            let text = cite::sentence(trimmed);
            if !text.is_empty() && claims.len() < super::store::MAX_CLAIMS_PER_PAGE {
                claims.push(Claim {
                    text,
                    cite,
                    vector: None,
                });
            }
        } else if in_summary && !trimmed.is_empty() {
            summary.push(' ');
            summary.push_str(trimmed);
        }
    }
    (summary, claims)
}

/// The parts of a file a map pass reads: `(first line, text)`, each
/// ending where a passage ends.
#[must_use]
pub fn parts_of(path: &str, text: &str) -> Vec<(usize, usize, String)> {
    if text.len() <= PART_CHARS {
        return vec![(1, text.lines().count().max(1), text.to_string())];
    }
    let mut parts = Vec::new();
    let mut current: Option<(usize, usize, String)> = None;
    for passage in index::passages_of(path, text, &definition_starts(path, text)) {
        match current.as_mut() {
            Some((_, end, body)) if body.len() + passage.text.len() < PART_CHARS => {
                body.push('\n');
                body.push_str(&passage.text);
                *end = passage.end;
            }
            _ => {
                if let Some(done) = current.take() {
                    parts.push(done);
                }
                current = Some((passage.start, passage.end, passage.text.clone()));
            }
        }
    }
    parts.extend(current);
    parts
}

/// One map pass: the page of `path`, or why not.
async fn map_file(
    reader: Arc<dyn Reader>,
    path: String,
    text: String,
) -> Result<(Page, f64), (String, f64)> {
    let file = cite::Shown::new(&path, &text);
    let parts = parts_of(&path, &text);
    let count = parts.len();
    let mut summaries = Vec::new();
    let mut claims = Vec::new();
    let mut cost = 0.0;
    for (index, (start, end, body)) in parts.iter().enumerate() {
        let part = (count > 1).then_some((index + 1, count));
        let user = prompts::map_user(&path, &outgoing(body), *start, part);
        let reply = reader
            .complete(prompts::MAP_SYSTEM, &user, MAX_TOKENS)
            .await
            .map_err(|error| (error, cost))?;
        cost += reply.cost_usd;
        let resolve = |written: &Written| {
            if written.path.as_deref().is_some_and(|given| given != path) {
                return None;
            }
            (written.line >= *start && written.line <= *end)
                .then(|| file.cite(written.line))
                .flatten()
        };
        let (summary, found) = parse_page(&reply.content, &resolve);
        if !summary.is_empty() {
            summaries.push(summary);
        }
        claims.extend(found);
    }
    // A page keeps at most its bound of sentences, so its part's size is
    // known before anything is paid (sixth pass, M9).
    claims.truncate(super::store::MAX_CLAIMS_PER_PAGE);
    if summaries.is_empty() && claims.is_empty() {
        return Err(("the reply held no page".to_string(), cost));
    }
    Ok((
        Page {
            id: format!("file:{path}"),
            kind: PageKind::File,
            title: path.clone(),
            summary: summaries.join(" "),
            claims,
            from: source::hash(text.as_bytes()),
            sources: BTreeMap::from([(path.clone(), source::hash(text.as_bytes()))]),
        },
        cost,
    ))
}

/// The folder a file's page is gathered under: its first two folders
/// (`src/flask`), `.` at the top.
#[must_use]
pub fn module_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() <= 1 {
        return ".".to_string();
    }
    parts[..(parts.len() - 1).min(2)].join("/")
}

fn page_text(page: &Page, budget: &mut usize, facts: bool) -> String {
    let mut out = format!("## {}\n{}\n", page.title, page.summary);
    if facts {
        for claim in &page.claims {
            out.push_str(&format!(
                "- {} [{}:{}]\n",
                claim.text, claim.cite.path, claim.cite.line
            ));
        }
    }
    *budget = budget.saturating_sub(out.len());
    out
}

/// The user text of a reduce over `pages`, and the sources it may cite.
fn reduce_input(title: &str, pages: &[&Page]) -> (String, HashMap<(String, usize), Cite>) {
    let mut allowed = HashMap::new();
    let mut budget = REDUCE_CHARS;
    let mut out = format!("{title}\n\n");
    for page in pages {
        let facts = budget > 4_000;
        out.push_str(&page_text(page, &mut budget, facts));
        if facts {
            for claim in &page.claims {
                allowed.insert(
                    (claim.cite.path.clone(), claim.cite.line),
                    claim.cite.clone(),
                );
            }
        }
        out.push('\n');
    }
    (out, allowed)
}

fn digest_of(pages: &[&Page]) -> String {
    let mut text = String::new();
    for page in pages {
        text.push_str(&page.id);
        text.push_str(&page.from);
        text.push_str(&page.summary);
        for claim in &page.claims {
            text.push_str(&claim.text);
            text.push_str(&claim.cite.line_hash);
        }
    }
    source::hash(text.as_bytes())
}

async fn reduce(
    reader: &dyn Reader,
    system: &str,
    id: String,
    kind: PageKind,
    title: String,
    pages: &[&Page],
    from: String,
) -> Result<(Page, f64), (String, f64)> {
    let (user, allowed) = reduce_input(&title, pages);
    let reply = reader
        .complete(system, &outgoing(&user), MAX_TOKENS)
        .await
        .map_err(|error| (error, 0.0))?;
    let resolve = |written: &Written| {
        let path = written.path.as_ref()?;
        allowed.get(&(path.clone(), written.line)).cloned()
    };
    let (summary, claims) = parse_page(&reply.content, &resolve);
    if summary.is_empty() && claims.is_empty() {
        // Billed all the same: counted (second pass, B1).
        return Err(("the reply held no page".to_string(), reply.cost_usd));
    }
    // Every file the pages it was given were written from.
    let sources = pages
        .iter()
        .flat_map(|page| page.sources.iter())
        .map(|(path, fingerprint)| (path.clone(), fingerprint.clone()))
        .collect();
    Ok((
        Page {
            id,
            kind,
            title,
            summary,
            claims,
            from,
            sources,
        },
        reply.cost_usd,
    ))
}

/// What a reading did.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Reading {
    /// Files read (a map pass each).
    pub mapped: Vec<String>,
    /// Folders and the architecture written again.
    pub reduced: Vec<String>,
    /// Files whose map pass failed: read at the next reading.
    pub failed: Vec<String>,
    pub cost_usd: f64,
    /// Files left out unread because they have more than one name (at most
    /// 20 named; fifth pass, B21).
    pub several_names: Vec<String>,
    pub several_names_count: usize,
    /// The project's rules fell since the person trusted it (fifth pass,
    /// B19).
    pub project_rules_lapsed: bool,
    /// Files left out for their bytes (at most 20 named; sixth pass, B25).
    pub not_text: Vec<String>,
    pub not_text_count: usize,
}

/// A reading stopped because what it read could not be kept: what it did
/// until then (paid, and counted), and why.
#[derive(Debug)]
pub struct Stopped {
    pub reading: Reading,
    pub error: AppError,
}

/// What a reading over `snapshot` would read: the files whose page is
/// older than them, and their characters.
#[must_use]
pub fn to_read(wiki: &Wiki, snapshot: &Snapshot) -> Vec<(String, usize)> {
    snapshot
        .iter()
        .filter(|(path, text)| {
            needs_page(text)
                && wiki
                    .files
                    .get(*path)
                    .and_then(|state| state.read.as_deref())
                    != Some(source::hash(text.as_bytes()).as_str())
        })
        .map(|(path, text)| (path.clone(), text.len()))
        .collect()
}

/// Reads into the wiki what changed in `snapshot` (the index must be up
/// to date: [`update_index`]); `save` is called every few pages. The first
/// save that fails stops the reading: no call is made after it, those
/// under way are dropped, and the failure is returned with what was done.
pub async fn read(
    wiki: &mut Wiki,
    snapshot: &Snapshot,
    reader: Arc<dyn Reader>,
    save: &mut (dyn FnMut(&Wiki) -> Result<(), AppError> + Send),
) -> Result<Reading, Stopped> {
    let mut reading = Reading::default();
    if wiki.prompt_version != prompts::CODE_WIKI_PROMPT_VERSION {
        // Pages of other prompts: all of them read again.
        wiki.pages.clear();
        for state in wiki.files.values_mut() {
            state.read = None;
        }
        wiki.prompt_version = prompts::CODE_WIKI_PROMPT_VERSION.to_string();
    }
    let wanted = to_read(wiki, snapshot);
    // A map pass that fails is tried once more, at the end of the queue.
    let mut queue: std::collections::VecDeque<(String, u8)> =
        wanted.into_iter().map(|(path, _)| (path, 0)).collect();
    let mut running = tokio::task::JoinSet::new();
    let mut since_save = 0;
    loop {
        while running.len() < CONCURRENCY {
            let Some((path, tries)) = queue.pop_front() else {
                break;
            };
            let text = snapshot.get(&path).cloned().unwrap_or_default();
            let reader = reader.clone();
            running.spawn(async move { (path.clone(), tries, map_file(reader, path, text).await) });
        }
        let Some(done) = running.join_next().await else {
            break;
        };
        let Ok((path, tries, outcome)) = done else {
            continue;
        };
        match outcome {
            Ok((page, cost)) => {
                reading.cost_usd += cost;
                wiki.spent_usd += cost;
                let hash = page.from.clone();
                wiki.pages.retain(|kept| kept.id != page.id);
                wiki.pages.push(page);
                if let Some(state) = wiki.files.get_mut(&path) {
                    state.read = Some(hash);
                }
                reading.mapped.push(path);
                since_save += 1;
                if since_save >= SAVE_EVERY {
                    if let Err(error) = save(wiki) {
                        running.abort_all();
                        return Err(Stopped { reading, error });
                    }
                    since_save = 0;
                }
            }
            Err((error, cost)) => {
                reading.cost_usd += cost;
                wiki.spent_usd += cost;
                // The kind of failure, never the file's name or its text.
                eprintln!("code wiki: a map pass failed ({error})");
                if tries == 0 {
                    queue.push_back((path, 1));
                } else {
                    reading.failed.push(path);
                }
            }
        }
    }
    // Pages of files that no longer need one (emptied, gone).
    wiki.pages.retain(|page| {
        page.kind != PageKind::File
            || page
                .id
                .strip_prefix("file:")
                .and_then(|path| snapshot.get(path))
                .is_some_and(|text| needs_page(text))
    });
    // What was read so far is kept before any page is written from it.
    if let Err(error) = save(wiki) {
        return Err(Stopped { reading, error });
    }
    // Folders.
    let mut modules: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, page) in wiki.pages.iter().enumerate() {
        if page.kind == PageKind::File {
            modules.entry(module_of(&page.title)).or_default().push(i);
        }
    }
    let mut module_pages = Vec::new();
    let mut kept_modules = BTreeSet::new();
    for (module, members) in &modules {
        if members.len() < 2 {
            continue;
        }
        let pages: Vec<&Page> = members.iter().map(|i| &wiki.pages[*i]).collect();
        let from = digest_of(&pages);
        let id = format!("module:{module}");
        kept_modules.insert(id.clone());
        if wiki
            .pages
            .iter()
            .any(|page| page.id == id && page.from == from)
        {
            continue;
        }
        match reduce(
            reader.as_ref(),
            prompts::REDUCE_SYSTEM,
            id.clone(),
            PageKind::Module,
            format!("Folder {module}"),
            &pages,
            from,
        )
        .await
        {
            Ok((page, cost)) => {
                reading.cost_usd += cost;
                wiki.spent_usd += cost;
                reading.reduced.push(id);
                module_pages.push(page);
            }
            Err((error, cost)) => {
                reading.cost_usd += cost;
                wiki.spent_usd += cost;
                eprintln!("code wiki: a folder's page failed ({error})");
                reading.failed.push(id);
            }
        }
    }
    for page in module_pages {
        wiki.pages.retain(|kept| kept.id != page.id);
        wiki.pages.push(page);
    }
    wiki.pages
        .retain(|page| page.kind != PageKind::Module || kept_modules.contains(&page.id));
    // The architecture, from the folders (and the files at the top): never
    // from a page withheld (one whose rewriting failed keeps its old text).
    let now = fingerprints(snapshot);
    let tops: Vec<&Page> = wiki
        .pages
        .iter()
        .filter(|page| {
            (page.kind == PageKind::Module
                || (page.kind == PageKind::File
                    && modules
                        .get(&module_of(&page.title))
                        .is_some_and(|m| m.len() < 2)))
                && standing(page, &now) != Standing::Withheld
        })
        .collect();
    if !tops.is_empty() {
        let from = digest_of(&tops);
        let current = wiki
            .pages
            .iter()
            .any(|page| page.kind == PageKind::Architecture && page.from == from);
        if !current {
            match reduce(
                reader.as_ref(),
                prompts::ARCHITECTURE_SYSTEM,
                "architecture".to_string(),
                PageKind::Architecture,
                "Architecture and how to".to_string(),
                &tops,
                from,
            )
            .await
            {
                Ok((page, cost)) => {
                    reading.cost_usd += cost;
                    wiki.spent_usd += cost;
                    reading.reduced.push("architecture".to_string());
                    wiki.pages
                        .retain(|kept| kept.kind != PageKind::Architecture);
                    wiki.pages.push(page);
                }
                Err((error, cost)) => {
                    reading.cost_usd += cost;
                    wiki.spent_usd += cost;
                    eprintln!("code wiki: the architecture page failed ({error})");
                    reading.failed.push("architecture".to_string());
                }
            }
        }
    }
    if let Err(error) = save(wiki) {
        return Err(Stopped { reading, error });
    }
    Ok(reading)
}
