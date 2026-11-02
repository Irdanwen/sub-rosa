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

/// The type of a dynamic import, `typeof import("./x")`, which the pinned
/// TypeScript grammar does not parse inside type arguments
/// (`original<typeof import("./x")>()`, the shape of every `vi.mock` that
/// keeps the real module): the `import(...)` is read as an identifier of the
/// same length, so positions do not move. Found by replaying this
/// repository's commits (ADR-0125 addendum): it was the cause of every
/// false refusal there.
fn masked_type_imports(source: &str) -> Option<(String, Vec<(usize, usize)>)> {
    let bytes = source.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(found) = source[from..].find("typeof") {
        let start = from + found;
        from = start + "typeof".len();
        if let Some((import, end)) = type_import_at(bytes, from) {
            let masked = out.get_or_insert_with(|| bytes.to_vec());
            for byte in &mut masked[import..=end] {
                *byte = b'_';
            }
            // From the `typeof` to the token right after the `)`, where the
            // grammar stops when it cannot read the type.
            spans.push((start, end + 1));
            from = end + 1;
        }
    }
    out.map(|bytes| (String::from_utf8_lossy(&bytes).into_owned(), spans))
}

/// After a `typeof` ending at `at`: the span of `import("...")` when it is
/// exactly that, on one line, its one argument a whole string literal (no
/// other token, no template placeholder). Anything else is left to the
/// grammar, so an error inside it is never hidden.
fn type_import_at(bytes: &[u8], mut at: usize) -> Option<(usize, usize)> {
    let blank = |byte: &u8| *byte == b' ' || *byte == b'\t';
    if !bytes.get(at).is_some_and(blank) {
        return None;
    }
    while bytes.get(at).is_some_and(blank) {
        at += 1;
    }
    if !bytes[at..].starts_with(b"import") {
        return None;
    }
    let import = at;
    at += "import".len();
    while bytes.get(at).is_some_and(blank) {
        at += 1;
    }
    if bytes.get(at) != Some(&b'(') {
        return None;
    }
    at += 1;
    while bytes.get(at).is_some_and(blank) {
        at += 1;
    }
    let quote = *bytes.get(at).filter(|b| matches!(b, b'"' | b'\'' | b'`'))?;
    at += 1;
    loop {
        match *bytes.get(at)? {
            b'\n' | b'\r' => return None,
            b'\\' => at += 2,
            b'$' if quote == b'`' && bytes.get(at + 1) == Some(&b'{') => return None,
            byte if byte == quote => break,
            _ => at += 1,
        }
    }
    at += 1;
    while bytes.get(at).is_some_and(blank) {
        at += 1;
    }
    (bytes.get(at) == Some(&b')')).then_some((import, at))
}

/// Nodes whose content is text, not code: a `typeof import(...)` there is
/// no type query.
const TEXT_KINDS: &[&str] = &[
    "string",
    "string_fragment",
    "template_string",
    "comment",
    "regex",
    "jsx_text",
    "html_character_reference",
];

/// Whether the masking of `spans` stands for an error first found at
/// `first_error`: it falls in a masked type query (from its `typeof` to
/// the token after its `)`) whose `typeof` is code, not text.
fn masks(spans: &[(usize, usize)], first_error: usize, in_text: impl Fn(usize) -> bool) -> bool {
    spans
        .iter()
        .any(|&(start, end)| (start..=end).contains(&first_error) && !in_text(start))
}

/// The first syntax error of `source` in `lang`, `None` when it parses.
#[must_use]
pub fn first_error(lang: Lang, source: &str) -> Option<SyntaxError> {
    let raw = first_error_at(lang, source)?;
    if matches!(lang, Lang::TypeScript | Lang::Tsx) {
        if let Some((masked, spans)) = masked_type_imports(source) {
            // The masking stands only for the grammar's gap: the first error
            // must be at a masked type query that is code (not text inside a
            // string or a comment); any other error is the file's own.
            let grep = lang.support().ast_grep(source);
            let in_text = |offset: usize| {
                // The innermost node of text or of code around `offset`:
                // a template's `${...}` is code again.
                let mut inner = None;
                for node in grep.root().dfs() {
                    let range = node.range();
                    if range.start <= offset && offset < range.end {
                        let kind = node.kind();
                        if TEXT_KINDS.contains(&kind.as_ref()) {
                            inner = Some(true);
                        } else if kind == "template_substitution" {
                            inner = Some(false);
                        }
                    }
                }
                inner.unwrap_or(false)
            };
            let at_gap = masks(&spans, raw.0, in_text);
            if at_gap {
                // Positions from the same byte offset, on the real text.
                return first_error_at(lang, &masked).map(|found| error_at(source, found));
            }
        }
    }
    Some(error_at(source, raw))
}

/// The first `ERROR` or `MISSING` node of `source`: its byte offset, whether
/// it is missing, and its kind.
fn first_error_at(lang: Lang, source: &str) -> Option<(usize, bool, String)> {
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
        if first.as_ref().is_none_or(|(at, _, _)| start < *at) {
            first = Some((start, missing, node.kind().into_owned()));
        }
    }
    // `has_error` with neither kind of node below: report the root.
    Some(first.unwrap_or((0, false, String::new())))
}

/// The error found at `offset` in `source`, positioned on `source`.
fn error_at(source: &str, (offset, missing, kind): (usize, bool, String)) -> SyntaxError {
    let offset = offset.min(source.len());
    let (line, column) = position(source, offset);
    SyntaxError {
        line,
        column,
        kind: if missing { "missing" } else { "error" },
        expected: missing.then_some(kind),
        excerpt: excerpt(source, line, column),
    }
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

/// Whether `path` names a JSON file that tools read as JSON with comments
/// and trailing commas (JSONC): TypeScript's and JavaScript's project
/// files, the editor's and the dev container's settings.
fn jsonc_by_name(path: &std::path::Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    (name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json")
        || path
            .components()
            .any(|part| matches!(part.as_os_str().to_str(), Some(".vscode" | ".devcontainer")))
}

/// Whether a JSON text uses JSONC: a comment (which the grammar accepts) or
/// a trailing comma (which it does not, so the text did not parse).
fn jsonc_content(source: &str) -> bool {
    let grep = Lang::Json.support().ast_grep(source);
    let commented = grep.root().dfs().any(|node| node.kind() == "comment");
    commented || first_error(Lang::Json, source).is_some()
}

/// The verdict on an edit of `path` that turns `before` (`None` for a new
/// file) into `after`. A file that was already broken is never refused: the
/// veto is about breaking it, not about where it stands. `.jsonc` files are
/// not JSON to the tools at all (no grammar, they pass).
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
    // JSONC is not JSON: no strict veto on it (its project files by name,
    // or a file that used comments or trailing commas before the edit).
    if lang == Lang::Json
        && (jsonc_by_name(std::path::Path::new(path)) || before.is_some_and(jsonc_content))
    {
        return Verdict {
            language: Some("jsonc"),
            parses: true,
            parsed_before: None,
            veto: false,
            error: None,
        };
    }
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

#[cfg(test)]
mod masks_tests {
    use super::masks;

    /// The position guard alone, by table: the masking stands only for a
    /// first error from the `typeof` to the token after the `)`, and only
    /// where that `typeof` is code.
    #[test]
    fn the_masking_stands_only_for_an_error_at_a_masked_type_query_of_code() {
        let spans = [(10, 30), (50, 70)];
        let code = |_: usize| false;
        for (first_error, holds) in [
            (9, false),
            (10, true),
            (20, true),
            (30, true),
            (31, false),
            (49, false),
            (50, true),
            (70, true),
            (71, false),
        ] {
            assert_eq!(
                masks(&spans, first_error, code),
                holds,
                "error at {first_error}"
            );
        }
        // The same positions, the first query being text: only the second.
        let first_is_text = |offset: usize| offset == 10;
        assert!(!masks(&spans, 20, first_is_text));
        assert!(masks(&spans, 60, first_is_text));
        assert!(!masks(&[], 20, code));
    }
}
