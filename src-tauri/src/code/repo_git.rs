//! Git on the person's repository, read only and never running what the
//! repository configures (ADR-0124, addendum of 2026-10-24).
//!
//! The working folder is writable by the agent, its `.git/config` included.
//! A git command the app runs there (`git -C <folder> ...`) reads that file,
//! and several settings in it name a program git starts: `core.fsmonitor`
//! (started whenever the index is read), a filter driver's `clean`,
//! `smudge` or `process` (started on a file the attributes route to it),
//! `core.sshCommand`, a hook; `diff.external` and a `textconv` start only
//! for a diff with its text, which the app never asks for (and its diffs
//! say `--no-ext-diff --no-textconv`). Run by the
//! app, any of them would execute the agent's program outside the write
//! jail. So every command aimed at the person's repository goes through
//! [`command`], which overrides each of those in the command's own scope
//! (where it outranks every configuration file) and forbids every
//! transport; the filter drivers are overridden by name, after listing the
//! ones the configuration defines. The overrides travel in
//! `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`, key and
//! value apart, never as `-c key=value`: a driver is named by the repository,
//! and a name with `=` in it (`-c filter.a=b.clean=`) would be read as the key
//! `filter.a` set to `b.clean=`, neutralizing nothing. Nothing is written to
//! the repository: optional locks are off, and the commands used are reads.
//!
//! Two flavours: [`command`] keeps the person's own global configuration
//! (the legacy review, whose ignore rules and line endings are theirs), and
//! [`isolated`] reads no global or system configuration at all (the shadow
//! store, which takes only the person's global ignore file, read here once,
//! [`global_excludes`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};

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

/// The filter drivers the configuration seen from `folder` defines (the
/// repository's, plus the global one when `global`), whatever their names
/// hold (`=`, dots, spaces, brackets).
fn filter_drivers(folder: &Path, global: bool) -> Vec<String> {
    let mut query = base(global, &[]);
    if let Some(location) = locate(folder) {
        query.env("GIT_DIR", &location.git_dir);
    }
    query.arg("-C").arg(folder);
    drivers_listed(query)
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
/// git folder), never from what the repository's configuration says. Its
/// `core.worktree`, which the agent can write (pointing the working tree at
/// the home folder, say), is overridden by an explicit `GIT_WORK_TREE`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub toplevel: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

/// The repository around `folder`, or `None` (no `.git` upward, or one
/// that is a link).
#[must_use]
pub fn locate(folder: &Path) -> Option<Location> {
    let start = std::fs::canonicalize(folder).ok()?;
    let mut dir = start.as_path();
    loop {
        let dotgit = dir.join(".git");
        match std::fs::symlink_metadata(&dotgit) {
            Ok(meta) if meta.is_dir() => {
                return Some(location(dir, dotgit));
            }
            Ok(meta) if meta.is_file() => {
                let text = String::from_utf8(read_regular(&dotgit)?).ok()?;
                let named = text.lines().next()?.strip_prefix("gitdir:")?.trim();
                let git_dir = std::fs::canonicalize(dir.join(named)).ok()?;
                return Some(location(dir, git_dir));
            }
            // A link named `.git` is not followed.
            Ok(_) => return None,
            Err(_) => {}
        }
        dir = dir.parent()?;
    }
}

fn location(toplevel: &Path, git_dir: PathBuf) -> Location {
    let common_dir = read_regular(&git_dir.join("commondir"))
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|text| git_dir.join(text.trim()))
        .and_then(|path| std::fs::canonicalize(path).ok())
        .unwrap_or_else(|| git_dir.clone());
    Location {
        toplevel: toplevel.to_path_buf(),
        git_dir,
        common_dir,
    }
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

fn with_drivers(folder: &Path, global: bool) -> Command {
    let overrides = switched_off(filter_drivers(folder, global));
    let mut command = base(global, &overrides);
    // The git folder and the working tree are the app's, found from the
    // granted folder: never a `core.worktree` of the repository's.
    if let Some(location) = locate(folder) {
        command
            .env("GIT_DIR", &location.git_dir)
            .env("GIT_WORK_TREE", &location.toplevel);
    }
    command.arg("-C").arg(folder);
    command
}

/// `git -C <folder>` with the person's global configuration, every program
/// the configuration could start switched off.
#[must_use]
pub fn command(folder: &Path) -> Command {
    with_drivers(folder, true)
}

/// `git -C <folder>` without any global or system configuration, every
/// program the repository's configuration could start switched off.
#[must_use]
pub fn isolated(folder: &Path) -> Command {
    with_drivers(folder, false)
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

/// Runs `command` (stdin fed from `input`, outputs captured) and kills it,
/// with every process it started (its own process group), past `limit`: a
/// FIFO planted where git reads (a `.gitignore`, a `.gitattributes`) would
/// otherwise hold the app, and a lock with it, for ever. A command killed so
/// fails with `TimedOut`.
pub fn output_within(
    command: &mut Command,
    input: Option<&[u8]>,
    limit: std::time::Duration,
) -> std::io::Result<std::process::Output> {
    use std::io::{Read as _, Write as _};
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
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let reading_out = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(out) = out.as_mut() {
            let _ = out.read_to_end(&mut bytes);
        }
        bytes
    });
    let reading_err = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(err) = err.as_mut() {
            let _ = err.read_to_end(&mut bytes);
        }
        bytes
    });
    let deadline = std::time::Instant::now() + limit;
    let mut pause = std::time::Duration::from_millis(1);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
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
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_millis(20));
    };
    Ok(std::process::Output {
        status,
        stdout: reading_out.join().unwrap_or_default(),
        stderr: reading_err.join().unwrap_or_default(),
    })
}

/// [`output_within`] at [`GIT_LIMIT`].
pub fn output(command: &mut Command) -> std::io::Result<std::process::Output> {
    output_within(command, None, GIT_LIMIT)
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

/// Git for a folder of the app's own (the shadow store): no system or global
/// configuration, every program neutralized as in [`command`], `overrides`
/// last (they win). The one factory with [`command`] and [`isolated`]: no git
/// the app runs outside the jail is built any other way.
#[must_use]
pub fn bare(overrides: &[(&str, &str)]) -> Command {
    let mut all = vec![("core.attributesFile".to_string(), null_device().to_string())];
    all.extend(
        overrides
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string())),
    );
    base(false, &all)
}

/// [`bare`] on the git folder `git_dir` (`GIT_DIR`), with every filter
/// driver its configuration defines switched off, as [`command`] does, the
/// person's global ones listed too (they are not read here, but a driver
/// named in neither is the only kind left to run). A store the app owns
/// should define none: this is what keeps it so if one is ever written.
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
    command.env("GIT_DIR", git_dir);
    command
}

/// The empty tree, in each object format.
const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const EMPTY_TREE_SHA256: &str = "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

/// A read-only view of the person's repository for the commands that could
/// run a filter (a diff or a status against the working tree, a filtered
/// read of a blob). Overriding drivers by name leaves a race (the agent can
/// add a driver to `.git/config` between the listing and the command) and
/// `$GIT_DIR/info/attributes`, which no option turns off (checked with git
/// 2.50: `--attr-source` and `GIT_ATTR_SOURCE` stop `.gitattributes` only).
/// A view closes both: a git folder of the app's own (in the temporary
/// folder) whose configuration defines no driver and that has no
/// `info/attributes`, borrowing the repository's objects, a copy of its
/// index and of its `info/exclude`, over its working tree; `.gitattributes`
/// read from the empty tree (`GIT_ATTR_SOURCE`, git 2.40 or later; older,
/// the variable is ignored and the working tree's attributes are read, but
/// no driver exists for them to name); `core.attributesFile` on
/// `/dev/null`; and the person's own global drivers, which the agent cannot
/// write, switched off by name. No filter and no textconv is ever looked
/// up, whatever the repository's configuration says now or later.
pub struct View {
    dir: PathBuf,
    toplevel: PathBuf,
    folder: PathBuf,
    objects: PathBuf,
    empty_tree: &'static str,
    global: bool,
}

impl Drop for View {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl View {
    /// A view of the repository around `folder`; `None` outside one (or
    /// when its layout cannot be copied, a split index for one).
    #[must_use]
    pub fn open(folder: &Path, global: bool, data_dir: &Path) -> Option<Self> {
        // Where the repository is, found by the app (`locate`): the working
        // tree is never the one its configuration names.
        let Location {
            toplevel,
            git_dir,
            common_dir,
        } = locate(folder)?;
        let format = isolated(folder)
            .args(["rev-parse", "--show-object-format"])
            .output_timed()
            .ok()
            .filter(|output| output.status.success())?;
        let sha256 = String::from_utf8_lossy(&format.stdout).trim() == "sha256";
        let head = isolated(folder)
            .args(["rev-parse", "--verify", "-q", "HEAD"])
            .output_timed()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string());
        // Under the app's data folder, which no write root of the jail spans
        // (unlike the temporary folders, which the agent writes): the agent
        // cannot plant a configuration or an attributes file in the view.
        let root = views_root(data_dir).ok()?;
        let dir = root.join(uuid::Uuid::new_v4().simple().to_string());
        make_private_dir(&dir).ok()?;
        let view = Self {
            dir: dir.clone(),
            toplevel,
            folder: folder.to_path_buf(),
            objects: common_dir.join("objects"),
            empty_tree: if sha256 {
                EMPTY_TREE_SHA256
            } else {
                EMPTY_TREE_SHA1
            },
            global,
        };
        std::fs::create_dir_all(dir.join("objects").join("info")).ok()?;
        std::fs::create_dir_all(dir.join("refs").join("heads")).ok()?;
        std::fs::create_dir_all(dir.join("info")).ok()?;
        let config = if sha256 {
            "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\tobjectFormat = sha256\n"
        } else {
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n"
        };
        std::fs::write(dir.join("config"), config).ok()?;
        let head = head.filter(|sha| sha.chars().all(|c| c.is_ascii_hexdigit()) && sha.len() >= 40);
        std::fs::write(
            dir.join("HEAD"),
            head.map_or_else(
                || "ref: refs/heads/none\n".to_string(),
                |sha| format!("{sha}\n"),
            ),
        )
        .ok()?;
        // Read without following a link and without blocking on a FIFO:
        // only a regular file is copied.
        if let Some(index) = read_regular(&git_dir.join("index")) {
            std::fs::write(dir.join("index"), index).ok()?;
        }
        if let Some(exclude) = read_regular(&common_dir.join("info").join("exclude")) {
            std::fs::write(dir.join("info").join("exclude"), exclude).ok()?;
        }
        Some(view)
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
            query.env("GIT_DIR", &self.dir).args([
                "config",
                "-z",
                "--name-only",
                "--get-regexp",
                r"^filter\.",
            ]);
            if let Ok(output) = query.output_timed() {
                for key in output.stdout.split(|byte| *byte == 0) {
                    let key = String::from_utf8_lossy(key);
                    if let Some((driver, _)) = key
                        .trim_end_matches('\n')
                        .strip_prefix("filter.")
                        .and_then(|rest| rest.rsplit_once('.'))
                    {
                        for part in ["clean", "smudge", "process"] {
                            overrides.push((format!("filter.{driver}.{part}"), String::new()));
                        }
                    }
                }
            }
        }
        let mut command = base(self.global, &overrides);
        command
            .env("GIT_DIR", &self.dir)
            .env("GIT_WORK_TREE", &self.toplevel)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.objects)
            .env("GIT_ATTR_SOURCE", self.empty_tree)
            .current_dir(&self.folder);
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

#[cfg(test)]
mod tests {
    use super::*;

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
            for (how, mut built) in [("view", view.command()), ("command", command(&folder))] {
                let output = output(built.args(args)).unwrap();
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                assert!(!text.contains("hunter2"), "{how} {args:?}: {text}");
            }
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
        let mut old_way = command(&folder);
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
        // Every driver, the space one included, reads as switched off.
        for driver in drivers {
            let name = format!("filter.{driver}.clean");
            let output = isolated(&folder)
                .args(["config", "--get", &name])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "", "{name}");
        }

        // Through this module: reads, a diff, the ignored files, a filtered
        // read of a blob. Nothing runs.
        for flavour in [command as fn(&Path) -> Command, isolated] {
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
                let output = flavour(&folder).args(args).output().unwrap();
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
