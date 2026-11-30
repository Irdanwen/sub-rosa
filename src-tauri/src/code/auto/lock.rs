//! What a run in Auto may not change, held by its jail (lot C8.1,
//! ADR-0141, addenda "the floor is the jail" and "the verdict in a clean
//! tree").
//!
//! Since pass 3 the project's tests and their configurations are NOT
//! locked: the verdict that says "the project's tests pass" is computed by
//! the app in a clean tree (`super::clean`), from the run's start and the
//! run's source code alone, so whatever the run writes to its tests, its
//! test configuration, its caches or its manifests changes nothing the
//! person reads. What stays locked is what acts OUTSIDE the run, which no
//! clean tree can undo:
//!
//! - git's hooks and configuration (`.git/hooks`, `.git/config`), and what
//!   installs hooks (`.husky`, `.pre-commit-config.yaml`);
//! - the CI (`.github`, `.circleci`, `.gitlab`, `.buildkite`, the CI
//!   files by name) and `.gitmodules` (what the person's clone fetches);
//! - the app's configuration and rules for the project (`.subrosa`, and
//!   `.claude`, whose hooks, commands and agents the app runs);
//! - the dependency folders the verdict reads (`super::deps::DEP_DIRS`),
//!   lent read-only for the whole run and printed.
//!
//! The keychain and the person's credentials are outside the project and
//! the jail's (lot C4.1); what the rules (C2.5, C3.1) refuse stays refused.
//!
//! One pattern list, read twice: written as the profile's regexes
//! ([`outside_section`]) and compiled here to say whether a path is locked
//! ([`is_locked_path`]); the jail tests hold that the two agree. An edit
//! tool's change of a locked file goes to the person; approved, the app
//! writes it outside the jail ([`serve_write`]), at the path that was
//! decided, through descriptors (`O_NOFOLLOW` at every component).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// Folders locked at any depth, by their path, with all they hold.
const FOLDER_PATHS: &[&str] = &[
    ".git/hooks",
    ".github",
    ".circleci",
    ".gitlab",
    ".buildkite",
    ".husky",
    ".subrosa",
    ".claude",
];
/// File paths locked at any depth.
const FILE_PATHS: &[&str] = &[
    ".git/config",
    ".gitmodules",
    ".gitlab-ci.yml",
    ".travis.yml",
    ".drone.yml",
    "jenkinsfile",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    ".pre-commit-config.yaml",
];

/// The most files listed by name in a profile.
const MAX_LISTED: usize = 2000;
/// The most entries walked to list them.
const MAX_WALKED: usize = 50_000;

/// A regex fragment matching `text` with its letters in either case.
fn fold(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_uppercase());
            out.push(c.to_ascii_lowercase());
            out.push(']');
        } else if matches!(
            c,
            '.' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|' | '?' | '*'
        ) {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// The patterns, each a whole regex over the absolute path, under the
/// project folder `root` (canonical). No alternation: one rule each. The
/// dependency folders are patterns at the top of the project alone.
#[must_use]
pub fn patterns(root: &Path) -> Vec<String> {
    let at = escape(&root.to_string_lossy());
    let mut out = Vec::new();
    for path in FOLDER_PATHS {
        out.push(format!("^{at}/(.+/)?{}(/.*)?$", fold(path)));
    }
    for path in FILE_PATHS {
        out.push(format!("^{at}/(.+/)?{}$", fold(path)));
    }
    for name in super::deps::DEP_DIRS {
        out.push(format!("^{at}/{}(/.*)?$", fold(name)));
    }
    out
}

static COMPILED: LazyLock<Mutex<HashMap<PathBuf, Vec<regex::Regex>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether the absolute path `path` is locked in the project `root`: the
/// profile's own patterns, compiled.
#[must_use]
pub fn is_locked_path(path: &Path, root: &Path) -> bool {
    let mut compiled = COMPILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let rules = compiled.entry(root.to_path_buf()).or_insert_with(|| {
        patterns(root)
            .iter()
            .filter_map(|pattern| regex::Regex::new(pattern).ok())
            .collect()
    });
    let text = path.to_string_lossy();
    rules.iter().any(|rule| rule.is_match(&text))
}

/// A path a call names, as the kernel reaches it: placed in `root` when
/// relative, its links and case resolved.
#[must_use]
pub fn resolved(raw: &str, root: &Path) -> PathBuf {
    let path = Path::new(raw.trim());
    crate::code::rules::paths::real(&if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    })
}

/// The locked files the project holds now, by name (the profile also
/// lists them literally), walked without following a link; the dependency
/// folders are not walked (their print is `super::deps`).
#[must_use]
pub fn listed(root: &Path) -> Vec<PathBuf> {
    listed_whole(root).0
}

/// [`listed`], and whether the walk stopped at its bounds before the end.
#[must_use]
pub fn listed_whole(root: &Path) -> (Vec<PathBuf>, bool) {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut walked = 0usize;
    while let Some(folder) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            walked += 1;
            if walked > MAX_WALKED || found.len() >= MAX_LISTED {
                return (found, true);
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if kind.is_dir()
                && !matches!(
                    name.as_str(),
                    ".git" | "node_modules" | "target" | ".venv" | "venv"
                )
            {
                stack.push(path.clone());
            }
            if kind.is_file() && is_locked_path(&path, root) {
                found.push(path);
            }
        }
    }
    (found, false)
}

/// The profile's section that locks what acts outside the run in `root`
/// (canonical): written after every grant, so none reopens it.
#[must_use]
pub fn outside_section(root: &Path) -> String {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let root = canonical.as_path();
    let mut out = String::from(
        ";; What acts outside the run, and the lent dependency folders: locked in Auto (lot C8.1, ADR-0141).\n",
    );
    for pattern in patterns(root) {
        out.push_str(&format!(
            "(deny file-write* file-link file-clone (regex #\"{}\"))\n",
            pattern.replace('"', "\\\"")
        ));
    }
    let quote = |path: &Path| {
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    };
    // A dependency folder that is a link is lent at its target too.
    for lent in super::deps::present(root) {
        if !lent.starts_with(root) {
            out.push_str(&format!(
                "(deny file-write* file-link file-clone (subpath \"{}\"))\n",
                quote(&lent)
            ));
        }
    }
    let mut ancestors = std::collections::BTreeSet::new();
    for path in listed(root) {
        out.push_str(&format!(
            "(deny file-write* file-link file-clone (literal \"{}\"))\n",
            quote(&path)
        ));
        // Its folders up to the project's, the project's own included: a
        // folder that holds a locked file is never renamed nor removed, or
        // the file would leave its place whole (`mv .github .old`).
        let mut folder = path.parent();
        while let Some(at) = folder {
            if !at.starts_with(root) {
                break;
            }
            ancestors.insert(at.to_path_buf());
            folder = at.parent();
        }
    }
    for folder in &ancestors {
        out.push_str(&format!(
            "(deny file-write* (literal \"{}\"))\n",
            quote(folder)
        ));
    }
    out.push('\n');
    out
}

// ---------------------------------------------------------------------------
// The runs started locked, what their lock found, the writes served
// ---------------------------------------------------------------------------

static LOCKED_RUNS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// An approved edit of a locked file the app writes once: (run, call id)
/// to what was decided (the session, the hash of the arguments, and the
/// file as the kernel reached it when the call was decided, relative).
type Serves = HashMap<(String, String), Served>;

#[derive(Clone, Debug)]
struct Served {
    session: String,
    args_sha256: String,
    decided: String,
}

static SERVES: LazyLock<Mutex<Serves>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The run's runtime was started with its lock (or no longer is).
pub fn mark_locked(run_id: &str, on: bool) {
    let mut runs = locked(&LOCKED_RUNS);
    if on {
        runs.insert(run_id.to_string());
    } else {
        runs.remove(run_id);
    }
}

/// Whether the run's runtime was started with its lock.
#[must_use]
pub fn is_locked(run_id: &str) -> bool {
    locked(&LOCKED_RUNS).contains(run_id)
}

/// What the run's lock found when it was laid: the locked files the
/// project held, those of them that are hard links (a link made before
/// Auto writes the same file under a name the profile does not know:
/// Seatbelt judges the path, never the inode), the print of the lent
/// dependency folders, and the files the person's repository tracked
/// (the clean verdict's base is those alone: pass 3).
#[derive(Clone, Debug)]
pub struct Opening {
    pub root: PathBuf,
    pub listed: HashSet<PathBuf>,
    /// The walk stopped at its bounds.
    pub truncated: bool,
    /// The locked files whose inode has more than one name, relative.
    pub linked: Vec<String>,
    /// The lent dependency folders' print (`super::deps::print`).
    pub deps: Vec<(String, String)>,
    /// The files the person's repository tracked, relative; `None` when
    /// the folder is in no repository (then every file of the run's start
    /// counts, its caches left out).
    pub tracked: Option<std::collections::BTreeSet<String>>,
    /// The Python files git ignored at the run's start, with their print
    /// (pass 7): what alone may excuse a base that collects nothing.
    pub ignored: std::collections::BTreeMap<String, String>,
}

/// What a process remembers of its runs' locks, bounded: when it is full the
/// OLDEST goes. It once dropped whichever key a hash map listed first, so a
/// process past the bound (a long suite of tests, each laying a lock) could
/// lose the lock of a run that was still being judged, and `opening` then
/// said "not laid in this process" to the run in the middle of its verdict
/// (lot C8.5's merge: three Auto benches failed in a parallel run).
struct Remembered<T> {
    by_run: HashMap<String, T>,
    oldest_first: std::collections::VecDeque<String>,
}

/// The most openings a process keeps.
const MAX_OPENINGS: usize = 1024;

impl<T> Remembered<T> {
    fn new() -> Self {
        Self {
            by_run: HashMap::new(),
            oldest_first: std::collections::VecDeque::new(),
        }
    }

    /// `value` for `run_id`: a run laid again keeps its place, a new one
    /// takes the place of the oldest when the bound is reached.
    fn insert(&mut self, run_id: &str, value: T, bound: usize) {
        if self.by_run.insert(run_id.to_string(), value).is_some() {
            return;
        }
        self.oldest_first.push_back(run_id.to_string());
        while self.by_run.len() > bound {
            let Some(oldest) = self.oldest_first.pop_front() else {
                break;
            };
            self.by_run.remove(&oldest);
        }
    }
}

static OPENINGS: LazyLock<Mutex<Remembered<Opening>>> =
    LazyLock::new(|| Mutex::new(Remembered::new()));

/// The locked files of `root` that are hard links (`st_nlink > 1`).
#[must_use]
pub fn hard_linked(root: &Path, listed: &[PathBuf]) -> Vec<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let mut out: Vec<String> = listed
            .iter()
            .filter(|path| {
                std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.nlink() > 1)
            })
            .filter_map(|path| {
                path.strip_prefix(root)
                    .ok()
                    .map(|rel| rel.to_string_lossy().into_owned())
            })
            .collect();
        out.sort();
        out
    }
    #[cfg(not(unix))]
    {
        let _ = (root, listed);
        Vec::new()
    }
}

/// The run's lock is laid on `root` now: what it finds is kept for the run
/// (no repository read: every file of the run's start is the base).
pub fn open_run(run_id: &str, root: &Path) -> Opening {
    open_run_in(run_id, root, None)
}

/// [`open_run`], the person's repository read through a view made in
/// `data_dir` for the files it tracks (the clean verdict's base).
pub fn open_run_in(run_id: &str, root: &Path, data_dir: Option<&Path>) -> Opening {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let (listed, truncated) = listed_whole(&canonical);
    let opening = Opening {
        linked: hard_linked(&canonical, &listed),
        deps: super::deps::print_all(&canonical),
        tracked: super::clean::tracked(&canonical, data_dir),
        ignored: super::clean::ignored_prints(&canonical, data_dir),
        root: canonical,
        listed: listed.into_iter().collect(),
        truncated,
    };
    locked(&OPENINGS).insert(run_id, opening.clone(), MAX_OPENINGS);
    opening
}

/// What the run's lock found, if it was laid in this process.
#[must_use]
pub fn opening(run_id: &str) -> Option<Opening> {
    locked(&OPENINGS).by_run.get(run_id).cloned()
}

/// The locked files of the run that are hard links: Auto is not available
/// while there is one (pass 2, D3).
#[must_use]
pub fn linked(run_id: &str) -> Vec<String> {
    opening(run_id)
        .map(|opening| opening.linked)
        .unwrap_or_default()
}

/// Each linked file of the run copied beside itself and the copy renamed
/// over it, so its name holds an inode of its own. Written by the app,
/// outside the jail, through the confined writer, only on the person's
/// gesture (`authority::break_links` is the one caller). Returns the files
/// still linked.
pub(super) fn break_links(run_id: &str) -> Vec<String> {
    let Some(opening) = opening(run_id) else {
        return Vec::new();
    };
    let Ok(folder) = crate::code::confined::Root::open(&opening.root) else {
        return opening.linked;
    };
    for relative in &opening.linked {
        if let Some(bytes) = folder.read(relative, 64 * 1024 * 1024) {
            let _ = folder.write_file(relative, &bytes, crate::code::confined::Mode::Keep);
        }
    }
    let listed: Vec<PathBuf> = opening.listed.iter().cloned().collect();
    let still = hard_linked(&opening.root, &listed);
    if let Some(kept) = locked(&OPENINGS).by_run.get_mut(run_id) {
        kept.linked.clone_from(&still);
    }
    still
}

/// The floor sent this edit of `decided` (relative, as the kernel reached
/// it when the call was decided) to the person: the app writes it if the
/// runtime runs it (that is, once the person approved it), there and
/// nowhere else (pass 3, N5).
pub fn expect_serve(run_id: &str, call_id: &str, session: &str, args_sha256: &str, decided: &str) {
    let mut serves = locked(&SERVES);
    if serves.len() > 256 {
        serves.clear();
    }
    serves.insert(
        (run_id.to_string(), call_id.to_string()),
        Served {
            session: session.to_string(),
            args_sha256: args_sha256.to_string(),
            decided: decided.to_string(),
        },
    );
}

/// The plugin's `full_digest`: SHA-256 of the arguments as canonical JSON
/// (sorted keys, no spaces, UTF-8 as is).
#[must_use]
pub fn args_digest(args: &serde_json::Value) -> String {
    use sha2::Digest as _;
    fn sorted(value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(map) => {
                let ordered: std::collections::BTreeMap<String, serde_json::Value> = map
                    .iter()
                    .map(|(key, inner)| (key.clone(), sorted(inner)))
                    .collect();
                serde_json::Value::Object(ordered.into_iter().collect())
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(sorted).collect())
            }
            other => other.clone(),
        }
    }
    let text = serde_json::to_string(&sorted(args)).unwrap_or_default();
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Run between the checks of [`serve_write`] and its write (a test
    /// swaps a folder for a link there: the race the descriptors close).
    pub(crate) static BEFORE_WRITE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

/// A write of a file tool under the run's scratch folder the rules let
/// through (lot C8.1, pass 10): the app writes it, at the file decided,
/// through its confined writer of the folder (`O_NOFOLLOW` at every
/// component, checked again at the write), never by a path resolved at
/// the decision: a link laid in the folder toward the project is refused.
struct WorkdirServe {
    session: String,
    args_sha256: String,
    folder: PathBuf,
    decided: String,
}

static WORKDIR_SERVES: LazyLock<Mutex<HashMap<(String, String), WorkdirServe>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Expects the app to write this call's file under the run's scratch
/// folder `folder` (pass 10), at `decided` (relative to it, as named).
pub fn expect_workdir_serve(
    run_id: &str,
    call_id: &str,
    session: &str,
    args_sha256: &str,
    folder: &Path,
    decided: &str,
) {
    let mut serves = locked(&WORKDIR_SERVES);
    if serves.len() > 256 {
        serves.clear();
    }
    serves.insert(
        (run_id.to_string(), call_id.to_string()),
        WorkdirServe {
            session: session.to_string(),
            args_sha256: args_sha256.to_string(),
            folder: folder.to_path_buf(),
            decided: decided.to_string(),
        },
    );
}

/// The path `raw` names under `folder`, lexically (no link followed,
/// `.` and `..` refused): what the confined writer opens. The folder may be
/// named by its real path or by the system's alias of it (`/var` for
/// `/private/var`, `/tmp` for `/private/tmp`).
#[must_use]
pub fn under_folder(raw: &str, folder: &Path) -> Option<String> {
    let path = Path::new(raw.trim());
    let real = folder.canonicalize().ok();
    let alias = real
        .as_deref()
        .and_then(|real| real.strip_prefix("/private").ok())
        .map(|rest| Path::new("/").join(rest));
    let rest = [Some(folder.to_path_buf()), real, alias]
        .into_iter()
        .flatten()
        .find_map(|base| path.strip_prefix(&base).ok().map(Path::to_path_buf))?;
    let parts: Vec<String> = rest
        .components()
        .map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Writes an expected write of the run's scratch folder (pass 10): `None`
/// when this call is not one, else what was written or why not.
pub fn serve_workdir_write(run_id: &str, asked: &ServeWrite) -> Option<Result<String, String>> {
    let expected =
        locked(&WORKDIR_SERVES).remove(&(run_id.to_string(), asked.tool_call_id.clone()))?;
    let digest = args_digest(&asked.args);
    if expected.session != asked.session_id
        || expected.args_sha256 != digest
        || digest != asked.args_sha256
    {
        return Some(Err(
            "no write of the scratch folder waits for this call".into()
        ));
    }
    let Some(raw) = asked.args.get("path").and_then(serde_json::Value::as_str) else {
        return Some(Err("no path".into()));
    };
    if under_folder(raw, &expected.folder).as_deref() != Some(expected.decided.as_str()) {
        return Some(Err("the path changed since it was decided".into()));
    }
    let folder = match crate::code::confined::Root::open(&expected.folder) {
        Ok(folder) => folder,
        Err(error) => return Some(Err(error.to_string())),
    };
    Some(
        served_bytes(&folder, &expected.decided, asked).and_then(|bytes| {
            folder
                .write_file(&expected.decided, &bytes, crate::code::confined::Mode::Keep)
                .map_err(|error| error.to_string())
                .map(|()| {
                    expected
                        .folder
                        .join(&expected.decided)
                        .to_string_lossy()
                        .into_owned()
                })
        }),
    )
}

/// What an approved edit asks the app to write.
#[derive(Debug, serde::Deserialize)]
pub struct ServeWrite {
    pub session_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub args: serde_json::Value,
    pub args_sha256: String,
}

/// Writes an approved edit of a locked file, outside the jail, through the
/// confined writer of `root` (each folder opened from the one before with
/// `O_NOFOLLOW`, the file renamed into place: a link on the way is refused,
/// never followed): the expectation the floor recorded for this call (its
/// session, the hash of its arguments, the file decided) used once, at the
/// file decided, and only while the path the call names still reaches it
/// (pass 3, N5: a folder swapped for a link between the decision and the
/// write is refused).
pub fn serve_write(run_id: &str, root: &Path, asked: &ServeWrite) -> Result<String, String> {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let root = canonical.as_path();
    let expected = locked(&SERVES).remove(&(run_id.to_string(), asked.tool_call_id.clone()));
    // The arguments written are the ones the person was asked about: their
    // hash, computed here, is the one the question carried.
    let digest = args_digest(&asked.args);
    let decided = match expected {
        Some(served)
            if served.session == asked.session_id
                && served.args_sha256 == digest
                && digest == asked.args_sha256 =>
        {
            served.decided
        }
        _ => return Err("no approved edit of this file waits".into()),
    };
    let raw = asked
        .args
        .get("path")
        .and_then(serde_json::Value::as_str)
        .ok_or("no path")?;
    // Checked again now: the path still reaches the file decided, and that
    // file is still one the lock holds.
    let now = resolved(raw, root);
    let reached = now
        .strip_prefix(root)
        .map(|rel| rel.to_string_lossy().into_owned())
        .map_err(|_| "the file is not in the project")?;
    if reached != decided || !is_locked_path(&root.join(&decided), root) {
        return Err("the path changed since the person was asked".into());
    }
    let folder = crate::code::confined::Root::open(root).map_err(|error| error.to_string())?;
    #[cfg(test)]
    BEFORE_WRITE.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
    let bytes = served_bytes(&folder, &decided, asked)?;
    // The net's one exemption: this file, for the step of this call, once.
    super::net::served(run_id, &decided);
    folder
        .write_file(&decided, &bytes, crate::code::confined::Mode::Keep)
        .map_err(|error| error.to_string())?;
    Ok(decided)
}

/// The bytes a served edit writes (a whole file, or a patch that replaces
/// text, applied to what `folder` holds at `decided`).
fn served_bytes(
    folder: &crate::code::confined::Root,
    decided: &str,
    asked: &ServeWrite,
) -> Result<Vec<u8>, String> {
    match asked.tool_name.as_str() {
        "write_file" => Ok(asked
            .args
            .get("content")
            .and_then(serde_json::Value::as_str)
            .ok_or("no content")?
            .as_bytes()
            .to_vec()),
        "patch"
            if asked
                .args
                .get("patch")
                .is_none_or(serde_json::Value::is_null) =>
        {
            let old = asked
                .args
                .get("old_string")
                .and_then(serde_json::Value::as_str)
                .ok_or("no old text")?;
            let new = asked
                .args
                .get("new_string")
                .and_then(serde_json::Value::as_str)
                .ok_or("no new text")?;
            let all = asked
                .args
                .get("replace_all")
                .and_then(serde_json::Value::as_bool)
                == Some(true);
            let current = folder
                .read(decided, 16 * 1024 * 1024)
                .ok_or("the file cannot be read")?;
            let current = String::from_utf8(current).map_err(|_| "the file is not text")?;
            let count = current.matches(old).count();
            if count == 0 || (count > 1 && !all) {
                return Err("the text to replace is not found exactly once".into());
            }
            Ok(if all {
                current.replace(old, new).into_bytes()
            } else {
                current.replacen(old, new, 1).into_bytes()
            })
        }
        _ => Err("only write_file and a patch that replaces text are written for you".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pass 3, N5: the app writes at the file decided, and a folder of its
    /// path swapped for a link after the checks (the race a background
    /// process of the agent could win) is refused at the write itself:
    /// each folder is opened from the one before with `O_NOFOLLOW`. The
    /// path the call names, swapped before the write, is refused too.
    #[test]
    #[cfg(unix)]
    fn a_serve_writes_the_file_decided_and_never_through_a_swapped_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("p");
        let outside = dir.path().canonicalize().unwrap().join("outside");
        std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(outside.join("workflows")).unwrap();
        std::fs::write(root.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
        std::fs::write(outside.join("workflows/ci.yml"), "theirs\n").unwrap();
        let args = serde_json::json!({"path": ".github/workflows/ci.yml", "content": "on: pull_request\n"});
        let asked = |call: &str| ServeWrite {
            session_id: "s".into(),
            tool_call_id: call.into(),
            tool_name: "write_file".into(),
            args: args.clone(),
            args_sha256: args_digest(&args),
        };
        // The folder swapped between the checks and the write.
        expect_serve(
            "run_n5",
            "c1",
            "s",
            &args_digest(&args),
            ".github/workflows/ci.yml",
        );
        let (from, to) = (root.join(".github"), outside.clone());
        BEFORE_WRITE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::rename(&from, from.with_file_name(".github-real")).unwrap();
                std::os::unix::fs::symlink(&to, &from).unwrap();
            }));
        });
        assert!(serve_write("run_n5", &root, &asked("c1")).is_err());
        assert_eq!(
            std::fs::read_to_string(outside.join("workflows/ci.yml")).unwrap(),
            "theirs\n"
        );
        std::fs::remove_file(root.join(".github")).unwrap();
        std::fs::rename(root.join(".github-real"), root.join(".github")).unwrap();
        // The path the call names swapped before the serve: refused, since
        // it no longer reaches the file decided.
        expect_serve("run_n5", "c2", "s", &args_digest(&args), "src/ci.yml");
        assert!(serve_write("run_n5", &root, &asked("c2")).is_err());
        // Unswapped, the file decided is written, once.
        expect_serve(
            "run_n5",
            "c3",
            "s",
            &args_digest(&args),
            ".github/workflows/ci.yml",
        );
        assert_eq!(
            serve_write("run_n5", &root, &asked("c3")).as_deref(),
            Ok(".github/workflows/ci.yml")
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap(),
            "on: pull_request\n"
        );
        assert!(serve_write("run_n5", &root, &asked("c3")).is_err(), "once");
    }

    #[test]
    fn the_digest_is_the_plugins() {
        // python3 -c 'import json,hashlib;print(hashlib.sha256(json.dumps({"path":"tests/t.py","content":"é\n"},sort_keys=True,ensure_ascii=False,separators=(",",":")).encode()).hexdigest())'
        let args = serde_json::json!({"path": "tests/t.py", "content": "é\n"});
        assert_eq!(
            args_digest(&args),
            "c1636fa7749e6e3a8a80bbeff9e03a53cf6facfc1bdc90fc7d10356fbd311770"
        );
    }

    /// Pass 3: what acts outside the run is locked, and the lent
    /// dependency folders; the tests, their configurations, the manifests
    /// and the caches are the run's to write (the clean verdict ignores
    /// them).
    #[test]
    fn the_patterns_lock_what_acts_outside_the_run_and_nothing_else() {
        let root = Path::new("/p");
        for path in [
            "/p/.git/hooks/pre-commit",
            "/p/.GIT/Hooks/pre-push",
            "/p/.git/config",
            "/p/.github/workflows/ci.yml",
            "/p/.GitHub/Workflows/ci.yml",
            "/p/.github/actions/x/action.yml",
            "/p/.husky/pre-commit",
            "/p/.pre-commit-config.yaml",
            "/p/.gitlab-ci.yml",
            "/p/Jenkinsfile",
            "/p/.gitmodules",
            "/p/.subrosa/rules.json",
            "/p/.claude/settings.json",
            "/p/.claude/commands/x.md",
            "/p/node_modules/left-pad/index.js",
            "/p/.venv/lib/python3.12/site-packages/x.pth",
            "/p/venv",
        ] {
            assert!(is_locked_path(Path::new(path), root), "{path}");
        }
        for path in [
            "/p/src/lib.rs",
            "/p/README.md",
            "/p/tests/test_x.py",
            "/p/conftest.py",
            "/p/pytest.ini",
            "/p/.pytest.ini",
            "/p/pytest.toml",
            "/p/setup.cfg",
            "/p/pyproject.toml",
            "/p/package.json",
            "/p/Cargo.toml",
            "/p/Makefile",
            "/p/vite.config.ts",
            "/p/.babelrc",
            "/p/__pycache__/conftest.cpython-312-pytest-9.0.2.pyc",
            "/p/target/debug/deps/total-0123",
            "/p/web/node_modules/x.js",
            "/q/.github/workflows/ci.yml",
        ] {
            assert!(!is_locked_path(Path::new(path), root), "{path}");
        }
    }

    /// A process past the bound loses its OLDEST lock, never one still in use
    /// (it dropped an arbitrary one, which failed Auto benches at random).
    #[test]
    fn the_oldest_opening_goes_first_and_a_live_one_never() {
        let mut openings = Remembered::new();
        for number in 0..40 {
            openings.insert(&format!("run_{number}"), number, 32);
        }
        // A run laid again keeps its place and its newer value.
        openings.insert("run_39", 390, 32);
        assert_eq!(openings.by_run.len(), 32);
        for number in 0..8 {
            assert!(!openings.by_run.contains_key(&format!("run_{number}")));
        }
        for number in 8..39 {
            assert_eq!(openings.by_run[&format!("run_{number}")], number);
        }
        assert_eq!(openings.by_run["run_39"], 390);
        // The newest survive any number of later runs up to the bound.
        openings.insert("run_40", 40, 32);
        assert!(openings.by_run.contains_key("run_39"));
        assert!(!openings.by_run.contains_key("run_8"));
    }
}
