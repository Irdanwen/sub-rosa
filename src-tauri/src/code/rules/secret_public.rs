//! The values of a served secret file that the project already makes
//! readable (lot C3.5, seventh and eighth passes, ADR-0126 addenda of
//! 2026-11-11 and 2026-11-12). A value a model reading the project already
//! reads protects nothing when kept, and would refuse every request that
//! names the project.
//!
//! What counts (D7-1): a value found as a whole WORD (the character before
//! and the one after are neither a letter, a digit nor `_`) in a file of
//! the project that is not a secret file. A value of a field not named as a
//! secret is left out on that alone. A value of a field named as a secret
//! (or of a secret's position, a password) is left out only where the same
//! line names its key too (without case): a `.env.example` that carries
//! the same value under the same name. A secret's position with no key
//! name is never left out.
//!
//! Where it is searched:
//! - in a repository, git's index (`git grep --cached -F -w`), not the
//!   working tree: a file changed but not committed does not count; the
//!   values go to git on its standard input, never in its arguments (the
//!   process list shows those); the tracked secret files are left out of
//!   the search (never read; past 1,000 of them, nothing is searched);
//! - outside git, the files `rg` reads by default (hidden files and the
//!   project's ignore files left out), secret files left out, each read by
//!   the confined reader; never the home folder itself or the root (D7-2).
//!
//! Bounded: one deadline for the whole search, and git's output stops at a
//! fixed size (D7-6). What is found before a bound is left out; everything
//! else is kept. When nothing can be said (git refuses, a time out before
//! anything, the home folder), every value is kept. The log says how many
//! values were left out, by kind of field, never which.

use std::path::Path;
use std::time::{Duration, Instant};

use super::secret_formats::{Extraction, Origin};

/// How long the whole search may take.
pub const SEARCH_LIMIT: Duration = Duration::from_secs(5);
/// How much of git's output is read.
pub const OUTPUT_LIMIT: usize = 8 * 1024 * 1024;
/// Outside git: at most this many files, this many bytes in all, and this
/// many bytes of one file.
const WALK_FILES: usize = 20_000;
const WALK_BYTES: usize = 64 * 1024 * 1024;
const FILE_BYTES: u64 = 1024 * 1024;
/// Past this many tracked secret files, git's arguments would overflow:
/// nothing is searched.
const MAX_EXCLUDED: usize = 1_000;

/// How many values the rule left out, by kind of field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    pub named: usize,
    pub unnamed: usize,
}

/// The lines of the project that hold one of `values`, from the index in a
/// repository, from the files `rg` reads outside one; `Err` when nothing
/// can be said.
pub(crate) fn project_lines(file: &Path, values: &[&str]) -> Result<Vec<String>, ()> {
    let deadline = Instant::now() + SEARCH_LIMIT;
    let folder = file
        .parent()
        .filter(|folder| folder.is_absolute())
        .ok_or(())?;
    if values.is_empty() {
        return Ok(Vec::new());
    }
    match git_lines(folder, values, deadline) {
        Search::Lines(lines) => Ok(lines),
        Search::NotARepository => walked_lines(folder, values, deadline),
        Search::Unknown => Err(()),
    }
}

enum Search {
    Lines(Vec<String>),
    NotARepository,
    Unknown,
}

#[cfg(desktop)]
fn git_lines(folder: &Path, values: &[&str], deadline: Instant) -> Search {
    let left = || deadline.saturating_duration_since(Instant::now());
    let run = |args: &[&str], input: Option<&[u8]>, cap: Option<usize>| {
        crate::hermes_bridge::jailed_git::run_within_capped(folder, args, input, left(), cap)
    };
    let Ok(listed) = run(
        &["ls-files", "-z", "--cached", "--full-name", "--", ":/"],
        None,
        None,
    ) else {
        return Search::Unknown;
    };
    if !listed.status.success() {
        let said = String::from_utf8_lossy(&listed.stderr).to_lowercase();
        return if said.contains("not a git repository") {
            Search::NotARepository
        } else {
            Search::Unknown
        };
    }
    let excluded: Vec<String> = listed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .filter(|name| super::secret_names::is_secret_path(Path::new(name)))
        .map(|name| format!(":(top,exclude,literal){name}"))
        .collect();
    if excluded.len() > MAX_EXCLUDED {
        return Search::Unknown;
    }
    let mut args = vec![
        "grep", "--cached", "-F", "-w", "-I", "-h", "-f", "-", "--", ":/",
    ];
    args.extend(excluded.iter().map(String::as_str));
    let input = values.join("\n") + "\n";
    let Ok(found) = run(&args, Some(input.as_bytes()), Some(OUTPUT_LIMIT)) else {
        return Search::Unknown;
    };
    let truncated = found.stdout.len() >= OUTPUT_LIMIT;
    // 0: found; 1: nothing found; cut by the bound: what was read so far.
    match found.status.code() {
        Some(0 | 1) => {}
        _ if truncated => {}
        _ => return Search::Unknown,
    }
    let text = String::from_utf8_lossy(&found.stdout);
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    // The last line, cut by the bound or empty: never read.
    lines.pop();
    Search::Lines(lines)
}

#[cfg(not(desktop))]
fn git_lines(_folder: &Path, _values: &[&str], _deadline: Instant) -> Search {
    Search::Unknown
}

/// Outside git: the lines holding a value, among the files `rg` reads by
/// default, secret files left out, read by the confined reader, within the
/// deadline and the budgets. Never the home folder or the root.
#[cfg(desktop)]
fn walked_lines(folder: &Path, values: &[&str], deadline: Instant) -> Result<Vec<String>, ()> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if folder.parent().is_none() || home.as_deref() == Some(folder) {
        return Err(());
    }
    let (mut files, mut bytes) = (0usize, 0usize);
    let mut lines = Vec::new();
    for found in ignore::WalkBuilder::new(folder)
        .add_custom_ignore_filename(".rgignore")
        .build()
        .flatten()
    {
        if Instant::now() >= deadline || files >= WALK_FILES || bytes >= WALK_BYTES {
            break;
        }
        if !found.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(relative) = found.path().strip_prefix(folder) else {
            continue;
        };
        // A secret file judged by its whole path too: `config` alone is no
        // secret, `.kube/config` is (the served file itself among them).
        if super::secret_names::is_secret_path(relative)
            || super::secret_names::is_secret_path(found.path())
        {
            continue;
        }
        let Ok((read, _)) = crate::confined_read::read_prefix_beneath(folder, relative, FILE_BYTES)
        else {
            continue;
        };
        files += 1;
        bytes += read.len();
        if read.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&read);
        lines.extend(
            text.lines()
                .filter(|line| values.iter().any(|value| whole_word(line, value)))
                .map(str::to_string),
        );
    }
    Ok(lines)
}

#[cfg(not(desktop))]
fn walked_lines(_folder: &Path, _values: &[&str], _deadline: Instant) -> Result<Vec<String>, ()> {
    Err(())
}

/// Whether `value` stands in `line` as a whole word: the character before
/// and the one after are neither a letter, a digit nor `_`.
pub(crate) fn whole_word(line: &str, value: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    line.match_indices(value).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + value.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// Whether the project's `lines` make the value of `origin` readable: as
/// a whole word, and, for a named field's value, on a line that names one
/// of its keys.
fn readable(lines: &[String], value: &str, origin: &Origin) -> bool {
    if origin.named && origin.keys.is_empty() {
        return false;
    }
    let keys: Vec<String> = origin.keys.iter().map(|key| key.to_lowercase()).collect();
    lines.iter().any(|line| {
        whole_word(line, value)
            && (!origin.named || {
                let lower = line.to_lowercase();
                keys.iter().any(|key| lower.contains(key.as_str()))
            })
    })
}

/// The values of `extraction` without those the project already makes
/// readable, and how many were left out; all of them when nothing can be
/// said. The log says the counts, never the values.
#[must_use]
pub fn not_readable(file: &Path, extraction: Extraction) -> (Vec<String>, Dropped) {
    let mut dropped = Dropped::default();
    let wanted: Vec<&str> = extraction
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.is_empty() && !value.contains('\n'))
        .collect();
    let lines = match project_lines(file, &wanted) {
        Ok(lines) => lines,
        Err(()) => {
            tracing::info!(
                "code rules: the project could not be searched for the values of a secret file; every value is kept"
            );
            return (extraction.values, dropped);
        }
    };
    let mut kept = Vec::new();
    for (at, value) in extraction.values.into_iter().enumerate() {
        let origin = extraction.origins.get(at).cloned().unwrap_or_default();
        if readable(&lines, &value, &origin) {
            if origin.named {
                dropped.named += 1;
            } else {
                dropped.unnamed += 1;
            }
        } else {
            kept.push(value);
        }
    }
    if dropped != Dropped::default() {
        tracing::info!(
            named = dropped.named,
            unnamed = dropped.unnamed,
            "code rules: values of a secret file already readable in the project were not kept"
        );
    }
    (kept, dropped)
}

#[cfg(test)]
#[path = "secret_public_tests.rs"]
mod tests;
