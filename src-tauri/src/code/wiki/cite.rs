//! Citations (lot C8.3, ADR-0144): read out of what a model wrote, kept
//! only when they name a line the model was shown, and checked again every
//! time they are read.
//!
//! One rule (fourth pass, M4): **a citation is valid only where its whole
//! window is intact.** The window is the cited line, the
//! [`WINDOW_NEIGHBOURS`] lines above it and the [`WINDOW_NEIGHBOURS`]
//! below it (the edge of the file counts as such), and the innermost
//! definition around it (its kind, container and name). Read again:
//!
//! - **holds**: the window is found whole at its place;
//! - **moved**: it is not, and it is found whole exactly once elsewhere;
//! - **ambiguous**: it is found whole several times elsewhere;
//! - **to review**: it is found nowhere, but the line's text still is;
//! - **gone**: neither is (or the file is gone).
//!
//! Only the first two are valid; the line alone is never looked for.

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

/// Every line's window (index 0 is line 1), and the lines of
/// each window.
type Windows = (Vec<String>, HashMap<String, Vec<usize>>);

/// A file's lines as they are now, with the definitions around them,
/// parsed once however many of its citations are checked.
pub struct File<'a> {
    path: String,
    lines: Vec<&'a str>,
    scopes: OnceLock<Vec<(usize, usize, String)>>,
    /// Every line's window, and where each window is (1-based lines).
    windows: OnceLock<Windows>,
}

impl<'a> File<'a> {
    #[must_use]
    pub fn new(path: &str, lines: Vec<&'a str>) -> Self {
        Self {
            path: path.to_string(),
            lines,
            scopes: OnceLock::new(),
            windows: OnceLock::new(),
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

    /// The innermost definition around `line` (1-based), when one is:
    /// its kind, container and name.
    #[must_use]
    pub fn scope_at(&self, line: usize) -> Option<&str> {
        self.scopes()
            .iter()
            .filter(|(start, end, _)| *start <= line && line <= *end)
            .min_by_key(|(start, end, _)| end - start)
            .map(|(_, _, label)| label.as_str())
    }

    /// The hash of the window of `line` (1-based): the definition around
    /// it, then the lines from [`WINDOW_NEIGHBOURS`] above to as many
    /// below, each as it is written, a line past the file's edge written
    /// as such.
    #[must_use]
    pub fn window(&self, line: usize) -> String {
        let mut text = format!("scope\0{}\0", self.scope_at(line).unwrap_or(""));
        for at in line as i64 - WINDOW_NEIGHBOURS as i64..=line as i64 + WINDOW_NEIGHBOURS as i64 {
            match usize::try_from(at)
                .ok()
                .and_then(|at| at.checked_sub(1))
                .and_then(|index| self.lines.get(index))
            {
                Some(written) => {
                    text.push('L');
                    text.push_str(written);
                }
                None => text.push('E'),
            }
            text.push('\0');
        }
        hash(text.as_bytes())
    }
}

impl File<'_> {
    /// Every line's window, computed once, and the lines of each.
    fn windows(&self) -> &Windows {
        self.windows.get_or_init(|| {
            let all: Vec<String> = (1..=self.lines.len())
                .map(|line| self.window(line))
                .collect();
            let mut at: HashMap<String, Vec<usize>> = HashMap::new();
            for (index, window) in all.iter().enumerate() {
                at.entry(window.clone()).or_default().push(index + 1);
            }
            (all, at)
        })
    }
}

/// How many lines above and below the cited one its window holds.
pub const WINDOW_NEIGHBOURS: usize = 2;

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
        window: file.window(line),
    })
}

/// What a citation is when read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "line")]
pub enum Check {
    /// Its whole window, at its place.
    Holds,
    /// Its whole window, not at its place: found exactly once, at this
    /// line.
    Moved(usize),
    /// Its whole window, found several times, never at its place: which
    /// one it was is not known.
    Ambiguous,
    /// Its window is found nowhere, but the line's text still is: what
    /// the sentence said may no longer hold there.
    Review,
    /// Neither its window nor its line's text is in the file, or the file
    /// is gone.
    Gone,
}

impl Check {
    /// Whether the sentence of the citation may be given: only where its
    /// whole window was found, at its place or once elsewhere.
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
    let (all, at) = file.windows();
    if cite
        .line
        .checked_sub(1)
        .and_then(|index| all.get(index))
        .is_some_and(|window| *window == cite.window)
    {
        return Check::Holds;
    }
    let found: Vec<usize> = at
        .get(&cite.window)
        .map(|lines| {
            lines
                .iter()
                .copied()
                .filter(|line| *line != cite.line)
                .take(2)
                .collect()
        })
        .unwrap_or_default();
    match found.as_slice() {
        [one] => Check::Moved(*one),
        [_, _, ..] => Check::Ambiguous,
        [] if file
            .lines
            .iter()
            .any(|text| line_hash(text) == cite.line_hash) =>
        {
            Check::Review
        }
        [] => Check::Gone,
    }
}
