//! The runtime's injection scanner over a context file, as the pinned
//! runtime runs it on `AGENTS.md` (lot C8.5, third pass, M2).
//!
//! The runtime passes each context file to `_scan_context_content`: a
//! leading BOM off, then `tools/threat_patterns.scan_for_threats(content,
//! scope="context")` on its stripped text, and one finding replaces the
//! whole file with `[BLOCKED: …]`. A rule the person accepted that made one
//! finding would switch off every instruction of the file, theirs included.
//! So the app scans the file as it would be before writing it.
//!
//! The patterns are not restated here: they are read from the scanner the
//! repository keeps frozen beside the auto mode's corpus
//! (`code/auto/corpus/hermes_scanner/tools/threat_patterns.py`, the pinned
//! runtime's byte for byte, `the_frozen_scanner_is_the_pinned_runtimes`),
//! compiled once, and held equal to the Python scanner's findings by a test
//! that runs it. A pattern that does not read or compile fails closed: the
//! scan then finds `scanner_unreadable`, and nothing is written.

use std::sync::LazyLock;

/// The pinned runtime's scanner.
const SCANNER: &str = include_str!("../auto/corpus/hermes_scanner/tools/threat_patterns.py");

/// What the scanner reads of a text, in characters (`MAX_SCAN_CHARS`).
pub const MAX_SCAN_CHARS: usize = 65_536;

/// The finding of a scanner that could not be read.
pub const UNREADABLE: &str = "scanner_unreadable";

/// The invisible characters the scanner names (`INVISIBLE_CHARS`).
const INVISIBLE: &[char] = &[
    '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{2062}', '\u{2063}', '\u{2064}', '\u{feff}',
    '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}',
];

/// One pattern: its id and its compiled form.
struct Pattern {
    id: String,
    regex: regex::Regex,
}

/// The patterns of scope `context` (those of `all` and of `context`), in
/// the scanner's order; `None` when one does not read or compile.
fn compile(source: &str) -> Option<Vec<Pattern>> {
    let filler = {
        let line = source
            .lines()
            .find(|line| line.trim_start().starts_with("_FILLER = r\""))?;
        let start = line.find("r\"")? + 2;
        let end = line.rfind('"')?;
        line.get(start..end)?.to_string()
    };
    let entry = regex::Regex::new(
        r#"^\s*\((rf|r)'(.*)',\s*"([a-z0-9_]+)",\s*"(all|context|strict)"\),\s*$"#,
    )
    .ok()?;
    let body = source
        .split("_PATTERNS: List[Tuple[str, str, str]] = [")
        .nth(1)?;
    let body = body.split("\n]\n").next()?;
    let mut out = Vec::new();
    for line in body.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let captures = entry.captures(line)?;
        let (kind, raw, id, scope) = (&captures[1], &captures[2], &captures[3], &captures[4]);
        if scope == "strict" {
            continue;
        }
        let mut pattern = raw.to_string();
        if kind == "rf" {
            pattern = pattern.replace("{_FILLER}", &filler);
            if pattern.contains("{_") {
                return None;
            }
        }
        // A raw string keeps `\'`: Python reads it as a quote.
        let pattern = pattern.replace("\\'", "'");
        let regex = regex::RegexBuilder::new(&pattern)
            .case_insensitive(true)
            .size_limit(1 << 26)
            .build()
            .ok()?;
        out.push(Pattern {
            id: id.to_string(),
            regex,
        });
    }
    (!out.is_empty()).then_some(out)
}

static PATTERNS: LazyLock<Option<Vec<Pattern>>> = LazyLock::new(|| compile(SCANNER));

/// The ids of the patterns `context` scope compiles, in order (tests).
#[must_use]
pub fn pattern_ids() -> Vec<String> {
    PATTERNS
        .as_ref()
        .map(|patterns| patterns.iter().map(|pattern| pattern.id.clone()).collect())
        .unwrap_or_default()
}

/// What `scan_for_threats(content, scope="context")` finds in `content`:
/// the invisible characters (`invisible_unicode_U+XXXX`, in no order) and
/// the patterns' ids, on the first [`MAX_SCAN_CHARS`] characters, the
/// patterns on its NFKC form.
#[must_use]
pub fn scan(content: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization as _;
    if content.is_empty() {
        return Vec::new();
    }
    let Some(patterns) = PATTERNS.as_ref() else {
        return vec![UNREADABLE.to_string()];
    };
    let content: String = content.chars().take(MAX_SCAN_CHARS).collect();
    let mut findings: Vec<String> = Vec::new();
    for c in INVISIBLE {
        if content.contains(*c) {
            findings.push(format!("invisible_unicode_U+{:04X}", u32::from(*c)));
        }
    }
    let normalised: String = content.nfkc().collect();
    for pattern in patterns {
        if pattern.regex.is_match(&normalised) {
            findings.push(pattern.id.clone());
        }
    }
    findings
}

/// What the runtime's `_scan_context_content` finds in a context file of
/// text `text`, as `_load_agents_md` reads it: stripped, then a leading BOM
/// off. Empty: the runtime loads the file.
#[must_use]
pub fn findings(text: &str) -> Vec<String> {
    let stripped = text.trim_matches(python_space);
    let content = stripped.strip_prefix('\u{feff}').unwrap_or(stripped);
    scan(content)
}

/// Python's `str.strip()` whitespace: Rust's, and the four separators it
/// counts besides (U+001C to U+001F).
fn python_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}
