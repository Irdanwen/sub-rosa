//! The secret files a project holds (lot C3.5, second pass): what a read
//! the engine cannot resolve may reach, what a recursive reader goes
//! through, and which a hard link stands for.
//!
//! Built once per project, off the decision, then rebuilt when it is more
//! than [`TTL`] old (the decision keeps using the previous one meanwhile).
//! No cap on entries, so no question asked at random past a count; a
//! build bounded in time ([`BUILD_DEADLINE`]) that does not finish is
//! said to be incomplete, and a decision that needs it asks and holds the
//! model's condition. A decision that finds no index yet waits for the
//! first build at most [`FIRST_WAIT`].
//!
//! Each entry knows whether `rg` would read it by default (not hidden, not
//! ignored by the project's ignore files) and, through git's own list of
//! tracked files, whether git's readers can reach it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How old an index is used before it is rebuilt: at least this, and ten
/// times as long as its last build took (a project of a million entries is
/// not walked again every few seconds), never more than [`MAX_STALE`]. A
/// change the file system reports (a secret's name, an ignore file) makes
/// it stale at once (lot C3.5, third pass).
pub const TTL: Duration = Duration::from_secs(15);
/// The longest an index is used, whatever its build took.
pub const MAX_STALE: Duration = Duration::from_secs(60);
/// The longest one build may take.
pub const BUILD_DEADLINE: Duration = Duration::from_secs(20);
/// How long a decision waits for a project's first index.
pub const FIRST_WAIT: Duration = Duration::from_millis(900);

/// One secret file of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// From the project's folder.
    pub relative: String,
    /// Read by `rg` (and `ag`) without options: not hidden, not ignored.
    pub searched: bool,
    /// The file's identity on disk, for its other names (hard links).
    pub id: Option<(u64, u64)>,
    /// Another name of a secret of the project (a hard link made before
    /// the run), whatever its own name (lot C3.5, fourth pass).
    pub alias: bool,
}

/// The secret files of one project.
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// The walk finished.
    pub complete: bool,
    pub entries: Vec<Entry>,
    /// The project's folder.
    pub root: PathBuf,
    /// The secret files git tracks, from its own list, asked the first
    /// time a git reader needs it; `None` when git could not say (every
    /// entry is then taken as tracked).
    tracked: OnceLock<Option<HashSet<String>>>,
    /// The files that decide what `rg` and git read, as the build saw them
    /// (lot C3.5, fifth pass, D2): checked at each decision, so a change is
    /// seen at once, never only when the file system's event arrives.
    guards: Vec<(PathBuf, Option<Identity>)>,
}

/// A file's identity on disk: modified (nanoseconds), size, inode.
type Identity = (i128, u64, u64);

fn identity(path: &Path) -> Option<Identity> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |at| i128::try_from(at.as_nanos()).unwrap_or(i128::MAX));
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt as _;
        meta.ino()
    };
    #[cfg(not(unix))]
    let inode = 0;
    Some((modified, meta.len(), inode))
}

/// The names that decide what `rg` reads in a folder.
const IGNORE_FILES: &[&str] = &[".gitignore", ".ignore", ".rgignore"];

/// The files whose change changes what `rg` and git read in `root`: the
/// ignore files of each folder `rg` walks (present or not), of the folders
/// above it, git's own exclude list, and the person's global ignore file.
fn guard_paths(root: &Path, walked: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in walked
        .iter()
        .map(PathBuf::as_path)
        .chain(root.ancestors().skip(1))
    {
        for name in IGNORE_FILES {
            out.push(folder.join(name));
        }
    }
    // Not git's index: `git status` rewrites it, and what it tracks is
    // read from git itself, once per index (the watcher sees it change).
    out.push(root.join(".git/info/exclude"));
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    if let Some(config) = config {
        out.push(config.join("git/ignore"));
    }
    out
}

impl Index {
    /// Whether every file that decides what `rg` and git read is as the
    /// build saw it.
    #[must_use]
    pub fn guards_hold(&self) -> bool {
        self.guards
            .iter()
            .all(|(path, seen)| identity(path) == *seen)
    }
}

impl Index {
    /// The entries under `folder` (from the project; empty: all).
    pub fn under<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.iter().filter(move |entry| {
            folder.is_empty()
                || entry.relative == folder
                || entry
                    .relative
                    .strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    /// Whether git can show `entry`'s content from its objects.
    #[must_use]
    pub fn is_tracked(&self, entry: &Entry) -> bool {
        self.tracked
            .get_or_init(|| tracked(&self.root))
            .as_ref()
            .is_none_or(|tracked| tracked.contains(&entry.relative))
    }

    /// The secret this file identity is another name of.
    #[must_use]
    pub fn by_id(&self, id: (u64, u64)) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == Some(id))
    }
}

/// The identity of the file at `path` (`meta` is its metadata): the device
/// and the inode on Unix, the volume and the file index on Windows, where
/// they are asked of an open handle (`GetFileInformationByHandle`, lot C8.3,
/// tenth pass: a second name of a secret is seen there too). `None` where
/// the system tells no identity.
#[cfg(unix)]
fn file_id_at(_path: &Path, meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    Some((meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn file_id_at(path: &Path, meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    if meta.is_dir() {
        return None;
    }
    handle::of(path).map(|info| info.id)
}

#[cfg(not(any(unix, windows)))]
fn file_id_at(_: &Path, _: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// How many names the file at `path` has (`meta` is its metadata): its
/// link count, 1 where the system cannot tell.
#[cfg(unix)]
fn links_at(_path: &Path, meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    meta.nlink()
}

#[cfg(windows)]
fn links_at(path: &Path, meta: &std::fs::Metadata) -> u64 {
    if meta.is_dir() {
        return 1;
    }
    handle::of(path).map_or(1, |info| info.links)
}

#[cfg(not(any(unix, windows)))]
fn links_at(_: &Path, _: &std::fs::Metadata) -> u64 {
    1
}

/// How many names the file at `path` has, not following a link (a link has
/// one): `None` when nothing is there.
#[must_use]
pub fn name_count(path: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return Some(1);
    }
    Some(links_at(path, &meta))
}

/// Whether the file at `path` is one whose names cannot be counted: under
/// Windows a regular file that no handle can be opened on to ask (the
/// attributes alone, every sharing allowed), which is only so when the
/// system denies even that. Its names are then unknown, so it is taken as a
/// secret, as an index that could not list the project is (L365): nothing
/// that cannot be opened for its attributes could be read by the app
/// either, so closing it costs nothing. Never so elsewhere, where `nlink`
/// is asked of the metadata already held.
#[must_use]
pub fn names_unknown(path: &Path) -> bool {
    // Tests: a file this thread's test names is one no handle can be opened
    // on, which no system but Windows lets a test make.
    #[cfg(test)]
    {
        if UNASKABLE.with(|files| files.borrow().iter().any(|file| file == path)) {
            return true;
        }
    }
    #[cfg(windows)]
    {
        let stat = match std::fs::metadata(path) {
            Ok(meta) => Stat::File(meta.is_file()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Stat::File(false),
            // Denied even its attributes: its names are unknown.
            Err(_) => Stat::Denied,
        };
        names_unknown_for(stat, || handle::of(path).is_some())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
thread_local! {
    /// The files this test thread's [`names_unknown`] answers `true` for.
    static UNASKABLE: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What the system said of a path's attributes.
#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
enum Stat {
    /// Its metadata, whether it is a regular file.
    File(bool),
    /// Its attributes were refused.
    Denied,
}

/// The decision of [`names_unknown`]: attributes refused, or a regular file
/// whose handle was not opened. `opened` is asked only of a regular file.
#[cfg(any(windows, test))]
fn names_unknown_for(stat: Stat, opened: impl FnOnce() -> bool) -> bool {
    match stat {
        Stat::Denied => true,
        Stat::File(is_file) => is_file && !opened(),
    }
}

/// The identity of the file `path` names, when it has more than one name.
#[must_use]
pub fn shared_id(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && links_at(path, &meta) > 1)
        .then(|| file_id_at(path, &meta))
        .flatten()
}

/// The identity and the number of names of a file, asked of an open handle
/// (Windows has no `nlink` in the standard library's stable metadata).
#[cfg(windows)]
mod handle {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::path::Path;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    /// `FILE_READ_ATTRIBUTES`: nothing of the file's content is asked.
    const READ_ATTRIBUTES: u32 = 0x0080;
    /// Read, write and delete shared: a file another process holds open
    /// is still asked.
    const SHARE_ALL: u32 = 0x0000_0007;

    pub struct Info {
        /// The volume's serial number and the file's index on it.
        pub id: (u64, u64),
        /// `nNumberOfLinks`.
        pub links: u64,
    }

    pub fn of(path: &Path) -> Option<Info> {
        let file = std::fs::OpenOptions::new()
            .access_mode(READ_ATTRIBUTES)
            .share_mode(SHARE_ALL)
            .open(path)
            .ok()?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is the open file's, alive for the whole call,
        // and `info` is a structure of the size the call writes.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &raw mut info) }.ok()?;
        Some(Info {
            id: (
                u64::from(info.dwVolumeSerialNumber),
                (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            ),
            links: u64::from(info.nNumberOfLinks),
        })
    }
}

/// What a file of more than one name is another name of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OtherName {
    /// A secret of the project, by its name there.
    Project(String),
    /// A file of the home's credential folders.
    Home,
}

/// The secret the file of identity `id` (one of more than one name, from
/// [`shared_id`]) is another name of, whatever its own name (lot C3.5,
/// fourth pass): a secret of the project `index` lists, else a file of the
/// home's credential folders. The decision's rule (the code wiki, lot
/// C8.3, leaves out every file of more than one name instead).
#[must_use]
pub fn secret_named_by(id: (u64, u64), index: Option<&Index>, home: &Path) -> Option<OtherName> {
    if let Some(entry) = index.and_then(|index| index.by_id(id)) {
        return Some(OtherName::Project(entry.relative.clone()));
    }
    home_secret_ids(home)
        .iter()
        .any(|(each, _)| *each == id)
        .then_some(OtherName::Home)
}

/// The regular files under `root` (no link followed, `.git` aside, folders
/// in `skip` left out) that are another name of one of `ids`, within
/// `deadline`; `None` when the walk did not finish.
fn other_names_skipping(
    root: &Path,
    ids: &HashSet<(u64, u64)>,
    deadline: Duration,
    skip: &[PathBuf],
) -> Option<Vec<(PathBuf, (u64, u64))>> {
    let started = Instant::now();
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let Ok(listing) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in listing.flatten() {
            if started.elapsed() > deadline {
                return None;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if entry.file_name() != ".git" && !skip.contains(&path) {
                    stack.push(path);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if links_at(&path, &meta) > 1 {
                if let Some(id) = file_id_at(&path, &meta).filter(|id| ids.contains(id)) {
                    found.push((path, id));
                }
            }
        }
    }
    Some(found)
}

fn other_names(
    root: &Path,
    ids: &HashSet<(u64, u64)>,
    deadline: Duration,
) -> Option<Vec<(PathBuf, (u64, u64))>> {
    other_names_skipping(root, ids, deadline, &[])
}

/// How long the jail's start looks for the other names of a secret.
pub const ALIAS_DEADLINE: Duration = Duration::from_secs(4);

/// The other names a secret has (hard links made before the run), for the
/// jail's kernel to refuse by name (lot C3.5, fourth pass): those in the
/// working folder, and, when a secret of the folder or a file of a
/// credential folder of the home has a name the folder does not hold, those
/// found in the home (its `Library` aside) within [`ALIAS_DEADLINE`]. A
/// name not found in time is said in the log.
#[must_use]
pub fn aliases(working_dir: Option<&Path>, home: &Path) -> Vec<PathBuf> {
    let started = Instant::now();
    let mut out = Vec::new();
    // Each identity, with how many names it has not been found under yet.
    let mut missing: HashMap<(u64, u64), u64> = HashMap::new();
    if let Some(root) = working_dir {
        let index = build_unsearched(root, ALIAS_DEADLINE);
        for entry in &index.entries {
            let Some(id) = entry.id else { continue };
            if entry.alias {
                out.push(root.join(&entry.relative));
                continue;
            }
            let named = root.join(&entry.relative);
            let Ok(meta) = std::fs::metadata(&named) else {
                continue;
            };
            // Its names, less those the folder holds.
            let here = index.entries.iter().filter(|e| e.id == Some(id)).count() as u64;
            missing.insert(id, links_at(&named, &meta).saturating_sub(here));
        }
    }
    // A file of the home's credential folders: all its names, its own
    // among them (the walk below finds it too).
    for (id, others) in home_secret_ids(home) {
        missing.entry(id).or_insert(others + 1);
    }
    missing.retain(|_, left| *left > 0);
    if missing.is_empty() {
        return out;
    }
    let ids: HashSet<(u64, u64)> = missing.keys().copied().collect();
    let mut skip = vec![home.join("Library")];
    skip.extend(working_dir.map(Path::to_path_buf));
    let left = ALIAS_DEADLINE.saturating_sub(started.elapsed());
    match other_names_skipping(home, &ids, left, &skip) {
        Some(found) => {
            for (path, id) in found {
                if let Some(left) = missing.get_mut(&id) {
                    *left = left.saturating_sub(1);
                }
                // A secret's own name is refused already.
                if !super::secret_names::is_secret_path(&path) && !out.contains(&path) {
                    out.push(path);
                }
            }
            if missing.values().any(|left| *left > 0) {
                tracing::warn!(
                    "code rules: a secret has another name outside the home's reach (its Library, another volume); the jail does not refuse that name"
                );
            }
        }
        None => tracing::warn!(
            "code rules: the home was not walked in time for the other names of a secret; the jail does not refuse those it did not find"
        ),
    }
    out
}

/// The files of the home's credential folders that have more than one
/// name, with how many other names each has.
fn home_secret_ids(home: &Path) -> Vec<((u64, u64), u64)> {
    let mut out = Vec::new();
    for folder in super::secret_names::FOLDERS {
        let mut stack = vec![home.join(folder)];
        while let Some(dir) = stack.pop() {
            let Ok(listing) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in listing.flatten().take(4096) {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if stack.len() < 64 {
                        stack.push(entry.path());
                    }
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                let path = entry.path();
                if kind.is_file() && links_at(&path, &meta) > 1 {
                    if let Some(id) = file_id_at(&path, &meta) {
                        out.push((id, links_at(&path, &meta) - 1));
                    }
                }
            }
        }
    }
    out
}

/// Whether the file at `path` is another name of a file of the home's
/// credential folders (a hard link to `~/.ssh/id_work`).
#[must_use]
pub fn names_a_home_secret(path: &Path, home: &Path) -> bool {
    shared_id(path).is_some_and(|id| secret_named_by(id, None, home) == Some(OtherName::Home))
}

/// Whether `relative`, a file of the project at `root`, is a secret file by
/// C3.5's rule, the one the decisions apply: its name (written, or the one
/// a link at it leads to), or, for a file with more than one name, another
/// name of a secret of the project or of the home's credential folders (a
/// hard link made before the run). An index that could not list the whole
/// project takes such a file as a secret: it fails closed (lot C8.5,
/// second pass, B3).
#[must_use]
pub fn file_is_secret(root: &Path, relative: &Path, home: &Path) -> bool {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let named = root.join(relative);
    let real = named.canonicalize().unwrap_or_else(|_| named.clone());
    if super::secrets::is_secret(Some(relative), &real, Some(&root)) {
        return true;
    }
    let Some(id) = shared_id(&real) else {
        return names_unknown(&real);
    };
    let index = for_root(&root);
    !index.complete || secret_named_by(id, Some(&index), home).is_some()
}

/// Walks `root` for its secret files, within `deadline`. A link is never
/// followed into a folder; a link that points at a secret file or into a
/// credential folder is one.
#[must_use]
pub fn build(root: &Path, deadline: Duration) -> Index {
    build_with(root, deadline, true)
}

/// [`build`] without asking what `rg` reads.
fn build_unsearched(root: &Path, deadline: Duration) -> Index {
    build_with(root, deadline, false)
}

fn build_with(root: &Path, deadline: Duration, searched_too: bool) -> Index {
    let started = Instant::now();
    let mut entries = Vec::new();
    // Each folder with whether it was reached through a link (then its
    // files are judged by where they really are too), each real folder
    // walked once: `grep -R` and `rg -L` follow links to folders.
    let mut stack = vec![(root.to_path_buf(), false)];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    if let Ok(real) = root.canonicalize() {
        seen.insert(real);
    }
    let mut complete = true;
    let mut shared = false;
    'walk: while let Some((folder, via_link)) = stack.pop() {
        let Ok(listing) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in listing.flatten() {
            if started.elapsed() > deadline {
                complete = false;
                break 'walk;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            if entry.file_name() == ".git" {
                continue;
            }
            if kind.is_dir() {
                stack.push((path, via_link));
                continue;
            }
            let target = (kind.is_symlink() || via_link)
                .then(|| std::fs::canonicalize(&path).ok())
                .flatten();
            if kind.is_symlink() && target.as_ref().is_some_and(|t| t.is_dir()) {
                let target = target.unwrap_or_default();
                // A link into a credential folder is a secret itself.
                if super::secret_names::is_secret_path(&target.join("x")) {
                    entries.push(Entry {
                        relative: relative.to_string_lossy().into_owned(),
                        searched: false,
                        id: None,
                        alias: false,
                    });
                }
                if seen.insert(target) {
                    stack.push((path, true));
                }
                continue;
            }
            let secret = super::secret_names::is_secret_path(relative)
                || target
                    .as_deref()
                    .is_some_and(super::secret_names::is_secret_path);
            if secret {
                let meta = std::fs::metadata(&path).ok();
                if meta.as_ref().is_some_and(|meta| links_at(&path, meta) > 1) {
                    shared = true;
                }
                entries.push(Entry {
                    relative: relative.to_string_lossy().into_owned(),
                    searched: false,
                    id: meta.as_ref().and_then(|meta| file_id_at(&path, meta)),
                    alias: false,
                });
            }
        }
    }
    // A secret with more than one name: its other names in the project are
    // secrets too, whatever they are called (S1, a hard link made before
    // the run). Walked again only then, so a project without one pays
    // nothing.
    if complete && shared {
        let ids: HashSet<(u64, u64)> = entries.iter().filter_map(|entry| entry.id).collect();
        let known: HashSet<String> = entries.iter().map(|e| e.relative.clone()).collect();
        let left = deadline.saturating_sub(started.elapsed());
        match other_names(root, &ids, left) {
            Some(found) => {
                for (path, id) in found {
                    let Ok(relative) = path.strip_prefix(root) else {
                        continue;
                    };
                    let relative = relative.to_string_lossy().into_owned();
                    if !known.contains(&relative) {
                        entries.push(Entry {
                            relative,
                            searched: false,
                            id: Some(id),
                            alias: true,
                        });
                    }
                }
            }
            None => complete = false,
        }
    }
    // What `rg` reads by default: the walk of the `ignore` crate, which is
    // `rg`'s own (hidden files and the project's ignore files skipped).
    let mut walked: Vec<PathBuf> = vec![root.to_path_buf()];
    if searched_too && complete && !entries.is_empty() {
        let mut searched = HashSet::new();
        // `rg`'s own walk: its `.rgignore` too, which outranks the others.
        for found in ignore::WalkBuilder::new(root)
            .add_custom_ignore_filename(".rgignore")
            .build()
            .flatten()
        {
            if started.elapsed() > deadline {
                // Not known: every entry is taken as searched.
                searched = entries.iter().map(|e| e.relative.clone()).collect();
                break;
            }
            if found.file_type().is_some_and(|kind| kind.is_dir()) {
                walked.push(found.path().to_path_buf());
            }
            if let Ok(relative) = found.path().strip_prefix(root) {
                let relative = relative.to_string_lossy();
                if entries.iter().any(|entry| entry.relative == relative) {
                    searched.insert(relative.into_owned());
                }
            }
        }
        for entry in &mut entries {
            entry.searched = searched.contains(&entry.relative);
        }
    }
    entries.sort_by(|a, b| a.relative.cmp(&b.relative));
    walked.dedup();
    let guards = if searched_too {
        guard_paths(root, &walked)
            .into_iter()
            .map(|path| {
                let seen = identity(&path);
                (path, seen)
            })
            .collect()
    } else {
        Vec::new()
    };
    Index {
        complete,
        entries,
        root: root.to_path_buf(),
        tracked: OnceLock::new(),
        guards,
    }
}

/// The secret files git tracks in `root`, from `git ls-files` under the
/// app's confined git; `None` when git cannot say.
#[cfg(desktop)]
fn tracked(root: &Path) -> Option<HashSet<String>> {
    if root.as_os_str().is_empty() {
        return None;
    }
    // Run from the project's folder, which may sit inside a larger
    // repository: git lists what it tracks under it, from it. Not a
    // repository, or git cannot say: `None`, every entry taken as tracked.
    let output = crate::hermes_bridge::jailed_git::run_within(
        root,
        &["ls-files", "-z"],
        Duration::from_secs(5),
    )
    .ok()?;
    if !output.status.success() {
        // Not a repository: git's readers read nothing here.
        let said = String::from_utf8_lossy(&output.stderr).to_lowercase();
        return said.contains("not a git repository").then(HashSet::new);
    }
    Some(
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .filter(|name| super::secret_names::is_secret_path(Path::new(name)))
            .collect(),
    )
}

#[cfg(not(desktop))]
fn tracked(_: &Path) -> Option<HashSet<String>> {
    None
}

#[cfg(test)]
thread_local! {
    /// A build deadline for this test thread's decisions.
    pub static TEST_DEADLINE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// The deadline of a build (a test may set its own).
fn deadline() -> Duration {
    #[cfg(test)]
    {
        if let Some(deadline) = TEST_DEADLINE.with(std::cell::Cell::get) {
            return deadline;
        }
    }
    BUILD_DEADLINE
}

#[derive(Default)]
struct Slot {
    index: Option<(Instant, Arc<Index>)>,
    building: bool,
    /// How long the last build took.
    took: Duration,
    /// The file system reported a change that matters since the last build.
    dirty: Arc<std::sync::atomic::AtomicBool>,
    /// Changes seen so far, and the count the index in `index` was started
    /// after: an index older than a change is not what the project holds.
    changes: u64,
    built_after: u64,
    /// The project's watcher, kept as long as the slot.
    #[cfg(desktop)]
    watcher: Option<notify::RecommendedWatcher>,
}

/// Whether a changed path matters to the index: a secret's name, a name
/// an ignore file, or git's index (what it tracks).
#[must_use]
pub fn change_matters(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    super::secret_names::is_secret_path(path)
        || matches!(
            name.as_str(),
            ".gitignore" | ".ignore" | ".rgignore" | "exclude" | "index"
        )
}

/// A watcher of `root` that sets `dirty` on a change that matters.
#[cfg(desktop)]
fn watch(
    root: &Path,
    dirty: Arc<std::sync::atomic::AtomicBool>,
) -> Option<notify::RecommendedWatcher> {
    use notify::Watcher as _;
    let handler = move |result: notify::Result<notify::Event>| {
        let matters = match result {
            Ok(event) => event.paths.iter().any(|path| change_matters(path)),
            // A watcher that lost events: what changed is not known.
            Err(_) => true,
        };
        if matters {
            dirty.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    };
    let mut watcher = notify::recommended_watcher(handler).ok()?;
    watcher.watch(root, notify::RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

static SLOTS: LazyLock<(Mutex<HashMap<PathBuf, Slot>>, Condvar)> =
    LazyLock::new(|| (Mutex::new(HashMap::new()), Condvar::new()));

#[cfg(test)]
thread_local! {
    /// This test thread's decisions use the index cache of production.
    pub static TEST_CACHE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A pause added to every build, for a test to catch a decision during
/// one (milliseconds).
#[cfg(test)]
pub static TEST_BUILD_PAUSE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether the project's watcher reported a change not yet read (tests).
#[cfg(test)]
#[must_use]
pub fn reported_change(root: &Path) -> bool {
    SLOTS
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(root)
        .is_some_and(|slot| slot.dirty.load(std::sync::atomic::Ordering::SeqCst))
}

/// The project's index: the last one built, rebuilt off the decision when
/// stale. The first one is waited for at most [`FIRST_WAIT`], else an
/// empty incomplete index. After a change the file system reported (a
/// secret's name, an ignore file), the index built before it is not used:
/// the rebuild is waited for as long, else the decision gets the old
/// entries marked incomplete, so every secret may be read (lot C3.5,
/// fourth pass, S5).
#[must_use]
pub fn for_root(root: &Path) -> Arc<Index> {
    // Tests change their toy project between decisions: built each time.
    #[cfg(test)]
    let cached = TEST_CACHE.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let cached = true;
    if !cached {
        return Arc::new(build(root, deadline()));
    }
    let (slots, ready) = &*SLOTS;
    let mut guard = slots
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let slot = guard.entry(root.to_path_buf()).or_default();
    #[cfg(desktop)]
    if slot.watcher.is_none() {
        slot.watcher = watch(root, slot.dirty.clone());
    }
    if slot.dirty.swap(false, std::sync::atomic::Ordering::SeqCst) {
        slot.changes += 1;
    }
    // An ignore file changed since the build, whatever the file system has
    // said so far (D2).
    let stale = slot.built_after == slot.changes
        && slot
            .index
            .as_ref()
            .is_some_and(|(_, index)| !index.guards_hold());
    if stale {
        slot.changes += 1;
    }
    let interval = TTL.max(slot.took.saturating_mul(10)).min(MAX_STALE);
    let current = slot.built_after == slot.changes;
    let fresh = current
        && slot
            .index
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() <= interval);
    if !fresh && !slot.building {
        start_build(slot, root);
    }
    let waited = Instant::now();
    loop {
        let slot = guard.entry(root.to_path_buf()).or_default();
        let current = slot.built_after == slot.changes;
        let late = waited.elapsed() >= FIRST_WAIT;
        match &slot.index {
            Some((_, index)) if current => return index.clone(),
            Some((_, index)) if late => {
                return Arc::new(Index {
                    complete: false,
                    entries: index.entries.clone(),
                    root: index.root.clone(),
                    tracked: OnceLock::new(),
                    guards: Vec::new(),
                })
            }
            None if late => return Arc::new(Index::default()),
            _ => {}
        }
        // The build that finished started before the change: the next one.
        if !slot.building {
            start_build(slot, root);
        }
        let left = FIRST_WAIT.saturating_sub(waited.elapsed());
        guard = ready
            .wait_timeout(guard, left.max(Duration::from_millis(1)))
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0;
    }
}

/// Starts a build of `root`'s index off the decision, for the changes
/// seen so far.
fn start_build(slot: &mut Slot, root: &Path) {
    slot.building = true;
    let after = slot.changes;
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let started = Instant::now();
        #[cfg(test)]
        std::thread::sleep(Duration::from_millis(
            TEST_BUILD_PAUSE.load(std::sync::atomic::Ordering::SeqCst),
        ));
        let index = Arc::new(build(&root, deadline()));
        let (slots, ready) = &*SLOTS;
        let mut guard = slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let slot = guard.entry(root).or_default();
        slot.took = started.elapsed();
        slot.index = Some((Instant::now(), index));
        slot.built_after = after;
        slot.building = false;
        ready.notify_all();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lot C3.5, R7: what a file system event about the project makes stale.
    #[test]
    fn a_change_to_a_secret_or_an_ignore_file_matters() {
        for path in [
            "/p/.env",
            "/p/config/.env.local",
            "/p/.gitignore",
            "/p/.rgignore",
            "/p/.git/index",
            "/p/.git/info/exclude",
        ] {
            assert!(change_matters(Path::new(path)), "{path}");
        }
        for path in ["/p/src/main.rs", "/p/README.md"] {
            assert!(!change_matters(Path::new(path)), "{path}");
        }
    }
}

/// A file's other names are counted and seen on every system (lot C8.3,
/// tenth pass): Unix asks `nlink`, Windows asks the open handle. A hard
/// link is made without a privilege on both.
#[cfg(test)]
mod names_tests {
    use super::*;

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        (tmp, root)
    }

    #[test]
    fn a_regular_file_that_cannot_be_asked_for_its_names_is_taken_as_a_secret() {
        // The decision, on every system: a file, no handle opened.
        assert!(names_unknown_for(Stat::File(true), || false));
        assert!(!names_unknown_for(Stat::File(true), || true));
        assert!(names_unknown_for(Stat::Denied, || true));
        // Not a regular file (a folder, a missing one): nothing to count,
        // and the handle is never asked.
        assert!(!names_unknown_for(Stat::File(false), || panic!("asked")));
        // A readable file is never taken so, and nothing is asked off
        // Windows.
        let (_tmp, root) = folder();
        std::fs::write(root.join("open.txt"), b"1").unwrap();
        assert!(!names_unknown(&root.join("open.txt")));
        assert!(!names_unknown(&root.join("missing.txt")));
        assert!(!names_unknown(&root));
        assert!(!file_is_secret(
            &root,
            Path::new("open.txt"),
            &root.join("home")
        ));
    }

    /// `file_is_secret` asks `names_unknown` of a file with one name (L365):
    /// a file whose names cannot be asked is a secret there, the same file
    /// readable is not.
    #[test]
    fn a_file_whose_names_are_unknown_is_a_secret_to_the_decision_itself() {
        let (_tmp, root) = folder();
        std::fs::write(root.join("a.txt"), b"1").unwrap();
        std::fs::write(root.join("b.txt"), b"1").unwrap();
        let home = root.join("home");
        let real = |name: &str| root.join(name).canonicalize().unwrap();
        UNASKABLE.with(|files| files.borrow_mut().push(real("a.txt")));
        assert!(file_is_secret(&root, Path::new("a.txt"), &home));
        assert!(!file_is_secret(&root, Path::new("b.txt"), &home));
        UNASKABLE.with(|files| files.borrow_mut().clear());
        assert!(!file_is_secret(&root, Path::new("a.txt"), &home));
    }

    #[test]
    fn a_file_with_one_name_has_none_shared() {
        let (_tmp, root) = folder();
        std::fs::write(root.join("one.txt"), b"1").unwrap();
        assert_eq!(name_count(&root.join("one.txt")), Some(1));
        assert_eq!(shared_id(&root.join("one.txt")), None);
        assert_eq!(name_count(&root.join("missing.txt")), None);
    }

    #[test]
    fn a_hard_link_is_another_name_with_the_same_identity() {
        let (_tmp, root) = folder();
        std::fs::write(root.join("a.txt"), b"1").unwrap();
        std::fs::hard_link(root.join("a.txt"), root.join("b.txt")).unwrap();
        assert_eq!(name_count(&root.join("a.txt")), Some(2));
        assert_eq!(name_count(&root.join("b.txt")), Some(2));
        let a = shared_id(&root.join("a.txt")).expect("a has two names");
        assert_eq!(shared_id(&root.join("b.txt")), Some(a));
        // Another file of its own never shares it.
        std::fs::write(root.join("c.txt"), b"1").unwrap();
        assert_eq!(shared_id(&root.join("c.txt")), None);
        // A folder has no such identity.
        assert_eq!(shared_id(&root), None);
    }

    #[test]
    fn a_second_name_of_a_secret_is_a_secret_whatever_it_is_called() {
        let (_tmp, root) = folder();
        let home = root.join("home");
        std::fs::create_dir_all(root.join("project/keys")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let project = root.join("project");
        std::fs::write(project.join("keys/id_rsa"), b"SECRET").unwrap();
        std::fs::write(project.join("plain.txt"), b"plain").unwrap();
        std::fs::hard_link(project.join("keys/id_rsa"), project.join("logo.png")).unwrap();
        assert!(file_is_secret(&project, Path::new("keys/id_rsa"), &home));
        assert!(
            file_is_secret(&project, Path::new("logo.png"), &home),
            "a hard link to a secret went unseen"
        );
        assert!(!file_is_secret(&project, Path::new("plain.txt"), &home));
    }

    #[test]
    fn a_second_name_of_a_file_of_a_credential_folder_of_the_home_is_a_secret() {
        let (_tmp, root) = folder();
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::create_dir_all(root.join("project")).unwrap();
        std::fs::write(home.join(".ssh/id_work"), b"SECRET").unwrap();
        std::fs::hard_link(home.join(".ssh/id_work"), root.join("project/deploy.txt")).unwrap();
        assert!(file_is_secret(
            &root.join("project"),
            Path::new("deploy.txt"),
            &home
        ));
    }

    /// An index that could not list the whole project takes a file of more
    /// than one name as a secret: it fails closed (lot C8.5, second pass,
    /// B3), on every system.
    #[test]
    fn an_index_that_did_not_finish_takes_a_file_of_two_names_as_a_secret() {
        let (_tmp, root) = folder();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("a.txt"), b"plain").unwrap();
        std::fs::write(project.join("alone.txt"), b"plain").unwrap();
        std::fs::hard_link(project.join("a.txt"), project.join("b.txt")).unwrap();
        // A whole index: nothing marks either name.
        assert!(!file_is_secret(&project, Path::new("b.txt"), &home));
        TEST_DEADLINE.with(|cell| cell.set(Some(Duration::ZERO)));
        let two_names = file_is_secret(&project, Path::new("b.txt"), &home);
        let one_name = file_is_secret(&project, Path::new("alone.txt"), &home);
        TEST_DEADLINE.with(|cell| cell.set(None));
        assert!(two_names, "an unfinished index let a second name go");
        assert!(!one_name, "a file of one name was taken for a secret");
    }
}
