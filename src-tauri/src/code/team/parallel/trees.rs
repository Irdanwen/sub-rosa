//! Making, adopting and committing a tree (lot C7.7). Git is the app's own
//! (`git_panel::git::Repo`, which is `repo_git::on_repository`): no hook, no
//! program the repository names, no global configuration, no `git` of the
//! `PATH`. Nothing here deletes a folder; [`super::clean`] does, by
//! descriptor.

use std::path::{Path, PathBuf};

use sqlx_sqlite::SqlitePool;

use super::layout;
use super::rows::{self, TreeRow};
use super::Phase;
use crate::code::confined::{Kind, Root};
use crate::code::git_panel::git::{self, Repo};
use crate::domain::types::AppError;

/// The author of what the app commits for a team: never the person.
const TEAM_IDENT: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Sub Rosa team"),
    ("GIT_AUTHOR_EMAIL", "team@subrosa.invalid"),
    ("GIT_COMMITTER_NAME", "Sub Rosa team"),
    ("GIT_COMMITTER_EMAIL", "team@subrosa.invalid"),
];

pub(super) fn team_ident() -> &'static [(&'static str, &'static str)] {
    &TEAM_IDENT
}

fn out_text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A commit id as git writes it: 40 or 64 hex digits.
#[must_use]
pub fn is_commit(word: &str) -> bool {
    matches!(word.len(), 40 | 64) && word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The folder's repository, with the app's identity file under `data`.
pub fn open(folder: &Path, data: &Path) -> Result<Repo, AppError> {
    Repo::open(folder, Some(data))
}

/// The refusal where Windows spells the folder as a verbatim path.
fn windows_path() -> AppError {
    AppError::new(
        "code_team_windows_path",
        crate::tr!("Builders in parallel cannot work yet where Windows spells this folder as a verbatim path: start the team with one builder at a time."),
    )
}

/// Builders in parallel are refused at the launch, not at the first tree,
/// where `tree` is a verbatim path (`\\?\C:\...`) on Windows: git does not
/// take such a folder, so a loop of one builder is the only one that works
/// (audit of C7.7, pass 3, B6). `windows` is the system the app runs on,
/// given so that a test can ask for the other one.
#[must_use]
pub fn verbatim_refusal(parallel: i64, tree: &str, windows: bool) -> Option<AppError> {
    (parallel > 0 && windows && tree.starts_with(r"\\?\")).then(windows_path)
}

/// The branch the folder has checked out (`refs/heads/<name>`) and its
/// commit. A detached head, or no commit yet, is refused: a team merges into
/// a branch.
pub fn head_of(repo: &Repo) -> Result<(String, String), AppError> {
    // `--quiet` makes a detached head an exit 1 with nothing said: any other
    // failure is git telling why it could not read the repository, and that
    // is the reason given, never "on no branch" (audit of C7.7, pass 2, B5:
    // under macOS the profile of the app's git refuses a file the
    // configuration includes from outside the repository).
    let said = repo.run_raw(&["symbolic-ref", "--quiet", "HEAD"], None, false, &[])?;
    let value = String::from_utf8_lossy(&said.stdout).trim().to_string();
    let symbolic = if said.status.success() && !value.is_empty() {
        value
    } else if repo.location.git_dir.to_string_lossy().starts_with(r"\\?\") && cfg!(windows) {
        // Where Windows spells the folder as a verbatim path (`\\?\C:\...`)
        // git does not take it as a git folder: the loop says so, and does not
        // call a folder with a branch branchless (audit of C7.7, D5).
        return Err(windows_path());
    } else if said.status.code() == Some(1)
        && String::from_utf8_lossy(&said.stderr).trim().is_empty()
    {
        return Err(AppError::new(
            "code_team_detached",
            "The folder is on no branch, so a team has nothing to merge into.",
        ));
    } else {
        return Err(AppError::new(
            "code_team_git_unreadable",
            crate::tr!(
                "Git could not read this repository ({why}). A file that the repository's configuration includes from outside the repository is not one Sub Rosa's git may read: start the team with one builder at a time, or put the file inside the repository.",
                why = super::merge::why_not(&said)
            ),
        ));
    };
    let commit = repo
        .read(&["rev-parse", "--verify", "HEAD^{commit}"])
        .map(|out| String::from_utf8_lossy(&out).trim().to_string())
        .map_err(|_| {
            AppError::new(
                "code_team_no_commit",
                "The repository has no commit yet, so a team has nothing to start its trees from.",
            )
        })?;
    if !is_commit(&commit) {
        return Err(AppError::new(
            "code_team_no_commit",
            "The branch's commit is unreadable.",
        ));
    }
    Ok((symbolic, commit))
}

/// Keeps `.subrosa/` out of the repository's status, and of the shadow
/// store's snapshots (which read `info/exclude`), once: the team's trees are
/// not part of the person's project. Written through the confined root of
/// the git folder, never through a link.
pub fn exclude_trees(repo: &Repo) -> Result<(), AppError> {
    const LINE: &str = "/.subrosa/";
    let common = Root::open(&repo.location.common_dir)
        .map_err(|error| AppError::new("code_team_exclude_failed", error.to_string()))?;
    let current = common.read("info/exclude", 1 << 20).unwrap_or_default();
    let text = String::from_utf8_lossy(&current).into_owned();
    if text.lines().any(|line| line.trim() == LINE) {
        return Ok(());
    }
    let mut next = text;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(LINE);
    next.push('\n');
    if common
        .kind("info")
        .map_err(|e| AppError::new("code_team_exclude_failed", e.to_string()))?
        == Kind::Missing
    {
        common
            .own_folder("info")
            .map_err(|e| AppError::new("code_team_exclude_failed", e.to_string()))?;
    }
    common
        .write_file(
            "info/exclude",
            next.as_bytes(),
            crate::code::confined::Mode::Keep,
        )
        .map_err(|e| AppError::new("code_team_exclude_failed", e.to_string()))
}

/// `.subrosa/worktrees` under `root`, made if it is not there, and refused if
/// anything on the way is a link or a file: the trees' parent is a real
/// folder or nothing.
pub fn ensure_parent(root: &Path) -> Result<(), AppError> {
    let held = Root::open(root)
        .map_err(|error| AppError::new("code_team_tree_parent", error.to_string()))?;
    let mut here = held;
    for part in [".subrosa", "worktrees"] {
        match here
            .kind(part)
            .map_err(|error| AppError::new("code_team_tree_parent", error.to_string()))?
        {
            Kind::Missing | Kind::Folder => {}
            _ => {
                return Err(AppError::new(
                    "code_team_tree_parent",
                    "A link or a file is where the team's trees go: nothing was made.",
                ))
            }
        }
        here = here
            .own_folder(part)
            .map_err(|error| AppError::new("code_team_tree_parent", error.to_string()))?;
    }
    Ok(())
}

fn identity_of(root: &Path, rel: &str) -> (u64, u64) {
    Root::open(root)
        .ok()
        .and_then(|held| held.identity(rel))
        .unwrap_or((0, 0))
}

/// Makes the tree of a card, or adopts the one that is there. The row is
/// written before git touches the disk. A tree that is already `ready` is
/// never made again; a `ready` one whose folder is gone is an error, never a
/// silent new tree (the work in it is the pilot's to judge).
pub async fn ensure(
    pool: &SqlitePool,
    data: &Path,
    mandate: &str,
    task: &str,
) -> Result<TreeRow, AppError> {
    let Some(settings) = rows::settings(pool, mandate).await? else {
        return Err(AppError::new(
            "code_team_loop_missing",
            "This mandate has no loop.",
        ));
    };
    if settings.parallel == 0 {
        return Err(AppError::new(
            "code_team_not_parallel",
            "This loop works in one tree.",
        ));
    }
    let root: String = sqlx::query::query("SELECT tree FROM code_team_loops WHERE mandate_id = ?")
        .bind(mandate)
        .fetch_one(pool)
        .await
        .map(|row| sqlx::row::Row::get(&row, "tree"))
        .map_err(|error| AppError::new("code_team_trees_failed", error.to_string()))?;
    let root_path = PathBuf::from(&root);
    if let Some(row) = rows::of_task(pool, task).await? {
        return adopt(pool, data, row).await;
    }
    let (Some(rel), Some(branch)) = (layout::rel_of(task), layout::branch_of(task)) else {
        return Err(AppError::new(
            "code_team_tree_name",
            "This card has no name a tree takes.",
        ));
    };
    let repo = open(&root_path, data)?;
    let (main_ref, head) = head_of(&repo)?;
    // The branch is where the loop left it, or the first tree sets it.
    if settings.expected_head.is_empty() {
        if !rows::move_head(pool, mandate, &main_ref, "", &head).await? {
            return Err(AppError::new(
                "code_team_base_moved",
                "The loop's base moved while it was read.",
            ));
        }
    } else if settings.expected_head != head || settings.main_ref != main_ref {
        return Err(AppError::new(
            "code_team_base_moved",
            "The branch moved since the team started: the pilot decides.",
        ));
    }
    exclude_trees(&repo)?;
    ensure_parent(&root_path)?;
    let row =
        rows::insert_creating(pool, mandate, task, &root, &rel, &branch, &head, &main_ref).await?;
    super::merge::kill_here("tree_after_row", &row.root);
    adopt(pool, data, row).await
}

/// What the disk holds for a row, and the row made to say it.
async fn adopt(pool: &SqlitePool, data: &Path, row: TreeRow) -> Result<TreeRow, AppError> {
    let path = row.path();
    match row.phase {
        Phase::Creating => {
            let exists = path.is_dir();
            if !exists {
                add_worktree(data, &row)?;
            }
            super::merge::kill_here("tree_after_add", &row.root);
            let identity = identity_of(Path::new(&row.root), &row.rel);
            rows::ready(pool, &row.id, identity).await?;
            rows::of_task(pool, &row.task_id)
                .await?
                .ok_or_else(|| AppError::new("code_team_trees_failed", "The tree vanished."))
        }
        Phase::Ready | Phase::Paused | Phase::Merging => {
            if !still_there(&row) {
                return Err(AppError::new(
                    "code_team_tree_lost",
                    "The folder of this task's tree is gone or is not the one made: the pilot decides.",
                ));
            }
            Ok(row)
        }
        _ => Ok(row),
    }
}

/// Whether the folder at the row's place is the one recorded.
#[must_use]
pub fn still_there(row: &TreeRow) -> bool {
    let Some(want) = row.identity() else {
        return false;
    };
    if want == (0, 0) {
        return row.path().is_dir();
    }
    identity_of(Path::new(&row.root), &row.rel) == want
}

/// `git worktree add -b <branch> <path> <base>`, after a prune of what git
/// remembers of a folder that is gone (a cut between the row and the add
/// leaves nothing, a cut after leaves a folder: both are adopted).
fn add_worktree(data: &Path, row: &TreeRow) -> Result<(), AppError> {
    let repo = open(Path::new(&row.root), data)?;
    let _ = repo.run_raw(&["worktree", "prune"], None, false, &[]);
    super::watch::note_ref(Path::new(&row.root), &row.branch);
    let path = row.path();
    let output = repo.run_raw(
        &[
            "worktree",
            "add",
            "--no-track",
            "-b",
            &row.branch,
            "--",
            &path.to_string_lossy(),
            &row.base_commit,
        ],
        None,
        true,
        &TEAM_IDENT,
    )?;
    if !output.status.success() {
        // The branch may be there from a cut after its creation: take it.
        let again = repo.run_raw(
            &[
                "worktree",
                "add",
                "--",
                &path.to_string_lossy(),
                &row.branch,
            ],
            None,
            true,
            &TEAM_IDENT,
        )?;
        if !again.status.success() {
            return Err(AppError::new(
                "code_team_tree_failed",
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
    }
    Ok(())
}

/// What the builder wrote in its tree, committed on its branch by the app:
/// every changed file staged by the panel's own gate (a name the status
/// lists, plain, outside `.git`, no filtered file), then `write-tree` and
/// `commit-tree`, so neither a hook nor a signing program is ever asked.
/// `None` when the tree changed nothing.
pub fn commit_work(data: &Path, row: &TreeRow, message: &str) -> Result<Option<String>, AppError> {
    let repo = open(&row.path(), data)?;
    repo.index_is_plain()?;
    let status = git::status(&repo)?;
    // The status stops at its cap and says so: staging what it listed would
    // commit part of the work, and the cleanup would then drop the rest. A
    // tree that changed more than the app can list whole is not merged, and
    // is kept (audit of C7.7, D1).
    if status.truncated {
        return Err(AppError::new(
            "code_team_tree_too_big",
            crate::tr!(
                "This task changed more than {limit} files, more than Sub Rosa can check and merge whole: nothing was merged and its tree is kept.",
                limit = git::MAX_ENTRIES
            ),
        ));
    }
    if status.entries.iter().any(|entry| entry.conflicted) {
        return Err(AppError::new(
            "code_team_tree_conflicted",
            "The tree holds a file in conflict.",
        ));
    }
    let paths: Vec<String> = status
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    git::stage(&repo, &paths, true)?;
    let tree = repo.run_raw(&["write-tree"], None, false, &[])?;
    if !tree.status.success() {
        return Err(AppError::new(
            "code_team_tree_failed",
            "git could not write the tree's index.",
        ));
    }
    let tree = out_text(&tree);
    let parent = tip_or_base(&repo, row)?;
    let parent_tree = repo.run_raw(
        &["rev-parse", "--verify", &format!("{parent}^{{tree}}")],
        None,
        false,
        &[],
    )?;
    if out_text(&parent_tree) == tree {
        return Ok(None);
    }
    let commit = repo.run_raw(
        &["commit-tree", &tree, "-p", &parent, "-F", "-"],
        Some(message.as_bytes()),
        false,
        &TEAM_IDENT,
    )?;
    if !commit.status.success() {
        return Err(AppError::new(
            "code_team_tree_failed",
            "git could not commit the tree's work.",
        ));
    }
    let commit = out_text(&commit);
    super::watch::note_ref(Path::new(&row.root), &row.branch);
    let moved = repo.run_raw(
        &[
            "update-ref",
            &format!("refs/heads/{}", row.branch),
            &commit,
            &parent,
        ],
        None,
        false,
        &[],
    )?;
    if !moved.status.success() {
        return Err(AppError::new(
            "code_team_tree_failed",
            "The tree's branch moved under the commit.",
        ));
    }
    Ok(Some(commit))
}

/// The branch's commit now, or the base the tree started from.
fn tip_or_base(repo: &Repo, row: &TreeRow) -> Result<String, AppError> {
    let tip = repo.run_raw(
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{}^{{commit}}", row.branch),
        ],
        None,
        false,
        &[],
    )?;
    if tip.status.success() && is_commit(&out_text(&tip)) {
        return Ok(out_text(&tip));
    }
    Ok(row.base_commit.clone())
}

/// The branch's commit of a tree (what a merge brings), read now.
pub fn tip_of(data: &Path, row: &TreeRow) -> Result<String, AppError> {
    let repo = open(Path::new(&row.root), data)?;
    tip_or_base(&repo, row)
}
