//! The wiki's index (lot C8.3, ADR-0144): passages of the files and the
//! pages' sentences, ranked two ways and fused.
//!
//! - **Passages.** A file is cut in pieces of at most [`MAX_LINES`] lines,
//!   at a definition's first line or a blank line where one is near the
//!   end of a piece, so a passage is a function or a paragraph more often
//!   than half of each. A passage is the unit an answer cites.
//! - **Keywords.** BM25 over the words of each document, an identifier
//!   counted whole and by its parts (`parse_config`, `parseConfig`: `parse`
//!   and `config` too), so a question that names a function finds it and
//!   one that describes it finds its words.
//! - **Meaning.** BGE-M3 vectors (`model::Embedder`), kept quantized to one
//!   byte a component (a scale and 1 024 bytes), compared by cosine.
//! - **Fusion.** Reciprocal rank fusion of the two lists (ADR-0046's
//!   `k = 60`): a document both rank comes first, one only meaning finds
//!   still comes in. Without vectors (no key, offline, nothing embedded
//!   yet) the keyword list alone answers.

use std::collections::{BTreeMap, HashMap, HashSet};

use base64::Engine as _;

use super::store::{Passage, Wiki};

/// Most lines of a passage.
pub const MAX_LINES: usize = 48;
/// Fewest lines before a passage may end early at a good place.
const MIN_LINES: usize = 16;
/// Reciprocal rank fusion's constant (ADR-0046).
pub const RRF_K: f64 = 60.0;
const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;

const STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "is", "are", "be", "it", "its",
    "this", "that", "with", "as", "by", "at", "from", "how", "what", "where", "which", "who",
    "why", "when", "does", "do", "can", "i", "we", "you", "if", "not", "no", "into", "there",
    "their", "they", "them", "these", "those", "has", "have", "was", "were", "will", "would",
    "should", "could", "than", "then", "so", "such", "via", "use", "used", "using",
];

/// A file cut in passages: `(start, end)` 1-based, inclusive. `starts` are
/// lines where a definition begins (1-based), good places to cut before.
#[must_use]
pub fn cut(text: &str, starts: &[usize]) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let count = lines.len();
    let starts: HashSet<usize> = starts.iter().copied().collect();
    let mut out = Vec::new();
    let mut start = 1;
    while start <= count {
        let mut end = (start + MAX_LINES - 1).min(count);
        if end < count {
            // The last good place in the window: before a definition, else
            // after a blank line.
            let low = start + MIN_LINES - 1;
            if let Some(at) = (low..end).rev().find(|line| starts.contains(&(line + 1))) {
                end = at;
            } else if let Some(at) = (low..end).rev().find(|line| {
                lines
                    .get(*line - 1)
                    .is_some_and(|text| text.trim().is_empty())
            }) {
                end = at;
            }
        }
        if lines[start - 1..end]
            .iter()
            .any(|line| !line.trim().is_empty())
        {
            out.push((start, end));
        }
        start = end + 1;
    }
    out
}

/// The words of a text as the keyword ranking counts them.
#[must_use]
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if raw.is_empty() {
            continue;
        }
        let whole = raw.to_lowercase();
        let mut parts = Vec::new();
        for piece in raw.split('_').filter(|piece| !piece.is_empty()) {
            // camelCase and PascalCase: a capital after a small letter.
            let mut current = String::new();
            let mut previous_lower = false;
            for c in piece.chars() {
                if c.is_uppercase() && previous_lower && !current.is_empty() {
                    parts.push(current.to_lowercase());
                    current.clear();
                }
                previous_lower = c.is_lowercase() || c.is_ascii_digit();
                current.push(c);
            }
            if !current.is_empty() {
                parts.push(current.to_lowercase());
            }
        }
        let keep = |word: &str| word.chars().count() >= 2 && !STOPWORDS.contains(&word);
        if keep(&whole) {
            out.push(whole.clone());
        }
        if parts.len() > 1 {
            out.extend(
                parts
                    .into_iter()
                    .filter(|part| keep(part) && *part != whole),
            );
        }
    }
    out
}

/// What the index ranks: a passage, or a sentence of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Doc {
    Passage(usize),
    Claim(usize, usize),
}

/// The text of a document as both rankings read it.
#[must_use]
pub fn text_of(wiki: &Wiki, doc: Doc) -> String {
    match doc {
        Doc::Passage(index) => wiki
            .passages
            .get(index)
            .map(|passage| format!("{}\n{}", passage.path, passage.text))
            .unwrap_or_default(),
        Doc::Claim(page, claim) => wiki
            .pages
            .get(page)
            .and_then(|page| {
                page.claims
                    .get(claim)
                    .map(|c| format!("{}: {} ({})", page.title, c.text, c.cite.path))
            })
            .unwrap_or_default(),
    }
}

/// Every document of the wiki.
#[must_use]
pub fn docs(wiki: &Wiki) -> Vec<Doc> {
    let mut out: Vec<Doc> = (0..wiki.passages.len()).map(Doc::Passage).collect();
    for (page, entry) in wiki.pages.iter().enumerate() {
        out.extend((0..entry.claims.len()).map(|claim| Doc::Claim(page, claim)));
    }
    out
}

/// The documents ranked by BM25 for `query`, best first, the ones that
/// share no word left out.
#[must_use]
pub fn keyword_ranking(wiki: &Wiki, query: &str) -> Vec<Doc> {
    let query: HashSet<String> = words(query).into_iter().collect();
    if query.is_empty() {
        return Vec::new();
    }
    let all = docs(wiki);
    let bags: Vec<HashMap<String, usize>> = all
        .iter()
        .map(|doc| {
            let mut bag = HashMap::new();
            for word in words(&text_of(wiki, *doc)) {
                *bag.entry(word).or_insert(0) += 1;
            }
            bag
        })
        .collect();
    let count = bags.len().max(1) as f64;
    let lengths: Vec<f64> = bags
        .iter()
        .map(|bag| bag.values().sum::<usize>() as f64)
        .collect();
    let average = (lengths.iter().sum::<f64>() / count).max(1.0);
    let mut frequency: HashMap<&str, usize> = HashMap::new();
    for bag in &bags {
        for word in query.iter().filter(|word| bag.contains_key(*word)) {
            *frequency.entry(word.as_str()).or_insert(0) += 1;
        }
    }
    let mut scored: Vec<(f64, Doc)> = all
        .iter()
        .zip(bags.iter().zip(lengths.iter()))
        .filter_map(|(doc, (bag, length))| {
            let mut score = 0.0;
            for word in &query {
                let Some(&tf) = bag.get(word) else { continue };
                let n = *frequency.get(word.as_str()).unwrap_or(&0) as f64;
                let idf = ((count - n + 0.5) / (n + 0.5) + 1.0).ln();
                let tf = tf as f64;
                score += idf * tf * (BM25_K1 + 1.0)
                    / (tf + BM25_K1 * (1.0 - BM25_B + BM25_B * length / average));
            }
            (score > 0.0).then_some((score, *doc))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    scored.into_iter().map(|(_, doc)| doc).collect()
}

/// A vector kept in one byte a component: `[scale f32 LE][i8 ...]`, base64.
#[must_use]
pub fn quantize(vector: &[f32]) -> String {
    let max = vector.iter().fold(0.0f32, |max, v| max.max(v.abs()));
    let scale = if max > 0.0 { max / 127.0 } else { 1.0 };
    let mut bytes = scale.to_le_bytes().to_vec();
    bytes.extend(
        vector
            .iter()
            .map(|v| (v / scale).round().clamp(-127.0, 127.0) as i8 as u8),
    );
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The vector [`quantize`] kept.
#[must_use]
pub fn dequantize(text: &str) -> Option<Vec<f32>> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    let scale = f32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
    Some(
        bytes[4..]
            .iter()
            .map(|b| f32::from(*b as i8) * scale)
            .collect(),
    )
}

fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    (na > 0.0 && nb > 0.0).then(|| dot / (na.sqrt() * nb.sqrt()))
}

fn vector_of(wiki: &Wiki, doc: Doc) -> Option<&str> {
    match doc {
        Doc::Passage(index) => wiki.passages.get(index)?.vector.as_deref(),
        Doc::Claim(page, claim) => wiki.pages.get(page)?.claims.get(claim)?.vector.as_deref(),
    }
}

/// The documents with a vector, ranked by cosine to `query`, best first.
#[must_use]
pub fn vector_ranking(wiki: &Wiki, query: &[f32], limit: usize) -> Vec<Doc> {
    let mut scored: Vec<(f32, Doc)> = docs(wiki)
        .into_iter()
        .filter_map(|doc| {
            let vector = dequantize(vector_of(wiki, doc)?)?;
            Some((cosine(query, &vector)?, doc))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    scored.into_iter().take(limit).map(|(_, doc)| doc).collect()
}

/// Reciprocal rank fusion of rankings (best first): each list adds
/// `1 / (k + rank + 1)` to a document, highest total first.
#[must_use]
pub fn fuse(rankings: &[Vec<Doc>]) -> Vec<Doc> {
    let mut scores: BTreeMap<Doc, f64> = BTreeMap::new();
    for ranking in rankings {
        for (rank, doc) in ranking.iter().enumerate() {
            *scores.entry(*doc).or_insert(0.0) += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
    }
    let mut fused: Vec<(f64, Doc)> = scores
        .into_iter()
        .map(|(doc, score)| (score, doc))
        .collect();
    fused.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    fused.into_iter().map(|(_, doc)| doc).collect()
}

/// The documents for `query`: keywords and meaning fused, or keywords
/// alone when there is no query vector.
#[must_use]
pub fn rank(wiki: &Wiki, query: &str, query_vector: Option<&[f32]>) -> Vec<Doc> {
    let keywords = keyword_ranking(wiki, query);
    match query_vector {
        Some(vector) => fuse(&[keywords, vector_ranking(wiki, vector, 200)]),
        None => keywords,
    }
}

/// The passages of `path` cut from `text` (`starts`: definitions' lines).
#[must_use]
pub fn passages_of(path: &str, text: &str, starts: &[usize]) -> Vec<Passage> {
    let lines: Vec<&str> = text.lines().collect();
    cut(text, starts)
        .into_iter()
        .map(|(start, end)| Passage {
            path: path.to_string(),
            start,
            end,
            text: lines[start - 1..end].join("\n"),
            vector: None,
        })
        .collect()
}
