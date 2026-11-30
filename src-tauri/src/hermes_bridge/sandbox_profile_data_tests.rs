//! The app's data folder, closed to the jail but for a closed list (lot
//! C4.1b, ADR-0140 addendum 2026-11-15): the profile's text, and the
//! profile run by the kernel over a data folder laid out as the app's,
//! with a real SQLite notes database in it.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::hermes_bridge::SANDBOX_EXEC_PATH;

const HOME: &str = "/Users/test";
const DATA: &str = "/Users/test/Library/Application Support/xyz.carpediem.subrosa";

fn fixed() -> String {
    let data = Path::new(DATA);
    app_jail_profile(&AppJail {
        person: Path::new(HOME),
        app_data: data,
        hermes_home: &data.join("hermes-sandboxed"),
        runtime_dir: &data.join("hermes-runtime"),
        agent_cli_access: false,
        working_dir: Some(Path::new("/Users/test/code/project")),
        result_dir: None,
        jail_tmp: Some(Path::new("/private/var/folders/xy/T/sr-jail")),
        loopback_ports: &[4242],
        listen_ports: &[4243],
        kind: JailKind::Reader,
    })
}

/// Every path the profile allows to read in `(allow file-read*` blocks,
/// and any other read grant; the metadata block's paths apart.
fn read_grants(profile: &str) -> Vec<String> {
    read_and_metadata(profile).0
}

/// The read grants, and the paths whose metadata alone is allowed (each a
/// `literal`: anything else there is returned as a read grant).
fn read_and_metadata(profile: &str) -> (Vec<String>, Vec<String>) {
    let (mut grants, mut metadata) = (Vec::new(), Vec::new());
    let mut block = None;
    let mut own_temp = false;
    for line in profile.lines().map(str::trim) {
        // The jail's own temp and scratch folders, read and written (lot
        // C8.1, passes 5 and 6): not a grant of the data folder.
        if own_temp {
            own_temp = line != ")";
            continue;
        }
        if line == "(allow file-read* file-write*" {
            own_temp = true;
            continue;
        }
        match (block, line) {
            (None, "(allow file-read*") => block = Some(false),
            (None, "(allow file-read-metadata") => block = Some(true),
            (Some(_), ")") => block = None,
            (Some(true), path) if path.starts_with("(literal ") => metadata.push(path.to_string()),
            (Some(_), path) => grants.push(path.to_string()),
            (None, other) if other.starts_with("(allow file-read") => {
                grants.push(other.to_string())
            }
            _ => {}
        }
    }
    (grants, metadata)
}

/// The closed list, exactly: the runtime's home, its installation, the
/// built-in servers' scripts, the shared home's skills and the projects'
/// references' read-only copies. Never the
/// notes' database, the app's settings, the shared home itself.
#[test]
fn the_data_folder_is_read_only_through_its_closed_list() {
    let profile = fixed();
    let data = Path::new(DATA);
    let expected: Vec<String> = [
        data.join("hermes-sandboxed"),
        data.join("hermes-runtime"),
        data.join("hermes-mcp"),
        data.join("hermes/skills"),
        data.join("code-references"),
    ]
    .iter()
    .map(|path| format!("(subpath {})", sbpl_quote(&path.to_string_lossy())))
    .collect();
    let (grants, metadata) = read_and_metadata(&profile);
    assert_eq!(grants, expected);
    // The folder's own metadata only, and that of the folder on the way to
    // the shared skills, never a listing.
    assert_eq!(
        metadata,
        vec![
            format!("(literal {})", sbpl_quote(DATA)),
            format!(
                "(literal {})",
                sbpl_quote(&data.join("hermes").to_string_lossy())
            ),
        ]
    );
}

/// The refusal comes before the closed list and before every write grant
/// inside the data folder (the state the runtime writes), and nothing
/// after it allows a read: the last matching rule wins.
#[test]
fn the_data_folder_is_refused_before_its_closed_list_and_its_state() {
    let profile = fixed();
    let deny = format!(
        "(deny file-read* file-write* (subpath {}))",
        sbpl_quote(DATA)
    );
    // A rule, at the start of its line (never a comment that names it).
    let at = profile
        .find(&format!("\n{deny}"))
        .expect("the data folder's refusal");
    let reads = profile
        .find("(allow file-read*\n")
        .expect("the closed list");
    assert!(at < reads, "the refusal must come before the closed list");
    let state = profile
        .find(";; ...and re-opened only where the runtime keeps its working state.")
        .expect("the state grant");
    assert!(at < state, "the refusal must come before the state grant");
    // Only the base write jail and the temp folder come before it.
    let before = &profile[..at];
    assert_eq!(before.matches("(allow file-write*").count(), 1);
    assert!(!before.contains("(allow file-read"));
}

/// The shared runtime's jail reads the Studio gallery too (the chat's media
/// tools take back the paths they gave); a Code mode runtime's does not.
#[test]
fn only_the_shared_runtime_reads_the_gallery() {
    let data = Path::new(DATA);
    let profile = |kind| {
        app_jail_profile(&AppJail {
            person: Path::new(HOME),
            app_data: data,
            hermes_home: &data.join("hermes-sandboxed"),
            runtime_dir: &data.join("hermes-runtime"),
            agent_cli_access: false,
            working_dir: None,
            result_dir: None,
            jail_tmp: None,
            loopback_ports: &[],
            listen_ports: &[],
            kind,
        })
    };
    let gallery = format!(
        "(subpath {})",
        sbpl_quote(&data.join("studio-media").to_string_lossy())
    );
    assert!(read_grants(&profile(JailKind::SharedRuntime)).contains(&gallery));
    assert!(!read_grants(&profile(JailKind::CodeRuntime)).contains(&gallery));
}

/// Without a data folder (tests of other lots), nothing of it is written.
#[test]
fn no_data_folder_no_rule() {
    let temp = jail_write_temp_roots(Some(Path::new("/tmp/sr-jail")));
    let profile = build_sandbox_profile(&SandboxGrants {
        home: Path::new(HOME),
        hermes_home: Path::new("/x/hermes-sandboxed"),
        runtime_dir: Path::new("/x/hermes-runtime"),
        closed_homes: &[],
        temp_roots: &temp,
        agent_cli_access: false,
        working_dir: None,
        result_dir: None,
        jail_tmp: None,
        loopback_ports: &[],
        listen_ports: &[],
        app_data: None,
        data_reads: &[],
    });
    assert!(!profile.contains("lot C4.1b"));
}

/// The closed list keeps what lies inside the data folder only, once, and
/// the runtime's installation wherever it is.
#[test]
fn the_closed_list_is_built_inside_the_data_folder_only() {
    let data = Path::new("/d");
    let reads = data_reads(
        data,
        Path::new("/d/home"),
        Path::new("/elsewhere/runtime"),
        Some(Path::new("/d/mcp")),
        Some(Path::new("/d/home")),
        Some(Path::new("/d")),
    );
    assert_eq!(
        reads,
        vec![
            PathBuf::from("/d/home"),
            PathBuf::from("/elsewhere/runtime"),
            PathBuf::from("/d/mcp"),
            PathBuf::from("/d/code-references"),
        ]
    );
}

/// A data folder laid out as the app's, the real profile over it, run by
/// the kernel.
struct DataJail {
    _dir: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    profile: PathBuf,
    cwd: PathBuf,
}

impl DataJail {
    fn new() -> Option<DataJail> {
        Self::with(JailKind::Reader, "hermes-sandboxed")
    }

    /// The jail of `kind` over the home `home_name` of the data folder.
    fn with(kind: JailKind, home_name: &str) -> Option<DataJail> {
        if !Path::new(SANDBOX_EXEC_PATH).exists() {
            eprintln!("sandbox-exec is not available; skipped");
            return None;
        }
        let dir = super::tests::short_dir();
        let root = std::fs::canonicalize(dir.path()).ok()?;
        let data = root.join("data");
        let home = data.join(home_name);
        let runtime = data.join("hermes-runtime");
        for folder in [
            home.join("workspace"),
            data.join("hermes-sandboxed/workspace"),
            data.join("hermes-code-run_fedcba98"),
            // Another build's data folder (audit D1), under the person's
            // Application Support.
            root.join("Library/Application Support/xyz.carpediem.subrosa-qa"),
            runtime.join("hermes-agent"),
            data.join("hermes-mcp"),
            data.join("hermes/skills/probe"),
            data.join("logs"),
        ] {
            std::fs::create_dir_all(folder).ok()?;
        }
        std::fs::write(home.join("config.yaml"), "model: x\n").ok()?;
        std::fs::write(runtime.join("hermes-agent/run.py"), "print(1)\n").ok()?;
        std::fs::write(data.join("hermes-mcp/server.py"), "print(1)\n").ok()?;
        std::fs::write(data.join("hermes/skills/probe/SKILL.md"), "skill\n").ok()?;
        std::fs::write(data.join("hermes/config.yaml"), "shared\n").ok()?;
        std::fs::write(data.join("provider-settings.json"), "{}\n").ok()?;
        std::fs::write(data.join("logs/app.log"), "log\n").ok()?;
        std::fs::write(
            root.join("Library/Application Support/xyz.carpediem.subrosa-qa/notes.sqlite3"),
            "OTHER BUILD secret note\n",
        )
        .ok()?;
        for state in [
            data.join("hermes-sandboxed/state.db"),
            data.join("hermes-code-run_fedcba98/state.db"),
            home.join("state.db"),
        ] {
            std::fs::write(state, "a conversation\n").ok()?;
        }
        let made = Command::new("/usr/bin/sqlite3")
            .arg(data.join("notes.sqlite3"))
            .arg("CREATE TABLE notes(id TEXT, title TEXT); INSERT INTO notes VALUES('n1', 'Secret plan');")
            .status()
            .ok()?;
        assert!(made.success(), "the notes' database was not made");
        let jail_tmp = root.join("jt");
        std::fs::create_dir_all(&jail_tmp).ok()?;
        let profile = app_jail_profile(&AppJail {
            person: &root,
            app_data: &data,
            hermes_home: &home,
            runtime_dir: &runtime,
            agent_cli_access: false,
            working_dir: None,
            result_dir: None,
            jail_tmp: Some(&jail_tmp),
            loopback_ports: &[],
            listen_ports: &[],
            kind,
        });
        let path = root.join("profile.sb");
        std::fs::write(&path, profile).ok()?;
        Some(DataJail {
            _dir: dir,
            cwd: home.join("workspace"),
            root,
            data,
            profile: path,
        })
    }

    fn run(&self, program: &str, args: &[&str]) -> std::process::Output {
        Command::new(SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&self.profile)
            .arg(program)
            .args(args)
            .current_dir(&self.cwd)
            .output()
            .expect("run sandbox-exec")
    }

    fn path(&self, relative: &str) -> String {
        self.data.join(relative).to_string_lossy().into_owned()
    }
}

/// From the jail, `cat`, `sqlite3` and a Python `open()` of the notes'
/// database are refused by the kernel, as is the rest of the data folder
/// outside the closed list (its settings, its logs, its listing, the
/// shared home); what the runtime runs from is read.
#[test]
fn the_jail_cannot_read_the_notes_or_the_apps_data() {
    let Some(jail) = DataJail::new() else {
        return;
    };
    let notes = jail.path("notes.sqlite3");
    let cat = jail.run("/bin/cat", &[&notes]);
    assert!(!cat.status.success());
    assert!(String::from_utf8_lossy(&cat.stderr).contains("Operation not permitted"));
    let sql = jail.run("/usr/bin/sqlite3", &[&notes, "SELECT title FROM notes"]);
    assert!(
        !String::from_utf8_lossy(&sql.stdout).contains("Secret plan"),
        "sqlite3 read the notes from the jail"
    );
    assert!(!sql.status.success());
    if Path::new("/usr/bin/python3").exists() {
        let python = jail.run(
            "/usr/bin/python3",
            &["-c", &format!("open({notes:?}, 'rb').read(16)")],
        );
        assert!(!python.status.success(), "Python opened the notes");
        assert!(String::from_utf8_lossy(&python.stderr).contains("PermissionError"));
    }
    for refused in [
        "provider-settings.json",
        "logs/app.log",
        "hermes/config.yaml",
    ] {
        assert!(
            !jail
                .run("/bin/cat", &[&jail.path(refused)])
                .status
                .success(),
            "{refused} was read from the jail"
        );
    }
    assert!(!jail.run("/bin/ls", &[&jail.path("")]).status.success());
    for read in [
        "hermes-sandboxed/config.yaml",
        "hermes-runtime/hermes-agent/run.py",
        "hermes-mcp/server.py",
        "hermes/skills/probe/SKILL.md",
    ] {
        let out = jail.run("/bin/cat", &[&jail.path(read)]);
        assert!(out.status.success(), "{read} could not be read: {out:?}");
    }
    // Nor written, nor replaced.
    let write = jail.run("/bin/sh", &["-c", &format!("printf x >> '{notes}'")]);
    assert!(!write.status.success());
    let sql = Command::new("/usr/bin/sqlite3")
        .arg(&notes)
        .arg("SELECT title FROM notes")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&sql.stdout).trim(), "Secret plan");
}

/// Audit D1: another build's data folder is closed too (a development
/// build beside the installed app, a QA build): a note there is not read.
#[test]
fn another_builds_data_folder_is_refused() {
    let Some(jail) = DataJail::new() else {
        return;
    };
    let other = jail
        .root
        .join("Library/Application Support/xyz.carpediem.subrosa-qa/notes.sqlite3");
    let out = jail.run("/bin/cat", &[&other.to_string_lossy()]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("OTHER BUILD"));
    let listing = jail.run(
        "/bin/ls",
        &[&jail
            .root
            .join("Library/Application Support/xyz.carpediem.subrosa-qa")
            .to_string_lossy()],
    );
    assert!(!listing.status.success());
}

/// Audit D2: a Code mode runtime's jail opens its own home alone. The
/// sandboxed home (every other conversation), another run's home and the
/// shared proxy's coordinates are neither read nor written; its own state
/// is.
#[test]
fn a_code_runtime_reads_and_writes_its_own_home_alone() {
    let Some(jail) = DataJail::with(JailKind::CodeRuntime, "hermes-code-run_0123abcd") else {
        return;
    };
    for other in [
        "hermes-sandboxed/state.db",
        "hermes-code-run_fedcba98/state.db",
        "hermes-mcp/server.py",
        "hermes/skills/probe/SKILL.md",
    ] {
        let path = jail.path(other);
        assert!(
            !jail.run("/bin/cat", &[&path]).status.success(),
            "{other} read"
        );
        assert!(
            !jail
                .run("/bin/sh", &["-c", &format!("printf x >> '{path}'")])
                .status
                .success(),
            "{other} written"
        );
    }
    let own = jail.path("hermes-code-run_0123abcd/state.db");
    assert!(jail.run("/bin/cat", &[&own]).status.success());
    assert!(jail
        .run("/bin/sh", &["-c", &format!("printf x >> '{own}'")])
        .status
        .success());
}

/// A Code mode runtime's closed list, exactly: its home, its installation,
/// the projects' references; never the scripts and coordinates of the
/// shared runtime, the shared skills or the gallery.
#[test]
fn a_code_runtimes_closed_list_is_its_home() {
    let data = Path::new(DATA);
    let profile = app_jail_profile(&AppJail {
        person: Path::new(HOME),
        app_data: data,
        hermes_home: &data.join("hermes-code-run_ab"),
        runtime_dir: &data.join("hermes-runtime"),
        agent_cli_access: false,
        working_dir: None,
        result_dir: None,
        jail_tmp: None,
        loopback_ports: &[],
        listen_ports: &[],
        kind: JailKind::CodeRuntime,
    });
    let expected: Vec<String> = [
        data.join("hermes-code-run_ab"),
        data.join("hermes-runtime"),
        data.join("code-references"),
    ]
    .iter()
    .map(|path| format!("(subpath {})", sbpl_quote(&path.to_string_lossy())))
    .collect();
    assert_eq!(read_and_metadata(&profile).0, expected);
    assert!(profile.contains(&every_builds_data(Path::new(HOME))));
}

/// Audit B3: a runtime's installation is opened to a jail only when it is
/// one: named `hermes-runtime`, outside every build's data folder or a
/// build's own; anything else (a link to a data folder, the person's
/// home) is refused.
#[test]
fn a_runtime_folder_is_opened_only_when_it_is_one() {
    let home = Path::new(HOME);
    for (path, admitted) in [
        (format!("{DATA}/hermes-runtime"), true),
        (
            format!("{HOME}/Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime"),
            true,
        ),
        (
            format!("{HOME}/Library/Caches/sr-test/data/hermes-runtime"),
            true,
        ),
        ("/private/tmp/sr-1/data/hermes-runtime".to_string(), true),
        (DATA.to_string(), false),
        (format!("{DATA}/hermes-sandboxed"), false),
        (format!("{DATA}/hermes-sandboxed/hermes-runtime"), false),
        (format!("{DATA}/hermes-code-run_ab/hermes-runtime"), false),
        (HOME.to_string(), false),
        ("/".to_string(), false),
        (
            format!("{HOME}/Library/Application Support/xyz.carpediem.subrosa.qa/x/hermes-runtime"),
            false,
        ),
    ] {
        assert_eq!(
            runtime_dir_admissible(home, Path::new(&path)),
            admitted,
            "{path}"
        );
    }
}

/// Audit B4: a process of the jail cannot signal a process outside it,
/// even one of its own process group (where `(deny signal (target
/// others))` alone let every signal through, measured by the audit); its
/// own child it stops.
#[test]
fn a_jailed_process_signals_nothing_outside_its_jail_even_in_its_group() {
    use std::os::unix::process::CommandExt as _;
    if !Path::new(SANDBOX_EXEC_PATH).exists() {
        return;
    }
    let dir = tempfile::Builder::new()
        .prefix(&format!("sr-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let data = root.join("data");
    std::fs::create_dir_all(data.join("hermes-code-run_ab")).unwrap();
    let jail_tmp = root.join("jt");
    std::fs::create_dir_all(&jail_tmp).unwrap();
    let mut profiles = Vec::new();
    for kind in [JailKind::CodeRuntime, JailKind::SharedRuntime] {
        let text = app_jail_profile(&AppJail {
            person: &root,
            app_data: &data,
            hermes_home: &data.join("hermes-code-run_ab"),
            runtime_dir: &data.join("hermes-runtime"),
            agent_cli_access: false,
            working_dir: None,
            result_dir: None,
            jail_tmp: Some(&jail_tmp),
            loopback_ports: &[],
            listen_ports: &[],
            kind,
        });
        let path = root.join(format!("{kind:?}.sb"));
        std::fs::write(&path, text).unwrap();
        profiles.push(path);
    }
    for profile in &profiles {
        for signal in ["TERM", "KILL", "STOP", "CONT"] {
            // The target: a sleeper of the test's own, leading its group.
            let mut target = Command::new("/bin/sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap();
            let pid = target.id();
            // The sender, jailed, in the target's very group.
            let sent = Command::new(SANDBOX_EXEC_PATH)
                .arg("-f")
                .arg(profile)
                .arg("/bin/kill")
                .arg(format!("-{signal}"))
                .arg(pid.to_string())
                .process_group(pid as i32)
                .current_dir("/")
                .output()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
            let state = Command::new("/bin/ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            let state = String::from_utf8_lossy(&state.stdout).trim().to_string();
            // Ours to end, by its exact pid.
            let _ = target.kill();
            let _ = target.wait();
            assert!(!sent.status.success(), "{profile:?}: SIG{signal} was sent");
            assert!(
                !state.is_empty() && !state.starts_with('T') && !state.starts_with('Z'),
                "{profile:?}: SIG{signal} reached the process outside the jail ({state})"
            );
        }
        // Its own child, in its jail, it stops.
        let own = Command::new(SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(profile)
            .arg("/bin/sh")
            .arg("-c")
            .arg("/bin/sleep 30 & C=$!; /bin/kill -TERM $C; wait $C; echo $?")
            .current_dir("/")
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&own.stdout).trim(),
            "143",
            "{profile:?}"
        );
    }
}

/// Counter-audit B4 (fourth pass): a process started in a session of its
/// own has its open files bounded, soft and hard, to [`JAIL_OPEN_FILES`];
/// from inside its jail, neither can be raised again.
#[test]
fn a_jail_cannot_raise_its_open_files() {
    if !Path::new(SANDBOX_EXEC_PATH).exists() {
        return;
    }
    let dir = tempfile::Builder::new()
        .prefix(&format!("sr-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let data = root.join("data");
    std::fs::create_dir_all(data.join("hermes-code-run_ab")).unwrap();
    let jail_tmp = root.join("jt");
    std::fs::create_dir_all(&jail_tmp).unwrap();
    let profile = root.join("code.sb");
    std::fs::write(
        &profile,
        app_jail_profile(&AppJail {
            person: &root,
            app_data: &data,
            hermes_home: &data.join("hermes-code-run_ab"),
            runtime_dir: &data.join("hermes-runtime"),
            agent_cli_access: false,
            working_dir: None,
            result_dir: None,
            jail_tmp: Some(&jail_tmp),
            loopback_ports: &[],
            listen_ports: &[],
            kind: JailKind::CodeRuntime,
        }),
    )
    .unwrap();
    let mut command = Command::new(SANDBOX_EXEC_PATH);
    command
        .arg("-f")
        .arg(&profile)
        .arg("/bin/sh")
        .arg("-c")
        .arg(
            "ulimit -n; ulimit -Hn; \
             (ulimit -Hn 4096 2>/dev/null && echo hard-raised) || echo hard-refused; \
             (ulimit -n 2048 2>/dev/null && echo soft-raised) || echo soft-refused",
        )
        .current_dir("/");
    own_session(&mut command);
    let out = command.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = said.lines().collect();
    let bound = JAIL_OPEN_FILES.to_string();
    assert_eq!(
        lines,
        vec![
            bound.as_str(),
            bound.as_str(),
            "hard-refused",
            "soft-refused"
        ],
        "{said}"
    );
}

/// Lot C8.2, second pass (M2): the device's provenance keys
/// (`<data>/code-provenance/keys.json`, the verifier's root of trust on
/// this device) are written by the app and the CLI only. From every jail,
/// the kernel refuses to append to the file, to replace it, to remove it,
/// to make its folder or a file beside it, and to read it: its content is
/// unchanged after each try.
#[test]
fn no_jail_writes_the_devices_provenance_keys() {
    let listed = "{\"keys\":[]}\n";
    let tries = |keys: &str, folder: &str| -> Vec<String> {
        vec![
            format!("printf x >> '{keys}'"),
            format!("printf '{{\"keys\":[1]}}' > '{keys}'"),
            format!("printf x > '{folder}/new.json' && mv '{folder}/new.json' '{keys}'"),
            format!("rm -f '{keys}'"),
            format!("mkdir -p '{folder}/sub'"),
            format!("cat '{keys}'"),
        ]
    };
    for (kind, home) in [
        (JailKind::Reader, "hermes-sandboxed"),
        (JailKind::SharedRuntime, "hermes-sandboxed"),
        (JailKind::CodeRuntime, "hermes-code-run_0123abcd"),
    ] {
        let Some(jail) = DataJail::with(kind, home) else {
            return;
        };
        let folder = jail.data.join("code-provenance");
        std::fs::create_dir_all(&folder).unwrap();
        let keys = folder.join("keys.json");
        std::fs::write(&keys, listed).unwrap();
        for command in tries(&keys.to_string_lossy(), &folder.to_string_lossy()) {
            let out = jail.run("/bin/sh", &["-c", &command]);
            assert!(!out.status.success(), "{kind:?}: `{command}` succeeded");
            assert_eq!(
                std::fs::read_to_string(&keys).unwrap(),
                listed,
                "{kind:?}: {command}"
            );
        }
        assert!(!folder.join("sub").exists() && !folder.join("new.json").exists());
    }
    // The CLI's jail (its runtime's and an engine's: one profile).
    let dir = super::tests::short_dir();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let (data, project) = (base.join("data"), base.join("project"));
    std::fs::create_dir_all(data.join("code-provenance")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let keys = data.join("code-provenance/keys.json");
    std::fs::write(&keys, listed).unwrap();
    let Some(profile) =
        crate::hermes_bridge::headless::cli_jail_profile_for_tests(&data, &project, &[])
    else {
        return;
    };
    let profile_path = base.join("cli.sb");
    std::fs::write(&profile_path, profile).unwrap();
    let folder = data.join("code-provenance");
    for command in tries(&keys.to_string_lossy(), &folder.to_string_lossy()) {
        let out = Command::new(SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&profile_path)
            .args(["/bin/sh", "-c", &command])
            .current_dir(&project)
            .output()
            .unwrap();
        assert!(!out.status.success(), "cli: `{command}` succeeded");
        assert_eq!(
            std::fs::read_to_string(&keys).unwrap(),
            listed,
            "cli: {command}"
        );
    }
}
