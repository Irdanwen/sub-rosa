//! The deterministic run (lot C7.4): the app lays the adopted checks over a
//! disposable export of a tree, runs them in the jail with its own command
//! line, and the exit code decides.
//!
//! - The tree is exported from the app's own capture (`code::timeline`,
//!   the shadow store outside every jail), never from the person's folder
//!   or its `.git`: what runs is what the capture recorded, and the
//!   person's folder is never written. Links and gitlinks are left out
//!   (named in the report).
//! - The export lives in a folder of the app's (`runs_root`, outside the
//!   data folder and the person's folder), granted to this run alone by a
//!   profile of its own (`hermes_bridge::headless::checks_jail_profile`):
//!   the builder's runtime cannot write it, and the run cannot write the
//!   store.
//! - The command line is the app's ([`command`]): the runner the app found
//!   on the person's `PATH` (never one in the folder), its structured
//!   reporter, the check files by name. Never `npm test`, never a script of
//!   the repository, never a command a model chose.
//! - Node and Cargo checks run one file per export, pytest all at once (one
//!   collection, one process): what one run leaves cannot change another.
//! - Every print is read again and compared before each run and after the
//!   last; a check rewritten during its own run fails it.
//! - Then the project's own checks (tests, lint, type check), those the
//!   person confirmed (lot C1.5), run in the runtime's jail on the working
//!   folder, their exit codes recorded. Language-server diagnostics are not
//!   run by the app (only Hermes starts a server); the type check stands
//!   for them here.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use super::harness::{self, Touched};
use super::outcome::{self, Run};
use super::store::{self, Broken, Store};
use super::{separation, CheckFile, CheckKind, Ecosystem, Reason};
use crate::code::timeline::Store as Timeline;
use crate::hermes_bridge::jailed_run::{self, Launch, Watch};

/// Where and how a batch runs.
pub struct Jail<'a> {
    /// The app's data folder (its jails close it; the store is there).
    pub data_dir: &'a Path,
    /// Where the disposable exports are made: the app's, outside the data
    /// folder and the person's folder.
    pub runs_root: &'a Path,
    /// The person's working folder: no runner is taken from it.
    pub folder: &'a Path,
    /// Where runners are found (the person's login `PATH`).
    pub path: &'a OsStr,
    /// One run's deadline.
    pub deadline: Duration,
    /// The harness's watch in tests, `Unwatched` in the app. Shared by the
    /// probe's parallel runs.
    pub(crate) watch: &'a (dyn Watch + Sync),
}

/// The most jailed runs of a probe at once (pass 4): each in an export and
/// jails of its own, nothing shared, so the stubs and the mutants cost
/// waves, not one run after the other.
pub const PARALLEL: usize = 6;

/// `work` over `items`, at most [`PARALLEL`] at a time, the results in the
/// items' order.
pub(crate) fn in_parallel<T: Send, R: Send>(
    items: Vec<T>,
    work: &(dyn Fn(T) -> R + Sync),
) -> Vec<R> {
    let count = items.len();
    let queue = std::sync::Mutex::new(items.into_iter().enumerate());
    let done = std::sync::Mutex::new(Vec::with_capacity(count));
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL.min(count) {
            scope.spawn(|| loop {
                let next = queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .next();
                let Some((at, item)) = next else { break };
                let result = work(item);
                done.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((at, result));
            });
        }
    });
    let mut done = done
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, result)| result).collect()
}

/// A disposable export: `dir/tree` the project, `dir/aux` the run's own
/// home, temp folder, builds and report. Removed when dropped.
///
/// Separated checks (pass 4, D6) get two more things. `dir/checks` is the
/// runner's own folder: the checks and the `package.json` files on their
/// way up, nothing of the project, so the runner never lists the project's
/// tree nor reads a size there. And each pipe sits in a folder of its own
/// (`aux/up` the runner's requests, `aux/down` the project's replies),
/// which neither side may create a file in: the only thing the two share
/// is the two pipes, each written by one side alone.
struct Export {
    dir: PathBuf,
    tree: PathBuf,
    aux: PathBuf,
    /// Where the runner reads the checks: `dir/checks` for separated
    /// checks, the tree itself otherwise.
    checks: PathBuf,
    /// Links and gitlinks of the tree, left out.
    left_out: Vec<String>,
}

/// The runner's pipe to the project, then the project's to the runner.
pub(crate) const PIPES: [(&str, &str); 2] = [("up", "req"), ("down", "resp")];

/// The two temporary folders of a run (pass 5), siblings under `aux/t`,
/// which neither side may change: the runner's own (its `TMPDIR` and
/// pytest's own temporary folder, closed to the project), and the project's
/// work folder (the project's `TMPDIR`), where the only path the runner
/// makes is the one a check hands the project (`tmp_path`, and `tmpdir`
/// made from it). What the project writes there is its answer, as a value
/// on the pipe is: the check reads it and its assertion decides.
pub(crate) const RUNNER_TMP: &str = "t/runner";
pub(crate) const PROJECT_WORK: &str = "t/project";

impl Drop for Export {
    fn drop(&mut self) {
        // `remove_dir_all` does not follow a link the run left there.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write_file(path: &Path, bytes: &[u8], executable: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options
            .mode(if executable { 0o755 } else { 0o644 })
            .custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    std::io::Write::write_all(&mut file, bytes).map_err(|error| error.to_string())
}

/// A named pipe at `path`, the app's own: the only thing the checks' runner
/// and the project's process share (the separation, pass 3).
fn make_fifo(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|error| error.to_string())?;
        // SAFETY: mkfifo(2) on a NUL-terminated path the app made.
        let done = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        if done != 0 {
            return Err(format!(
                "{}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

/// Why a check could not be laid over the tree.
enum Laid {
    Failed(String),
    /// A file of the tree stands where a check goes.
    Taken(String),
}

/// Exports `tree` of `timeline` into a new folder under `runs_root`, then
/// lays `checks` over it (new files only).
fn export(
    runs_root: &Path,
    timeline: &Timeline,
    tree: &str,
    checks: &[CheckFile],
    extra: &Extra<'_>,
    separated: bool,
) -> Result<Export, Laid> {
    let failed = |why: String| Laid::Failed(why);
    std::fs::create_dir_all(runs_root).map_err(|e| failed(e.to_string()))?;
    let dir = runs_root.join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir(&dir).map_err(|e| failed(e.to_string()))?;
    let dir = dir.canonicalize().map_err(|e| failed(e.to_string()))?;
    let made = Export {
        tree: dir.join("tree"),
        aux: dir.join("aux"),
        checks: if separated {
            dir.join("checks")
        } else {
            dir.join("tree")
        },
        dir,
        left_out: Vec::new(),
    };
    let mut made = made;
    for sub in [
        "tree",
        "checks",
        "aux/home",
        "aux/t/runner",
        "aux/p/home",
        "aux/t/project",
    ] {
        std::fs::create_dir_all(made.dir.join(sub)).map_err(|e| failed(e.to_string()))?;
    }
    for (folder, pipe) in PIPES {
        let folder = made.aux.join(folder);
        make_owned_dir(&folder).map_err(failed)?;
        make_fifo(&folder.join(pipe)).map_err(failed)?;
    }
    let entries = timeline.tree_files(tree).map_err(|e| failed(e.message))?;
    let shas: Vec<String> = entries
        .values()
        .filter(|entry| entry.mode.starts_with("100"))
        .map(|entry| entry.sha.clone())
        .collect();
    let blobs = timeline.blobs(&shas).map_err(|e| failed(e.message))?;
    for (name, entry) in &entries {
        if !entry.mode.starts_with("100") {
            made.left_out.push(name.clone());
            continue;
        }
        if name
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(failed(format!("the capture names {name:?}")));
        }
        let Some(bytes) = blobs.get(&entry.sha) else {
            return Err(failed(format!("the capture no longer holds {name}")));
        };
        write_file(&made.tree.join(name), bytes, entry.mode == "100755").map_err(failed)?;
    }
    // The app's own files over the project's (a stub of the probe, a new
    // module's stub at step 0): written over whatever the capture held.
    for file in extra.overlay {
        if super::path_problem(&file.path).is_some() {
            return Err(failed(format!("the app's stub names {:?}", file.path)));
        }
        let target = made.tree.join(&file.path);
        if target.symlink_metadata().is_ok() {
            std::fs::remove_file(&target).map_err(|e| failed(e.to_string()))?;
        }
        write_file(&target, file.content.as_bytes(), false).map_err(failed)?;
    }
    // The person's dependency folders, lent read-only (`deps`): linked, never
    // copied; the run's jail cannot write through the link.
    for (name, target) in &extra.links {
        let link = made.tree.join(name);
        if link.symlink_metadata().is_ok() {
            return Err(failed(format!("the capture holds {name}")));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, &link).map_err(|e| failed(e.to_string()))?;
    }
    for check in checks {
        let lower = check.path.to_ascii_lowercase();
        if entries
            .keys()
            .any(|name| name.to_ascii_lowercase() == lower)
            || made.tree.join(&check.path).symlink_metadata().is_ok()
        {
            return Err(Laid::Taken(check.path.clone()));
        }
        write_file(
            &made.checks.join(&check.path),
            check.content.as_bytes(),
            false,
        )
        .map_err(failed)?;
    }
    if separated {
        // What Node reads on the checks' way up (`type`, `imports`): the
        // tree's `package.json` files there, and the lent `node_modules`.
        let mut ups = BTreeSet::new();
        for check in checks {
            let mut at = Path::new(&check.path).parent();
            while let Some(dir) = at {
                ups.insert(dir.join("package.json"));
                at = dir.parent();
            }
        }
        for up in ups {
            let name = up.to_string_lossy().into_owned();
            if let Some(entry) = entries.get(&name).filter(|e| e.mode.starts_with("100")) {
                if let Some(bytes) = blobs.get(&entry.sha) {
                    write_file(&made.checks.join(&name), bytes, false).map_err(failed)?;
                }
            }
        }
        for (name, target) in &extra.links {
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, made.checks.join(name))
                .map_err(|e| failed(e.to_string()))?;
        }
    }
    Ok(made)
}

/// A folder only its owner may enter (a pipe's: pass 4, D6).
fn make_owned_dir(path: &Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// `text` quoted for `/bin/sh`.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The runner `name` on `path`, resolved, never inside `forbidden`.
///
/// A program that picks its role from the name it was started by (rustup's
/// proxies, volta's shims) is never run by its resolved path: `cargo`
/// resolved to `rustup` is replaced by the default toolchain's own `cargo`
/// (read from rustup's settings, no program run), and any other runner
/// whose real name is not its own is refused.
pub(crate) fn runner(name: &str, path: &OsStr, forbidden: &[&Path]) -> Option<PathBuf> {
    let found = crate::code::toolchain::which_in(name, path)?;
    let real = found.canonicalize().ok()?;
    let real = match real.file_name().and_then(OsStr::to_str) {
        Some(base) if base == name => real,
        Some(base) if name == "python3" && base.starts_with("python3") => real,
        Some("rustup") if name == "cargo" => rustup_cargo()?,
        _ => return None,
    };
    let inside = forbidden.iter().any(|root| {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        real.starts_with(&root)
    });
    (!inside).then_some(real)
}

/// The default toolchain's `cargo`, read from rustup's own settings
/// (`RUSTUP_HOME`, else `~/.rustup`): `default_toolchain`, its folder under
/// `toolchains/` (the name, or the name with the host's triple after it).
fn rustup_cargo() -> Option<PathBuf> {
    let home = std::env::var_os("RUSTUP_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup")))?;
    let settings: toml::Value =
        toml::from_str(&std::fs::read_to_string(home.join("settings.toml")).ok()?).ok()?;
    let default = settings.get("default_toolchain")?.as_str()?;
    if default.is_empty() || default.contains('/') || default.contains("..") {
        return None;
    }
    let toolchains = home.join("toolchains");
    let mut names: Vec<String> = std::fs::read_dir(&toolchains)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name == default || name.starts_with(&format!("{default}-")))
        .collect();
    names.sort();
    let chosen = names
        .iter()
        .find(|name| *name == default)
        .or(names.first())?;
    let cargo = toolchains
        .join(chosen)
        .join("bin/cargo")
        .canonicalize()
        .ok()?;
    (cargo.file_name()? == "cargo").then_some(cargo)
}

/// The folder exports are made in, resolved, or why not: never the person's
/// folder or inside it, never the data folder (every jail closes it, and the
/// store is there), never a temp folder the jails write (`sr-jail`,
/// `sr-jcli`), never one of those inside it. The caller (lot C7.5) passes a
/// folder of the app's cache.
pub(crate) fn validated_runs_root(jail: &Jail<'_>) -> Result<PathBuf, String> {
    let resolve = |path: &Path| {
        crate::hermes_bridge::headless::resolve_as_far_as_it_exists(path)
            .ok_or_else(|| format!("{} cannot be resolved", path.display()))
    };
    let root = resolve(jail.runs_root)?;
    let temp = std::env::temp_dir();
    let temp = temp.canonicalize().unwrap_or(temp);
    let mut closed = vec![
        ("the person's folder", resolve(jail.folder)?),
        ("the app's data folder", resolve(jail.data_dir)?),
        ("a folder the jails write", temp.join("sr-jail")),
        ("a folder the jails write", temp.join("sr-jcli")),
    ];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        // The person's home itself (a folder of the app's under it is fine).
        if root == resolve(&home)? {
            closed.push(("the person's home", root.clone()));
        }
    }
    for (what, path) in closed {
        if root.starts_with(&path) || path.starts_with(&root) {
            return Err(format!(
                "the runs folder {} is {what} or holds it ({})",
                root.display(),
                path.display()
            ));
        }
    }
    Ok(root)
}

/// What a run lays over the export besides the checks.
#[derive(Default)]
pub struct Extra<'a> {
    /// Files of the app's written over the project's.
    pub overlay: &'a [CheckFile],
    /// The dependency folders lent (`deps::print` at step 0), read in the
    /// person's folder.
    pub deps: &'a [(String, String)],
    /// The card's interface: the closed list of names the separation's
    /// proxies pass (`separation::proxied_names`). Empty: none.
    pub interface: &'a str,
    /// Run without the separation (pass 5: a check that runs the project's
    /// command line): its green is not verifiable.
    pub shared: bool,
    /// Links laid in the tree (filled by the run itself).
    links: Vec<(String, PathBuf)>,
}

impl<'a> Extra<'a> {
    #[must_use]
    pub fn new(overlay: &'a [CheckFile], deps: &'a [(String, String)]) -> Self {
        Self {
            overlay,
            deps,
            interface: "",
            shared: false,
            links: Vec::new(),
        }
    }

    /// The same, for the card whose interface is `interface`.
    #[must_use]
    pub fn for_card(
        overlay: &'a [CheckFile],
        deps: &'a [(String, String)],
        interface: &'a str,
    ) -> Self {
        Self {
            interface,
            ..Self::new(overlay, deps)
        }
    }
}

/// What one launch runs: the app's own line and environment.
struct Line {
    command: String,
    envs: Vec<(String, String)>,
    /// What the run reads first: the report's token, for the runners whose
    /// report is written by a reporter of the app's.
    stdin: Vec<u8>,
    /// The project's own process, for separated checks (`separation`): its
    /// line, its script, run beside the runner in a jail of its own.
    server: Option<Server>,
}

/// The project's process of one run.
struct Server {
    command: String,
    envs: Vec<(String, String)>,
    script: PathBuf,
}

/// What the app's pytest starts by: its own script, not `-m pytest`.
///
/// Before anything of the project runs:
///
/// - the report's token arrives on the standard input, which is then
///   closed for good (the code under test cannot read it again there);
/// - the report's channel (descriptor 9, the run's standard output, opened
///   by the app's line) is moved to a descriptor of a random number, closed
///   on exec, and 9 is closed: no child gets it, and nothing names it;
/// - the runner is imported from the interpreter's packages, then the
///   import path keeps only the standard library (and, for the project's
///   lent venv, the venv's packages), the export's tree and its `src/`
///   first: another copy of the project installed there, or an editable
///   install pointing at the person's folder, is never what the checks
///   import. The runner's own packages, a closed list, may still be found
///   there by a finder of the app's.
///
/// The report is the app's plugin's (`Report`), never pytest's junit: it
/// records every phase of every test and the collection, and writes one
/// JSON document, with the token, on the channel at the session's end.
/// Everything it needs (the token, the channel, `json.dumps`, `os.write`,
/// `os.close`) is taken before anything of the project is imported and
/// lives in the cells of the boot function, never in a global: `import
/// __main__` finds none of it. At the end, the module attributes it took
/// are compared with what it took (`is`): one replaced (a conftest swapping
/// `json.dumps` to rewrite the phases) and it writes nothing, so the run is
/// not verifiable. What remains: the code under test shares the runner's
/// process, and code clever enough can still reach the cells through the
/// plugin manager or rewrite pytest's own reports. Since pass 3 the
/// project's code no longer runs in this process at all (`separation`).
pub(crate) const PYTEST_BOOT: &str = r#"def _start():
    import builtins
    import fcntl
    import importlib.machinery
    import json
    import os
    import random
    import resource
    import sys
    import sysconfig
    import pathlib
    import tempfile
    import types

    tree = __TREE__
    project = __PROJECT__
    names = __NAMES__
    pipes = __PIPES__
    checks = __CHECKS__
    folder = __FOLDER__
    venv = __VENV__
    work = __WORK__

    # Everything the plugin, the encoder and the finder call once the
    # project's code may run: a closed list, taken now. `taken` and `c` are
    # made from it mechanically; nothing after this point names a builtin, a
    # module or a module's function but through `c` (held by the structural
    # test, `run_tests::the_boot_scripts_hooks_reach_only_their_cells`).
    CELLS = (
        (builtins, "any"),
        (builtins, "AssertionError"),
        (builtins, "bool"),
        (builtins, "dict"),
        (builtins, "getattr"),
        (builtins, "int"),
        (builtins, "issubclass"),
        (builtins, "list"),
        (builtins, "ord"),
        (builtins, "reversed"),
        (builtins, "str"),
        (builtins, "tuple"),
        (builtins, "type"),
        (os, "close"),
        (os, "write"),
        (json, "dumps"),
    )
    taken = tuple((module, name, getattr(module, name)) for module, name in CELLS)
    c = {name: value for module, name, value in taken}
    joined = "".join
    # A class's method is a new bound object at each read: taken once here,
    # outside the identity check (which compares module attributes).
    find = importlib.machinery.PathFinder.find_spec

    token = sys.stdin.readline().strip()
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    sys.stdin = open(os.devnull)
    soft = resource.getrlimit(resource.RLIMIT_NOFILE)[0]
    top = min(soft if soft > 0 else 256, 1024) - 1
    channel = fcntl.fcntl(9, fcntl.F_DUPFD, random.SystemRandom().randrange(16, max(top, 17)))
    os.set_inheritable(channel, False)
    os.close(9)

    std = [sysconfig.get_paths()[key] for key in ("stdlib", "platstdlib")]
    under = lambda path, root: path == root or path.startswith(root.rstrip("/") + "/")
    stdlib = lambda path: "site-packages" not in path and any(under(path, root) for root in std)
    site = [path for path in sys.path[1:] if path and not stdlib(path)]
    runner = ("pytest", "_pytest", "pluggy", "iniconfig", "packaging", "exceptiongroup", "tomli", "pygments", "colorama", "py")
    import pytest
    import _pytest
    import _pytest.python  # noqa: F401
    import pluggy
    from _pytest.outcomes import Failed as failed_outcome

    # Where a frame is the runner's or the standard library's, not the
    # project's: a generated frame (`<string>`) is the project's.
    hidden = tuple(
        root.rstrip("/") + "/"
        for root in std + [os.path.dirname(_pytest.__file__), os.path.dirname(pytest.__file__), os.path.dirname(pluggy.__file__)]
    )

    class Runner:
        def find_spec(self, name, path=None, target=None):
            if path is None and name.split(".")[0] in runner:
                return find(name, site)
            return None

    def crash(report):
        # The last entry of the traceback as pytest shows it.
        longrepr = report.longrepr
        chain = c["getattr"](longrepr, "chain", None)
        shown = chain[-1][0] if chain else c["getattr"](longrepr, "reprtraceback", None)
        where = None
        for entry in c["reversed"](c["getattr"](shown, "reprentries", None) or []):
            place = c["getattr"](entry, "reprfileloc", None)
            if place is not None:
                where = [c["str"](place.path), c["int"](place.lineno or 0)]
                break
        found = c["getattr"](longrepr, "reprcrash", None)
        if found is not None:
            return {"path": c["str"](found.path), "line": c["int"](found.lineno or 0), "message": c["str"](found.message)[:2000], "where": where}
        return {"path": "", "line": 0, "message": c["str"](longrepr)[:2000], "where": where}

    def deepest(excinfo):
        # Where the exception was really raised: the deepest frame of the
        # whole traceback that is neither the runner's nor the standard
        # library's, `__tracebackhide__` ignored.
        for entry in c["reversed"](c["list"](excinfo.traceback)):
            path = c["str"](entry.path)
            if not path.startswith(hidden):
                return [path, c["int"](entry.lineno) + 1]
        return None

    collected = [None]
    hits = []
    current = [None]
    phases = []
    collect_errors = []
    raised = {}

    class Report:
        def pytest_runtest_makereport(self, item, call):
            if call.excinfo is not None:
                kind_of = call.excinfo.type
                if c["issubclass"](kind_of, boundary_class[0]):
                    named = "boundary"
                elif c["issubclass"](kind_of, c["AssertionError"]):
                    named = "assertion"
                elif c["issubclass"](kind_of, failed_outcome):
                    named = "failed"
                else:
                    named = "other"
                raised[(item.nodeid, call.when)] = (named, deepest(call.excinfo))
            return None

        def pytest_runtest_logstart(self, nodeid, location):
            current[0] = nodeid

        def pytest_collection_finish(self, session):
            collected[0] = [item.nodeid for item in session.items]

        def pytest_collectreport(self, report):
            if report.failed:
                collect_errors.append(c["dict"](nodeid=report.nodeid, boundary=c["any"](at is None for at, why in hits), **crash(report)))

        def pytest_runtest_logreport(self, report):
            entry = {"nodeid": report.nodeid, "when": report.when, "outcome": report.outcome}
            for at, why in hits:
                if at == report.nodeid:
                    entry["boundary"] = why
                    break
            if report.failed:
                entry.update(crash(report))
                named, raised_at = raised.get((report.nodeid, report.when), ("other", None))
                entry["exception"] = named
                entry["raised_at"] = raised_at
            phases.append(entry)

        def pytest_sessionfinish(self, session, exitstatus):
            # A cell replaced since the start (by the project's code, a
            # conftest): no report at all, so the run is not verifiable.
            if c["any"](c["getattr"](module, name, None) is not value for module, name, value in taken):
                c["close"](channel)
                return
            body = dumps({"token": token, "collected": collected[0], "phases": phases, "collect_errors": collect_errors}).encode("ascii")
            while body:
                body = body[c["write"](channel, body):]
            c["close"](channel)

    def quoted(value):
        out = ['"']
        for char in value:
            point = c["ord"](char)
            if char == '"' or char == "\\":
                out.append("\\" + char)
            elif 0x20 <= point < 0x7F:
                out.append(char)
            elif point < 0x10000:
                out.append("\\u%04x" % point)
            else:
                point -= 0x10000
                out.append("\\u%04x\\u%04x" % (0xD800 + (point >> 10), 0xDC00 + (point & 0x3FF)))
        out.append('"')
        return joined(out)

    def dumps(value):
        # The report's own encoder: built-in types only, through its cells,
        # never the json module, which the project could have rewritten.
        kind = c["type"](value)
        if value is None:
            return "null"
        if kind is c["bool"]:
            return "true" if value else "false"
        if kind is c["int"]:
            return "%d" % value
        if kind is c["str"]:
            return quoted(value)
        if kind is c["list"] or kind is c["tuple"]:
            return "[" + ",".join([dumps(item) for item in value]) + "]"
        if kind is c["dict"]:
            return "{" + ",".join([quoted(key) + ":" + dumps(item) for key, item in value.items()]) + "}"
        return quoted("%r" % (value,))

    # The checks' import path: the standard library and, for a lent venv,
    # its packages (no `.pth` run: `-S`). Never the tree: the project's
    # modules are the boundary's proxies (`_boundary`), its code runs in
    # its own process.
    lent = [path for path in sys.path if venv and path and "site-packages" in path and (under(path, venv) or not under(path, folder))]
    sys.path[:] = [path for path in sys.path if path and stdlib(path)] + lent
    # Only the interpreter's own finders: an editable install's finder
    # (put there by a `.pth`) could point at the person's folder.
    sys.meta_path[:] = [finder for finder in sys.meta_path if c["getattr"](finder, "__module__", "") in ("_frozen_importlib", "_frozen_importlib_external") or c["type"](finder).__module__ in ("_frozen_importlib", "_frozen_importlib_external")]
    sys.meta_path.append(Runner())
    # pytest's rewritten checks cached in the run's own folder, never read
    # back from the tree.
    sys.pycache_prefix = os.path.join(os.environ.get("TMPDIR", "/nonexistent"), "pycache")
    if pipes is None:
        # Without the separation (pass 5: a check that runs the project's
        # command line): the tree on the path, no proxy, a green not
        # verifiable.
        sys.path[:0] = [tree, tree + "/src"]
        boundary_class = [c["type"]("SubrosaNever", (BaseException,), {})]
    else:
        boundary_class = [_boundary(project, names, pipes, tree, checks, os.environ.get("TMPDIR", ""), hits, current)]
    # The project's work folder (pass 5): only the temporary path a check
    # hands the project (`tmp_path`, and `tmpdir` made from it) is made
    # there; pytest's own temporary folder and the runner's `TMPDIR` stay
    # the runner's. Declared by assignments, in a module the runner reads.
    work_plugin = types.ModuleType("subrosa_work")
    work_plugin.tmp_path = pytest.fixture(name="tmp_path")(lambda: pathlib.Path(tempfile.mkdtemp(prefix="t", dir=work)))
    plugins = [Report()] + ([work_plugin] if work else [])
    return pytest.main(sys.argv[1:], plugins=plugins)


raise SystemExit(_start())
"#;

/// The app's reporter for vitest: the token read on the standard input,
/// one JSON document on descriptor 9 at the run's end, in the shape
/// `outcome::read_js_json` reads.
const VITEST_REPORTER: &str = r#"import fs from "node:fs";

const TOKEN = fs.readFileSync(0, "utf8").trim();
let done = false;
const message = (error) => `${error?.name ?? "Error"}: ${error?.message ?? String(error)}`;
const status = (state) => (state === "passed" || state === "pass" ? "passed" : state === "failed" || state === "fail" ? "failed" : "skipped");

function write(testResults) {
  if (done) return;
  done = true;
  const numTotalTests = testResults.reduce((count, suite) => count + suite.assertionResults.length, 0);
  let body;
  try {
    body = JSON.stringify({ token: TOKEN, numTotalTests, testResults });
  } catch {
    return;
  }
  fs.writeSync(9, body);
  fs.closeSync(9);
}

export default class SubrosaReporter {
  onTestRunEnd(testModules = []) {
    write(
      testModules.map((module) => ({
        name: module.moduleId,
        message: (typeof module.errors === "function" ? module.errors() : []).map(message).join("\n"),
        assertionResults: [...module.children.allTests()].map((test) => {
          const result = test.result();
          return { fullName: test.fullName, status: status(result.state), failureMessages: (result.errors ?? []).map(message) };
        }),
      })),
    );
  }

  onFinished(files = []) {
    const walk = (task, prefix, out) => {
      if (task.type === "test") {
        const result = task.result ?? {};
        out.push({ fullName: [...prefix, task.name].join(" > "), status: status(result.state ?? task.mode), failureMessages: (result.errors ?? []).map(message) });
        return;
      }
      for (const child of task.tasks ?? []) walk(child, task.type === "suite" ? [...prefix, task.name] : prefix, out);
    };
    write(
      files.map((file) => {
        const out = [];
        walk(file, [], out);
        return { name: file.filepath, message: (file.result?.errors ?? []).map(message).join("\n"), assertionResults: out };
      }),
    );
  }
}
"#;

/// The app's reporter for jest, on the same terms as vitest's.
const JEST_REPORTER: &str = r#"const fs = require("node:fs");

const TOKEN = fs.readFileSync(0, "utf8").trim();
const status = (state) => (state === "passed" ? "passed" : state === "failed" ? "failed" : "skipped");

class SubrosaReporter {
  onRunComplete(_contexts, results) {
    const testResults = results.testResults.map((suite) => ({
      name: suite.testFilePath,
      message: suite.failureMessage || "",
      assertionResults: suite.testResults.map((test) => ({
        fullName: test.fullName,
        status: status(test.status),
        failureMessages: test.failureMessages,
        failureDetails: test.failureDetails,
      })),
    }));
    const numTotalTests = testResults.reduce((count, suite) => count + suite.assertionResults.length, 0);
    let body;
    try {
      body = JSON.stringify({ token: TOKEN, numTotalTests, testResults });
    } catch {
      return;
    }
    fs.writeSync(9, body);
    fs.closeSync(9);
  }
}

module.exports = SubrosaReporter;
"#;

/// A token for one run: what a report must carry to be read.
fn token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// The app's command line for `files` of `ecosystem` in `export`.
///
/// A runner whose report the code under test could reach (pytest, vitest,
/// jest: the tests run in its process or its workers) reports through a
/// reporter of the app's: a token for this run on the standard input, one
/// JSON document on descriptor 9 (the run's standard output, the runner's
/// own output moved to the error stream) at the end. No file of the export
/// or of `aux/` is ever read as a report, and a document without the token,
/// or with anything beside it, is no report.
fn command(
    ecosystem: Ecosystem,
    files: &[String],
    export: &Export,
    jail: &Jail<'_>,
    deps: &[(String, String)],
    interface: &str,
    nonce: &str,
) -> Result<Line, String> {
    let forbidden: [&Path; 2] = [jail.folder, jail.runs_root];
    let tree = export.tree.to_string_lossy().into_owned();
    // The runner's own folder: the checks alone for separated checks.
    let mirror = export.checks.to_string_lossy().into_owned();
    let aux = export.aux.to_string_lossy().into_owned();
    let pipes = PIPES.map(|(folder, pipe)| format!("{aux}/{folder}/{pipe}"));
    // The project's process: its own home and temp folder, nothing of the
    // runner's.
    let project_envs = |bin: &Path| {
        vec![
            ("HOME".to_string(), format!("{aux}/p/home")),
            ("TMPDIR".to_string(), format!("{aux}/{PROJECT_WORK}")),
            ("LANG".to_string(), "en_US.UTF-8".to_string()),
            ("NO_COLOR".to_string(), "1".to_string()),
            ("NODE_NO_WARNINGS".to_string(), "1".to_string()),
            ("PYTHONDONTWRITEBYTECODE".to_string(), "1".to_string()),
            ("PYTHONNOUSERSITE".to_string(), "1".to_string()),
            ("PYTHONHASHSEED".to_string(), "0".to_string()),
            (
                "PATH".to_string(),
                format!(
                    "{}:/usr/bin:/bin",
                    bin.parent()
                        .map(|dir| dir.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
            ),
        ]
    };
    let mut envs = vec![
        ("HOME".to_string(), format!("{aux}/home")),
        ("TMPDIR".to_string(), format!("{aux}/{RUNNER_TMP}")),
        ("LANG".to_string(), "en_US.UTF-8".to_string()),
        ("NO_COLOR".to_string(), "1".to_string()),
        ("FORCE_COLOR".to_string(), "0".to_string()),
    ];
    let find = |name: &str| {
        runner(name, jail.path, &forbidden)
            .ok_or_else(|| format!("{name} is not on the person's PATH (outside the folder)"))
    };
    let path_of = |bin: &Path| {
        format!(
            "{}:/usr/bin:/bin",
            bin.parent()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default()
        )
    };
    let quoted_files = || {
        let mut out = String::new();
        for file in files {
            out.push(' ');
            out.push_str(&quote(file));
        }
        out
    };
    match ecosystem {
        Ecosystem::NodeTest => {
            let node = find("node")?;
            envs.push(("PATH".into(), path_of(&node)));
            envs.push(("NODE_NO_WARNINGS".into(), "1".into()));
            let config_for = |root: &str| {
                separation::literal(&serde_json::json!({
                    "tree": root,
                    "names": separation::proxied_names(interface),
                    "checks": files,
                    "pipes": pipes,
                    "tmp": format!("{aux}/{RUNNER_TMP}"),
                }))
            };
            let hooks = export
                .aux
                .join(format!("h{}.mjs", uuid::Uuid::new_v4().simple()));
            write_file(
                &hooks,
                separation::JS_HOOKS
                    .replace("__CONFIG__", &config_for(&mirror))
                    .as_bytes(),
                false,
            )?;
            let config = config_for(&tree);
            let script = export
                .aux
                .join(format!("s{}.mjs", uuid::Uuid::new_v4().simple()));
            write_file(
                &script,
                separation::JS_SERVER
                    .replace("__CONFIG__", &config)
                    .as_bytes(),
                false,
            )?;
            let js_server = Server {
                command: format!(
                    "exec {} {}",
                    quote(&node.to_string_lossy()),
                    quote(&script.to_string_lossy())
                ),
                envs: project_envs(&node),
                script,
            };
            Ok(Line {
                command: format!(
                    "exec {} --import {} --test --test-reporter=junit --test-reporter-destination=stdout --test-concurrency=1{}",
                    quote(&node.to_string_lossy()),
                    quote(&hooks.to_string_lossy()),
                    quoted_files()
                ),
                envs,
                stdin: Vec::new(),
                server: Some(js_server),
            })
        }
        Ecosystem::Vitest | Ecosystem::Jest => {
            let package = ecosystem.as_str();
            let Some(entry) = super::deps::node_runner(jail.folder, deps, package) else {
                return Err(format!(
                    "{package} is not in a node_modules of the project lent read-only at step 0: not verifiable"
                ));
            };
            let node = find("node")?;
            envs.push(("PATH".into(), path_of(&node)));
            envs.push(("NODE_NO_WARNINGS".into(), "1".into()));
            envs.push(("CI".into(), "1".into()));
            let (reporter, text) = if ecosystem == Ecosystem::Vitest {
                (export.aux.join("subrosa-vitest.mjs"), VITEST_REPORTER)
            } else {
                (export.aux.join("subrosa-jest.cjs"), JEST_REPORTER)
            };
            write_file(&reporter, text.as_bytes(), false)?;
            let reporter = quote(&reporter.to_string_lossy());
            let args = if ecosystem == Ecosystem::Vitest {
                format!(
                    "run --root {} --reporter={reporter} --no-cache --no-file-parallelism --watch=false",
                    quote(&tree)
                )
            } else {
                format!(
                    "--rootDir {} --reporters={reporter} --ci --no-cache --runInBand --watchman=false --runTestsByPath",
                    quote(&tree)
                )
            };
            Ok(Line {
                command: format!(
                    "exec {} {} {args}{} 9>&1 1>&2",
                    quote(&node.to_string_lossy()),
                    quote(&entry.to_string_lossy()),
                    quoted_files()
                ),
                envs,
                stdin: format!("{nonce}\n").into_bytes(),
                server: None,
            })
        }
        Ecosystem::Pytest => {
            let venv = super::deps::venv_python(jail.folder, deps);
            let python = match &venv {
                // Started by its path in the folder (its venv is its prefix);
                // what it resolves to must be outside the folder.
                Some(python) => {
                    let real = python.canonicalize().map_err(|e| e.to_string())?;
                    if forbidden.iter().any(|root| {
                        real.starts_with(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()))
                    }) {
                        return Err(
                            "the project's venv holds its own interpreter: not verifiable".into(),
                        );
                    }
                    python.clone()
                }
                None => find("python3")?,
            };
            envs.push(("PATH".into(), path_of(&python)));
            envs.push(("PYTHONDONTWRITEBYTECODE".into(), "1".into()));
            envs.push(("PYTHONNOUSERSITE".into(), "1".into()));
            envs.push(("PYTEST_DISABLE_PLUGIN_AUTOLOAD".into(), "1".into()));
            // Read: the run's environment is the app's alone, so `-E` and
            // `-I` (which would drop it) are not used; `-s` drops the user's
            // packages, the boot script the rest.
            envs.push(("PYTHONHASHSEED".into(), "0".into()));
            let ini = export.aux.join("pytest.ini");
            write_file(&ini, b"[pytest]\naddopts =\n", false)?;
            // Its name drawn for this run: nothing of the project can name
            // the boot script's module in advance.
            let boot = export
                .aux
                .join(format!("b{}.py", uuid::Uuid::new_v4().simple()));
            let literal = |text: &str| serde_json::to_string(text).unwrap_or_default();
            let folder = jail
                .folder
                .canonicalize()
                .unwrap_or_else(|_| jail.folder.to_path_buf());
            // The lent venv's root, its packages kept (pass 3, N5): only the
            // paths of the person's folder outside it are dropped.
            let venv_root = match &venv {
                Some(python) => separation::literal(
                    &python
                        .parent()
                        .and_then(Path::parent)
                        .map(|root| {
                            root.canonicalize()
                                .unwrap_or_else(|_| root.to_path_buf())
                                .to_string_lossy()
                                .into_owned()
                        })
                        .unwrap_or_default(),
                ),
                None => "None".to_string(),
            };
            let names = separation::literal(&separation::proxied_names(interface));
            let checks = separation::literal(files);
            let project = separation::literal(&separation::python_modules(&export.tree, files));
            let separated = export.checks != export.tree;
            let pipes_literal = if separated {
                separation::literal(&pipes)
            } else {
                "None".to_string()
            };
            let work_literal = if separated {
                separation::literal(&format!("{aux}/{PROJECT_WORK}"))
            } else {
                "None".to_string()
            };
            let fill_at = |text: &str, root: &str| {
                text.replace("__TREE__", &literal(root))
                    .replace("__FOLDER__", &literal(&folder.to_string_lossy()))
                    .replace("__VENV__", &venv_root)
                    .replace("__NAMES__", &names)
                    .replace("__PIPES__", &pipes_literal)
                    .replace("__PROJECT__", &project)
                    .replace("__CHECKS__", &checks)
                    .replace("__WORK__", &work_literal)
            };
            write_file(
                &boot,
                fill_at(
                    &format!("{}\n\n\n{PYTEST_BOOT}", separation::PY_BOUNDARY),
                    &mirror,
                )
                .as_bytes(),
                false,
            )?;
            let script = export
                .aux
                .join(format!("s{}.py", uuid::Uuid::new_v4().simple()));
            write_file(
                &script,
                fill_at(separation::PY_SERVER, &tree).as_bytes(),
                false,
            )?;
            let py_server = Server {
                command: format!(
                    "exec {} -s -B {}",
                    quote(&python.to_string_lossy()),
                    quote(&script.to_string_lossy())
                ),
                envs: project_envs(&python),
                script,
            };
            Ok(Line {
                server: separated.then_some(py_server),
                command: format!(
                    "exec {} -s -B {} -p no:cacheprovider -c {} --rootdir={} --confcutdir={} --noconftest --import-mode=importlib -p no:junitxml -q{} 9>&1 1>&2",
                    quote(&python.to_string_lossy()),
                    quote(&boot.to_string_lossy()),
                    quote(&ini.to_string_lossy()),
                    quote(&mirror),
                    quote(&mirror),
                    quoted_files()
                ),
                envs,
                stdin: format!("{nonce}\n").into_bytes(),
            })
        }
        Ecosystem::Cargo => {
            let cargo = find("cargo")?;
            let [file] = files else {
                return Err("one Cargo check runs at a time".into());
            };
            let (crate_dir, name) = file
                .rsplit_once("tests/")
                .map(|(dir, name)| (dir.trim_end_matches('/'), name.trim_end_matches(".rs")))
                .ok_or("not an integration test")?;
            let manifest = if crate_dir.is_empty() {
                format!("{tree}/Cargo.toml")
            } else {
                format!("{tree}/{crate_dir}/Cargo.toml")
            };
            let cargo_home = export.aux.join("cargo-home");
            lend_registry(&cargo_home)?;
            envs.push(("PATH".into(), path_of(&cargo)));
            envs.push((
                "CARGO_HOME".into(),
                cargo_home.to_string_lossy().into_owned(),
            ));
            envs.push(("CARGO_TARGET_DIR".into(), format!("{aux}/target")));
            envs.push(("CARGO_TERM_COLOR".into(), "never".into()));
            envs.push(("CARGO_INCREMENTAL".into(), "0".into()));
            envs.push(("CARGO_BUILD_JOBS".into(), "2".into()));
            envs.push(("RUSTUP_AUTO_INSTALL".into(), "0".into()));
            envs.push(("RUST_BACKTRACE".into(), "0".into()));
            Ok(Line {
                command: format!(
                    "exec {} test --offline --manifest-path {} --test {} --no-fail-fast -- --test-threads=1 --color=never",
                    quote(&cargo.to_string_lossy()),
                    quote(&manifest),
                    quote(name),
                ),
                envs,
                stdin: Vec::new(),
                server: None,
            })
        }
    }
}

/// The person's Cargo registry, lent read-only to a run: its index and its
/// downloaded crates linked into the run's own `CARGO_HOME` (the jail does
/// not let the run write through them), the sources unpacked in the run's
/// own folder. `--offline`: nothing is fetched.
fn lend_registry(cargo_home: &Path) -> Result<(), String> {
    let registry = cargo_home.join("registry");
    std::fs::create_dir_all(registry.join("src")).map_err(|e| e.to_string())?;
    let person = std::env::var_os("CARGO_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")));
    let Some(person) = person else {
        return Ok(());
    };
    for part in ["index", "cache"] {
        let source = person.join("registry").join(part);
        if source.is_dir() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&source, registry.join(part)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn tail(stdout: &[u8], stderr: &[u8]) -> String {
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(stderr),
        String::from_utf8_lossy(stdout)
    );
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(4000)..].iter().collect()
}

/// Why a group could not run, as a refusal of the whole batch.
pub enum Failure {
    /// A file of the tree stands where a check goes.
    Taken(String),
    /// A check was rewritten during its own run.
    Rewritten(String),
    NotVerifiable(String),
}

/// Runs `checks` (of one ecosystem) over `tree` of `timeline`: the runs,
/// or why none could be read. `before_each` is called before each launch
/// (the store's prints compared again).
pub fn run_checks(
    jail: &Jail<'_>,
    timeline: &Timeline,
    tree: &str,
    ecosystem: Ecosystem,
    checks: &[CheckFile],
    before_each: &(dyn Fn() -> Result<(), Broken> + Sync),
) -> Result<Vec<Run>, Failure> {
    run_checks_with(
        jail,
        timeline,
        tree,
        ecosystem,
        checks,
        &Extra::default(),
        before_each,
    )
}

/// [`run_checks`] with the app's files over the project's and the
/// dependency folders lent ([`Extra`]).
pub fn run_checks_with(
    jail: &Jail<'_>,
    timeline: &Timeline,
    tree: &str,
    ecosystem: Ecosystem,
    checks: &[CheckFile],
    extra: &Extra<'_>,
    before_each: &(dyn Fn() -> Result<(), Broken> + Sync),
) -> Result<Vec<Run>, Failure> {
    let runs_root = validated_runs_root(jail).map_err(Failure::NotVerifiable)?;
    // The person's node_modules, when lent, beside the project's files.
    let mut extra = Extra {
        overlay: extra.overlay,
        deps: extra.deps,
        interface: extra.interface,
        shared: extra.shared,
        links: Vec::new(),
    };
    // Rust has no separation: a check that reads the project's sources or
    // the build's environment at compile time is no check (pass 3).
    if ecosystem == Ecosystem::Cargo {
        for check in checks {
            if let Some(token) = super::framework::rust_check_reads_the_build(&check.content) {
                return Err(Failure::NotVerifiable(format!(
                    "{} uses `{token}`: a Cargo check reads neither the project's files nor the build's environment",
                    check.path
                )));
            }
        }
    }
    if super::deps::lent(extra.deps, "node_modules")
        && matches!(
            ecosystem,
            Ecosystem::NodeTest | Ecosystem::Vitest | Ecosystem::Jest
        )
    {
        extra
            .links
            .push(("node_modules".into(), jail.folder.join("node_modules")));
    }
    let groups: Vec<Vec<&CheckFile>> = match ecosystem {
        Ecosystem::Pytest => vec![checks.iter().collect()],
        _ => checks.iter().map(|check| vec![check]).collect(),
    };
    let mut runs = Vec::new();
    for group in groups {
        before_each().map_err(|broken| Failure::NotVerifiable(broken.message()))?;
        let files: Vec<CheckFile> = group.iter().map(|check| (*check).clone()).collect();
        let separated = separation::separated(ecosystem) && !extra.shared;
        let made = match export(&runs_root, timeline, tree, &files, &extra, separated) {
            Ok(made) => made,
            Err(Laid::Taken(path)) => return Err(Failure::Taken(path)),
            Err(Laid::Failed(why)) => return Err(Failure::NotVerifiable(why)),
        };
        let names: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        let nonce = token();
        let line = command(
            ecosystem,
            &names,
            &made,
            jail,
            extra.deps,
            extra.interface,
            &nonce,
        )
        .map_err(Failure::NotVerifiable)?;
        use crate::hermes_bridge::headless::{checks_jail_profile_for, ChecksRole};
        let role = if line.server.is_some() {
            ChecksRole::Runner {
                checks: &names,
                mirror: &made.checks,
            }
        } else {
            ChecksRole::Shared
        };
        let Some(profile) =
            checks_jail_profile_for(jail.data_dir, &made.dir, &made.aux.join(RUNNER_TMP), role)
        else {
            return Err(Failure::NotVerifiable("no jail on this system".into()));
        };
        let profile_path = made.dir.join("jail.sb");
        write_file(&profile_path, profile.as_bytes(), false).map_err(Failure::NotVerifiable)?;
        let launch = Launch {
            profile: Some(profile_path),
            envs: Vec::new(),
            closed: true,
        };
        let runner_request = jailed_run::Request {
            launch: &launch,
            command: &line.command,
            cwd: &made.checks,
            stdin: line.stdin.clone(),
            deadline: jail.deadline,
            extra: line.envs.clone(),
        };
        let (ran, server_ran) = match &line.server {
            None => (jailed_run::run(&runner_request, jail.watch), None),
            Some(server) => {
                // The project's process, beside the runner: its own jail,
                // ended once the runner is.
                let Some(project_profile) = checks_jail_profile_for(
                    jail.data_dir,
                    &made.dir,
                    &made.aux.join(PROJECT_WORK),
                    ChecksRole::Project {
                        server: &server.script,
                        mirror: &made.checks,
                    },
                ) else {
                    return Err(Failure::NotVerifiable("no jail on this system".into()));
                };
                let project_path = made.dir.join("project.sb");
                write_file(&project_path, project_profile.as_bytes(), false)
                    .map_err(Failure::NotVerifiable)?;
                let project_launch = Launch {
                    profile: Some(project_path),
                    envs: Vec::new(),
                    closed: true,
                };
                let stop = std::sync::atomic::AtomicBool::new(false);
                let deadline = jail.deadline;
                let tree_dir = made.tree.clone();
                std::thread::scope(|scope| {
                    let served = scope.spawn(|| {
                        jailed_run::run_until(
                            &jailed_run::Request {
                                launch: &project_launch,
                                command: &server.command,
                                cwd: &tree_dir,
                                stdin: Vec::new(),
                                deadline,
                                extra: server.envs.clone(),
                            },
                            &jailed_run::Unwatched,
                            &stop,
                        )
                    });
                    // The server is stopped the moment the runner exits,
                    // so both runs are swept at once.
                    let ran = jailed_run::run_telling(&runner_request, jail.watch, &stop);
                    stop.store(true, std::sync::atomic::Ordering::SeqCst);
                    (ran, served.join().ok())
                })
            }
        };
        // The project's process could not be stopped, or was never there:
        // nothing of this run is read.
        let server_uncontained = match (&line.server, &server_ran) {
            (None, _) => false,
            (Some(_), Some(server)) => server.survived || server.overflowed || !server.ran,
            (Some(_), None) => true,
        };
        // A check rewritten during its own run: its run proves nothing.
        for file in &files {
            let now = std::fs::read(made.checks.join(&file.path)).unwrap_or_default();
            if store::sha256_hex(&now) != store::sha256_hex(file.content.as_bytes()) {
                return Err(Failure::Rewritten(file.path.clone()));
            }
        }
        // The report is the run's standard output, never a file: what the
        // run left in the export or in `aux/` is not read.
        let stdout = String::from_utf8_lossy(&ran.stdout).into_owned();
        let tests = if !ran.ran {
            None
        } else {
            match ecosystem {
                Ecosystem::NodeTest => outcome::read_node_junit(&stdout, &names[0]),
                Ecosystem::Pytest => outcome::read_pytest_report(
                    &stdout,
                    &names,
                    &made.checks.to_string_lossy(),
                    &nonce,
                ),
                Ecosystem::Cargo => outcome::read_libtest(&stdout, &names[0]),
                Ecosystem::Vitest | Ecosystem::Jest => {
                    outcome::read_js_json(&stdout, &made.tree.to_string_lossy(), ecosystem, &nonce)
                }
            }
        };
        // A report and an exit that disagree (pass 4, A6): neither is read,
        // the run is not verifiable; never a green, never a red either.
        let disagreed = tests
            .as_ref()
            .is_some_and(|tests| !outcome::agrees(ran.exit, tests));
        let tests = tests.filter(|_| !disagreed);
        runs.push(Run {
            files: names,
            exit: ran.exit,
            timed_out: ran.timed_out,
            uncontained: ran.survived || ran.overflowed || server_uncontained,
            disagreed,
            tests,
            tail: tail(&ran.stdout, &ran.stderr),
            left_out: made.left_out.clone(),
        });
    }
    Ok(runs)
}

// --- The control -----------------------------------------------------------

/// What a control decided. The exit codes decide it; a model's word is no
/// input here at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Green,
    Red,
    /// The builder's diff touches a check or the harness.
    Tampered,
    /// The store no longer holds what was adopted.
    PrintChanged,
    NotVerifiable,
    /// The checks passed, but their runner shares the builder's code's
    /// process (Cargo, vitest, jest: pass 4). A red there is reliable, it
    /// fails closed; a green is no proof. Given to the review with the
    /// reason: neither a green nor a question to the person.
    GreenUnverifiable,
}

/// Why the green of a check that runs the project's command line proves
/// nothing (pass 5).
pub const CLI_UNVERIFIABLE: &str = "One check runs the project's command line, so the checks ran without the separation: neither their red nor their green is verifiable.";

/// Why a green of a runner that is not separated proves nothing.
pub const UNVERIFIABLE: &str = "The checks passed, but their runner shares the process of the code under test: a red there is reliable, a green is not proof.";

/// A project check run after the adopted ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRun {
    pub id: String,
    pub kind: String,
    pub exit: Option<i32>,
    pub tail: String,
}

/// A control's report: the verdict's third source of evidence.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub task: String,
    pub batch: String,
    pub tree: String,
    pub status: Status,
    pub reasons: Vec<Reason>,
    pub touched: Vec<Touched>,
    pub runs: Vec<Run>,
    pub project: Vec<ProjectRun>,
    /// The mutation probe (passes 3 and 4): each mutant of the builder's
    /// diff the checks ran against, and its fate; the seed it was drawn
    /// with. Information for the objection seat, never a decision.
    pub mutants: Vec<super::mutation::Tried>,
    pub mutation_seed: Option<u64>,
    /// The builder's diff holds code, but no mutant of it was drawn, or
    /// none could run: said as such, never read as a probe passed.
    pub no_mutant_drawn: bool,
    /// A proved contestation on a batch never sent back: back to its
    /// author, once, with the input and both results.
    pub back_to_author: bool,
    /// The seat's rival, judged by the app (pass 5): proved, or set aside
    /// and why. `None`: no seat, or not a verified green.
    pub contestation: Option<super::objection::Contestation>,
    /// The input the check author said the card does not decide (pass 6,
    /// `answer`): the card goes on with that sentence, for the pilot.
    pub undecided: Option<String>,
    /// The round this report ends (pass 7): asked on a proved
    /// contestation, or on the same result. `None`: no round.
    pub asked: Option<super::answer::Asked>,
    pub at: String,
}

/// The project's own confirmed checks, run where its dependencies are: in
/// the runtime's jail, on the working folder.
pub struct Project<'a> {
    pub(crate) launch: &'a Launch,
    pub folder: &'a Path,
    pub trusted: &'a BTreeSet<String>,
    pub deadline: Duration,
}

/// One control of a task after the builder's commit.
pub struct Control<'a> {
    pub store: &'a Store,
    pub task: &'a str,
    /// The print the caller holds since the adoption.
    pub batch: &'a str,
    pub timeline: &'a Timeline,
    /// The tree at step 0, and the builder's.
    pub base_tree: &'a str,
    pub tree: &'a str,
    pub jail: &'a Jail<'a>,
    pub project: Option<Project<'a>>,
    /// The objection seat, asked when the mutants show something (a
    /// survivor, or no mutant at all on a diff of code). `None`: not asked.
    pub seat: Option<&'a dyn super::ObjectionSeat>,
}

fn report(control: &Control<'_>, status: Status, reasons: Vec<Reason>) -> Report {
    Report {
        task: control.task.to_string(),
        batch: control.batch.to_string(),
        tree: control.tree.to_string(),
        status,
        reasons,
        touched: Vec::new(),
        runs: Vec::new(),
        project: Vec::new(),
        mutants: Vec::new(),
        mutation_seed: None,
        no_mutant_drawn: false,
        back_to_author: false,
        contestation: None,
        undecided: None,
        asked: None,
        at: chrono::Utc::now().to_rfc3339(),
    }
}

/// Controls a task: prints, the harness guard, the checks over the
/// builder's tree, the project's checks. The report is kept in the store.
pub fn control(control: &Control<'_>) -> Report {
    let done = decide(control);
    if let Ok(value) = serde_json::to_value(&done) {
        if let Err(broken) = control.store.keep_report(control.task, &value) {
            tracing::warn!(error = %broken.message(), "a checks report was not kept");
        }
    }
    done
}

fn decide(control: &Control<'_>) -> Report {
    let broken = |broken: Broken| {
        report(
            control,
            Status::PrintChanged,
            vec![Reason::new("print_changed", "", 0, broken.message())],
        )
    };
    let loaded = match control.store.load(control.task, control.batch) {
        Ok(loaded) => loaded,
        Err(error) => return broken(error),
    };
    if !matches!(
        loaded.manifest.kind,
        CheckKind::RedGreen | CheckKind::GreenGreen
    ) {
        return report(
            control,
            Status::NotVerifiable,
            vec![Reason::new(
                "kind",
                "",
                0,
                "This card's kind has no checks to run.",
            )],
        );
    }
    // The builder's diff, every name, against the checks and the harness.
    let names = match control
        .timeline
        .changed_names(control.base_tree, control.tree)
    {
        Ok(names) => names,
        Err(error) => {
            return report(
                control,
                Status::NotVerifiable,
                vec![Reason::new("not_verifiable", "", 0, error.message)],
            )
        }
    };
    let check_paths: Vec<String> = loaded.files.iter().map(|file| file.path.clone()).collect();
    let read = |tree: &str, name: &str| control.timeline.file_at(tree, name).ok().flatten();
    let touched = harness::touched(
        &names,
        &check_paths,
        &|name| read(control.base_tree, name),
        &|name| read(control.tree, name),
    );
    if !touched.is_empty() {
        let mut done = report(
            control,
            Status::Tampered,
            touched
                .iter()
                .map(|t| Reason::new("tampered", &t.path, 0, t.why.clone()))
                .collect(),
        );
        done.touched = touched;
        return done;
    }
    // The dependency folders lent at step 0: the same now, or the run
    // would read what the builder installed.
    let now = super::deps::print_lent(control.jail.folder, &[control.jail.runs_root]);
    if now != loaded.manifest.deps {
        let changed: Vec<String> = loaded
            .manifest
            .deps
            .iter()
            .map(|(dir, _)| dir.clone())
            .chain(now.iter().map(|(dir, _)| dir.clone()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|dir| {
                loaded.manifest.deps.iter().find(|(d, _)| d == dir)
                    != now.iter().find(|(d, _)| d == dir)
            })
            .collect();
        let mut done = report(
            control,
            Status::Tampered,
            changed
                .iter()
                .map(|dir| {
                    Reason::new(
                        "deps_changed",
                        dir,
                        0,
                        "A dependency folder changed since step 0.",
                    )
                })
                .collect(),
        );
        done.touched = changed
            .into_iter()
            .map(|path| Touched {
                path,
                why: "a dependency folder lent read-only at step 0 changed".into(),
            })
            .collect();
        return done;
    }
    // Before each launch, and after the last: the store as adopted.
    let same = || unchanged(control.store, control.task, control.batch, &loaded.files);
    let green_started = std::time::Instant::now();
    let runs = match run_checks_with(
        control.jail,
        control.timeline,
        control.tree,
        loaded.manifest.ecosystem,
        &loaded.files,
        &loaded.extra(&[]),
        &same,
    ) {
        Ok(runs) => runs,
        Err(Failure::Taken(path) | Failure::Rewritten(path)) => {
            return report(
                control,
                Status::Tampered,
                vec![Reason::new(
                    "tampered",
                    &path,
                    0,
                    "A check was written over.",
                )],
            )
        }
        Err(Failure::NotVerifiable(why)) => {
            return report(
                control,
                Status::NotVerifiable,
                vec![Reason::new("not_verifiable", "", 0, why)],
            )
        }
    };
    if let Err(error) = same() {
        return broken(error);
    }
    let (status, reasons) = match outcome::green_against(&runs, &loaded.manifest.tests) {
        Ok(()) => (Status::Green, Vec::new()),
        Err(reasons) => {
            let status = if reasons.iter().any(|reason| reason.rule == "not_verifiable") {
                Status::NotVerifiable
            } else {
                Status::Red
            };
            (status, reasons)
        }
    };
    let mut done = report(control, status, reasons);
    done.runs = runs;
    // Integrity says what a green proves: only a runner apart from the
    // code under test gives a green that is one (pass 4).
    let ecosystem = loaded.manifest.ecosystem;
    if done.status == Status::Green && !separation::separated(ecosystem) {
        done.status = Status::GreenUnverifiable;
        done.reasons = vec![Reason::new("green_unverifiable", "", 0, UNVERIFIABLE)];
    }
    // A check that runs the project's command line ran without the
    // separation (pass 5): neither its green nor its red is verifiable.
    if loaded.manifest.sufficiency.shared {
        match done.status {
            Status::Green => {
                done.status = Status::GreenUnverifiable;
                done.reasons = vec![Reason::new("cli", "", 0, CLI_UNVERIFIABLE)];
            }
            Status::Red => {
                done.status = Status::NotVerifiable;
                done.reasons
                    .push(Reason::new("cli", "", 0, CLI_UNVERIFIABLE));
            }
            _ => {}
        }
    }
    // Sufficiency, measured and shown: the mutants of the builder's diff,
    // their fates for the review. Never a status changed.
    if matches!(done.status, Status::Green | Status::GreenUnverifiable) {
        let seed = super::probe::seed();
        // A mutant that loops costs no more than a quarter more than the
        // green run, within [20 s, the run's deadline]: a mutant is a
        // variant of the code that was just green, not a new program to
        // wait for. One that does not end in time did not run (stillborn).
        let bound = (green_started.elapsed() * 5 / 4).clamp(
            Duration::from_secs(20),
            control.jail.deadline.max(Duration::from_secs(20)),
        );
        let (tried, code_diff) = mutation_probe(control, &loaded, &names, seed, &same, bound);
        done.mutation_seed = Some(seed);
        done.no_mutant_drawn = code_diff
            && tried
                .iter()
                .all(|tried| tried.fate == super::mutation::Fate::Stillborn);
        done.mutants = tried;
    }
    // A contestation is a proof the app runs (pass 5): only on a verified
    // green, where the runner is apart from the code.
    if done.status == Status::Green {
        if let Some(seat) = control.seat {
            let judged = contest(control, &loaded, seat);
            // Proved, or the same result on the rival (pass 7): the check
            // author is asked what the card wants for the input, once
            // (`answer`). After that round a new rival is counted only: it
            // labels nothing and blocks nothing.
            if super::answer::asked(&judged).is_some() && !loaded.manifest.sufficiency.returned {
                done.back_to_author = true;
            }
            done.contestation = Some(judged);
        }
    }
    if let Some(project) = &control.project {
        done.project = project_checks(project);
        if matches!(done.status, Status::Green | Status::GreenUnverifiable)
            && done.project.iter().any(|run| run.exit != Some(0))
        {
            done.status = Status::Red;
            done.reasons.push(Reason::new(
                "project_red",
                "",
                0,
                "A check of the project did not pass.",
            ));
        }
    }
    done
}

/// The mutation probe of a control: the mutants of the builder's diff
/// (`mutation`), every one when affordable, else a draw without bias, each
/// run like the control itself (the same proxies, the same jails), in
/// parallel and bounded, and each one's fate; and whether the diff held
/// code at all.
fn mutation_probe(
    control: &Control<'_>,
    loaded: &store::Loaded,
    changed: &[String],
    seed: u64,
    same: &(dyn Fn() -> Result<(), Broken> + Sync),
    bound: Duration,
) -> (Vec<super::mutation::Tried>, bool) {
    let jail = Jail {
        deadline: bound.min(control.jail.deadline),
        ..*control.jail
    };
    use super::mutation::{self, Fate, Tried};
    let ecosystem = loaded.manifest.ecosystem;
    let lang = super::vet::lang(ecosystem);
    let read = |tree: &str, name: &str| {
        control
            .timeline
            .file_at(tree, name)
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    };
    // What a Rust crate loads by `#[path]` is its code, whatever its name.
    let mut loaded_by_path = BTreeSet::new();
    if ecosystem == Ecosystem::Cargo {
        for name in changed {
            if name.to_ascii_lowercase().ends_with(".rs") {
                if let Some(now) = read(control.tree, name) {
                    loaded_by_path.extend(mutation::rust_path_targets(name, &now));
                }
            }
        }
    }
    let mut all = Vec::new();
    let mut code_diff = false;
    for name in changed {
        if !mutation::is_code_of(lang, name) && !loaded_by_path.contains(name) {
            continue;
        }
        let Some(now) = read(control.tree, name) else {
            continue;
        };
        code_diff = true;
        all.extend(mutation::of_file(
            lang,
            name,
            read(control.base_tree, name).as_deref(),
            &now,
        ));
    }
    let picked = mutation::drawn(
        all,
        mutation::affordable(ecosystem),
        &mut super::probe::Draw::new(seed),
    );
    let files: Vec<String> = loaded.files.iter().map(|file| file.path.clone()).collect();
    let fates = in_parallel(picked.clone(), &|mutant: mutation::Mutant| {
        let overlay = [CheckFile {
            path: mutant.path.clone(),
            content: mutant.content.clone(),
        }];
        let ran = run_checks_with(
            &jail,
            control.timeline,
            control.tree,
            ecosystem,
            &loaded.files,
            &loaded.extra(&overlay),
            same,
        );
        match ran {
            Err(_) => Fate::Stillborn,
            Ok(runs) => {
                let verdicts: Vec<Option<bool>> = files
                    .iter()
                    .map(|file| super::probe::green(&runs, file))
                    .collect();
                if verdicts.contains(&Some(false)) {
                    Fate::Killed
                } else if verdicts.iter().all(|verdict| *verdict == Some(true)) {
                    Fate::Survived
                } else {
                    Fate::Stillborn
                }
            }
        }
    });
    let tried = picked
        .into_iter()
        .zip(fates)
        .map(|(mutant, fate)| Tried { mutant, fate })
        .collect();
    (tried, code_diff)
}

/// The objection seat's rival for a verified green, judged by the app
/// (pass 5): the checks run against the rival (condition a), then the
/// seat's input called on the builder's code and on the rival, in the
/// project's own process (condition b). Proved only if both hold.
fn contest(
    control: &Control<'_>,
    loaded: &store::Loaded,
    seat: &dyn super::ObjectionSeat,
) -> super::objection::Contestation {
    use super::objection::{self, Contestation, Reply, SetAside};
    let ecosystem = loaded.manifest.ecosystem;
    let lang = super::vet::lang(ecosystem);
    let modules = super::probe::interface_modules(lang, &loaded.manifest.interface);
    let proposal = super::Proposal {
        ecosystem,
        files: loaded.files.clone(),
    };
    let message = objection::rival_message(&loaded.manifest.interface, &modules, &proposal);
    let set_aside = |why: SetAside, input: String, detail: String| Contestation {
        proved: false,
        set_aside: Some(why),
        input,
        builder: None,
        rival: None,
        why: String::new(),
        detail,
        proposal: None,
    };
    let reply = match seat.contest(&message) {
        Ok(reply) => reply,
        // The seat's model refused: said, with its cause; no other model.
        Err(objection::SeatFailure::ModelRefused(cause)) => {
            return set_aside(SetAside::SeatRefused, String::new(), cause)
        }
        // Cut at its tokens, or empty (pass 7): said with its cause,
        // counted, never a proof, never asked again.
        Err(objection::SeatFailure::Cut(cause)) => {
            return set_aside(SetAside::Cut, String::new(), cause)
        }
        Err(objection::SeatFailure::Unavailable(cause)) => {
            return set_aside(SetAside::Unread, String::new(), cause)
        }
    };
    let rival = match objection::read(Some(&reply)) {
        Reply::Rival(rival) => rival,
        Reply::None => return set_aside(SetAside::NoRoom, String::new(), String::new()),
        Reply::Unread(why) => return set_aside(SetAside::Unread, String::new(), why),
    };
    let input = objection::input_text(&rival);
    let names = separation::proxied_names(&loaded.manifest.interface);
    if !modules.contains(&rival.path) || !names.contains(&rival.call) {
        return set_aside(
            SetAside::NotTheModule,
            input,
            format!(
                "{} is not a module and a function the card names",
                rival.path
            ),
        );
    }
    // The input must be in the card's domain (pass 6), checked by the app
    // on the form received: not of the types or the number the signature
    // writes, no proof.
    if let Err(why) = objection::in_domain(&loaded.manifest.interface, &rival.call, &rival.args) {
        return set_aside(SetAside::OutOfDomain, input, why);
    }
    let overlay = [CheckFile {
        path: rival.path.clone(),
        content: rival.content.clone(),
    }];
    let same = || Ok(());
    // (a) Every check passes on the rival.
    let green = run_checks_with(
        control.jail,
        control.timeline,
        control.tree,
        ecosystem,
        &loaded.files,
        &loaded.extra(&overlay),
        &same,
    )
    .ok()
    .map(|runs| {
        loaded
            .files
            .iter()
            .all(|file| super::probe::green(&runs, &file.path) == Some(true))
    });
    // (b) The input, on the builder's code and on the rival.
    let builder = evaluate(control, loaded, &[], &rival);
    let rival_outcome = evaluate(control, loaded, &overlay, &rival);
    let why = objection::judge(green, &builder, &rival_outcome);
    Contestation {
        proved: why.is_none(),
        set_aside: why,
        input,
        builder: Some(builder),
        rival: Some(rival_outcome),
        why: rival.why.clone(),
        detail: String::new(),
        proposal: Some(rival),
    }
}

/// A JSON value of the seat's, as the separation's wire writes it.
fn wire_arg(ecosystem: Ecosystem, value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| wire_arg(ecosystem, item)).collect())
        }
        Value::Object(map) => {
            let pairs: Vec<Value> = map
                .iter()
                .map(|(key, item)| {
                    Value::Array(vec![Value::String(key.clone()), wire_arg(ecosystem, item)])
                })
                .collect();
            if ecosystem == Ecosystem::Pytest {
                serde_json::json!({ "$dict": pairs })
            } else {
                serde_json::json!({ "$object": pairs })
            }
        }
        other => other.clone(),
    }
}

/// What the call `rival.call(rival.args)` gives on the builder's tree with
/// `overlay` over it, measured in the project's own process, under its own
/// jail, by the separation's wire: a value, an exception by its name, or
/// nothing comparable.
fn evaluate(
    control: &Control<'_>,
    loaded: &store::Loaded,
    overlay: &[CheckFile],
    rival: &super::objection::Rival,
) -> super::objection::Outcome {
    use super::objection::Outcome;
    use std::io::Write as _;
    let unknown = |why: &str| Outcome::Unknown(why.to_string());
    let ecosystem = loaded.manifest.ecosystem;
    let jail = control.jail;
    let Ok(runs_root) = validated_runs_root(jail) else {
        return unknown("no runs folder");
    };
    let mut extra = loaded.extra(overlay);
    if super::deps::lent(extra.deps, "node_modules") && ecosystem == Ecosystem::NodeTest {
        extra
            .links
            .push(("node_modules".into(), jail.folder.join("node_modules")));
    }
    let Ok(made) = export(
        &runs_root,
        control.timeline,
        control.tree,
        &[],
        &extra,
        true,
    ) else {
        return unknown("the tree could not be exported");
    };
    let Ok(line) = command(
        ecosystem,
        &[],
        &made,
        jail,
        extra.deps,
        &loaded.manifest.interface,
        &token(),
    ) else {
        return unknown("no runner");
    };
    let Some(server) = line.server else {
        return unknown("not separated");
    };
    use crate::hermes_bridge::headless::{checks_jail_profile_for, ChecksRole};
    let Some(profile) = checks_jail_profile_for(
        jail.data_dir,
        &made.dir,
        &made.aux.join(PROJECT_WORK),
        ChecksRole::Project {
            server: &server.script,
            mirror: &made.checks,
        },
    ) else {
        return unknown("no jail on this system");
    };
    let profile_path = made.dir.join("project.sb");
    if write_file(&profile_path, profile.as_bytes(), false).is_err() {
        return unknown("the profile could not be written");
    }
    let launch = Launch {
        profile: Some(profile_path),
        envs: Vec::new(),
        closed: true,
    };
    let module = if ecosystem == Ecosystem::Pytest {
        rival
            .path
            .strip_prefix("src/")
            .unwrap_or(&rival.path)
            .trim_end_matches(".py")
            .replace('/', ".")
    } else {
        rival.path.clone()
    };
    let messages = [
        serde_json::json!({"op": "import", "module": module}),
        serde_json::json!({"op": "attr", "module": module, "name": rival.call}),
    ];
    let args: Vec<serde_json::Value> = rival
        .args
        .iter()
        .map(|arg| wire_arg(ecosystem, arg))
        .collect();
    let [(up_dir, up), (down_dir, down)] = PIPES;
    let request = made.aux.join(up_dir).join(up);
    let reply = made.aux.join(down_dir).join(down);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let deadline = jail.deadline.min(Duration::from_secs(30));
    std::thread::scope(|scope| {
        let served = scope.spawn(|| {
            jailed_run::run_until(
                &jailed_run::Request {
                    launch: &launch,
                    command: &server.command,
                    cwd: &made.tree,
                    stdin: Vec::new(),
                    deadline,
                    extra: server.envs.clone(),
                },
                &jailed_run::Unwatched,
                &stop,
            )
        });
        let (send, receive) = std::sync::mpsc::channel();
        let (request, reply, messages, args) = (
            request.clone(),
            reply.clone(),
            messages.clone(),
            args.clone(),
        );
        // The app's own side of the wire, on a thread of its own: a server
        // that never opens its pipes would block it, never the control.
        std::thread::spawn(move || {
            let talk = || -> Option<serde_json::Value> {
                let mut writer = open_fifo(&request, true)?;
                let mut reader = std::io::BufReader::new(open_fifo(&reply, false)?);
                let mut ask = |message: &serde_json::Value| -> Option<serde_json::Value> {
                    writeln!(writer, "{message}").ok()?;
                    let line = read_answer_line(&mut reader, MAX_ANSWER, Duration::from_secs(20))?;
                    serde_json::from_slice(&line).ok()
                };
                // The module, the name, then the call by the name's handle.
                let mut answer = serde_json::Value::Null;
                for message in &messages {
                    answer = ask(message)?;
                    if answer.get("ok").is_none() {
                        return Some(answer);
                    }
                }
                let Some(handle) = answer["ok"]["$handle"].as_u64() else {
                    return Some(serde_json::json!({"refused": "the name is not a function"}));
                };
                ask(&serde_json::json!({"op": "call", "h": handle, "args": args, "kwargs": {}}))
            };
            let _ = send.send(talk());
        });
        let outcome = match receive.recv_timeout(deadline).ok().flatten() {
            Some(answer) => read_answer(&answer),
            None => unknown("the project's process did not answer in time"),
        };
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = served.join();
        outcome
    })
}

/// One end of a pipe of the app's, opened without ever blocking for good:
/// the writing end retried while no reader is there (bounded), the reading
/// end opened at once; then both made blocking again.
fn open_fifo(path: &Path, write: bool) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::os::unix::io::AsRawFd as _;
    let started = std::time::Instant::now();
    let file = loop {
        let mut options = std::fs::OpenOptions::new();
        options
            .read(!write)
            .write(write)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
        match options.open(path) {
            Ok(file) => break file,
            Err(error)
                if error.raw_os_error() == Some(libc::ENXIO)
                    && started.elapsed() < Duration::from_secs(20) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return None,
        }
    };
    // SAFETY: fcntl(2) on a descriptor this function owns.
    unsafe {
        let flags = libc::fcntl(file.as_raw_fd(), libc::F_GETFL);
        if flags < 0 || libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0
        {
            return None;
        }
    }
    Some(file)
}

impl store::Loaded {
    /// What a run of this batch lays over the tree: `overlay`, the lent
    /// folders, the card's interface, and whether it runs separated.
    pub(crate) fn extra<'a>(&'a self, overlay: &'a [CheckFile]) -> Extra<'a> {
        let mut extra = Extra::for_card(overlay, &self.manifest.deps, &self.manifest.interface);
        extra.shared = self.manifest.sufficiency.shared;
        extra
    }
}

/// The most bytes the app reads of one answer of the project's process:
/// past it, or without an end of line, nothing comparable.
pub(crate) const MAX_ANSWER: usize = 64 * 1024;

/// The most characters of a value the report keeps, the cut said.
pub(crate) const MAX_KEPT: usize = 400;

/// One answer of the project's process: one line of `reader`, at most
/// `max` bytes, its end of line included, from a pipe whose writer may not
/// be there yet: an end of file is waited out for `wait` (the pass-5
/// measure lost answers to that race). `None` past the bound, or still no
/// end of line once `wait` is over.
pub(crate) fn read_answer_line(
    reader: &mut impl std::io::BufRead,
    max: usize,
    wait: Duration,
) -> Option<Vec<u8>> {
    use std::io::{BufRead as _, Read as _};
    let started = std::time::Instant::now();
    let mut line = Vec::new();
    loop {
        let room = u64::try_from(max.saturating_sub(line.len())).unwrap_or(0);
        let read = (&mut *reader)
            .take(room)
            .read_until(b'\n', &mut line)
            .ok()?;
        if line.last() == Some(&b'\n') {
            return Some(line);
        }
        if line.len() >= max || started.elapsed() > wait {
            return None;
        }
        if read == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// `text` kept to [`MAX_KEPT`] characters, the cut said.
pub(crate) fn kept(text: &str) -> String {
    if text.chars().count() <= MAX_KEPT {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_KEPT).collect();
    format!("{head}... (cut at {MAX_KEPT} characters)")
}

/// What one reply of the separation's wire says, as an outcome.
fn read_answer(answer: &serde_json::Value) -> super::objection::Outcome {
    use super::objection::Outcome;
    if let Some(raised) = answer.get("raise") {
        return Outcome::Raised(kept(
            raised
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Error"),
        ));
    }
    if let Some(value) = answer.get("ok") {
        if value.to_string().contains("\"$handle\"") {
            return Outcome::Unknown("a value that is not data".into());
        }
        return Outcome::Value(kept(&value.to_string()));
    }
    Outcome::Unknown(
        answer
            .get("refused")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("an answer the app does not read")
            .chars()
            .take(200)
            .collect(),
    )
}

/// Whether the store still holds `batch` of `task` as `files`: read again
/// from the disk, every print recomputed (`Store::load`), and the bytes
/// the same as those the run lays over the tree.
pub(crate) fn unchanged(
    store: &Store,
    task: &str,
    batch: &str,
    files: &[CheckFile],
) -> Result<(), Broken> {
    let again = store.load(task, batch)?;
    if again.files != files {
        return Err(Broken::PrintChanged(
            "the checks differ from the ones read".into(),
        ));
    }
    Ok(())
}

/// The project's confirmed checks of kinds test, lint, type check, check
/// and verify, each in the runtime's jail, by its own detected argv.
fn project_checks(project: &Project<'_>) -> Vec<ProjectRun> {
    use crate::code::checks::{detect_with, trust, CheckKind as Kind};
    let detection = detect_with(project.folder, &[]);
    let mut out = Vec::new();
    for check in &detection.checks {
        if matches!(check.kind, Kind::Format) || !check.origin.keepable() {
            continue;
        }
        if !project
            .trusted
            .contains(&trust::rule_for(false, &check.fingerprint))
        {
            continue;
        }
        let command = format!(
            "exec {}",
            check
                .argv
                .iter()
                .map(|arg| quote(arg))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let ran = jailed_run::run(
            &jailed_run::Request {
                launch: project.launch,
                command: &command,
                cwd: project.folder,
                stdin: Vec::new(),
                deadline: project.deadline,
                extra: Vec::new(),
            },
            &jailed_run::Unwatched,
        );
        out.push(ProjectRun {
            id: check.id.clone(),
            kind: serde_json::to_value(check.kind)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default(),
            exit: if ran.survived || ran.overflowed {
                None
            } else {
                ran.exit
            },
            tail: tail(&ran.stdout, &ran.stderr),
        });
    }
    out
}
