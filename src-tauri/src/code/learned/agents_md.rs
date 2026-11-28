//! An accepted instruction, written into the project's `AGENTS.md` (lot
//! C8.5, ADR-0145): the file every engine already reads, and the change
//! the person reviews and commits like any other.
//!
//! The file is in the working folder, which the agent can write: it is
//! read and written through the confined root (`code::confined`), never
//! through a link. A link, a folder, a file too large or a file with more
//! than one name (a hard link, read on its descriptor) at that name is
//! refused, and nothing is written. The line is the app's own sentence
//! (`super::line`), never the model's. The rule goes, as one bullet, at the
//! end of the section [`HEADING`] (made at the end of the file when it is
//! not there); a rule the section already holds is not written twice.

use std::path::Path;

use crate::code::confined::{Kind, Mode, Root};

/// The file.
pub const FILE: &str = "AGENTS.md";
/// The section the accepted rules go in.
pub const HEADING: &str = "## Rules learned from review";
/// The largest `AGENTS.md` Sub Rosa rewrites.
pub const MAX_BYTES: u64 = 256 * 1024;

/// `text` with the bullet `- {rule}` at the end of [`HEADING`]'s section.
#[must_use]
pub fn with_rule(text: &str, rule: &str) -> String {
    let bullet = format!("- {}", rule.trim());
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|line| line.trim_end() == HEADING) else {
        let mut out = text.trim_end_matches('\n').to_string();
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(HEADING);
        out.push_str("\n\n");
        out.push_str(&bullet);
        out.push('\n');
        return out;
    };
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.starts_with("# ") || line.starts_with("## "))
        .map_or(lines.len(), |offset| start + 1 + offset);
    if lines[start + 1..end]
        .iter()
        .any(|line| super::normal(line.trim_start_matches("- ")) == super::normal(rule))
    {
        return text.to_string();
    }
    // After the section's last line that is not blank.
    let mut at = end;
    while at > start + 1 && lines[at - 1].trim().is_empty() {
        at -= 1;
    }
    let mut out: Vec<String> = lines[..at].iter().map(|line| (*line).to_string()).collect();
    if at == start + 1 {
        out.push(String::new());
    }
    out.push(bullet);
    if end < lines.len() {
        out.push(String::new());
    }
    out.extend(lines[end..].iter().map(|line| (*line).to_string()));
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// Why `AGENTS.md` was not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The file has more than one name (a hard link, read on the file's own
    /// descriptor): its text may be another file's, so it is neither read
    /// nor written (lot C8.5, second pass, B4).
    SharedName,
    Other(String),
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
/// through it, and never when the file has another name.
pub fn append(root: &Path, line: &str) -> Result<(), Refused> {
    let folder = Root::open(root)
        .map_err(|error| Refused::Other(format!("the project cannot be opened: {error}")))?;
    let current = current(&folder)?;
    let next = with_rule(&current, line);
    if next == current {
        return Ok(());
    }
    folder
        .write_file(FILE, next.as_bytes(), Mode::Keep)
        .map_err(|refusal| Refused::Other(format!("{FILE} is not written: {refusal}")))
}
