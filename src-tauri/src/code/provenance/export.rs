//! The journal leaves the device as a git note (ADR-0131, "Export").
//!
//! At a commit, the run's journal is closed by a `commit` checkpoint (the
//! commit, the parent its diff is taken from, the run's folder in the
//! repository, the files changed before the run), and the whole journal,
//! from seq 1 to that checkpoint, is written as the commit's note under
//! `refs/notes/subrosa-provenance`. Nothing secret is in it by
//! construction (hashes, folder-relative names the mirror's rule admits,
//! model and tool words), and the text is checked once more before it is
//! written: no token the diagnostics' redaction would take, no absolute
//! path of the folder or the home. A note that fails that check is not
//! written.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;
use sqlx_sqlite::SqlitePool;

use super::format::{self, Line, NOTES_REF};
use super::journal::{self, Seal};
use super::key::DeviceKey;
use super::verify::{Change, CommitFacts};
use crate::code::git_panel::git::Repo;
use crate::domain::types::AppError;

fn failed(message: impl Into<String>) -> AppError {
    AppError::new("code_provenance_failed", message)
}

/// A commit name as git takes it on a command line: never an option.
fn plain_rev(rev: &str) -> Result<&str, AppError> {
    if rev.is_empty() || rev.starts_with('-') || rev.contains(['\0', '\n', ' ']) {
        return Err(failed("Name a commit (a hash, a branch or HEAD)."));
    }
    Ok(rev)
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// The full name of `rev`'s commit.
pub fn resolve(repo: &Repo, rev: &str) -> Result<String, AppError> {
    let spec = format!("{}^{{commit}}", plain_rev(rev)?);
    let name = text(repo.read(&[
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &spec,
    ])?);
    if !format::is_oid(&name) {
        return Err(failed("git did not name that commit."));
    }
    Ok(name)
}

/// An object name a git command may be given: exactly 40 or 64 lowercase
/// hex digits, refused before git runs otherwise (a note's names are data,
/// and `--output=…` or `-c core.pager=…` must never reach git).
fn object(name: &str) -> Result<&str, AppError> {
    if format::is_oid(name) {
        Ok(name)
    } else {
        Err(AppError::new(
            "code_provenance_not_an_object",
            "That is not a commit's object name, so git was not asked.",
        ))
    }
}

/// The first parent of `commit`, `None` for a root commit.
pub fn first_parent(repo: &Repo, commit: &str) -> Result<Option<String>, AppError> {
    let commit = object(commit)?;
    let listed = text(repo.read(&[
        "rev-list",
        "--parents",
        "-n",
        "1",
        "--end-of-options",
        commit,
    ])?);
    Ok(listed
        .split(' ')
        .nth(1)
        .map(str::to_string)
        .filter(|p| format::is_oid(p)))
}

/// The arguments of the diff from `base` to `commit`: object names only,
/// after `--end-of-options`.
pub fn facts_args<'a>(commit: &'a str, base: Option<&'a str>) -> Result<Vec<&'a str>, AppError> {
    let commit = object(commit)?;
    let base = base.map(object).transpose()?;
    let mut args = vec![
        "diff-tree",
        "-r",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--raw",
    ];
    match base {
        Some(base) => args.extend(["--end-of-options", base, commit]),
        None => args.extend(["--root", "--end-of-options", commit]),
    }
    Ok(args)
}

/// What git says the diff from `base` to `commit` changes.
pub fn facts(repo: &Repo, commit: &str, base: Option<&str>) -> Result<CommitFacts, AppError> {
    let args = facts_args(commit, base)?;
    let out = repo.read(&args)?;
    let mut changes = Vec::new();
    let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
    while let Some(meta) = fields.next() {
        let meta = String::from_utf8_lossy(meta);
        let Some(meta) = meta.strip_prefix(':') else {
            // `--root` prints the commit's name first.
            continue;
        };
        let parts: Vec<&str> = meta.split(' ').collect();
        let path = fields.next().ok_or_else(|| failed("git's diff was cut."))?;
        let path = std::str::from_utf8(path).map_err(|_| failed("a path is not UTF-8."))?;
        let [_, mode, _, oid, status] = parts.as_slice() else {
            return Err(failed("git's diff is not one this reads."));
        };
        let after = if status.starts_with('D') || mode.chars().all(|c| c == '0') {
            None
        } else {
            Some(((*mode).to_string(), (*oid).to_string()))
        };
        changes.push(Change {
            path: path.to_string(),
            after,
        });
    }
    // The commit's first parent, as git reads it: a checkpoint's base must
    // be it (second pass, B3).
    let parent = first_parent(repo, commit)?;
    Ok(CommitFacts {
        commit: commit.to_string(),
        base: base.map(str::to_string),
        parent,
        changes,
    })
}

/// The note of `commit`, if it has one.
pub fn read_note(repo: &Repo, commit: &str) -> Result<String, AppError> {
    let commit = object(commit)?;
    let reference = format!("--ref={NOTES_REF}");
    repo.read(&["notes", &reference, "show", "--end-of-options", commit])
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|_| {
            AppError::new(
                "code_provenance_no_note",
                "This commit has no provenance note.",
            )
        })
}

/// Where the journal last recorded a file: the write line's seq, its
/// step, and the entry.
struct Last {
    seq: u64,
    step: u32,
    entry: Value,
}

/// The last state the journal records for each file, by its
/// folder-relative path and by its print.
fn recorded(lines: &[Line]) -> (HashMap<String, Last>, HashMap<String, Last>) {
    let (mut by_path, mut by_print) = (HashMap::new(), HashMap::new());
    for line in lines.iter().filter(|l| l.kind == "write") {
        let step = line
            .body
            .get("step")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0);
        let Some(Value::Array(files)) = line.body.get("files") else {
            continue;
        };
        for file in files {
            let last = || Last {
                seq: line.seq,
                step,
                entry: file.clone(),
            };
            if let Some(path) = file.get("path").and_then(Value::as_str) {
                by_path.insert(path.to_string(), last());
            } else if let Some(key) = file.get("path_key").and_then(Value::as_str) {
                by_print.insert(key.to_string(), last());
            }
        }
    }
    (by_path, by_print)
}

/// A copy of `value` without the strings of its `path` fields: names the
/// mirror's rule already vetted, where a word like `task-list` would read
/// as a token to the redaction.
fn without_paths(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let v = if k == "path" {
                        Value::Null
                    } else {
                        without_paths(v)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_paths).collect()),
        other => other.clone(),
    }
}

/// The text a note may carry, or why not: a line that does not read, what
/// the diagnostics' redaction would take outside the vetted names, an
/// absolute path of the folder, of its repository or of the home.
pub fn checked(note: &str, folder: &Path, toplevel: &Path) -> Result<(), AppError> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    checked_with(note, folder, toplevel, home.as_deref())
}

/// [`checked`], with the home folder given.
pub fn checked_with(
    note: &str,
    folder: &Path,
    toplevel: &Path,
    home: Option<&Path>,
) -> Result<(), AppError> {
    let refuse =
        || failed("The provenance note would carry something private, so it was not written.");
    let lines = format::split_note(note).map_err(|_| refuse())?;
    for text in lines {
        let line = format::parse_line(text).map_err(|_| refuse())?;
        let bare = super::canonical::to_string(&without_paths(&line.body)).map_err(|_| refuse())?;
        if crate::diagnostics::redact(&bare).trim_end() != bare {
            return Err(refuse());
        }
    }
    let mut private = vec![folder.to_path_buf(), toplevel.to_path_buf()];
    if let Some(home) = home {
        private.push(home.to_path_buf());
    }
    if private
        .iter()
        .filter_map(|p| p.to_str())
        .filter(|p| p.len() > 1)
        .any(|p| note.contains(p))
    {
        return Err(refuse());
    }
    Ok(())
}

/// Reads, for the names it is given, the objects the run's step 0 (the
/// folder when the run started) recorded, from the run's shadow store.
pub async fn start_reader(
    pool: &SqlitePool,
    data_dir: &Path,
    run_id: &str,
    folder: &Path,
) -> impl FnOnce(Vec<String>) -> Option<HashMap<String, (String, String)>> + Send + 'static {
    let tree = crate::code::runs::steps(pool, run_id)
        .await
        .ok()
        .and_then(|steps| steps.into_iter().find(|s| s.n == 0))
        .map(|step| step.tree);
    let root = crate::code::timeline::store_root(data_dir);
    let folder = folder.to_path_buf();
    move |names: Vec<String>| {
        let tree = tree?;
        let store = crate::code::timeline::Store::open(&root, &folder).ok()?;
        let found = store.entries(&tree, &names).ok()?;
        Some(
            found
                .into_iter()
                .map(|(name, entry)| (name, (entry.mode, entry.sha)))
                .collect(),
        )
    }
}

/// What an export did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub commit: String,
    pub checkpoint_seq: u64,
    pub bytes: usize,
}

/// Closes `run_id`'s journal on `commit` of the repository around
/// `folder`, and writes it as the commit's note. `start` reads the objects
/// the run's step 0 recorded for some folder-relative paths (the changes
/// made before the run).
pub async fn export_commit(
    pool: &SqlitePool,
    data_dir: &Path,
    run_id: &str,
    folder: &Path,
    rev: &str,
    key: &dyn DeviceKey,
    start: impl FnOnce(Vec<String>) -> Option<HashMap<String, (String, String)>> + Send + 'static,
) -> Result<Exported, AppError> {
    let folder = folder.to_path_buf();
    let data = data_dir.to_path_buf();
    let rev = rev.to_string();
    let (repo_facts, prefix, toplevel) = tokio::task::spawn_blocking(move || {
        let repo = Repo::open(&folder, Some(&data))?;
        let commit = resolve(&repo, &rev)?;
        let base = first_parent(&repo, &commit)?;
        let facts = facts(&repo, &commit, base.as_deref())?;
        Ok::<_, AppError>((facts, repo.prefix.clone(), repo.location.toplevel.clone()))
    })
    .await
    .map_err(|e| failed(e.to_string()))??;
    let lines = seal_commit(pool, run_id, &repo_facts, &prefix, key, start).await?;
    let note = format::render_note(&lines);
    let folder_for_check = toplevel.join(&prefix);
    checked(&note, &folder_for_check, &toplevel)?;
    let commit = repo_facts.commit.clone();
    let checkpoint_seq = lines.last().map_or(0, |line| line.seq);
    let bytes = note.len();
    let data = data_dir.to_path_buf();
    let target = folder_for_check.clone();
    let commit_for_git = commit.clone();
    tokio::task::spawn_blocking(move || {
        let repo = Repo::open(&target, Some(&data))?;
        let reference = format!("--ref={NOTES_REF}");
        repo.run_input(
            &["notes", &reference, "add", "-f", "-F", "-", &commit_for_git],
            note.as_bytes(),
        )
        .map(|_| ())
    })
    .await
    .map_err(|e| failed(e.to_string()))??;
    Ok(Exported {
        commit,
        checkpoint_seq,
        bytes,
    })
}

/// Closes `run_id`'s journal by a `commit` checkpoint on the commit
/// `repo_facts` describe (its folder `prefix` in the repository), opening
/// the commitments of the files its diff changes, and returns the journal's
/// lines up to that checkpoint. `start` reads what the run's step 0 held of
/// the files the journal never wrote (changed before the run). The note of
/// a commit (above) and a code bundle's journal (C8.8, ADR-0143) are both
/// sealed here.
pub async fn seal_commit(
    pool: &SqlitePool,
    run_id: &str,
    repo_facts: &CommitFacts,
    prefix: &str,
    key: &dyn DeviceKey,
    start: impl FnOnce(Vec<String>) -> Option<HashMap<String, (String, String)>> + Send + 'static,
) -> Result<Vec<Line>, AppError> {
    let prefix = prefix.to_string();
    let lines = journal::lines(pool, run_id).await?;
    let keyer = journal::keyer(pool, run_id).await?;
    let (by_path, by_print) = recorded(&lines);
    // Each change the journal records a write of is opened: the write line
    // of its last state and the salt of that state's commitment (second
    // pass, M5 and M6). A file the journal names by its print alone is
    // found by the print of the diff's path, under the run's secret.
    let mut opened: Vec<(String, Value)> = Vec::new();
    let mut unwritten: Vec<String> = Vec::new();
    for change in &repo_facts.changes {
        let Some(rel) = super::verify::inside(&prefix, &change.path) else {
            continue;
        };
        let print = keyer.print("path", &rel);
        let (last, path_key) = match by_path.get(&rel) {
            Some(last) => (Some(last), Value::Null),
            None => (by_print.get(&print), Value::String(print.clone())),
        };
        match last {
            Some(last) => {
                let present = last.entry.get("state").and_then(Value::as_str) == Some("present");
                opened.push((
                    rel.clone(),
                    serde_json::json!({
                        "path": rel,
                        "path_key": path_key,
                        "salt": if present { Value::String(keyer.salt(last.step, &rel)) } else { Value::Null },
                        "seq": last.seq,
                    }),
                ));
            }
            None => unwritten.push(rel),
        }
    }
    opened.sort_by(|a, b| a.0.cmp(&b.0));
    let mut before_run = Vec::new();
    if !unwritten.is_empty() {
        let at_start = tokio::task::spawn_blocking({
            let names = unwritten.clone();
            move || start(names)
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
        let mut found: Vec<(String, Value)> = Vec::new();
        for change in &repo_facts.changes {
            let Some(rel) = super::verify::inside(&prefix, &change.path) else {
                continue;
            };
            if !unwritten.contains(&rel) {
                continue;
            }
            let then = at_start.get(&rel).cloned();
            if then == change.after {
                found.push((rel.clone(), journal::before_entry(&rel, then.as_ref())));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        before_run = found.into_iter().map(|(_, entry)| entry).collect();
    }
    let checkpoint = journal::seal(
        pool,
        run_id,
        key,
        &Seal {
            kind: "commit",
            commit: Some(repo_facts.commit.clone()),
            base: repo_facts.base.clone(),
            prefix: Some(prefix.clone()),
            before_run,
            opened: opened.into_iter().map(|(_, entry)| entry).collect(),
        },
    )
    .await?;
    Ok(journal::lines(pool, run_id)
        .await?
        .into_iter()
        .take_while(|line| line.seq <= checkpoint.seq)
        .collect())
}
