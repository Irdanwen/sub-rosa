//! Whether a file parses, and where it first stops parsing (lot C1.3, the
//! veto; ADR-0125 addendum).
//!
//! A tree-sitter tree always comes back, with `ERROR` and `MISSING` nodes
//! where the grammar could not follow. The first of them, by position, is
//! what the agent is told: its line and column (both from 1, the column in
//! characters) and the lines around it.

use ast_grep_core::tree_sitter::LanguageExt as _;
use serde::Serialize;

use super::lang::Lang;

/// Lines shown on each side of the first error.
const CONTEXT_LINES: usize = 2;
/// Longest excerpt line, in characters.
const MAX_LINE_CHARS: usize = 160;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SyntaxError {
    pub line: usize,
    pub column: usize,
    /// `error` (text the grammar could not place) or `missing` (a token it
    /// expected, named in `expected`).
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// The numbered lines around the error, a caret under its column.
    pub excerpt: String,
}

/// The first syntax error of `source` in `lang`, `None` when it parses.
#[must_use]
pub fn first_error(lang: Lang, source: &str) -> Option<SyntaxError> {
    let grep = lang.support().ast_grep(source);
    let root = grep.root();
    if !root.get_inner_node().has_error() {
        return None;
    }
    let mut first: Option<(usize, bool, String)> = None;
    for node in root.dfs() {
        let missing = node.is_missing();
        if !(missing || node.is_error()) {
            continue;
        }
        let start = node.range().start;
        if first.as_ref().map_or(true, |(at, _, _)| start < *at) {
            first = Some((start, missing, node.kind().into_owned()));
        }
    }
    // `has_error` with neither kind of node below: report the root.
    let (offset, missing, kind) = first.unwrap_or((0, false, String::new()));
    let offset = offset.min(source.len());
    let (line, column) = position(source, offset);
    Some(SyntaxError {
        line,
        column,
        kind: if missing { "missing" } else { "error" },
        expected: missing.then_some(kind),
        excerpt: excerpt(source, line, column),
    })
}

/// The 1-based line and character column of a byte offset.
fn position(source: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset;
    while !source.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    (line, before[line_start..].chars().count() + 1)
}

fn excerpt(source: &str, line: usize, column: usize) -> String {
    let lines: Vec<&str> = source.split('\n').collect();
    let first = line.saturating_sub(CONTEXT_LINES).max(1);
    let last = (line + CONTEXT_LINES).min(lines.len());
    let width = last.to_string().len();
    let mut out = String::new();
    for number in first..=last {
        let text = lines
            .get(number - 1)
            .copied()
            .unwrap_or_default()
            .trim_end_matches('\r');
        let shown: String = text.chars().take(MAX_LINE_CHARS).collect();
        out.push_str(&format!("{number:>width$} | {shown}\n"));
        if number == line {
            // Tabs kept as tabs so the caret lines up in any tab width.
            let pad: String = text
                .chars()
                .take(column.saturating_sub(1).min(MAX_LINE_CHARS))
                .map(|c| if c == '\t' { '\t' } else { ' ' })
                .collect();
            out.push_str(&format!("{:>width$} | {pad}^\n", ""));
        }
    }
    out
}

/// What the veto needs to know about one edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Verdict {
    /// `None`: a language the tools do not know, which always passes.
    pub language: Option<&'static str>,
    pub parses: bool,
    /// Whether the file parsed before the edit; `None` when the file is new
    /// (no previous content) or the edit parses (it was not asked).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parsed_before: Option<bool>,
    /// The edit is refused: a known language, a result that does not parse,
    /// and a file that parsed before (or did not exist).
    pub veto: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<SyntaxError>,
}

/// The verdict on an edit of `path` that turns `before` (`None` for a new
/// file) into `after`. A file that was already broken is never refused: the
/// veto is about breaking it, not about where it stands.
#[must_use]
pub fn verdict(path: &str, before: Option<&str>, after: &str) -> Verdict {
    let Some(lang) = Lang::from_path(std::path::Path::new(path)) else {
        return Verdict {
            language: None,
            parses: true,
            parsed_before: None,
            veto: false,
            error: None,
        };
    };
    let Some(error) = first_error(lang, after) else {
        return Verdict {
            language: Some(lang.name()),
            parses: true,
            parsed_before: None,
            veto: false,
            error: None,
        };
    };
    let parsed_before = before.map(|text| first_error(lang, text).is_none());
    Verdict {
        language: Some(lang.name()),
        parses: false,
        parsed_before,
        veto: parsed_before.unwrap_or(true),
        error: Some(error),
    }
}
