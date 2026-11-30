//! Where a tree is, and what serves it (ADR-0014 addendum of 2026-11-30).
//!
//! A tree's name is its card's id, which the app made (`task_<hex>`): never
//! a word of a model's. Anything else is refused, so no name climbs out of
//! `.subrosa/worktrees`, enters `.git`, or carries a separator.

use std::path::{Component, Path, PathBuf};

/// Where the trees of a folder are, relative to it.
pub const WORKTREES: &str = ".subrosa/worktrees";

/// The longest id a tree is made from.
const MAX_ID: usize = 64;

/// An id the app made: letters, digits, `_` and `-`, bounded, and not a
/// name git or the file system reads specially.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        && !id.starts_with('-')
        && !id.eq_ignore_ascii_case("con")
        && !id.eq_ignore_ascii_case("nul")
}

/// The tree's place under its folder, `/`-separated.
#[must_use]
pub fn rel_of(task: &str) -> Option<String> {
    valid_id(task).then(|| format!("{WORKTREES}/{task}"))
}

/// The tree's branch.
#[must_use]
pub fn branch_of(task: &str) -> Option<String> {
    valid_id(task).then(|| format!("subrosa/team-{task}"))
}

/// The tree's path under `root`.
#[must_use]
pub fn path_of(root: &Path, task: &str) -> Option<PathBuf> {
    rel_of(task).map(|rel| root.join(rel))
}

/// The card a path under `root` is the tree of, read lexically: `None` for
/// anything but exactly `<root>/.subrosa/worktrees/<id>`.
#[must_use]
pub fn task_of(root: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Vec<&str> = rest
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [".subrosa", "worktrees", id] if valid_id(id) => Some((*id).to_string()),
        _ => None,
    }
}

/// Whether the process granted `root` serves a session working in `tree`:
/// both canonical, the tree under the root and not the root itself. The
/// session then asks the process for the SAME folder it was granted (its
/// requirement stays `root`), so ADR-0014's restart-on-mismatch never fires.
#[must_use]
pub fn served_by(root: &Path, tree: &Path) -> bool {
    let (Ok(root), Ok(tree)) = (root.canonicalize(), tree.canonicalize()) else {
        return false;
    };
    // `task_of` is exactly `<root>/.subrosa/worktrees/<id>`: the folder itself
    // is never one.
    tree.starts_with(&root) && task_of(&root, &tree).is_some()
}

/// Where a write `name` (a path a turn wrote, relative to the folder it
/// ran in or absolute) lands, against the tree it belongs to: inside it, or
/// elsewhere. Lexical and strict: `..`, an absolute path out of the tree, a
/// name through `.git`, all land elsewhere. A link is judged by the diff
/// (the file system's answer), never by this.
#[must_use]
pub fn lands_inside(tree: &Path, name: &str) -> bool {
    let path = Path::new(name);
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        tree.join(path)
    };
    let mut depth: i64 = 0;
    let Ok(rest) = full.strip_prefix(tree) else {
        return false;
    };
    for part in rest.components() {
        match part {
            Component::Normal(name) => {
                if name == ".git" {
                    return false;
                }
                depth += 1;
            }
            Component::CurDir => {}
            _ => return false,
        }
    }
    depth > 0
}
