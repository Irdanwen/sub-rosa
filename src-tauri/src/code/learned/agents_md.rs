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
/// The largest context file Sub Rosa rewrites, and the largest it lets the
/// runtime read when it asks it (fifth pass, B5). The audit measured 12.6
/// to 14.5 s for 200 cards over a 253 KB `CLAUDE.md`, near the judge's
/// 20 s; this pass measured 12.5 s for 200 cards at 128 KiB (one call per
/// list). At 96 KiB, past the engines' 64 KiB so their cut can still be
/// said, and with the probes sent [`PROBE_BYTES_PER_CALL`] at a time, no
/// call comes near the limit. Above, refused, and the card says why.
pub const MAX_BYTES: u64 = 96 * 1024;

/// The most probe text one call to the runtime carries (fifth pass, B5):
/// a long list is judged in several calls, each well inside the limit.
pub const PROBE_BYTES_PER_CALL: usize = 2 * 1024 * 1024;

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
pub(super) fn fence_of(text: &str) -> Option<(char, usize, &str)> {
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

/// Why Sub Rosa does not write a context file of the folder (fifth pass,
/// B2, B5, B6): said on the card and in the answer, the file named.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Unwritable {
    /// A fifo, a device or a folder where the runtime opens a file: the
    /// runtime would wait on it, so nothing is asked (B2).
    NotAFile { file: String },
    /// Larger than [`MAX_BYTES`] (B5).
    TooLarge { file: String },
    /// Its mode does not let its owner write it (B6).
    ReadOnly { file: String },
    /// The folder itself is read-only (B6).
    FolderReadOnly,
    /// A link Sub Rosa does not write through: only an `AGENTS.md` that
    /// links to the `CLAUDE.md` beside it is (B6).
    Link { file: String },
    /// A file the runtime loads BEFORE the one written (`.hermes.md`,
    /// `HERMES.md`) that links out of the folder: the judge's jail cannot
    /// read its target but the chat does, so it hides the rule (M-A).
    Masks { file: String },
}

impl Unwritable {
    /// The file the card names.
    #[must_use]
    pub fn file(&self) -> String {
        match self {
            Self::NotAFile { file }
            | Self::TooLarge { file }
            | Self::ReadOnly { file }
            | Self::Link { file }
            | Self::Masks { file } => file.clone(),
            Self::FolderReadOnly => FILE.to_string(),
        }
    }
}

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
    /// The runtime could not be asked, and why (fourth pass, M1; fifth
    /// pass: the exact reason): nothing is written until it can be.
    Unjudged { why: super::runtime_judge::Unjudged },
    /// Sub Rosa does not write the file, and why (fifth pass, B2, B5, B6).
    NotWritten { why: Unwritable },
}

fn agents_file() -> String {
    FILE.to_string()
}

/// Whether the runtime is asked inside its jail on this system: only
/// macOS has one for it (fifth pass, B4).
#[must_use]
pub fn jailed_here() -> bool {
    cfg!(target_os = "macos")
}

/// Which engines read the line in this folder, and the file it goes in
/// (third pass, B1; fourth pass, M2: the card names the file).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readers {
    /// The file the line goes in: the one the runtime loads (or, for a
    /// link Sub Rosa writes through, its target).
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
    /// Whether the runtime was asked inside a jail (fifth pass, B4): off
    /// macOS it is not, and the card says so.
    #[serde(default = "jailed_here")]
    pub jailed: bool,
}

impl Readers {
    /// Whether no engine reads the line.
    #[must_use]
    pub fn none(&self) -> bool {
        self.runtime != Reading::Yes && self.engines != Reading::Yes
    }

    /// What the card says when the line goes nowhere, `file` named.
    #[must_use]
    pub fn unread(file: &str, runtime: Reading) -> Self {
        Self {
            file: file.to_string(),
            runtime,
            engines: Reading::NotRead,
            resembles: None,
            jailed: jailed_here(),
        }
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
    /// A context file Sub Rosa does not write, and why (fifth pass).
    Unwritable(Unwritable),
    /// The folder's context files changed while the runtime judged, twice:
    /// nothing is written over a change (fifth pass, B3).
    Changed {
        file: String,
    },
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

/// Whether the open file's mode lets its owner write it.
#[cfg(unix)]
fn writable(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::PermissionsExt as _;
    Ok(file.metadata()?.permissions().mode() & 0o200 != 0)
}

#[cfg(not(unix))]
fn writable(file: &std::fs::File) -> std::io::Result<bool> {
    Ok(!file.metadata()?.permissions().readonly())
}

/// The target of a link at `name` that Sub Rosa writes through (fifth
/// pass, B6): an `AGENTS.md` (or `agents.md`) whose link names a
/// `CLAUDE.md` (or `claude.md`) of the same folder, plainly. Any other
/// link is none.
fn written_through(folder: &Root, name: &str) -> Option<&'static str> {
    if !name.eq_ignore_ascii_case(FILE) {
        return None;
    }
    let target = folder.read_link(name).ok()??;
    let target = String::from_utf8(target).ok()?;
    let target = target.strip_prefix("./").unwrap_or(&target);
    ["CLAUDE.md", "claude.md"]
        .into_iter()
        .find(|known| *known == target)
}

/// The current text of `name` in `root`, read on one descriptor: its kind,
/// its names and its size are the descriptor's, so a name changed
/// meanwhile is refused, never read through. A missing file is empty. With
/// the name Sub Rosa writes: `name` itself, or the `CLAUDE.md` an
/// `AGENTS.md` links to (fifth pass, B6).
fn current(folder: &Root, name: &str) -> Result<(String, String), Refused> {
    use std::io::Read as _;
    let other = |message: String| Refused::Other(message);
    let unwritable = |why: Unwritable| Refused::Unwritable(why);
    let mut writes = name.to_string();
    match folder.kind(name) {
        Ok(Kind::Missing) => return Ok((writes, String::new())),
        Ok(Kind::File) => {}
        Ok(Kind::Link) => match written_through(folder, name) {
            Some(target) if matches!(folder.kind(target), Ok(Kind::File)) => {
                writes = target.to_string();
            }
            _ => {
                return Err(unwritable(Unwritable::Link {
                    file: name.to_string(),
                }))
            }
        },
        Ok(Kind::Folder | Kind::Other) => {
            return Err(unwritable(Unwritable::NotAFile {
                file: name.to_string(),
            }))
        }
        Err(refusal) => return Err(other(format!("{name} is not written: {refusal}"))),
    }
    let file = folder
        .file(&writes)
        .ok_or_else(|| other(format!("{writes} changed while it was read")))?;
    if names_of(&file).map_err(|error| other(error.to_string()))? > 1 {
        return Err(Refused::SharedName);
    }
    if !writable(&file).map_err(|error| other(error.to_string()))? {
        return Err(unwritable(Unwritable::ReadOnly {
            file: writes.clone(),
        }));
    }
    let size = file
        .metadata()
        .map_err(|error| other(error.to_string()))?
        .len();
    let too_large = || {
        unwritable(Unwritable::TooLarge {
            file: writes.clone(),
        })
    };
    if size > MAX_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| other(error.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        other(format!(
            "{writes} is not text, so Sub Rosa does not write it"
        ))
    })?;
    Ok((writes, text))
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

/// One context file of the folder as it stands: its name, the name Sub
/// Rosa writes for it (itself, or a link's target), and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Context {
    name: &'static str,
    writes: String,
    text: Result<String, Refused>,
}

/// The folder's context files as they stand, each read on its descriptor:
/// every name of [`CONTEXT_FILES`] there is, and `AGENTS.md` (empty when
/// missing).
fn files_of(folder: &Root) -> Vec<Context> {
    CONTEXT_FILES
        .iter()
        .filter(|name| **name == FILE || !matches!(folder.kind(name), Ok(Kind::Missing)))
        .map(|name| match current(folder, name) {
            Ok((writes, text)) => Context {
                name,
                writes,
                text: Ok(text),
            },
            Err(refused) => Context {
                name,
                writes: (*name).to_string(),
                text: Err(refused),
            },
        })
        .collect()
}

/// A plan for some lines: the file they go in (the name Sub Rosa writes),
/// each line's outcome, and the folder's files as the plan read them.
#[derive(Clone, Debug)]
pub struct Plan {
    pub file: String,
    pub lines: Vec<Result<Planned, Refused>>,
    seen: Vec<Context>,
}

/// Where each of `lines` would go in `root`, and what reads it there
/// (fourth pass, M1, M2, B2; fifth pass, B2, B5, B6): what the runtime
/// may open is checked first (nothing it would wait on, nothing over
/// [`MAX_BYTES`]); then the runtime is asked which file it loads, and
/// asked again of that one file as it would be with each line, never of
/// the others (B5). The app's port of the scanner only ever refuses in
/// front of it. `beside`: the person said the line is another rule than
/// one that looks like it.
pub fn plan(
    root: &Path,
    lines: &[String],
    runtime: super::runtime_judge::Asked<'_>,
    beside: bool,
) -> Result<Plan, Refused> {
    use super::runtime_judge::{self, Probe};
    let folder = Root::open(root)
        .map_err(|error| Refused::Other(format!("the project cannot be opened: {error}")))?;
    let files = files_of(&folder);
    if lines.is_empty() {
        return Ok(Plan {
            file: FILE.to_string(),
            lines: Vec::new(),
            seen: files,
        });
    }
    super::folder::before_the_judge(root).map_err(Refused::Unwritable)?;
    let first = runtime_judge::judge(runtime, root, &[]).map_err(Refused::Unjudged)?;
    let target = first
        .now
        .as_ref()
        .map_or_else(|| FILE.to_string(), |loaded| loaded.file.clone());
    let every = |refused: Refused, file: &str| Plan {
        file: file.to_string(),
        lines: lines.iter().map(|_| Err(refused.clone())).collect(),
        seen: files.clone(),
    };
    if let Some(loaded) = first.now.as_ref().filter(|loaded| loaded.blocked) {
        let refused = Refused::WouldSilence {
            findings: loaded.message.iter().cloned().collect(),
            already: true,
        };
        return Ok(every(refused, &target));
    }
    let Some(context) = files.iter().find(|context| context.name == target) else {
        return Ok(every(
            Refused::Elsewhere {
                file: target.clone(),
            },
            &target,
        ));
    };
    let current = match &context.text {
        Ok(text) => text.clone(),
        Err(refused) => return Ok(every(refused.clone(), &context.writes)),
    };
    let inserts: Vec<Result<Insert, Unclosed>> =
        lines.iter().map(|line| insert(&current, line)).collect();
    let mut probes = Vec::new();
    let mut probe_of = Vec::new();
    for (made, line) in inserts.iter().zip(lines) {
        probe_of.push(made.as_ref().ok().map(|made| {
            probes.push(Probe {
                file: target.clone(),
                text: made.text.clone(),
                line: format!("- {}", line.trim()),
            });
            probes.len() - 1
        }));
    }
    let mut verdict = runtime_judge::Verdict {
        now: first.now.clone(),
        after: Vec::with_capacity(probes.len()),
    };
    for chunk in chunks(&probes) {
        let part = runtime_judge::judge(runtime, root, chunk).map_err(Refused::Unjudged)?;
        if part.now != first.now {
            return Ok(every(
                Refused::Changed {
                    file: context.writes.clone(),
                },
                &context.writes,
            ));
        }
        verdict.after.extend(part.after);
    }
    let seen = Seen {
        root,
        target: &target,
        writes: &context.writes,
        current: &current,
        verdict: &verdict,
        beside,
    };
    Ok(Plan {
        file: context.writes.clone(),
        lines: inserts
            .iter()
            .zip(&probe_of)
            .map(|(made, probe)| seen.decide(made, *probe))
            .collect(),
        seen: files.clone(),
    })
}

/// `probes` in runs of at most [`PROBE_BYTES_PER_CALL`] of text, one probe
/// at least each.
pub(super) fn chunks(
    probes: &[super::runtime_judge::Probe],
) -> Vec<&[super::runtime_judge::Probe]> {
    let mut out = Vec::new();
    let (mut start, mut bytes) = (0usize, 0usize);
    for (at, probe) in probes.iter().enumerate() {
        if at > start && bytes + probe.text.len() > PROBE_BYTES_PER_CALL {
            out.push(&probes[start..at]);
            start = at;
            bytes = 0;
        }
        bytes += probe.text.len();
    }
    if start < probes.len() {
        out.push(&probes[start..]);
    }
    out
}

/// What the card says before the person answers: which file the line goes
/// in and what reads it there, one per line, the runtime asked once for
/// the folder and once for the file. When the runtime cannot be asked,
/// the file is named by the runtime's load order ported to Rust, which
/// serves the card only (fifth pass, B8): nothing is written until the
/// runtime itself answers.
#[must_use]
pub fn readers_of(
    root: &Path,
    lines: &[String],
    runtime: super::runtime_judge::Asked<'_>,
) -> Vec<Option<Readers>> {
    match plan(root, lines, runtime, true) {
        Err(Refused::Unjudged(why)) => {
            let file = super::folder::loaded_for_display(root);
            lines
                .iter()
                .map(|_| {
                    Some(Readers::unread(
                        &file,
                        Reading::Unjudged { why: why.clone() },
                    ))
                })
                .collect()
        }
        Err(Refused::Unwritable(why)) => lines
            .iter()
            .map(|_| {
                Some(Readers::unread(
                    &why.file(),
                    Reading::NotWritten { why: why.clone() },
                ))
            })
            .collect(),
        Err(_) => lines.iter().map(|_| None).collect(),
        Ok(plan) => {
            let file = plan.file.clone();
            plan.lines
                .into_iter()
                .map(|one| match one {
                    Ok(planned) => Some(planned.readers),
                    Err(Refused::WouldSilence { .. }) => {
                        Some(Readers::unread(&file, Reading::Blocked))
                    }
                    Err(Refused::Elsewhere { file }) => Some(Readers::unread(
                        &file,
                        Reading::Shadowed { by: file.clone() },
                    )),
                    Err(Refused::Unjudged(why)) => {
                        Some(Readers::unread(&file, Reading::Unjudged { why }))
                    }
                    Err(Refused::Unwritable(why)) => {
                        Some(Readers::unread(&why.file(), Reading::NotWritten { why }))
                    }
                    Err(_) => None,
                })
                .collect()
        }
    }
}

/// Writes `line` into the context file the runtime loads in `root` (or a
/// new `AGENTS.md` when it loads none): replaced by name, never written
/// through it (but for the one link Sub Rosa writes through), never when
/// the file has another name, ends inside a block, would be blocked whole
/// by the runtime, when the runtime cannot be asked, or, unless `beside`,
/// when the section holds a line that only looks like it. Fifth pass, B3:
/// before it writes, the folder's files are read again; when they are not
/// what the runtime judged, the runtime is asked again, once, and nothing
/// is ever written over a change.
pub fn append(
    root: &Path,
    line: &str,
    runtime: super::runtime_judge::Asked<'_>,
    beside: bool,
) -> Result<Appended, Refused> {
    let mut changed = FILE.to_string();
    for _ in 0..2 {
        let plan = plan(root, &[line.to_string()], runtime, beside)?;
        let seen = plan.seen;
        let planned = plan
            .lines
            .into_iter()
            .next()
            .ok_or_else(|| Refused::Other("nothing planned".into()))??;
        if planned.insert.already {
            return Ok(Appended {
                already: true,
                readers: planned.readers,
            });
        }
        let folder = Root::open(root)
            .map_err(|error| Refused::Other(format!("the project cannot be opened: {error}")))?;
        let file = planned.readers.file.clone();
        if files_of(&folder) != seen {
            changed = file;
            continue;
        }
        folder
            .write_file(&file, planned.insert.text.as_bytes(), Mode::Keep)
            .map_err(|refusal| Refused::Other(format!("{file} is not written: {refusal}")))?;
        return Ok(Appended {
            already: false,
            readers: planned.readers,
        });
    }
    Err(Refused::Changed { file: changed })
}

/// What one plan saw: the file the runtime loads (`target`, the name Sub
/// Rosa writes for it `writes`), its text, and the runtime's verdict.
struct Seen<'a> {
    root: &'a Path,
    target: &'a str,
    writes: &'a str,
    current: &'a str,
    verdict: &'a super::runtime_judge::Verdict,
    beside: bool,
}

impl Seen<'_> {
    /// Where one line goes, given its insert in the target and its probe.
    fn decide(
        &self,
        made: &Result<Insert, Unclosed>,
        probe: Option<usize>,
    ) -> Result<Planned, Refused> {
        use super::runtime_judge;
        let (target, writes) = (self.target, self.writes);
        let Ok(made) = made.clone() else {
            return Err(Refused::Unclosed);
        };
        // The app's port of the scanner: a first filter, which may only
        // refuse (fourth pass, M1).
        let found = super::context_scan::findings(&made.text);
        if !found.is_empty() {
            return Err(Refused::WouldSilence {
                findings: found,
                already: !super::context_scan::findings(self.current).is_empty(),
            });
        }
        let Some(after) = probe.and_then(|at| self.verdict.after.get(at)) else {
            return Err(Refused::Unjudged(runtime_judge::Unjudged::failed(
                "no verdict for the file",
            )));
        };
        if after.blocked {
            return Err(Refused::WouldSilence {
                findings: after.message.iter().cloned().collect(),
                already: false,
            });
        }
        if after.file.as_deref() != Some(target) {
            return Err(Refused::Unjudged(runtime_judge::Unjudged::failed(format!(
                "the runtime would load {:?}, not {target}",
                after.file
            ))));
        }
        if !made.already && !self.beside {
            if let Some(existing) = &made.resembles {
                return Err(Refused::Resembles {
                    file: writes.to_string(),
                    existing: existing.clone(),
                });
            }
        }
        let readers = Readers {
            file: writes.to_string(),
            runtime: if after.reads_line {
                Reading::Yes
            } else {
                Reading::Cut
            },
            engines: engines_reading(self.root, writes, made.line_end),
            resembles: if made.already {
                None
            } else {
                made.resembles.clone()
            },
            jailed: jailed_here(),
        };
        Ok(Planned {
            insert: made,
            readers,
        })
    }
}
