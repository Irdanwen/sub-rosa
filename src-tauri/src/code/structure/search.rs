//! Structural search and rewrite (lot C1.5): ast-grep patterns over the
//! working folder's source files.
//!
//! Every byte read or written goes through the folder's descriptors
//! (`walk::Folder`, `code::confined`). One request walks a folder at a
//! time, and a request's walk and parses share one deadline.
//!
//! A rewrite is never written when it is asked for. It is computed, kept in
//! memory under an id with what it would write and a digest of what it
//! read (64 MiB at most across every preview kept), and shown as a diff;
//! [`apply`] writes it later, and only from inside the step of the
//! `structural_rewrite_apply` call that asked for that rewrite by its id
//! (the timeline's open window for that call, under the run's lock, so a
//! rewind waits): the step records it, and the change review shows it like
//! any other edit.
//!
//! All or nothing, as far as a running process can promise it: every
//! replacement is first written beside its file, then every file is read
//! again and compared with the preview, then the replacements are renamed
//! into place one by one; a rename that fails puts back the files already
//! renamed. Only a crash between two renames leaves part of the rewrite
//! applied.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use ast_grep_core::matcher::Pattern;
use ast_grep_core::meta_var::MetaVariable;
use ast_grep_core::replacer::TemplateFix;
use ast_grep_core::tree_sitter::LanguageExt as _;
use serde::Serialize;
use serde_json::{json, Value};

use super::lang::{self, Lang};
use super::parse::first_error;
use super::walk::{self, Deadline, Folder};
use crate::domain::types::AppError;

/// Most matches a search returns, whatever was asked.
pub const MAX_MATCHES: usize = 200;
const DEFAULT_MATCHES: usize = 50;
/// Lines and characters of a match's text shown.
const MAX_MATCH_LINES: usize = 12;
const MAX_MATCH_CHARS: usize = 1_200;
const MAX_VARIABLE_CHARS: usize = 240;
/// Characters of diff a preview shows; the files list is always complete.
const MAX_DIFF_CHARS: usize = 60_000;
/// Most files one rewrite may change.
const MAX_REWRITE_FILES: usize = 500;
/// How long a preview can be applied, and how many are kept.
const PENDING_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_PENDING: usize = 16;
/// Most content kept for previews waiting to be applied, all together.
pub const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// An error for the agent, relayed by the MCP server and never shown on
/// screen. Its `code_structure_*` code keeps it out of the screen catalog
/// (`scripts/i18n/rust-sentences.mjs`, the agent-only exemption).
pub fn bad(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::new(code, message.into())
}

fn language(name: &str) -> Result<Lang, AppError> {
    Lang::from_name(name).ok_or_else(|| {
        bad(
            "code_structure_language",
            format!(
                "Unknown language \"{name}\". Known: {}.",
                lang::known_names()
            ),
        )
    })
}

/// The pattern compiled for each grammar of the language's family.
fn patterns(lang: Lang, pattern: &str) -> Result<Vec<(Lang, Pattern)>, AppError> {
    if pattern.trim().is_empty() {
        return Err(bad("code_structure_pattern", "The pattern is empty."));
    }
    lang.family()
        .iter()
        .map(|&grammar| {
            Pattern::try_new(pattern, grammar.support())
                .map(|compiled| (grammar, compiled))
                .map_err(|error| {
                    bad(
                        "code_structure_pattern",
                        format!(
                            "The pattern is not valid {}: {error}. Write it as code of that language, with $NAME for one node and $$$NAME for several.",
                            grammar.name()
                        ),
                    )
                })
        })
        .collect()
}

fn clip(text: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out: String = text
        .lines()
        .take(max_lines)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(max_chars)
        .collect();
    if out.len() < text.trim_end().len() {
        out.push_str(" ...");
    }
    out
}

#[derive(Serialize)]
struct Match {
    file: String,
    start_line: usize,
    end_line: usize,
    text: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    variables: BTreeMap<String, String>,
}

fn variables<D: ast_grep_core::Doc>(
    found: &ast_grep_core::NodeMatch<'_, D>,
    source: &str,
) -> BTreeMap<String, String> {
    let env = found.get_env();
    let mut out = BTreeMap::new();
    for variable in env.get_matched_variables() {
        let (name, text) = match variable {
            MetaVariable::Capture(name, _) => {
                let Some(node) = env.get_match(&name) else {
                    continue;
                };
                let text = node.text().into_owned();
                (format!("${name}"), text)
            }
            MetaVariable::MultiCapture(name) => {
                let nodes = env.get_multiple_matches(&name);
                let text = match (nodes.first(), nodes.last()) {
                    (Some(first), Some(last)) => source
                        .get(first.range().start..last.range().end)
                        .unwrap_or_default()
                        .to_string(),
                    _ => String::new(),
                };
                (format!("$$${name}"), text)
            }
            _ => continue,
        };
        out.insert(name, clip(&text, 4, MAX_VARIABLE_CHARS));
    }
    out
}

/// Whether a file can hold the pattern at all: its longest literal piece.
fn may_match(source: &str, pattern: &Pattern) -> bool {
    let fixed = pattern.fixed_string();
    fixed.is_empty() || source.contains(fixed.as_ref())
}

/// The folders a walking request runs in right now.
static BUSY: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn busy() -> std::sync::MutexGuard<'static, HashSet<PathBuf>> {
    BUSY.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One walking request at a time in a folder; dropped, it lets the next in.
pub struct OneAtATime(PathBuf);

impl Drop for OneAtATime {
    fn drop(&mut self) {
        busy().remove(&self.0);
    }
}

/// Claims `folder` for one walking request, or says another one runs.
pub fn one_at_a_time(folder: &Path) -> Result<OneAtATime, AppError> {
    if busy().insert(folder.to_path_buf()) {
        Ok(OneAtATime(folder.to_path_buf()))
    } else {
        Err(bad(
            "code_structure_busy",
            "Another structural search is running in this folder. Send this one again when it has answered.",
        ))
    }
}

/// `structural_search`: the matches of `pattern` in the folder's files of
/// `language`, capped, within `deadline`.
pub fn search(
    folder: &Folder,
    pattern: &str,
    language_name: &str,
    path_glob: Option<&str>,
    max: Option<usize>,
    deadline: Deadline,
) -> Result<Value, AppError> {
    let lang = language(language_name)?;
    let compiled = patterns(lang, pattern)?;
    let glob = walk::glob(path_glob)?;
    let max = max.unwrap_or(DEFAULT_MATCHES).clamp(1, MAX_MATCHES);
    let _one = one_at_a_time(folder.path())?;
    let listing = folder.files(lang.family(), glob.as_ref(), deadline);
    let mut matches = Vec::new();
    let mut files_matched = 0usize;
    let mut capped = false;
    let mut timed_out = listing.truncated;
    'files: for entry in &listing.files {
        if deadline.passed() {
            timed_out = true;
            break;
        }
        let Ok(Some(source)) = folder.read(&entry.relative) else {
            continue;
        };
        let Some((_, pattern)) = compiled.iter().find(|(g, _)| *g == entry.lang) else {
            continue;
        };
        if !may_match(&source, pattern) {
            continue;
        }
        let grep = entry.lang.support().ast_grep(&source);
        let mut any = false;
        for found in grep.root().find_all(pattern) {
            if matches.len() >= max {
                capped = true;
                break 'files;
            }
            any = true;
            let node = found.get_node();
            matches.push(Match {
                file: entry.relative.to_string_lossy().into_owned(),
                start_line: node.start_pos().line() + 1,
                end_line: node.end_pos().line() + 1,
                text: clip(&node.text(), MAX_MATCH_LINES, MAX_MATCH_CHARS),
                variables: variables(&found, &source),
            });
        }
        files_matched += usize::from(any);
    }
    Ok(json!({
        "language": lang.name(),
        "matches": matches,
        "files_searched": listing.files.len(),
        "files_matched": files_matched,
        "capped": capped,
        "truncated_walk": timed_out,
    }))
}

/// A file a rewrite would change: what it read, and what it would write.
struct Planned {
    relative: PathBuf,
    before_digest: [u8; 32],
    after: String,
}

struct Pending {
    root: PathBuf,
    files: Vec<Planned>,
    broken: Vec<String>,
    at: Instant,
}

impl Pending {
    fn kept_bytes(&self) -> usize {
        self.files.iter().map(|file| file.after.len()).sum()
    }
}

static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn pending() -> std::sync::MutexGuard<'static, HashMap<String, Pending>> {
    PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
thread_local! {
    /// Tests only: the cap on content kept for previews.
    pub(super) static KEPT_CAP: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_KEPT_BYTES) };
}

fn kept_cap() -> usize {
    #[cfg(test)]
    {
        KEPT_CAP.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_KEPT_BYTES
    }
}

fn too_much_kept() -> AppError {
    bad(
        "code_structure_too_large",
        format!(
            "Rewrites waiting to be applied would hold more than {} MiB of files. Narrow this one with path_glob, or apply the earlier ones first.",
            MAX_KEPT_BYTES / (1024 * 1024)
        ),
    )
}

fn digest(text: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(text).into()
}

/// The source with the edits applied, from the last to the first.
fn apply_edits(source: &str, mut edits: Vec<ast_grep_core::source::Edit<String>>) -> String {
    edits.sort_by_key(|edit| edit.position);
    let mut bytes = source.as_bytes().to_vec();
    let mut floor = usize::MAX;
    for edit in edits.into_iter().rev() {
        let end = edit.position + edit.deleted_length;
        // Overlapping matches (nested ones are not rewritten again): keep
        // the earlier one's outer edit only.
        if end > floor || end > bytes.len() {
            continue;
        }
        bytes.splice(edit.position..end, edit.inserted_text);
        floor = edit.position;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `structural_rewrite`: computes the rewrite of every match of `pattern`
/// by `rewrite`, writes nothing, and returns an id to apply it with, the
/// diff, and the files it would change.
pub fn rewrite(
    folder: &Folder,
    pattern: &str,
    rewrite: &str,
    language_name: &str,
    path_glob: Option<&str>,
    deadline: Deadline,
) -> Result<Value, AppError> {
    let lang = language(language_name)?;
    let compiled = patterns(lang, pattern)?;
    let glob = walk::glob(path_glob)?;
    let _one = one_at_a_time(folder.path())?;
    let listing = folder.files(lang.family(), glob.as_ref(), deadline);
    if listing.truncated {
        return Err(bad(
            "code_structure_too_large",
            "The folder took too long to read for a rewrite to cover it. Narrow it with path_glob.",
        ));
    }
    let already: usize = {
        let mut pending = pending();
        pending.retain(|_, kept| kept.at.elapsed() < PENDING_TTL);
        pending.values().map(Pending::kept_bytes).sum()
    };
    let mut planned = Vec::new();
    let mut kept = 0usize;
    let mut broken = Vec::new();
    let mut diff = String::new();
    let mut diff_cut = false;
    let mut replacements = 0usize;
    for entry in &listing.files {
        if deadline.passed() {
            return Err(bad(
                "code_structure_too_large",
                "The rewrite took too long to compute. Narrow it with path_glob.",
            ));
        }
        let Ok(Some(source)) = folder.read(&entry.relative) else {
            continue;
        };
        let Some((grammar, pattern)) = compiled.iter().find(|(g, _)| *g == entry.lang) else {
            continue;
        };
        if !may_match(&source, pattern) {
            continue;
        }
        let support = grammar.support();
        let Ok(fixer) = TemplateFix::try_new(rewrite, &support);
        let grep = support.ast_grep(&source);
        let edits = grep.root().replace_all(pattern, &fixer);
        if edits.is_empty() {
            continue;
        }
        replacements += edits.len();
        let after = apply_edits(&source, edits);
        if after == source {
            continue;
        }
        if planned.len() >= MAX_REWRITE_FILES {
            return Err(bad(
                "code_structure_too_large",
                format!("The rewrite would change more than {MAX_REWRITE_FILES} files. Narrow it with path_glob."),
            ));
        }
        kept += after.len();
        if already + kept > kept_cap() {
            return Err(too_much_kept());
        }
        let name = entry.relative.to_string_lossy().into_owned();
        if first_error(entry.lang, &after).is_some() && first_error(entry.lang, &source).is_none() {
            broken.push(name.clone());
        }
        if !diff_cut {
            let mut options = diffy::DiffOptions::new();
            options
                .set_original_filename(format!("a/{name}"))
                .set_modified_filename(format!("b/{name}"));
            diff.push_str(&options.create_patch(&source, &after).to_string());
            if diff.chars().count() > MAX_DIFF_CHARS {
                diff = diff.chars().take(MAX_DIFF_CHARS).collect();
                diff.push_str("\n[diff cut here; every file is listed in `files`]\n");
                diff_cut = true;
            }
        }
        planned.push(Planned {
            relative: entry.relative.clone(),
            before_digest: digest(source.as_bytes()),
            after,
        });
    }
    let files: Vec<String> = planned
        .iter()
        .map(|file| file.relative.to_string_lossy().into_owned())
        .collect();
    if planned.is_empty() {
        return Ok(json!({
            "id": null,
            "files": files,
            "replacements": 0,
            "diff": "",
            "note": "No match: nothing to rewrite.",
        }));
    }
    let id = format!("rw_{}", uuid::Uuid::new_v4().simple());
    {
        let mut pending = pending();
        while pending.len() >= MAX_PENDING {
            let Some(oldest) = pending
                .iter()
                .min_by_key(|(_, kept)| kept.at)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            pending.remove(&oldest);
        }
        // Another preview may have been kept meanwhile.
        if pending.values().map(Pending::kept_bytes).sum::<usize>() + kept > kept_cap() {
            return Err(too_much_kept());
        }
        pending.insert(
            id.clone(),
            Pending {
                root: folder.path().to_path_buf(),
                files: planned,
                broken: broken.clone(),
                at: Instant::now(),
            },
        );
    }
    Ok(json!({
        "id": id,
        "files": files,
        "replacements": replacements,
        "diff": diff,
        "breaks_parse": broken,
        "note": if broken.is_empty() {
            "Nothing is written yet. Apply it with structural_rewrite_apply and this id."
        } else {
            "Nothing is written. Some files would stop parsing (breaks_parse): adjust the rewrite; this one cannot be applied."
        },
    }))
}

/// `structural_rewrite_apply`: writes a rewrite computed earlier in the same
/// folder, all its files or none, from inside the open step of the
/// `structural_rewrite_apply` call that asked for this very rewrite (its
/// window, opened by the call's beginning in a session a code run follows,
/// and taken here: a window serves one apply). Without that window (no
/// run, a session outside Code mode, a plan run, another call's window),
/// refused, and the preview is kept.
pub fn apply(folder: &Folder, id: &str) -> Result<Value, AppError> {
    let taken = {
        let mut pending = pending();
        match pending.get(id) {
            Some(kept) if kept.root == folder.path() && kept.at.elapsed() < PENDING_TTL => {
                if !kept.broken.is_empty() {
                    return Err(bad(
                        "code_structure_breaks_parse",
                        format!(
                            "This rewrite would stop {} from parsing; it cannot be applied. Adjust the rewrite and preview it again.",
                            kept.broken.join(", ")
                        ),
                    ));
                }
                pending.remove(id)
            }
            _ => None,
        }
    };
    let Some(taken) = taken else {
        return Err(bad(
            "code_structure_unknown_rewrite",
            "No rewrite with that id is waiting in this folder (they last 30 minutes). Run structural_rewrite again.",
        ));
    };
    let outcome = super::take_apply(id)
        .filter(|window| {
            window
                .run
                .folder()
                .canonicalize()
                .is_ok_and(|canonical| canonical == folder.path())
        })
        .and_then(|window| {
            window
                .run
                .while_call_open(&window.call_id, || write_all(folder, &taken.files))
        });
    match outcome {
        Some(result) => result,
        None => {
            pending().insert(id.to_string(), taken);
            Err(bad(
                "code_structure_not_followed",
                "A rewrite is applied only in Code mode, inside the step of its structural_rewrite_apply call, where the change is recorded and reviewed. Make the change with patch instead.",
            ))
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Tests only: the rename at this index fails.
    pub(super) static FAIL_RENAME_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// Writes every planned file through the folder's descriptors: all the
/// replacements beside their files first, then each file read again and
/// compared with the preview, then the renames; a rename that fails puts
/// back the files already renamed.
fn write_all(folder: &Folder, files: &[Planned]) -> Result<Value, AppError> {
    let root = folder.root();
    let failed = |name: &str, error: &dyn std::fmt::Display| {
        bad(
            "code_structure_write_failed",
            format!("{name} could not be written ({error}); nothing was written."),
        )
    };
    let mut staged = Vec::new();
    // One descriptor per folder the rewrite goes to, shared by its files.
    let mut stager = root.stager();
    for file in files {
        let name = Folder::name(&file.relative);
        let mode = root.mode(&name).ok().flatten().unwrap_or(0o644);
        let replacement = stager
            .stage(&name, file.after.as_bytes(), mode)
            .map_err(|error| failed(&name, &error))?;
        staged.push((name, mode, replacement));
    }
    // Compared just before the renames: what changed since the preview.
    let mut originals = Vec::new();
    let mut changed = Vec::new();
    for (file, (name, _, _)) in files.iter().zip(&staged) {
        let now = folder.read_bytes(&file.relative)?.unwrap_or_default();
        if digest(&now) == file.before_digest {
            originals.push(now);
        } else {
            changed.push(name.clone());
        }
    }
    if !changed.is_empty() {
        return Err(bad(
            "code_structure_stale",
            format!(
                "These files changed since the preview: {}. Nothing was written; run structural_rewrite again.",
                changed.join(", ")
            ),
        ));
    }
    // The file in place after a rename was staged at the original's mode, so
    // putting the original back keeps the mode it finds (`Mode::Keep`).
    let mut renamed: Vec<(String, Vec<u8>)> = Vec::new();
    for (index, ((name, _, replacement), original)) in staged.into_iter().zip(originals).enumerate()
    {
        #[cfg(test)]
        let result = if FAIL_RENAME_AT.with(std::cell::Cell::get) == index {
            replacement.discard();
            Err(std::io::Error::other("injected"))
        } else {
            replacement.commit()
        };
        #[cfg(not(test))]
        let result = {
            let _ = index;
            replacement.commit()
        };
        if let Err(error) = result {
            let mut lost = Vec::new();
            for (done, before) in renamed.iter().rev() {
                if root
                    .write_file(done, before, crate::code::confined::Mode::Keep)
                    .is_err()
                {
                    lost.push(done.clone());
                }
            }
            return Err(bad(
                "code_structure_write_failed",
                if lost.is_empty() {
                    format!("{name} could not be written ({error}); the files already written were put back, so nothing changed.")
                } else {
                    format!(
                        "{name} could not be written ({error}), and {} could not be put back as they were.",
                        lost.join(", ")
                    )
                },
            ));
        }
        renamed.push((name, original));
    }
    let names: Vec<String> = renamed.into_iter().map(|(name, _)| name).collect();
    Ok(json!({ "applied": true, "files": names }))
}
