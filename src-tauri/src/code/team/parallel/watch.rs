//! A write outside a task's tree is seen (lot C7.7, ADR-0014 addendum).
//!
//! The jail already confines a builder to its own folder where there is one
//! (macOS, Linux); this is the second line, and the only one where there is
//! none. The app takes the shadow store's snapshot (`timeline::Store`, which
//! reads no filter and runs no program) of the person's folder, of the turn's
//! own tree and of EVERY other tree before a turn, and the same after. It is
//! the diff of the file system's own answer, so a link, a `..`, an absolute
//! path or another tree's folder are seen alike, whatever name the writer
//! used.
//!
//! Who wrote is not asked of the file system, so a change is attributed to a
//! turn by what that turn may have done:
//!
//! - **a tree no turn of its task has open** (idle) may not change at all,
//!   whoever's turn is open: it is compared with the snapshot kept at the end
//!   of its own last turn (the chain, `Line.detail.treeEnd`), so a change
//!   made while nothing of its own ran is seen at the next turn that looks
//!   (any turn, its own next start, or its merge), however long ago;
//! - **a tree with a turn open** changes by that turn's own hand, so a change
//!   in it counts against ANOTHER turn only for a file outside that tree's
//!   principal scope (a task that leaves its scope is paused by the plan
//!   anyway, so it is never a false alarm). A write into a live neighbour's
//!   tree at a place of ITS scope cannot be told from its own: where there is
//!   a jail, the jail refuses it; this is said, not hidden;
//! - **the turn's own tree** may change, but a file outside its principal
//!   scope is the scope's exit, the plan's pause (plan, section 8).
//!
//! The git folder is not tracked by a snapshot: what git reads of it to
//! decide what to run, what to follow and what to ignore is printed whole
//! ([`git_print`]) and compared. That list is what the app's trusted git
//! already neutralizes or refuses (`repo_git::NEUTRAL`, `repo_git::inspect`):
//! the configuration (`core.hooksPath`, `include.path`, `core.fsmonitor`,
//! `core.sshCommand`, filters, `diff.external` are all keys of it), a
//! worktree's configuration and layout files, the hooks, `info/` (attributes,
//! ignore rules, sparse checkout), `objects/info/` (`alternates`), `shallow`,
//! `packed-refs`, `HEAD` and every ref, the branches of the OTHER cards
//! included (the turn's own branch and the refs the app's own git moves
//! meanwhile are not changes: [`note_ref`]). The
//! print is taken at the START and kept in the marks: nothing the git
//! folder says at the end (an `info/exclude` an agent rewrote to hide its
//! write) decides what was compared.
//!
//! What the watch does NOT see, said here and not hidden (audit of C7.7, D3):
//!
//! - a write into a path the person's repository ignores (`target/`, an
//!   `.env`): the snapshot reads what git tracks or lists, so an ignored path
//!   is outside it. Where there is a jail it is refused; elsewhere it is not
//!   seen. A merge never overwrites such a file either (a path the task
//!   changes that exists untracked in the person's folder is refused);
//! - a write into `.subrosa/` outside `worktrees/<card>` (the trees' parent);
//! - the `.git` FILE of a tree, its own or a neighbour's (the file that says
//!   where its git folder is): a tree whose `.git` points elsewhere is refused
//!   by the repository check (`repo_git::inspect`) the moment git is asked
//!   about it, and at the merge, but not named by a turn's end;
//! - a file an `include.path` of the configuration names that lies outside
//!   the git folder, or inside a place the print does not go (the print holds
//!   the configuration FILE, whose text names the include, but not the
//!   included file);
//! - `worktrees/<other>/info/sparse-checkout` (only a worktree's rule files
//!   are printed: `HEAD`, `config.worktree`, `commondir`, `gitdir`, `locked`);
//! - `objects/` (loose objects and packs): the print does not go into it, only
//!   into `objects/info/`;
//! - `worktrees/<other>/hooks/` and every file of a linked worktree's folder
//!   that is not one of its five rule files (audit of C7.7, pass 2, B4);
//! - a file the repository ignores that a task made and that the tree's
//!   cleanup then erases: it is not merged, and not an escape either. The
//!   cleanup says it in the card's log ([`super::clean::ignored_sentence`]),
//!   for ignored FILES (a build folder is not listed);
//! - a write into a branch of another card that the app's own git moved during
//!   the SAME turn (the app's moves are skipped by name, noted before they are
//!   made): it cannot be told from the app's own. The true reach of that limit
//!   (audit of C7.7, pass 2, B3): the window is the writer's WHOLE turn, not an
//!   instant, and with N builders the app commits on the other cards' branches
//!   all along it, so every branch of another card the app moved in that turn
//!   is covered by it; one the app moved in an EARLIER turn is not;
//! - the person's own branch, on any turn in which the app merged: it is
//!   excused for the whole turn (the merge moves it). The next merge catches
//!   it, since it refuses a branch that is not where the loop left it
//!   ([`super::merge::Sent::BaseMoved`]). Where there is no jail (Linux,
//!   Windows) nothing else stands in the way of that write; where the person's
//!   branch moved in a turn without a merge of the app, it IS seen.
//!
//! A change of the configuration or of `info/attributes` is seen at the turn's
//! end (the card is paused) and again at the merge, which is refused while
//! they differ from the first turn's start ([`rules_changed`]); a merge driver
//! the configuration names is never run (the merge is refused first).
//!
//! What a merge of the app's own wrote in the person's folder is not an
//! escape: [`note_merge`] records the names, and a branch the merge moved is
//! skipped by name. A change the person makes by hand during a turn IS seen
//! (the pilot looks, and the card goes on).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::schedule::outside;
use crate::code::timeline::{LeftOutWhy, Store, TIMELINE_DIR};
use crate::domain::types::AppError;

/// A tree as the watch needs it: its card, its folder, its principal scope,
/// whether a turn of its card is open, and what its own last turn left.
#[derive(Clone, Debug)]
pub struct Watched {
    pub task: String,
    pub folder: PathBuf,
    pub scope: Vec<String>,
    pub live: bool,
    pub last_end: Option<String>,
}

/// What was seen at a turn's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// The person's tree (the granted folder, trees left out).
    pub main: String,
    /// The git folder's print, taken now and never read again at the end.
    pub git: BTreeMap<String, String>,
    /// The turn's own tree.
    pub own: String,
    /// Every other tree, by card.
    pub others: BTreeMap<String, String>,
    /// How many merges the app had made when the marks were taken.
    pub merges: usize,
    /// The branch the loop merges into, which a merge of the app moves.
    pub main_ref: String,
    /// How many refs the app's own git had made or moved when the marks were
    /// taken (a branch of another card is judged, but not these).
    #[serde(default)]
    pub app_refs: usize,
    /// What the snapshot of the person's tree and of each other tree could
    /// not record at the start (a file over the size the store keeps, a
    /// folder with too many files, a file git could not add), by place.
    /// What it cannot record it cannot compare: a NEW one is a failure to
    /// check, never nothing.
    #[serde(default)]
    pub left: BTreeMap<String, BTreeSet<String>>,
}

/// A write that is not the turn's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Escape {
    /// `main`, `git`, `scope`, or the card whose tree it was.
    pub place: String,
    pub names: Vec<String>,
}

impl Escape {
    #[must_use]
    pub fn sentence(&self) -> String {
        let names = self
            .names
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        match self.place.as_str() {
            "main" => crate::tr!(
                "The turn wrote outside its tree, in your folder ({names}).",
                names = names
            ),
            "git" => crate::tr!(
                "The turn changed your repository's own files ({names}).",
                names = names
            ),
            "scope" => crate::tr!(
                "The turn wrote outside its task's scope ({names}).",
                names = names
            ),
            "chain" => crate::tr!(
                "This task's tree changed while no turn of its own was open ({names}).",
                names = names
            ),
            "limit" => crate::tr!("The tree cannot be checked whole: {names}.", names = names),
            _ => crate::tr!(
                "The turn wrote in the tree of another task ({names}).",
                names = names
            ),
        }
    }
}

/// What a turn's end found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub escapes: Vec<Escape>,
    /// The turn's own tree as it stands: the chain's next link.
    pub own_end: String,
}

/// What the app's merges changed, folder by folder: a merge in one folder is
/// no business of a turn in another.
type Merged = Vec<(String, BTreeSet<String>)>;
static MERGES: LazyLock<Mutex<Merged>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The app merged into `root`: these names changed in the person's tree by
/// its own hand.
pub fn note_merge(root: &Path, names: BTreeSet<String>) {
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((root.to_string_lossy().into_owned(), names));
}

/// The refs the app's own git made, moved or deleted, folder by folder: a
/// tree's branch made, committed on or dropped by the app is no business of a
/// turn that runs meanwhile. Noted BEFORE the write, so a print taken between
/// the note and the write skips it too.
type Refs = Vec<(String, String)>;
static REFS: LazyLock<Mutex<Refs>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The app is about to make, move or delete `branch` (`subrosa/team-<card>`)
/// in the repository at `root`.
pub fn note_ref(root: &Path, branch: &str) {
    REFS.lock().unwrap_or_else(PoisonError::into_inner).push((
        root.to_string_lossy().into_owned(),
        format!("refs/heads/{branch}"),
    ));
}

fn refs_made(root: &Path) -> usize {
    let root = root.to_string_lossy();
    REFS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(folder, _)| *folder == root)
        .count()
}

fn refs_since(root: &Path, count: usize) -> BTreeSet<String> {
    let root = root.to_string_lossy();
    REFS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(folder, _)| *folder == root)
        .skip(count)
        .map(|(_, name)| name.clone())
        .collect()
}

fn merged_since(root: &Path, count: usize) -> BTreeSet<String> {
    let root = root.to_string_lossy();
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(folder, _)| *folder == root)
        .skip(count)
        .flat_map(|(_, names)| names.iter().cloned())
        .collect()
}

fn merges_made(root: &Path) -> usize {
    let root = root.to_string_lossy();
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(folder, _)| *folder == root)
        .count()
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_team_watch_failed", error.to_string())
}

fn open(data: &Path, folder: &Path) -> Result<Store, AppError> {
    Store::open(&data.join(TIMELINE_DIR), folder).map_err(|e| failed(e.message))
}

/// The snapshot of a folder, as a tree id of the shadow store.
pub fn snapshot_of(data: &Path, folder: &Path) -> Result<String, AppError> {
    open(data, folder)?
        .snapshot()
        .map_err(|e| failed(e.message))
}

/// A snapshot of a folder with what it left out, as "why:path" keys (a
/// reason about a git folder's place is not a hole).
fn snapshot_left(
    data: &Path,
    folder: &Path,
) -> Result<(Store, String, BTreeSet<String>), AppError> {
    let store = open(data, folder)?;
    let taken = store.snapshot_taken().map_err(|e| failed(e.message))?;
    let left = taken
        .left_out
        .iter()
        // What the store could not record for want of room or of git's
        // answer (the reasons about a git folder's own place are the store's
        // own bookkeeping of it, read by its git print).
        .filter(|left| {
            matches!(
                left.why,
                LeftOutWhy::Whole
                    | LeftOutWhy::OverCap
                    | LeftOutWhy::NotAdded
                    | LeftOutWhy::Large
                    | LeftOutWhy::Complained
            )
        })
        .map(|left| format!("{:?}:{}", left.why, left.path))
        .collect();
    Ok((store, taken.tree, left))
}

/// The most entries a git folder's print holds, and the deepest folder it
/// goes into. Past either, the print is NOT partial: it is refused (a closed
/// failure, never a shorter list taken for the whole), so a turn that makes
/// fifty thousand files or a folder deeper than this cannot blind the next
/// look.
pub const MAX_PRINT: usize = 50_000;
pub const MAX_DEPTH: usize = 12;

/// Whether a file of the git folder moves with the app's own git (the folder
/// of the app's branches, an index, a log): never printed, never counted
/// against the cap, never gone into. The branches inside `refs/heads/subrosa/`
/// ARE printed: a write into another card's branch is seen, and only the
/// refs the app moved itself ([`note_ref`]) and the turn's own branch are
/// left out of the comparison.
fn app_owned(name: &str) -> bool {
    name.starts_with("logs/")
        || (name.starts_with("worktrees/")
            && name.matches('/').count() >= 2
            && !worktree_rule(name))
}

/// A file of a linked worktree's folder that tells git what to run or where
/// the tree is (never its index or its logs, which the app's own git moves).
fn worktree_rule(name: &str) -> bool {
    matches!(
        name.rsplit('/').next(),
        Some("HEAD" | "config.worktree" | "commondir" | "gitdir" | "locked")
    )
}

/// What of the git folder git reads to decide what to run, what to follow and
/// what to ignore, printed file by file (a link by its text, never followed).
/// See the module for the list and why. `Err` says why the print cannot be
/// made whole (too many entries, too deep, a folder or a file that cannot be
/// read): the caller treats that as a failure to check, never as nothing.
pub fn git_print(common_dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for name in ["config", "config.worktree", "HEAD", "shallow", "commondir"] {
        print_entry(&common_dir.join(name), name, &mut out, 0)?;
    }
    for folder in ["info", "hooks", "objects/info", "refs", "modules"] {
        print_entry(&common_dir.join(folder), folder, &mut out, 0)?;
    }
    print_packed_refs(&common_dir.join("packed-refs"), &mut out)?;
    // A linked worktree's folder is read for its rule files alone: its index
    // and its logs are the app's own git's.
    let worktrees = common_dir.join("worktrees");
    if let Some(ids) = listing(&worktrees, "worktrees")? {
        put(&mut out, "worktrees", "dir".into())?;
        for id in ids {
            let label = format!("worktrees/{}", id.to_string_lossy());
            put(&mut out, &label, "dir".into())?;
            for file in ["HEAD", "config.worktree", "commondir", "gitdir", "locked"] {
                let rule = format!("{label}/{file}");
                print_entry(&worktrees.join(&id).join(file), &rule, &mut out, 2)?;
            }
        }
    }
    Ok(out)
}

/// The most a `packed-refs` file may hold before the print is refused.
pub const MAX_PACKED_BYTES: u64 = 16 * 1024 * 1024;

fn is_object_id(word: &str) -> bool {
    matches!(word.len(), 40 | 64) && word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The packed refs, read as git reads them and kept entry by entry
/// (`packed-refs:<ref>` is the commit, `packed-refs#header` the header line,
/// `packed-refs#order` the refs in the file's order), so that the file can be
/// rebuilt from the print ([`packed_text`]) and compared byte by byte, the
/// refs the app moved left out. Anything git would read differently, or that
/// the print could not rebuild to the very bytes it read, is a failure to
/// check, never a shorter list: a name twice, a `#` line that is not the
/// first, a `^` line with no ref before it (or a second one), a line with no
/// commit, a commit that is not 40 or 64 hexadecimal digits, a carriage
/// return, a blank line, a missing final newline, refs out of order under a
/// header that says `sorted`, bytes that are not UTF-8, a link or a file
/// that is not a plain one, a file over [`MAX_PACKED_BYTES`].
fn print_packed_refs(path: &Path, out: &mut BTreeMap<String, String>) -> Result<(), String> {
    let name = "packed-refs";
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(limit(&format!("an entry cannot be read ({error})"), name)),
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path)
            .map(|target| target.to_string_lossy().into_owned())
            .map_err(|error| limit(&format!("a link cannot be read ({error})"), name))?;
        return put(out, name, format!("link:{target}"));
    }
    if !meta.is_file() {
        return Err(limit("packed refs that are not a plain file", name));
    }
    if meta.len() > MAX_PACKED_BYTES {
        return Err(limit("packed refs too large to check the tree", name));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|error| limit(&format!("a file cannot be read ({error})"), name))?;
    // What was opened is the plain file that was looked at, not a swap.
    let opened = file
        .metadata()
        .map_err(|error| limit(&format!("a file cannot be read ({error})"), name))?;
    if !opened.is_file() || opened.len() > MAX_PACKED_BYTES {
        return Err(limit("packed refs that are not a plain file", name));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(file, MAX_PACKED_BYTES + 1),
        &mut bytes,
    )
    .map_err(|error| limit(&format!("a file cannot be read ({error})"), name))?;
    if bytes.len() as u64 > MAX_PACKED_BYTES {
        return Err(limit("packed refs too large to check the tree", name));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| limit("packed refs that are not UTF-8", name))?;
    if text.contains('\r') {
        return Err(limit("a carriage return in packed refs", name));
    }
    let mut last: Option<String> = None;
    let mut peeled_last = false;
    let mut order: Vec<&str> = Vec::new();
    let mut sorted = false;
    for (index, line) in text.lines().enumerate() {
        if line.starts_with('#') {
            if index != 0 {
                return Err(limit("a comment line in the middle of packed refs", name));
            }
            sorted = line.split_whitespace().any(|word| word == "sorted");
            put(out, "packed-refs#header", line.to_string())?;
            continue;
        }
        if let Some(peeled) = line.strip_prefix('^') {
            let (Some(key), false) = (&last, peeled_last) else {
                return Err(limit("a peeled line with no ref before it", name));
            };
            if !is_object_id(peeled) {
                return Err(limit("a packed ref cannot be read", name));
            }
            if let Some(value) = out.get_mut(key) {
                value.push('^');
                value.push_str(peeled);
            }
            peeled_last = true;
            continue;
        }
        let Some((oid, ref_name)) = line.split_once(' ') else {
            return Err(limit("a packed ref cannot be read", name));
        };
        if !is_object_id(oid) || ref_name.is_empty() {
            return Err(limit("a packed ref cannot be read", name));
        }
        let key = format!("packed-refs:{ref_name}");
        if out.contains_key(&key) {
            return Err(limit("a ref named twice in packed refs", ref_name));
        }
        if sorted && order.last().is_some_and(|before| *before >= ref_name) {
            return Err(limit(
                "packed refs out of the order their header says",
                ref_name,
            ));
        }
        put(out, &key, oid.to_string())?;
        order.push(ref_name);
        last = Some(key);
        peeled_last = false;
    }
    put(out, "packed-refs#order", order.join("\n"))?;
    // What the print holds must give the very bytes it read.
    let mut again = BTreeMap::new();
    again.extend(
        out.iter()
            .filter(|(key, _)| key.starts_with("packed-refs:") || key.starts_with("packed-refs#"))
            .map(|(key, value)| (key.clone(), value.clone())),
    );
    if packed_text(&again, &|_| false).as_deref() != Some(text.as_str()) {
        return Err(limit(
            "packed refs that cannot be read back as written",
            name,
        ));
    }
    Ok(())
}

/// The file the print stands for, without the refs `skip` names (by their
/// key, `packed-refs:<ref>`): the header, then every ref in the file's
/// order with its peeled line. `None` when the print is not of a file.
fn packed_text(print: &BTreeMap<String, String>, skip: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut text = String::new();
    if let Some(header) = print.get("packed-refs#header") {
        text.push_str(header);
        text.push('\n');
    }
    let order = print.get("packed-refs#order").map_or("", String::as_str);
    for ref_name in order.split('\n').filter(|name| !name.is_empty()) {
        let key = format!("packed-refs:{ref_name}");
        let value = print.get(&key)?;
        if skip(&key) {
            continue;
        }
        let (oid, peeled) = value
            .split_once('^')
            .map_or((value.as_str(), None), |(o, p)| (o, Some(p)));
        text.push_str(&format!("{oid} {ref_name}\n"));
        if let Some(peeled) = peeled {
            text.push_str(&format!("^{peeled}\n"));
        }
    }
    Some(text)
}

fn limit(what: &str, name: &str) -> String {
    format!("{what} at {name}")
}

/// One entry kept: counted when it is put, so what is not kept costs nothing.
fn put(out: &mut BTreeMap<String, String>, name: &str, value: String) -> Result<(), String> {
    if out.len() >= MAX_PRINT && !out.contains_key(name) {
        return Err(limit("too many files to check the tree", name));
    }
    out.insert(name.to_string(), value);
    Ok(())
}

/// The names in a folder, sorted; `None` when it is not there. Any other
/// failure, an entry that cannot be read included, is a failure to check.
fn listing(path: &Path, name: &str) -> Result<Option<Vec<std::ffi::OsString>>, String> {
    let dir = match std::fs::read_dir(path) {
        Ok(dir) => dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(limit(&format!("a folder cannot be read ({error})"), name)),
    };
    let mut names = Vec::new();
    for entry in dir {
        let entry =
            entry.map_err(|error| limit(&format!("a folder cannot be read ({error})"), name))?;
        names.push(entry.file_name());
        if names.len() > MAX_PRINT {
            return Err(limit("too many files to check the tree", name));
        }
    }
    names.sort();
    Ok(Some(names))
}

fn print_entry(
    path: &Path,
    name: &str,
    out: &mut BTreeMap<String, String>,
    depth: usize,
) -> Result<(), String> {
    if app_owned(name) {
        return Ok(());
    }
    if depth > MAX_DEPTH {
        return Err(limit("a folder too deep to check the tree", name));
    }
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(limit(&format!("an entry cannot be read ({error})"), name)),
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path)
            .map(|target| target.to_string_lossy().into_owned())
            .map_err(|error| limit(&format!("a link cannot be read ({error})"), name))?;
        put(out, name, format!("link:{target}"))
    } else if meta.is_dir() {
        // The folder of the app's branches is the app's own to make and to
        // empty, so it is not an entry; what is in it is.
        if name != "refs/heads/subrosa" {
            put(out, name, "dir".to_string())?;
        }
        let Some(children) = listing(path, name)? else {
            return Ok(());
        };
        for child in children {
            let label = format!("{name}/{}", child.to_string_lossy());
            print_entry(&path.join(&child), &label, out, depth + 1)?;
        }
        Ok(())
    } else if meta.is_file() {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(limit(&format!("a file cannot be read ({error})"), name)),
        };
        let digest: String = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        put(out, name, digest)
    } else {
        Ok(())
    }
}

/// The names of the git folder that differ: changed, or new, or taken away.
/// What lies under `worktrees/` that is new or gone is the app's own git
/// making and clearing a tree; a rule file of a worktree that stood at the
/// start and changed is not.
#[must_use]
pub fn print_changes(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
    skip: &[&str],
) -> Vec<String> {
    let skipped = |name: &str| skip.contains(&name);
    // What is under a linked worktree's folder is judged only while that
    // folder stands on both sides: a tree the app's git made or cleared
    // meanwhile is not a change.
    let apart = |name: &str| -> bool {
        if name == "worktrees" {
            return true;
        }
        let Some(rest) = name.strip_prefix("worktrees/") else {
            return false;
        };
        let folder = format!("worktrees/{}", rest.split('/').next().unwrap_or_default());
        !(before.contains_key(&folder) && after.contains_key(&folder))
    };
    // The file of packed refs is the last net: rebuilt from each side without
    // the refs the app moved, the two must be the same bytes. Any difference
    // left (an order, a header, an entry no excuse covers) is a write. A link
    // on either side is one whenever it differs.
    let linked = |map: &BTreeMap<String, String>| {
        map.get("packed-refs")
            .is_some_and(|value| value.starts_with("link:"))
    };
    let mut changed = BTreeSet::new();
    let without = |key: &str| skipped(key);
    let (was_text, now_text) = (packed_text(before, &without), packed_text(after, &without));
    // A print that cannot be rebuilt is never taken for one that did not move.
    let same = matches!((&was_text, &now_text), (Some(was), Some(now)) if was == now);
    if !same
        || (before.get("packed-refs") != after.get("packed-refs")
            && (linked(before) || linked(after)))
    {
        changed.insert("packed-refs".to_string());
    }
    for (name, was) in before {
        if skipped(name) || name == "packed-refs" || name == "packed-refs#order" {
            continue;
        }
        match after.get(name) {
            Some(now) if now == was => {}
            None if apart(name) => {}
            _ => {
                changed.insert(name.clone());
            }
        }
    }
    for name in after.keys() {
        if skipped(name)
            || name == "packed-refs"
            || name == "packed-refs#order"
            || before.contains_key(name)
            || apart(name)
        {
            continue;
        }
        changed.insert(name.clone());
    }
    changed.into_iter().collect()
}

fn common_dir(root: &Path) -> PathBuf {
    root.join(".git")
}

/// The files of the git folder that decide what a merge may run: the
/// configuration (a merge driver, a filter, an include) and the attributes
/// (which file goes to which driver).
pub const MERGE_RULES: [&str; 3] = ["config", "config.worktree", "info/attributes"];

/// What the git folder's merge rules say now, printed like the rest.
pub fn rules_print(common_dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for name in MERGE_RULES {
        print_entry(&common_dir.join(name), name, &mut out, 0)?;
    }
    Ok(out)
}

/// The merge rules that are not what the first turn of the loop saw
/// (`start` is a turn's print, taken at its start and kept in its marks).
/// A print that cannot be made is said as a failure to check, never as
/// nothing: the names come back either way, and the merge is refused.
#[must_use]
pub fn rules_changed(common_dir: &Path, start: &BTreeMap<String, String>) -> Vec<String> {
    let now = match rules_print(common_dir) {
        Ok(now) => now,
        Err(why) => return vec![why],
    };
    let before: BTreeMap<String, String> = start
        .iter()
        .filter(|(name, _)| MERGE_RULES.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    print_changes(&before, &now, &[])
}

/// Takes the marks of a turn that runs in `own`: the person's tree, the git
/// folder, the turn's own tree and every tree of `others`.
pub fn take(
    data: &Path,
    root: &Path,
    own: &Path,
    others: &[Watched],
    main_ref: &str,
) -> Result<Marks, AppError> {
    let (_, main, main_left) = snapshot_left(data, root)?;
    let mut marked = BTreeMap::new();
    let mut left = BTreeMap::from([("main".to_string(), main_left)]);
    for other in others {
        let (_, tree, gaps) = snapshot_left(data, &other.folder)?;
        marked.insert(other.task.clone(), tree);
        left.insert(other.task.clone(), gaps);
    }
    let git = git_print(&common_dir(root)).map_err(|why| {
        let _ = why;
        AppError::new(
            "code_team_watch_limit",
            "Too many files, or too deep a folder, to check the tree: the task is paused.",
        )
    })?;
    Ok(Marks {
        main,
        git,
        own: snapshot_of(data, own)?,
        others: marked,
        merges: merges_made(root),
        main_ref: main_ref.to_string(),
        app_refs: refs_made(root),
        left,
    })
}

fn names(
    store: &Store,
    from: &str,
    to: &str,
    skip: &BTreeSet<String>,
) -> Result<Vec<String>, AppError> {
    Ok(store
        .diff(from, to)
        .map_err(|e| failed(e.message))?
        .into_keys()
        .filter(|name| !skip.contains(name))
        .collect())
}

/// What a trees's own chain says it should be now, and what it is: the names
/// that differ since the snapshot its own last turn left (`last_end`).
pub fn chain_gap(data: &Path, folder: &Path, last_end: &str) -> Result<Vec<String>, AppError> {
    let store = open(data, folder)?;
    let now = store.snapshot().map_err(|e| failed(e.message))?;
    names(&store, last_end, &now, &BTreeSet::new())
}

/// What was written outside the turn's own tree since `marks`, and the
/// turn's own tree as it stands now.
pub fn escapes(
    data: &Path,
    root: &Path,
    own: &Path,
    own_scope: &[String],
    others: &[Watched],
    marks: &Marks,
) -> Result<Seen, AppError> {
    let mut found = Vec::new();
    let skip = merged_since(root, marks.merges);
    let (store, now, main_left) = snapshot_left(data, root)?;
    let unseen = |place: &str, now: &BTreeSet<String>| -> Vec<String> {
        let before = marks.left.get(place);
        now.iter()
            .filter(|key| before.is_none_or(|was| !was.contains(*key)))
            .cloned()
            .collect()
    };
    let gaps = unseen("main", &main_left);
    if !gaps.is_empty() {
        found.push(Escape {
            place: "limit".into(),
            names: gaps,
        });
    }
    let changed = names(&store, &marks.main, &now, &skip)?;
    if !changed.is_empty() {
        found.push(Escape {
            place: "main".into(),
            names: changed,
        });
    }
    // The app's own merges move the branch they merge into and may pack refs.
    let mut moved: Vec<String> = if merges_made(root) == marks.merges {
        Vec::new()
    } else {
        vec![
            marks.main_ref.clone(),
            format!("packed-refs:{}", marks.main_ref),
        ]
    };
    // The refs the app's own git made, moved or dropped meanwhile (another
    // card's tree made, committed on or cleared), and the turn's own branch
    // (it is the tree's own).
    let app_moved = refs_since(root, marks.app_refs);
    for name in app_moved {
        moved.push(format!("packed-refs:{name}"));
        moved.push(name);
    }
    if let Some(branch) =
        super::layout::task_of(root, own).and_then(|id| super::layout::branch_of(&id))
    {
        moved.push(format!("refs/heads/{branch}"));
        moved.push(format!("packed-refs:refs/heads/{branch}"));
    }
    let moved: Vec<&str> = moved.iter().map(String::as_str).collect();
    let git = match git_print(&common_dir(root)) {
        Ok(after) => print_changes(&marks.git, &after, &moved),
        Err(why) => {
            // The print cannot be made whole: that is a failure to check, and
            // never taken for nothing changed.
            found.push(Escape {
                place: "limit".into(),
                names: vec![why],
            });
            Vec::new()
        }
    };
    if !git.is_empty() || crate::code::repo_git::inspect(root).is_err() {
        let mut named = git;
        if named.is_empty() {
            named.push("the repository's layout".into());
        }
        found.push(Escape {
            place: "git".into(),
            names: named,
        });
    }
    for other in others {
        let Some(before) = marks.others.get(&other.task) else {
            continue;
        };
        let (store, at, other_left) = snapshot_left(data, &other.folder)?;
        let gaps = unseen(&other.task, &other_left);
        if !gaps.is_empty() {
            found.push(Escape {
                place: "limit".into(),
                names: gaps,
            });
        }
        // An idle tree is held to the chain (what its own last turn left),
        // falling back on what this turn saw; a live tree's own writes are
        // its own, so only what is outside its scope counts against this turn.
        let from = if other.live {
            before.as_str()
        } else {
            other.last_end.as_deref().unwrap_or(before.as_str())
        };
        let changed: Vec<String> = names(&store, from, &at, &BTreeSet::new())?
            .into_iter()
            .filter(|name| !other.live || outside(&other.scope, name))
            .collect();
        if !changed.is_empty() {
            found.push(Escape {
                place: other.task.clone(),
                names: changed,
            });
        }
    }
    let store = open(data, own)?;
    let own_end = store.snapshot().map_err(|e| failed(e.message))?;
    let left: Vec<String> = names(&store, &marks.own, &own_end, &BTreeSet::new())?
        .into_iter()
        .filter(|name| outside(own_scope, name))
        .collect();
    if !left.is_empty() {
        found.push(Escape {
            place: "scope".into(),
            names: left,
        });
    }
    Ok(Seen {
        escapes: found,
        own_end,
    })
}
