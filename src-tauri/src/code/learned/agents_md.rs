//! An accepted instruction, written into the project's `AGENTS.md` (lot
//! C8.5, ADR-0145): the file every engine already reads, and the change
//! the person reviews and commits like any other.
//!
//! The file is in the working folder, which the agent can write: it is
//! read and written through the confined root (`code::confined`), never
//! through a link. A link, a folder or a file too large at that name is
//! refused, and nothing is written. The rule goes, as one bullet, at the
//! end of the section [`HEADING`] (made at the end of the file when it is
//! not there); a rule the section already holds is not written twice.

use std::path::Path;

use crate::code::confined::{Mode, Read, Root};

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

/// Writes `rule` into `root`'s `AGENTS.md`.
pub fn append(root: &Path, rule: &str) -> Result<(), String> {
    let folder =
        Root::open(root).map_err(|error| format!("the project cannot be opened: {error}"))?;
    let current = match folder.read_file(FILE, MAX_BYTES) {
        Ok(Read::Missing) => String::new(),
        Ok(Read::Bytes(bytes)) => String::from_utf8(bytes)
            .map_err(|_| format!("{FILE} is not text, so Sub Rosa does not write it"))?,
        Ok(Read::TooLarge) => return Err(format!("{FILE} is too large to rewrite")),
        Ok(Read::NotAFile) => return Err(format!("{FILE} is not a regular file")),
        Err(refusal) => return Err(format!("{FILE} is not written: {refusal}")),
    };
    let next = with_rule(&current, rule);
    if next == current {
        return Ok(());
    }
    folder
        .write_file(FILE, next.as_bytes(), Mode::Keep)
        .map_err(|refusal| format!("{FILE} is not written: {refusal}"))
}
