//! Citations (lot C8.3, ADR-0144): read out of what a model wrote, kept
//! only when they name a line the model was shown, and checked again every
//! time they are read.
//!
//! A citation keeps the hash of the line it named. Read again, it either
//! still holds (the same text at the same number), moved (the same text
//! at another number, which is then shown), or is gone (the text is no
//! longer in the file, or the file is gone): the wiki never shows a
//! sentence whose line disappeared without saying so.

use std::collections::HashMap;

use serde::Serialize;

use super::source::line_hash;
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

/// A citation of `path` at `line`, its text taken from `lines` (the file's
/// lines as the model was shown them); `None` when the line is not there.
#[must_use]
pub fn of_line(path: &str, line: usize, lines: &[&str]) -> Option<Cite> {
    let text = lines.get(line.checked_sub(1)?)?;
    Some(Cite {
        path: path.to_string(),
        line,
        line_hash: line_hash(text),
    })
}

/// What a citation is when read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "line")]
pub enum Check {
    /// The same text at the same line.
    Holds,
    /// The same text, now at this line.
    Moved(usize),
    /// The text is not in the file any more, or the file is gone.
    Gone,
}

/// The files' current lines, by path, for checking citations.
pub type Current<'a> = HashMap<String, Vec<&'a str>>;

/// `cite` checked against the file as it is now (`lines`, `None`: gone).
#[must_use]
pub fn check(cite: &Cite, lines: Option<&[&str]>) -> Check {
    let Some(lines) = lines else {
        return Check::Gone;
    };
    if lines
        .get(cite.line.saturating_sub(1))
        .is_some_and(|text| cite.line > 0 && line_hash(text) == cite.line_hash)
    {
        return Check::Holds;
    }
    lines
        .iter()
        .position(|text| line_hash(text) == cite.line_hash)
        .map_or(Check::Gone, |at| Check::Moved(at + 1))
}
