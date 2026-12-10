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

/// The loop's folder as the launch records it: canonical, in the app's
/// spelling ([`crate::code::repo_git::canonical`]), which is plain under
/// Windows wherever the place has a plain name. Every path the loop gives
/// git (the folder, a tree's own) is then one git takes; the verbatim
/// spelling of `std::fs::canonicalize` (`\\?\C:\...`) is not.
pub fn loop_folder(folder: &Path) -> std::io::Result<String> {
    Ok(crate::code::repo_git::canonical(folder)?
        .to_string_lossy()
        .into_owned())
}

/// `tree` written plainly where Windows has a plain name for it (lexical,
/// [`crate::code::repo_git::plain_path`]): a caller that hands the launch a
/// verbatim spelling still gets a loop whose paths git takes. Unchanged on
/// other systems, and where only the verbatim spelling names the place.
#[must_use]
pub fn plain_tree(tree: &str) -> String {
    crate::code::repo_git::plain_path(Path::new(tree))
        .to_string_lossy()
        .into_owned()
}

/// The refusal where the folder's path is in a form git does not take as a
/// working tree or a git folder: verbatim (`\\?\C:\...` past 260
/// characters, or a volume with no drive letter), or a device path
/// (`\\.\C:\...`).
fn windows_path() -> AppError {
    AppError::new(
        "code_team_windows_path",
        crate::tr!("Builders in parallel cannot work in this folder: its path is in a form git does not take (a device path, a path over 260 characters, or a volume with no drive letter). Start the team with one builder at a time, or move the folder to a shorter path."),
    )
}

/// The refusal of a folder on a network share.
fn windows_share() -> AppError {
    AppError::new(
        "code_team_windows_share",
        crate::tr!("Builders in parallel cannot work in a folder on a network share: the identity of a folder there is the server's to give, so Sub Rosa cannot prove a task's tree is still the one it made. Start the team with one builder at a time, or work in a folder on this computer."),
    )
}

/// The refusal of a tree whose files would pass Windows' 260 characters
/// where the repository does not let git write longer paths.
fn windows_long_path(length: usize, limit: usize) -> AppError {
    AppError::new(
        LONG_PATH,
        crate::tr!(
            "Builders in parallel cannot work in this folder: a task's tree would hold a path of {length} characters, past the {limit} Windows allows where the repository does not set core.longpaths. Set it (git config core.longpaths true), move the folder to a shorter path, or start the team with one builder at a time.",
            length = length,
            limit = limit
        ),
    )
}

/// The code of every refusal of a path past what Windows allows where the
/// repository does not set `core.longpaths`: at the launch, at the first
/// tree, and in the turn.
pub const LONG_PATH: &str = "code_team_windows_long_path";

/// What git for Windows says of a path past that limit (`ENAMETOOLONG`; the
/// app's git speaks the C locale).
const GIT_TOO_LONG: &str = "Filename too long";

/// A tree git could not make for a path too long: the row is given up, and
/// the refusal is the one said again (never git asked again for the same
/// failure). `None` elsewhere: what is not a path too long is git's to say.
#[must_use]
pub fn too_long_to_make(why: &str, windows: bool) -> Option<AppError> {
    (windows && why.contains(GIT_TOO_LONG)).then(|| {
        AppError::new(
            LONG_PATH,
            crate::tr!(
                "Git could not make this task's tree: one of its paths is longer than Windows allows where the repository does not set core.longpaths ({why}). The tree is given up and will not be tried again: set it (git config core.longpaths true) or shorten the path, then replace the card.",
                why = why
            ),
        )
    })
}

/// A commit of the turn's work that git refused for a path the builder made
/// too long: the refusal by name, with its remedy, in place of git's words.
/// Any other error is returned as it is.
#[must_use]
pub fn too_long_in_turn(error: AppError, windows: bool) -> AppError {
    if !windows || !error.message.contains(GIT_TOO_LONG) {
        return error;
    }
    not_committed(&error.message)
}

/// The refusal of a commit of the turn git failed for a path past the
/// limit, `why` in git's words.
fn not_committed(why: &str) -> AppError {
    AppError::new(
        LONG_PATH,
        crate::tr!(
            "Git could not commit this task's work: it wrote a path longer than Windows allows where the repository does not set core.longpaths ({why}). Nothing was committed and the tree is kept: set it (git config core.longpaths true) or shorten the path in the tree, then let the task go on.",
            why = why
        ),
    )
}

/// The refusal of a commit of the turn the walk held back, `why` naming the
/// path and its length: Sub Rosa's caution, not a failure of git (git may
/// still list and commit a folder of 248, but could not make it again as a
/// tree; past that it leaves the folder out of its status in silence).
fn held_back(why: &str) -> AppError {
    AppError::new(
        LONG_PATH,
        crate::tr!(
            "Sub Rosa did not commit this task's work, to keep it whole: the tree holds a path longer than Windows allows where the repository does not set core.longpaths ({why}), which git may leave out of a commit and cannot make again in a tree. Nothing was committed and the tree is kept: set core.longpaths (git config core.longpaths true) or shorten the path in the tree, then let the task go on.",
            why = why
        ),
    )
}

/// A name under a tree past what Windows allows without `core.longpaths`:
/// relative to the tree (`/` separated, a folder ending in `/`), its length
/// in UTF-16 units counted from the tree's own path, and the limit it passes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooLong {
    pub name: String,
    pub length: usize,
    pub limit: usize,
}

/// The first name under `tree` that git could not list or check out where
/// the repository does not set `core.longpaths`: a folder past 247, a file
/// or a link past 259, counted as Windows counts them from the tree's path.
/// Git's own status does not say so: past those limits it only warns "could
/// not open directory" and lists nothing under it, so a commit of what it
/// listed would drop the rest in silence (audit of the Windows pass, pass 2,
/// M1). Walked here, through the standard library, which opens long paths.
/// Never gone into: the entry named exactly `.git` (the only one git skips
/// everywhere; a name that only looks like it, by its case, an invisible
/// character or a trailing dot, is measured) and what `ignored` names (git's
/// ignored names, a folder ending in `/`). A folder `submodules` names (what
/// the index holds as a submodule, a folder ending in `/`) is measured but
/// never gone into: git records only its link and commits nothing it holds,
/// whatever it holds or ignores (audit of pass 4, low 1). Any other folder
/// holding a `.git` is gone into: git goes into one whose `.git` is no
/// repository (a file that leads nowhere, an empty folder), and a real
/// repository the index does not hold is measured too, the cautious side
/// (audit of pass 3, M1). A link, a junction under Windows, is measured as a
/// file and never followed, so the walk stays in the tree (audit of pass 4,
/// low 2). Unreadable folders are left to git. Runs on every system, so that
/// it is tested everywhere.
#[must_use]
pub fn too_long_in_tree(
    tree: &Path,
    ignored: &std::collections::HashSet<String>,
    submodules: &std::collections::HashSet<String>,
) -> Option<TooLong> {
    let base = units(&tree.to_string_lossy());
    let mut pending = vec![(tree.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let leaf = entry.file_name().to_string_lossy().into_owned();
            if leaf == ".git" {
                continue;
            }
            let name = format!("{prefix}{leaf}");
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let folder = kind.is_dir();
            let listed = if folder { format!("{name}/") } else { name };
            if ignored.contains(&listed) {
                continue;
            }
            let length = base + 1 + units(listed.trim_end_matches('/'));
            let limit = if folder {
                WINDOWS_MAX_FOLDER
            } else {
                WINDOWS_MAX_PATH
            };
            if length > limit {
                return Some(TooLong {
                    name: listed,
                    length,
                    limit,
                });
            }
            if folder && !submodules.contains(&listed) {
                pending.push((entry.path(), listed));
            }
        }
    }
    None
}

/// What git ignores in the tree at `repo` (`ls-files --others --ignored
/// --directory`: a whole ignored folder as `name/`, without going into it).
/// Empty when git cannot list it: then every name is measured.
fn ignored_names(repo: &Repo) -> std::collections::HashSet<String> {
    repo.read(&[
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ])
    .map(|out| {
        out.split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect()
    })
    .unwrap_or_default()
}

/// What the index of the tree at `repo` holds as a submodule (mode
/// `160000`, `ls-files --stage`), each as `name/`: read from git, never
/// guessed from a `.git` on the disk (a `.git` the index does not hold as a
/// submodule is no reason to leave a folder out). Empty when git cannot list
/// it: then every folder is gone into, the cautious side.
pub(super) fn submodule_names(repo: &Repo) -> std::collections::HashSet<String> {
    repo.read(&["ls-files", "-z", "--stage"])
        .map(|out| {
            out.split(|byte| *byte == 0)
                .filter_map(|record| {
                    let tab = record.iter().position(|byte| *byte == b'\t')?;
                    let (meta, name) = (&record[..tab], &record[tab + 1..]);
                    (meta.starts_with(b"160000 ") && !name.is_empty())
                        .then(|| format!("{}/", String::from_utf8_lossy(name)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// [`too_long_in_tree`] for a commit of the turn, under Windows where the
/// repository does not set `core.longpaths`: the refusal by name, before
/// anything is staged.
pub(super) fn made_too_long(repo: &Repo, tree: &Path) -> Option<AppError> {
    let found = too_long_in_tree(tree, &ignored_names(repo), &submodule_names(repo))?;
    Some(held_back(&format!(
        "{}: {} > {}",
        found.name, found.length, found.limit
    )))
}

/// The longest path Windows opens where git is not told it may write longer
/// ones (`MAX_PATH`, 260 with its closing null).
pub const WINDOWS_MAX_PATH: usize = 259;

/// The longest folder Windows makes there (`MAX_PATH` less an 8.3 name).
pub const WINDOWS_MAX_FOLDER: usize = 247;

/// A folder on a network share: `\\server\share\...` (either slash), or
/// its verbatim form `\\?\UNC\...`. The device forms (`\\?\`, `\\.\`)
/// are not shares.
fn is_share(tree: &str) -> bool {
    let unix = tree.replace('\\', "/");
    if let Some(rest) = unix.strip_prefix("//?/") {
        return rest
            .get(..4)
            .is_some_and(|unc| unc.eq_ignore_ascii_case("UNC/"));
    }
    unix.starts_with("//") && !unix.starts_with("//./") && unix.len() > 2
}

/// A path Windows reads in a namespace of its own rather than as a folder on
/// a drive: verbatim (`\\?\`), a device (`\\.\`), either written with
/// forward slashes, or the NT form (`\??\`). What starts with two
/// separators and is not a share ([`is_share`], asked first) is one of them.
fn is_device(tree: &str) -> bool {
    let unix = tree.replace('\\', "/");
    unix.starts_with("//") || unix.starts_with("/??/")
}

/// Builders in parallel are refused at the launch, not at the first tree,
/// where Windows cannot give git the folder's path (audit of C7.7, pass 3,
/// B6). `tree` is the folder as the launch records it, plain wherever it can
/// be ([`plain_tree`]): what is still verbatim has no plain name, and a
/// share cannot prove a tree is the one made. `windows` is the system the
/// app runs on, given so that a test can ask for the other one.
#[must_use]
pub fn path_refusal(parallel: i64, tree: &str, windows: bool) -> Option<AppError> {
    if parallel <= 0 || !windows {
        return None;
    }
    if is_share(tree) {
        return Some(windows_share());
    }
    is_device(tree).then(windows_path)
}

/// The longest names of a commit, relative to the repository, in the
/// characters Windows counts: its deepest file, and the deepest folder git
/// makes to hold one (0 when every file is at the top).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Longest {
    pub file: usize,
    pub folder: usize,
}

/// Whether a task's tree at a path of `tree_len` characters holds the
/// repository's longest names ([`Longest`]) within what Windows allows
/// where `core.longpaths` is not set: every folder git makes (the tree's own
/// and each one inside it) within 247, every file within 259. Git would
/// otherwise make half a tree and stop at "Filename too long". Pure, so
/// every system runs it.
#[must_use]
pub fn long_path_refusal(
    tree_len: usize,
    longest: Longest,
    longpaths: bool,
    windows: bool,
) -> Option<AppError> {
    if !windows || longpaths {
        return None;
    }
    if tree_len > WINDOWS_MAX_FOLDER {
        return Some(windows_long_path(tree_len, WINDOWS_MAX_FOLDER));
    }
    if longest.folder > 0 {
        let folder = tree_len + 1 + longest.folder;
        if folder > WINDOWS_MAX_FOLDER {
            return Some(windows_long_path(folder, WINDOWS_MAX_FOLDER));
        }
    }
    let deepest = tree_len + 1 + longest.file;
    (deepest > WINDOWS_MAX_PATH).then(|| windows_long_path(deepest, WINDOWS_MAX_PATH))
}

/// Characters as Windows counts them (UTF-16 units).
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Whether the repository lets git write paths past 260 characters: only a
/// value git reads as true (`core.longpaths=false` is a refusal, not a
/// setting).
pub(super) fn sets_longpaths(repo: &Repo) -> bool {
    repo.read(&["config", "--type=bool", "--get", "core.longpaths"])
        .is_ok_and(|out| String::from_utf8_lossy(&out).trim() == "true")
}

/// The [`Longest`] of the names `ls-tree -z --name-only` lists (`/`
/// separated, relative): each file, and the folder that holds it. Pure.
#[must_use]
pub fn longest_of<'a>(names: impl IntoIterator<Item = &'a [u8]>) -> Longest {
    names
        .into_iter()
        .map(String::from_utf8_lossy)
        .fold(Longest::default(), |most, name| Longest {
            file: most.file.max(units(&name)),
            folder: most
                .folder
                .max(name.rsplit_once('/').map_or(0, |(folder, _)| units(folder))),
        })
}

/// The [`Longest`] of `commit`, or `None` when git cannot list it (then
/// nothing is refused here: git says why).
fn longest_name(repo: &Repo, commit: &str) -> Option<Longest> {
    let out = repo
        .read(&["ls-tree", "-r", "-z", "--name-only", "--full-tree", commit])
        .ok()?;
    Some(longest_of(out.split(|byte| *byte == 0)))
}

/// [`long_path_refusal`] for the tree at `tree`, read from the repository
/// under Windows only: its `core.longpaths` and the longest name of
/// `commit`. Nothing is asked of git elsewhere.
fn long_path_check(repo: &Repo, tree: &Path, commit: &str) -> Option<AppError> {
    if !cfg!(windows) {
        return None;
    }
    if sets_longpaths(repo) {
        return None;
    }
    let longest = longest_name(repo, commit)?;
    long_path_refusal(units(&tree.to_string_lossy()), longest, false, true)
}

/// What the launch refuses before anything starts, where builders work in
/// parallel: a folder git cannot be given ([`path_refusal`]), then, under
/// Windows, a tree of one of `tasks` that would pass the path limit
/// ([`long_path_refusal`]). A folder with no repository the app reads is not
/// refused here: the first tree says why.
#[must_use]
pub fn launch_refusal(parallel: i64, tree: &str, tasks: &[&str]) -> Option<AppError> {
    if let Some(refused) = path_refusal(parallel, tree, cfg!(windows)) {
        return Some(refused);
    }
    if parallel <= 0 || !cfg!(windows) {
        return None;
    }
    let root = Path::new(tree);
    let deepest = tasks
        .iter()
        .filter_map(|task| layout::path_of(root, task))
        .max_by_key(|path| units(&path.to_string_lossy()))?;
    let repo = Repo::open(root, None).ok()?;
    long_path_check(&repo, &deepest, "HEAD")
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
    // Before the row and before git touches the disk: a tree git could only
    // make in part is refused by name (Windows, no `core.longpaths`).
    if let Some(refused) =
        layout::path_of(&root_path, task).and_then(|tree| long_path_check(&repo, &tree, &head))
    {
        return Err(refused);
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
                if let Err(error) = add_worktree(data, &row) {
                    // A path too long fails the same way every time: the row
                    // is given up, never left `creating` for a replay to
                    // meet the same failure (audit of the Windows pass, M1).
                    if error.code == LONG_PATH {
                        let reason = format!("{LONG_PATH}: {}", error.message);
                        rows::advance(pool, &row.id, Phase::Creating, Phase::Discarded, &reason)
                            .await?;
                        drop_empty_branch(data, &row);
                    }
                    return Err(error);
                }
            }
            super::merge::kill_here("tree_after_add", &row.root);
            let identity = identity_of(Path::new(&row.root), &row.rel);
            rows::ready(pool, &row.id, identity).await?;
            rows::of_task(pool, &row.task_id)
                .await?
                .ok_or_else(|| AppError::new("code_team_trees_failed", "The tree vanished."))
        }
        Phase::Discarded => given_up_at_creation(&row).map_or(Ok(row), Err),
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

/// The refusal a tree given up at its creation keeps ([`too_long_to_make`]),
/// said again to whoever asks for the tree: git is not asked again.
fn given_up_at_creation(row: &TreeRow) -> Option<AppError> {
    let said = row.reason.strip_prefix(LONG_PATH)?.strip_prefix(": ")?;
    (row.dev.is_empty() && row.ino.is_empty()).then(|| AppError::new(LONG_PATH, said))
}

/// The branch `git worktree add -b` made for a tree given up at its
/// creation, removed while it holds nothing of its own: `update-ref -d` with
/// the base as the old value, so a branch with a commit of its own (one that
/// was there before the row, say) is kept. Best effort: a branch left is
/// empty, nothing is lost.
fn drop_empty_branch(data: &Path, row: &TreeRow) {
    let Ok(repo) = open(Path::new(&row.root), data) else {
        return;
    };
    super::watch::note_ref(Path::new(&row.root), &row.branch);
    let _ = repo.run_raw(
        &[
            "update-ref",
            "-d",
            &format!("refs/heads/{}", row.branch),
            &row.base_commit,
        ],
        None,
        false,
        &[],
    );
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
            let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let again_said = String::from_utf8_lossy(&again.stderr).trim().to_string();
            return Err(too_long_to_make(&said, cfg!(windows))
                .or_else(|| too_long_to_make(&again_said, cfg!(windows)))
                .unwrap_or_else(|| AppError::new("code_team_tree_failed", said)));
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
    // A path the builder made past what Windows allows is refused by name,
    // with its remedy, not in git's words (nothing is committed, the tree is
    // kept).
    let named = |error| too_long_in_turn(error, cfg!(windows));
    // Git's status only warns of a folder it cannot open, and lists nothing
    // under it: the tree is measured first, so a commit never holds part of
    // the turn's work (audit of the Windows pass, pass 2, M1).
    if cfg!(windows) && !sets_longpaths(&repo) {
        if let Some(refused) = made_too_long(&repo, &row.path()) {
            return Err(refused);
        }
    }
    let status = git::status(&repo).map_err(named)?;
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
    git::stage(&repo, &paths, true).map_err(named)?;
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
