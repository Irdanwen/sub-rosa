//! The repository map (lot C8.3, ADR-0144): Aider's idea
//! (`aider/repomap.py`, Apache-2.0), written again here, measured, and
//! kept out of the answers unless the measure says it helps.
//!
//! The definitions of every file come from its syntax tree
//! (`structure::symbols::definitions`); a file that names a definition of
//! another draws an edge to it, weighted as Aider weighs it (a name the
//! question mentions ×10, a long snake or camel name ×10, a private name
//! ×0.1, a name defined in more than five files ×0.1, the square root of
//! how often it is named). A PageRank personalised towards the files the
//! search found and the files the question names ranks the files; each
//! file's rank flows to the definitions its edges point at, and the best
//! definitions are written, one line each, until the budget is spent.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use super::super::structure::{lang::Lang, symbols};

/// The map's budget, in characters (about 1 000 tokens, Aider's default).
pub const BUDGET_CHARS: usize = 4_000;
const DAMPING: f64 = 0.85;
const ITERATIONS: usize = 40;

fn identifiers(text: &str) -> HashMap<&str, usize> {
    let mut out = HashMap::new();
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word.len() >= 3 && !word.starts_with(|c: char| c.is_ascii_digit()) {
            *out.entry(word).or_insert(0) += 1;
        }
    }
    out
}

fn weight_of(name: &str, mentioned: &BTreeSet<String>, definers: usize) -> f64 {
    let mut weight = 1.0;
    let snake = name.contains('_') && name.chars().any(char::is_alphabetic);
    let camel = name.chars().any(char::is_uppercase) && name.chars().any(char::is_lowercase);
    if mentioned.contains(name) {
        weight *= 10.0;
    }
    if (snake || camel) && name.len() >= 8 {
        weight *= 10.0;
    }
    if name.starts_with('_') {
        weight *= 0.1;
    }
    if definers > 5 {
        weight *= 0.1;
    }
    weight
}

/// The map of `files` (path to text) for `question`, towards `focus` (the
/// files the search found), at most `budget` characters. Empty when no
/// file has a definition.
#[must_use]
pub fn render(
    files: &BTreeMap<String, String>,
    question: &str,
    focus: &[String],
    budget: usize,
) -> String {
    // Definitions: name -> files, (file, name) -> lines.
    let mut defines: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut lines_of: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (path, text) in files {
        let Some(lang) = Lang::from_path(Path::new(path)) else {
            continue;
        };
        if matches!(lang, Lang::Json | Lang::Css | Lang::Html) {
            continue;
        }
        for symbol in symbols::definitions(lang, text) {
            if symbol.name.len() < 3 {
                continue;
            }
            defines
                .entry(symbol.name.clone())
                .or_default()
                .insert(path.clone());
            lines_of
                .entry((path.clone(), symbol.name))
                .or_default()
                .push(symbol.start_line);
        }
    }
    if defines.is_empty() {
        return String::new();
    }
    let mentioned: BTreeSet<String> = identifiers(question)
        .into_keys()
        .map(str::to_string)
        .collect();
    let nodes: Vec<&String> = files.keys().collect();
    let index: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    // Edges: referencer -> (definer, name, weight).
    let mut edges: Vec<Vec<(usize, String, f64)>> = vec![Vec::new(); nodes.len()];
    for (path, text) in files {
        let Some(&from) = index.get(path.as_str()) else {
            continue;
        };
        for (name, count) in identifiers(text) {
            let Some(definers) = defines.get(name) else {
                continue;
            };
            let weight = weight_of(name, &mentioned, definers.len()) * (count as f64).sqrt();
            for definer in definers {
                if let Some(&to) = index.get(definer.as_str()) {
                    edges[from].push((to, name.to_string(), weight));
                }
            }
        }
    }
    // Personalisation: the files found, and the files the question names.
    let mut personal = vec![0.0f64; nodes.len()];
    for (i, path) in nodes.iter().enumerate() {
        let stem = Path::new(path.as_str())
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        if focus.iter().any(|f| f == *path) || mentioned.contains(&stem) {
            personal[i] = 1.0;
        }
    }
    let total: f64 = personal.iter().sum();
    if total > 0.0 {
        personal.iter_mut().for_each(|p| *p /= total);
    } else {
        personal
            .iter_mut()
            .for_each(|p| *p = 1.0 / nodes.len() as f64);
    }
    let out_weight: Vec<f64> = edges
        .iter()
        .map(|e| e.iter().map(|(_, _, w)| w).sum())
        .collect();
    let mut rank = personal.clone();
    for _ in 0..ITERATIONS {
        let mut next: Vec<f64> = personal.iter().map(|p| (1.0 - DAMPING) * p).collect();
        let mut dangling = 0.0;
        for (from, list) in edges.iter().enumerate() {
            if out_weight[from] <= 0.0 {
                dangling += rank[from];
                continue;
            }
            for (to, _, weight) in list {
                next[*to] += DAMPING * rank[from] * weight / out_weight[from];
            }
        }
        for (i, p) in personal.iter().enumerate() {
            next[i] += DAMPING * dangling * p;
        }
        rank = next;
    }
    // Each file's rank flows to the definitions its edges point at.
    let mut ranked: HashMap<(usize, String), f64> = HashMap::new();
    for (from, list) in edges.iter().enumerate() {
        if out_weight[from] <= 0.0 {
            continue;
        }
        for (to, name, weight) in list {
            *ranked.entry((*to, name.clone())).or_insert(0.0) +=
                rank[from] * weight / out_weight[from];
        }
    }
    let mut order: Vec<((usize, String), f64)> = ranked.into_iter().collect();
    order.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    // The best definitions, grouped by file, within the budget.
    let mut chosen: BTreeMap<String, BTreeSet<(usize, String)>> = BTreeMap::new();
    let mut spent = 0;
    for ((file, name), _) in order {
        let path = nodes[file].clone();
        let Some(text) = files.get(&path) else {
            continue;
        };
        let Some(lines) = lines_of.get(&(path.clone(), name.clone())) else {
            continue;
        };
        for line in lines {
            let shown: String = text
                .lines()
                .nth(line.saturating_sub(1))
                .unwrap_or_default()
                .trim()
                .chars()
                .take(100)
                .collect();
            let cost = shown.len()
                + 12
                + if chosen.contains_key(&path) {
                    0
                } else {
                    path.len() + 2
                };
            if spent + cost > budget {
                return write(&chosen);
            }
            spent += cost;
            chosen
                .entry(path.clone())
                .or_default()
                .insert((*line, shown));
        }
    }
    write(&chosen)
}

fn write(chosen: &BTreeMap<String, BTreeSet<(usize, String)>>) -> String {
    let mut out = String::new();
    for (path, lines) in chosen {
        out.push_str(path);
        out.push_str(":\n");
        for (line, text) in lines {
            out.push_str(&format!("  {path}:{line}| {text}\n"));
        }
    }
    out
}
