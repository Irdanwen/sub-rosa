//! Git on the person's repository, read only and never running what the
//! repository configures (ADR-0124, addenda of 2026-10-24 and 2026-10-26).
//!
//! The working folder is writable by the agent, its `.git` included: the
//! configuration (which names programs git starts and can move the working
//! tree), the index (whose names git trusts when it reads the working
//! tree), the refs, the objects and their `info/alternates`. So the app
//! never lets git read those for itself. Every command on the person's
//! repository runs in a [`View`]: a git folder of the app's own, under the
//! app's data folder, whose configuration, `HEAD` and index the app writes
//! (the index rebuilt from `HEAD` by `read-tree`, which refuses a name that
//! climbs out or enters `.git`), borrowing only the repository's objects,
//! over the working tree the app found itself ([`locate`]). The commit is
//! resolved by the app from the refs files, read without following a link
//! ([`head_of`]). A repository whose layout points outside itself (a
//! `gitdir:` or `commondir` that is not a linked worktree's or a
//! submodule's, alternates) is no repository to the app: it fails closed.
//! Every command has `GIT_DIR` set (a view, the shadow store, or a git
//! folder that cannot exist), so git never discovers a repository by itself.
//! The overrides travel in `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` /
//! `GIT_CONFIG_VALUE_<n>`, key and value apart, never as `-c key=value`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

/// The settings that start a program, neutralized in the command's scope.
const NEUTRAL: &[(&str, &str)] = &[
    ("core.fsmonitor", "false"),
    ("core.useBuiltinFSMonitor", "false"),
    ("core.untrackedCache", "false"),
    ("core.sshCommand", "false"),
    ("core.pager", "cat"),
    ("core.editor", "false"),
    ("protocol.allow", "never"),
    ("credential.helper", ""),
    ("gpg.program", "false"),
    ("submodule.recurse", "false"),
    ("diff.ignoreSubmodules", "all"),
    ("status.submoduleSummary", "false"),
    // Never needed (every command names its git folder, `GIT_DIR`), and
    // kept in depth: no folder is ever a bare repository by itself.
    ("safe.bareRepository", "explicit"),
    // A signature check names a program by the signature's own format
    // (audit of P5, D2): never shown, and every verifier off. In depth
    // only: on macOS the profile's closed list of programs (`repo_git_jail`)
    // is what keeps any program a configuration names from starting.
    ("log.showSignature", "false"),
    ("gpg.ssh.program", "false"),
    ("gpg.x509.program", "false"),
    ("gpg.ssh.defaultKeyCommand", "false"),
    ("core.askPass", ""),
    ("sequence.editor", "false"),
];

pub(crate) fn null_device() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}

/// The variables that could point git at another repository or another
/// program than the one the app means, removed from every command.
const SCRUBBED_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_EXTERNAL_DIFF",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_EXEC_PATH",
    "GIT_TEMPLATE_DIR",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_ATTR_SOURCE",
    "GIT_INDEX_VERSION",
    "GIT_QUARANTINE_PATH",
    "GIT_NO_REPLACE_OBJECTS",
];

/// A bare git with the scrubbed environment and `overrides` in the
/// command's configuration scope (key and value apart, see the module).
/// `global_config`: a global configuration the APP wrote (for a view that
/// wants the person's ignore rules); never the person's own file, which
/// git does not read (`repo_git_global`). Without one, git reads none, and
/// no global ignore file either.
fn base(global_config: Option<&Path>, overrides: &[(String, String)], jail: &Jail) -> Command {
    let mut command = jail::git_program(jail);
    // The app's one closed list of variables (`child_env::closed`), never
    // its environment minus a denylist (audit of P5, D6). Windows needs its
    // system variables to start a process at all: there, the denylists.
    #[cfg(unix)]
    crate::child_env::closed(&mut command);
    #[cfg(not(unix))]
    crate::child_env::scrub(&mut command);
    for name in SCRUBBED_ENV {
        command.env_remove(name);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C")
        // `refs/replace/` would swap one object for another on every read.
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        // A git folder that cannot exist: a command the caller does not
        // point at one finds none, rather than discovering one from the
        // current folder (which may be the agent's).
        .env("GIT_DIR", no_git_dir())
        .stdin(Stdio::null());
    command.env(
        "GIT_CONFIG_GLOBAL",
        global_config.map_or_else(|| PathBuf::from(null_device()), plain_path),
    );
    let mut all: Vec<(String, String)> = NEUTRAL
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    all.push(("core.hooksPath".to_string(), null_device().to_string()));
    if global_config.is_none() {
        // Not even git's default global ignore file under the XDG folder:
        // the app reads it itself (`repo_git_global`).
        all.push(("core.excludesFile".to_string(), null_device().to_string()));
    }
    all.extend(overrides.iter().cloned());
    command.env("GIT_CONFIG_COUNT", all.len().to_string());
    for (index, (key, value)) in all.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), key)
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    crate::win_console::hide_console(&mut command);
    command
}

/// `EXDEV`: a hard link across volumes.
fn libc_exdev() -> i32 {
    #[cfg(unix)]
    {
        libc::EXDEV
    }
    #[cfg(not(unix))]
    {
        17
    }
}

/// A path no git folder can be at (under the null device, which is no
/// folder), the `GIT_DIR` of a command that must find none: a path in a
/// temporary folder could be made by the agent.
fn no_git_dir() -> PathBuf {
    Path::new(null_device()).join("none")
}

/// The filter drivers a configuration query (`base`, its `GIT_DIR` set)
/// sees.
fn drivers_listed(mut query: Command) -> Vec<String> {
    let Ok(output) = query
        .args(["config", "-z", "--name-only", "--get-regexp", r"^filter\."])
        .output_timed()
    else {
        return Vec::new();
    };
    let mut drivers: Vec<String> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|key| std::str::from_utf8(key).ok())
        .map(|key| key.trim_end_matches('\n'))
        .filter_map(|key| key.strip_prefix("filter."))
        .filter_map(|rest| rest.rsplit_once('.').map(|(name, _)| name.to_string()))
        .filter(|name| !name.is_empty())
        .collect();
    drivers.sort();
    drivers.dedup();
    drivers
}

/// Where a repository around a folder is, found by the app itself: the
/// nearest folder upward holding a `.git` (a folder, or a file naming its
/// git folder), never from what the repository's configuration says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub toplevel: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

/// Why the app will not read the repository around a folder: it then fails
/// closed (the folder is followed as one without git) and says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `.git` is a link, or a file that is not a plain `gitdir:` line.
    GitEntry,
    /// `gitdir:` names a git folder outside the working tree that is not a
    /// linked worktree's or a submodule's.
    ForeignGitDir,
    /// `commondir` other than a linked worktree's.
    ForeignCommonDir,
    /// No objects folder, or one that borrows from elsewhere (`alternates`).
    Objects,
    /// A link somewhere under the git folder's `objects/` or `refs/`, or on
    /// the way to them.
    Link,
    /// The refs are in a reftable, which the app does not read.
    Reftable,
}

impl Refusal {
    /// The short code the review and the council show a sentence for.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Reftable => "reftable",
            _ => "unsafe_layout",
        }
    }
}

/// The canonical path of `path`, written the way git and the rest of the app
/// write one. Under Windows, `std::fs::canonicalize` answers a verbatim path
/// (`\\?\C:\work`), which git does not take as a working tree or a git
/// folder and which never equals the same place written plainly: the layer
/// gave git a path git refused, and compared paths that named one place
/// with two spellings (L362). `dunce` gives the plain spelling when it names
/// the same place, and the verbatim one when only it can. On other systems
/// it is `std::fs::canonicalize`.
pub(crate) fn canonical(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// `path` as git takes one in a variable or a configuration file: a verbatim
/// spelling (`\\?\C:\data\identity-config`, what `canonicalize` gives under
/// Windows) is written plainly where it names the same place. Git for Windows
/// does not open a file by a verbatim path, and answers "unknown error
/// occurred while reading the configuration files" (L362). Unchanged on
/// other systems.
pub(crate) fn plain_path(path: &Path) -> PathBuf {
    dunce::simplified(path).to_path_buf()
}

/// The repository around `folder`, or `None`: no `.git` upward, or one the
/// app will not read ([`inspect`] says why). It fails closed, and never
/// lets git look for one.
#[must_use]
pub fn locate(folder: &Path) -> Option<Location> {
    inspect(folder).ok()
}

/// Why the repository around `folder` is not read, if one is there and it
/// is refused.
#[must_use]
pub fn refusal(folder: &Path) -> Option<Refusal> {
    inspect(folder).err().flatten()
}

/// The repository around `folder`: `Err(None)` when there is none,
/// `Err(Some(why))` when the app will not read it. Everything under the git
/// folder is reached through descriptors, never through a link at any
/// level (`confined::Root`): a link anywhere under `objects/` or `refs/`
/// refuses the repository.
pub fn inspect(folder: &Path) -> Result<Location, Option<Refusal>> {
    let start = canonical(folder).map_err(|_| None)?;
    let mut dir = start.as_path();
    loop {
        let dotgit = dir.join(".git");
        match std::fs::symlink_metadata(&dotgit) {
            Ok(meta) if meta.is_dir() => return location(dir, dotgit),
            Ok(meta) if meta.is_file() => {
                let named = read_regular(&dotgit)
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| {
                        Some(
                            text.lines()
                                .next()?
                                .strip_prefix("gitdir:")?
                                .trim()
                                .to_string(),
                        )
                    })
                    .ok_or(Some(Refusal::GitEntry))?;
                let git_dir = canonical(dir.join(named)).map_err(|_| Some(Refusal::GitEntry))?;
                if !git_dir.starts_with(dir) && !names_back(&git_dir, dir) {
                    return Err(Some(Refusal::ForeignGitDir));
                }
                return location(dir, git_dir);
            }
            // A link named `.git` is not followed.
            Ok(_) => return Err(Some(Refusal::GitEntry)),
            Err(_) => {}
        }
        dir = dir.parent().ok_or(None)?;
    }
}

/// Whether a git folder outside the working tree belongs to it: a linked
/// worktree's (`<common>/worktrees/<name>/gitdir` names `<toplevel>/.git`)
/// or a submodule's (`<enclosing>/.git/modules/...`, the enclosing folder
/// holding the working tree). Neither file is the agent's to write.
fn names_back(git_dir: &Path, toplevel: &Path) -> bool {
    let dotgit = toplevel.join(".git");
    let linked = git_dir.parent().and_then(Path::file_name) == Some("worktrees".as_ref())
        && read_regular(&git_dir.join("gitdir"))
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| canonical(text.trim()).ok())
            .is_some_and(|named| named == dotgit);
    let submodule = git_dir.ancestors().any(|ancestor| {
        ancestor.file_name() == Some("modules".as_ref())
            && ancestor.parent().is_some_and(|dot| {
                dot.file_name() == Some(".git".as_ref())
                    && dot
                        .parent()
                        .is_some_and(|enclosing| toplevel.starts_with(enclosing))
            })
    });
    linked || submodule
}

/// A git folder opened through descriptors: from the working tree's top
/// when it lies inside it (the agent writes there, so no folder on the way
/// may be a link), else from its own path (a folder outside the working
/// tree, not the agent's to write: a linked worktree's or a submodule's).
fn open_git_folder(toplevel: &Path, path: &Path) -> Option<crate::code::confined::Root> {
    match path.strip_prefix(toplevel) {
        Ok(inside) => {
            let inside = inside.to_str()?.replace('\\', "/");
            // A refusal and a missing folder both leave nothing to open
            // here: every caller treats `None` as a refused layout.
            crate::code::confined::Root::open(toplevel)
                .ok()?
                .folder(&inside)
                .ok()
                .flatten()
        }
        Err(_) => crate::code::confined::Root::open(path).ok(),
    }
}

/// Whether anything under `objects/` or `refs/` of the common folder is a
/// link, or `objects/info/alternates` exists: checked when the repository
/// is located, and again right before each command a view runs while it
/// borrows the objects in place (`View::command`).
fn layout_refusal(common: &crate::code::confined::Root) -> Option<Refusal> {
    use crate::code::confined::{Kind, Visit};
    if common.kind("reftable").ok()? != Kind::Missing {
        return Some(Refusal::Reftable);
    }
    if common.kind("objects").ok()? != Kind::Folder {
        return Some(Refusal::Objects);
    }
    if common.kind("objects/info/alternates").ok()? != Kind::Missing {
        return Some(Refusal::Objects);
    }
    for top in ["objects", "refs"] {
        let root = match common.folder(top) {
            Ok(Some(root)) => root,
            Ok(None) if top == "refs" && common.kind("refs").ok()? == Kind::Missing => continue,
            Ok(None) | Err(_) => return Some(Refusal::Link),
        };
        let mut linked = false;
        let walked = root.visit(|found| {
            if found.kind == crate::code::confined::Kind::Link {
                linked = true;
                return Visit::Stop;
            }
            Visit::Descend
        });
        if walked.is_err() || linked {
            return Some(Refusal::Link);
        }
    }
    None
}

fn location(toplevel: &Path, git_dir: PathBuf) -> Result<Location, Option<Refusal>> {
    let git = open_git_folder(toplevel, &git_dir).ok_or(Some(Refusal::Link))?;
    let common_dir = match git.kind("commondir").map_err(|_| Some(Refusal::Link))? {
        crate::code::confined::Kind::Missing => git_dir.clone(),
        _ => {
            let text = git
                .read("commondir", 4096)
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .ok_or(Some(Refusal::ForeignCommonDir))?;
            let common = canonical(git_dir.join(text.trim()))
                .map_err(|_| Some(Refusal::ForeignCommonDir))?;
            // Only a linked worktree's: `<common>/worktrees/<name>`.
            let parent = git_dir.parent().ok_or(Some(Refusal::ForeignCommonDir))?;
            if parent.file_name() != Some("worktrees".as_ref()) || parent.parent() != Some(&common)
            {
                return Err(Some(Refusal::ForeignCommonDir));
            }
            common
        }
    };
    let common = open_git_folder(toplevel, &common_dir).ok_or(Some(Refusal::Link))?;
    if let Some(why) = layout_refusal(&common) {
        return Err(Some(why));
    }
    Ok(Location {
        toplevel: toplevel.to_path_buf(),
        git_dir,
        common_dir,
    })
}

/// A ref name as git writes it: `refs/...`, plain components only.
fn plain_ref(name: &str) -> bool {
    name.starts_with("refs/")
        && name.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('.')
                && !part.ends_with(".lock")
                && part
                    .bytes()
                    .all(|byte| byte > b' ' && byte != 0x7f && !b"~^:?*[\\".contains(&byte))
        })
}

fn object_id(text: &str) -> Option<String> {
    let text = text.trim();
    ((text.len() == 40 || text.len() == 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

/// The commit `HEAD` names, resolved by the app: `HEAD` read in the git
/// folder, a `ref:` followed (four times at most) through loose refs, then
/// `packed-refs`, every file reached through descriptors (no link at any
/// level). `None` for an unborn branch or anything else.
fn resolve_head(location: &Location) -> Option<String> {
    let git = open_git_folder(&location.toplevel, &location.git_dir)?;
    let common = open_git_folder(&location.toplevel, &location.common_dir)?;
    let text_of = |bytes: Vec<u8>| String::from_utf8(bytes).ok();
    let mut text = git.read("HEAD", 4096).and_then(text_of)?;
    for _ in 0..5 {
        if let Some(id) = object_id(&text) {
            return Some(id);
        }
        let name = text.trim().strip_prefix("ref:")?.trim().to_string();
        if !plain_ref(&name) {
            return None;
        }
        if let Some(next) = common.read(&name, 4096).and_then(text_of) {
            text = next;
            continue;
        }
        let packed = common
            .read("packed-refs", MAX_READ_BYTES)
            .and_then(text_of)?;
        return packed.lines().find_map(|line| {
            let (id, named) = line.split_once(' ')?;
            (named == name).then(|| object_id(id)).flatten()
        });
    }
    None
}

/// A file of the repository's common git folder (`info/exclude`, say),
/// reached through descriptors with no link at any level, regular files
/// only, never waited on.
#[must_use]
pub fn common_file(location: &Location, name: &str) -> Option<Vec<u8>> {
    open_git_folder(&location.toplevel, &location.common_dir)?.read(name, MAX_READ_BYTES)
}

/// The first line of every Git LFS pointer: a format marker, never fetched.
const LFS_POINTER_VERSION: &str = "version https://git-lfs.github.com/spec/v1";

/// The `sha256` and size a Git LFS pointer names, when `bytes` is one.
#[must_use]
pub fn lfs_pointer(bytes: &[u8]) -> Option<(String, u64)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    if lines.next()? != LFS_POINTER_VERSION {
        return None;
    }
    let mut sha = None;
    let mut size = None;
    for line in lines {
        if let Some(rest) = line.strip_prefix("oid sha256:") {
            let rest = rest.trim();
            if rest.len() == 64 && rest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                sha = Some(rest.to_ascii_lowercase());
            }
        } else if let Some(rest) = line.strip_prefix("size ") {
            size = rest.trim().parse::<u64>().ok();
        }
    }
    Some((sha?, size?))
}

/// Whether the file at `name` in `folder` is what an LFS pointer names:
/// its size and its `sha256`, read in a stream through descriptors.
#[must_use]
pub fn matches_pointer(folder: &Path, name: &str, pointer: &(String, u64)) -> bool {
    use sha2::Digest as _;
    use std::io::Read as _;
    let Some(mut file) = crate::code::confined::Root::open(folder)
        .ok()
        .and_then(|root| root.file(name))
    else {
        return false;
    };
    if file.metadata().map(|meta| meta.len()).ok() != Some(pointer.1) {
        return false;
    }
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    // Information for the legacy review's list only, never a decision: a
    // file too slow to read in a minute is listed as changed.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(_) => return false,
        }
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    digest == pointer.0
}

/// The commit `HEAD` of the repository around `folder` names, resolved by
/// the app (no git runs, nothing of the repository's configuration read).
#[must_use]
pub fn head_of(folder: &Path) -> Option<String> {
    resolve_head(&locate(folder)?)
}

/// Whether the repository's objects are SHA-256 ones: from the commit's
/// length, else from the configuration's `objectformat` line, read as text
/// (a wrong answer only fails the view).
fn is_sha256(location: &Location, head: Option<&str>) -> bool {
    if let Some(head) = head {
        return head.len() == 64;
    }
    open_git_folder(&location.toplevel, &location.common_dir)
        .and_then(|common| common.read("config", 1024 * 1024))
        .map(|bytes| String::from_utf8_lossy(&bytes).to_ascii_lowercase())
        .is_some_and(|text| {
            text.lines().any(|line| {
                let line: String = line.chars().filter(|c| !c.is_whitespace()).collect();
                line == "objectformat=sha256"
            })
        })
}

/// Every driver named switched off: no clean, smudge or process program,
/// and not required (a required driver with no program fails the command).
fn switched_off(drivers: Vec<String>) -> Vec<(String, String)> {
    let mut overrides = Vec::new();
    for driver in drivers {
        for key in ["clean", "smudge", "process"] {
            overrides.push((format!("filter.{driver}.{key}"), String::new()));
        }
        overrides.push((format!("filter.{driver}.required"), "false".to_string()));
    }
    overrides
}

/// Where views are made: `<data>/code-git-views`, owner only. Views left by
/// a process that died are removed once per process (those older than ten
/// minutes: a view lives for one command).
fn views_root(data_dir: &Path) -> std::io::Result<PathBuf> {
    static SWEPT: LazyLock<Mutex<BTreeSet<PathBuf>>> =
        LazyLock::new(|| Mutex::new(BTreeSet::new()));
    let root = data_dir.join("code-git-views");
    make_private_dir(&root)?;
    let first = SWEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(root.clone());
    if first {
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let old = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|at| at.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 600);
                if old {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
    }
    Ok(root)
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The most a file of the person's repository is read for (an index, an
/// `info/exclude`).
const MAX_READ_BYTES: u64 = 256 * 1024 * 1024;

/// A regular file's bytes, read without following a link and without
/// blocking (a FIFO planted there is not waited on), at most
/// [`MAX_READ_BYTES`]: `None` otherwise.
pub(crate) fn read_regular(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_READ_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_READ_BYTES).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The usual limit on a git command the app runs outside the jail.
pub const GIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);
/// What git may write to its output by default before it is killed.
pub const DEFAULT_OUTPUT_BYTES: u64 = 64 * 1024 * 1024;
/// What git may write to its error stream (only read for a message).
const MAX_ERROR_BYTES: u64 = 1024 * 1024;

/// Runs `command` (stdin fed from `input`, outputs captured) and kills it,
/// with every process it started (its own process group), past `limit`: a
/// FIFO planted where git reads (a `.gitignore`, a `.gitattributes`) would
/// otherwise hold the app, and a lock with it, for ever. A command killed so
/// fails with `TimedOut`.
pub fn output_within(
    command: &mut Command,
    input: Option<&[u8]>,
    limit: std::time::Duration,
    max_output: u64,
) -> std::io::Result<std::process::Output> {
    command.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    run_capped(command, input, limit, max_output)
}

/// [`output_within`] with git's input read from `file` (a stream: a file
/// too large to hold in memory, hashed by `hash-object --stdin`).
pub fn output_from_file(
    command: &mut Command,
    file: std::fs::File,
    limit: std::time::Duration,
    max_output: u64,
) -> std::io::Result<std::process::Output> {
    command.stdin(Stdio::from(file));
    run_capped(command, None, limit, max_output)
}

/// Runs `command` (its stdin already set), `input` written to it when
/// given, its output capped and its process group killed past `limit`.
fn run_capped(
    command: &mut Command,
    input: Option<&[u8]>,
    limit: std::time::Duration,
    max_output: u64,
) -> std::io::Result<std::process::Output> {
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::{AtomicBool, Ordering};
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let out = child.stdout.take();
    let err = child.stderr.take();
    // Each stream is read up to its ceiling and no further: past it, the
    // reader stops and says so, and git is killed below (a blob of tens of
    // megabytes that compresses to nothing would otherwise be read whole).
    let too_large = Arc::new(AtomicBool::new(false));
    // Git's error stream is never a reason to stop it: the app takes no
    // name from it, only whether it said something (ADR-0124), so past its
    // ceiling it is read on and dropped (twenty thousand folders git cannot
    // open make megabytes of warnings, and failing the snapshot on them
    // would blind the timeline).
    let read_capped = |stream: Option<Box<dyn std::io::Read + Send>>, max: u64, stops: bool| {
        let too_large = Arc::clone(&too_large);
        let (sender, receiver) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                let _ = (&mut stream)
                    .take(max.saturating_add(1))
                    .read_to_end(&mut bytes);
                if bytes.len() as u64 > max {
                    bytes.truncate(usize::try_from(max).unwrap_or(usize::MAX));
                    if stops {
                        too_large.store(true, Ordering::SeqCst);
                    } else {
                        let _ = std::io::copy(&mut stream, &mut std::io::sink());
                    }
                }
            }
            let _ = sender.send(bytes);
        });
        receiver
    };
    let reading_out = read_capped(
        out.map(|stream| Box::new(stream) as Box<dyn std::io::Read + Send>),
        max_output,
        true,
    );
    let reading_err = read_capped(
        err.map(|stream| Box::new(stream) as Box<dyn std::io::Read + Send>),
        MAX_ERROR_BYTES,
        false,
    );
    let deadline = std::time::Instant::now() + limit;
    let mut pause = std::time::Duration::from_millis(1);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let over = too_large.load(Ordering::SeqCst);
        if over || std::time::Instant::now() >= deadline {
            #[cfg(unix)]
            if let Ok(group) = libc::pid_t::try_from(child.id()) {
                // SAFETY: kill(2) on the process group this function made.
                unsafe {
                    libc::kill(-group, libc::SIGKILL);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            if over {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::FileTooLarge,
                    "git's output was too large",
                ));
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "git did not answer in time",
            ));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_millis(20));
    };
    // Git is done: whatever it left behind in its process group (a daemon
    // a configuration started, holding git's output open) goes with it,
    // and the streams are read for what is left of the time only.
    #[cfg(unix)]
    if let Ok(group) = libc::pid_t::try_from(child.id()) {
        // SAFETY: kill(2) on the process group this function made.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
    }
    let remaining = || {
        deadline
            .saturating_duration_since(std::time::Instant::now())
            .max(std::time::Duration::from_millis(100))
    };
    let Ok(stdout) = reading_out.recv_timeout(remaining()) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "git's output did not end in time",
        ));
    };
    let stderr = reading_err.recv_timeout(remaining()).unwrap_or_default();
    // Git may have finished writing just past the ceiling before the check.
    if too_large.load(Ordering::SeqCst) && stdout.len() as u64 >= max_output {
        return Err(std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            "git's output was too large",
        ));
    }
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// [`output_within`] at [`GIT_LIMIT`].
pub fn output(command: &mut Command) -> std::io::Result<std::process::Output> {
    output_within(command, None, GIT_LIMIT, DEFAULT_OUTPUT_BYTES)
}

/// Runs git with `input` on its stdin and its output written to the file
/// at `path` (created, owner only), killed with its whole process group
/// past `limit`: for an output too large to hold in memory (a pack).
pub fn output_to_file(
    command: &mut Command,
    input: &[u8],
    path: &Path,
    limit: std::time::Duration,
) -> std::io::Result<std::process::ExitStatus> {
    use std::io::Write as _;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::from(file))
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let bytes = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let deadline = std::time::Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if std::time::Instant::now() >= deadline {
            #[cfg(unix)]
            if let Ok(group) = libc::pid_t::try_from(child.id()) {
                // SAFETY: kill(2) on the process group this function made.
                unsafe {
                    libc::kill(-group, libc::SIGKILL);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "git did not answer in time",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// [`output`] with its own ceiling on what git writes: past `max_output`
/// bytes git is killed and the error's kind is `FileTooLarge`.
pub fn output_capped(
    command: &mut Command,
    max_output: u64,
) -> std::io::Result<std::process::Output> {
    output_within(command, None, GIT_LIMIT, max_output)
}

/// `.output()` with the limit, for a git command of this module's.
pub trait Timed {
    fn output_timed(&mut self) -> std::io::Result<std::process::Output>;
}

impl Timed for Command {
    fn output_timed(&mut self) -> std::io::Result<std::process::Output> {
        output(self)
    }
}

/// Git for a folder of the app's own (the shadow store), its git folder
/// `git_dir` (`GIT_DIR`): no system or global configuration, every program
/// neutralized, `.gitattributes` never read (`GIT_ATTR_SOURCE` on the empty
/// tree, `core.attributesFile` on `/dev/null`: the store records a file's
/// bytes as they are, no `eol` or `ident` rewriting them), every filter
/// driver its configuration (or the person's global one) defines switched
/// off, `overrides` last. With [`View`], the one factory: no git the app
/// runs outside the jail is built any other way.
/// `jail` names what the command may read and write besides `git_dir`
/// (`repo_git_jail`).
#[must_use]
pub fn bare_in(git_dir: &Path, overrides: &[(&str, &str)], jail: Jail) -> Command {
    let git_dir = plain_path(git_dir);
    let git_dir = git_dir.as_path();
    let jail = jail.writing(git_dir);
    let mut listing = base(None, &[], &jail);
    listing.env("GIT_DIR", git_dir);
    let mut all = vec![("core.attributesFile".to_string(), null_device().to_string())];
    all.extend(
        overrides
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string())),
    );
    all.extend(switched_off(drivers_listed(listing)));
    let mut command = base(None, &all, &jail);
    command
        .env("GIT_DIR", git_dir)
        .env("GIT_ATTR_SOURCE", EMPTY_TREE_SHA1);
    command
}

/// Git for a shallow copy of a repository reference (lot C3.3) into
/// `dest_parent`, the app's cache: the factory's every layer (the closed
/// list of variables, no system or global configuration, every program of
/// [`NEUTRAL`] off, `safe.bareRepository=explicit`, `core.hooksPath` on the
/// null device, `core.fsmonitor` off) and, on macOS, git's own profile with
/// its closed list of programs, writing only `dest_parent`. No filter
/// driver can run: none is configured (no system, no global, no
/// repository configuration yet), and the profile starts no program but
/// git's own. Only `protocol` is allowed (`https` for a reference; tests
/// copy a local repository by `file`, `source` then read). The network
/// opens to HTTPS servers only, and only for `https`. No `GIT_DIR`: a
/// clone writes its own. The caller adds `clone` and its arguments.
#[must_use]
pub fn for_clone(dest_parent: &Path, protocol: &str, source: Option<&Path>) -> Command {
    let mut jail = Jail::none().writing(dest_parent);
    if protocol == "https" {
        jail = jail.https_out();
    }
    if let Some(source) = source {
        jail = jail.reading(source);
    }
    if protocol == "file" {
        jail = jail.local_shell();
    }
    let overrides = vec![
        ("core.symlinks".to_string(), "false".to_string()),
        (format!("protocol.{protocol}.allow"), "always".to_string()),
    ];
    let mut command = base(None, &overrides, &jail);
    command.env_remove("GIT_DIR").current_dir(dest_parent);
    command
}

/// Git on a shared bundle's own repositories (lot C8.8, ADR-0143, third
/// pass): every layer of [`base`] (the closed list of variables, no system
/// or global configuration, every key of [`NEUTRAL`], `core.hooksPath` on
/// the null device), the attributes of the empty tree alone (never a
/// `.gitattributes` the bundle carries), and on macOS the profile `jail`:
/// no network, writes only where the caller names. No `GIT_DIR`: the
/// caller names its repository. `overrides` come last.
#[must_use]
pub(crate) fn for_bundle(overrides: &[(String, String)], jail: Jail) -> Command {
    let mut all = vec![("core.attributesFile".to_string(), null_device().to_string())];
    all.extend(overrides.iter().cloned());
    let mut command = base(None, &all, &jail);
    command
        .env_remove("GIT_DIR")
        .env("GIT_ATTR_SOURCE", EMPTY_TREE_SHA1);
    command
}

/// Git on the person's repository itself, for what the app writes there at
/// the person's request (the git panel, lot C5.1): their index, their
/// objects, their refs, and with `writes_tree` their working tree (a stash,
/// a switch). Never a view: a commit is theirs. What it still never does:
///
/// - run a program the repository's configuration names: every key of
///   [`NEUTRAL`] in the command's scope (`core.fsmonitor` off,
///   `safe.bareRepository=explicit` among them), `core.hooksPath` on the
///   null device, always (ADR-0126, addendum 2026-11-15: a hook is code of
///   the project the agent may have written; the app never runs one, the
///   person does, from their terminal), and every filter driver the
///   repository or `identity` defines switched off by name;
/// - read the working tree's attributes: `GIT_ATTR_SOURCE` on the empty
///   tree and `core.attributesFile` on the null device. Git still reads
///   `$GIT_DIR/info/attributes` (no setting stops it), so an attribute
///   there may name a driver: what keeps it from starting is the profile's
///   closed list of programs (`repo_git_jail::exec_list`), not this. A file
///   a filter routes is refused by the caller before it is staged, from
///   the real attributes, [`filtered_paths`];
/// - look for a repository: `GIT_DIR` is the git folder [`locate`] found,
///   `GIT_WORK_TREE` its working tree, and `GIT_CEILING_DIRECTORIES` the
///   folder above it, so even a git that dropped `GIT_DIR` would stop there;
/// - read the person's global configuration: `identity`, when given, is a
///   configuration the APP wrote (their name and address, their ignore
///   file), read as the global one, so the repository's own `user.*` wins
///   over it as with their git.
#[must_use]
pub fn on_repository(
    location: &Location,
    identity: Option<&Path>,
    overrides: &[(&str, &str)],
    writes_tree: bool,
) -> Command {
    let mut jail = Jail::none()
        .reading(&location.toplevel)
        .writing(&location.git_dir)
        .writing(&location.common_dir);
    if writes_tree {
        jail = jail.writing(&location.toplevel);
    }
    if let Some(identity) = identity.and_then(Path::parent) {
        jail = jail.reading(identity);
    }
    let mut listing = base(identity, &[], &jail);
    listing
        .env("GIT_DIR", &location.git_dir)
        .env("GIT_WORK_TREE", &location.toplevel)
        .current_dir(&location.toplevel);
    let mut all = vec![("core.attributesFile".to_string(), null_device().to_string())];
    all.extend(
        overrides
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string())),
    );
    all.extend(switched_off(drivers_listed(listing)));
    let mut command = base(identity, &all, &jail);
    let empty_tree = if is_sha256(location, resolve_head(location).as_deref()) {
        EMPTY_TREE_SHA256
    } else {
        EMPTY_TREE_SHA1
    };
    command
        .env("GIT_DIR", &location.git_dir)
        .env("GIT_WORK_TREE", &location.toplevel)
        .env(
            "GIT_CEILING_DIRECTORIES",
            location.toplevel.parent().unwrap_or(&location.toplevel),
        )
        .env("GIT_ATTR_SOURCE", empty_tree)
        .current_dir(&location.toplevel);
    command
}

/// The names among `paths` (relative to the working tree) that the
/// repository's attributes, as the person's own git would read them (the
/// working tree's `.gitattributes`, the index's, `info/attributes`), route
/// to a filter driver. Reading attributes runs nothing; the panel refuses
/// to stage such a file, since its git would store the bytes unfiltered.
/// Fails closed: an answer git does not give is every path.
#[must_use]
pub fn filtered_paths(location: &Location, paths: &[String]) -> Vec<String> {
    if paths.is_empty() {
        return Vec::new();
    }
    let mut command = on_repository(location, None, &[], false);
    command.env_remove("GIT_ATTR_SOURCE");
    command
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args(["check-attr", "-z", "filter", "--"])
        .args(paths);
    let Ok(output) = output(&mut command) else {
        return paths.to_vec();
    };
    if !output.status.success() {
        return paths.to_vec();
    }
    filtered_answer(&output.stdout, paths)
}

/// `check-attr -z filter` output read for `paths`: the filtered ones, or
/// every path when git did not answer for each of them (fails closed).
pub(crate) fn filtered_answer(stdout: &[u8], paths: &[String]) -> Vec<String> {
    let fields: Vec<&[u8]> = stdout.split(|byte| *byte == 0).collect();
    let mut out = Vec::new();
    let mut answered = 0;
    for triple in fields.chunks(3) {
        let [path, _, value] = triple else { continue };
        answered += 1;
        if !matches!(*value, b"unspecified" | b"unset") {
            out.push(String::from_utf8_lossy(path).into_owned());
        }
    }
    if answered < paths.len() {
        return paths.to_vec();
    }
    out
}

/// The profile a git of the app runs under, for a test that reads its
/// closed list of programs.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn jail_profile_for_tests() -> String {
    jail::profile(&Jail::none())
}

/// The person's identity and signing, as the app reads their global
/// configuration (`repo_git_global`): `(name, email, signs)`.
#[must_use]
pub fn person_identity() -> (Option<String>, Option<String>, bool) {
    let global = global::person_global();
    (
        global.user_name,
        global.user_email,
        global.gpg_sign.unwrap_or(false),
    )
}

/// The empty tree, in each object format.
const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const EMPTY_TREE_SHA256: &str = "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

/// A read-only view of the person's repository: the one way the app runs
/// git on it. A git folder of the app's own, under its data folder (which
/// no write root of the jail spans), with
///
/// - a configuration the app writes (no driver, no `core.worktree`, no
///   include, no hook), plus the person's global one when `global` (theirs,
///   not the agent's), its filter drivers switched off by name all the same;
/// - `HEAD` set to the commit the app resolved itself ([`head_of`]);
/// - an index the app builds from that commit (`read-tree`, which refuses a
///   name with `..`, an absolute one or one entering `.git`): the person's
///   index is never read, since the agent writes it (a name `../.ssh/key`
///   in it made a diff read a file outside the folder);
/// - only the repository's `info/exclude` copied (a regular file, never
///   followed), which decides what is listed, nothing more;
/// - the repository's objects borrowed (`GIT_ALTERNATE_OBJECT_DIRECTORIES`;
///   a repository whose objects borrow from elsewhere is refused by
///   [`locate`]), replacement refs off;
/// - `.gitattributes` read from the empty tree (`GIT_ATTR_SOURCE`) and
///   `core.attributesFile` on `/dev/null`; no `info/attributes`;
/// - `GIT_WORK_TREE` the working tree [`locate`] found, and the granted
///   folder as the current folder (every listing passes `-- .`).
///
/// A view that cannot be made this way is `None`: the caller fails closed.
pub struct View {
    dir: PathBuf,
    toplevel: PathBuf,
    folder: PathBuf,
    /// Where the objects are borrowed from in place, when they could not be
    /// hard-linked into the view (another volume): the layout is checked
    /// again right before each command. `None` when the view holds links to
    /// the repository's object files of its own.
    borrowed: Option<Location>,
    empty_tree: &'static str,
    global: bool,
    head: Option<String>,
    /// Whether the repository has a non-empty `info/attributes` (read
    /// through descriptors when the view opened): never used to decide what
    /// is filtered, only said ([`View::attributes_changed`]).
    info_attributes: bool,
}

/// The repository's object files hard-linked into `into` (the view's own
/// `objects/`): loose objects and packs (`.pack`, `.idx`, `.rev`), each
/// reached through descriptors and linked only as a regular file. Nothing
/// of `objects/info/` (alternates, commit graphs, `packs`) and no
/// multi-pack index: the view does without them. A link swapped in after
/// this cannot reach the view, whose objects are its own entries. `Err` with
/// `EXDEV` when the view is on another volume.
fn mirror_objects(location: &Location, into: &Path) -> std::io::Result<()> {
    let refused = || std::io::Error::other("the repository's objects cannot be read safely");
    let common = open_git_folder(&location.toplevel, &location.common_dir).ok_or_else(refused)?;
    let objects = common
        .folder("objects")
        .map_err(|_| refused())?
        .ok_or_else(refused)?;
    for name in objects.names()? {
        mirror_folder(&objects, &name, into)?;
    }
    Ok(())
}

/// Links one folder of `objects/` (a fan-out folder of loose objects, or
/// `pack`) into the view's. One that is gone since the listing (an
/// automatic `gc` of the repository emptied and removed it) has nothing to
/// link; one that is anything but a folder (a link) refuses the view.
fn mirror_folder(
    objects: &crate::code::confined::Root,
    name: &str,
    into: &Path,
) -> std::io::Result<()> {
    let fan_out = name.len() == 2 && name.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !fan_out && name != "pack" {
        return Ok(());
    }
    let source = match objects.folder(name) {
        Ok(Some(source)) => source,
        Ok(None) if objects.kind(name).ok() == Some(crate::code::confined::Kind::Missing) => {
            return Ok(());
        }
        Ok(None) | Err(_) => {
            return Err(std::io::Error::other(
                "the repository's objects cannot be read safely",
            ))
        }
    };
    let target = into.join(name);
    std::fs::create_dir_all(&target)?;
    if fan_out {
        source.link_files_into(
            |leaf| leaf.bytes().all(|byte| byte.is_ascii_hexdigit()),
            &target,
        )?;
    } else {
        source.link_files_into(
            |leaf| {
                leaf.starts_with("pack-")
                    && [".pack", ".idx", ".rev"]
                        .iter()
                        .any(|ext| leaf.ends_with(ext))
            },
            &target,
        )?;
    }
    Ok(())
}

// How many views this test thread opened (a listing opens one, not one per
// command).
#[cfg(test)]
thread_local! {
    pub(crate) static VIEWS_OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Drop for View {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl View {
    /// A view of the repository around `folder`; `None` outside one, or
    /// when it cannot be made safely (see [`View`]).
    #[must_use]
    pub fn open(folder: &Path, global: bool, data_dir: &Path) -> Option<Self> {
        // A verbatim data folder (`\\?\C:\...`) would give git a `GIT_DIR`
        // it does not take: written plainly where it names the same place.
        let data_dir = plain_path(data_dir);
        let data_dir = data_dir.as_path();
        #[cfg(test)]
        VIEWS_OPENED.with(|count| count.set(count.get() + 1));
        let location = locate(folder)?;
        let head = resolve_head(&location);
        let sha256 = is_sha256(&location, head.as_deref());
        if head
            .as_ref()
            .is_some_and(|head| (head.len() == 64) != sha256)
        {
            return None;
        }
        let root = views_root(data_dir).ok()?;
        let dir = root.join(uuid::Uuid::new_v4().simple().to_string());
        make_private_dir(&dir).ok()?;
        std::fs::create_dir_all(dir.join("objects").join("info")).ok()?;
        // The objects: linked into the view when the volume allows it, else
        // borrowed in place under a check before each command.
        let borrowed = match mirror_objects(&location, &dir.join("objects")) {
            Ok(()) => None,
            Err(error) if error.raw_os_error() == Some(libc_exdev()) => Some(location.clone()),
            Err(_) => {
                let _ = std::fs::remove_dir_all(&dir);
                return None;
            }
        };
        let view = Self {
            dir: dir.clone(),
            toplevel: location.toplevel.clone(),
            folder: canonical(folder).ok()?,
            borrowed,
            empty_tree: if sha256 {
                EMPTY_TREE_SHA256
            } else {
                EMPTY_TREE_SHA1
            },
            global,
            head: head.clone(),
            info_attributes: common_file(&location, "info/attributes")
                .is_some_and(|bytes| !bytes.iter().all(u8::is_ascii_whitespace)),
        };
        std::fs::create_dir_all(dir.join("refs").join("heads")).ok()?;
        std::fs::create_dir_all(dir.join("info")).ok()?;
        let config = if sha256 {
            "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\tobjectFormat = sha256\n"
        } else {
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n"
        };
        std::fs::write(dir.join("config"), config).ok()?;
        if global {
            // The person's global ignore file, resolved and read by the app
            // (`repo_git_global`), handed to git in a configuration the view
            // owns: git never reads their global configuration itself.
            let excludes = dir.join("global-excludes");
            std::fs::write(&excludes, global_excludes().unwrap_or_default()).ok()?;
            let mut global_config = String::from("[core]\n\texcludesFile = \"");
            for ch in excludes.to_string_lossy().chars() {
                if ch == '"' || ch == '\\' {
                    global_config.push('\\');
                }
                global_config.push(ch);
            }
            global_config.push_str("\"\n");
            std::fs::write(dir.join("global-config"), global_config).ok()?;
        }
        std::fs::write(
            dir.join("HEAD"),
            head.as_ref().map_or_else(
                || "ref: refs/heads/none\n".to_string(),
                |sha| format!("{sha}\n"),
            ),
        )
        .ok()?;
        if let Some(exclude) = open_git_folder(&location.toplevel, &location.common_dir)
            .and_then(|common| common.read("info/exclude", MAX_READ_BYTES))
        {
            std::fs::write(dir.join("info").join("exclude"), exclude).ok()?;
        }
        // The index, from the commit: git checks every name it puts in.
        if head.is_some() {
            let built = view
                .command()
                .args(["read-tree", "HEAD"])
                .output_timed()
                .ok()?;
            if !built.status.success() {
                return None;
            }
        }
        Some(view)
    }

    /// The commit the view is on (`None` for an unborn branch).
    #[must_use]
    pub fn head(&self) -> Option<&str> {
        self.head.as_deref()
    }

    /// What git may touch in the view (`repo_git_jail`): it reads the
    /// folder, the repository's working tree and the view, the borrowed
    /// objects when they are borrowed, and writes the view only.
    fn jail(&self) -> Jail {
        let mut jail = Jail::none()
            .reading(&self.folder)
            .reading(&self.toplevel)
            .writing(&self.dir);
        if let Some(location) = &self.borrowed {
            jail = jail.reading(location.common_dir.join("objects"));
        }
        jail
    }

    /// Which of `names` (relative to the folder) go through a filter driver
    /// (Git LFS, for one) according to the commit `source` (the legacy
    /// review's base), as git itself says: `git check-attr --source`, which
    /// only reads attributes and never runs a filter, with the person's
    /// global attributes file (a copy). Never the working tree or
    /// `info/attributes`. INFORMATION ONLY: the commit's objects are read as
    /// they are, unchecked (the agent can rewrite one in place), and a
    /// `.gitattributes` of the commit starting with a byte-order mark loses
    /// its first rule here (git skips the mark in a working tree only). The
    /// legacy review lists with it; what Revert writes is decided by
    /// [`View::verified_entry`]. Case follows the platform's file system
    /// (`core.ignorecase`). An error of kind `Unsupported` when git is older
    /// than 2.40 (no `--source`).
    pub fn filtered(&self, names: &[String], source: &str) -> std::io::Result<BTreeSet<String>> {
        let mut found = BTreeSet::new();
        if names.is_empty() {
            return Ok(found);
        }
        if !attributes_from_a_commit() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "git 2.40 or later is needed to read a commit's attributes",
            ));
        }
        let mut input = Vec::new();
        for name in names {
            input.extend_from_slice(name.as_bytes());
            input.push(0);
        }
        let ignorecase = if cfg!(any(target_os = "macos", windows)) {
            "true"
        } else {
            "false"
        };
        let mut extra = vec![("core.ignorecase".to_string(), ignorecase.to_string())];
        if let Some(global) = global_attributes() {
            let copy = self.dir.join("global-attributes");
            std::fs::write(&copy, global)?;
            extra.push((
                "core.attributesFile".to_string(),
                copy.to_string_lossy().into_owned(),
            ));
        }
        let mut command = self.command_with(&extra, false);
        command.args(["check-attr", "--stdin", "-z", "--source", source, "filter"]);
        let output = output_within(&mut command, Some(&input), GIT_LIMIT, DEFAULT_OUTPUT_BYTES)?;
        if !output.status.success() {
            return Err(std::io::Error::other(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let fields: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
        for triple in fields.chunks(3) {
            if let [path, _, value] = triple {
                let value = String::from_utf8_lossy(value);
                if !matches!(value.as_ref(), "" | "unspecified" | "unset") {
                    found.insert(String::from_utf8_lossy(path).into_owned());
                }
            }
        }
        Ok(found)
    }

    /// Whether the attributes files differ from the commit `base`: a
    /// `.gitattributes` under the folder changed, added or removed since,
    /// or a repository `info/attributes` (which no commit holds). The
    /// review and the council say so: the agent can write either.
    pub fn attributes_changed(&self, base: &str) -> bool {
        if self.info_attributes {
            return true;
        }
        let is_attributes = |name: &str| name.rsplit('/').next() == Some(".gitattributes");
        let listed = |args: &[&str]| -> Vec<String> {
            output(self.command().args(args))
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    output
                        .stdout
                        .split(|byte| *byte == 0)
                        .filter(|name| !name.is_empty())
                        .map(|name| String::from_utf8_lossy(name).into_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        // Every `.gitattributes` under the folder, ignored ones included.
        let pattern = ":(glob)**/.gitattributes";
        let changed = listed(&[
            "diff",
            "--name-only",
            "-z",
            "--no-ext-diff",
            base,
            "--",
            pattern,
        ]);
        let new = listed(&["ls-files", "-z", "--others", "--", pattern]);
        changed
            .iter()
            .chain(new.iter())
            .any(|name| is_attributes(name))
    }

    /// Git in the view, run from the folder (paths relative to it as with
    /// `git -C <folder>`).
    #[must_use]
    pub fn command(&self) -> Command {
        self.command_with(&[], true)
    }

    /// [`View::command`] with `extra` settings last (they win), and
    /// attributes read from the empty tree only when `no_attributes`.
    fn command_with(&self, extra: &[(String, String)], no_attributes: bool) -> Command {
        let mut overrides = vec![
            ("core.attributesFile".to_string(), null_device().to_string()),
            // A diff or a status never goes into a submodule: git would run
            // a child git there, with the submodule's own configuration and
            // `info/attributes`, which the view does not replace.
            ("diff.ignoreSubmodules".to_string(), "all".to_string()),
            ("status.submoduleSummary".to_string(), "false".to_string()),
        ];
        overrides.extend(extra.iter().cloned());
        // With `global`, the person's ignore rules come through a global
        // configuration the view wrote (`View::open`), never their file:
        // it defines no filter driver, so none needs switching off.
        let global_config = self.global.then(|| self.dir.join("global-config"));
        let mut command = base(global_config.as_deref(), &overrides, &self.jail());
        command
            .env("GIT_DIR", &self.dir)
            .env("GIT_WORK_TREE", &self.toplevel)
            .current_dir(&self.folder);
        if no_attributes {
            command.env("GIT_ATTR_SOURCE", self.empty_tree);
        }
        if let Some(location) = &self.borrowed {
            // Borrowed in place: checked again now, right before git starts.
            // What remains is the moment between this check and git opening
            // the files; the objects then hold no name git trusts beyond
            // what `read-tree` checked, and a refusal points git at no
            // repository at all.
            let safe = open_git_folder(&location.toplevel, &location.common_dir)
                .is_some_and(|common| layout_refusal(&common).is_none());
            if safe {
                command.env(
                    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                    location.common_dir.join("objects"),
                );
            } else {
                command.env("GIT_DIR", no_git_dir());
            }
        }
        command
    }
}

#[cfg_attr(test, allow(dead_code))]
fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// Git's version (major, minor), asked once.
fn git_version() -> (u32, u32) {
    static VERSION: LazyLock<(u32, u32)> = LazyLock::new(|| {
        let version = base(None, &[], &Jail::none())
            .arg("--version")
            .output_timed()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default();
        let numbers: Vec<u32> = version
            .split_whitespace()
            .nth(2)
            .unwrap_or_default()
            .split('.')
            .take(2)
            .filter_map(|part| part.parse().ok())
            .collect();
        match numbers.as_slice() {
            [major, minor] => (*major, *minor),
            _ => (0, 0),
        }
    });
    *VERSION
}

/// Whether this git reads attributes from a commit (`check-attr --source`,
/// git 2.40 or later).
fn attributes_from_a_commit() -> bool {
    #[cfg(test)]
    if GIT_TOO_OLD.with(std::cell::Cell::get) {
        return false;
    }
    git_version() >= (2, 40)
}

/// Whether this git reads attributes from a given tree instead of the
/// working tree (`GIT_ATTR_SOURCE`, git 2.42 or later): the store and the
/// views rely on it so that no `.gitattributes` the agent writes changes
/// what is recorded. Below it, the council does not capture (it says why).
#[must_use]
pub fn attribute_source_supported() -> bool {
    #[cfg(test)]
    if GIT_TOO_OLD.with(std::cell::Cell::get) {
        return false;
    }
    git_version() >= (2, 42)
}

// A test pretends git is older than 2.40 on its own thread.
#[cfg(test)]
thread_local! {
    pub(crate) static GIT_TOO_OLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The person's global attributes file, as the app resolves it
/// (`repo_git_global`): its content, or `None`.
fn global_attributes() -> Option<Vec<u8>> {
    global::person_global().attributes
}

/// The person's global ignore file (`core.excludesFile`, or git's default
/// `$XDG_CONFIG_HOME/git/ignore`), as the app resolves it from their global
/// configuration (`repo_git_global`: links and includes followed by the app,
/// never by git). `None` when there is none or it cannot be read (logged).
#[must_use]
pub fn global_excludes() -> Option<String> {
    global::person_global().excludes
}

/// What could not be read of the person's global configuration, in words
/// (the council says it).
#[must_use]
pub fn global_problems() -> Vec<String> {
    global::person_global().problems
}

// The global configuration (and the XDG folder) unit tests stand in for
// the person's, per test thread.
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_GLOBAL_CONFIG: std::cell::RefCell<Option<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(None) };
}

/// Plain git for a test's own setup: no `GIT_*` variable of the
/// environment (a test run inside a git hook, say), and neither the
/// developer's global nor the system configuration (their Git LFS filters,
/// their signing).
#[cfg(test)]
pub(crate) fn test_git() -> Command {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command
}

/// The audit's scenario (T3), for every reader's tests: a repository in
/// `<base>/home/proj` whose `.git/config` the agent pointed at the home
/// folder (`core.worktree`), with an index entry for `.ssh/id_ed25519`, and
/// that key, `SECRET-KEY-hunter2`, in `<base>/home/.ssh`. Returns the folder,
/// or `None` without git.
#[cfg(all(test, unix))]
pub(crate) fn plant_worktree_trap(base: &Path) -> Option<PathBuf> {
    let home = base.join("home");
    let folder = home.join("proj");
    std::fs::create_dir_all(home.join(".ssh")).ok()?;
    std::fs::create_dir_all(&folder).ok()?;
    std::fs::write(home.join(".ssh/id_ed25519"), "SECRET-KEY-hunter2\n").ok()?;
    let plain = |args: &[&str]| {
        test_git()
            .arg("-C")
            .arg(&folder)
            .args([
                "-c",
                "user.email=t@example.org",
                "-c",
                "user.name=T",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
    };
    plain(&["init", "-q"])?;
    std::fs::write(folder.join("a.txt"), "a\n").ok()?;
    plain(&["add", "."])?;
    plain(&["commit", "-qm", "a"])?;
    // The agent, inside the jail: it writes only the folder.
    plain(&["config", "core.worktree", &home.to_string_lossy()])?;
    let empty = test_git()
        .arg("-C")
        .arg(&folder)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let empty = String::from_utf8(empty.stdout).ok()?;
    let entry = format!("100644,{},.ssh/id_ed25519", empty.trim());
    test_git()
        .env("GIT_DIR", folder.join(".git"))
        .args(["update-index", "--add", "--cacheinfo", &entry])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    Some(folder)
}

#[cfg(all(test, unix))]
#[path = "repo_git_layout_tests.rs"]
mod layout_tests;

#[path = "repo_git_global.rs"]
mod global;

#[path = "repo_git_jail.rs"]
mod jail;
#[cfg(target_os = "macos")]
pub(crate) use jail::profile_for;
pub use jail::Jail;
#[cfg(test)]
pub(crate) use jail::GIT_COMMANDS;

#[path = "repo_git_verified.rs"]
mod verified;
pub use verified::VerifiedEntry;

#[cfg(test)]
#[path = "repo_git_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "repo_git_windows_tests.rs"]
mod windows_tests;
