//! The merge of a tree into the person's branch (lot C7.7): mechanical, in
//! series, and only after the control.
//!
//! What it never does, each with a test and a mutant:
//!
//! - merge before the control: the card must be `done` and its decision line
//!   must say so ([`controlled`]);
//! - write in the person's tree before git has said the merge is clean:
//!   `git merge-tree --write-tree` computes the result in the object store
//!   alone, and only a clean result is applied;
//! - write over what the person changed: the paths the merge touches must be
//!   clean in the person's tree and index, and `read-tree -m -u` refuses the
//!   rest before it writes (a conflict, a dirty path, a moved branch are
//!   [`Sent`]: the card goes back to the pilot, nothing is written);
//! - run two merges at once in a folder: one process-wide lock a folder, and
//!   the database's unique index on `merging` behind it;
//! - run what the repository configures: `Repo` is `repo_git::on_repository`
//!   (no hook, no program, no global configuration);
//! - lose a merge to a cut: the row says `merging`, with the commit it will
//!   make, before the person's tree is touched, and [`recover`] finishes or
//!   undoes it.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use sqlx_sqlite::SqlitePool;

use super::rows::{self, TreeRow};
use super::trees::{self, is_commit, team_ident};
use super::Phase;
use crate::code::git_panel::git::{self, Repo};
use crate::code::team::orchestrator::ledger;
use crate::domain::types::AppError;

/// Why a merge went back to the pilot, with nothing written in the
/// person's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
    /// The control is not over, or did not say done.
    NotControlled,
    /// The two sides changed the same lines (the files).
    Conflict(Vec<String>),
    /// The branch is not where the loop left it.
    BaseMoved,
    /// The person's tree has changes where the merge writes (the files).
    Dirty(Vec<String>),
    /// This git cannot compute a merge without a working tree.
    Unsupported,
    /// Another merge is under way in this folder.
    Busy,
    /// The tree changed after its own last turn, with no turn of its own
    /// open (the files).
    Changed(Vec<String>),
    /// The tree is not ready (merged, paused, gone).
    NotReady,
}

impl Sent {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotControlled => "not_controlled",
            Self::Conflict(_) => "conflict",
            Self::BaseMoved => "base_moved",
            Self::Dirty(_) => "dirty",
            Self::Unsupported => "git_too_old",
            Self::Busy => "busy",
            Self::Changed(_) => "changed",
            Self::NotReady => "not_ready",
        }
    }

    /// The sentence the pilot reads.
    #[must_use]
    pub fn sentence(&self) -> String {
        let files = |names: &[String]| {
            names
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Self::NotControlled => "The task's control is not over: nothing was merged.".into(),
            Self::Conflict(names) => format!(
                "This task and what was merged before it changed the same lines ({}): nothing was written in your folder.",
                files(names)
            ),
            Self::BaseMoved => "The branch moved since the team started: nothing was merged.".into(),
            Self::Dirty(names) => format!(
                "Your folder has changes where this task writes ({}): nothing was written.",
                files(names)
            ),
            Self::Unsupported => "This git cannot merge without touching your folder (it needs 2.38 or later): nothing was merged.".into(),
            Self::Busy => "A merge is already under way in this folder.".into(),
            Self::Changed(names) => format!(
                "This task's tree changed after its last turn, with no turn of its own open ({}): nothing was merged.",
                files(names)
            ),
            Self::NotReady => "This task's tree is not ready to merge.".into(),
        }
    }
}

/// How a merge ended, when it did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Merged {
    /// The branch is now this commit.
    Commit {
        commit: String,
        /// What changed in the person's tree by the app's own hand.
        names: BTreeSet<String>,
    },
    /// The tree brought nothing the branch lacks.
    Nothing,
}

static LOCKS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// One merge at a time for a folder, in this process.
async fn alone(root: &str) -> tokio::sync::OwnedMutexGuard<()> {
    let gate = LOCKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(root.to_string())
        .or_default()
        .clone();
    gate.lock_owned().await
}

/// Whether the card's control is over and said done: the card is `done`
/// and its last decision line is a settled `done`. Both, so a card marked
/// by hand, or a decision of an earlier attempt, never opens a merge.
pub async fn controlled(pool: &SqlitePool, mandate: &str, task: &str) -> bool {
    use crate::code::team::orchestrator::{Outcome, Phase as LoopPhase, State};
    let Ok(snapshot) = ledger::load(pool, mandate).await else {
        return false;
    };
    let Some(card) = snapshot.cards.iter().find(|card| card.id == task) else {
        return false;
    };
    if card.status != "done" {
        return false;
    }
    snapshot
        .lines_of(task)
        .iter()
        .rev()
        .find(|line| line.phase == LoopPhase::Decision)
        .is_some_and(|line| line.state == State::Settled && line.outcome == Some(Outcome::Done))
}

/// What the tree's own last turn left of it, from the lines (`treeEnd`):
/// the link of the chain a later look compares with.
#[must_use]
pub fn last_end(snapshot: &ledger::Snapshot, task: &str) -> Option<String> {
    snapshot
        .lines_of(task)
        .into_iter()
        .rev()
        .find_map(|line| line.detail["treeEnd"].as_str().map(str::to_string))
        .filter(|end| !end.is_empty())
}

#[derive(Clone)]
struct Prepared {
    head: String,
    tip: String,
    tree: String,
    commit: String,
    nothing: bool,
    names: BTreeSet<String>,
}

enum Prep {
    Ready(Prepared),
    Sent(Sent),
}

fn text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn main_state(repo: &Repo, expect_ref: &str, expect_head: &str) -> Result<Option<Sent>, AppError> {
    let (main_ref, head) = trees::head_of(repo)?;
    if main_ref != expect_ref || head != expect_head {
        return Ok(Some(Sent::BaseMoved));
    }
    Ok(None)
}

/// Everything up to the person's tree: the tree's work committed, the
/// branch checked, the merge computed in the object store, the paths
/// checked clean, the commit made. Nothing here moves a ref of the person's
/// or writes a file of theirs.
fn prepare(
    data: &Path,
    row: &TreeRow,
    expect_ref: &str,
    expect_head: &str,
) -> Result<Prep, AppError> {
    if !trees::still_there(row) {
        return Err(AppError::new(
            "code_team_tree_lost",
            "The folder of this task's tree is gone: the pilot decides.",
        ));
    }
    let tip = match trees::commit_work(data, row, "Work of a team task")? {
        Some(commit) => commit,
        None => trees::tip_of(data, row)?,
    };
    let repo = trees::open(Path::new(&row.root), data)?;
    if let Some(sent) = main_state(&repo, expect_ref, expect_head)? {
        return Ok(Prep::Sent(sent));
    }
    let head = expect_head.to_string();
    let probe = repo.run_raw(
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            &head,
            &tip,
        ],
        None,
        false,
        &[],
    )?;
    let code = probe.status.code();
    let answer = text(&probe);
    let mut lines = answer.lines();
    let tree = lines.next().unwrap_or_default().to_string();
    match code {
        Some(0) => {}
        Some(1) => {
            let names: Vec<String> = lines
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect();
            return Ok(Prep::Sent(Sent::Conflict(names)));
        }
        _ => return Ok(Prep::Sent(Sent::Unsupported)),
    }
    if !is_commit(&tree) {
        return Ok(Prep::Sent(Sent::Unsupported));
    }
    let head_tree = repo.run_raw(
        &["rev-parse", "--verify", &format!("{head}^{{tree}}")],
        None,
        false,
        &[],
    )?;
    if text(&head_tree) == tree {
        return Ok(Prep::Ready(Prepared {
            head: head.clone(),
            tip,
            tree,
            commit: head,
            nothing: true,
            names: BTreeSet::new(),
        }));
    }
    let changed = repo.run_raw(
        &[
            "diff-tree",
            "-r",
            "--no-renames",
            "--name-only",
            "-z",
            &head,
            &tree,
        ],
        None,
        false,
        &[],
    )?;
    let touched: BTreeSet<String> = changed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    repo.index_is_plain()?;
    let status = git::status(&repo)?;
    let dirty: Vec<String> = status
        .entries
        .iter()
        .filter(|entry| {
            touched.contains(&entry.path)
                || touched.iter().any(|name| {
                    name.starts_with(&format!("{}/", entry.path))
                        || entry.path.starts_with(&format!("{name}/"))
                })
        })
        .map(|entry| entry.path.clone())
        .collect();
    if !dirty.is_empty() {
        return Ok(Prep::Sent(Sent::Dirty(dirty)));
    }
    let message = format!("Merge the work of a team task ({})\n", row.task_id);
    let made = repo.run_raw(
        &["commit-tree", &tree, "-p", &head, "-p", &tip, "-F", "-"],
        Some(message.as_bytes()),
        false,
        team_ident(),
    )?;
    let commit = text(&made);
    if !made.status.success() || !is_commit(&commit) {
        return Err(AppError::new(
            "code_team_merge_failed",
            "git could not make the merge commit.",
        ));
    }
    Ok(Prep::Ready(Prepared {
        head,
        tip,
        tree,
        commit,
        nothing: false,
        names: touched,
    }))
}

/// The person's tree and branch, moved from `head` to the merge. A path the
/// person changed meanwhile is refused by `read-tree` itself, before it
/// writes; a branch they moved meanwhile makes the compare-and-set of the
/// ref fail, and the tree is put back.
fn apply(data: &Path, root: &str, main_ref: &str, p: &Prepared) -> Result<Option<Sent>, AppError> {
    let repo = trees::open(Path::new(root), data)?;
    let read = repo.run_raw(
        &["read-tree", "-m", "-u", &p.head, &p.tree],
        None,
        true,
        &[],
    )?;
    if !read.status.success() {
        let why = String::from_utf8_lossy(&read.stderr).trim().to_string();
        return Ok(Some(Sent::Dirty(vec![why])));
    }
    kill_here("merge_between_tree_and_ref", root);
    let moved = repo.run_raw(
        &[
            "update-ref",
            "-m",
            "team merge",
            main_ref,
            &p.commit,
            &p.head,
        ],
        None,
        false,
        &[],
    )?;
    if !moved.status.success() {
        let back = repo.run_raw(
            &["read-tree", "-m", "-u", &p.tree, &p.head],
            None,
            true,
            &[],
        )?;
        let _ = back;
        return Ok(Some(Sent::BaseMoved));
    }
    Ok(None)
}

fn blocking_error(error: tokio::task::JoinError) -> AppError {
    AppError::new("code_team_merge_failed", error.to_string())
}

/// Merges the tree of `task` into the person's branch, if its control is
/// over. `Ok(Err(sent))` is a merge that did not happen and wrote nothing in
/// the person's folder; the caller pauses the card with `sent.sentence()`.
pub async fn merge(
    pool: &SqlitePool,
    data: &Path,
    mandate: &str,
    task: &str,
) -> Result<Result<Merged, Sent>, AppError> {
    let Some(row) = rows::of_task(pool, task).await? else {
        return Ok(Err(Sent::NotReady));
    };
    let _alone = alone(&row.root).await;
    if !controlled(pool, mandate, task).await {
        return Ok(Err(Sent::NotControlled));
    }
    let Some(row) = rows::of_task(pool, task).await? else {
        return Ok(Err(Sent::NotReady));
    };
    if row.phase != Phase::Ready {
        return Ok(Err(Sent::NotReady));
    }
    let Some(settings) = rows::settings(pool, mandate).await? else {
        return Ok(Err(Sent::NotReady));
    };
    // What the tree holds is what its own last turn left: a change made
    // since, with no turn of its own open, is not merged but looked at.
    let snapshot = ledger::load(pool, mandate)
        .await
        .map_err(|_| AppError::new("code_team_loop_unreadable", "The loop cannot be read."))?;
    if let Some(last) = last_end(&snapshot, task) {
        let (data_owned, folder) = (data.to_path_buf(), row.path());
        let gap = tokio::task::spawn_blocking(move || {
            super::watch::chain_gap(&data_owned, &folder, &last)
        })
        .await
        .map_err(blocking_error)??;
        if !gap.is_empty() {
            return Ok(Err(Sent::Changed(gap)));
        }
    }
    let (data_owned, row_owned) = (data.to_path_buf(), row.clone());
    let (expect_ref, expect_head) = (settings.main_ref.clone(), settings.expected_head.clone());
    let prep = tokio::task::spawn_blocking(move || {
        prepare(&data_owned, &row_owned, &expect_ref, &expect_head)
    })
    .await
    .map_err(blocking_error)??;
    let prepared = match prep {
        Prep::Sent(sent) => return Ok(Err(sent)),
        Prep::Ready(prepared) => prepared,
    };
    rows::keep_tip(pool, &row.id, &prepared.tip).await?;
    // The intention, before anything of the person's is written.
    match rows::begin_merge(
        pool,
        &row.id,
        &prepared.head,
        &prepared.tree,
        &prepared.commit,
    )
    .await
    {
        Ok(true) => {}
        Ok(false) => return Ok(Err(Sent::NotReady)),
        Err(error) if error.code == "code_team_merge_busy" => return Ok(Err(Sent::Busy)),
        Err(error) => return Err(error),
    }
    kill_here("merge_after_begin", &row.root);
    if prepared.nothing {
        return finish(pool, &row, &settings.main_ref, &prepared).await;
    }
    let (data_owned, root, main_ref) = (
        data.to_path_buf(),
        row.root.clone(),
        settings.main_ref.clone(),
    );
    let p = prepared.clone();
    let applied = {
        let p = p.clone();
        tokio::task::spawn_blocking(move || apply(&data_owned, &root, &main_ref, &p))
            .await
            .map_err(blocking_error)?
    };
    match applied {
        Ok(None) => {}
        Ok(Some(sent)) => {
            rows::advance(
                pool,
                &row.id,
                Phase::Merging,
                Phase::Ready,
                &sent.sentence(),
            )
            .await?;
            return Ok(Err(sent));
        }
        Err(error) => {
            let _ =
                rows::advance(pool, &row.id, Phase::Merging, Phase::Ready, &error.message).await;
            return Err(error);
        }
    }
    kill_here("merge_after_apply", &row.root);
    finish(pool, &row, &settings.main_ref, &prepared).await
}

async fn finish(
    pool: &SqlitePool,
    row: &TreeRow,
    main_ref: &str,
    prepared: &Prepared,
) -> Result<Result<Merged, Sent>, AppError> {
    rows::move_head(
        pool,
        &row.mandate_id,
        main_ref,
        &prepared.head,
        &prepared.commit,
    )
    .await?;
    rows::advance(
        pool,
        &row.id,
        Phase::Merging,
        Phase::Merged,
        &prepared.commit,
    )
    .await?;
    Ok(Ok(if prepared.nothing {
        Merged::Nothing
    } else {
        Merged::Commit {
            commit: prepared.commit.clone(),
            names: prepared.names.clone(),
        }
    }))
}

/// A point where a test may cut the process, for the folder it names: the
/// merge then returns where a death would have left it.
#[cfg(test)]
fn kill_here(name: &str, root: &str) {
    let hooks: Vec<_> = HOOKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(at, folder, _)| at == name && folder == root)
        .map(|(_, _, hook)| hook.clone())
        .collect();
    for hook in hooks {
        hook();
    }
    if CUTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|(at, folder)| at == name && folder == root)
    {
        std::panic::panic_any(Cut);
    }
}

#[cfg(not(test))]
fn kill_here(_name: &str, _root: &str) {}

/// What a test unwinds with to stand for a death.
#[cfg(test)]
pub struct Cut;

#[cfg(test)]
pub static CUTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// What a test runs at a point of the merge, for the folder it names: the
/// person's hand between two steps of it.
#[cfg(test)]
type Hook = (String, String, std::sync::Arc<dyn Fn() + Send + Sync>);

#[cfg(test)]
pub static HOOKS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());

/// A restart finds the merges that were under way and finishes or undoes
/// them, from the row alone. The branch at the commit the merge made: done.
/// The branch where it was, and the tree already holding the merge or still
/// holding the branch: the ref is moved (or the whole apply redone). Any
/// other state is the pilot's, said, never guessed.
pub async fn recover(
    pool: &SqlitePool,
    data: &Path,
    mandate: &str,
) -> Result<Vec<String>, AppError> {
    let mut said = Vec::new();
    for row in rows::of_mandate(pool, mandate).await? {
        if row.phase != Phase::Merging {
            continue;
        }
        let _alone = alone(&row.root).await;
        let Some(row) = rows::of_task(pool, &row.task_id).await? else {
            continue;
        };
        if row.phase != Phase::Merging {
            continue;
        }
        let Some(settings) = rows::settings(pool, mandate).await? else {
            continue;
        };
        let (data_owned, row_owned, main_ref) =
            (data.to_path_buf(), row.clone(), settings.main_ref.clone());
        let state =
            tokio::task::spawn_blocking(move || recover_one(&data_owned, &row_owned, &main_ref))
                .await
                .map_err(blocking_error)??;
        let prepared = Prepared {
            head: row.merge_from.clone(),
            tip: row.branch_tip.clone(),
            tree: row.merge_tree.clone(),
            commit: row.merge_commit.clone(),
            nothing: row.merge_commit == row.merge_from,
            names: BTreeSet::new(),
        };
        match state {
            Recovered::Done => {
                let _settled = finish(pool, &row, &settings.main_ref, &prepared).await?;
                said.push(format!("{}: merged", row.task_id));
            }
            Recovered::Undone => {
                rows::advance(pool, &row.id, Phase::Merging, Phase::Ready, "merge undone").await?;
                said.push(format!("{}: undone", row.task_id));
            }
            Recovered::Pilot(why) => {
                rows::advance(pool, &row.id, Phase::Merging, Phase::Paused, &why).await?;
                said.push(format!("{}: {why}", row.task_id));
            }
        }
    }
    Ok(said)
}

enum Recovered {
    Done,
    Undone,
    Pilot(String),
}

fn recover_one(data: &Path, row: &TreeRow, main_ref: &str) -> Result<Recovered, AppError> {
    let repo = trees::open(Path::new(&row.root), data)?;
    let (now_ref, head) = trees::head_of(&repo)?;
    if now_ref != main_ref {
        return Ok(Recovered::Pilot(
            "The branch is not the one the merge began on.".into(),
        ));
    }
    if head == row.merge_commit {
        return Ok(Recovered::Done);
    }
    if head != row.merge_from {
        return Ok(Recovered::Pilot(
            "The branch moved while a merge was under way.".into(),
        ));
    }
    let same_as = |tree: &str| -> bool {
        repo.run_raw(
            &["diff-index", "--cached", "--quiet", tree],
            None,
            false,
            &[],
        )
        .map(|out| out.status.code() == Some(0))
        .unwrap_or(false)
    };
    let p = Prepared {
        head: row.merge_from.clone(),
        tip: row.branch_tip.clone(),
        tree: row.merge_tree.clone(),
        commit: row.merge_commit.clone(),
        nothing: false,
        names: BTreeSet::new(),
    };
    if same_as(&row.merge_tree) {
        // The tree was moved, the ref was not: move it.
        let moved = repo.run_raw(
            &[
                "update-ref",
                "-m",
                "team merge",
                main_ref,
                &p.commit,
                &p.head,
            ],
            None,
            false,
            &[],
        )?;
        return Ok(if moved.status.success() {
            Recovered::Done
        } else {
            Recovered::Pilot("The branch moved while a merge was under way.".into())
        });
    }
    if same_as(&row.merge_from) {
        // Nothing was written yet: undone, the pilot's loop merges again.
        return Ok(Recovered::Undone);
    }
    Ok(Recovered::Pilot(
        "A merge was cut half way and your folder holds a mix: check it with your own git.".into(),
    ))
}

/// Where the trees of a folder merge into: the folder.
#[must_use]
pub fn main_path(row: &TreeRow) -> PathBuf {
    PathBuf::from(&row.root)
}
