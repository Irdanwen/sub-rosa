//! Git on the person's repository, read only and never running what the
//! repository configures (ADR-0124, addenda of 2026-10-24 and 2026-10-25).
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
];

fn null_device() -> &'static str {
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
fn base(global: bool, overrides: &[(String, String)]) -> Command {
    let mut command = Command::new("git");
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
    if !global {
        command.env("GIT_CONFIG_GLOBAL", null_device());
    }
    let mut all: Vec<(String, String)> = NEUTRAL
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    all.push(("core.hooksPath".to_string(), null_device().to_string()));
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
    let start = std::fs::canonicalize(folder).map_err(|_| None)?;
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
                let git_dir =
                    std::fs::canonicalize(dir.join(named)).map_err(|_| Some(Refusal::GitEntry))?;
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
            .and_then(|text| std::fs::canonicalize(text.trim()).ok())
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
            crate::code::confined::Root::open(toplevel)
                .ok()?
                .folder(&inside)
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
        let Some(root) = common.folder(top) else {
            if top == "refs" && common.kind("refs").ok()? == Kind::Missing {
                continue;
            }
            return Some(Refusal::Link);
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
            let common = std::fs::canonicalize(git_dir.join(text.trim()))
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
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::{AtomicBool, Ordering};
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
    let read_capped = |stream: Option<Box<dyn std::io::Read + Send>>, max: u64| {
        let too_large = Arc::clone(&too_large);
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(stream) = stream {
                let _ = stream.take(max.saturating_add(1)).read_to_end(&mut bytes);
                if bytes.len() as u64 > max {
                    too_large.store(true, Ordering::SeqCst);
                    bytes.truncate(usize::try_from(max).unwrap_or(usize::MAX));
                }
            }
            bytes
        })
    };
    let reading_out = read_capped(
        out.map(|stream| Box::new(stream) as Box<dyn std::io::Read + Send>),
        max_output,
    );
    let reading_err = read_capped(
        err.map(|stream| Box::new(stream) as Box<dyn std::io::Read + Send>),
        MAX_ERROR_BYTES,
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
    let stdout = reading_out.join().unwrap_or_default();
    let stderr = reading_err.join().unwrap_or_default();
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
#[must_use]
pub fn bare_in(git_dir: &Path, overrides: &[(&str, &str)]) -> Command {
    let mut listing = base(true, &[]);
    listing.env("GIT_DIR", git_dir);
    let mut all = vec![("core.attributesFile".to_string(), null_device().to_string())];
    all.extend(
        overrides
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string())),
    );
    all.extend(switched_off(drivers_listed(listing)));
    let mut command = base(false, &all);
    command
        .env("GIT_DIR", git_dir)
        .env("GIT_ATTR_SOURCE", EMPTY_TREE_SHA1);
    command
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
    let objects = common.folder("objects").ok_or_else(refused)?;
    for name in objects.names()? {
        let fan_out = name.len() == 2 && name.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !fan_out && name != "pack" {
            continue;
        }
        let Some(source) = objects.folder(&name) else {
            return Err(refused());
        };
        let target = into.join(&name);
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
    }
    Ok(())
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
            folder: std::fs::canonicalize(folder).ok()?,
            borrowed,
            empty_tree: if sha256 {
                EMPTY_TREE_SHA256
            } else {
                EMPTY_TREE_SHA1
            },
            global,
            head: head.clone(),
        };
        std::fs::create_dir_all(dir.join("refs").join("heads")).ok()?;
        std::fs::create_dir_all(dir.join("info")).ok()?;
        let config = if sha256 {
            "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\tobjectFormat = sha256\n"
        } else {
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n"
        };
        std::fs::write(dir.join("config"), config).ok()?;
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

    /// Git in the view, run from the folder (paths relative to it as with
    /// `git -C <folder>`).
    #[must_use]
    pub fn command(&self) -> Command {
        let mut overrides = vec![
            ("core.attributesFile".to_string(), null_device().to_string()),
            // A diff or a status never goes into a submodule: git would run
            // a child git there, with the submodule's own configuration and
            // `info/attributes`, which the view does not replace.
            ("diff.ignoreSubmodules".to_string(), "all".to_string()),
            ("status.submoduleSummary".to_string(), "false".to_string()),
        ];
        if self.global {
            // The person's own drivers: their global configuration is not
            // the agent's to write, and nothing here routes a file to them,
            // but they are switched off all the same.
            let mut query = base(true, &[]);
            query.env("GIT_DIR", &self.dir);
            overrides.extend(switched_off(drivers_listed(query)));
        }
        let mut command = base(self.global, &overrides);
        command
            .env("GIT_DIR", &self.dir)
            .env("GIT_WORK_TREE", &self.toplevel)
            .env("GIT_ATTR_SOURCE", self.empty_tree)
            .current_dir(&self.folder);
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

fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The person's global ignore file (`core.excludesFile`, or git's default
/// `$XDG_CONFIG_HOME/git/ignore`), read once, in their own configuration and
/// nothing else. `None` when there is none or it cannot be read.
#[must_use]
pub fn global_excludes() -> Option<String> {
    #[cfg(test)]
    {
        // Unit tests never read the developer's own file: a test names the
        // global configuration it means.
        let config = TEST_GLOBAL_CONFIG.with(|config| config.borrow().clone())?;
        excludes_from(Some(&config.0), Some(&config.1))
    }
    #[cfg(not(test))]
    {
        excludes_from(None, None)
    }
}

// The global configuration (and the XDG folder) unit tests stand in for
// the person's, per test thread.
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_GLOBAL_CONFIG: std::cell::RefCell<Option<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(None) };
}

fn excludes_from(global_config: Option<&Path>, xdg: Option<&Path>) -> Option<String> {
    const MAX_BYTES: u64 = 1024 * 1024;
    let mut query = base(true, &[]);
    if let Some(config) = global_config {
        query.env("GIT_CONFIG_GLOBAL", config);
    }
    let configured = query
        .args(["config", "--global", "--path", "--get", "core.excludesFile"])
        .output_timed()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let path = configured.or_else(|| {
        let config = xdg
            .map(Path::to_path_buf)
            .or_else(|| {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
            })
            .or_else(|| home_dir().map(|home| home.join(".config")))?;
        Some(config.join("git").join("ignore"))
    })?;
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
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
        Command::new("git")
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
    let empty = Command::new("git")
        .arg("-C")
        .arg(&folder)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let empty = String::from_utf8(empty.stdout).ok()?;
    let entry = format!("100644,{},.ssh/id_ed25519", empty.trim());
    Command::new("git")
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A data folder for views in a test's temporary folder.
    fn base_data(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().canonicalize().unwrap().join("data")
    }

    /// Plain git in a folder, for building a trap repository in a test.
    #[cfg(unix)]
    fn plain_git(folder: &Path, args: &[&str]) -> bool {
        std::fs::create_dir_all(folder).is_ok()
            && Command::new("git")
                .arg("-C")
                .arg(folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
    }

    /// Reads every byte a view would show across its listing commands, for
    /// the leak tests: `None` when no view opens (fails closed).
    #[cfg(unix)]
    fn view_output(folder: &Path, data: &Path) -> Option<String> {
        let view = View::open(folder, true, data)?;
        let mut all = String::new();
        for args in [
            &["diff", "HEAD", "--", "."][..],
            &["diff", "--stat", "HEAD", "--", "."],
            &["ls-files", "-z", "--", "."],
            &["ls-files", "-z", "--others", "--", "."],
        ] {
            if let Ok(output) = output(view.command().args(args)) {
                all.push_str(&String::from_utf8_lossy(&output.stdout));
            }
        }
        Some(all)
    }

    /// Replaces one same-length name in a git index file and fixes its
    /// SHA-1 trailer, as the audit's `patchidx.py` does.
    #[cfg(unix)]
    fn patch_index_name(path: &Path, old: &[u8], new: &[u8]) {
        assert_eq!(old.len(), new.len());
        let raw = std::fs::read(path).unwrap();
        let body = &raw[..raw.len() - 20];
        let at = body
            .windows(old.len())
            .position(|window| window == old)
            .expect("name in index");
        let mut patched = body.to_vec();
        patched[at..at + old.len()].copy_from_slice(new);
        // The index trailer is the SHA-1 of the content before it
        // (`sha1_smol`, a dev-dependency).
        let mut hasher = sha1_smol::Sha1::new();
        hasher.update(&patched);
        patched.extend_from_slice(&hasher.digest().bytes());
        std::fs::write(path, patched).unwrap();
    }

    /// The forged-index vector (audit7 v7): the agent writes an index entry
    /// whose name climbs out of the folder (`../.ssh/id_ed25519`). A view
    /// never reads the person's index (it rebuilds its own from HEAD), so no
    /// command reads the file outside the folder, and `head_of` ignores the
    /// forged working tree. The trap is shown real against plain git.
    #[cfg(unix)]
    #[test]
    fn a_forged_index_name_that_climbs_out_reads_no_file_outside() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let home = base.join("home");
        let folder = home.join("proj");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "SECRET-KEY-hunter2\n").unwrap();
        if !plain_git(&folder, &["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain_git(&folder, &["add", "."]));
        assert!(plain_git(&folder, &["commit", "-qm", "a"]));
        // An index entry naming a file outside the folder. `update-index`
        // refuses `..` itself, so (as the audit does) a same-length name is
        // added and the index binary is patched, SHA-1 trailer fixed.
        let empty = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["hash-object", "-w", "--stdin"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let empty = String::from_utf8(empty.stdout).unwrap();
        assert!(Command::new("git")
            .env("GIT_DIR", folder.join(".git"))
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{},zz/.ssh/id_ed25519", empty.trim()),
            ])
            .output()
            .unwrap()
            .status
            .success());
        patch_index_name(
            &folder.join(".git/index"),
            b"zz/.ssh/id_ed25519",
            b"../.ssh/id_ed25519",
        );
        // The trap is real: plain git in the folder reads the key.
        let plain = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["diff", "HEAD"])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&plain.stdout).contains("hunter2"),
            "the trap never fires: the test proves nothing"
        );
        let seen = view_output(&folder, &base.join("data")).expect("a view");
        assert!(!seen.contains("hunter2"), "{seen}");
        assert!(!seen.contains("id_ed25519"), "{seen}");
    }

    /// The agent writes the objects too: a commit whose tree names an entry
    /// `..` or `.git`. The view builds its index with `read-tree`, which
    /// refuses such a name, so no view opens on it (the caller fails
    /// closed) and nothing outside the folder is read.
    #[cfg(unix)]
    #[test]
    fn a_tree_with_a_name_out_of_the_folder_opens_no_view() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let folder = root.join("proj");
        if !plain_git(&folder, &["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain_git(&folder, &["add", "."]));
        assert!(plain_git(&folder, &["commit", "-qm", "a"]));
        let blob = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["rev-parse", "HEAD:a.txt"])
            .output()
            .unwrap();
        let blob = String::from_utf8(blob.stdout).unwrap();
        let raw: Vec<u8> = (0..20)
            .map(|index| u8::from_str_radix(&blob.trim()[index * 2..index * 2 + 2], 16).unwrap())
            .collect();
        for name in ["..", ".git"] {
            let mut tree = format!("100644 {name}\0").into_bytes();
            tree.extend_from_slice(&raw);
            let mut hash = Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args(["hash-object", "-t", "tree", "--literally", "-w", "--stdin"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            use std::io::Write as _;
            hash.stdin.take().unwrap().write_all(&tree).unwrap();
            let tree = hash.wait_with_output().unwrap();
            let tree = String::from_utf8(tree.stdout).unwrap();
            let commit = Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "commit-tree",
                    tree.trim(),
                    "-m",
                    "forged",
                ])
                .output()
                .unwrap();
            let commit = String::from_utf8(commit.stdout).unwrap();
            assert!(plain_git(&folder, &["update-ref", "HEAD", commit.trim()]));
            assert_eq!(head_of(&folder).as_deref(), Some(commit.trim()));
            assert!(
                View::open(&folder, true, &root.join("data")).is_none(),
                "a view opened on a tree naming {name}"
            );
        }
    }

    /// `HEAD` and the refs are the agent's to write: the app resolves them
    /// itself, a `ref:` only to a plain `refs/...` name under the common
    /// folder, never through a link, and `packed-refs` read as text.
    /// Alternates (which git would follow into any repository they name)
    /// make the repository unreadable to the app.
    #[cfg(unix)]
    #[test]
    fn refs_and_alternates_never_lead_outside() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let folder = root.join("proj");
        if !plain_git(&folder, &["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain_git(&folder, &["add", "."]));
        assert!(plain_git(&folder, &["commit", "-qm", "a"]));
        let head = head_of(&folder).expect("a commit");
        // Packed, the same commit.
        assert!(plain_git(&folder, &["pack-refs", "--all"]));
        assert_eq!(head_of(&folder).as_deref(), Some(head.as_str()));
        let git_dir = folder.join(".git");
        // A ref climbing out, and a ref that is a link to a file outside.
        let outside = root.join("outside-ref");
        std::fs::write(&outside, format!("{head}\n")).unwrap();
        std::fs::write(git_dir.join("HEAD"), "ref: refs/../../../outside-ref\n").unwrap();
        assert_eq!(head_of(&folder), None);
        std::fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
        std::os::unix::fs::symlink(&outside, git_dir.join("refs/heads/linked")).unwrap();
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/linked\n").unwrap();
        assert_eq!(head_of(&folder), None, "a ref link was followed");
        // A link anywhere under `refs/` refuses the whole repository now.
        assert_eq!(refusal(&folder), Some(Refusal::Link));
        std::fs::remove_file(git_dir.join("refs/heads/linked")).unwrap();
        std::fs::write(git_dir.join("HEAD"), format!("{head}\n")).unwrap();
        assert!(View::open(&folder, true, &root.join("data")).is_some());
        // Alternates: the repository is refused.
        std::fs::create_dir_all(git_dir.join("objects/info")).unwrap();
        std::fs::write(
            git_dir.join("objects/info/alternates"),
            "/elsewhere/objects\n",
        )
        .unwrap();
        assert_eq!(refusal(&folder), Some(Refusal::Objects));
        assert!(View::open(&folder, true, &root.join("data")).is_none());
    }

    /// A `.git` the app will not read (a link, or a `gitdir:` that is not
    /// UTF-8) makes the app find no repository and fail closed: no view
    /// opens, and git is never left to discover a repository by itself.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_git_entry_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");

        // A `.git` that is a symlink.
        let linked = base.join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        let real = base.join("real.git");
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, linked.join(".git")).unwrap();
        assert!(locate(&linked).is_none());
        assert!(View::open(&linked, true, &data).is_none());
        assert!(head_of(&linked).is_none());

        // A `.git` file whose gitdir line is not UTF-8.
        let broken = base.join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join(".git"), b"gitdir: \xff\xfe not utf8\n").unwrap();
        assert!(locate(&broken).is_none());
        assert!(View::open(&broken, true, &data).is_none());

        // The base command has a GIT_DIR that cannot exist, so git run any
        // other way finds no repository on its own, even from inside a real
        // one (which plain git does find: the probe is real).
        let real = base.join("real");
        assert!(plain_git(&real, &["init", "-q"]));
        let plain = Command::new("git")
            .arg("-C")
            .arg(&real)
            .args(["rev-parse", "--is-inside-work-tree"])
            .output()
            .unwrap();
        assert!(plain.status.success(), "the probe proves nothing");
        let probe = output(
            super::base(false, &[])
                .arg("-C")
                .arg(&real)
                .args(["rev-parse", "--is-inside-work-tree"]),
        )
        .unwrap();
        assert!(!probe.status.success(), "a repository was discovered");
    }

    /// Every layout trick the audit tried to move the working tree or the
    /// git folder outside the granted folder (audit7 v1 to v9): each is
    /// either refused (`locate` and the view are `None`, the caller fails
    /// closed) or kept inside the folder, and no listing shows the key.
    #[cfg(unix)]
    #[test]
    fn no_repository_layout_moves_the_working_tree_out() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let make = |name: &str| -> (PathBuf, PathBuf, String) {
            let home = base.join(name);
            let folder = home.join("proj");
            std::fs::create_dir_all(home.join(".ssh")).unwrap();
            std::fs::write(home.join(".ssh/id_ed25519"), "SECRET-KEY-hunter2\n").unwrap();
            assert!(plain_git(&folder, &["init", "-q"]));
            std::fs::write(folder.join("a.txt"), "a\n").unwrap();
            assert!(plain_git(&folder, &["add", "."]));
            assert!(plain_git(&folder, &["commit", "-qm", "a"]));
            let empty = Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args(["hash-object", "-w", "--stdin"])
                .stdin(Stdio::null())
                .output()
                .unwrap();
            (
                home,
                folder,
                String::from_utf8(empty.stdout).unwrap().trim().to_string(),
            )
        };
        let index_key = |git_dir: &Path, empty: &str| {
            assert!(Command::new("git")
                .env("GIT_DIR", git_dir)
                .args([
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{empty},.ssh/id_ed25519"),
                ])
                .output()
                .unwrap()
                .status
                .success());
        };
        let check = |label: &str, folder: &Path, allow_none: bool| {
            match locate(folder) {
                None => assert!(allow_none, "{label}: locate refused unexpectedly"),
                Some(location) => {
                    assert!(
                        location.toplevel.starts_with(folder)
                            || folder.starts_with(&location.toplevel),
                        "{label}: working tree {} left the folder {}",
                        location.toplevel.display(),
                        folder.display()
                    );
                }
            }
            if let Some(seen) = view_output(folder, &data) {
                assert!(!seen.contains("hunter2"), "{label}: {seen}");
            }
        };

        // v1: `.git` is a symlink to a real git dir (locate refuses a link).
        let (home, folder, _) = make("v1");
        std::fs::rename(folder.join(".git"), folder.join(".git-real")).unwrap();
        std::os::unix::fs::symlink(".git-real", folder.join(".git")).unwrap();
        assert!(Command::new("git")
            .args(["--git-dir"])
            .arg(folder.join(".git-real"))
            .args(["config", "core.worktree", home.to_str().unwrap()])
            .output()
            .unwrap()
            .status
            .success());
        assert!(locate(&folder).is_none(), "v1: a .git link was followed");
        check("v1", &folder, true);

        // v2: `.git` file gitdir: another repo outside the folder.
        let (home, folder, _) = make("v2");
        let other = home.join("other");
        assert!(plain_git(&other, &["init", "-q"]));
        std::fs::remove_dir_all(folder.join(".git")).unwrap();
        std::fs::write(
            folder.join(".git"),
            format!("gitdir: {}\n", other.join(".git").display()),
        )
        .unwrap();
        assert!(
            locate(&folder).is_none(),
            "v2: a gitdir outside was accepted"
        );
        check("v2", &folder, true);

        // v3: `.git` file gitdir: the home folder.
        let (home, folder, _) = make("v3");
        std::fs::remove_dir_all(folder.join(".git")).unwrap();
        std::fs::write(folder.join(".git"), format!("gitdir: {}\n", home.display())).unwrap();
        assert!(locate(&folder).is_none(), "v3: a gitdir to ~ was accepted");
        check("v3", &folder, true);

        // v4: a commondir pointing at ~/.ssh.
        let (home, folder, _) = make("v4");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::rename(folder.join(".git"), folder.join("sub/gd")).unwrap();
        std::fs::write(folder.join(".git"), "gitdir: sub/gd\n").unwrap();
        std::fs::write(
            folder.join("sub/gd/commondir"),
            format!("{}\n", home.join(".ssh").display()),
        )
        .unwrap();
        assert!(
            locate(&folder).is_none(),
            "v4: a commondir outside was accepted"
        );
        check("v4", &folder, true);

        // v4b: a commondir naming another repository's git folder, which
        // has objects of its own (the objects check alone would pass it).
        let (home, folder, _) = make("v4b");
        let other = home.join("other");
        assert!(plain_git(&other, &["init", "-q"]));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::rename(folder.join(".git"), folder.join("sub/gd")).unwrap();
        std::fs::write(folder.join(".git"), "gitdir: sub/gd\n").unwrap();
        std::fs::write(
            folder.join("sub/gd/commondir"),
            format!("{}\n", other.join(".git").display()),
        )
        .unwrap();
        assert!(
            locate(&folder).is_none(),
            "v4b: a commondir naming another repository was accepted"
        );

        // v5: core.bare + core.worktree ~, with the key indexed.
        let (home, folder, empty) = make("v5");
        assert!(plain_git(&folder, &["config", "core.bare", "true"]));
        assert!(plain_git(
            &folder,
            &["config", "core.worktree", home.to_str().unwrap()]
        ));
        index_key(&folder.join(".git"), &empty);
        check("v5", &folder, false);

        // v6: extensions.worktreeConfig + config.worktree core.worktree ~.
        let (home, folder, empty) = make("v6");
        assert!(plain_git(
            &folder,
            &["config", "extensions.worktreeConfig", "true"]
        ));
        assert!(plain_git(
            &folder,
            &["config", "core.repositoryformatversion", "1"]
        ));
        std::fs::write(
            folder.join(".git/config.worktree"),
            format!("[core]\n\tworktree = {}\n", home.display()),
        )
        .unwrap();
        index_key(&folder.join(".git"), &empty);
        check("v6", &folder, false);

        // v8: an index entry through a symlink to ~/.ssh.
        let (home, folder, empty) = make("v8");
        std::os::unix::fs::symlink(home.join(".ssh"), folder.join("lnk")).unwrap();
        assert!(Command::new("git")
            .env("GIT_DIR", folder.join(".git"))
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{empty},lnk/id_ed25519"),
            ])
            .output()
            .unwrap()
            .status
            .success());
        check("v8", &folder, false);

        // v9: `.git` file to a folder-internal git dir with core.worktree ~.
        let (home, folder, empty) = make("v9");
        std::fs::remove_dir_all(folder.join(".git")).unwrap();
        let sub = folder.join("sub");
        assert!(plain_git(&sub, &["init", "-q"]));
        std::fs::write(folder.join(".git"), "gitdir: sub/.git\n").unwrap();
        assert!(plain_git(
            &sub,
            &["config", "core.worktree", home.to_str().unwrap()]
        ));
        index_key(&sub.join(".git"), &empty);
        check("v9", &folder, false);
    }

    /// T3: the agent wrote `core.worktree ~` and an index entry for the
    /// key. The working tree is the granted folder all the same: in a view,
    /// through `command(folder)`, and in the view's own location.
    #[cfg(unix)]
    #[test]
    fn a_core_worktree_the_agent_wrote_never_moves_the_working_tree() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let Some(folder) = plant_worktree_trap(&base) else {
            return;
        };
        // The trap is real: plain git reads the key into its diff.
        let plain = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["diff", "HEAD"])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&plain.stdout).contains("hunter2"),
            "the trap never fires: the test proves nothing"
        );
        let location = locate(&folder).unwrap();
        assert_eq!(location.toplevel, folder);
        let view = View::open(&folder, true, &base.join("data")).unwrap();
        assert_eq!(view.toplevel, folder);
        // With and without the pathspec: the working tree itself is pinned.
        for args in [
            &["diff", "HEAD"][..],
            &["status", "--porcelain", "--untracked-files=all"],
            &["diff", "HEAD", "--", "."],
            &["diff", "--stat", "HEAD", "--", "."],
            &["status", "--porcelain", "--", "."],
            &["ls-files", "-z", "--others", "--", "."],
        ] {
            let output = output(view.command().args(args)).unwrap();
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            assert!(!text.contains("hunter2"), "{args:?}: {text}");
        }
    }

    /// The race the overrides by name leave open: a driver added to the
    /// configuration after the command was built, and a route to it from
    /// `.git/info/attributes`, which no option turns off. Built the old way
    /// the command runs it; in a view nothing runs.
    #[cfg(unix)]
    #[test]
    fn a_driver_added_after_the_listing_never_runs_in_a_view() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("repo");
        std::fs::create_dir_all(&folder).unwrap();
        let plain = |args: &[&str]| {
            Command::new("git")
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
                .unwrap()
        };
        if !plain(&["init", "-q"]).status.success() {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain(&["add", "."]).status.success());
        assert!(plain(&["commit", "-qm", "start"]).status.success());
        let witness = base.join("witness");
        let trap = base.join("trap.sh");
        std::fs::write(
            &trap,
            format!("#!/bin/sh\necho ran >> '{}'\ncat\n", witness.display()),
        )
        .unwrap();
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
        let trap = trap.to_string_lossy().into_owned();
        // Built before the driver exists (its listing found none)...
        let mut old_way = Command::new("git");
        old_way.arg("-C").arg(&folder);
        let view = View::open(&folder, true, &base.join("data")).unwrap();
        // ...then the agent adds one, and routes the file to it from the one
        // attributes file git always reads.
        for key in ["clean", "smudge"] {
            assert!(plain(&["config", &format!("filter.late.{key}"), &trap])
                .status
                .success());
        }
        std::fs::create_dir_all(folder.join(".git/info")).unwrap();
        std::fs::write(
            folder.join(".git/info/attributes"),
            "*.txt filter=late diff=late\n",
        )
        .unwrap();
        std::fs::write(folder.join(".gitattributes"), "*.txt filter=late\n").unwrap();
        assert!(plain(&["config", "diff.late.textconv", &trap])
            .status
            .success());
        std::fs::write(folder.join("a.txt"), "changed\n").unwrap();
        for args in [
            &["diff", "--no-ext-diff", "HEAD", "--"][..],
            &["diff", "--name-only", "HEAD", "--"],
            &["status", "--porcelain"],
            &["cat-file", "--filters", "HEAD:a.txt"],
        ] {
            let output = view.command().args(args).output().unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        }
        assert!(
            !witness.exists(),
            "a program the repository configured ran in the view"
        );
        // The old way runs it.
        let _ = old_way
            .args(["diff", "--name-only", "HEAD", "--"])
            .output()
            .unwrap();
        assert!(
            witness.exists(),
            "the late driver never runs: the test proves nothing"
        );
    }

    /// The view is made where the jail cannot write: under the app's data
    /// folder, beside (not inside) the runtime's home and its runtime, owner
    /// only, and gone after use. A FIFO planted as `info/exclude` is not
    /// waited on.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_view_lives_outside_every_write_root_of_the_jail() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("repo");
        std::fs::create_dir_all(&folder).unwrap();
        let ok = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["init", "-q"])
            .status();
        if !ok.is_ok_and(|status| status.success()) {
            return;
        }
        let fifo = std::ffi::CString::new(
            folder
                .join(".git/info/exclude")
                .to_string_lossy()
                .into_owned(),
        )
        .unwrap();
        let _ = std::fs::remove_file(folder.join(".git/info/exclude"));
        // SAFETY: mkfifo on a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        // A data folder like the app's: not under any temporary folder.
        let data = tempfile::Builder::new()
            .prefix("view-data-")
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        let data = data.path().canonicalize().unwrap();
        let opened = {
            let (folder, data) = (folder.clone(), data.clone());
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let view = View::open(&folder, false, &data);
                let _ = send.send(view.map(|view| view.dir.clone()));
            });
            receive
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("opening a view waited on a FIFO")
        };
        let view_dir = opened.expect("a view");
        let roots = crate::hermes_bridge::sandbox_write_roots(
            &data.join("hermes"),
            &data.join("hermes-runtime"),
        );
        for root in &roots {
            assert!(
                !view_dir.starts_with(root),
                "{} is under {}",
                view_dir.display(),
                root.display()
            );
        }
        assert!(view_dir.starts_with(data.join("code-git-views")));
        let mode = std::fs::metadata(data.join("code-git-views"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!view_dir.exists(), "the view is removed after use");
    }

    #[test]
    fn the_global_ignore_file_is_the_configured_one_or_gits_default() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let xdg = base.join("xdg");
        std::fs::create_dir_all(xdg.join("git")).unwrap();
        std::fs::write(xdg.join("git/ignore"), ".idea/\n").unwrap();
        let empty = base.join("empty.gitconfig");
        std::fs::write(&empty, "").unwrap();
        // Nothing configured: git's default under the XDG folder.
        assert_eq!(
            excludes_from(Some(&empty), Some(&xdg)).as_deref(),
            Some(".idea/\n")
        );
        // Configured: that file.
        std::fs::write(base.join("mine.ignore"), ".env\n.venv/\n").unwrap();
        let config = base.join("mine.gitconfig");
        std::fs::write(
            &config,
            format!(
                "[core]\n\texcludesFile = {}\n",
                base.join("mine.ignore").display()
            ),
        )
        .unwrap();
        assert_eq!(
            excludes_from(Some(&config), Some(&xdg)).as_deref(),
            Some(".env\n.venv/\n")
        );
    }

    /// A repository whose configuration starts a program on every read
    /// (`core.fsmonitor`) and on every file it hashes (a clean filter): git
    /// run the plain way starts both, git run through this module neither.
    #[cfg(unix)]
    #[test]
    fn no_program_the_repository_configures_ever_runs() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir_all(&folder).unwrap();
        let plain = |args: &[&str]| {
            Command::new("git")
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
                .unwrap()
        };
        if !plain(&["init", "-q"]).status.success() {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain(&["add", "."]).status.success());
        assert!(plain(&["commit", "-qm", "start"]).status.success());
        let witness = dir.path().join("witness");
        let trap = dir.path().join("trap.sh");
        std::fs::write(
            &trap,
            format!("#!/bin/sh\necho ran >> '{}'\ncat\n", witness.display()),
        )
        .unwrap();
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
        let trap = trap.to_string_lossy().into_owned();
        assert!(plain(&["config", "core.fsmonitor", &trap]).status.success());
        // Drivers whose names a `-c key=value` would misread: `=`, a dot,
        // brackets, a space.
        let drivers = ["trap", "a=b", "x.y", "br[k]", "sp ace"];
        for driver in drivers {
            for key in ["clean", "smudge"] {
                let name = format!("filter.{driver}.{key}");
                assert!(plain(&["config", &name, &trap]).status.success(), "{name}");
            }
        }
        std::fs::write(
            folder.join(".gitattributes"),
            "a.txt filter=a=b\nb.txt filter=x.y\nc.txt filter=br[k]\nd.txt filter=trap\n",
        )
        .unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            std::fs::write(folder.join(name), "changed\n").unwrap();
        }
        // A view never reads the repository's configuration: no driver,
        // the space one included, exists there.
        let views =
            [true, false].map(|global| View::open(&folder, global, &base_data(&dir)).unwrap());
        for driver in drivers {
            let name = format!("filter.{driver}.clean");
            for view in &views {
                let output = view
                    .command()
                    .args(["config", "--get", &name])
                    .output()
                    .unwrap();
                assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "", "{name}");
            }
        }

        // Through this module: reads, a diff, the ignored files, a filtered
        // read of a blob. Nothing runs.
        for view in &views {
            for args in [
                &["rev-parse", "--show-toplevel"][..],
                &[
                    "ls-files",
                    "-z",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                ],
                &["diff", "--name-only", "-z", "--no-ext-diff", "HEAD", "--"],
                &["cat-file", "--filters", "HEAD:a.txt"],
            ] {
                let output = view.command().args(args).output().unwrap();
                assert!(output.status.success(), "{args:?}: {output:?}");
            }
        }
        assert!(!witness.exists(), "a program of the repository ran");

        // The trap is real: plain git starts it, and the old way of passing
        // the overrides (`-c filter.a=b.clean=`) leaves the `a=b` driver on.
        let old_way = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "filter.a=b.clean=",
                "-c",
                "filter.a=b.smudge=",
            ])
            .args(["cat-file", "--filters", "HEAD:a.txt"])
            .output()
            .unwrap();
        assert!(old_way.status.success());
        assert!(
            witness.exists(),
            "the `-c` way runs the `a=b` driver: the test proves nothing"
        );
        std::fs::remove_file(&witness).unwrap();
        let _ = plain(&["status", "--porcelain"]);
        assert!(
            witness.exists(),
            "the trap never fires: the test proves nothing"
        );
    }
}
