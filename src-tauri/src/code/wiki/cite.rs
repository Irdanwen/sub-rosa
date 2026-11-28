//! Citations (lot C8.3, ADR-0144): read out of what a model wrote, kept
//! only when they name a line the model was shown, and checked again every
//! time they are read.
//!
//! One rule (fifth pass, M6): **a citation is valid only while its file has
//! not changed.** A citation keeps the fingerprint of the whole file it was
//! read from (`source::hash` of its bytes, the same fingerprint the
//! refreshing compares). Read again:
//!
//! - **holds**: the file's fingerprint is the one kept;
//! - **to review**: the file is there, its fingerprint is another; the
//!   sentence waits for the file to be read again, which the refresh by
//!   fingerprints does file by file;
//! - **gone**: the file is not in the snapshot any more.
//!
//! Only the first is valid. No line is ever looked for elsewhere: the
//! fourth pass's window, and its "moved", are gone (they were got round
//! four times, each by another shape of a repeated line).

use serde::Serialize;

use super::source::{hash, line_hash};
use super::store::Cite;

/// A citation as a model wrote it: a path (or none: the line of the file
/// it was given) and a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub path: Option<String>,
    pub line: usize,
}

/// The citations at the end of `text`, in order: `[L12]`, `[L12-15]`,
/// `[path:12]`, `[path:12-15]` (the first line of a range counts), several
/// in one bracket separated by commas or semicolons.
#[must_use]
pub fn written(text: &str) -> Vec<Written> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        for piece in after[..close].split([',', ';']) {
            if let Some(found) = one(piece.trim()) {
                out.push(found);
            }
        }
        rest = &after[close + 1..];
    }
    out
}

fn number(text: &str) -> Option<usize> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|n| *n > 0)
}

fn one(piece: &str) -> Option<Written> {
    let piece = piece.trim_matches('`');
    if let Some(rest) = piece.strip_prefix('L') {
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            return Some(Written {
                path: None,
                line: number(rest)?,
            });
        }
    }
    let (path, line) = piece.rsplit_once(':')?;
    let path = path.trim();
    let line = line.trim().trim_start_matches('L');
    if path.is_empty() || path.contains(char::is_whitespace) {
        return None;
    }
    Some(Written {
        path: Some(path.trim_start_matches("./").to_string()),
        line: number(line)?,
    })
}

/// The sentence of a line of a model's list (`- fact [L12]`) without its
/// citations.
#[must_use]
pub fn sentence(line: &str) -> String {
    let mut text = line
        .trim()
        .trim_start_matches(['-', '*', '•'])
        .trim()
        .to_string();
    while let Some(open) = text.rfind('[') {
        if text[open..].contains(']') && text[open..].trim_end().ends_with(']') {
            text.truncate(open);
            text = text.trim_end().to_string();
        } else {
            break;
        }
    }
    text
}

/// A file as a model was shown it: its lines and its fingerprint, taken
/// once however many of its lines are cited.
pub struct Shown<'a> {
    path: String,
    lines: Vec<&'a str>,
    fingerprint: String,
}

impl<'a> Shown<'a> {
    /// `text`, the whole file the model was shown.
    #[must_use]
    pub fn new(path: &str, text: &'a str) -> Self {
        Self {
            path: path.to_string(),
            lines: text.lines().collect(),
            fingerprint: hash(text.as_bytes()),
        }
    }

    /// A citation of line `line` (1-based); `None` when the file has no
    /// such line.
    #[must_use]
    pub fn cite(&self, line: usize) -> Option<Cite> {
        let text = self.lines.get(line.checked_sub(1)?)?;
        Some(Cite {
            path: self.path.clone(),
            line,
            line_hash: line_hash(text),
            file: self.fingerprint.clone(),
        })
    }
}

/// A citation of `path` at `line` of `text` (the whole file as the model
/// was shown it); `None` when the line is not there.
#[must_use]
pub fn of_text(path: &str, line: usize, text: &str) -> Option<Cite> {
    Shown::new(path, text).cite(line)
}

/// [`of_text`] for a file given as its lines: the file is those lines
/// joined by `\n`. Tests only: the app always has the file's text.
#[cfg(test)]
#[must_use]
pub fn of_line(path: &str, line: usize, lines: &[&str]) -> Option<Cite> {
    let text = lines.get(line.checked_sub(1)?)?;
    Some(Cite {
        path: path.to_string(),
        line,
        line_hash: line_hash(text),
        file: hash(lines.join("\n").as_bytes()),
    })
}

/// What a citation is when read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum Check {
    /// Its file is the one it was read from (same fingerprint).
    Holds,
    /// Its file is there but changed since: what the sentence said is to
    /// review until the file is read again.
    Review,
    /// Its file is not in the snapshot any more (gone, marked, of several
    /// names, unreadable).
    Gone,
}

impl Check {
    /// Whether the sentence of the citation may be given: only while its
    /// file has not changed.
    #[must_use]
    pub fn readable(self) -> bool {
        self == Self::Holds
    }
}

/// `cite` checked against the fingerprint its file has now (`None`: the
/// file is not in the snapshot).
#[must_use]
pub fn check_fingerprint(cite: &Cite, now: Option<&str>) -> Check {
    match now {
        None => Check::Gone,
        Some(now) if now == cite.file => Check::Holds,
        Some(_) => Check::Review,
    }
}

/// `cite` checked against its file's text as it is now (`None`: gone).
#[must_use]
pub fn check_text(cite: &Cite, text: Option<&str>) -> Check {
    check_fingerprint(cite, text.map(|text| hash(text.as_bytes())).as_deref())
}

/// [`check_text`] for a file given as its lines (joined by `\n`, as
/// [`of_line`] joins them). Tests only.
#[cfg(test)]
#[must_use]
pub fn check(cite: &Cite, lines: Option<&[&str]>) -> Check {
    check_text(cite, lines.map(|lines| lines.join("\n")).as_deref())
}
