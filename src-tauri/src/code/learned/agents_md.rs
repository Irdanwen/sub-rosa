//! An accepted instruction, written into the project's `AGENTS.md` (lot
//! C8.5, ADR-0145): a change the person reviews and commits like any other.
//!
//! The file is in the working folder, which the agent can write: it is
//! read and written through the confined root (`code::confined`), never
//! through a link. A link, a folder, a file too large or a file with more
//! than one name (a hard link, read on its descriptor) at that name is
//! refused, and nothing is written. The line is the person's own sentence
//! (`super::line`), never the model's, and never the app's around it.
//!
//! Third pass (2026-11-28):
//! - **The markdown is read for real** (B4): the rule goes, as one bullet, at
//!   the end of the section under the fixed heading ([`heading`], in the
//!   person's language, any of the six and the first pass's recognised), and
//!   a heading inside a code block or an HTML comment is no section. A file
//!   that ends inside one is never written. A sentence the section already
//!   holds is not written twice, and the answer says so. Each line keeps its
//!   own ending (a CRLF file stays CRLF).
//! - **Nothing that silences the file** (M2): the file as it would be is
//!   passed to the runtime's own injection scanner ([`super::context_scan`],
//!   the pinned patterns): one finding and the runtime would load none of
//!   it, so it is never written.
//! - **Who reads it** ([`Readers`], B1): the runtime reads a `.hermes.md` or
//!   `HERMES.md` up to the repository's root before `AGENTS.md`; Claude Code
//!   and opencode read `CLAUDE.md` before it, and only its first
//!   [`crate::code::cli::MAX_INSTRUCTIONS`] characters.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::code::confined::{Kind, Mode, Root};

/// The file.
pub const FILE: &str = "AGENTS.md";
/// The heading the first two passes wrote: still recognised.
pub const FIRST_HEADING: &str = "## Rules learned from review";
/// The largest `AGENTS.md` Sub Rosa rewrites.
pub const MAX_BYTES: u64 = 256 * 1024;

/// The heading the accepted rules go under, in the person's language: a
/// fixed one, never the model's (third pass, M1).
#[must_use]
pub fn heading() -> String {
    format!("## {}", crate::tr!("From your reviews"))
}

/// Every heading that is this section: the six languages' and the first
/// pass's.
#[must_use]
pub fn headings() -> Vec<String> {
    let mut all: Vec<String> = crate::i18n::Locale::ALL
        .iter()
        .map(|locale| {
            format!(
                "## {}",
                crate::i18n::render(*locale, "From your reviews", &[])
            )
        })
        .collect();
    all.push(FIRST_HEADING.to_string());
    all
}

/// One line of the file and its own ending (`\n`, `\r\n`, or none at the
/// end of the file).
#[derive(Clone, Copy, Debug)]
struct Line<'a> {
    text: &'a str,
    ending: &'a str,
}

fn lines_of(text: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(at) => {
                let (line, ending) = if at > 0 && rest.as_bytes()[at - 1] == b'\r' {
                    (&rest[..at - 1], &rest[at - 1..=at])
                } else {
                    (&rest[..at], &rest[at..=at])
                };
                out.push(Line { text: line, ending });
                rest = &rest[at + 1..];
            }
            None => {
                out.push(Line {
                    text: rest,
                    ending: "",
                });
                rest = "";
            }
        }
    }
    out
}

/// The ending most of the file's lines have: what a new line takes.
fn ending_of(lines: &[Line<'_>]) -> &'static str {
    let crlf = lines.iter().filter(|line| line.ending == "\r\n").count();
    let lf = lines.iter().filter(|line| line.ending == "\n").count();
    if crlf > lf {
        "\r\n"
    } else {
        "\n"
    }
}

/// A fence's opening or closing line: its character and its length, when
/// indented three spaces at most.
fn fence_of(text: &str) -> Option<(char, usize, &str)> {
    let indent = text.len() - text.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &text[indent..];
    let mark = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = rest.chars().take_while(|c| *c == mark).count();
    (length >= 3).then(|| (mark, length, &rest[length..]))
}

/// Which lines are inside a code fence or an HTML comment (or open or close
/// one), and whether the file ends inside one.
fn blocks(lines: &[Line<'_>]) -> (Vec<bool>, bool) {
    let mut inside = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut comment = false;
    for line in lines {
        if let Some((mark, length)) = fence {
            inside.push(true);
            if let Some((closing, run, after)) = fence_of(line.text) {
                if closing == mark && run >= length && after.trim().is_empty() {
                    fence = None;
                }
            }
            continue;
        }
        let mut touched = comment;
        let mut rest = line.text;
        loop {
            if comment {
                match rest.find("-->") {
                    Some(at) => {
                        comment = false;
                        rest = &rest[at + 3..];
                    }
                    None => break,
                }
            } else {
                match rest.find("<!--") {
                    Some(at) => {
                        comment = true;
                        touched = true;
                        rest = &rest[at + 4..];
                    }
                    None => break,
                }
            }
        }
        if !touched {
            if let Some((mark, length, info)) = fence_of(line.text) {
                if mark == '~' || !info.contains('`') {
                    fence = Some((mark, length));
                    touched = true;
                }
            }
        }
        inside.push(touched);
    }
    (inside, fence.is_some() || comment)
}

/// A heading that ends a section: level one or two, outside any block.
fn ends_a_section(text: &str) -> bool {
    text == "#" || text == "##" || text.starts_with("# ") || text.starts_with("## ")
}

/// Where a rule went, or would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Insert {
    /// The file with the rule.
    pub text: String,
    /// The section already held the rule: the file is unchanged.
    pub already: bool,
    /// Where the rule's line ends, in characters from the file's start.
    pub line_end: usize,
}

/// The file ends inside a code block or an HTML comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unclosed;

/// `text` with the bullet `- {rule}` at the end of the section, read as
/// markdown: never inside a code block or a comment, each line its own
/// ending kept, the new lines taking the file's.
pub fn insert(text: &str, rule: &str) -> Result<Insert, Unclosed> {
    let rule = rule.trim();
    let bullet = format!("- {rule}");
    let lines = lines_of(text);
    let ending = ending_of(&lines);
    let (inside, open) = blocks(&lines);
    if open {
        return Err(Unclosed);
    }
    let names = headings();
    let start = (0..lines.len())
        .find(|at| !inside[*at] && names.iter().any(|name| lines[*at].text.trim_end() == name));
    let mut out = String::with_capacity(text.len() + bullet.len() + 64);
    let push = |out: &mut String, line: &Line<'_>, last: bool| {
        out.push_str(line.text);
        out.push_str(if line.ending.is_empty() && !last {
            ending
        } else {
            line.ending
        });
    };
    let Some(start) = start else {
        for line in &lines {
            push(&mut out, line, false);
        }
        if lines
            .last()
            .is_some_and(|line| !line.text.trim().is_empty())
        {
            out.push_str(ending);
        }
        out.push_str(&heading());
        out.push_str(ending);
        out.push_str(ending);
        out.push_str(&bullet);
        let line_end = out.chars().count();
        out.push_str(ending);
        return Ok(Insert {
            text: out,
            already: false,
            line_end,
        });
    };
    let end = (start + 1..lines.len())
        .find(|at| !inside[*at] && ends_a_section(lines[*at].text))
        .unwrap_or(lines.len());
    let wanted = super::normal(rule);
    let mut seen = 0usize;
    for (at, line) in lines.iter().enumerate() {
        seen += line.text.chars().count();
        if at > start && at < end && !inside[at] {
            if let Some(item) = line.text.trim_start().strip_prefix("- ") {
                if super::normal(item) == wanted {
                    return Ok(Insert {
                        text: text.to_string(),
                        already: true,
                        line_end: seen,
                    });
                }
            }
        }
        seen += line.ending.chars().count();
    }
    let mut at = end;
    while at > start + 1 && lines[at - 1].text.trim().is_empty() {
        at -= 1;
    }
    for line in &lines[..at] {
        push(&mut out, line, false);
    }
    if at == start + 1 {
        out.push_str(ending);
    }
    out.push_str(&bullet);
    let line_end = out.chars().count();
    out.push_str(ending);
    if at == end && end < lines.len() {
        out.push_str(ending);
    }
    for (offset, line) in lines[at..].iter().enumerate() {
        push(&mut out, line, at + offset + 1 == lines.len());
    }
    Ok(Insert {
        text: out,
        already: false,
        line_end,
    })
}

/// [`insert`]'s text, or `text` unchanged when it ends inside a block.
#[must_use]
pub fn with_rule(text: &str, rule: &str) -> String {
    insert(text, rule).map_or_else(|_| text.to_string(), |insert| insert.text)
}

/// Whether one engine reads the line in this folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reads", rename_all = "snake_case")]
pub enum Reading {
    /// It reads `AGENTS.md`, the line included.
    Yes,
    /// It reads another file first, and not `AGENTS.md`.
    Shadowed { by: String },
    /// Its injection scanner would block the whole file.
    Blocked,
    /// It reads the file's start only, and the line is past it.
    Cut,
}

/// Which engines read the line in this folder (third pass, B1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readers {
    /// The runtime of the chat's Code mode.
    pub runtime: Reading,
    /// Claude Code and opencode, through the code CLI.
    pub engines: Reading,
}

impl Readers {
    /// Whether no engine reads the line.
    #[must_use]
    pub fn none(&self) -> bool {
        self.runtime != Reading::Yes && self.engines != Reading::Yes
    }
}

/// The runtime's file before `AGENTS.md`: `.hermes.md` or `HERMES.md` in the
/// folder, then in each parent up to the repository's root (the folder only
/// when there is no repository), as the runtime looks for it; one it would
/// load as empty does not count.
fn runtime_first(root: &Path) -> Option<String> {
    let git_root = root.ancestors().find(|dir| dir.join(".git").exists());
    let dirs: Vec<&Path> = match git_root {
        Some(stop) => root
            .ancestors()
            .take_while(|dir| dir.starts_with(stop))
            .collect(),
        None => vec![root],
    };
    for dir in dirs {
        for name in [".hermes.md", "HERMES.md"] {
            let candidate = dir.join(name);
            if !candidate.is_file() {
                continue;
            }
            let loaded = std::fs::read_to_string(&candidate)
                .ok()
                .is_some_and(|text| !text.trim().is_empty());
            if loaded {
                return Some(candidate.strip_prefix(root).map_or_else(
                    |_| candidate.display().to_string(),
                    |rel| rel.display().to_string(),
                ));
            }
            return None;
        }
    }
    None
}

/// Which engines read a line ending at `line_end` characters into `text`,
/// `AGENTS.md` in `root`.
#[must_use]
pub fn readers(root: &Path, text: &str, line_end: usize) -> Readers {
    let runtime = match runtime_first(root) {
        Some(by) => Reading::Shadowed { by },
        None if !super::context_scan::findings(text).is_empty() => Reading::Blocked,
        None => Reading::Yes,
    };
    let first = crate::code::cli::INSTRUCTION_FILES
        .iter()
        .find(|name| crate::code::checks::read_small(&root.join(name)).is_some());
    let engines = match first {
        Some(name) if *name != FILE => Reading::Shadowed {
            by: (*name).to_string(),
        },
        _ if line_end > crate::code::cli::MAX_INSTRUCTIONS => Reading::Cut,
        _ => Reading::Yes,
    };
    Readers { runtime, engines }
}

/// Which engines would read `line` in `root`'s `AGENTS.md` as the folder
/// stands: `None` when the file cannot be read.
#[must_use]
pub fn readers_of(root: &Path, line: &str) -> Option<Readers> {
    let folder = Root::open(root).ok()?;
    let current = current(&folder).ok()?;
    let insert = insert(&current, line).ok()?;
    Some(readers(root, &insert.text, insert.line_end))
}

/// Why `AGENTS.md` was not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The file has more than one name (a hard link, read on the file's own
    /// descriptor): its text may be another file's, so it is neither read
    /// nor written (lot C8.5, second pass, B4).
    SharedName,
    /// The file ends inside a code block or a comment (third pass, B4).
    Unclosed,
    /// The runtime's scanner would block the whole file with the line
    /// (third pass, M2); `already` when it blocks it without the line.
    WouldSilence {
        findings: Vec<String>,
        already: bool,
    },
    Other(String),
}

/// What writing a line did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appended {
    /// The section held the line already: nothing was written.
    pub already: bool,
    /// Which engines read it in this folder.
    pub readers: Readers,
}

/// How many names the open file has (one where the platform does not say).
#[cfg(unix)]
fn names_of(file: &std::fs::File) -> std::io::Result<u64> {
    use std::os::unix::fs::MetadataExt as _;
    Ok(file.metadata()?.nlink())
}

#[cfg(not(unix))]
fn names_of(_: &std::fs::File) -> std::io::Result<u64> {
    Ok(1)
}

/// The current text of `root`'s `AGENTS.md`, read on one descriptor: its
/// kind, its names and its size are the descriptor's, so a name changed
/// meanwhile is refused, never read through.
fn current(folder: &Root) -> Result<String, Refused> {
    use std::io::Read as _;
    let other = |message: String| Refused::Other(message);
    match folder.kind(FILE) {
        Ok(Kind::Missing) => return Ok(String::new()),
        Ok(Kind::File) => {}
        Ok(Kind::Link) => {
            return Err(other(format!(
                "{FILE} is a link, so Sub Rosa does not write it"
            )))
        }
        Ok(Kind::Folder | Kind::Other) => {
            return Err(other(format!("{FILE} is not a regular file")))
        }
        Err(refusal) => return Err(other(format!("{FILE} is not written: {refusal}"))),
    }
    let file = folder
        .file(FILE)
        .ok_or_else(|| other(format!("{FILE} changed while it was read")))?;
    if names_of(&file).map_err(|error| other(error.to_string()))? > 1 {
        return Err(Refused::SharedName);
    }
    let size = file
        .metadata()
        .map_err(|error| other(error.to_string()))?
        .len();
    if size > MAX_BYTES {
        return Err(other(format!("{FILE} is too large to rewrite")));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| other(error.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(other(format!("{FILE} is too large to rewrite")));
    }
    String::from_utf8(bytes)
        .map_err(|_| other(format!("{FILE} is not text, so Sub Rosa does not write it")))
}

/// Writes `line` into `root`'s `AGENTS.md`: replaced by name, never written
/// through it, never when the file has another name, ends inside a block,
/// or would be blocked whole by the runtime's scanner.
pub fn append(root: &Path, line: &str) -> Result<Appended, Refused> {
    let folder = Root::open(root)
        .map_err(|error| Refused::Other(format!("the project cannot be opened: {error}")))?;
    let current = current(&folder)?;
    let insert = insert(&current, line).map_err(|Unclosed| Refused::Unclosed)?;
    let findings = super::context_scan::findings(&insert.text);
    if !findings.is_empty() {
        let already = !super::context_scan::findings(&current).is_empty();
        return Err(Refused::WouldSilence { findings, already });
    }
    if !insert.already {
        folder
            .write_file(FILE, insert.text.as_bytes(), Mode::Keep)
            .map_err(|refusal| Refused::Other(format!("{FILE} is not written: {refusal}")))?;
    }
    Ok(Appended {
        already: insert.already,
        readers: readers(root, &insert.text, insert.line_end),
    })
}
