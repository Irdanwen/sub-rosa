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

#[cfg(unix)]
fn file_id(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_id(_: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// The identity of the file `path` names, when it has more than one name.
#[cfg(unix)]
#[must_use]
pub fn shared_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
#[must_use]
pub fn shared_id(_: &Path) -> Option<(u64, u64)> {
    None
}

/// Walks `root` for its secret files, within `deadline`. A link is never
/// followed into a folder; a link that points at a secret file or into a
/// credential folder is one.
#[must_use]
pub fn build(root: &Path, deadline: Duration) -> Index {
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
                entries.push(Entry {
                    relative: relative.to_string_lossy().into_owned(),
                    searched: false,
                    id: std::fs::metadata(&path).ok().as_ref().and_then(file_id),
                });
            }
        }
    }
    // What `rg` reads by default: the walk of the `ignore` crate, which is
    // `rg`'s own (hidden files and the project's ignore files skipped).
    if complete && !entries.is_empty() {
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
    Index {
        complete,
        entries,
        root: root.to_path_buf(),
        tracked: OnceLock::new(),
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

/// The project's index: the last one built, rebuilt off the decision when
/// stale; the first one waited for at most [`FIRST_WAIT`], else an empty
/// incomplete index.
#[must_use]
pub fn for_root(root: &Path) -> Arc<Index> {
    // Tests change their toy project between decisions: built each time.
    if cfg!(test) {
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
    let interval = TTL.max(slot.took.saturating_mul(10)).min(MAX_STALE);
    let dirty = slot.dirty.load(std::sync::atomic::Ordering::SeqCst);
    let fresh = !dirty
        && slot
            .index
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() <= interval);
    if !fresh && !slot.building {
        slot.building = true;
        slot.dirty.store(false, std::sync::atomic::Ordering::SeqCst);
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let started = Instant::now();
            let index = Arc::new(build(&root, deadline()));
            let (slots, ready) = &*SLOTS;
            let mut guard = slots
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let slot = guard.entry(root).or_default();
            slot.took = started.elapsed();
            slot.index = Some((Instant::now(), index));
            slot.building = false;
            ready.notify_all();
        });
    }
    let waited = Instant::now();
    loop {
        let slot = guard.entry(root.to_path_buf()).or_default();
        if let Some((_, index)) = &slot.index {
            return index.clone();
        }
        let left = FIRST_WAIT.saturating_sub(waited.elapsed());
        if left.is_zero() {
            return Arc::new(Index::default());
        }
        guard = ready
            .wait_timeout(guard, left)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0;
    }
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
