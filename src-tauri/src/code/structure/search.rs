//! Structural search and rewrite (lot C1.5): ast-grep patterns over the
//! working folder's source files.
//!
//! A rewrite is never written when it is asked for. It is computed, kept in
//! memory under an id with the content of every file it read, and shown as
//! a diff; [`apply`] writes it later, only if no file changed in between,
//! only if every rewritten file still parses where it parsed before, and
//! only in a folder a code run follows (so the timeline records it as the
//! step of the call that applied it, and the review shows it like any other
//! edit).

use std::collections::{BTreeMap, HashMap};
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
use super::walk;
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

/// An error for the agent (the MCP server relays it), never shown on screen:
/// built here rather than with a literal `AppError::new`, which the screen
/// catalog collects (ADR-0047).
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

/// `structural_search`: the matches of `pattern` in the folder's files of
/// `language`, capped.
pub fn search(
    root: &Path,
    pattern: &str,
    language_name: &str,
    path_glob: Option<&str>,
    max: Option<usize>,
) -> Result<Value, AppError> {
    let lang = language(language_name)?;
    let compiled = patterns(lang, pattern)?;
    let glob = walk::glob(path_glob)?;
    let max = max.unwrap_or(DEFAULT_MATCHES).clamp(1, MAX_MATCHES);
    let listing = walk::files(root, lang.family(), glob.as_ref());
    let mut matches = Vec::new();
    let mut files_matched = 0usize;
    let mut capped = false;
    'files: for entry in &listing.files {
        let Ok(Some(source)) = walk::read(root, &entry.relative) else {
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
        "truncated_walk": listing.truncated,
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

static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn pending() -> std::sync::MutexGuard<'static, HashMap<String, Pending>> {
    PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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
    root: &Path,
    pattern: &str,
    rewrite: &str,
    language_name: &str,
    path_glob: Option<&str>,
) -> Result<Value, AppError> {
    let lang = language(language_name)?;
    let compiled = patterns(lang, pattern)?;
    let glob = walk::glob(path_glob)?;
    let listing = walk::files(root, lang.family(), glob.as_ref());
    let mut planned = Vec::new();
    let mut broken = Vec::new();
    let mut diff = String::new();
    let mut diff_cut = false;
    let mut replacements = 0usize;
    for entry in &listing.files {
        let Ok(Some(source)) = walk::read(root, &entry.relative) else {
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
            "truncated_walk": listing.truncated,
        }));
    }
    let id = format!("rw_{}", uuid::Uuid::new_v4().simple());
    {
        let mut pending = pending();
        pending.retain(|_, kept| kept.at.elapsed() < PENDING_TTL);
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
        pending.insert(
            id.clone(),
            Pending {
                root: root.to_path_buf(),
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
        "truncated_walk": listing.truncated,
    }))
}

/// `structural_rewrite_apply`: writes a rewrite computed earlier in the same
/// folder, all its files or none. `followed` says whether a code run follows
/// the folder (the caller checks the service's runs).
pub fn apply(root: &Path, id: &str, followed: bool) -> Result<Value, AppError> {
    if !followed {
        return Err(bad(
            "code_structure_not_followed",
            "A rewrite is applied only in Code mode, where the step is recorded and reviewed. Make the change with patch instead.",
        ));
    }
    let taken = {
        let mut pending = pending();
        match pending.get(id) {
            Some(kept) if kept.root == root && kept.at.elapsed() < PENDING_TTL => {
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
    let mut changed = Vec::new();
    for file in &taken.files {
        let now = walk::read(root, &file.relative)?.unwrap_or_default();
        if digest(now.as_bytes()) != file.before_digest {
            changed.push(file.relative.to_string_lossy().into_owned());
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
    let mut written = Vec::new();
    for file in &taken.files {
        write_in_folder(root, &file.relative, file.after.as_bytes()).map_err(|error| {
            bad(
                "code_structure_write_failed",
                format!(
                    "{} could not be written ({error}); already written: {}.",
                    file.relative.display(),
                    if written.is_empty() {
                        "none".to_string()
                    } else {
                        written.join(", ")
                    }
                ),
            )
        })?;
        written.push(file.relative.to_string_lossy().into_owned());
    }
    Ok(json!({ "applied": true, "files": written }))
}

/// The one place the structural tools write the working folder: an existing
/// file of `root` (canonical) replaced by `contents`, through a new file
/// beside it and a rename, keeping its permissions. The path is checked
/// again here (plain components, no `.git`, no link at any level, inside
/// the folder).
///
/// It writes by path. When the descriptor-confined writer of the timeline
/// (`code::confined`, openat with `O_NOFOLLOW`) is merged, this function is
/// the one to point at it: a link swapped in between the check and the
/// rename is the race that writer closes.
pub(super) fn write_in_folder(
    root: &Path,
    relative: &Path,
    contents: &[u8],
) -> std::io::Result<()> {
    let denied = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "outside the folder");
    let path = walk::resolve(root, relative).map_err(|_| denied())?;
    let meta = std::fs::symlink_metadata(&path)?;
    if !meta.file_type().is_file() {
        return Err(denied());
    }
    let parent = path.parent().ok_or_else(denied)?;
    let name = path.file_name().ok_or_else(denied)?.to_string_lossy();
    let temp = parent.join(format!(".{name}.subrosa-{}", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options
            .mode(meta.permissions().mode() & 0o7777)
            .custom_flags(libc::O_NOFOLLOW);
    }
    let result = (|| {
        let mut file = options.open(&temp)?;
        std::io::Write::write_all(&mut file, contents)?;
        file.sync_all()?;
        std::fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
