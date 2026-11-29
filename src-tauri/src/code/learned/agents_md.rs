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
    /// A line of the section that only looks like the rule (fourth pass,
    /// B2): the card shows both and asks, never takes one for the other.
    pub resembles: Option<String>,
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
            resembles: None,
        });
    };
    let end = (start + 1..lines.len())
        .find(|at| !inside[*at] && ends_a_section(lines[*at].text))
        .unwrap_or(lines.len());
    // Already there only when it is the same line (fourth pass, B2): a line
    // that only looks like it (`rnain` for `main`) is shown, never taken.
    let wanted = super::plain(rule);
    let mut seen = 0usize;
    let mut resembles = None;
    for (at, line) in lines.iter().enumerate() {
        seen += line.text.chars().count();
        if at > start && at < end && !inside[at] {
            if let Some(item) = line.text.trim_start().strip_prefix("- ") {
                if super::plain(item) == wanted {
                    return Ok(Insert {
                        text: text.to_string(),
                        already: true,
                        line_end: seen,
                        resembles: None,
                    });
                }
                if resembles.is_none() && super::alike(item, rule) {
                    resembles = Some(item.trim().to_string());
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
        resembles,
    })
}

/// [`insert`]'s text, or `text` unchanged when it ends inside a block.
#[must_use]
pub fn with_rule(text: &str, rule: &str) -> String {
    insert(text, rule).map_or_else(|_| text.to_string(), |insert| insert.text)
}

/// The context files the runtime may load in a folder, in the place of
/// `AGENTS.md` or before it, that Sub Rosa writes a rule into when the
/// runtime loads one (fourth pass, M2): never a new `AGENTS.md` that would
/// hide it. A file the runtime loads that is not one of these (a
/// `.hermes.md` above the folder, `.cursor/rules/*.mdc`) is never written.
pub const CONTEXT_FILES: &[&str] = &[
    "AGENTS.md",
    "agents.md",
    "CLAUDE.md",
    "claude.md",
    ".hermes.md",
    "HERMES.md",
    ".cursorrules",
];

/// Whether one engine reads the line in this folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reads", rename_all = "snake_case")]
pub enum Reading {
    /// It reads the file, the line included.
    Yes,
    /// It reads another file, and not this one.
    Shadowed { by: String },
    /// Its injection scanner would block the whole file.
    Blocked,
    /// It reads the file's start only, and the line is past it.
    Cut,
    /// It reads no context file of this folder that holds the line.
    NotRead,
    /// The runtime could not be asked (absent, failed, too slow): nothing
    /// is written until it can be (fourth pass, M1).
    Unjudged,
}

fn agents_file() -> String {
    FILE.to_string()
}

/// Which engines read the line in this folder, and the file it goes in
/// (third pass, B1; fourth pass, M2: the card names the file).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readers {
    /// The file the line goes in: the one the runtime loads.
    #[serde(default = "agents_file")]
    pub file: String,
    /// The runtime of the chat's Code mode.
    pub runtime: Reading,
    /// Claude Code and opencode, through the code CLI.
    pub engines: Reading,
    /// A line of the file's section that only looks like this one (fourth
    /// pass, B2): the card shows both and asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resembles: Option<String>,
}

impl Readers {
    /// Whether no engine reads the line.
    #[must_use]
    pub fn none(&self) -> bool {
        self.runtime != Reading::Yes && self.engines != Reading::Yes
    }
}

/// Why the rule was not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The file has more than one name (a hard link, read on the file's own
    /// descriptor): its text may be another file's, so it is neither read
    /// nor written (lot C8.5, second pass, B4).
    SharedName,
    /// The file ends inside a code block or a comment (third pass, B4).
    Unclosed,
    /// The runtime would block the whole file with the line (third pass,
    /// M2; fourth pass, M1: its own scanner says so, or the app's first
    /// filter); `already` when it blocks it without the line.
    WouldSilence {
        findings: Vec<String>,
        already: bool,
    },
    /// The runtime loads a context file Sub Rosa does not write (fourth
    /// pass, M2): one above the folder, or `.cursor/rules`.
    Elsewhere {
        file: String,
    },
    /// The section holds a line that only looks like this one (fourth pass,
    /// B2): written only once the person says it is another rule.
    Resembles {
        file: String,
        existing: String,
    },
    /// The runtime could not be asked (fourth pass, M1).
    Unjudged(super::runtime_judge::Unjudged),
    Other(String),
}

/// What writing a line did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appended {
    /// The section held the line already: nothing was written.
    pub already: bool,
    /// Which engines read it in this folder, and the file it is in.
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

/// The current text of `name` in `root`, read on one descriptor: its kind,
/// its names and its size are the descriptor's, so a name changed
/// meanwhile is refused, never read through. A missing file is empty.
fn current(folder: &Root, name: &str) -> Result<String, Refused> {
    use std::io::Read as _;
    let other = |message: String| Refused::Other(message);
    match folder.kind(name) {
        Ok(Kind::Missing) => return Ok(String::new()),
        Ok(Kind::File) => {}
        Ok(Kind::Link) => {
            return Err(other(format!(
                "{name} is a link, so Sub Rosa does not write it"
            )))
        }
        Ok(Kind::Folder | Kind::Other) => {
            return Err(other(format!("{name} is not a regular file")))
        }
        Err(refusal) => return Err(other(format!("{name} is not written: {refusal}"))),
    }
    let file = folder
        .file(name)
        .ok_or_else(|| other(format!("{name} changed while it was read")))?;
    if names_of(&file).map_err(|error| other(error.to_string()))? > 1 {
        return Err(Refused::SharedName);
    }
    let size = file
        .metadata()
        .map_err(|error| other(error.to_string()))?
        .len();
    if size > MAX_BYTES {
        return Err(other(format!("{name} is too large to rewrite")));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| other(error.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(other(format!("{name} is too large to rewrite")));
    }
    String::from_utf8(bytes)
        .map_err(|_| other(format!("{name} is not text, so Sub Rosa does not write it")))
}

/// Whether two names of `root` are one file (a disk that ignores case).
fn same_file(root: &Path, one: &str, other: &str) -> bool {
    if one == other {
        return true;
    }
    if !one.eq_ignore_ascii_case(other) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        match (
            std::fs::symlink_metadata(root.join(one)),
            std::fs::symlink_metadata(root.join(other)),
        ) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        true
    }
}

/// What Claude Code and opencode read of the line once it is in `file`:
/// the first of `cli::INSTRUCTION_FILES` there is (the file the line goes
/// in counts, it will be there), and only its first
/// [`crate::code::cli::MAX_INSTRUCTIONS`] characters.
fn engines_reading(root: &Path, file: &str, line_end: usize) -> Reading {
    let first = crate::code::cli::INSTRUCTION_FILES.iter().find(|name| {
        same_file(root, name, file) || crate::code::checks::read_small(&root.join(name)).is_some()
    });
    match first {
        None => Reading::NotRead,
        Some(name) if !same_file(root, name, file) => Reading::Shadowed {
            by: (*name).to_string(),
        },
        Some(_) if line_end > crate::code::cli::MAX_INSTRUCTIONS => Reading::Cut,
        Some(_) => Reading::Yes,
    }
}

/// Where one line would go in `root`, and what reads it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    /// The file with the line.
    pub insert: Insert,
    /// What reads it there; `file` names the file.
    pub readers: Readers,
}

/// The folder's context files as they stand, each read on its descriptor:
/// every name of [`CONTEXT_FILES`] there is, and `AGENTS.md` (empty when
/// missing).
fn files_of(folder: &Root) -> Vec<(&'static str, Result<String, Refused>)> {
    CONTEXT_FILES
        .iter()
        .filter(|name| **name == FILE || !matches!(folder.kind(name), Ok(Kind::Missing)))
        .map(|name| (*name, current(folder, name)))
        .collect()
}

/// Where each of `lines` would go in `root`, and what reads it there, the
/// installed runtime asked once for all (fourth pass, M1, M2, B2): the
/// file the runtime loads today, never a new `AGENTS.md` beside it; the
/// runtime's own verdict on that file as it would be; the app's port of
/// the scanner only ever refusing in front of it. `beside`: the person
/// said the line is another rule than one that looks like it.
pub fn plan(
    root: &Path,
    lines: &[String],
    runtime: Option<&super::runtime_judge::Runtime>,
    beside: bool,
) -> Result<Vec<Result<Planned, Refused>>, Refused> {
    use super::runtime_judge::{self, Probe};
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let folder = Root::open(root)
        .map_err(|error| Refused::Other(format!("the project cannot be opened: {error}")))?;
    let files = files_of(&folder);
    let mut inserts: Vec<Vec<Option<Result<Insert, Unclosed>>>> = Vec::new();
    let mut probes: Vec<Probe> = Vec::new();
    let mut probe_of: Vec<Vec<Option<usize>>> = Vec::new();
    for line in lines {
        let mut row = Vec::new();
        let mut at = Vec::new();
        for (name, text) in &files {
            let Ok(text) = text else {
                row.push(None);
                at.push(None);
                continue;
            };
            let made = insert(text, line);
            if let Ok(made) = &made {
                at.push(Some(probes.len()));
                probes.push(Probe {
                    file: (*name).to_string(),
                    text: made.text.clone(),
                    line: format!("- {}", line.trim()),
                });
            } else {
                at.push(None);
            }
            row.push(Some(made));
        }
        inserts.push(row);
        probe_of.push(at);
    }
    let verdict = runtime_judge::judge(runtime, root, &probes).map_err(Refused::Unjudged)?;
    let target = match &verdict.now {
        None => FILE.to_string(),
        Some(loaded) => loaded.file.clone(),
    };
    let seen = Seen {
        root,
        files: &files,
        verdict: &verdict,
        target: &target,
        beside,
    };
    Ok((0..lines.len())
        .map(|index| seen.decide(&inserts[index], &probe_of[index]))
        .collect())
}

/// What the card says before the person answers: which file the line goes
/// in and what reads it there, one per line, the runtime asked once.
#[must_use]
pub fn readers_of(
    root: &Path,
    lines: &[String],
    runtime: Option<&super::runtime_judge::Runtime>,
) -> Vec<Option<Readers>> {
    let unread = |file: &str, runtime: Reading| Readers {
        file: file.to_string(),
        runtime,
        engines: Reading::NotRead,
        resembles: None,
    };
    match plan(root, lines, runtime, true) {
        Err(Refused::Unjudged(_)) => lines
            .iter()
            .map(|_| Some(unread(FILE, Reading::Unjudged)))
            .collect(),
        Err(_) => lines.iter().map(|_| None).collect(),
        Ok(planned) => planned
            .into_iter()
            .map(|one| match one {
                Ok(planned) => Some(planned.readers),
                Err(Refused::WouldSilence { .. }) => Some(unread(FILE, Reading::Blocked)),
                Err(Refused::Elsewhere { file }) => {
                    Some(unread(FILE, Reading::Shadowed { by: file }))
                }
                Err(Refused::Unjudged(_)) => Some(unread(FILE, Reading::Unjudged)),
                Err(_) => None,
            })
            .collect(),
    }
}

/// Writes `line` into the context file the runtime loads in `root` (or a
/// new `AGENTS.md` when it loads none): replaced by name, never written
/// through it, never when the file has another name, ends inside a block,
/// would be blocked whole by the runtime, when the runtime cannot be asked,
/// or, unless `beside`, when the section holds a line that only looks like
/// it.
pub fn append(
    root: &Path,
    line: &str,
    runtime: Option<&super::runtime_judge::Runtime>,
    beside: bool,
) -> Result<Appended, Refused> {
    let planned = plan(root, &[line.to_string()], runtime, beside)?
        .pop()
        .ok_or_else(|| Refused::Other("nothing planned".into()))??;
    if !planned.insert.already {
        let folder = Root::open(root)
            .map_err(|error| Refused::Other(format!("the project cannot be opened: {error}")))?;
        let file = planned.readers.file.clone();
        folder
            .write_file(&file, planned.insert.text.as_bytes(), Mode::Keep)
            .map_err(|refusal| Refused::Other(format!("{file} is not written: {refusal}")))?;
    }
    Ok(Appended {
        already: planned.insert.already,
        readers: planned.readers,
    })
}

/// What one plan saw: the folder's files, the runtime's verdict and the
/// file the runtime loads.
struct Seen<'a> {
    root: &'a Path,
    files: &'a [(&'static str, Result<String, Refused>)],
    verdict: &'a super::runtime_judge::Verdict,
    target: &'a str,
    beside: bool,
}

impl Seen<'_> {
    /// Where one line goes, given its insert in each file and its probes.
    fn decide(
        &self,
        inserts: &[Option<Result<Insert, Unclosed>>],
        probes: &[Option<usize>],
    ) -> Result<Planned, Refused> {
        use super::runtime_judge;
        let (root, verdict, beside) = (self.root, self.verdict, self.beside);
        let target = self.target.to_string();
        let files = self.files;
        if let Some(loaded) = &verdict.now {
            if loaded.blocked {
                return Err(Refused::WouldSilence {
                    findings: loaded.message.iter().cloned().collect(),
                    already: true,
                });
            }
        }
        let Some(place) = files.iter().position(|(name, _)| *name == target) else {
            return Err(Refused::Elsewhere {
                file: target.clone(),
            });
        };
        let current = match &files[place].1 {
            Ok(text) => text,
            Err(refused) => return Err(refused.clone()),
        };
        let made = match &inserts[place] {
            Some(Ok(made)) => made.clone(),
            _ => return Err(Refused::Unclosed),
        };
        // The app's port of the scanner: a first filter, which may only
        // refuse (fourth pass, M1).
        let found = super::context_scan::findings(&made.text);
        if !found.is_empty() {
            return Err(Refused::WouldSilence {
                findings: found,
                already: !super::context_scan::findings(current).is_empty(),
            });
        }
        let Some(after) = probes[place].and_then(|at| verdict.after.get(at)) else {
            return Err(Refused::Unjudged(runtime_judge::Unjudged::Failed(
                "no verdict for the file".into(),
            )));
        };
        if after.blocked {
            return Err(Refused::WouldSilence {
                findings: after.message.iter().cloned().collect(),
                already: false,
            });
        }
        if after.file.as_deref() != Some(target.as_str()) {
            return Err(Refused::Unjudged(runtime_judge::Unjudged::Failed(format!(
                "the runtime would load {:?}, not {target}",
                after.file
            ))));
        }
        if !made.already && !beside {
            if let Some(existing) = &made.resembles {
                return Err(Refused::Resembles {
                    file: target.clone(),
                    existing: existing.clone(),
                });
            }
        }
        let readers = Readers {
            file: target.clone(),
            runtime: if after.reads_line {
                Reading::Yes
            } else {
                Reading::Cut
            },
            engines: engines_reading(root, &target, made.line_end),
            resembles: if made.already {
                None
            } else {
                made.resembles.clone()
            },
        };
        Ok(Planned {
            insert: made,
            readers,
        })
    }
}
