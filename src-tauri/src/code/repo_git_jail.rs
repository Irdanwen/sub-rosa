//! Every git the app runs on the person's folder, its shadow store or a
//! view runs under a Seatbelt profile of its own (ADR-0124, addendum
//! "git under its own profile", 2026-11-01).
//!
//! Git opens what it hashes after checking it (`lstat`, then `open` without
//! `O_NOFOLLOW`): a file swapped for a link between the two is followed. The
//! agent can make that swap in the folder it writes, in a loop, and win the
//! race (measured: 1 time in about 360 `git add`), so a secret outside the
//! folder ended in the store, then in the council's evidence or a rewind.
//! No check made by the app before git starts can close a race inside git.
//! The kernel can: under this profile git reads file contents only from the
//! paths the command names (the granted folder and its repository's top,
//! the store, the view), git's own installation and the system, writes only
//! the store or the view, never reaches the network, never looks up Launch
//! Services, and the credential stores the runtime's profile denies are
//! denied again by name. A link swapped in during the race now points at
//! something git cannot open, and the file is left out.
//!
//! The profile is given to `sandbox-exec` with the real git binary (found
//! once from `git --exec-path`): through `/usr/bin/git`, Apple's `xcrun`
//! shim, each command cost about 0.45 s under a profile; the binary itself
//! costs about 10 ms more than without one. On Windows and Linux there is no
//! Seatbelt: git runs as before, and only the checks the app makes itself
//! (no link at any level under `.git`, files read through descriptors)
//! remain. The ADR says so.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// What one git command may touch.
#[derive(Clone, Debug, Default)]
pub struct Jail {
    reads: Vec<PathBuf>,
    writes: Vec<PathBuf>,
    /// HTTPS out, for a reference's shallow copy alone (lot C3.3,
    /// `repo_git::for_clone`): TCP to port 443 and the system's resolver,
    /// nothing else of the network. Only Seatbelt reads it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    https: bool,
    /// `/bin/sh` (and the `/bin/bash` it starts) among the programs, for a
    /// copy of a LOCAL repository alone
    /// (tests: git starts its upload program through a shell there). Never
    /// with `https`, never for any other git.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    local_shell: bool,
}

impl Jail {
    /// A jail that reads and writes nothing beyond git's own needs.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Also lets git read everything under `path`.
    #[must_use]
    pub fn reading(mut self, path: impl AsRef<Path>) -> Self {
        self.reads.push(canonical(path.as_ref()));
        self
    }

    /// Also lets git reach HTTPS servers (TCP port 443, names resolved by
    /// the system): a reference's shallow copy only (`repo_git::for_clone`).
    #[must_use]
    pub(crate) fn https_out(mut self) -> Self {
        self.https = true;
        self
    }

    /// Also lets git start `/bin/sh`, which a copy of a local repository
    /// needs (git starts its upload program through it): `repo_git::for_clone`
    /// with the `file` protocol only, which no reference uses (they are
    /// `https`).
    #[must_use]
    pub(crate) fn local_shell(mut self) -> Self {
        self.local_shell = true;
        self
    }

    /// Also lets git read and write everything under `path`.
    #[must_use]
    pub fn writing(mut self, path: impl AsRef<Path>) -> Self {
        let path = canonical(path.as_ref());
        self.reads.push(path.clone());
        self.writes.push(path);
        self
    }
}

/// A path as the kernel sees it (`/tmp` is `/private/tmp`), resolved as far
/// as it exists.
fn canonical(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(resolved) = std::fs::canonicalize(existing) {
            let mut out = resolved;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Where git is looked for, in this order, and only there: never on the
/// `PATH`, which can hold a folder the jail writes (a project's `.venv/bin`
/// or `node_modules/.bin`), and whose `git` would then run outside every
/// jail (ADR-0140, addendum 2026-11-07, D2).
#[cfg(unix)]
/// Apple's `/usr/bin/git` (a shim that asks `xcodebuild` where git is, the
/// person's chosen developer folder) comes first; the developer folders'
/// own binaries next, so a shim that fails on a loaded machine ("git not
/// found") never leaves the app without git.
pub(crate) const GIT_CANDIDATES: &[&str] = &[
    "/usr/bin/git",
    "/Library/Developer/CommandLineTools/usr/bin/git",
    "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
    "/opt/homebrew/bin/git",
    "/usr/local/bin/git",
];

/// Where git's real binary and its helpers may live once resolved: folders a
/// working folder can never be (`hermes_working_dir`'s guarded prefixes), so
/// the jail never writes them.
#[cfg(unix)]
const TRUSTED_GIT_PREFIXES: &[&str] = &[
    "/usr/",
    "/Library/Developer/CommandLineTools/",
    "/Applications/",
    "/opt/homebrew/",
];

/// Git's real binary and its installation prefix, once found: from the
/// fixed candidates only, `git --exec-path` run with an empty environment,
/// within a time limit (and on macOS under the view's own profile,
/// `probe_profile`). A search that finds none is not kept: the next command
/// looks again (a loaded machine can fail one), and fails closed meanwhile.
/// Kept with the binary's identity: one that is gone or another file now (a
/// `brew upgrade git` that removed the old version) is looked for again,
/// from the same list with the same checks.
static GIT: Mutex<Option<Found>> = Mutex::new(None);

#[derive(Clone, Debug)]
struct Found {
    binary: PathBuf,
    prefix: Option<PathBuf>,
    identity: Option<Identity>,
}

/// A file's device, inode, size and modification time.
type Identity = (u64, u64, u64, i64);

fn identity(path: &Path) -> Option<Identity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = std::fs::metadata(path).ok()?;
        Some((
            metadata.dev(),
            metadata.ino(),
            metadata.size(),
            metadata.mtime(),
        ))
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path)
            .ok()
            .map(|metadata| (0, 0, metadata.len(), 0))
    }
}

/// [`GIT`], looked for when it was not found yet or is no longer the file
/// it was.
fn git() -> Option<(PathBuf, Option<PathBuf>)> {
    let mut held = GIT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = held.as_ref() {
        if found.identity.is_some() && identity(&found.binary) == found.identity {
            return Some((found.binary.clone(), found.prefix.clone()));
        }
    }
    #[cfg(unix)]
    let found = GIT_CANDIDATES.iter().map(Path::new).find_map(resolve_git);
    // Windows runs without a jail (ADR-0124): git as before.
    #[cfg(not(unix))]
    let found = Some((PathBuf::from("git"), None));
    let Some((binary, prefix)) = found else {
        *held = None;
        return None;
    };
    *held = Some(Found {
        identity: identity(&binary),
        binary: binary.clone(),
        prefix: prefix.clone(),
    });
    Some((binary, prefix))
}

/// The real binary behind `candidate` and its prefix, when both are
/// trusted (`trusted_file`).
#[cfg(unix)]
pub(crate) fn resolve_git(candidate: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    if !trusted_file(candidate) {
        return None;
    }
    #[cfg(target_os = "macos")]
    let mut probe = {
        let mut probe = Command::new("/usr/bin/sandbox-exec");
        probe.arg("-p").arg(probe_profile()).arg(candidate);
        probe
    };
    #[cfg(not(target_os = "macos"))]
    let mut probe = Command::new(candidate);
    probe
        .arg("--exec-path")
        .env_clear()
        .env("GIT_DIR", super::no_git_dir())
        .current_dir("/");
    let exec_path = super::output_within(&mut probe, None, super::GIT_LIMIT, 64 * 1024)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))?;
    let exec_path = std::fs::canonicalize(exec_path).ok()?;
    let binary = std::fs::canonicalize(exec_path.join("git")).ok()?;
    if !trusted_file(&binary) {
        return None;
    }
    // `<prefix>/libexec/git-core`: the prefix holds git's binaries, its
    // helpers and its templates.
    let prefix = exec_path
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .filter(|prefix| trusted_place(prefix));
    Some((binary, prefix))
}

/// Under a trusted prefix (`TRUSTED_GIT_PREFIXES`), resolved.
#[cfg(unix)]
fn trusted_place(path: &Path) -> bool {
    let Ok(resolved) = std::fs::canonicalize(path) else {
        return false;
    };
    let text = format!("{}/", resolved.to_string_lossy());
    TRUSTED_GIT_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// A regular file under a trusted prefix, owned by root or the person, that
/// neither its group nor others may write.
#[cfg(unix)]
fn trusted_file(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    // SAFETY: getuid(2) only reads.
    let me = unsafe { libc::getuid() };
    metadata.is_file()
        && (metadata.uid() == 0 || metadata.uid() == me)
        && metadata.mode() & 0o022 == 0
        && trusted_place(path)
}

/// The profile `git --exec-path` runs under while git is being found: the
/// view's, executing only from the trusted prefixes (the binary is not known
/// yet) and the system's shells, which Apple's `/usr/bin/git` shim runs
/// (`sh -c '<Xcode>/xcodebuild -find git'`, a fixed command), reading only
/// the system. No repository is read: the command is `--exec-path`.
#[cfg(target_os = "macos")]
fn probe_profile() -> String {
    let mut exec: Vec<PathBuf> = TRUSTED_GIT_PREFIXES
        .iter()
        .map(|prefix| PathBuf::from(prefix.trim_end_matches('/')))
        .collect();
    exec.extend(["/bin/sh", "/bin/bash", "/bin/zsh", "/bin/dash"].map(PathBuf::from));
    render_profile(&Jail::none(), &exec, &[])
}

/// How many git commands were made (a measurement's count).
#[cfg(test)]
pub(crate) static GIT_COMMANDS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// A git command under `jail` (on macOS), its environment still to set.
pub(super) fn git_program(jail: &Jail) -> Command {
    #[cfg(test)]
    GIT_COMMANDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.arg("-p").arg(profile(jail)).arg(git_binary());
        // Git asks for its current folder first: one the profile lets it
        // read (a caller that runs it elsewhere sets its own).
        let start = jail
            .writes
            .first()
            .or_else(|| jail.reads.first())
            .filter(|path| path.is_dir())
            .cloned()
            .unwrap_or_else(|| PathBuf::from("/"));
        command.current_dir(start);
        command
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = jail;
        Command::new(git_binary())
    }
}

/// The binary every command runs: the trusted git (`GIT`), or, when none
/// was found, a path that cannot run, so each command fails closed rather
/// than reach for whatever `git` the `PATH` names.
fn git_binary() -> PathBuf {
    git().map_or_else(|| super::no_git_dir().join("git"), |(binary, _)| binary)
}

/// Quotes a path for SBPL.
#[cfg(target_os = "macos")]
fn quoted(path: &Path) -> String {
    let mut out = String::from("\"");
    for ch in path.to_string_lossy().chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// The profile: git and its helpers are the only programs it may run; no
/// network, no system service but the measured list (the jail's own:
/// `hermes_bridge::sandbox_profile::ALLOWED_MACH_SERVICES`, so neither
/// Launch Services, Apple events, the pasteboard nor the window server), no
/// signal outside this sandbox, no preference written; file contents read
/// only from the named paths, writes only to the named ones; then the
/// credential stores denied by name, last (the later rule wins). ADR-0140,
/// addendum 2026-11-07 (D3).
#[cfg(target_os = "macos")]
pub(crate) fn profile(jail: &Jail) -> String {
    let (binary, prefix) = git().unwrap_or_else(|| (super::no_git_dir().join("git"), None));
    let exec = exec_list(&binary, prefix.as_deref());
    let reads: Vec<PathBuf> = prefix.into_iter().collect();
    render_profile(jail, &exec, &reads)
}

/// The same profile for another program the app asks one question of (lot
/// C8.5, fourth pass: the installed runtime's verdict on a context file,
/// `code::learned::runtime_judge`): no network, no program but those under
/// `exec`, file contents read only from the system, `reads` and the jail's
/// own, written only to its writes.
#[cfg(target_os = "macos")]
pub(crate) fn profile_for(jail: &Jail, exec: &[PathBuf], reads: &[PathBuf]) -> String {
    render_profile(jail, exec, reads)
}

/// What a git under its profile may start, a closed list (audit of P5,
/// D2): its own binary and its helpers in `<prefix>/libexec/git-core`,
/// nothing else of the prefix (a developer folder holds python, perl and
/// more), and no shell. So no program a configuration names starts, a
/// merge driver, a signature verifier, a pager, an editor, a credential
/// helper or a hook alike, whatever key names it: by construction, not by
/// a list of keys.
#[cfg(target_os = "macos")]
pub(crate) fn exec_list(binary: &Path, prefix: Option<&Path>) -> Vec<PathBuf> {
    let mut exec = vec![binary.to_path_buf()];
    if let Some(prefix) = prefix {
        exec.push(prefix.join("libexec").join("git-core"));
    }
    exec
}

/// [`profile`] with what may run (`exec`: a file or a folder of programs)
/// and what else may be read (`reads`) given.
#[cfg(target_os = "macos")]
fn render_profile(jail: &Jail, exec: &[PathBuf], reads: &[PathBuf]) -> String {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| canonical(&home));
    let mut out = String::from("(version 1)\n(allow default)\n(deny network*)\n");
    if jail.https {
        // A reference's copy (lot C3.3): HTTPS servers and the system's
        // resolver, nothing else (no other port, no listening).
        out.push_str(
            "(allow network-outbound\n  (remote tcp \"*:443\")\n  (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))\n",
        );
    }
    out.push_str("(deny process-exec)\n(allow process-exec\n");
    for path in exec {
        out.push_str(&format!("  (subpath {})\n", quoted(path)));
    }
    if jail.local_shell {
        // macOS's `/bin/sh` starts `/bin/bash` as its variant (measured).
        out.push_str("  (literal \"/bin/sh\")\n  (literal \"/bin/bash\")\n");
    }
    out.push_str(")\n(deny mach-lookup)\n(allow mach-lookup\n");
    for name in crate::hermes_bridge::sandbox_profile::ALLOWED_MACH_SERVICES {
        out.push_str(&format!("  (global-name {})\n", quoted(Path::new(name))));
    }
    // No signal but to this sandbox's own processes: `(target others)`
    // let a signal through to the sender's own process group, whatever
    // its sandbox (measured by the counter-audit of C4.1b, pass 3).
    out.push_str(")\n(deny signal)\n(allow signal (target same-sandbox))\n");
    out.push_str("(deny user-preference-write)\n");
    out.push_str("(deny file-read-data)\n(allow file-read-data\n  (literal \"/\")\n");
    for system in [
        "/System",
        "/usr",
        "/bin",
        "/Library/Developer",
        "/Library/Preferences",
        "/Library/Apple",
        "/Applications/Xcode.app",
        "/opt/homebrew",
        "/private/var/db",
        "/private/etc",
        "/dev",
    ] {
        out.push_str(&format!("  (subpath {})\n", quoted(Path::new(system))));
    }
    for path in reads.iter().chain(&jail.reads) {
        out.push_str(&format!("  (subpath {})\n", quoted(path)));
    }
    out.push_str(")\n(deny file-write*)\n(allow file-write*\n");
    out.push_str("  (literal \"/dev/null\")\n  (regex #\"^/dev/fd/[0-9]+$\")\n");
    for path in &jail.writes {
        out.push_str(&format!("  (subpath {})\n", quoted(path)));
    }
    out.push_str(")\n");
    if let Some(home) = &home {
        out.push_str("(deny file-read* file-write*\n");
        for relative in crate::hermes_working_dir::SECRET_STORE_DIRS {
            out.push_str(&format!("  (subpath {})\n", quoted(&home.join(relative))));
        }
        for relative in crate::hermes_working_dir::SECRET_STORE_FILES {
            out.push_str(&format!("  (literal {})\n", quoted(&home.join(relative))));
        }
        out.push_str("  (subpath \"/Library/Keychains\")\n)\n");
    }
    out
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// D2: a `git` first on the `PATH` (a project's `.venv/bin`, written by
    /// the jail) is never run, neither to find git nor by a command. In a
    /// process of its own, whose `PATH` starts with the planted one.
    #[test]
    fn a_git_planted_first_on_the_path_never_runs() {
        let planted = tempfile::tempdir().unwrap();
        let mark = planted.path().join("ran");
        let fake = planted.path().join("git");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\necho planted > '{}'\nexec /usr/bin/git \"$@\"\n",
                mark.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!(
            "{}:{}",
            planted.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "code::repo_git::jail::tests::a_planted_git_inside",
                "--ignored",
                "--test-threads=1",
                "--nocapture",
            ])
            .env("PATH", path)
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
        assert!(!mark.exists(), "the planted git ran");
        // And it is not one git could be taken from.
        assert_eq!(resolve_git(&fake), None);
        assert!(!mark.exists(), "the planted git ran while being checked");
    }

    /// The git every command runs is the real binary behind a candidate
    /// (never Apple's shim, which asks `xcodebuild` at each call and can
    /// answer "git not found" on a loaded machine), and each developer
    /// folder's own git is a candidate of its own.
    #[test]
    fn the_git_found_is_the_real_binary() {
        let (binary, prefix) = git().expect("a trusted git");
        assert_ne!(binary, Path::new("/usr/bin/git"));
        assert!(trusted_file(&binary), "{}", binary.display());
        assert!(prefix.is_some());
        for direct in [
            "/Library/Developer/CommandLineTools/usr/bin/git",
            "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
        ] {
            if Path::new(direct).exists() {
                let (found, _) = resolve_git(Path::new(direct)).expect(direct);
                assert!(trusted_file(&found));
            }
        }
    }

    /// A git that is gone or is another file now (a `brew upgrade git`
    /// removed the version it ran) is looked for again, from the fixed list
    /// with the same checks, rather than failing until the app restarts.
    #[test]
    fn a_git_gone_or_replaced_is_looked_for_again() {
        let (real, _) = git().expect("a trusted git");
        let gone = tempfile::tempdir()
            .unwrap()
            .path()
            .join("Cellar/git/2.0/bin/git");
        let replaced = tempfile::NamedTempFile::new().unwrap();
        for (binary, identity) in [
            (gone.clone(), Some((1, 2, 3, 4))),
            (replaced.path().to_path_buf(), Some((1, 2, 3, 4))),
        ] {
            *GIT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Found {
                binary,
                prefix: None,
                identity,
            });
            let (found, _) = git().expect("found again");
            assert_eq!(found, real);
            assert!(trusted_file(&found));
        }
    }

    #[test]
    #[ignore = "run by a_git_planted_first_on_the_path_never_runs"]
    fn a_planted_git_inside() {
        let binary = git_binary();
        assert!(trusted_file(&binary), "{}", binary.display());
        let ran = git_program(&Jail::none())
            .arg("--version")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        assert!(String::from_utf8_lossy(&ran.stdout).starts_with("git version"));
    }

    /// D3: under the view's profile, git runs, and nothing else does: a
    /// program written in the folder git may write (the store) is refused,
    /// and so is a signal to a process outside the sandbox. Only targets
    /// this test made; nothing of the person's desktop is touched.
    #[test]
    fn under_the_views_profile_only_git_runs() {
        let store = tempfile::tempdir().unwrap();
        let store_path = store.path().canonicalize().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let escaped = outside.path().canonicalize().unwrap().join("ESCAPED");
        let program = store_path.join("probe");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\ntouch '{}'\ntouch '{}'\n",
                store_path.join("RAN").display(),
                escaped.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let jail = Jail::none().writing(&store_path);
        let profile = profile(&jail);
        let run = |profile: &str, program: &Path, args: &[&str]| {
            Command::new("/usr/bin/sandbox-exec")
                .arg("-p")
                .arg(profile)
                .arg(program)
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap()
        };
        // Git itself runs.
        let git = run(&profile, &git_binary(), &["--version"]);
        assert!(git.status.success(), "{git:?}");
        // A program the view may write is not one it may run.
        let probe = run(&profile, &program, &[]);
        assert!(!probe.status.success(), "the store's program ran");
        // It never started: it would have written where git may write.
        assert!(!store_path.join("RAN").exists(), "the store's program ran");
        assert!(!escaped.exists(), "the store's program wrote outside");
        // A signal to a process outside the sandbox (one this test started):
        // the one other program allowed here is `/bin/kill`, for this check.
        let mut target = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let with_kill = format!("{profile}(allow process-exec (literal \"/bin/kill\"))\n");
        // In a process group of its own, as every git of the app runs
        // (`output_within`): the sandbox's "others" are other groups.
        let killed = {
            use std::os::unix::process::CommandExt as _;
            Command::new("/usr/bin/sandbox-exec")
                .arg("-p")
                .arg(&with_kill)
                .args(["/bin/kill", "-TERM", &target.id().to_string()])
                .process_group(0)
                .output()
                .unwrap()
        };
        std::thread::sleep(std::time::Duration::from_millis(200));
        let alive = target.try_wait().unwrap().is_none();
        let _ = target.kill();
        let _ = target.wait();
        assert!(
            !killed.status.success() && alive,
            "the profile let a signal out"
        );
        // The same from inside the target's own process group: the rule
        // refuses it too (`(deny signal)`, not `(target others)`). Both are
        // this test's processes, by their exact pids.
        let mut grouped = {
            use std::os::unix::process::CommandExt as _;
            Command::new("/bin/sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap()
        };
        let group = i32::try_from(grouped.id()).unwrap();
        let same_group = {
            use std::os::unix::process::CommandExt as _;
            Command::new("/usr/bin/sandbox-exec")
                .arg("-p")
                .arg(&with_kill)
                .args(["/bin/kill", "-TERM", &grouped.id().to_string()])
                .process_group(group)
                .output()
                .unwrap()
        };
        std::thread::sleep(std::time::Duration::from_millis(200));
        let grouped_alive = grouped.try_wait().unwrap().is_none();
        let _ = grouped.kill();
        let _ = grouped.wait();
        assert!(
            !same_group.status.success() && grouped_alive,
            "the profile let a signal out to its own process group"
        );
        assert!(profile.contains("(deny signal)\n(allow signal (target same-sandbox))\n"));
        assert!(!profile.contains("(target others)"));
        // The services that start or drive a program outside are not named.
        for name in [
            "com.apple.coreservices.launchservicesd",
            "com.apple.coreservices.appleevents",
            "com.apple.pasteboard.1",
            "com.apple.windowserver.active",
        ] {
            assert!(!profile.contains(name), "{name}");
        }
        assert!(profile.contains("(deny mach-lookup)\n"));
        assert!(profile.contains("(deny user-preference-write)\n"));
    }
}
