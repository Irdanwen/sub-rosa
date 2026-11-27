//! Citations (lot C8.3, ADR-0144): read out of what a model wrote, kept
//! only when they name a line the model was shown, and checked again every
//! time they are read.
//!
//! A citation keeps the hash of the line it named and of its context: the
//! innermost definition around it (its symbol), and the nearest lines with
//! text above and below it. Read again, it either still holds (the same
//! text at the same number, its context kept), moved (one line elsewhere,
//! and only one, has the same text and keeps the context: it is then
//! shown there), is ambiguous (several do, and nothing tells which: read
//! as gone), or is gone (none does, or the file is gone). It is never
//! moved by a guess: a line that reads the same in another function, or
//! between other lines, is another line (second pass, M3).

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use serde::Serialize;

use super::source::{hash, line_hash};
use super::store::Cite;
use crate::code::structure::{lang::Lang, symbols};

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

/// A file's lines as they are now, with the definitions around them,
/// parsed once however many of its citations are checked.
pub struct File<'a> {
    path: String,
    lines: Vec<&'a str>,
    scopes: OnceLock<Vec<(usize, usize, String)>>,
}

impl<'a> File<'a> {
    #[must_use]
    pub fn new(path: &str, lines: Vec<&'a str>) -> Self {
        Self {
            path: path.to_string(),
            lines,
            scopes: OnceLock::new(),
        }
    }

    #[must_use]
    pub fn lines(&self) -> &[&'a str] {
        &self.lines
    }

    /// The definitions of the file: (first line, last line, what it is).
    fn scopes(&self) -> &[(usize, usize, String)] {
        self.scopes.get_or_init(|| {
            let Some(lang) = Lang::from_path(Path::new(&self.path)) else {
                return Vec::new();
            };
            if matches!(lang, Lang::Json | Lang::Css | Lang::Html) {
                return Vec::new();
            }
            symbols::definitions(lang, &self.lines.join("\n"))
                .into_iter()
                .map(|symbol| {
                    let label = format!(
                        "{}:{}:{}",
                        symbol.kind,
                        symbol.container.unwrap_or_default(),
                        symbol.name
                    );
                    (symbol.start_line, symbol.end_line, label)
                })
                .collect()
        })
    }

    /// The hash of the innermost definition around `line` (1-based), when
    /// one is.
    #[must_use]
    pub fn scope_at(&self, line: usize) -> Option<String> {
        self.scopes()
            .iter()
            .filter(|(start, end, _)| *start <= line && line <= *end)
            .min_by_key(|(start, end, _)| end - start)
            .map(|(_, _, label)| hash(label.as_bytes()))
    }

    /// The hash of the nearest lines with text above and below `line`.
    #[must_use]
    pub fn around(&self, line: usize) -> String {
        let index = line.saturating_sub(1);
        let above = self.lines[..index.min(self.lines.len())]
            .iter()
            .rev()
            .find(|text| !text.trim().is_empty())
            .map_or("", |text| text.trim());
        let below = self
            .lines
            .get(index + 1..)
            .unwrap_or_default()
            .iter()
            .find(|text| !text.trim().is_empty())
            .map_or("", |text| text.trim());
        hash(format!("{above}\n{below}").as_bytes())
    }
}

/// A citation of `path` at `line`, its text and its context taken from
/// `lines` (the file's lines as the model was shown them); `None` when the
/// line is not there.
#[must_use]
pub fn of_line(path: &str, line: usize, lines: &[&str]) -> Option<Cite> {
    of_line_in(&File::new(path, lines.to_vec()), line)
}

/// [`of_line`] in a file already parsed.
#[must_use]
pub fn of_line_in(file: &File<'_>, line: usize) -> Option<Cite> {
    let text = file.lines.get(line.checked_sub(1)?)?;
    Some(Cite {
        path: file.path.clone(),
        line,
        line_hash: line_hash(text),
        scope: file.scope_at(line),
        around: file.around(line),
    })
}

/// What a citation is when read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "line")]
pub enum Check {
    /// The same text at the same line, in its context.
    Holds,
    /// The same text in its context, now at this line, the only one.
    Moved(usize),
    /// Several lines have the same text in its context: which one it was
    /// is not known, so it is read as gone.
    Ambiguous,
    /// The text is not in the file any more in its context, or the file
    /// is gone.
    Gone,
}

impl Check {
    /// Whether the sentence of the citation may be given: never one whose
    /// line is gone or not known.
    #[must_use]
    pub fn readable(self) -> bool {
        matches!(self, Self::Holds | Self::Moved(_))
    }
}

/// The files' current lines, by path, for checking citations.
pub type Current<'a> = HashMap<String, File<'a>>;

/// `cite` checked against the file as it is now (`lines`, `None`: gone).
#[must_use]
pub fn check(cite: &Cite, lines: Option<&[&str]>) -> Check {
    check_in(
        cite,
        lines
            .map(|lines| File::new(&cite.path, lines.to_vec()))
            .as_ref(),
    )
}

/// [`check`] against a file already parsed.
#[must_use]
pub fn check_in(cite: &Cite, file: Option<&File<'_>>) -> Check {
    let Some(file) = file else {
        return Check::Gone;
    };
    let same_text = |line: usize| {
        line >= 1
            && file
                .lines
                .get(line - 1)
                .is_some_and(|text| line_hash(text) == cite.line_hash)
    };
    let same_scope = |line: usize| file.scope_at(line) == cite.scope;
    let same_around = |line: usize| file.around(line) == cite.around;
    // The line where it was, in its whole context.
    if same_text(cite.line) && same_scope(cite.line) && same_around(cite.line) {
        return Check::Holds;
    }
    // The lines that keep the context: the same definition around them,
    // and, where no definition is, the same lines around them.
    let kept: Vec<usize> = (1..=file.lines.len())
        .filter(|line| same_text(*line))
        .filter(|line| same_scope(*line) && (cite.scope.is_some() || same_around(*line)))
        .collect();
    let chosen = match kept.as_slice() {
        [] => return Check::Gone,
        [one] => *one,
        several => {
            let near: Vec<usize> = several
                .iter()
                .copied()
                .filter(|line| same_around(*line))
                .collect();
            match near.as_slice() {
                [one] => *one,
                _ => return Check::Ambiguous,
            }
        }
    };
    if chosen == cite.line {
        Check::Holds
    } else {
        Check::Moved(chosen)
    }
}
