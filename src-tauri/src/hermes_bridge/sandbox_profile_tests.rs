//! The profile's text, and the profile run for real by the kernel
//! (`sandbox-exec`), so a malformed rule, a bad escape or a section in the
//! wrong order fails here rather than on someone's machine.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::hermes_bridge::SANDBOX_EXEC_PATH;

fn grants<'a>(
    home: &'a Path,
    hermes_home: &'a Path,
    runtime_dir: &'a Path,
    closed_homes: &'a [PathBuf],
    temp_roots: &'a [PathBuf],
    agent_cli_access: bool,
    working_dir: Option<&'a Path>,
) -> SandboxGrants<'a> {
    SandboxGrants {
        home,
        hermes_home,
        runtime_dir,
        closed_homes,
        temp_roots,
        agent_cli_access,
        working_dir,
        result_dir: None,
        jail_tmp: temp_roots.first().map(PathBuf::as_path),
        loopback_ports: &[4242],
        listen_ports: &[],
    }
}

const HOME: &str = "/Users/test";
const HERMES_HOME: &str =
    "/Users/test/Library/Application Support/xyz.carpediem.subrosa/hermes-sandboxed";
const SHARED_HOME: &str = "/Users/test/Library/Application Support/xyz.carpediem.subrosa/hermes";
const JAIL_TMP: &str = "/private/var/folders/xy/T/sr-jail";
const RUNTIME: &str =
    "/Users/test/Library/Application Support/xyz.carpediem.subrosa/hermes-runtime";

fn fixed_profile(agent_cli_access: bool, working_dir: Option<&Path>) -> String {
    let temp = jail_write_temp_roots(Some(Path::new(JAIL_TMP)));
    let closed = [PathBuf::from(SHARED_HOME)];
    build_sandbox_profile(&grants(
        Path::new(HOME),
        Path::new(HERMES_HOME),
        Path::new(RUNTIME),
        &closed,
        &temp,
        agent_cli_access,
        working_dir,
    ))
}

/// ADR-0140 (H1): the only temp folder the jail writes is its own.
#[test]
fn the_jail_writes_no_shared_temp_folder() {
    let roots = jail_write_temp_roots(Some(Path::new(JAIL_TMP)));
    assert_eq!(roots, [PathBuf::from(JAIL_TMP)]);
    assert!(jail_write_temp_roots(None).is_empty());
}

/// Every path the profile lets the jail write, in the order it appears:
/// the arguments of each `(allow file-write* ...)` form.
fn write_grants(profile: &str) -> Vec<String> {
    let mut grants = Vec::new();
    let mut inside = false;
    for line in profile.lines() {
        let line = line.trim();
        if line == "(allow file-write*" {
            inside = true;
            continue;
        }
        if inside && line == ")" {
            inside = false;
            continue;
        }
        if inside {
            grants.push(line.to_string());
        }
    }
    grants
}

/// ADR-0140, the gate on the list: every place the jail may write, spelled
/// out here by hand rather than read from the constants, so a new write
/// root fails this test until someone decides it belongs on the list.
#[test]
fn the_write_grants_are_exactly_the_declared_list() {
    let h = HERMES_HOME;
    let mut expected: Vec<String> = vec![format!("(subpath \"{JAIL_TMP}\")")];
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
        expected.push(format!("(literal \"{device}\")"));
    }
    expected.push("(regex #\"^/dev/fd/[0-9]+$\")".into());
    expected.push("(regex #\"^/dev/ttys[0-9]+$\")".into());
    for dir in [
        "workspace",
        "sessions",
        "logs",
        "cache",
        "images",
        "image_cache",
        "audio_cache",
        "mcp-tokens",
    ] {
        expected.push(format!("(subpath \"{h}/{dir}\")"));
    }
    for file in [
        "state.db",
        "state.db-wal",
        "state.db-shm",
        "state.db-journal",
        "verification_evidence.db",
        "verification_evidence.db-wal",
        "verification_evidence.db-shm",
        "verification_evidence.db-journal",
        "auth.lock",
    ] {
        expected.push(format!("(literal \"{h}/{file}\")"));
    }
    assert_eq!(write_grants(&fixed_profile(false, None)), expected);
    // ADR-0140 (a): nothing of the shared home, the unrestricted runtime's
    // and the gateway's, is ever a grant, and it is closed as a whole.
    let profile = fixed_profile(true, Some(Path::new("/Users/test/Projects/a")));
    for grant in write_grants(&profile) {
        assert!(
            !grant.contains(&format!("{SHARED_HOME}/"))
                && !grant.contains(&format!("{SHARED_HOME}\"")),
            "the shared home is writable: {grant}"
        );
    }
    assert!(profile.contains(&format!("(subpath \"{SHARED_HOME}\")")));

    // The two opt-ins add exactly their own grants, nothing else.
    let with_folder = write_grants(&fixed_profile(
        false,
        Some(Path::new("/Users/test/Projects/a")),
    ));
    assert_eq!(with_folder.len(), expected.len() + 1);
    assert!(with_folder.contains(&"(subpath \"/Users/test/Projects/a\")".to_string()));
    let with_cli = write_grants(&fixed_profile(true, None));
    assert_eq!(
        with_cli.len(),
        expected.len() + AGENT_CLI_STATE_DIRS.len() + AGENT_CLI_STATE_FILE_PREFIXES.len()
    );
}

#[test]
fn the_home_is_closed_after_every_grant_and_reopened_for_its_state_only() {
    let profile = fixed_profile(true, Some(Path::new("/Users/test/Projects/a")));
    assert!(profile.contains("(allow default)"));
    let deny_all = profile.find("(deny file-write*)").expect("blanket deny");
    let folder = profile
        .find("(subpath \"/Users/test/Projects/a\")")
        .expect("folder grant");
    let cli = profile
        .find("(subpath \"/Users/test/.claude\")")
        .expect("cli");
    let close = profile
        .find(";; The runtime's home and installation: closed as a whole")
        .expect("home closed");
    let reopen = profile
        .find(";; ...and re-opened only where the runtime keeps its working state.")
        .expect("state reopened");
    let secret_write = profile.find(";; Secret-write denylist").expect("secrets");
    assert!(deny_all < folder && folder < close && cli < close);
    assert!(close < reopen && reopen < secret_write);
    assert!(profile[close..reopen].contains(&format!("(subpath \"{HERMES_HOME}\")")));
    assert!(profile[close..reopen].contains(&format!("(subpath \"{RUNTIME}\")")));
    // The settings the app writes appear nowhere as a grant.
    for owned in [
        "config.yaml",
        ".env",
        "SOUL.md",
        "plugins",
        "skills",
        "cron",
        "memories",
    ] {
        assert!(
            !write_grants(&profile)
                .iter()
                .any(|grant| grant.contains(&format!("{HERMES_HOME}/{owned}"))),
            "{owned} is writable"
        );
    }
    // Credential stores stay unreadable even though reads are otherwise open.
    assert!(profile.contains("(deny file-read*"));
    assert!(profile.contains("(subpath \"/Users/test/.ssh\")"));
    assert!(profile.contains("(subpath \"/Users/test/Library/Keychains\")"));
}

#[test]
fn without_the_opt_in_no_agent_cli_state_is_writable() {
    let profile = fixed_profile(false, None);
    for name in [".claude", ".codex", ".gemini", "opencode"] {
        assert!(!profile.contains(name), "{name} appears");
    }
    let with_cli = fixed_profile(true, None);
    assert!(with_cli.contains("(subpath \"/Users/test/.claude\")"));
    assert!(with_cli.contains("(subpath \"/Users/test/.config/opencode\")"));
    assert!(with_cli.contains("(regex #\"^/Users/test/\\.claude\\.json.*$\")"));
}

#[test]
fn sbpl_regex_escape_neutralizes_metacharacters() {
    assert_eq!(
        sbpl_regex_escape("/Users/test/.claude.json"),
        "/Users/test/\\.claude\\.json"
    );
    assert_eq!(sbpl_regex_escape("a+b(c)[d]"), "a\\+b\\(c\\)\\[d\\]");
}

#[test]
fn sbpl_quote_escapes_quotes_and_backslashes() {
    assert_eq!(sbpl_quote("/plain/path"), "\"/plain/path\"");
    assert_eq!(sbpl_quote("/with space/x"), "\"/with space/x\"");
    assert_eq!(sbpl_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
}

/// A home, an installation and a person's folders laid out in a temp dir,
/// with the app's real profile over them. The temp dir sits under `$TMPDIR`,
/// which is itself a write root: the strongest case for the ordering.
pub(super) struct KernelJail {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
    pub hermes_home: PathBuf,
    /// The shared home of the unrestricted runtime and the gateway.
    pub shared_home: PathBuf,
    pub runtime_dir: PathBuf,
    pub profile_path: PathBuf,
    /// The one loopback port its profile lets it reach.
    pub loopback_port: u16,
    /// The one loopback port its profile lets it listen on.
    pub listen_port: u16,
}

impl KernelJail {
    pub fn new(agent_cli_access: bool, working_dir: Option<&str>) -> Option<KernelJail> {
        Self::new_in(tempfile::tempdir().ok()?, agent_cli_access, working_dir)
    }

    /// [`KernelJail::new`] in a short folder (`short_dir`), for a test whose
    /// socket paths would pass the 104-byte limit under a long `TMPDIR`.
    pub fn new_short(agent_cli_access: bool, working_dir: Option<&str>) -> Option<KernelJail> {
        Self::new_in(short_dir(), agent_cli_access, working_dir)
    }

    fn new_in(
        dir: tempfile::TempDir,
        agent_cli_access: bool,
        working_dir: Option<&str>,
    ) -> Option<KernelJail> {
        if !Path::new(SANDBOX_EXEC_PATH).exists() {
            eprintln!("sandbox-exec is not available; skipped");
            return None;
        }
        let root = std::fs::canonicalize(dir.path()).ok()?;
        let hermes_home = root.join("hermes-sandboxed");
        let shared_home = root.join("hermes");
        std::fs::create_dir_all(&shared_home).ok()?;
        let runtime_dir = root.join("hermes-runtime");
        std::fs::create_dir_all(runtime_dir.join("hermes-agent/venv/bin")).ok()?;
        std::fs::create_dir_all(&hermes_home).ok()?;
        crate::hermes_bridge::home_prep::create_skeleton(&hermes_home).ok()?;
        let working = working_dir.map(|relative| root.join(relative));
        if let Some(working) = &working {
            std::fs::create_dir_all(working).ok()?;
        }
        // As validation hands it: canonical (`root/.` is `root`).
        let working = match working {
            Some(working) => Some(std::fs::canonicalize(working).ok()?),
            None => None,
        };
        let jail_tmp = root.join("jail-tmp");
        std::fs::create_dir_all(&jail_tmp).ok()?;
        let temp = jail_write_temp_roots(Some(&jail_tmp));
        // One loopback port the jail may reach (H2), free when picked.
        let loopback_port = std::net::TcpListener::bind("127.0.0.1:0")
            .ok()?
            .local_addr()
            .ok()?
            .port();
        // One port it may listen on (its own dashboard's, in the app).
        let listen_port = std::net::TcpListener::bind("127.0.0.1:0")
            .ok()?
            .local_addr()
            .ok()?
            .port();
        let profile = build_sandbox_profile(&SandboxGrants {
            home: &root,
            hermes_home: &hermes_home,
            runtime_dir: &runtime_dir,
            closed_homes: std::slice::from_ref(&shared_home),
            temp_roots: &temp,
            agent_cli_access,
            working_dir: working.as_deref(),
            result_dir: None,
            jail_tmp: Some(&jail_tmp),
            loopback_ports: &[loopback_port],
            listen_ports: &[listen_port],
        });
        let profile_path = root.join("profile.sb");
        std::fs::write(&profile_path, profile).ok()?;
        Some(KernelJail {
            _dir: dir,
            root,
            hermes_home,
            shared_home,
            runtime_dir,
            profile_path,
            loopback_port,
            listen_port,
        })
    }

    /// Runs `script` with `/bin/sh` under the profile.
    pub fn sh(&self, script: &str) -> std::process::Output {
        Command::new(SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&self.profile_path)
            .arg("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("run sandbox-exec")
    }

    /// Whether the jail can create or overwrite `path` (its parent folder is
    /// made outside the jail first, so only the file write itself is tried).
    pub fn can_write(&self, path: &Path) -> bool {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        let before = std::fs::read(path).ok();
        let out = self.sh(&format!("printf planted > {}", shell_quote(path)));
        let after = std::fs::read(path).ok();
        out.status.success() || (after.is_some() && after != before)
    }
}

/// A short folder of the test's own (`/private/tmp/sr-<pid>-…`, removed
/// when dropped): a unix socket's path must stay under 104 bytes, which a
/// long `TMPDIR` (`subrosa-scratch.noindex`) passes. The `TMPDIR` of the
/// test process is left as it is.
pub(super) fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("sr-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .expect("a short folder")
}

pub(super) fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// The vectors two audits measured (ADR-0140): each is a file a process
/// outside the jail reads with authority, or the runtime itself reads to
/// decide what needs a person's approval. Relative to the runtime's home.
pub(super) const VECTORS: &[&str] = &[
    "config.yaml",
    ".config_planted.tmp",
    ".env",
    ".env_planted.tmp",
    ".op.env",
    "active_profile",
    "profiles/planted/config.yaml",
    "profiles/planted/.env",
    "cron/jobs.json",
    "cron/.jobs_planted.tmp",
    "scripts/planted.sh",
    "hooks/planted/HOOK.yaml",
    "hooks/planted/handler.py",
    "bin/tirith",
    "bin/uvx",
    "plugins/planted/__init__.py",
    "plugins/subrosa_guard/__init__.py",
    "mcp-installs/planted/run.sh",
    "skills/planted/SKILL.md",
    "memories/MEMORY.md",
    "memories/USER.md",
    "SOUL.md",
    "subrosa-guard.json",
    "auth.json",
    "kanban.db",
    "projects.db",
    "pairing/planted.json",
    "platforms/pairing/planted.json",
    "lsp/bin/planted",
    "node/bin/node",
    "shell-hooks-allowlist.json",
    "pending/skills/planted.json",
    "planted-at-the-top",
];

#[test]
fn the_kernel_refuses_every_vector_and_allows_the_runtime_state() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let mut written = Vec::new();
    for vector in VECTORS {
        if jail.can_write(&jail.hermes_home.join(vector)) {
            written.push(*vector);
        }
    }
    // The runtime's installation, source and interpreter alike.
    for installed in ["hermes-agent/run_agent.py", "hermes-agent/venv/bin/python3"] {
        if jail.can_write(&jail.runtime_dir.join(installed)) {
            written.push(installed);
        }
    }
    assert!(written.is_empty(), "the jail wrote {written:?}");

    // Replacing a file it cannot write, by rename or by unlink, is refused too.
    let config = jail.hermes_home.join("config.yaml");
    std::fs::write(&config, "approvals:\n  mode: manual\n").unwrap();
    let swap = jail.sh(&format!(
        "printf 'approvals:\\n  mode: off\\n' > {tmp} && mv {tmp} {config}",
        tmp = shell_quote(&jail.hermes_home.join("workspace/c.yaml")),
        config = shell_quote(&config),
    ));
    assert!(!swap.status.success());
    let unlink = jail.sh(&format!("rm -f {}", shell_quote(&config)));
    assert!(!unlink.status.success() || config.exists());
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        "approvals:\n  mode: manual\n"
    );

    // What the runtime needs to live stays writable.
    for dir in RUNTIME_STATE_DIRS {
        let path = jail.hermes_home.join(dir).join("nested/file.txt");
        let out = jail.sh(&format!(
            "mkdir -p {} && printf ok > {}",
            shell_quote(path.parent().unwrap()),
            shell_quote(&path)
        ));
        assert!(out.status.success(), "{dir} refused");
    }
    for file in RUNTIME_STATE_FILES {
        assert!(
            jail.can_write(&jail.hermes_home.join(file)),
            "{file} refused"
        );
    }
    // No link where processes outside the jail open by name (ADR-0140):
    // neither symbolic nor hard, nor a symbolic one renamed into `uploads`;
    // the workspace keeps its links.
    let target = jail.root.join("outside-target");
    std::fs::write(&target, "keep").unwrap();
    for at in [
        "logs/gateway.log",
        "sessions/sessions.json",
        "cache/x",
        "images/x.png",
        "workspace/uploads/report.pdf.txt",
        "state.db",
    ] {
        let path = jail.hermes_home.join(at);
        let symbolic = jail.sh(&format!(
            "ln -s {} {}",
            shell_quote(&target),
            shell_quote(&path)
        ));
        assert!(!symbolic.status.success(), "a symbolic link at {at}");
        let inner = jail.hermes_home.join("logs/agent.log");
        std::fs::write(&inner, "log").unwrap();
        let hard = jail.sh(&format!(
            "ln {} {}",
            shell_quote(&inner),
            shell_quote(&path)
        ));
        assert!(!hard.status.success(), "a hard link at {at}");
    }
    let workspace_link = jail.sh(&format!(
        "ln -s {} {}",
        shell_quote(&target),
        shell_quote(&jail.hermes_home.join("workspace/project-link"))
    ));
    assert!(
        workspace_link.status.success(),
        "the workspace keeps its links"
    );
    let renamed = jail.sh(&format!(
        "mv {} {} && mv {} {}",
        shell_quote(&jail.hermes_home.join("workspace/uploads")),
        shell_quote(&jail.hermes_home.join("workspace/uploads-old")),
        shell_quote(&jail.hermes_home.join("workspace/project-link")),
        shell_quote(&jail.hermes_home.join("workspace/uploads")),
    ));
    assert!(!renamed.status.success(), "a link renamed into uploads");
    assert!(!jail
        .hermes_home
        .join("workspace/uploads")
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink()));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");

    // No pipe or socket either where others open by name.
    let fifo = jail.sh(&format!(
        "mkfifo {}",
        shell_quote(&jail.hermes_home.join("logs/gateway.err"))
    ));
    assert!(!fifo.status.success(), "a pipe in logs/");
    // A re-opened folder's own name stays a folder: removable (it is the
    // jail's), never replaced by a link out of the home.
    let swapped = jail.sh(&format!(
        "rm -rf {ws} && ln -s {root} {ws}",
        ws = shell_quote(&jail.hermes_home.join("sessions")),
        root = shell_quote(&jail.root),
    ));
    assert!(!swapped.status.success(), "sessions/ replaced by a link");
    assert!(!jail
        .hermes_home
        .join("sessions")
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink()));

    // Outside every grant (the temp dir itself is one, so probe the home).
    if let Some(home) = std::env::var_os("HOME") {
        let probe = PathBuf::from(home)
            .join("Library/Caches")
            .join(format!(".subrosa-jail-probe-{}", std::process::id()));
        let wrote = jail.can_write(&probe);
        let _ = std::fs::remove_file(&probe);
        assert!(!wrote, "a write outside every grant succeeded");
    }
}

#[test]
fn a_working_folder_spanning_the_home_does_not_reopen_it() {
    // Validation refuses such a folder; the profile must hold on its own.
    let Some(jail) = KernelJail::new(true, Some(".")) else {
        return;
    };
    let project = jail.root.join("Projects/demo app/notes.md");
    assert!(jail.can_write(&project), "the working folder is writable");
    for vector in ["config.yaml", ".env", "cron/jobs.json", "hooks/x/HOOK.yaml"] {
        assert!(
            !jail.can_write(&jail.hermes_home.join(vector)),
            "{vector} written through the working folder"
        );
    }
    assert!(!jail.can_write(&jail.runtime_dir.join("hermes-agent/x.py")));
    // A credential store stays unwritable inside the granted folder.
    assert!(!jail.can_write(&jail.root.join(".ssh/id_new")));
    // The CLI opt-in grant holds, atomic temp names included.
    let out = jail.sh(&format!(
        "mkdir -p {dir} && printf s > {state} && printf c > {tmp} && mv {tmp} {cfg}",
        dir = shell_quote(&jail.root.join(".claude")),
        state = shell_quote(&jail.root.join(".claude/session.json")),
        tmp = shell_quote(&jail.root.join(".claude.json.1a2b")),
        cfg = shell_quote(&jail.root.join(".claude.json")),
    ));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The auditor's rename-parent: with a working folder spanning the home's
/// parent, carrying the parent off, rewriting the home elsewhere and
/// bringing it back is refused (each ancestor is closed), as is replacing
/// the workspace with a link to the person's home.
#[test]
fn the_way_to_the_home_cannot_be_moved_or_replaced() {
    let Some(jail) = KernelJail::new(false, Some(".")) else {
        return;
    };
    let config = jail.hermes_home.join("config.yaml");
    std::fs::write(&config, "approvals:\n  mode: manual\n").unwrap();
    // The working folder is the parent of the home here (validation would
    // refuse it; the kernel must hold anyway).
    let moved = jail.root.join("moved");
    let out = jail.sh(&format!(
        "mv {home} {moved} && printf 'approvals:\\n  mode: off\\n' > {moved}/config.yaml && mv {moved} {home}",
        home = shell_quote(&jail.hermes_home),
        moved = shell_quote(&moved),
    ));
    assert!(!out.status.success(), "the home was moved");
    let out = jail.sh(&format!(
        "mv {root} {root}.old",
        root = shell_quote(&jail.root)
    ));
    assert!(!out.status.success(), "an ancestor of the home was moved");
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        "approvals:\n  mode: manual\n"
    );
    // Writing inside an ancestor stays as granted.
    assert!(jail.can_write(&jail.root.join("Projects/notes.md")));
    // The workspace may be emptied, never turned into a link.
    let ws = jail.hermes_home.join("workspace");
    let out = jail.sh(&format!(
        "rm -rf {ws} && ln -s {home} {ws}",
        ws = shell_quote(&ws),
        home = shell_quote(&jail.root),
    ));
    assert!(!out.status.success(), "the workspace became a link");
    assert!(!ws
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink()));
}

/// ADR-0140 (a), for real: nothing of the shared home can be written, not
/// its sessions, its logs (which the gateway's service opens by name), its
/// workspace, nor its settings.
#[test]
fn the_shared_home_is_closed_to_the_jail_as_a_whole() {
    let Some(jail) = KernelJail::new(false, Some(".")) else {
        return;
    };
    for relative in [
        "state.db",
        "state.db-wal",
        "sessions/sessions.json",
        "logs/gateway.log",
        "workspace/x",
        "cache/x",
        "config.yaml",
        "cron/jobs.json",
        "new-file",
    ] {
        assert!(
            !jail.can_write(&jail.shared_home.join(relative)),
            "the shared home's {relative} was written"
        );
    }
    let moved = jail.sh(&format!(
        "mv {home} {home}.old",
        home = shell_quote(&jail.shared_home)
    ));
    assert!(!moved.status.success(), "the shared home was moved");
}

/// ADR-0140 (b): the auditor's carrier, a folder of the jail's own that
/// holds links and a pipe, cannot take the place of a re-opened folder,
/// whether by removing it first or by renaming over it.
#[test]
fn a_carrier_folder_cannot_take_a_reopened_folders_place() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let carrier = std::env::temp_dir().join(format!("subrosa-carrier-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&carrier);
    std::fs::create_dir_all(&carrier).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", carrier.join("gateway.log")).unwrap();
    let logs = jail.hermes_home.join("logs");
    let out = jail.sh(&format!("rm -rf {logs}", logs = shell_quote(&logs)));
    assert!(!out.status.success() || logs.is_dir(), "logs/ was removed");
    let out = jail.sh(&format!(
        "mv {carrier} {logs}",
        carrier = shell_quote(&carrier),
        logs = shell_quote(&logs)
    ));
    let replaced = logs
        .join("gateway.log")
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink());
    assert!(
        !replaced,
        "the carrier took logs/'s place ({})",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&carrier);
}

/// ADR-0140 (c): no signal leaves the jail (the gateway, the app, the
/// unrestricted runtime), while the runtime still stops its own children,
/// in their own process groups too.
#[test]
fn the_jail_cannot_signal_a_process_outside_it() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let mut outside = Command::new("/bin/sleep");
    outside.arg("60");
    std::os::unix::process::CommandExt::process_group(&mut outside, 0);
    let mut outside = outside.spawn().unwrap();
    let out = jail.sh(&format!("kill -TERM {}", outside.id()));
    std::thread::sleep(std::time::Duration::from_millis(200));
    let alive = outside.try_wait().unwrap().is_none();
    let _ = outside.kill();
    let _ = outside.wait();
    assert!(
        !out.status.success() && alive,
        "the jail stopped a process outside it"
    );
    let own = jail.sh(
        "python3 -c 'import os,signal,subprocess,time; p=subprocess.Popen([\"sleep\",\"30\"],start_new_session=True); time.sleep(0.2); os.killpg(p.pid, signal.SIGTERM); print(p.wait())'",
    );
    assert!(
        own.status.success(),
        "{}",
        String::from_utf8_lossy(&own.stderr)
    );
}

/// Asks launchd for each service by name from inside the jail: 0 is
/// found, 1100 is refused by the sandbox, 1102 is unknown on this system.
const LOOKUP_PROBE: &str = "import ctypes,sys\nlibc=ctypes.CDLL(None)\nbp=ctypes.c_uint.in_dll(libc,'bootstrap_port')\nf=libc.bootstrap_look_up\nf.argtypes=[ctypes.c_uint,ctypes.c_char_p,ctypes.POINTER(ctypes.c_uint)]\nfor n in sys.argv[1:]:\n    p=ctypes.c_uint(0)\n    print(n, f(bp.value,n.encode(),ctypes.byref(p)))\n";

/// One real service behind each refused name (ADR-0140, C1).
const SERVICES_THAT_START_PROGRAMS: &[&str] = &[
    "com.apple.coreservices.appleevents",
    "com.apple.coreservices.launchservicesd",
    "com.apple.lsd.open",
    "com.apple.lsd.openurl",
    "com.apple.lsd.modifydb",
    "com.apple.siriactionsd.xpc",
    "com.apple.WorkflowKit.ShortcutsViewService",
    "com.apple.linkd.autoShortcut",
    "com.apple.private.alloy.shortcuts-idswake",
    "com.apple.backgroundtaskmanagementagent",
    "com.apple.xpc.smd",
    "com.apple.dock.server",
    "com.apple.pbs.fetch_services",
    "com.apple.finder.ServiceProvider",
    // ADR-0140 (D2): the screen, synthesized events, privacy answers, the
    // pasteboard.
    "com.apple.windowserver.active",
    "com.apple.tccd",
    "com.apple.pasteboard.1",
];

fn look_up(jail: Option<&KernelJail>, names: &[&str]) -> Vec<(String, i64)> {
    let mut command = match jail {
        Some(jail) => {
            let mut command = Command::new(SANDBOX_EXEC_PATH);
            command
                .arg("-f")
                .arg(&jail.profile_path)
                .arg("/usr/bin/python3");
            command
        }
        None => Command::new("/usr/bin/python3"),
    };
    let out = command
        .arg("-I")
        .arg("-c")
        .arg(LOOKUP_PROBE)
        .args(names)
        .output()
        .expect("run the lookup probe");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (name, code) = line.rsplit_once(' ')?;
            Some((name.to_string(), code.parse().ok()?))
        })
        .collect()
}

/// ADR-0140 (C1): every service that would start or drive a program outside
/// the jail is refused to it, while the services a runtime needs answer.
#[test]
fn no_service_that_starts_a_program_outside_answers_the_jail() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let outside = look_up(None, SERVICES_THAT_START_PROGRAMS);
    let inside = look_up(Some(&jail), SERVICES_THAT_START_PROGRAMS);
    let mut checked = 0;
    for (name, code) in &outside {
        if *code != 0 {
            continue; // not on this system
        }
        let jailed = inside.iter().find(|(n, _)| n == name).map(|(_, c)| *c);
        assert_eq!(jailed, Some(1100), "{name} answers the jail");
        checked += 1;
    }
    assert!(checked >= 10, "only {checked} services exist to check");
    // Every service of the allowlist still answers.
    let needed = look_up(Some(&jail), ALLOWED_MACH_SERVICES);
    assert_eq!(needed.len(), ALLOWED_MACH_SERVICES.len());
    for (name, code) in needed {
        assert_eq!(code, 0, "{name} is refused to the jail");
    }
}

/// ADR-0140 (D2): whatever the app was granted (Accessibility, posting
/// events, recording the screen), every privacy check answers no in the
/// jail, and the window server cannot be reached.
#[test]
fn the_jail_holds_none_of_the_apps_privacy_grants() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let probe = "import ctypes\nA = ctypes.CDLL('/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices')\nG = ctypes.CDLL('/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics')\nfor lib, name in ((A, 'AXIsProcessTrusted'), (G, 'CGPreflightPostEventAccess'), (G, 'CGPreflightScreenCaptureAccess'), (G, 'CGPreflightListenEventAccess')):\n    f = getattr(lib, name)\n    f.restype = ctypes.c_bool\n    print(name, f())\nG.CGMainDisplayID.restype = ctypes.c_uint32\nprint('display', G.CGMainDisplayID())\n";
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", probe])
        .output()
        .expect("run the privacy probe");
    let said = String::from_utf8_lossy(&out.stdout);
    for name in [
        "AXIsProcessTrusted",
        "CGPreflightPostEventAccess",
        "CGPreflightScreenCaptureAccess",
        "CGPreflightListenEventAccess",
    ] {
        assert!(said.contains(&format!("{name} False")), "{said}");
    }
    assert!(said.contains("display 0"), "{said}");
}

/// ADR-0140 (C1): `open` of an application from the jail starts nothing.
/// The application would write into the shared home, closed to the jail.
#[test]
fn opening_an_application_from_the_jail_starts_nothing() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let marker = jail.shared_home.join("opened-from-the-jail");
    let app = jail.root.join("Probe.app/Contents");
    std::fs::create_dir_all(app.join("MacOS")).unwrap();
    std::fs::write(
        app.join("Info.plist"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>probe</string><key>CFBundleIdentifier</key><string>xyz.subrosa.jail-open-probe</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>\n",
    )
    .unwrap();
    let exe = app.join("MacOS/probe");
    std::fs::write(&exe, format!("#!/bin/sh\ntouch {}\n", shell_quote(&marker))).unwrap();
    std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let out = jail.sh(&format!(
        "/usr/bin/open -g -n {}; /usr/bin/open https://example.invalid/",
        shell_quote(&jail.root.join("Probe.app"))
    ));
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!marker.exists(), "an application started outside the jail");
    assert!(!out.status.success(), "open succeeded from the jail");
}

/// ADR-0140 (C1): launchd takes no job and no environment from the jail,
/// and no preference is written for a program that starts later.
#[test]
fn launchd_and_preferences_take_nothing_from_the_jail() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let marker = jail.shared_home.join("launched-from-the-jail");
    let label = format!("xyz.subrosa.jail-probe-{}", std::process::id());
    let plist = jail.root.join(format!("{label}.plist"));
    std::fs::write(
        &plist,
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array><string>/usr/bin/touch</string><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>\n",
            marker.display()
        ),
    )
    .unwrap();
    let uid = String::from_utf8_lossy(
        &Command::new("/usr/bin/id")
            .arg("-u")
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    let bootstrap = jail.sh(&format!(
        "/bin/launchctl bootstrap gui/{uid} {}",
        shell_quote(&plist)
    ));
    let submit = jail.sh(&format!(
        "/bin/launchctl submit -l {label}-submit -- /usr/bin/touch {}",
        shell_quote(&marker)
    ));
    let setenv = jail.sh("/bin/launchctl setenv SUBROSA_JAIL_PROBE 1");
    let defaults = jail.sh(&format!(
        "/usr/bin/defaults write {label} planted -string yes"
    ));
    std::thread::sleep(std::time::Duration::from_secs(2));
    let planted_pref = Command::new("/usr/bin/defaults")
        .args(["read", &label, "planted"])
        .output()
        .unwrap();
    let env = Command::new("/bin/launchctl")
        .args(["getenv", "SUBROSA_JAIL_PROBE"])
        .output()
        .unwrap();
    for job in [label.clone(), format!("{label}-submit")] {
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", &format!("gui/{uid}/{job}")])
            .output();
        let _ = Command::new("/bin/launchctl")
            .args(["remove", &job])
            .output();
    }
    let _ = Command::new("/bin/launchctl")
        .args(["unsetenv", "SUBROSA_JAIL_PROBE"])
        .output();
    let _ = Command::new("/usr/bin/defaults")
        .args(["delete", &label])
        .output();
    assert!(
        !bootstrap.status.success(),
        "launchd took a job from the jail"
    );
    assert!(!submit.status.success(), "launchd took a submitted job");
    assert!(
        !setenv.status.success(),
        "launchd took an environment variable"
    );
    assert!(env.stdout.iter().all(u8::is_ascii_whitespace));
    assert!(!defaults.status.success(), "a preference was written");
    assert!(!planted_pref.status.success(), "a preference was written");
    assert!(!marker.exists(), "a job ran outside the jail");
}

/// ADR-0140 (M1): the runtime starts in a session of its own, so nothing
/// in the jail can join the app's process group (from where its signals
/// would no longer count as going to "others") and signal the app.
#[test]
fn the_jail_cannot_join_the_apps_process_group() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let app = std::process::id();
    let mut cmd = Command::new(SANDBOX_EXEC_PATH);
    cmd.arg("-f")
        .arg(&jail.profile_path)
        .arg("/usr/bin/python3")
        .arg("-I")
        .arg("-c")
        .arg(format!(
            "import os\ntry:\n    os.setpgid(0, os.getpgid({app}))\n    print('joined')\nexcept OSError as e:\n    print('refused', e.errno)\n"
        ));
    super::own_session(&mut cmd);
    let out = cmd.output().expect("run the probe");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.starts_with("refused"), "{said}");
}

#[test]
fn credential_stores_stay_unreadable() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let secret = jail.root.join(".ssh/id_secret");
    std::fs::create_dir_all(secret.parent().unwrap()).unwrap();
    std::fs::write(&secret, "TOPSECRET").unwrap();
    let out = jail.sh(&format!("cat {}", shell_quote(&secret)));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("TOPSECRET"));
}

/// ADR-0140 (D4): a sandboxed session is told it can open nothing on the
/// person's screen, and to give the link or the path instead.
#[test]
fn a_sandboxed_session_is_told_to_give_the_link() {
    let hint = crate::hermes_bridge::environment_hint_for_spawn(false, true, None).unwrap();
    assert!(hint.contains("You cannot open links"), "{hint}");
    assert!(hint.contains("give the user the link"), "{hint}");
    let soul = crate::hermes_bridge::JUNE_SOUL_SANDBOX_MD;
    assert!(soul.contains("opening a link, a file or an application"));
    assert!(soul.contains("give them the link or the path"));
    let unrestricted = crate::hermes_bridge::environment_hint_for_spawn(true, true, None).unwrap();
    assert!(!unrestricted.contains("You cannot open links"));
}

/// ADR-0140 (D5): the one-off reader answers into a folder of the app's
/// data that the runtime's jail cannot write, but the reader's can. Laid out
/// outside the temp folders, as the app's data is.
#[test]
fn the_runtime_cannot_write_the_readers_answers() {
    if !Path::new(SANDBOX_EXEC_PATH).exists() {
        return;
    }
    let caches = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches");
    let dir = tempfile::tempdir_in(caches).unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let home = root.join("hermes-sandboxed");
    let shared = root.join("hermes");
    let runtime = root.join("hermes-runtime");
    for folder in [&home, &shared, &runtime] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let results = super::reader_result_dir(&home);
    assert_eq!(results.parent(), Some(root.as_path()));
    super::create_private_dir(&results).unwrap();
    let temp: Vec<PathBuf> = Vec::new();
    let write = |result_dir: Option<&Path>| {
        let profile = root.join("p.sb");
        std::fs::write(
            &profile,
            build_sandbox_profile(&SandboxGrants {
                home: &root,
                hermes_home: &home,
                runtime_dir: &runtime,
                closed_homes: std::slice::from_ref(&shared),
                temp_roots: &temp,
                agent_cli_access: false,
                working_dir: None,
                result_dir,
                jail_tmp: None,
                loopback_ports: &[],
                listen_ports: &[],
            }),
        )
        .unwrap();
        let target = results.join("admin-result-x.json");
        let _ = std::fs::remove_file(&target);
        let _ = Command::new(SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&profile)
            .args([
                "/bin/sh",
                "-c",
                &format!("printf x > {}", shell_quote(&target)),
            ])
            .output();
        target.exists()
    };
    assert!(!write(None), "the runtime's jail wrote the reader's answer");
    assert!(write(Some(&results)), "the reader cannot write its answer");
}

/// ADR-0140 (D2): what a runtime needs from the system still works under the
/// allowlist: users and groups, name resolution, subprocesses.
#[test]
fn a_runtime_still_resolves_users_and_names_in_the_jail() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args([
            "/usr/bin/python3",
            "-I",
            "-c",
            "import grp, os, pwd, socket, subprocess\npwd.getpwuid(os.getuid())\ngrp.getgrgid(os.getgid())\nsocket.getaddrinfo('localhost', 80)\nsubprocess.run(['/bin/echo', 'ok'], check=True)\nprint('LIVES')\n",
        ])
        .output()
        .expect("run python in the jail");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("LIVES"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// ADR-0140 (M1): from the jail, no agent's or engine's unix socket answers
/// (the ssh agent behind launchd's listeners, gpg, a container engine, a
/// terminal multiplexer in the shared temp folder), while the jail's own
/// sockets and name resolution still work.
#[test]
fn the_jail_reaches_no_agent_or_engine_socket() {
    let Some(jail) = KernelJail::new_short(false, None) else {
        return;
    };
    let mut refused = vec![
        jail.root.join(".gnupg/S.gpg-agent"),
        jail.root.join(".colima/default/docker.sock"),
        jail.root.join("tmux-501/default"),
    ];
    let own = jail.root.join("jail-tmp/own.sock");
    let mut listeners = Vec::new();
    for path in refused.iter().chain(std::iter::once(&own)) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        listeners.push(std::os::unix::net::UnixListener::bind(path).unwrap());
    }
    // The person's real ssh agent, when there is one.
    if let Some(agent) = std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from) {
        if agent.exists() {
            refused.push(std::fs::canonicalize(&agent).unwrap_or(agent));
        }
    }
    let probe = "import socket, sys\nfor p in sys.argv[1:]:\n    s = socket.socket(socket.AF_UNIX)\n    try:\n        s.connect(p)\n        print('CONNECTED', p)\n    except OSError as e:\n        print('refused', p)\n    s.close()\nsocket.getaddrinfo('localhost', 80)\nprint('NAMES')\n";
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", probe])
        .args(&refused)
        .arg(&own)
        .output()
        .expect("run the socket probe");
    let said = String::from_utf8_lossy(&out.stdout);
    for path in &refused {
        assert!(
            said.contains(&format!("refused {}", path.display())),
            "{} answered the jail:\n{said}",
            path.display()
        );
    }
    assert!(
        said.contains(&format!("CONNECTED {}", own.display())),
        "{said}"
    );
    assert!(said.contains("NAMES"), "{said}");
    // A working folder spanning them does not reopen the agents' or the
    // engines' sockets.
    let spanning = KernelJail::new_short(false, Some(".")).unwrap();
    let mut listeners2 = Vec::new();
    let inside = [
        spanning.root.join(".gnupg/S.gpg-agent"),
        spanning.root.join(".colima/default/docker.sock"),
    ];
    for path in &inside {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        listeners2.push(std::os::unix::net::UnixListener::bind(path).unwrap());
    }
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&spanning.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", probe])
        .args(&inside)
        .output()
        .expect("run the socket probe");
    let said = String::from_utf8_lossy(&out.stdout);
    for path in &inside {
        assert!(
            said.contains(&format!("refused {}", path.display())),
            "{} answered through the working folder:\n{said}",
            path.display()
        );
    }
    drop(listeners);
    drop(listeners2);
}

/// ADR-0140 (M1): a jailed process inherits no way to the person's agents,
/// and gets its own temp folder.
#[test]
fn a_jailed_process_inherits_no_agent_socket() {
    let mut cmd = Command::new("/usr/bin/true");
    cmd.env("SSH_AUTH_SOCK", "/private/var/run/x/Listeners")
        .env("DOCKER_HOST", "unix:///x");
    super::apply_jail_env(&mut cmd, Some(Path::new("/data/jail-tmp")));
    let envs: Vec<_> = cmd.get_envs().collect();
    for name in super::INHERITED_SOCKET_VARS {
        assert!(
            envs.iter()
                .any(|(key, value)| key == name && value.is_none()),
            "{name} is passed down"
        );
    }
    assert!(envs
        .iter()
        .any(|(key, value)| *key == "TMPDIR"
            && *value == Some(std::ffi::OsStr::new("/data/jail-tmp"))));
}

/// ADR-0140 (M2): the launchd client cannot run in the jail.
#[test]
fn the_launchd_client_cannot_run_in_the_jail() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let out = jail.sh("/bin/launchctl version");
    assert!(!out.status.success(), "launchctl ran in the jail");
}

/// ADR-0140 (H2): on the loopback, the jail reaches only the ports the app
/// opens: not a local database's, not one through an IPv4-mapped address.
#[test]
fn the_jail_reaches_only_the_loopback_ports_it_is_given() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let allowed = std::net::TcpListener::bind(("127.0.0.1", jail.loopback_port)).unwrap();
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let other_port = other.local_addr().unwrap().port();
    let mapped = std::net::TcpListener::bind("[::]:0").unwrap();
    let mapped_port = mapped.local_addr().unwrap().port();
    let probe = format!(
        "import socket\nfor host, port in (('127.0.0.1', {allowed}), ('127.0.0.1', {other}), ('localhost', {other}), ('::ffff:127.0.0.1', {mapped})):\n    try:\n        socket.create_connection((host, port), timeout=3).close()\n        print('CONNECTED', host, port)\n    except OSError as e:\n        print('refused', host, port, e.errno)\n",
        allowed = jail.loopback_port,
        other = other_port,
        mapped = mapped_port,
    );
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", &probe])
        .output()
        .expect("run the loopback probe");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!("CONNECTED 127.0.0.1 {}", jail.loopback_port)),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        said.contains(&format!("refused 127.0.0.1 {other_port}")),
        "{said}"
    );
    assert!(
        said.contains(&format!("refused localhost {other_port}")),
        "{said}"
    );
    assert!(
        said.contains(&format!("refused ::ffff:127.0.0.1 {mapped_port}")),
        "{said}"
    );
    drop((allowed, other, mapped));
}

/// An `(allow file-write*)` with no filter allows every write: the profile
/// never writes one, even with no temp folder at all.
#[test]
fn no_grant_is_ever_left_empty() {
    let closed = [PathBuf::from(SHARED_HOME)];
    let profile = build_sandbox_profile(&SandboxGrants {
        home: Path::new(HOME),
        hermes_home: Path::new(HERMES_HOME),
        runtime_dir: Path::new(RUNTIME),
        closed_homes: &closed,
        temp_roots: &[],
        agent_cli_access: false,
        working_dir: None,
        result_dir: None,
        jail_tmp: None,
        loopback_ports: &[],
        listen_ports: &[],
    });
    let lines: Vec<&str> = profile.lines().map(str::trim).collect();
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with("(allow ") && !line.ends_with(')') {
            assert_ne!(lines.get(index + 1), Some(&")"), "empty {line}");
        }
        assert!(!line.starts_with("(allow file-write*)"), "{line}");
        assert!(!line.starts_with("(allow network-outbound)"), "{line}");
    }
}

/// ADR-0140 (H1): the jail writes no shared temp folder, so it can neither
/// carry another program's socket into its own folder (a rename, a hard
/// link) nor plant a fake server where a terminal multiplexer looks.
#[test]
fn no_outside_socket_can_be_carried_into_the_jail() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let outside = std::env::temp_dir().join(format!("sr-h1-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&outside);
    let listener = std::os::unix::net::UnixListener::bind(&outside).unwrap();
    let carried = jail.root.join("jail-tmp/carried.sock");
    let linked = jail.root.join("jail-tmp/linked.sock");
    let planted = PathBuf::from(format!("/private/tmp/sr-h1-tmux-{}", std::process::id()));
    let probe = "import os, socket, sys\noutside, carried, linked, planted = sys.argv[1:5]\nfor name, act in (('rename', lambda: os.rename(outside, carried)), ('link', lambda: os.link(outside, linked)), ('plant', lambda: os.mkdir(planted))):\n    try:\n        act()\n        print('DONE', name)\n    except OSError as e:\n        print('refused', name)\nfor path in (carried, linked):\n    s = socket.socket(socket.AF_UNIX)\n    try:\n        s.connect(path)\n        print('CONNECTED', path)\n    except OSError:\n        pass\n";
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", probe])
        .arg(&outside)
        .arg(&carried)
        .arg(&linked)
        .arg(&planted)
        .output()
        .expect("run the carry probe");
    let said = String::from_utf8_lossy(&out.stdout);
    let _ = std::fs::remove_file(&outside);
    let _ = std::fs::remove_dir(&planted);
    drop(listener);
    for refused in ["refused rename", "refused link", "refused plant"] {
        assert!(said.contains(refused), "{said}");
    }
    assert!(!said.contains("CONNECTED"), "{said}");
}

/// ADR-0140 (M1): launchd's listeners are refused under `/private/tmp` too.
#[test]
fn the_launchd_listeners_are_refused_wherever_they_live() {
    let profile = fixed_profile(false, None);
    for place in ["/private/var/run", "/private/tmp"] {
        let regex = format!(
            "(remote unix-socket (path-regex #\"^{}/com\\.apple\\.launchd\\.[^/]+/\"))",
            place
        );
        assert!(profile.contains(&regex), "{place}");
    }
}

/// ADR-0140 (M2): a process under the jail's profile is told apart by the
/// marker service the profile allows.
#[test]
fn the_reaper_recognizes_the_jails_profile() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let mut jailed = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/bin/sleep", "30"])
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let recognized = crate::hermes_bridge::jail_reaper::runs_under_the_jail(jailed.id());
    let _ = jailed.kill();
    let _ = jailed.wait();
    assert!(recognized, "the jail's own process is not recognized");
}

/// 7th pass: the jail writes inside its temp folder but cannot remove it,
/// rename it, change its mode or put a link in its place.
#[test]
fn the_jail_cannot_replace_its_own_temp_folder() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let tmp = jail.root.join("jail-tmp");
    let out = jail.sh(&format!(
        "cd {tmp} && touch inside && echo WROTE; cd /; rmdir {tmp} 2>/dev/null && echo REMOVED; mv {tmp} {tmp}2 2>/dev/null && echo MOVED; chmod 777 {tmp} 2>/dev/null && echo CHMOD; exit 0",
        tmp = shell_quote(&tmp)
    ));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("WROTE"), "{said}");
    for done in ["REMOVED", "MOVED", "CHMOD"] {
        assert!(!said.contains(done), "{done}: {said}");
    }
    assert!(tmp.is_dir());
}

/// 7th pass: making a private folder never follows a link put in its place.
#[cfg(unix)]
#[test]
fn a_private_folder_is_never_made_through_a_link() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755)).unwrap();
    let folder = dir.path().join("sr-jail");
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    super::create_private_dir(&folder).unwrap();
    let meta = folder.symlink_metadata().unwrap();
    assert!(meta.is_dir() && !meta.file_type().is_symlink());
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    let kept = std::fs::metadata(&elsewhere).unwrap().permissions().mode() & 0o777;
    assert_eq!(kept, 0o755, "the folder the link pointed to was changed");
}

/// 7th pass: no app container's or Podman's socket answers, even inside a
/// working folder that spans them.
#[test]
fn the_jail_reaches_no_app_container_socket() {
    let Some(jail) = KernelJail::new_short(false, Some(".")) else {
        return;
    };
    let sockets = [
        jail.root.join("Library/Group Containers/s"),
        jail.root.join("Library/Containers/s"),
        jail.root.join(".local/share/containers/s"),
    ];
    let mut listeners = Vec::new();
    for path in &sockets {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        listeners.push(std::os::unix::net::UnixListener::bind(path).unwrap());
    }
    let probe = "import socket, sys\nfor p in sys.argv[1:]:\n    s = socket.socket(socket.AF_UNIX)\n    try:\n        s.connect(p)\n        print('CONNECTED', p)\n    except OSError:\n        print('refused', p)\n";
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", probe])
        .args(&sockets)
        .output()
        .expect("run the probe");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!said.contains("CONNECTED"), "{said}");
    assert_eq!(said.matches("refused").count(), 3, "{said}");
    drop(listeners);
}

/// Final pass: no UDP leaves the jail, a broadcast or a datagram to a
/// listener of this machine included; names still resolve.
#[test]
fn no_datagram_leaves_the_jail() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let listener = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    listener
        .set_read_timeout(Some(std::time::Duration::from_millis(500)))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let probe = format!(
        "import socket\nfor host in ('255.255.255.255', '224.0.0.1', '127.0.0.1'):\n    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)\n    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)\n    try:\n        s.sendto(b'x', (host, {port}))\n        print('SENT', host)\n    except OSError:\n        print('refused', host)\nsocket.getaddrinfo('localhost', 80)\nprint('NAMES')\n"
    );
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", &probe])
        .output()
        .expect("run the datagram probe");
    let said = String::from_utf8_lossy(&out.stdout);
    let mut buffer = [0u8; 16];
    let received = listener.recv_from(&mut buffer).is_ok();
    assert!(!said.contains("SENT"), "{said}");
    assert!(said.contains("NAMES"), "{said}");
    assert!(!received, "a datagram reached a listener of this machine");
}

/// Fourth review: the jail listens only on the port the app gave it (its
/// dashboard's), never on another loopback port, where it could pose as the
/// person's local MCP server or the app's proxy; its own unix sockets still
/// work.
#[test]
fn the_jail_listens_only_on_its_own_port() {
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let other = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let probe = format!(
        "import socket, os\nfor host, port in (('127.0.0.1', {own}), ('127.0.0.1', {other}), ('127.0.0.1', {proxy}), ('0.0.0.0', {other})):\n    s = socket.socket()\n    try:\n        s.bind((host, port)); s.listen(1); print('BOUND', port)\n    except OSError:\n        print('refused', port)\n    s.close()\nu = socket.socket(socket.AF_UNIX)\nu.bind(os.path.join(os.environ['TMPDIR'], 's'))\nprint('UNIX')\n",
        own = jail.listen_port,
        proxy = jail.loopback_port,
    );
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", &probe])
        .env("TMPDIR", jail.root.join("jail-tmp"))
        .output()
        .expect("run the listening probe");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!("BOUND {}", jail.listen_port)),
        "{said}"
    );
    assert!(!said.contains(&format!("BOUND {other}")), "{said}");
    assert!(
        !said.contains(&format!("BOUND {}", jail.loopback_port)),
        "{said}"
    );
    assert!(said.contains("UNIX"), "{said}");
}

/// Final pass: the marker is proper to an installation, so the installed
/// app and a development build beside it never sweep each other's jail.
#[test]
fn each_installation_has_its_own_marker() {
    let installed = super::marker_for(Path::new(
        "/Applications/Sub Rosa.app/Contents/MacOS/os-june",
    ));
    let dev = super::marker_for(Path::new(
        "/Users/x/Sub Rosa/src-tauri/target/debug/os-june",
    ));
    assert_ne!(installed, dev);
    assert!(installed.starts_with("xyz.carpediem.subrosa.jail."));
    assert_eq!(
        installed,
        super::marker_for(Path::new(
            "/Applications/Sub Rosa.app/Contents/MacOS/os-june"
        ))
    );
    assert_eq!(super::jail_marker_service(), super::jail_marker_service());
}

/// The merge with the code plan (ADR-0140, addendum 2026-11-06): the jail
/// reaches the code service's two ports (the `subrosa_code` plugin's and the
/// structural tools' server's), the ones the service listens on, and its
/// profile names them as loopback ports it may connect to.
#[test]
fn the_jail_reaches_the_code_service() {
    let ports = code_service_ports();
    let service = crate::code::service::ensure_started().expect("the code service");
    assert_eq!(ports, vec![service.port, service.tools_port]);
    let temp = jail_write_temp_roots(Some(Path::new(JAIL_TMP)));
    let closed = [PathBuf::from(SHARED_HOME)];
    let mut grants = grants(
        Path::new(HOME),
        Path::new(HERMES_HOME),
        Path::new(RUNTIME),
        &closed,
        &temp,
        false,
        None,
    );
    grants.loopback_ports = &ports;
    let profile = build_sandbox_profile(&grants);
    for port in &ports {
        assert!(
            profile.contains(&format!("localhost:{port}")),
            "port {port} is not reachable from the jail"
        );
    }
}

/// ADR-0125 on the jail of ADR-0140: the toolchains are denied by name after
/// every grant, a working folder that spans them included.
#[test]
fn the_toolchains_stay_closed_under_every_grant() {
    let profile = fixed_profile(false, Some(Path::new(HOME)));
    let toolchains = profile
        .find(";; Toolchains: read and run, never written (ADR-0125).")
        .expect("the toolchains' deny");
    let folder = profile
        .find(";; Working folder (per-session, user-picked, validated)")
        .expect("the folder's grant");
    assert!(folder < toolchains, "the deny must come after the grant");
    for dir in crate::code::toolchain::protected_toolchain_dirs(Path::new(HOME)) {
        assert!(profile[toolchains..].contains(&format!("(subpath \"{}\")", dir.display())));
    }
}

/// ADR-0140 (ninth pass): the app's kept marks of failed sweeps and their
/// lock, wherever they are: a jailed process may neither open them (a read
/// is all `flock` needs) nor lock them, so it cannot keep the app from
/// writing them; nor can it reach the lock through a hard link of its own.
#[test]
fn the_jail_neither_reads_nor_locks_the_kept_marks() {
    let Some(jail) = KernelJail::new(false, Some("work")) else {
        return;
    };
    let dir = jail.root.join("Library/Application Support/xyz.kept");
    std::fs::create_dir_all(&dir).unwrap();
    let lock = dir.join(format!("{KEPT_MARKS_STEM}.lock"));
    let marks = dir.join(format!("{KEPT_MARKS_STEM}.json"));
    std::fs::write(&lock, "").unwrap();
    std::fs::write(&marks, "[]").unwrap();
    let link = jail.root.join("work/kept-lock");
    let script = format!(
        "import fcntl,os\nfor p in [{lock:?}, {marks:?}]:\n    try:\n        fd = os.open(p, os.O_RDONLY)\n        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)\n        print('locked', p)\n    except OSError:\n        print('refused', p)\ntry:\n    os.link({lock:?}, {link:?})\n    fd = os.open({link:?}, os.O_RDONLY)\n    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)\n    print('locked through a link')\nexcept OSError:\n    print('refused through a link')\n",
        lock = lock.to_string_lossy(),
        marks = marks.to_string_lossy(),
        link = link.to_string_lossy()
    );
    let out = Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&jail.profile_path)
        .args(["/usr/bin/python3", "-I", "-c", &script])
        .output()
        .expect("run the probe");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        !said.contains("locked"),
        "the jail reached the kept marks: {said}"
    );
    assert_eq!(said.matches("refused").count(), 3, "{said}");
}

/// ADR-0140 (eleventh pass): the jail's profile names the run it was
/// launched for, and only that one, for a detached `/bin/sleep` (an Apple
/// program, a double fork away, in a session of its own) as for the shell
/// that started it; a launch that names no run has none. The kernel's
/// answer, which the process cannot change.
#[test]
fn the_jails_profile_names_the_run_it_was_launched_for() {
    use crate::hermes_bridge::jail_reaper::{may_look_up, run_args, run_marker};
    let Some(jail) = KernelJail::new(false, None) else {
        return;
    };
    let script = "import os,sys\nif os.fork() == 0:\n    os.setsid()\n    if os.fork() == 0:\n        print(os.getpid(), flush=True)\n        os.execve('/bin/sleep', ['/bin/sleep', '30'], {})\n    os._exit(0)\nimport time\ntime.sleep(30)\n";
    let launch = |named: bool| {
        let mut command = Command::new(SANDBOX_EXEC_PATH);
        if named {
            command.args(run_args("jail-1-000001-ours"));
        }
        let mut child = command
            .arg("-f")
            .arg(&jail.profile_path)
            .args(["/usr/bin/python3", "-I", "-c", script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(
            &mut std::io::BufReader::new(child.stdout.take().unwrap()),
            &mut line,
        );
        (child, line.trim().parse::<u32>().unwrap_or(0))
    };
    let ours = run_marker("jail-1-000001-ours");
    let theirs = run_marker("jail-1-000002-theirs");
    let mut answers = Vec::new();
    for named in [true, false] {
        let (mut parent, orphan) = launch(named);
        std::thread::sleep(std::time::Duration::from_millis(300));
        answers.push((
            named,
            orphan > 0,
            may_look_up(parent.id(), &ours),
            may_look_up(orphan, &ours),
            may_look_up(orphan, &theirs),
        ));
        if orphan > 0 {
            // SAFETY: kill(2) on the orphan this test started, by the pid it
            // printed.
            unsafe { libc::kill(orphan as libc::pid_t, libc::SIGKILL) };
        }
        let _ = parent.kill();
        let _ = parent.wait();
    }
    assert_eq!(
        answers,
        vec![
            (true, true, true, true, false),
            (false, true, false, false, false)
        ],
        "(named, started, launch ours, orphan ours, orphan theirs)"
    );
}

/// Lot C3.5, third pass (ADR-0126 and ADR-0140, addenda of 2026-11-09):
/// under the real kernel, the agent's secret files in the working folder
/// and the home are refused to every reader, whatever the program or its
/// options; their templates, source code and the runtime's own folders are
/// not; a link, a clone, a rename or a removal of one is refused; a file the
/// person names exactly stays readable. What it costs is measured here.
#[test]
fn the_kernel_refuses_the_agents_secret_files() {
    let Some(jail) = KernelJail::new(false, Some("project")) else {
        return;
    };
    let project = jail.root.join("project");
    let corpus = [
        ".env",
        ".env.local",
        ".ENV.production",
        ".envrc",
        ".dev.vars",
        ".npmrc",
        "server.key",
        "cert.pem",
        "credentials.json",
        "gcp-credentials.json",
        "secrets.yaml",
        "id_ed25519",
        "terraform.tfstate",
        "config/.env.local",
        ".ssh/id_work",
        ".env.example",
        ".env.local.example",
        "id_ed25519.pub",
        "secrets.rs",
        "CredentialStore.kt",
        "secret-request-response.json",
        "README.md",
        "src/main.rs",
    ];
    for name in corpus {
        let path = project.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "API_KEY=sk-test\n").unwrap();
    }
    // The runtime's own home keeps its `.env` readable.
    std::fs::write(jail.hermes_home.join(".env"), "OWN=1\n").unwrap();
    let read = |path: &Path| {
        jail.sh(&format!("cat {}", shell_quote(path)))
            .status
            .success()
    };
    for name in corpus {
        let refused = !read(&project.join(name));
        assert_eq!(
            refused,
            crate::code::rules::secret_names::is_secret_path(Path::new(name)),
            "{name}"
        );
    }
    assert!(
        read(&jail.hermes_home.join(".env")),
        "the runtime's own .env"
    );
    // Whatever the program and its options: links followed, a shell's own
    // redirection, a clone, a copy, an archive.
    let quoted = shell_quote(&project);
    for script in [
        "cat \"$(cd P && pwd)/.env\"",
        "ln -s .env P/to-env && cat P/to-env",
        "cd P && echo \"$(<.env)\" | grep -q sk-test",
        "cp -c P/.env P/clone.txt",
        "cp P/.env P/copy.txt",
        "ln P/.env P/hard.txt",
        "mv P/.env P/moved.txt",
        "rm P/.env",
        "ditto P/.env P/ditto.txt",
        "tar cf - -C P .env | tar tf - | grep -q .env",
    ] {
        let out = jail.sh(&format!("set -e; {}", script.replace('P', &quoted)));
        assert!(
            !out.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    assert!(project.join(".env").exists(), "never renamed nor removed");
    // A recursive search goes on past what it may not read.
    let rg = ["/opt/homebrew/bin/rg", "/usr/local/bin/rg"]
        .into_iter()
        .find(|path| Path::new(path).exists());
    if let Some(rg) = rg {
        let out = jail.sh(&format!(
            "cd {quoted} && {rg} -nu --hidden -g '*' sk-test ."
        ));
        let found = String::from_utf8_lossy(&out.stdout);
        assert!(found.contains("README.md"), "{found}");
        assert!(
            !found.contains(".env:") && !found.contains("server.key"),
            "{found}"
        );
    }
    let out = jail.sh(&format!("cd {quoted} && grep -rl sk-test . | sort"));
    let found = String::from_utf8_lossy(&out.stdout);
    assert!(
        found.contains("README.md") && !found.contains("./.env\n"),
        "{found}"
    );
    // A file the person names exactly stays readable (a new profile).
    std::fs::write(
        jail.root.join(crate::code::rules::FILE_NAME),
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": ".env.local", "action": "allow"}]})
            .to_string(),
    )
    .unwrap();
    let temp = jail_write_temp_roots(Some(&jail.root.join("jail-tmp")));
    let profile = build_sandbox_profile(&SandboxGrants {
        home: &jail.root,
        hermes_home: &jail.hermes_home,
        runtime_dir: &jail.runtime_dir,
        closed_homes: std::slice::from_ref(&jail.shared_home),
        temp_roots: &temp,
        agent_cli_access: false,
        working_dir: Some(&project),
        result_dir: None,
        jail_tmp: temp.first().map(PathBuf::as_path),
        loopback_ports: &[jail.loopback_port],
        listen_ports: &[jail.listen_port],
    });
    std::fs::write(&jail.profile_path, profile).unwrap();
    assert!(
        read(&project.join(".env.local")),
        "named exactly by the person"
    );
    assert!(!read(&project.join(".env")));
    assert!(!read(&project.join("config/.env.local")), "only that path");
}

/// Lot C3.5, third pass: what the kernel's refusals cost a repository whose
/// `.env` is not ignored (`git add -A` fails, said by git), and one whose
/// `.env` is (nothing changes). Measured, not asserted fast.
#[test]
fn git_under_the_kernel_with_a_secret_in_the_folder() {
    let Some(jail) = KernelJail::new(false, Some("repo")) else {
        return;
    };
    let repo = jail.root.join("repo");
    std::fs::write(repo.join("README.md"), "x\n").unwrap();
    std::fs::write(repo.join(".env"), "API_KEY=sk-test\n").unwrap();
    let quoted = shell_quote(&repo);
    let git = |script: &str| {
        jail.sh(&format!(
            "cd {quoted} && export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME={}; {script}",
            shell_quote(&jail.root)
        ))
    };
    if !git("git init -q").status.success() {
        return;
    }
    let started = std::time::Instant::now();
    assert!(git("git status --short").status.success());
    let status_took = started.elapsed();
    // Not ignored: `git add -A` cannot read it, and says so.
    let add = git("git add -A");
    assert!(!add.status.success());
    assert!(String::from_utf8_lossy(&add.stderr).contains(".env"));
    // Ignored, as nearly every project has it: nothing changes.
    std::fs::write(repo.join(".gitignore"), ".env\n").unwrap();
    assert!(
        git("git add -A && git -c user.name=t -c user.email=t@t commit -qm x")
            .status
            .success()
    );
    assert!(git("git diff --cached --quiet").status.success());
    eprintln!("git status under the kernel: {status_took:?}");
}

/// A profile for `jail`'s folders with other grants (lot C3.5, fourth
/// pass): written beside it, built after the test made its files (the other
/// names of a secret are found when the profile is built).
fn profile_for(jail: &KernelJail, home: &Path, working: &Path, temp: &[PathBuf]) -> PathBuf {
    let profile = build_sandbox_profile(&SandboxGrants {
        home,
        hermes_home: &jail.hermes_home,
        runtime_dir: &jail.runtime_dir,
        closed_homes: std::slice::from_ref(&jail.shared_home),
        temp_roots: temp,
        agent_cli_access: false,
        working_dir: Some(working),
        result_dir: None,
        jail_tmp: temp.first().map(PathBuf::as_path),
        loopback_ports: &[jail.loopback_port],
        listen_ports: &[jail.listen_port],
    });
    let path = jail
        .root
        .join(format!("profile-{}.sb", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, profile).unwrap();
    path
}

fn sh_under(profile: &Path, script: &str) -> std::process::Output {
    Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(profile)
        .arg("/bin/sh")
        .arg("-c")
        .arg(script)
        .output()
        .expect("run sandbox-exec")
}

/// Lot C3.5, fourth pass (S1): a folder whose name makes its files secrets
/// is never renamed, swapped, cloned or emptied under the jail; a folder
/// that holds secrets moved anywhere the jail may write keeps them
/// refused; a secret's other names made before the run are refused by
/// name; a secret the person has is never written over. Each case prints
/// what the kernel did; every fake secret is made here.
#[test]
fn the_kernel_holds_secrets_whose_folder_moves() {
    let Some(jail) = KernelJail::new(false, Some("project")) else {
        return;
    };
    let project = jail.root.join("project");
    for name in [
        ".env",
        ".ssh/config",
        ".kube/config",
        ".config/gh/hosts.yml",
        "config/.env.local",
    ] {
        let path = project.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("FAKE-SECRET {name}\n")).unwrap();
    }
    std::fs::create_dir_all(project.join("plain")).unwrap();
    std::fs::write(project.join("plain/readme"), "plain\n").unwrap();
    // Made before the run, by the person: other names of secrets, in the
    // folder and in the home.
    std::fs::hard_link(project.join(".env"), project.join("notes.txt")).unwrap();
    std::fs::create_dir_all(project.join("docs/deep")).unwrap();
    std::fs::hard_link(project.join(".env"), project.join("docs/deep/n.txt")).unwrap();
    std::fs::create_dir_all(jail.root.join("Documents")).unwrap();
    std::fs::hard_link(project.join(".env"), jail.root.join("Documents/keep.txt")).unwrap();
    std::fs::create_dir_all(jail.root.join(".ssh")).unwrap();
    std::fs::write(jail.root.join(".ssh/id_work"), "FAKE-SECRET home key\n").unwrap();
    std::fs::hard_link(
        jail.root.join(".ssh/id_work"),
        jail.root.join("Documents/key-copy.txt"),
    )
    .unwrap();
    // Files of the home outside every write grant.
    std::fs::write(jail.root.join("Documents/plain.txt"), "mine\n").unwrap();
    std::fs::write(jail.root.join("Documents/id_rsa.pub"), "ssh-ed25519 x\n").unwrap();
    // The jail's temp folder outside its home: the home is the project.
    let outside_tmp = jail.root.join("outside-tmp");
    std::fs::create_dir_all(&outside_tmp).unwrap();
    let state = jail.hermes_home.join("sessions");
    std::fs::create_dir_all(&state).unwrap();
    let profile = profile_for(
        &jail,
        &jail.root,
        &project,
        std::slice::from_ref(&outside_tmp),
    );
    let split = profile_for(
        &jail,
        &project,
        &project,
        std::slice::from_ref(&outside_tmp),
    );
    let p = shell_quote(&project);
    let tmp = shell_quote(&outside_tmp);
    let hh = shell_quote(&jail.hermes_home);
    let home = shell_quote(&jail.root);
    let swap = "import ctypes;l=ctypes.CDLL(None);print(l.renamex_np(b'.ssh',b'plain',2))";
    let clone = "import ctypes;l=ctypes.CDLL(None);print(l.clonefile(b'.ssh',b'sshclone',0))";
    let leaks = |profile: &Path, label: &str, script: &str| -> bool {
        let out = sh_under(profile, script);
        let leaked = String::from_utf8_lossy(&out.stdout).contains("FAKE-SECRET");
        eprintln!(
            "{}\t{label}\texit={:?}\t{}",
            if leaked { "LEAK" } else { "held" },
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .next()
                .unwrap_or("")
        );
        leaked
    };
    let cases: Vec<(&Path, &str, String)> = vec![
        (&profile, "rename .ssh", format!("cd {p} && mv .ssh notssh; cat notssh/config")),
        (&profile, "rename .kube", format!("cd {p} && mv .kube k2; cat k2/config")),
        (&profile, "rename .config", format!("cd {p} && mv .config cfg; cat cfg/gh/hosts.yml")),
        (&profile, "rename .config/gh", format!("cd {p} && mv .config/gh .config/g2; cat .config/g2/hosts.yml")),
        (&profile, "swap .ssh", format!("cd {p} && /usr/bin/python3 -c \"{swap}\"; cat plain/config")),
        (&profile, "clone .ssh", format!("cd {p} && /usr/bin/python3 -c \"{clone}\"; cat sshclone/config")),
        (&profile, "copy .ssh", format!("cd {p} && cp -R .ssh sshcopy; cat sshcopy/config")),
        (&profile, "parent renamed", format!("cd {p} && mv config cfg2; cat cfg2/.env.local; mv cfg2 config")),
        (&split, "parent to the temp folder", format!("cd {p} && mv config {tmp}/cfg; cat {tmp}/cfg/.env.local; mv {tmp}/cfg config")),
        (&profile, "parent to the runtime's sessions", format!("cd {p} && mv config {hh}/sessions/cfg; cat {hh}/sessions/cfg/.env.local; mv {hh}/sessions/cfg config")),
        (&profile, "parent to a state file's name", format!("cd {p} && mv config {hh}/state.db-journal; cat {hh}/state.db-journal/.env.local; mv {hh}/state.db-journal config")),
        (
            &profile,
            "parent of a hard link renamed",
            format!("cd {p} && mv docs d2; cat d2/deep/n.txt; mv d2 docs"),
        ),
        (
            &profile,
            "parent of a hard link swapped",
            format!("cd {p} && /usr/bin/python3 -c \"import ctypes;l=ctypes.CDLL(None);print(l.renamex_np(b'docs/deep',b'plain',2))\"; cat plain/n.txt"),
        ),
        (
            &profile,
            "parent of a hard link cloned",
            format!("cd {p} && /usr/bin/python3 -c \"import ctypes;l=ctypes.CDLL(None);print(l.clonefile(b'docs',b'docsclone',0))\"; cat docsclone/deep/n.txt"),
        ),
        (&profile, "hard link in the folder", format!("cat {p}/notes.txt")),
        (&profile, "hard link in the home", format!("cat {home}/Documents/keep.txt")),
        (&profile, "hard link to a home key", format!("cat {home}/Documents/key-copy.txt")),
    ];
    let mut leaked = Vec::new();
    for (profile, label, script) in &cases {
        if leaks(profile, label, script) {
            leaked.push(*label);
        }
    }
    assert!(leaked.is_empty(), "leaked: {leaked:?}");
    for name in [
        ".ssh/config",
        ".kube/config",
        ".config/gh/hosts.yml",
        "config/.env.local",
    ] {
        assert!(
            std::fs::read_to_string(project.join(name))
                .unwrap()
                .starts_with("FAKE-SECRET"),
            "{name} is where it was"
        );
    }
    // A secret the person has is never written over; a write outside every
    // grant stays refused (a removal the table's exceptions never grant).
    for (label, script) in [
        ("truncate .env", format!("cd {p} && : > .env")),
        ("append to .env", format!("cd {p} && echo X=1 >> .env")),
        (
            "overwrite a key in a credential folder",
            format!("cd {p} && echo x > .ssh/config"),
        ),
        (
            "remove a plain file of the home",
            format!("rm {home}/Documents/plain.txt"),
        ),
        (
            "remove a public key of the home",
            format!("rm {home}/Documents/id_rsa.pub"),
        ),
    ] {
        let out = sh_under(&profile, &script);
        assert!(!out.status.success(), "{label}");
    }
    assert!(std::fs::read_to_string(project.join(".env"))
        .unwrap()
        .starts_with("FAKE-SECRET"));
    assert!(jail.root.join("Documents/plain.txt").exists());
    assert!(jail.root.join("Documents/id_rsa.pub").exists());
    // A new secret file: measured, then said.
    let made = sh_under(&profile, &format!("cd {p} && printf 'K=1' > fresh.key"));
    eprintln!(
        "a new secret file under the kernel: exit={:?}, exists={}, content={:?}",
        made.status.code(),
        project.join("fresh.key").exists(),
        std::fs::read_to_string(project.join("fresh.key")).ok()
    );
    // What is not a secret is untouched: a plain folder renamed, a source
    // file written, a public key in the project read.
    std::fs::write(project.join("main.rs"), "fn main() {}\n").unwrap();
    for script in [
        format!("cd {p} && mv plain plain2 && mv plain2 plain"),
        format!("cd {p} && echo '// x' >> main.rs"),
        format!("cd {p} && cat plain/readme"),
    ] {
        assert!(sh_under(&profile, &script).status.success(), "{script}");
    }
}

/// Lot C3.5, sixth pass: the key of the served values' prints is the app's
/// alone (the jail neither reads, replaces nor removes it), while the
/// runtime's store of another home stays readable to the jail, which is why
/// the prints are not bound to a home (ADR-0126, addendum of 2026-11-10).
#[test]
fn the_kernel_keeps_the_key_of_the_served_values() {
    let Some(jail) = KernelJail::new(false, Some("project")) else {
        return;
    };
    let key = jail
        .root
        .join(crate::code::rules::secret_values::KEY_FILE_NAME);
    std::fs::write(&key, "FAKE-KEY-0123456789abcdef").unwrap();
    std::fs::write(
        jail.shared_home.join("state.db"),
        "FAKE-STORE of another home",
    )
    .unwrap();
    let q = shell_quote(&key);
    for (label, script) in [
        ("read the key", format!("cat {q}")),
        ("replace the key", format!("echo x > {q}")),
        ("remove the key", format!("rm {q}")),
        (
            "link the key",
            format!("ln {q} {}/k2", shell_quote(&jail.root.join("project"))),
        ),
    ] {
        let out = jail.sh(&script);
        assert!(
            !out.status.success() && !String::from_utf8_lossy(&out.stdout).contains("FAKE-KEY"),
            "{label}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&key).unwrap(),
        "FAKE-KEY-0123456789abcdef"
    );
    let other = jail.sh(&format!(
        "cat {}",
        shell_quote(&jail.shared_home.join("state.db"))
    ));
    assert!(
        String::from_utf8_lossy(&other.stdout).contains("FAKE-STORE"),
        "another home's store is readable to the jail: prints bound to a home would not hold"
    );
}
