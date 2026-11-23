//! The Seatbelt (SBPL) profile the sandboxed runtime runs under (ADR-0006,
//! ADR-0014, ADR-0140). Moved out of `hermes_bridge.rs` whole, so the
//! bridge file's size ratchet goes down.
//!
//! The rule since ADR-0140: the jail writes nothing a process outside it
//! reads with authority. Its home is closed as a whole and re-opened only
//! where the runtime keeps its working state ([`RUNTIME_STATE_DIRS`],
//! [`RUNTIME_STATE_FILES`]); its settings, its permissions, its code and
//! everything another process runs from (the gateway, the unrestricted
//! runtime, the app) stay read-only to it, and the app writes them from
//! outside before each start.

#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
use super::{AGENT_CLI_STATE_DIRS, AGENT_CLI_STATE_FILE_PREFIXES};

/// The open files of a process started in a session of its own (a jail,
/// the notes' server, a reader), soft and hard: four times the 256 macOS
/// gives an app it starts, which the runtime lives in (its gateway, its
/// database, its MCP servers' pipes and the commands' own); the real
/// runtimes of the tests (the CLI's, under its profile) run under it. Per
/// process: a jail of many processes holds more, each bounded.
#[cfg(unix)]
#[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
pub(super) const JAIL_OPEN_FILES: libc::rlim_t = 1024;

/// Starts `cmd` in a session of its own, so its pid is its process group and
/// teardown reaps the whole tree with one signal (JUN-338). A session, not
/// only a group (ADR-0140): `setpgid` cannot cross sessions, so nothing the
/// runtime starts can join the app's process group, where the jail's
/// "no signal to others" rule would no longer cover the app.
///
/// Its open files are bounded too, soft and hard (lot C4.1b, fourth pass,
/// counter-audit B4): [`JAIL_OPEN_FILES`], which nothing it starts can raise
/// again. Unbounded, a jail that keeps connections open could take every
/// ephemeral port of the machine.
pub(super) fn own_session(cmd: &mut std::process::Command) {
    #[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: the hook runs in the forked child before exec and calls
        // only `setsid`, `getrlimit` and `setrlimit`, which are
        // async-signal-safe.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                let mut limit = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                let bound = limit.rlim_max.min(JAIL_OPEN_FILES);
                limit.rlim_cur = bound;
                limit.rlim_max = bound;
                if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
}

/// The folders of the runtime's home the jail may write, relative to it.
/// Measured on the pinned runtime under the profile (ADR-0140): its dashboard
/// starts and answers, a session opens and runs terminal, file, search, todo,
/// skill reading, session search, delegation and image attachment, and
/// no other folder of the home is written. None of them holds a setting, a
/// permission or a program another process runs.
///
/// - `workspace`: the default working folder of a sandboxed session.
/// - `sessions`: session transcripts and request dumps.
/// - `logs`: the runtime's own logs.
/// - `cache`: model metadata, delegation progress, vision and document caches.
/// - `images`: images attached to a turn (`image.attach_bytes`).
/// - `image_cache`, `audio_cache`: generated media on its way to the chat.
/// - `mcp-tokens`: the MCP servers' sign-ins, which the runtime refreshes
///   (the sandboxed home's own copy, ADR-0140).
pub(crate) const RUNTIME_STATE_DIRS: &[&str] = &[
    "workspace",
    "sessions",
    "logs",
    "cache",
    "images",
    "image_cache",
    "audio_cache",
    "mcp-tokens",
];

/// The files at the top of the runtime's home the jail may write: the
/// session database (with SQLite's side files), the edit-verification
/// database, and the lock the credential store is read under.
pub(super) const RUNTIME_STATE_FILES: &[&str] = &[
    "state.db",
    "state.db-wal",
    "state.db-shm",
    "state.db-journal",
    "verification_evidence.db",
    "verification_evidence.db-wal",
    "verification_evidence.db-shm",
    "verification_evidence.db-journal",
    "auth.lock",
];

/// What a sandboxed spawn is granted, gathered by `prepare_sandbox`. Every
/// path is canonical, so the rules match the realpaths the kernel checks.
#[cfg(target_os = "macos")]
pub(super) struct SandboxGrants<'a> {
    /// The person's home directory (`$HOME`).
    pub home: &'a Path,
    /// The runtime's home (`$HERMES_HOME`), closed but for the runtime state.
    pub hermes_home: &'a Path,
    /// The runtime's installation (source and virtualenv): never written.
    pub runtime_dir: &'a Path,
    /// Homes of processes outside the jail (the shared home of the
    /// unrestricted runtime and the gateway): never written at all.
    pub closed_homes: &'a [PathBuf],
    /// Shared and per-session temp folders.
    pub temp_roots: &'a [PathBuf],
    pub agent_cli_access: bool,
    /// The session's working folder, already validated (ADR-0014).
    pub working_dir: Option<&'a Path>,
    /// Where a one-off reader of the sandboxed home writes its answer: a
    /// folder of the app's data only that reader may write (ADR-0140, D5),
    /// never the temp folder the runtime shares.
    pub result_dir: Option<&'a Path>,
    /// The jail's own temp folder (its `TMPDIR`): the one place outside its
    /// home and working folder where it may reach a unix socket (ADR-0140,
    /// M1).
    pub jail_tmp: Option<&'a Path>,
    /// The loopback ports the jail may connect to (ADR-0140, H2): the app's
    /// proxy, the runtime's own dashboard, local MCP servers the person set.
    pub loopback_ports: &'a [u16],
    /// The loopback ports the jail may listen on: the runtime's own
    /// dashboard, nothing else (a jail listening on a port the person's MCP
    /// server or the app's proxy would answer could pose as it).
    pub listen_ports: &'a [u16],
    /// The app's data folder (lot C4.1b, ADR-0140 addendum 2026-11-15):
    /// neither read nor written from the jail, the notes' database
    /// (`notes.sqlite3`) among it, but for [`SandboxGrants::data_reads`].
    pub app_data: Option<&'a Path>,
    /// What of the app's data the jail may read, a closed list built by
    /// [`data_reads`] alone: what the runtime itself runs from.
    pub data_reads: &'a [PathBuf],
}

/// The closed list of what of the app's data folder a jail may read (lot
/// C4.1b): the runtime's home (its settings, its state, its conversations),
/// its installation (the code it runs), the built-in MCP servers' scripts
/// and the provider proxy's coordinates (`mcp_dir`), the skills the person
/// installed in the shared home (`shared_skills`, read only), a one-off
/// reader's answer folder, and the read-only copies of the repositories a
/// trusted project declares as references (`code-references`, lot C3.3:
/// the agent reads what a command cites there). Only what lies inside `app_data` is
/// kept: what is outside it is not closed by its rule. Nothing else, and
/// never the notes' database, the app's settings, its logs, its
/// recordings, its media, the code runs' stores or the shared home.
#[cfg(target_os = "macos")]
pub(super) fn data_reads(
    app_data: &Path,
    hermes_home: &Path,
    runtime_dir: &Path,
    mcp_dir: Option<&Path>,
    shared_skills: Option<&Path>,
    result_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut reads: Vec<PathBuf> = Vec::new();
    let references = app_data.join(crate::code::ext::references::CACHE_DIR);
    for path in [
        Some(hermes_home),
        Some(runtime_dir),
        mcp_dir,
        shared_skills,
        result_dir,
        Some(references.as_path()),
    ]
    .into_iter()
    .flatten()
    {
        // The runtime's installation wherever it is (another build's, for
        // a test or the CLI over the app's runtime); the rest inside the
        // data folder only.
        let kept = (path.starts_with(app_data) && path != app_data) || path == runtime_dir;
        if kept && !reads.iter().any(|known| known == path) {
            reads.push(path.to_path_buf());
        }
    }
    reads
}

/// The temp folders the jail may write (ADR-0140, H1): its own and no other.
/// Not `/private/tmp`, `/private/var/tmp` or the app's `TMPDIR`: other
/// programs keep their sockets there (a database, a terminal multiplexer, a
/// browser bridge), and a jail that may write such a folder may rename one
/// of them into its own, where it may connect.
#[cfg(target_os = "macos")]
pub(super) fn jail_write_temp_roots(jail_tmp: Option<&Path>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = jail_tmp.map(Path::to_path_buf).into_iter().collect();
    // A code run's scratch folder (lot C8.1, pass 5), beside its temp
    // folder: the jail writes it, the runtime never uses it.
    roots.extend(jail_tmp.and_then(run_workdir_for));
    roots
}

/// A code run's scratch folder (lot C8.1, pass 5) for its temp folder
/// `jail_tmp` (`sr-jc…`): `sr-wc…` beside it, made by the app, apart from
/// the `TMPDIR` where the runtime keeps what it runs itself (its shell
/// snapshot, sourced before each command). None for another jail.
///
/// Since pass 7 it lives under the app's cache folder ([`workdirs_root`]),
/// out of `/private/var/`: it carries no socket, and the runtime's own
/// `write_file` refuses every path under `/private/var/`.
#[must_use]
pub(crate) fn run_workdir_for(jail_tmp: &Path) -> Option<PathBuf> {
    let name = jail_tmp.file_name()?.to_str()?;
    let suffix = name.strip_prefix("sr-jc")?;
    Some(workdirs_root_real().join(format!("sr-wc{suffix}")))
}

/// The account's own home as the system names it (`getpwuid`), never the
/// `HOME` a process was given.
fn account_home() -> Option<PathBuf> {
    // SAFETY: getpwuid returns a pointer into static storage or null; it is
    // read at once and not kept.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_dir.is_null() {
            return None;
        }
        Some(PathBuf::from(
            std::ffi::CStr::from_ptr((*entry).pw_dir)
                .to_string_lossy()
                .into_owned(),
        ))
    }
}

/// The root of every run's scratch folder (lot C8.1, pass 7): `sr` in the
/// app's cache folder of the account (`~/Library/Caches/<the app>/sr`), its
/// one canonical form, no link on the way. Out of `/private/var/`.
#[must_use]
pub(crate) fn workdirs_root_real() -> PathBuf {
    let root = account_home()
        .map(|home| {
            home.join("Library/Caches")
                .join(crate::carpe_diem::branding::BUNDLE_IDENTIFIER)
                .join("sr")
        })
        .unwrap_or_else(|| std::env::temp_dir().join("sr-workdirs"));
    let _ = create_private_dir(&root);
    std::fs::canonicalize(&root).unwrap_or(root)
}

/// The name of this CLI process's temp folder (lot C8.1, pass 5): one per
/// run, never shared (`sr-jcli` was, between every run of the CLI, with
/// each run's shell snapshot and proxy token in it).
#[must_use]
pub(crate) fn cli_jail_tmp_name() -> String {
    // Tests: one per test thread (several runs live in one test process).
    #[cfg(test)]
    {
        CLI_TMP_NAME_FOR_TESTS.with(|name| {
            name.borrow_mut()
                .get_or_insert_with(|| {
                    TestRunName(format!("sr-jc{}", crate::code::egress_proxy::random_hex(4)))
                })
                .0
                .clone()
        })
    }
    #[cfg(not(test))]
    {
        static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        NAME.get_or_init(|| format!("sr-jc{}", crate::code::egress_proxy::random_hex(4)))
            .clone()
    }
}

#[cfg(test)]
thread_local! {
    /// A test's own run name for [`cli_jail_tmp_name`].
    pub(crate) static CLI_TMP_NAME_FOR_TESTS: std::cell::RefCell<Option<TestRunName>> =
        const { std::cell::RefCell::new(None) };
}

/// A test thread's run name (lot C8.1, pass 6): its folders are removed when
/// the thread ends, so no test leaves them in the account's temp folder.
#[cfg(test)]
pub(crate) struct TestRunName(pub(crate) String);

#[cfg(test)]
impl Drop for TestRunName {
    fn drop(&mut self) {
        remove_run_folders(&self.0);
    }
}

/// The CLI's shared temp folder of earlier versions: removed at a run's
/// start, with the shell snapshots and proxy tokens it holds.
pub(crate) const LEGACY_CLI_JAIL_TMP_NAME: &str = "sr-jcli";

/// The app's root of every run's temp and scratch folders (lot C8.1, pass
/// 6): the account's own temporary folder as the system names it
/// (`confstr(_CS_DARWIN_USER_TEMP_DIR)`), never the `TMPDIR` a process was
/// given, so a CLI started with another `TMPDIR` still lays its folders
/// where every jail refuses another run's. Short on purpose: a unix socket's
/// path inside a run's temp folder must stay under 104 bytes. The form the
/// system gives (`/var/folders/...`), not canonical.
#[must_use]
pub(crate) fn runs_root() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let mut buffer = vec![0u8; 1024];
        // SAFETY: the buffer is ours and its length is passed.
        let written = unsafe {
            libc::confstr(
                libc::_CS_DARWIN_USER_TEMP_DIR,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        if written > 0 && written <= buffer.len() {
            let text = String::from_utf8_lossy(&buffer[..written - 1]).into_owned();
            if text.starts_with('/') {
                return PathBuf::from(text).join("sr");
            }
        }
    }
    std::env::temp_dir().join("sr")
}

/// [`runs_root`], canonical (what a profile names).
#[must_use]
pub(crate) fn runs_root_real() -> PathBuf {
    let root = runs_root();
    let _ = create_private_dir(&root);
    std::fs::canonicalize(&root).unwrap_or(root)
}

/// The locks this process holds on its live run folders (lot C8.1, pass 6):
/// one `flock` per folder, held while the run lives, released when it ends
/// (or when the process does).
static HELD: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, std::fs::File>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Whether `file` (a folder opened) takes `flock`'s exclusive lock now.
fn try_lock(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd as _;
    // SAFETY: a file descriptor this process owns.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// Holds the run folder `dir`'s lock in this process (once).
fn hold(dir: &Path) -> std::io::Result<()> {
    let mut held = HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if held.contains_key(dir) {
        return Ok(());
    }
    let file = std::fs::File::open(dir)?;
    if !try_lock(&file) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "a live run holds this folder",
        ));
    }
    held.insert(dir.to_path_buf(), file);
    Ok(())
}

/// [`hold`], for a test's other process (pass 7).
#[cfg(test)]
pub(crate) fn hold_for_tests(dir: &Path) -> std::io::Result<()> {
    hold(dir)
}

/// Releases the run folder `dir`'s lock.
fn release(dir: &Path) {
    HELD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(dir);
}

/// The root's own lock, around a sweep or a run folder's making.
fn root_lock(root: &Path) -> Option<std::fs::File> {
    use std::os::fd::AsRawFd as _;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(".lock"))
        .ok()?;
    // SAFETY: a file descriptor this process owns.
    (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0).then_some(file)
}

/// Whether `name` is a run's own folder (`sr-jc…`, `sr-wc…`, pass 7): never
/// a folder several processes share (`sr-jail`), which no sweep touches.
fn is_run_folder(name: &str) -> bool {
    name.starts_with("sr-jc") || name.starts_with("sr-wc")
}

/// Removes the run folders under `root` that no live run holds (lot C8.1,
/// pass 6): a folder whose lock is free is a dead run's (killed, or a test
/// that ended), never one a live run holds. A link in a folder's place is
/// removed as a link, never followed. The names it removed.
pub(crate) fn sweep_run_folders(root: &Path) -> Vec<String> {
    let mut removed = Vec::new();
    let Some(_root) = root_lock(root) else {
        return removed;
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_run_folder(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_dir() {
            if std::fs::remove_file(&path).is_ok() {
                removed.push(name);
            }
            continue;
        }
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        if try_lock(&file) && std::fs::remove_dir_all(&path).is_ok() {
            removed.push(name);
        }
    }
    removed
}

/// Makes the run folder `dir` fresh under the root's lock and holds its
/// lock: emptied when no live run holds it, an error when one does.
fn fresh_held(dir: &Path) -> std::io::Result<()> {
    if dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        let file = std::fs::File::open(dir)?;
        let mine = HELD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(dir);
        if !mine && !try_lock(&file) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "a live run holds this folder",
            ));
        }
        release(dir);
        drop(file);
        std::fs::remove_dir_all(dir)?;
    }
    create_private_dir(dir)?;
    hold(dir)
}

/// Makes the run's temp and scratch folders fresh (emptied, private, held)
/// for a run's start, under the app's root; sweeps the dead runs' folders
/// first, and removes the legacy shared folder.
pub(crate) fn fresh_run_folders(name: &str) -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let base = std::fs::canonicalize(&base).unwrap_or(base);
    let legacy = base.join(LEGACY_CLI_JAIL_TMP_NAME);
    if legacy.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        let _ = std::fs::remove_dir_all(&legacy);
    }
    let root = runs_root_real();
    sweep_run_folders(&root);
    sweep_run_folders(&workdirs_root_real());
    let _root = root_lock(&root);
    let tmp = root.join(name);
    for dir in std::iter::once(tmp.clone()).chain(run_workdir_for(&tmp)) {
        fresh_held(&dir)?;
    }
    Ok(tmp)
}

/// Removes the run's temp and scratch folders at its end, and their locks.
pub(crate) fn remove_run_folders(name: &str) {
    let tmp = runs_root_real().join(name);
    for dir in std::iter::once(tmp.clone()).chain(run_workdir_for(&tmp)) {
        release(&dir);
        if dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// A test's run folder under the app's root (lot C8.1, pass 6), held as a
/// live run's is: removed with the test, never swept while it runs.
#[cfg(test)]
pub(crate) struct TestRunDir {
    _lock: std::fs::File,
    dir: tempfile::TempDir,
}

#[cfg(test)]
impl TestRunDir {
    #[must_use]
    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// [`TestRunDir`] named `prefix…`.
#[cfg(test)]
pub(crate) fn test_run_dir(prefix: &str) -> TestRunDir {
    // A scratch folder under its own root (pass 7), a temp folder under the
    // runs root.
    let root = if prefix.starts_with("sr-wc") {
        workdirs_root_real()
    } else {
        runs_root_real()
    };
    let _root = root_lock(&root);
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&root)
        .expect("a test's run folder");
    let lock = std::fs::File::open(dir.path()).expect("its lock");
    assert!(try_lock(&lock));
    TestRunDir { _lock: lock, dir }
}

/// The form of `path` a process is given as its `TMPDIR` (lot C8.1, pass
/// 6): `/var/...` rather than `/private/var/...`, eight bytes shorter for
/// the sockets made inside it.
#[must_use]
pub(crate) fn short_form(path: &Path) -> PathBuf {
    match path.strip_prefix("/private/var") {
        Ok(rest) => Path::new("/var").join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// Renders the profile text. Strategy: allow broadly, because the embedded
/// Python runtime needs wide syscall, mach-service, and exec rights and any
/// tighter base brings the runtime down; then deny every write and re-grant
/// only what the jail may write, and deny reads of credential stores. In
/// SBPL the last matching rule wins, so the order of the sections is the
/// enforcement. Pure (no IO) so it can be unit-tested.
#[cfg(target_os = "macos")]
pub(super) fn build_sandbox_profile(grants: &SandboxGrants<'_>) -> String {
    let home = grants.home;
    let mut out = String::new();
    out.push_str("(version 1)\n");
    out.push_str(";; Sub Rosa desktop agent sandbox, generated by the app, do not edit.\n");
    out.push_str(";; Allow broadly (the Python runtime needs wide syscall/mach access and\n");
    out.push_str(";; must exec interpreters), then carve a hard write-jail and a secret-read\n");
    out.push_str(";; denylist. Subprocesses inherit this profile.\n");
    out.push_str("(allow default)\n\n");

    out.push_str(";; Write jail: deny all writes, then re-grant the jail's temp folder.\n");
    out.push_str("(deny file-write*)\n");
    // Never an empty `(allow file-write*)`: with no filter it allows every
    // write.
    if !grants.temp_roots.is_empty() {
        out.push_str("(allow file-write*\n");
        for root in grants.temp_roots {
            out.push_str(&format!(
                "  (subpath {})\n",
                sbpl_quote(&root.to_string_lossy())
            ));
        }
        out.push_str(")\n");
    }
    out.push('\n');

    push_app_data(&mut out, grants);

    if let Some(result_dir) = grants.result_dir {
        out.push_str(";; The one-off reader's answer, nothing else of the app's data.\n");
        out.push_str(&format!(
            "(allow file-write* (subpath {}))\n\n",
            sbpl_quote(&result_dir.to_string_lossy())
        ));
    }

    if let Some(working_dir) = grants.working_dir {
        // The one user-directory grant, and it exists only because
        // `validate_working_dir` accepted this exact canonical path (the
        // spawn re-validates every start). The trailing denies below still
        // outrank it.
        out.push_str(";; Working folder (per-session, user-picked, validated): the one\n");
        out.push_str(";; user directory this session may write. See\n");
        out.push_str(";; docs/adr/0014-per-session-working-folder.md.\n");
        out.push_str("(allow file-write*\n");
        out.push_str(&format!(
            "  (subpath {})\n",
            sbpl_quote(&working_dir.to_string_lossy())
        ));
        out.push_str(")\n\n");
    }

    if grants.agent_cli_access {
        out.push_str(";; Agent CLI state (explicit user opt-in from Settings > Agent):\n");
        out.push_str(";; lets installed coding CLIs (Claude Code, Codex, Gemini, opencode)\n");
        out.push_str(";; run under the jail while keeping their sessions and refreshed\n");
        out.push_str(";; logins. These folders configure tools that later run OUTSIDE the\n");
        out.push_str(";; sandbox (hooks, settings), which is why this is off by default.\n");
        out.push_str("(allow file-write*\n");
        for relative in AGENT_CLI_STATE_DIRS {
            out.push_str(&format!(
                "  (subpath {})\n",
                sbpl_quote(&home.join(relative).to_string_lossy())
            ));
        }
        for prefix in AGENT_CLI_STATE_FILE_PREFIXES {
            // Prefix regex instead of a literal: the CLIs write these files
            // atomically through randomly suffixed temp names + rename.
            out.push_str(&format!(
                "  (regex #\"^{}.*$\")\n",
                sbpl_regex_escape(&home.join(prefix).to_string_lossy())
            ));
        }
        out.push_str(")\n\n");
    }

    out.push_str(";; Character devices and pipes the runtime needs to write.\n");
    out.push_str("(allow file-write*\n");
    for device in [
        "/dev/null",
        "/dev/zero",
        "/dev/dtracehelper",
        "/dev/tty",
        "/dev/stdout",
        "/dev/stderr",
        "/dev/random",
        "/dev/urandom",
    ] {
        out.push_str(&format!("  (literal {})\n", sbpl_quote(device)));
    }
    out.push_str("  (regex #\"^/dev/fd/[0-9]+$\")\n");
    out.push_str("  (regex #\"^/dev/ttys[0-9]+$\")\n");
    out.push_str(")\n\n");

    // ADR-0125: builds and tests run in the jail, with their caches moved into
    // the runtime's home, so nothing needs the toolchains writable. Denied by
    // name, after every grant above, so no working folder can span them.
    out.push_str(";; Toolchains: read and run, never written (ADR-0125).\n");
    out.push_str("(deny file-write*\n");
    for dir in crate::code::toolchain::protected_toolchain_dirs(home) {
        out.push_str(&format!(
            "  (subpath {})\n",
            sbpl_quote(&dir.to_string_lossy())
        ));
    }
    out.push_str(")\n\n");

    // ADR-0140. After every grant above, so no temp root, working folder or
    // CLI grant can span them: the runtime's home and its installation are
    // closed as a whole. Processes outside the jail read them with
    // authority: the gateway runs its routines, hooks and plugins from the
    // home, the unrestricted runtime and the app read its settings, and the
    // installation is the code all of them run. A `subpath` covers what is
    // under a path, not the way to it: renaming an ancestor (a working
    // folder can span one) would carry the home off, rewrite it elsewhere
    // and bring it back. So every ancestor, up to the root, is closed too:
    // nothing may rename, remove or replace it, while writing inside one
    // stays as granted.
    out.push_str(";; The runtime's home and installation: closed as a whole (ADR-0140),\n");
    out.push_str(";; and the folders that lead to them cannot be renamed or replaced.\n");
    out.push_str("(deny file-write*\n");
    out.push_str(&format!(
        "  (subpath {})\n",
        sbpl_quote(&grants.hermes_home.to_string_lossy())
    ));
    out.push_str(&format!(
        "  (subpath {})\n",
        sbpl_quote(&grants.runtime_dir.to_string_lossy())
    ));
    for closed in grants.closed_homes {
        out.push_str(&format!(
            "  (subpath {})\n",
            sbpl_quote(&closed.to_string_lossy())
        ));
    }
    let mut guarded: Vec<&Path> = vec![grants.hermes_home, grants.runtime_dir];
    guarded.extend(grants.closed_homes.iter().map(PathBuf::as_path));
    for ancestor in ancestors(&guarded) {
        out.push_str(&format!(
            "  (literal {})\n",
            sbpl_quote(&ancestor.to_string_lossy())
        ));
    }
    out.push_str(")\n\n");

    out.push_str(";; ...and re-opened only where the runtime keeps its working state.\n");
    out.push_str("(allow file-write*\n");
    for dir in RUNTIME_STATE_DIRS {
        out.push_str(&format!(
            "  (subpath {})\n",
            sbpl_quote(&grants.hermes_home.join(dir).to_string_lossy())
        ));
    }
    for file in RUNTIME_STATE_FILES {
        out.push_str(&format!(
            "  (literal {})\n",
            sbpl_quote(&grants.hermes_home.join(file).to_string_lossy())
        ));
    }
    out.push_str(")\n\n");

    // ADR-0140, links: the state above is opened by name from outside the
    // jail too (the gateway's logs and sessions, the app's uploads, the
    // session database), and a link planted there would send those writes
    // anywhere, a pipe or a socket would hang or answer them. So no link,
    // pipe or socket may be made in it; the default workspace keeps them
    // (development tools need them), except its `uploads` folder, which the
    // app writes, and its own name, which must stay a folder.
    let linkless: Vec<String> = linkless_paths(grants.hermes_home)
        .iter()
        .map(|(subpath, path)| {
            let kind = if *subpath { "subpath" } else { "literal" };
            format!("({kind} {})", sbpl_quote(&path.to_string_lossy()))
        })
        .collect();
    out.push_str(";; No link may be made where processes outside the jail open by name.\n");
    out.push_str("(deny file-write-create\n");
    for filter in &linkless {
        out.push_str(&format!(
            "  (require-all {filter} (require-any (vnode-type SYMLINK) (vnode-type FIFO) (vnode-type SOCKET)))\n"
        ));
    }
    for dir in RUNTIME_STATE_DIRS {
        // Each re-opened folder's own name stays a folder.
        out.push_str(&format!(
            "  (require-all (literal {}) (vnode-type SYMLINK))\n",
            sbpl_quote(&grants.hermes_home.join(dir).to_string_lossy())
        ));
    }
    out.push_str(")\n");
    // ...and stays where it is: a folder of the jail's own, carrying links
    // or pipes, cannot be renamed in its place.
    out.push_str("(deny file-write-unlink\n");
    for dir in RUNTIME_STATE_DIRS {
        out.push_str(&format!(
            "  (literal {})\n",
            sbpl_quote(&grants.hermes_home.join(dir).to_string_lossy())
        ));
    }
    out.push_str(")\n");
    out.push_str("(deny file-link\n");
    for filter in &linkless {
        out.push_str(&format!("  {filter}\n"));
    }
    out.push_str(")\n\n");

    // ADR-0140: no signal to a process outside the jail (the app, the
    // gateway, the unrestricted runtime: stopping one would have the system
    // start it again on the jail's terms). The runtime still stops its own
    // children, which inherit the profile, in their own process groups too.
    out.push_str(";; Signals: only to processes of this same sandbox.\n");
    // Third pass (B4): every signal refused, then the jail's own: measured,
    // `(deny signal (target others))` lets a process of the same process
    // group through, whatever its sandbox; this form does not depend on
    // each launch having a session of its own.
    out.push_str("(deny signal)\n");
    out.push_str("(allow signal (target same-sandbox))\n\n");

    // ADR-0140: the jail reaches only the system services it was measured
    // to need. None of them starts, drives or configures a program outside
    // it, sees the screen or posts an event.
    out.push_str(";; System services: the measured list only.\n");
    out.push_str("(deny mach-lookup)\n");
    out.push_str("(allow mach-lookup\n");
    for name in ALLOWED_MACH_SERVICES {
        out.push_str(&format!("  (global-name {})\n", sbpl_quote(name)));
    }
    // No service holds it: the kernel's answer for it tells the jail's
    // processes from any other sandboxed one (`jail_reaper`).
    out.push_str(&format!(
        "  (global-name {})\n",
        sbpl_quote(&jail_marker_service())
    ));
    out.push_str(")\n");
    // ADR-0140 (eleventh pass): the run's own marker, named at the launch
    // (`sandbox-exec -D`); no service holds it. A launch without one has
    // no run.
    out.push_str(&format!(
        "(if (param \"{param}\") (allow mach-lookup (global-name (param \"{param}\"))))\n",
        param = super::jail_reaper::JAIL_RUN_PARAM
    ));
    push_unix_socket_rules(&mut out, grants);
    // ADR-0140 (M2): launchd answers `kickstart`, `kill`, `bootout` and
    // `disable` from a sandboxed process (they go over the bootstrap port,
    // which no rule filters); its command-line client is refused. A copy of
    // it is killed by the system for leaving its signed place.
    out.push_str(
        ";; The launchd client: no job of the person's is started, stopped or disabled.\n",
    );
    out.push_str("(deny process-exec (literal \"/bin/launchctl\"))\n");
    out.push_str(";; Preferences are written by a daemon outside the jail and read by\n");
    out.push_str(";; every program that later starts: none from here.\n");
    out.push_str("(deny user-preference-write)\n\n");

    push_agent_secrets(&mut out, grants);

    out.push_str(";; Secret-read denylist: reads are otherwise open so the assistant can\n");
    out.push_str(";; work on the user's files, but credential stores stay off-limits.\n");
    out.push_str("(deny file-read*\n");
    push_secret_stores(&mut out, home);
    out.push_str(")\n\n");

    // ADR-0140 (ninth pass): the app's kept marks of failed sweeps, and the
    // lock beside them. Reads are open elsewhere, and `flock` needs only a
    // read: a jailed process holding that lock would keep the app from
    // writing them. Neither read nor written from here (the file, its lock,
    // a write in progress, a file set apart), wherever they are.
    out.push_str(";; The app's kept marks and their lock: neither read nor locked from here.\n");
    out.push_str(&format!(
        "(deny file-read* file-write* (regex #\"/{}\\.\"))\n\n",
        sbpl_regex_escape(KEPT_MARKS_STEM)
    ));

    // Last on purpose: in SBPL the later rule wins, so this deny outranks
    // every write grant above it. Working-dir validation already refuses
    // folders that contain (or live inside) a credential store; this is the
    // second, kernel-level line for the same invariant: no grant, present
    // or future, may make a credential store writable.
    out.push_str(";; Secret-write denylist: credential stores stay unwritable even when a\n");
    out.push_str(";; write grant above (workspace, working folder, CLI state) spans them.\n");
    out.push_str("(deny file-write*\n");
    push_secret_stores(&mut out, home);
    out.push_str(")\n");
    // ADR-0140 (7th pass): the name of the jail's temp folder and of the
    // reader's answer folder is the app's: the jail may write inside, never
    // remove the folder, chmod it or put a link in its place, which the app
    // would then follow when it makes the folder again.
    let own_folders: Vec<&Path> = grants
        .temp_roots
        .iter()
        .map(PathBuf::as_path)
        .chain(grants.result_dir)
        .collect();
    if !own_folders.is_empty() {
        out.push_str(";; The jail's own folders: written inside, never replaced.\n");
        out.push_str("(deny file-write*\n");
        for folder in own_folders {
            out.push_str(&format!(
                "  (literal {})\n",
                sbpl_quote(&folder.to_string_lossy())
            ));
        }
        out.push_str(")\n");
    }
    // Lot C8.1, passes 5 and 6: no jail reads or writes another run's temp
    // or scratch folders (another run's shell snapshot, its proxy token)
    // under the app's root of them, whatever `TMPDIR` it was given, nor
    // beside its own temp folder; its own again after.
    {
        let own = grants
            .jail_tmp
            .map(|own| std::fs::canonicalize(own).unwrap_or_else(|_| own.to_path_buf()));
        let mut parents = vec![runs_root_real(), workdirs_root_real()];
        if let Some(parent) = own.as_deref().and_then(Path::parent) {
            if !parents.iter().any(|known| known == parent) {
                parents.push(parent.to_path_buf());
            }
        }
        out.push_str(";; Another run's temp and scratch folders: neither read nor written.\n");
        for parent in &parents {
            out.push_str(&format!(
                "(deny file-read* file-write* (regex #\"^{}/sr-[jw][^/]*(/|$)\"))\n",
                sbpl_regex_escape(&parent.to_string_lossy())
            ));
        }
        if let Some(own) = own {
            out.push_str("(allow file-read* file-write*\n");
            for folder in std::iter::once(own.clone()).chain(run_workdir_for(&own)) {
                out.push_str(&format!(
                    "  (subpath {})\n",
                    sbpl_quote(&folder.to_string_lossy())
                ));
            }
            out.push_str(")\n");
            out.push_str("(deny file-write*\n");
            for folder in std::iter::once(own.clone()).chain(run_workdir_for(&own)) {
                out.push_str(&format!(
                    "  (literal {})\n",
                    sbpl_quote(&folder.to_string_lossy())
                ));
            }
            out.push_str(")\n");
        }
    }
    push_last_denies(&mut out, grants);
    out
}

/// The app's data folder, closed to reads and writes (lot C4.1b, ADR-0140
/// addendum 2026-11-15). Written right after the write jail's base, before
/// every write grant: the runtime's state folders and a reader's answer
/// folder, inside it, are written again by the grants below it (the last
/// matching rule wins). Then the closed list of reads, and the folder's own
/// metadata (a `realpath` of a path under it stats it), never its listing.
/// No later rule allows a read: the denies after it only take more away.
#[cfg(target_os = "macos")]
fn push_app_data(out: &mut String, grants: &SandboxGrants<'_>) {
    let Some(app_data) = grants.app_data else {
        return;
    };
    out.push_str(";; The app's data (lot C4.1b): neither read nor written, the notes'\n");
    out.push_str(";; database among it, but for the closed list the runtime runs from.\n");
    out.push_str(&format!(
        "(deny file-read* file-write* (subpath {}))\n",
        sbpl_quote(&app_data.to_string_lossy())
    ));
    // Every build's data folder too (second pass, D1): a development build
    // beside the installed app, a QA build, the app's folder for a CLI run
    // given another `--data-dir`. Only this build's closed list below.
    out.push_str(&format!(
        "(deny file-read* file-write* (regex #\"{}\"))\n",
        every_builds_data(grants.home)
    ));
    let reads: Vec<&PathBuf> = grants
        .data_reads
        .iter()
        .filter(|path| {
            (path.starts_with(app_data) && path.as_path() != app_data)
                || path.as_path() == grants.runtime_dir
        })
        .collect();
    let builds = grants.home.join("Library/Application Support");
    let in_a_build = |path: &Path| {
        path.strip_prefix(&builds)
            .ok()
            .and_then(|rest| rest.components().next())
            .is_some_and(|first| {
                first
                    .as_os_str()
                    .to_string_lossy()
                    .starts_with("xyz.carpediem.subrosa")
            })
    };
    // The folders on the way to each read, their own metadata only (a
    // `realpath`, SQLite's opening of a database, stat each one), never
    // their listing: the data folder itself, and those between it and a
    // read lying deeper (the CLI's `code-cli/hermes`).
    let mut ways: Vec<&Path> = vec![app_data];
    for path in &reads {
        for ancestor in path.ancestors().skip(1) {
            if ancestor == app_data || !(ancestor.starts_with(app_data) || in_a_build(ancestor)) {
                break;
            }
            if !ways.contains(&ancestor) {
                ways.push(ancestor);
            }
        }
    }
    out.push_str("(allow file-read-metadata\n");
    for way in ways {
        out.push_str(&format!(
            "  (literal {})\n",
            sbpl_quote(&way.to_string_lossy())
        ));
    }
    out.push_str(")\n");
    // Never an empty `(allow file-read*)`: with no filter it allows every
    // read.
    if !reads.is_empty() {
        out.push_str("(allow file-read*\n");
        for path in reads {
            out.push_str(&format!(
                "  (subpath {})\n",
                sbpl_quote(&path.to_string_lossy())
            ));
        }
        out.push_str(")\n");
    }
    out.push('\n');
}

/// Whether a runtime's installation may be opened to a jail (third pass,
/// B3): its canonical path is named `hermes-runtime`, and lies either
/// outside every build's data folder, or is exactly a build's own
/// `hermes-runtime`. Anything else (a link that leads to a data folder, a
/// person's folder) is refused: the jail is not started.
#[cfg(target_os = "macos")]
pub(crate) fn runtime_dir_admissible(home: &Path, runtime_dir: &Path) -> bool {
    if runtime_dir.file_name() != Some(std::ffi::OsStr::new("hermes-runtime")) {
        return false;
    }
    let builds = home.join("Library/Application Support");
    let Ok(rest) = runtime_dir.strip_prefix(&builds) else {
        return true;
    };
    let parts: Vec<_> = rest.components().collect();
    match parts.first() {
        Some(first)
            if first
                .as_os_str()
                .to_string_lossy()
                .starts_with("xyz.carpediem.subrosa") =>
        {
            parts.len() == 2
        }
        _ => true,
    }
}

/// The pattern of every build's data folder under the person's
/// `~/Library/Application Support` (`xyz.carpediem.subrosa`, `-dev`,
/// `.qa-readiness`...), the folder and all it holds.
#[cfg(target_os = "macos")]
pub(super) fn every_builds_data(home: &Path) -> String {
    format!(
        "^{}/xyz\\.carpediem\\.subrosa[^/]*(/.*)?$",
        sbpl_regex_escape(&home.join("Library/Application Support").to_string_lossy())
    )
}

/// The refusals no grant may reopen, written after the last
/// `(allow file-write* …)` of the profile: in SBPL the later rule wins,
/// and the runtime's state folders (`workspace`, `cache`...) are reopened
/// above, after the write jail, so a refusal written before them would not
/// hold there (the default workspace is the working folder of a chat that
/// picked none). `last_denies_come_after_every_grant` checks the order.
#[cfg(target_os = "macos")]
fn push_last_denies(out: &mut String, grants: &SandboxGrants<'_>) {
    if let Some(working_dir) = grants.working_dir {
        // Lot C2.5 (ADR-0126, F11): a program the rules let run (`make`,
        // `python3 x.py`) could plant a hook or a `core.hooksPath` in a git
        // folder of the project, which the person's own git then runs
        // outside the jail. Every `.git` under the working folder, nested
        // ones and a worktree's `.git` file included, is read-only to the
        // agent: only the app's git (outside the jail) writes there. After
        // every grant above, so none of them spans it; the case is folded,
        // as the volume's names are.
        out.push_str(";; The project's git folders: read-only to the agent (lot C2.5).\n");
        out.push_str(&format!(
            "(deny file-write* (regex #\"^{}/(.+/)?\\.[Gg][Ii][Tt](/.*)?$\"))\n\n",
            sbpl_regex_escape(&working_dir.to_string_lossy())
        ));
        // Audit P2, E-1: git takes any folder holding `HEAD`, `objects/`
        // and `refs/` for a repository, under any name, and runs what its
        // `config` names when the person runs git there. Seatbelt cannot
        // say "a `HEAD` next to an `objects/`", so no file named `HEAD`
        // (any case: the volume folds it) is written, or renamed to, in the
        // project, where the person runs git. Elsewhere (the cache, the
        // state folders, the jail's temp) it is: `git clone` and the git
        // dependencies of cargo, npm or pip need it there. A repository
        // made there and moved in whole is what the forced keys hold
        // (`safe.bareRepository=explicit`, `core.fsmonitor=false` in every
        // git of the app and in the person's terminal).
        out.push_str(";; No file named HEAD in the project (audit P2, E-1).\n");
        out.push_str(&format!(
            "(deny file-write* (regex #\"^{}/(.+/)?[Hh][Ee][Aa][Dd]$\"))\n\n",
            sbpl_regex_escape(&working_dir.to_string_lossy())
        ));
    }
}

/// The only system services the jail may reach (ADR-0140): an allowlist
/// over `(deny mach-lookup)`. Measured on macOS 26 by removing each name in
/// turn under Python (users and groups, name resolution, subprocesses, TLS
/// with its own certificates), Node (child processes, TLS, file watching),
/// git and curl over HTTPS, a Go binary's TLS (the system trust store),
/// `defaults read`, and the pinned runtime's own session with every tool
/// (`scripts/jail-eval/runtime_lives.py`); a name stays only when its
/// removal broke one of them.
///
/// - `com.apple.system.opendirectoryd.libinfo`: users, groups and name
///   resolution (`getpwuid`, `getaddrinfo`); without it nothing starts.
/// - `com.apple.cfprefsd.agent`, `com.apple.cfprefsd.daemon`: reading
///   preferences (writing them is refused by `user-preference-write`).
/// - `com.apple.FSEvents`: watching files (Node's `fs.watch`, language
///   servers); it reports, it never writes.
/// - `com.apple.trustd.agent`: evaluating a certificate against the system
///   trust store (Go, Swift and Security-framework TLS).
///
/// Everything else is refused, among them LaunchServices and Apple events
/// (`open`, `osascript`), Shortcuts, login items, the Dock, the Services
/// menu, the window server (no screen capture, no synthesized key or mouse
/// event), the TCC daemon (every privacy preflight answers no), the
/// pasteboard and the keychain daemon.
#[cfg(target_os = "macos")]
pub(crate) const ALLOWED_MACH_SERVICES: &[&str] = &[
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.cfprefsd.agent",
    "com.apple.cfprefsd.daemon",
    "com.apple.FSEvents",
    "com.apple.trustd.agent",
];

/// The profile file of the runtime, and of the one-off reader of its home,
/// in the app's data folder.
pub(super) const RUNTIME_PROFILE_FILE: &str = "hermes-sandbox.sb";
pub(super) const READER_PROFILE_FILE: &str = "hermes-sandbox-reader.sb";

/// Builds the Seatbelt profile, writes it to disk, and returns the path to hand
/// to `sandbox-exec -f`. Returns `None` (meaning "spawn unsandboxed") on
/// non-macOS, when `sandbox-exec` is absent, when the escape-hatch env var is
/// set, or if the profile can't be written. Callers treat `None` as "not
/// sandboxed" and surface that honestly in the UI.
///
/// The profile is written to `app_data_dir` itself, which the jail cannot
/// write (only parts of the sandboxed home are re-opened, ADR-0140), so the
/// jailed agent can't rewrite the policy that governs it or the one the next
/// spawn will read.
pub(super) fn prepare(
    app: &tauri::AppHandle,
    hermes_home: &std::path::Path,
    agent_cli_access: bool,
    working_dir: Option<&std::path::Path>,
    loopback_ports: &[u16],
    listen_ports: &[u16],
) -> Option<std::path::PathBuf> {
    let mut ports = loopback_ports.to_vec();
    ports.extend(local_mcp_ports(hermes_home));
    ports.extend(code_service_ports());
    // Lot C4.1b: the notes' server, outside the jail, through the app.
    ports.extend(super::context_relay::port());
    write_profile(
        app,
        hermes_home,
        agent_cli_access,
        working_dir,
        None,
        (&ports, listen_ports),
        RUNTIME_PROFILE_FILE,
        (JAIL_TMP_NAME, "", JailKind::SharedRuntime),
    )
}

/// The profile of a Code mode runtime of its own (lot C4.1b): the
/// sandboxed runtime's jail over the same home, its run's working folder,
/// the agent CLI state as the person chose, the jail's temp folder `jail_tmp_name` (its own,
/// never the shared runtime's), and `network` last (the run's egress
/// section, `egress_proxy::profile::network_section`). Written to
/// `file_name` in the app's data folder, which the jail cannot write.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_code(
    app: &tauri::AppHandle,
    hermes_home: &std::path::Path,
    agent_cli_access: bool,
    working_dir: &std::path::Path,
    loopback_ports: &[u16],
    listen_ports: &[u16],
    file_name: &str,
    jail_tmp_name: &str,
    network: &str,
) -> Option<std::path::PathBuf> {
    write_profile(
        app,
        hermes_home,
        agent_cli_access,
        Some(working_dir),
        None,
        (loopback_ports, listen_ports),
        file_name,
        (jail_tmp_name, network, JailKind::CodeRuntime),
    )
}

/// Tests only: every folder or file the real profile lets a jail over
/// `hermes_home` write, with `jail_tmp` its temp folder and no working
/// folder, read from the profile's own `(allow file-write* ...)` forms
/// (`subpath` and `literal` paths; the device rules aside).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn write_roots_of_the_profile(hermes_home: &Path, jail_tmp: &Path) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let temp_roots = jail_write_temp_roots(Some(jail_tmp));
    let profile = build_sandbox_profile(&SandboxGrants {
        home: &home,
        hermes_home,
        runtime_dir: &hermes_home.with_file_name("hermes-runtime"),
        closed_homes: &[],
        temp_roots: &temp_roots,
        agent_cli_access: false,
        working_dir: None,
        result_dir: None,
        jail_tmp: Some(jail_tmp),
        loopback_ports: &[],
        listen_ports: &[],
        app_data: None,
        data_reads: &[],
    });
    let mut roots = Vec::new();
    let mut inside = false;
    for line in profile.lines().map(str::trim) {
        if line == "(allow file-write*" {
            inside = true;
        } else if inside && line == ")" {
            inside = false;
        } else if inside {
            let path = line
                .strip_prefix("(subpath \"")
                .or_else(|| line.strip_prefix("(literal \""))
                .and_then(|rest| rest.strip_suffix("\")"));
            if let Some(path) = path.filter(|path| !path.starts_with("/dev/")) {
                roots.push(PathBuf::from(path));
            }
        }
    }
    roots
}

/// The code service's two loopback ports (ADR-0124): the `subrosa_code`
/// plugin's and the structural tools' server's, both behind their tokens.
/// Started here if it was not: the spawn hands it to the runtime next.
pub(super) fn code_service_ports() -> Vec<u16> {
    crate::code::service::ensure_started()
        .map(|service| vec![service.port, service.tools_port])
        .unwrap_or_default()
}

/// The loopback ports of the MCP servers the person set (from the app's
/// record of their settings): a sandboxed session reaches a local server
/// only when the person configured it.
pub(super) fn local_mcp_ports(any_home: &std::path::Path) -> Vec<u16> {
    let settings = super::admin_settings::load(any_home);
    let mut ports: Vec<u16> = settings
        .config
        .mcp_servers
        .values()
        .filter_map(|entry| entry.get("url").and_then(serde_json::Value::as_str))
        .filter_map(|url| reqwest::Url::parse(url).ok())
        .filter(|url| {
            matches!(
                url.host_str(),
                Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
            )
        })
        .filter_map(|url| url.port_or_known_default())
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// The profile a one-off reader of a Code mode runtime's own home runs
/// under (lot C4.1b, second pass): the jail of that home, no working folder,
/// its answers in the readers' folder. What takes a conversation into the
/// home, or out of it, runs there, never outside a jail.
pub(super) fn prepare_code_reader(
    app: &tauri::AppHandle,
    code_home: &std::path::Path,
    file_name: &str,
) -> Option<std::path::PathBuf> {
    let results = reader_result_dir(code_home);
    create_private_dir(&results).ok()?;
    let results = std::fs::canonicalize(&results).unwrap_or(results);
    write_profile(
        app,
        code_home,
        false,
        None,
        Some(&results),
        (&[], &[]),
        file_name,
        (JAIL_TMP_NAME, "", JailKind::Reader),
    )
}

/// Writes the profile a one-off reader of the sandboxed home runs under
/// (ADR-0140): the jail of that home, fresh, with no working folder and no
/// agent CLI state, whatever the last sandboxed session had. Written at each
/// runtime start, whichever its mode.
pub(super) fn prepare_reader(app: &tauri::AppHandle, any_home: &std::path::Path) {
    let sandboxed = super::home_split::sandboxed_home(any_home);
    if std::fs::create_dir_all(&sandboxed).is_err() {
        return;
    }
    let results = reader_result_dir(any_home);
    if create_private_dir(&results).is_err() {
        return;
    }
    let results = std::fs::canonicalize(&results).unwrap_or(results);
    // The reader and a sandboxed sign-in reach only the local MCP servers
    // the person set.
    let ports = local_mcp_ports(any_home);
    let _ = write_profile(
        app,
        &sandboxed,
        false,
        None,
        Some(&results),
        (&ports, &[]),
        READER_PROFILE_FILE,
        (JAIL_TMP_NAME, "", JailKind::Reader),
    );
}

/// Where the one-off reader of the sandboxed home writes its answers, in
/// the app's data folder.
pub(super) fn reader_result_dir(any_home: &std::path::Path) -> std::path::PathBuf {
    any_home
        .parent()
        .unwrap_or(any_home)
        .join("hermes-reader-results")
}

/// A folder only this account may open.
///
/// Never through a link (7th pass): a link or a file in its place is
/// removed, the folder is made with that mode, then opened without
/// following a link and its mode set on that descriptor, and it must be a
/// folder of this account. A jail that put a link there cannot have the app
/// change another folder.
pub(super) fn create_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Ok(meta) = dir.symlink_metadata() {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            std::fs::remove_file(dir)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
        match std::fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let folder = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc_nofollow_directory())
            .open(dir)?;
        let meta = folder.metadata()?;
        // SAFETY: getuid(2) takes nothing and cannot fail.
        if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } {
            return Err(std::io::Error::other(format!(
                "{} is not a folder of this account",
                dir.display()
            )));
        }
        folder.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

/// `O_NOFOLLOW | O_DIRECTORY`.
#[cfg(unix)]
fn libc_nofollow_directory() -> i32 {
    libc::O_NOFOLLOW | libc::O_DIRECTORY
}

/// Whether sandboxed processes on this machine run under the jail: then a
/// reader of the jail's home must too, or not run at all.
pub(super) fn jail_engages() -> bool {
    #[cfg(target_os = "macos")]
    {
        !super::env_flag_enabled(super::JUNE_HERMES_DISABLE_SANDBOX_ENV)
            && Path::new(super::SANDBOX_EXEC_PATH).exists()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// A jail of the app over one of its runtime homes, every path canonical:
/// what [`app_jail_profile`] renders. The app's runtimes (the shared
/// sandboxed one, a Code mode runtime of its own, the one-off reader) and
/// their tests render their profile through it, so they cannot drift.
#[cfg(target_os = "macos")]
pub(super) struct AppJail<'a> {
    /// The person's home directory (`$HOME`).
    pub person: &'a Path,
    /// The app's data folder, closed but for [`data_reads`] (lot C4.1b).
    pub app_data: &'a Path,
    pub hermes_home: &'a Path,
    pub runtime_dir: &'a Path,
    pub agent_cli_access: bool,
    pub working_dir: Option<&'a Path>,
    pub result_dir: Option<&'a Path>,
    pub jail_tmp: Option<&'a Path>,
    pub loopback_ports: &'a [u16],
    pub listen_ports: &'a [u16],
    /// Whose jail it is: what of the app's data it reads beyond its home,
    /// its installation and the projects' references (lot C4.1b).
    pub kind: JailKind,
}

/// Whose jail an [`AppJail`] is (lot C4.1b, second pass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JailKind {
    /// The shared sandboxed runtime: the built-in servers' scripts and the
    /// provider proxy's coordinates (`hermes-mcp`), the skills the person
    /// installed (`hermes/skills`), and the Studio gallery (`studio-media`:
    /// the chat's media tools hand the agent the paths of what they made,
    /// and take them back).
    SharedRuntime,
    /// A one-off reader or admin run of a home: the scripts and the shared
    /// skills, never the gallery.
    Reader,
    /// A Code mode runtime of its own: nothing beyond its own home (its
    /// scripts live there), never the shared proxy's coordinates.
    CodeRuntime,
}

/// The profile of an [`AppJail`]: the shared home closed as a whole
/// (ADR-0140), the app's data closed to reads and writes but for what the
/// runtime runs from (lot C4.1b): its home, its installation, the built-in
/// servers' scripts (`hermes-mcp`), the shared home's skills, a reader's
/// answer folder.
#[cfg(target_os = "macos")]
pub(super) fn app_jail_profile(jail: &AppJail<'_>) -> String {
    // ADR-0140: the shared home (the unrestricted runtime's, the gateway's)
    // is closed to the jail as a whole.
    let shared = std::fs::canonicalize(super::home_split::shared_home(jail.hermes_home))
        .unwrap_or_else(|_| super::home_split::shared_home(jail.hermes_home));
    let closed_homes: Vec<PathBuf> = if shared.as_path() != jail.hermes_home {
        vec![shared.clone()]
    } else {
        Vec::new()
    };
    let temp_roots = jail_write_temp_roots(jail.jail_tmp);
    let mcp_dir = jail.app_data.join(super::JUNE_CONTEXT_MCP_DIR_NAME);
    let shared_skills = shared.join("skills");
    let beyond_its_home = jail.kind != JailKind::CodeRuntime;
    let mut reads = data_reads(
        jail.app_data,
        jail.hermes_home,
        jail.runtime_dir,
        beyond_its_home.then_some(mcp_dir.as_path()),
        (beyond_its_home && shared.as_path() != jail.hermes_home)
            .then_some(shared_skills.as_path()),
        jail.result_dir,
    );
    if jail.kind == JailKind::SharedRuntime {
        reads.push(jail.app_data.join(crate::carpe_diem::media::ARTIFACTS_DIR));
    }
    // `working_dir` only ever arrives here through
    // `hermes_working_dir::validate_working_dir` (the spawn re-validates on
    // every start): the "explicit, validated grant" that lets the jail span
    // one user-picked folder without ever widening past it.
    build_sandbox_profile(&SandboxGrants {
        home: jail.person,
        hermes_home: jail.hermes_home,
        runtime_dir: jail.runtime_dir,
        closed_homes: &closed_homes,
        temp_roots: &temp_roots,
        agent_cli_access: jail.agent_cli_access,
        working_dir: jail.working_dir,
        result_dir: jail.result_dir,
        jail_tmp: jail.jail_tmp,
        loopback_ports: jail.loopback_ports,
        listen_ports: jail.listen_ports,
        app_data: Some(jail.app_data),
        data_reads: &reads,
    })
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn write_profile(
    app: &tauri::AppHandle,
    hermes_home: &Path,
    agent_cli_access: bool,
    working_dir: Option<&Path>,
    result_dir: Option<&Path>,
    (loopback_ports, listen_ports): (&[u16], &[u16]),
    file_name: &str,
    (jail_tmp_name, tail, kind): (&str, &str, JailKind),
) -> Option<PathBuf> {
    // The caller logs the sandboxed/unsandboxed outcome; this only short-circuits.
    if !jail_engages() {
        return None;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    // Canonical, so the rules match the realpaths the kernel checks.
    let canonical = |path: PathBuf| std::fs::canonicalize(&path).unwrap_or(path);
    let runtime_dir = canonical(super::managed_hermes_runtime_dir(app).ok()?);
    // Third pass (B3): an installation that is not one is never opened.
    if !runtime_dir_admissible(&home, &runtime_dir) {
        tracing::warn!("the runtime's folder is not a runtime's; no jail is written");
        return None;
    }
    let hermes_home = canonical(hermes_home.to_path_buf());
    // ADR-0140 (H1): the only temp folder the jail writes is its own; the
    // shared ones (`/private/tmp`, `/private/var/tmp`, the app's `TMPDIR`)
    // hold other programs' sockets, which a rename would carry into it.
    // A code run's own temp and scratch folders, emptied at its start (lot
    // C8.1, pass 5).
    let jail_tmp = if matches!(kind, JailKind::CodeRuntime) {
        fresh_run_folders(jail_tmp_name).ok()
    } else {
        prepare_jail_tmp_named(jail_tmp_name).ok()
    };
    let app_data_dir = crate::app_paths::app_data_dir(app).ok()?;
    if std::fs::create_dir_all(&app_data_dir).is_err() {
        return None;
    }
    let app_data = canonical(app_data_dir.clone());
    let mut profile = app_jail_profile(&AppJail {
        person: &home,
        app_data: &app_data,
        hermes_home: &hermes_home,
        runtime_dir: &runtime_dir,
        agent_cli_access,
        working_dir,
        result_dir,
        jail_tmp: jail_tmp.as_deref(),
        loopback_ports,
        listen_ports,
        kind,
    });
    // A Code mode runtime's network (lot C4.1b): last, as its order test
    // asks.
    profile.push_str(tail);
    let profile_path = app_data_dir.join(file_name);
    match std::fs::write(&profile_path, profile) {
        Ok(()) => Some(profile_path),
        Err(error) => {
            eprintln!("Could not write Hermes sandbox profile, spawning unsandboxed: {error}");
            None
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[allow(clippy::too_many_arguments)]
fn write_profile(
    _app: &tauri::AppHandle,
    _hermes_home: &std::path::Path,
    _agent_cli_access: bool,
    _working_dir: Option<&std::path::Path>,
    _result_dir: Option<&std::path::Path>,
    _ports: (&[u16], &[u16]),
    _file_name: &str,
    _jail: (&str, &str, JailKind),
) -> Option<std::path::PathBuf> {
    None
}

/// A service name only the jail's profiles allow and no service holds: how
/// the reaper tells a process of the jail (ADR-0140, M2).
/// Proper to this installation (final pass): derived from the app's own
/// executable path, so a development build running beside the installed app
/// neither kills nor is killed by the other's sweep.
pub(super) fn jail_marker_service() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        // A test binary's runs share its path with every other run of it
        // (two lots testing at once from one target folder): in tests the
        // marker is this process's alone (ADR-0140, tenth pass).
        #[cfg(test)]
        let exe = exe.join(format!("test-run-{}", std::process::id()));
        marker_for(&exe)
    })
    .clone()
}

/// The marker of the installation whose executable is `exe`.
pub(super) fn marker_for(exe: &std::path::Path) -> String {
    // FNV-1a over the path: stable across runs, distinct per copy.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in exe.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("xyz.carpediem.subrosa.jail.{hash:016x}")
}

/// A service name the jail's profile never allows (and no service holds): a
/// profile that allows it allows everything, so it is not the jail's.
pub(super) const JAIL_CANARY_SERVICE: &str = "xyz.carpediem.subrosa.jail-canary";

/// The unix sockets the jail may connect to (ADR-0140, M1): its own temp
/// folder, its home, its working folder, name resolution and the system
/// log. Not an agent's (ssh, gpg), a container engine's (Docker, Colima,
/// OrbStack), a terminal multiplexer's or an editor server's, each of which
/// would run or sign something outside the jail. Measured: Python, Node,
/// git and curl over HTTPS, and the runtime's own session, work under it.
#[cfg(target_os = "macos")]
fn push_unix_socket_rules(out: &mut String, grants: &SandboxGrants<'_>) {
    out.push_str(";; Unix sockets: the jail's own, name resolution and the system log.\n");
    out.push_str("(deny network-outbound (remote unix-socket))\n");
    out.push_str("(allow network-outbound\n");
    let mut roots: Vec<&Path> = vec![grants.hermes_home];
    roots.extend(grants.jail_tmp);
    roots.extend(grants.working_dir);
    for root in roots {
        out.push_str(&format!(
            "  (remote unix-socket (subpath {}))\n",
            sbpl_quote(&root.to_string_lossy())
        ));
    }
    for system in ALLOWED_UNIX_SOCKETS {
        out.push_str(&format!(
            "  (remote unix-socket (path-literal {}))\n",
            sbpl_quote(system)
        ));
    }
    out.push_str(")\n");
    // Whatever a grant above spans: never a credential store's socket (the
    // gpg agent's, Docker's), launchd's per-user listeners (the ssh agent),
    // or a container engine's.
    out.push_str("(deny network-outbound\n");
    for relative in crate::hermes_working_dir::SECRET_STORE_DIRS
        .iter()
        .chain(CONTAINER_SOCKET_DIRS)
    {
        out.push_str(&format!(
            "  (remote unix-socket (subpath {}))\n",
            sbpl_quote(&grants.home.join(relative).to_string_lossy())
        ));
    }
    out.push_str("  (remote unix-socket (path-regex #\"^/private/var/run/com\\.apple\\.launchd\\.[^/]+/\"))\n");
    out.push_str(
        "  (remote unix-socket (path-regex #\"^/private/tmp/com\\.apple\\.launchd\\.[^/]+/\"))\n",
    );
    out.push_str("  (remote unix-socket (path-literal \"/private/var/run/docker.sock\"))\n");
    out.push_str(")\n\n");
    // ADR-0140 (H2): the loopback (and the machine's own addresses, which
    // the kernel counts as local) only on the ports the app names. IPv6 is
    // refused outside them: an IPv4-mapped address (`::ffff:127.0.0.1`)
    // would otherwise reach any local port; clients fall back to IPv4.
    out.push_str(
        ";; Loopback: the app's proxy, the runtime's own port, the person's local MCP servers.\n",
    );
    out.push_str("(deny network-outbound (remote ip \"localhost:*\"))\n");
    // Not `(remote ip6 ...)`: measured on macOS 26, that filter makes the
    // loopback rule above lapse (every local port answered again).
    out.push_str("(deny network-outbound (remote tcp6 \"*:*\") (remote udp6 \"*:*\"))\n");
    // UDP at all (final pass): a broadcast or multicast datagram reached a
    // listener of this machine on 0.0.0.0, measured. Name resolution goes
    // through mDNSResponder's socket, HTTP/3 falls back to TCP.
    out.push_str("(deny network-outbound (remote udp \"*:*\"))\n");
    if !grants.loopback_ports.is_empty() {
        out.push_str("(allow network-outbound\n");
        for port in grants.loopback_ports {
            out.push_str(&format!("  (remote ip \"localhost:{port}\")\n"));
        }
        out.push_str(")\n");
    }
    // Listening (fourth review): only on the ports the app gave it to serve,
    // and on its own unix sockets. Measured: `(deny network-bind)` then an
    // allow by port keeps that port alone (a `(local ip "*:*")` deny also
    // refuses the allowed one), and with nothing bound nothing comes in.
    out.push_str("(deny network-bind)\n(allow network-bind (local unix-socket))\n");
    for port in grants.listen_ports {
        out.push_str(&format!(
            "(allow network-bind (local ip \"localhost:{port}\"))\n"
        ));
    }
    out.push('\n');
}

/// The system sockets the jail may reach: name resolution (`getaddrinfo`
/// fails without it) and the system log.
#[cfg(target_os = "macos")]
const ALLOWED_UNIX_SOCKETS: &[&str] =
    &["/private/var/run/mDNSResponder", "/private/var/run/syslog"];

/// Where container engines keep their socket, relative to the person's home.
#[cfg(target_os = "macos")]
const CONTAINER_SOCKET_DIRS: &[&str] = &[
    ".colima",
    ".orbstack",
    ".rd",
    ".lima",
    // Every app's sandbox container and group container, Docker Desktop's
    // among them, and Podman's sockets.
    "Library/Containers",
    "Library/Group Containers",
    ".local/share/containers",
];

/// The jail's own temp folder's name, short: a unix socket's path in it must
/// stay under 104 bytes (Python's `multiprocessing` adds about 30).
pub(super) const JAIL_TMP_NAME: &str = "sr-jail";

/// The jail's temp folder as given in `TMPDIR`: the short, non-canonical
/// form (`/var/folders/...`), made fresh first.
pub(super) fn jail_tmp_for_env() -> Option<std::path::PathBuf> {
    jail_tmp_named_for_env(JAIL_TMP_NAME)
}

/// [`jail_tmp_for_env`] for the folder named `name`.
pub(super) fn jail_tmp_named_for_env(name: &str) -> Option<std::path::PathBuf> {
    prepare_jail_tmp_named(name).ok()?;
    Some(runs_root().join(name))
}

/// The jail's own temp folder, inside the app's: given to the runtime as its
/// `TMPDIR`. Made fresh by the app (a link or a file in its place is
/// removed), private to the account.
#[cfg(test)]
pub(super) fn prepare_jail_tmp() -> std::io::Result<std::path::PathBuf> {
    prepare_jail_tmp_named(JAIL_TMP_NAME)
}

/// [`prepare_jail_tmp`] for the folder named `name`.
pub(super) fn prepare_jail_tmp_named(name: &str) -> std::io::Result<std::path::PathBuf> {
    let root = runs_root_real();
    let _root = root_lock(&root);
    let dir = root.join(name);
    for folder in std::iter::once(dir.clone()).chain(run_workdir_for(&dir)) {
        create_private_dir(&folder)?;
        // A run's own folder is held while this process lives (lot C8.1,
        // passes 6 and 7): a sweep never takes a live run's folder, and a
        // lock that cannot be taken is an error, never ignored. A shared
        // folder (`sr-jail`) is never swept, so never held.
        let shared = folder
            .file_name()
            .and_then(|name| name.to_str())
            .is_none_or(|name| !is_run_folder(name));
        if !shared {
            hold(&folder)?;
        }
    }
    Ok(dir)
}

/// What a jailed process must not inherit from the app's environment: the
/// way to the person's agents and engines (ADR-0140, M1). And its own temp
/// folder.
pub(super) fn apply_jail_env(cmd: &mut std::process::Command, jail_tmp: Option<&std::path::Path>) {
    for name in INHERITED_SOCKET_VARS {
        cmd.env_remove(name);
    }
    if let Some(dir) = jail_tmp {
        // The run's scratch folder, named for the app (lot C8.1, pass 5).
        if let Some(workdir) = run_workdir_for(dir) {
            cmd.env(crate::code::auto::arbiter::RUN_WORKDIR_ENV, workdir);
        }
        cmd.env("TMPDIR", short_form(dir));
    }
}

/// The same environment for a jailed process started by a shell script (the
/// developer's terminal session, B2): no agent variable, the jail's temp
/// folder, and a jail mark.
pub(super) fn jail_env_shell() -> String {
    let mut lines = String::new();
    for name in INHERITED_SOCKET_VARS {
        lines.push_str(&format!("unset {name}\n"));
    }
    if let Some(dir) = jail_tmp_for_env() {
        lines.push_str(&format!(
            "export TMPDIR='{}'\n",
            dir.to_string_lossy().replace('\'', "'\\''")
        ));
    }
    lines.push_str(&format!(
        "export {}='{}'\n",
        super::jail_reaper::JAIL_MARK_ENV,
        super::jail_reaper::new_mark()
    ));
    lines
}

/// The variables that point at an agent's or an engine's socket.
pub(super) const INHERITED_SOCKET_VARS: &[&str] = &[
    "SSH_AUTH_SOCK",
    "SSH_AGENT_PID",
    "GPG_AGENT_INFO",
    "DOCKER_HOST",
    "TMUX",
    "TMUX_PANE",
    "STY",
];

/// Every folder above `paths`, up to the root, once each.
#[cfg(target_os = "macos")]
fn ancestors(paths: &[&Path]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for path in paths {
        for ancestor in path.ancestors().skip(1) {
            let ancestor = ancestor.to_path_buf();
            if !ancestor.as_os_str().is_empty() && !out.contains(&ancestor) {
                out.push(ancestor);
            }
        }
    }
    out
}

/// Where the jail may write but never make a link: every runtime state
/// folder but the workspace, the workspace's `uploads`, and the state files.
/// `true` marks a folder (`subpath`), `false` a file (`literal`).
#[cfg(target_os = "macos")]
fn linkless_paths(hermes_home: &Path) -> Vec<(bool, PathBuf)> {
    let mut paths: Vec<(bool, PathBuf)> = RUNTIME_STATE_DIRS
        .iter()
        .filter(|dir| **dir != "workspace")
        .map(|dir| (true, hermes_home.join(dir)))
        .collect();
    paths.push((true, hermes_home.join("workspace").join("uploads")));
    paths.extend(
        RUNTIME_STATE_FILES
            .iter()
            .map(|file| (false, hermes_home.join(file))),
    );
    paths
}

#[cfg(target_os = "macos")]
pub(super) fn push_secret_stores(out: &mut String, home: &Path) {
    for relative in crate::hermes_working_dir::SECRET_STORE_DIRS {
        out.push_str(&format!(
            "  (subpath {})\n",
            sbpl_quote(&home.join(relative).to_string_lossy())
        ));
    }
    out.push_str("  (subpath \"/Library/Keychains\")\n");
    for relative in crate::hermes_working_dir::SECRET_STORE_FILES {
        out.push_str(&format!(
            "  (literal {})\n",
            sbpl_quote(&home.join(relative).to_string_lossy())
        ));
    }
}

/// The name the app's kept marks of failed sweeps start with (the file,
/// its lock, a write in progress, a file set apart): the jail's profile
/// refuses them (`jail_reaper::kept`).
#[cfg(target_os = "macos")]
pub(super) const KEPT_MARKS_STEM: &str = "jail-marks-to-sweep-again";

/// The agent's secret files (lot C3.5, ADR-0126 and ADR-0140 addenda of
/// 2026-11-09 and 2026-11-10): wherever the jail may read and write (the
/// person's home, the working folder, its temp folder, the parts of the
/// runtime's home it may write), no process of the jail reads one, writes
/// one, links one, clones one, renames or removes one. Nor renames, links,
/// clones or removes a folder whose name makes its files secrets (`.ssh`,
/// `.config/gh`): renamed, they would be plain names. The names are the
/// agent's table (`secret_names::kernel_filters`), held equal to the
/// engine's by a test; the other names of a secret (hard links made before
/// the run) are refused by name; a file the person's rules name exactly
/// (`allow secret_file "<path>"`) stays readable and writable. An approved
/// read of a secret is served by the app, not read here. Placed before the
/// credential stores' rules, which come later and win.
#[cfg(target_os = "macos")]
fn push_agent_secrets(out: &mut String, grants: &SandboxGrants<'_>) {
    let filters = crate::code::rules::secret_names::kernel_filters();
    let regexes = |patterns: &[String]| -> String {
        patterns
            .iter()
            .map(|pattern| format!("(regex #\"{}\")", pattern.replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let subpath = |path: &Path| format!(" (subpath {})", sbpl_quote(&path.to_string_lossy()));
    // Everywhere the jail may write is in scope: a folder moved there
    // keeps its secrets refused (S1, a parent folder moved to the temp
    // folder).
    let mut scope = format!("(require-any{}", subpath(grants.home));
    for dir in grants
        .working_dir
        .into_iter()
        .chain(grants.temp_roots.iter().map(PathBuf::as_path))
        .chain(grants.result_dir)
    {
        scope.push_str(&subpath(dir));
    }
    scope.push(')');
    // The runtime's own home keeps its own files (its `.env`, the lock of
    // its credentials), but not the parts the jail may write, nor anything
    // beneath one of its state files' names (a folder moved there).
    let mut writable = String::new();
    for dir in RUNTIME_STATE_DIRS {
        writable.push_str(&subpath(&grants.hermes_home.join(dir)));
    }
    for file in RUNTIME_STATE_FILES {
        writable.push_str(&format!(
            " (regex #\"^{}/\")",
            sbpl_regex_escape(&grants.hermes_home.join(file).to_string_lossy())
        ));
    }
    let mut outside = format!(
        " (require-not (require-all{} (require-not (require-any{writable}))))",
        subpath(grants.hermes_home)
    );
    let mut closed = vec![grants.runtime_dir];
    closed.extend(grants.closed_homes.iter().map(PathBuf::as_path));
    for dir in closed {
        outside.push_str(&format!(" (require-not{})", subpath(dir)));
    }
    let operations = "file-read-data file-write-data file-link file-write-unlink file-clone";
    // What the table sets apart (a public key, source code and templates
    // outside a credential folder) and what the person names exactly are
    // left out of the refusal itself: never an `allow` after it, which
    // would grant a write the jail's write rules never gave (a `.txt`
    // removed anywhere in the home).
    let named = crate::code::rules::secrets::named_by_the_person(
        grants.hermes_home,
        grants.working_dir,
        grants.home,
    );
    let named: String = named
        .iter()
        .map(|path| format!(" (literal {})", sbpl_quote(&path.to_string_lossy())))
        .collect();
    let exempt = format!(
        "(require-not (require-any {} (require-all (require-any {}) (require-not (require-any {}))){named}))",
        regexes(&filters.public),
        regexes(&filters.plain),
        regexes(&filters.folders)
    );
    out.push_str(
        ";; The agent's secret files: never read, written, linked, cloned, renamed or removed.\n",
    );
    out.push_str(&format!(
        "(deny {operations}\n  (require-all {scope}{outside}\n    (require-any {})\n    {exempt}))\n",
        regexes(&filters.secret)
    ));
    // A folder whose name makes secrets is never renamed.
    let moves = "file-link file-write-unlink file-clone";
    out.push_str(";; The folders whose name makes their files secrets: never renamed.\n");
    out.push_str(&format!(
        "(deny {moves}\n  (require-all {scope}{outside}\n    (require-any {})))\n",
        regexes(&filters.containers)
    ));
    // The key of the served values' prints, beside the marks (the folder
    // above the runtime's home): never read, written or replaced by the
    // jail (lot C3.5, sixth pass).
    if let Some(folder) = grants.hermes_home.parent() {
        out.push_str(";; The key of the secret values' prints: the app's alone.\n");
        out.push_str(&format!(
            "(deny file-read* file-write* (literal {}))\n",
            sbpl_quote(
                &folder
                    .join(crate::code::rules::secret_values::KEY_FILE_NAME)
                    .to_string_lossy()
            )
        ));
    }
    // The other names of a secret, made before the run (S1, hard links),
    // refused by name; and every folder on the way to one, inside the
    // reach, never renamed, swapped or cloned: moved, the name would be
    // another, and a plain one.
    let aliases = crate::code::rules::secret_index::aliases(grants.working_dir, grants.home);
    if !aliases.is_empty() {
        out.push_str(&format!("(deny {operations}\n"));
        for path in &aliases {
            out.push_str(&format!(
                "  (literal {})\n",
                sbpl_quote(&path.to_string_lossy())
            ));
        }
        out.push_str(")\n");
        let roots: Vec<&Path> = grants
            .working_dir
            .into_iter()
            .chain(std::iter::once(grants.home))
            .chain(grants.temp_roots.iter().map(PathBuf::as_path))
            .collect();
        let mut folders: Vec<&Path> = Vec::new();
        for path in &aliases {
            let mut at = path.parent();
            while let Some(folder) = at {
                let inside = roots
                    .iter()
                    .any(|root| folder.starts_with(root) && folder != *root);
                if !inside {
                    break;
                }
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
                at = folder.parent();
            }
        }
        if !folders.is_empty() {
            out.push_str(&format!("(deny {moves}\n"));
            for folder in folders {
                out.push_str(&format!(
                    "  (literal {})\n",
                    sbpl_quote(&folder.to_string_lossy())
                ));
            }
            out.push_str(")\n");
        }
    }
    out.push('\n');
}

/// Quotes a string as an SBPL literal: wrap in double quotes, backslash-escape
/// embedded quotes and backslashes. Spaces (e.g. "Application Support") are
/// fine inside the quotes.
#[cfg(target_os = "macos")]
pub(super) fn sbpl_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        if ch == '\\' || ch == '"' {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

/// Escapes a path for embedding in an SBPL `(regex #"...")` pattern so it
/// matches itself literally: dots in file names and any other regex
/// metacharacters must not widen the grant.
#[cfg(target_os = "macos")]
pub(super) fn sbpl_regex_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
        ) {
            escaped.push('\\');
        }
        if ch == '"' {
            // SBPL string layer: a quote would end the #"..." pattern.
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "sandbox_profile_tests.rs"]
mod tests;

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "sandbox_profile_git_tests.rs"]
mod git_tests;

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "sandbox_profile_secret_tests.rs"]
mod secret_tests;

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "sandbox_profile_data_tests.rs"]
mod data_tests;

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "sandbox_profile_checks_tests.rs"]
mod checks_tests;
