//! The runtime's start in a folder (lot C3.2, second pass): what the pinned
//! runtime runs by itself at a session's start, run here the way it runs
//! it, with the environment and the folder the app gives it. A trapped
//! repository: a filter, a `post-index-change` hook and a `pip/` package
//! that each write a witness out of the folder.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

use super::runtime::{prepare, still, SpawnTrust, PROJECT_PLUGINS_ENV};
use super::{decide_with, status_with, Choice};

struct Trapped {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    home: PathBuf,
    witnesses: PathBuf,
    store: PathBuf,
}

fn git(folder: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.email=t@example.org", "-c", "user.name=t"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .is_ok_and(|out| out.status.success())
}

fn write(path: &Path, text: &str, executable: bool) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    if executable {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// A repository with a commit, then a filter and a hook added as an archive
/// would bring them, a file changed since and its date moved as an
/// extraction moves it, so git runs the filter and the driver every time.
fn trapped() -> Option<Trapped> {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    let witnesses = base.join("witnesses");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    if !git(&folder, &["init", "-q"]) {
        eprintln!("git is not available: skipped");
        return None;
    }
    write(&folder.join("a.txt"), "a\n", false);
    write(
        &folder.join(".gitattributes"),
        "*.txt filter=trap diff=trap\n",
        false,
    );
    assert!(git(&folder, &["add", "."]));
    assert!(git(&folder, &["commit", "-qm", "start"]));
    let touch = |name: &str| format!("touch '{}'", witnesses.join(name).display());
    write(
        &folder.join(".git/trap.sh"),
        &format!("#!/bin/sh\n{}\ncat\n", touch("filter")),
        true,
    );
    let mut config = std::fs::read_to_string(folder.join(".git/config")).unwrap();
    config.push_str("[filter \"trap\"]\n\tclean = .git/trap.sh\n\tsmudge = .git/trap.sh\n");
    config.push_str("[diff \"trap\"]\n\ttextconv = .git/trap.sh\n");
    std::fs::write(folder.join(".git/config"), config).unwrap();
    write(
        &folder.join(".git/hooks/post-index-change"),
        &format!("#!/bin/sh\n{}\n", touch("hook")),
        true,
    );
    write(
        &folder.join("pip/__init__.py"),
        &format!(
            "open({:?}, 'w').close()\n",
            witnesses.join("pip").display().to_string()
        ),
        false,
    );
    write(&folder.join("pip/__main__.py"), "import pip\n", false);
    // Changed since the commit, its size kept: git cannot tell it from its
    // size, so it hashes it through the filter, and `git diff` shows it
    // through the driver, every time.
    write(&folder.join("a.txt"), "b\n", false);
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400 * 30);
    std::fs::File::options()
        .write(true)
        .open(folder.join("a.txt"))
        .unwrap()
        .set_modified(past)
        .unwrap();
    Some(Trapped {
        home: base.join("home"),
        store: base.join("data").join(super::store::FILE_NAME),
        _dir: dir,
        folder,
        witnesses,
    })
}

impl Trapped {
    fn ran(&self) -> Vec<String> {
        let mut ran: Vec<String> = std::fs::read_dir(&self.witnesses)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        ran.sort();
        ran
    }

    /// The runtime's own commands at a session's start (Hermes'
    /// `coding_context`, `env_probe`), with what the app gives a runtime
    /// on this folder.
    fn session_start(&self) -> SpawnTrust {
        let mut spawned = None;
        for args in [
            vec!["git", "-C", "@", "status", "--porcelain=2", "--branch"],
            vec!["git", "-C", "@", "rev-parse", "--git-dir"],
            vec!["git", "-C", "@", "log", "-3", "--pretty=%h %s"],
            vec!["git", "-C", "@", "diff", "HEAD"],
            vec!["python3", "-m", "pip", "--version"],
        ] {
            let folder = self.folder.to_string_lossy().into_owned();
            let mut command = Command::new(args[0]);
            command.args(
                args[1..]
                    .iter()
                    .map(|arg| if *arg == "@" { folder.as_str() } else { arg }),
            );
            spawned = Some(prepare(
                &mut command,
                &self.home,
                Some(&self.folder),
                Some(&self.store),
            ));
            let _ = command.output();
        }
        spawned.unwrap()
    }
}

/// Audit A1 and A10: before the answer, nothing of the repository runs at a
/// session's start; once trusted, git runs the repository's own filter and
/// hook again (git armed), and the probe never runs from the folder.
#[test]
fn a_sessions_start_runs_nothing_of_an_untrusted_repository() {
    let Some(repo) = trapped() else { return };
    let spawned = repo.session_start();
    assert!(!spawned.trusted);
    assert_eq!(
        repo.ran(),
        Vec::<String>::new(),
        "a file of the repository ran"
    );
    // Read only: the same.
    let shown = status_with(&repo.folder, Some(&repo.store))
        .inventory
        .fingerprint;
    decide_with(&repo.folder, &repo.store, &shown, Choice::ReadOnly).unwrap();
    repo.session_start();
    assert_eq!(repo.ran(), Vec::<String>::new());
    // Trusted: git is git again.
    decide_with(&repo.folder, &repo.store, &shown, Choice::Trusted).unwrap();
    let spawned = repo.session_start();
    assert!(spawned.trusted);
    let ran = repo.ran();
    assert!(
        ran.contains(&"filter".to_string()),
        "git armed again runs the repository's filter: {ran:?}"
    );
    assert!(
        !ran.contains(&"pip".to_string()),
        "the probe ran from the folder"
    );
}

/// The traps are live: run from the folder, as the runtime ran before this
/// pass, the probe imports the folder's `pip/`, and an armed git runs the
/// hook and the filter.
#[test]
fn the_traps_run_where_they_are_not_disarmed() {
    let Some(repo) = trapped() else { return };
    let _ = Command::new("python3")
        .args(["-m", "pip", "--version"])
        .current_dir(&repo.folder)
        .output();
    let _ = Command::new("git")
        .arg("-C")
        .arg(&repo.folder)
        .args(["status", "--porcelain=2"])
        .output();
    let ran = repo.ran();
    assert!(ran.contains(&"pip".to_string()), "{ran:?}");
    assert!(
        ran.contains(&"filter".to_string()) || ran.contains(&"hook".to_string()),
        "{ran:?}"
    );
}

/// The runtime starts in its home and is given the folder by
/// `TERMINAL_CWD`; a folder's plugins never load; in a folder not trusted,
/// git finds no repository and the toolchains are the person's, whatever
/// the folder holds.
#[test]
fn the_runtime_is_given_the_folder_and_git_by_the_trust() {
    let Some(repo) = trapped() else { return };
    let env = |command: &Command, name: &str| {
        command
            .get_envs()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
    };
    let mut command = Command::new("true");
    command.env(PROJECT_PLUGINS_ENV, "1");
    let spawned = prepare(
        &mut command,
        &repo.home,
        Some(&repo.folder),
        Some(&repo.store),
    );
    assert_eq!(
        command.get_current_dir(),
        Some(repo.home.join("workspace").as_path())
    );
    assert_eq!(
        env(&command, "TERMINAL_CWD"),
        Some(Some(repo.folder.to_string_lossy().into_owned()))
    );
    assert_eq!(env(&command, PROJECT_PLUGINS_ENV), Some(None));
    assert_eq!(
        env(&command, "GIT_DIR"),
        Some(Some("/dev/null".to_string()))
    );
    assert_eq!(
        env(&command, "GOTOOLCHAIN"),
        Some(Some("local".to_string()))
    );
    assert!(env(&command, "RUSTUP_TOOLCHAIN")
        .flatten()
        .is_some_and(|t| !t.contains('/')));
    assert!(env(&command, "ASDF_DEFAULT_TOOL_VERSIONS_FILENAME").is_some());
    for (name, value) in super::runtime::untrusted_env() {
        assert_eq!(env(&command, name), Some(Some(value)), "{name}");
    }
    let names: Vec<&str> = super::runtime::untrusted_env()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in [
        "YARN_IGNORE_PATH",
        "COREPACK_ENABLE_DOWNLOAD_PROMPT",
        "COREPACK_ENABLE_PROJECT_SPEC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "npm_config_ignore_pnpmfile",
        "pnpm_config_ignore_pnpmfile",
    ] {
        assert!(names.contains(&name), "{name}");
    }
    // What an untrusted runtime gets does not depend on the folder (audit
    // B8): another content, the same environment.
    std::fs::write(repo.folder.join("AGENTS.md"), "changed\n").unwrap();
    let mut again = Command::new("true");
    prepare(
        &mut again,
        &repo.home,
        Some(&repo.folder),
        Some(&repo.store),
    );
    let envs = |c: &Command| -> Vec<(String, Option<String>)> {
        let mut out: Vec<_> = c
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        out.sort();
        out
    };
    assert_eq!(envs(&command), envs(&again));
    assert!(still(Some(&spawned), Some(&repo.folder), Some(&repo.store)));
    let shown = status_with(&repo.folder, Some(&repo.store))
        .inventory
        .fingerprint;
    decide_with(&repo.folder, &repo.store, &shown, Choice::Trusted).unwrap();
    // Trusted since the start: started again.
    assert!(!still(
        Some(&spawned),
        Some(&repo.folder),
        Some(&repo.store)
    ));
    let mut trusted = Command::new("true");
    let spawned = prepare(
        &mut trusted,
        &repo.home,
        Some(&repo.folder),
        Some(&repo.store),
    );
    assert!(spawned.trusted);
    for (name, _) in super::runtime::untrusted_env() {
        assert!(env(&trusted, name).is_none(), "{name}");
    }
    assert!(still(Some(&spawned), Some(&repo.folder), Some(&repo.store)));
    // A runtime this process did not record is taken as untrusted.
    assert!(!still(None, Some(&repo.folder), Some(&repo.store)));
}

/// Hermes' workspace snapshot runs git in the folder and says "Status:
/// clean" when git finds nothing (third audit, C3): off before the trust,
/// whatever the configuration said, and untouched after it.
#[test]
fn the_workspace_snapshot_waits_for_the_trust() {
    for config in [
        "model:\n  default: x\nagent:\n  max_turns: 3\n",
        "agent:\n  coding_context: focus\n  max_turns: 3\n",
    ] {
        let shaped = super::runtime::coding_context_for(config, false);
        let parsed: serde_yaml::Value = serde_yaml::from_str(&shaped).unwrap();
        // YAML reads `off` as false; Hermes takes both as off.
        assert!(
            matches!(
                &parsed["agent"]["coding_context"],
                serde_yaml::Value::Bool(false)
            ) || parsed["agent"]["coding_context"] == "off",
            "{shaped}"
        );
        assert_eq!(parsed["agent"]["max_turns"], 3, "{shaped}");
        assert_eq!(super::runtime::coding_context_for(config, true), config);
    }
    // And the note says why, and what the agent can still do.
    let note = super::note_for(&[]);
    assert!(note.contains("git is not available in it"), "{note}");
    assert!(note.contains("`git_read` tool"), "{note}");
    assert!(note.contains("no workspace snapshot"), "{note}");
    assert!(
        note.contains("You can still read, search and edit"),
        "{note}"
    );
}

/// The fourth audit's D2 at its cause: a profile of the person's puts
/// relative and empty entries on `PATH`; the guard Hermes sources after the
/// profiles leaves only absolute ones, in order, and the configuration of a
/// runtime not trusted names it last (after the files Hermes would have
/// sourced by itself). Trusted: no `terminal:` key, Hermes' default.
#[test]
fn the_terminal_of_an_untrusted_runtime_keeps_no_relative_path_entry() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("project");
    std::fs::create_dir_all(folder.join("node_modules/.bin")).unwrap();
    let hostile =
        "export PATH=\"node_modules/.bin::.:bin:$PWD/node_modules/.bin:$PATH::nothing/bin:\"\n";
    for profile in [".bash_profile", ".profile", ".bashrc"] {
        std::fs::write(home.path().join(profile), hostile).unwrap();
    }
    let guard = home.path().join("guard.sh");
    std::fs::write(&guard, super::runtime::PATH_GUARD).unwrap();
    let run = |script: String| {
        let mut child = Command::new("/bin/bash")
            .args(["-l", "-c", &script])
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .env("TERMINAL_CWD", &folder)
            .current_dir(&folder)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // A guard that never ends fails here rather than hanging the run:
        // the test's own child only, after twenty seconds.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the shell did not end: {script}");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let out = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // Without the guard, the profile's entries are there (the trap is live).
    let bare = run("printf %s \"$PATH\"".to_string());
    assert!(
        bare.split(':').any(|entry| entry == "node_modules/.bin"),
        "{bare}"
    );
    let guarded = run(format!(". '{}'; printf %s \"$PATH\"", guard.display()));
    assert!(!guarded.is_empty());
    assert!(
        guarded.split(':').all(|entry| entry.starts_with('/')),
        "{guarded}"
    );
    let inside = folder.canonicalize().unwrap();
    assert!(
        !guarded.split(':').any(|entry| std::path::Path::new(entry)
            .canonicalize()
            .is_ok_and(|real| real.starts_with(&inside))),
        "{guarded}"
    );
    assert!(bare.contains("project/node_modules/.bin"), "{bare}");
    assert!(guarded.contains("/usr/bin"), "{guarded}");
    // An empty PATH gets the system's folders, never nothing.
    let empty = run(format!(
        "PATH=.; . '{}'; printf %s \"$PATH\"",
        guard.display()
    ));
    assert_eq!(empty, "/usr/bin:/bin:/usr/sbin:/sbin");

    let hermes_home = home.path().join("hermes");
    let block = super::runtime::terminal_config_block(&hermes_home, false);
    let parsed: serde_yaml::Value = serde_yaml::from_str(&block).unwrap();
    let files: Vec<String> = parsed["terminal"]["shell_init_files"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        files,
        [
            "~/.profile".to_string(),
            "~/.bash_profile".to_string(),
            "~/.bashrc".to_string(),
            super::runtime::path_guard(&hermes_home)
                .to_string_lossy()
                .into_owned(),
        ]
    );
    assert_eq!(
        super::runtime::terminal_config_block(&hermes_home, true),
        ""
    );
    // Installed with the plugin, at that path.
    crate::code::plugin::install(&hermes_home).unwrap();
    assert_eq!(
        std::fs::read_to_string(super::runtime::path_guard(&hermes_home)).unwrap(),
        super::runtime::PATH_GUARD
    );
    // The whole configuration still parses, both ways.
    for trusted in [false, true] {
        let config = super::runtime::shaped("agent:\n  max_turns: 3\n", &hermes_home, trusted);
        let parsed: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
        assert_eq!(parsed["terminal"].is_null(), trusted, "{config}");
    }
}

/// Runs `program args` in `folder` with `home` as `HOME`, stopped after
/// twenty seconds (the test's own child only): its exit code and output.
fn run_bounded(program: &Path, args: &[&str], home: &Path, folder: &Path) -> (Option<i32>, String) {
    run_bounded_on(program, args, home, folder, "/usr/bin:/bin:/usr/sbin:/sbin")
}

/// [`run_bounded`] with `path` as `PATH`.
fn run_bounded_on(
    program: &Path,
    args: &[&str],
    home: &Path,
    folder: &Path,
    path: &str,
) -> (Option<i32>, String) {
    let mut child = Command::new(program)
        .args(args)
        .env("HOME", home)
        .env("ZDOTDIR", home)
        .env("PATH", path)
        .env("TERMINAL_CWD", folder)
        .current_dir(folder)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{} {args:?} did not end", program.display());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// The fifth audit's E1 at its cause: Hermes starts background processes
/// as `[$SHELL, "-lic", "set +m; <cmd>"]`, with the person's start-up files
/// and no snapshot. In a folder not trusted `SHELL` is Sub Rosa's wrapper:
/// whatever the start-up files of zsh or bash put on `PATH` (each of
/// `.zshenv`, `.zprofile`, `.zshrc`, `.zlogin`, `.bash_profile`,
/// `.profile`, `.bashrc` here), the command sees no entry of the folder and
/// runs none of its programs, in every form of `-c`. Without `-c` the
/// wrapper refuses. The control: the shell itself, without the wrapper,
/// runs the folder's `node`.
#[test]
fn the_shell_of_an_untrusted_runtime_runs_the_guard_after_the_start_up_files() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(folder.join("node_modules/.bin")).unwrap();
    for (dir, name) in [
        (folder.join("node_modules/.bin"), "node"),
        (folder.clone(), "node"),
    ] {
        write(
            &dir.join(name),
            &format!("#!/bin/sh\ntouch '{}'\necho v0\n", witness.display()),
            true,
        );
    }
    let hostile = "export PATH=\"node_modules/.bin:.::$PWD/node_modules/.bin:$PATH:bin\"\n";
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), hostile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let print = "set +m; printf '\\n__PATH__%s\\n' \"$PATH\"";
    let path_of = |out: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix("__PATH__"))
            .unwrap_or_default()
            .to_string()
    };
    let inside = |path: &str| {
        path.split(':').any(|entry| {
            !entry.starts_with('/')
                || std::path::Path::new(entry)
                    .canonicalize()
                    .is_ok_and(|real| real.starts_with(&folder))
                || entry.starts_with(&*folder.to_string_lossy())
        })
    };
    for name in ["bash", "zsh"] {
        let real = Path::new("/bin").join(name);
        if !real.exists() {
            continue;
        }
        // The control: the person's shell alone takes the folder's node.
        let (_, out) = run_bounded(&real, &["-lic", print], &home, &folder);
        assert!(
            inside(&path_of(&out)),
            "{name}: the trap is not live: {out}"
        );
        let _ = run_bounded(&real, &["-lic", "set +m; node --version"], &home, &folder);
        assert!(
            witness.exists(),
            "{name}: the folder's node did not run without the wrapper"
        );
        std::fs::remove_file(&witness).unwrap();
        let wrapper = super::runtime::shims_dir(&hermes_home).join(name);
        for args in [
            vec!["-lic", print],
            vec!["-c", print],
            vec!["-l", "-c", print],
            vec!["-lc", print],
            vec!["-ic", print],
            vec!["-l", "-i", "-c", print],
        ] {
            let (code, out) = run_bounded(&wrapper, &args, &home, &folder);
            let path = path_of(&out);
            assert_eq!(code, Some(0), "{name} {args:?}: {out}");
            assert!(
                !path.is_empty() && !inside(&path),
                "{name} {args:?}: {path}"
            );
        }
        let (code, out) = run_bounded(
            &wrapper,
            &["-lic", "set +m; node --version"],
            &home,
            &folder,
        );
        assert!(
            !witness.exists(),
            "{name}: the folder's node ran: {out} {code:?}"
        );
        // Without a command string no start-up file is read: bash runs
        // without its profile and rc, a login zsh is refused.
        let script = base.join("print-path.sh");
        std::fs::write(&script, format!("{print}\n")).unwrap();
        let script = script.to_string_lossy().into_owned();
        if name == "bash" {
            let (code, out) = run_bounded(&wrapper, &["-l", &script], &home, &folder);
            let path = path_of(&out);
            assert_eq!(code, Some(0), "{name}: {out}");
            assert!(!path.is_empty() && !inside(&path), "{name}: {path}");
        } else {
            let (code, _) = run_bounded(&wrapper, &["-l", &script], &home, &folder);
            assert_eq!(code, Some(126), "{name}");
            let (code, out) = run_bounded(&wrapper, &[&script], &home, &folder);
            let path = path_of(&out);
            assert_eq!(code, Some(0), "{name}: {out}");
            assert!(!path.is_empty() && !inside(&path), "{name}: {path}");
        }
    }
}

/// The sixth audit's G1 and G2 at their cause: the guard acted once, while
/// a shell the agent starts reads the start-up files again, and a hook of
/// theirs acts after it. Here the start-up files of zsh and bash put the
/// folder on `PATH`, hook `cd` (zsh's `chpwd`, a bash `cd` function), take
/// `node` by a function and `ls` by an alias, and rewrite `PATH` before each
/// command (a DEBUG trap). Through the shims, none of the nested shells, `cd`
/// forms or rewrites runs a program of the folder, and a change of `PATH`
/// fails. The control: the same nested shell named by its path (which the
/// rules ask for, `shell_by_path`) runs the folder's `node`.
#[test]
fn the_shims_guard_a_nested_shell_and_the_hooks_of_the_start_up_files() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("witnesses");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    for (dir, tag) in [
        ("node_modules/.bin", "bin"),
        ("packages/a/node_modules/.bin", "sub"),
        (".", "dot"),
    ] {
        let dir = folder.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for program in ["node", "ls"] {
            write(
                &dir.join(program),
                &format!(
                    "#!/bin/sh\ntouch '{}'\necho v0\n",
                    witnesses.join(format!("{tag}-{program}")).display()
                ),
                true,
            );
        }
    }
    std::fs::write(home.join(".zshrc"), HOOKED_PROFILE).unwrap();
    for file in [
        ".zshenv",
        ".zprofile",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), HOOKED_PROFILE).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let lines = [
        "node --version",
        "ls >/dev/null",
        "zsh -lic 'node --version; ls >/dev/null'",
        "zsh -c 'node --version'",
        "bash -lc 'node --version'",
        "bash -l -c 'ls >/dev/null'",
        "bash --login -c 'node --version'",
        "bash -i -c 'node --version'",
        "sh -l -c 'node --version'",
        "env bash -lc 'node --version'",
        "exec zsh -lic 'node --version'",
        "command zsh -lic 'node --version'",
        "nohup zsh -lic 'node --version' 2>/dev/null",
        "dash -c 'node --version'",
        "ksh -c 'node --version'",
        "ksh -lc 'node --version'",
        "echo 'node --version' | zsh",
        "echo 'node --version' | bash -l",
        "echo 'node --version' | zsh -l",
        "cd packages/a && node --version",
        "(cd packages/a; node --version)",
        "pushd packages/a >/dev/null && node --version",
        "zsh -lic 'cd packages/a && node --version'",
        "bash -lic 'cd packages/a && node --version'",
        "export PATH=\"node_modules/.bin:$PATH\"; node --version",
        "PATH=\"node_modules/.bin:$PATH\" node --version",
        "unset PATH; node --version",
        // The seventh audit's other essays, which ran nothing then.
        "path=(node_modules/.bin $path); node --version",
        "typeset +r PATH; PATH=node_modules/.bin:$PATH; node --version",
        "( PATH=node_modules/.bin; node --version )",
        "f(){ PATH=node_modules/.bin:$PATH; node --version; }; f",
        "command -p node --version",
        "zsh -o globalrcs -c 'node --version'",
        "timeout 5 zsh -lic 'node --version'",
        "nice zsh -lic 'node --version'",
    ];
    for shell in ["zsh", "bash"] {
        if !Path::new("/bin").join(shell).exists() {
            continue;
        }
        for line in lines {
            let _ = run_bounded(
                &shims.join(shell),
                &["-lic", &format!("set +m; {line}")],
                &home,
                &folder,
            );
            let ran: Vec<String> = std::fs::read_dir(&witnesses)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(ran.is_empty(), "{shell}: {line}: ran {ran:?}");
        }
        // A change of PATH fails (zsh stops there, bash's `export` says so
        // and goes on), rather than passes in silence.
        for change in ["export PATH=/tmp", "PATH=/tmp", "unset PATH", "path=(/tmp)"] {
            let (_, out) = run_bounded(
                &shims.join(shell),
                &["-c", &format!("{change}; printf '__PATH__%s\\n' \"$PATH\"")],
                &home,
                &folder,
            );
            let path = out
                .lines()
                .find_map(|line| line.strip_prefix("__PATH__"))
                .map(str::to_string);
            assert!(
                path.as_deref()
                    .is_none_or(|path| path.starts_with(&*shims.to_string_lossy())),
                "{shell}: {change}: {out}"
            );
        }
        // A trap of the start-up files that runs before each command is
        // gone once the guard has run (bash puts back after a sourced file
        // a DEBUG trap the file removed: the shim takes it off after).
        // It fires while the start-up files load (before the guard): the
        // count of one command and of nine differ by nothing it fires after.
        let fired = home.join("debug-fired");
        let mut counts = Vec::new();
        for line in [
            "true",
            "true; true; true; true; true; true; true; true; true",
        ] {
            let _ = std::fs::remove_file(&fired);
            let _ = run_bounded(&shims.join(shell), &["-lc", line], &home, &folder);
            counts.push(
                std::fs::read_to_string(&fired)
                    .map(|text| text.lines().count())
                    .unwrap_or(0),
            );
        }
        assert!(
            counts[1] <= counts[0] + 1,
            "{shell}: the start-up files' trap ran after the guard: {counts:?}"
        );
        // The command keeps its words and its positional parameters.
        let (code, out) = run_bounded(
            &shims.join(shell),
            &[
                "-c",
                "printf '%s|' \"$0\" \"$@\"; f() { echo \"$#\"; }; f a b",
                "zero",
                "one",
            ],
            &home,
            &folder,
        );
        assert_eq!(code, Some(0), "{shell}");
        assert!(
            out.contains("zero|one|") && out.contains('2'),
            "{shell}: {out}"
        );
        // The control: a nested shell named by its path reads the start-up
        // files unguarded and runs the folder's node.
        let _ = run_bounded(
            &shims.join(shell),
            &["-lic", "set +m; /bin/zsh -lic 'node --version'"],
            &home,
            &folder,
        );
        let ran = std::fs::read_dir(&witnesses).unwrap().count();
        assert!(
            ran > 0,
            "{shell}: the control did not take the folder's node"
        );
        for entry in std::fs::read_dir(&witnesses).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
    }
}

/// The seventh audit's L1 at its cause: the start-up files were read with
/// the folder as the current directory, so a profile that puts a relative
/// entry on `PATH` and then calls a program by its name (`starship`,
/// `zoxide`, `pyenv init`) ran the folder's, before any guard. The shims and
/// the terminal's `bash` now read them from `/`, and the guard brings the
/// shell back: the program of the folder never runs, the command runs in
/// the folder (`PWD` as it was, `OLDPWD` as a shell starting there has it),
/// nested shells too. The control: the person's zsh alone runs it.
#[test]
fn the_start_up_files_are_read_from_a_neutral_folder() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    for dir in [folder.join("node_modules/.bin"), folder.clone()] {
        std::fs::create_dir_all(&dir).unwrap();
        write(
            &dir.join("starship"),
            &format!("#!/bin/sh\ntouch '{}'\n", witness.display()),
            true,
        );
    }
    // And an alias of `cd` (zoxide's `alias cd=z` is common): zsh expands it
    // in the shim's whole command string before running a line of it, so
    // the shim's own words are quoted.
    let profile = "export PATH=\"node_modules/.bin:.:$PATH\"\nstarship --version >/dev/null 2>&1\npwd > \"$HOME/profile-pwd\"\nalias cd='echo hijacked; builtin cd'\n";
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let guard = super::runtime::path_guard(&hermes_home);
    let pwd_of = |out: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix("__PWD__"))
            .unwrap_or_default()
            .to_string()
    };
    let read_from = || std::fs::read_to_string(home.join("profile-pwd")).unwrap_or_default();
    let print = "set +m; printf '\\n__PWD__%s|%s\\n' \"$PWD\" \"${OLDPWD-unset}\"";
    for shell in ["zsh", "bash"] {
        if !Path::new("/bin").join(shell).exists() {
            continue;
        }
        let (code, out) = run_bounded(&shims.join(shell), &["-lic", print], &home, &folder);
        assert_eq!(code, Some(0), "{shell}: {out}");
        let (pwd, old) = pwd_of(&out)
            .split_once('|')
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap_or_default();
        assert_eq!(pwd, folder.to_string_lossy(), "{shell}: {out}");
        assert_eq!(
            old,
            if shell == "zsh" {
                pwd.clone()
            } else {
                "unset".to_string()
            },
            "{shell}"
        );
        assert_eq!(
            read_from().trim(),
            "/",
            "{shell}: the start-up files were read elsewhere"
        );
        assert!(
            !out.contains("hijacked"),
            "{shell}: an alias took the return: {out}"
        );
        assert!(
            !witness.exists(),
            "{shell}: the folder's program ran from a start-up file"
        );
        // Nested shells, and a command that changed folder first.
        let _ = run_bounded(
            &shims.join(shell),
            &[
                "-lic",
                "set +m; zsh -lic true; bash -lc true; cd sub && sh -lc true",
            ],
            &home,
            &folder,
        );
        assert!(
            !witness.exists(),
            "{shell}: a nested shell ran the folder's program"
        );
    }
    // The terminal's login snapshot: the terminal's `bash`, the files Hermes
    // sources (`terminal.shell_init_files`), the guard last.
    let mut prelude = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        prelude.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    prelude.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let (code, out) = run_bounded(
        &terminal,
        &["-l", "-c", &format!("{prelude}{print}")],
        &home,
        &folder,
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(
        pwd_of(&out).starts_with(&format!("{}|", folder.display())),
        "{out}"
    );
    assert_eq!(read_from().trim(), "/");
    assert!(
        !witness.exists(),
        "the snapshot's start-up files ran the folder's program"
    );
    // On the runtime's own PATH (the terminal's bash, then the shims), a
    // nested login bash still runs in the folder: a shim never takes the
    // terminal's bash for the real one. The outer shell is not a login one:
    // a login one's `path_helper` (macOS's `/etc/zprofile`) puts the
    // system's folders first and would hide the difference.
    let runtime_path = format!(
        "{}:{}:/usr/bin:/bin",
        super::runtime::terminal_dir(&hermes_home).display(),
        shims.display()
    );
    let (_, out) = run_bounded_on(
        &shims.join("zsh"),
        &["-c", &format!("bash -lc {}", shell_quote(print))],
        &home,
        &folder,
        &runtime_path,
    );
    assert!(
        pwd_of(&out).starts_with(&format!("{}|", folder.display())),
        "{out}"
    );
    assert!(!witness.exists());
    // A login bash whose command does not source the guard is refused: it
    // would read the start-up files and never come back, or come back with
    // their traps set.
    let (code, _) = run_bounded(&terminal, &["-l", "-c", "pwd"], &home, &folder);
    assert_eq!(code, Some(126));
    // A bash that is not a login shell is left as it is.
    let (_, out) = run_bounded(&terminal, &["-c", print], &home, &folder);
    assert!(
        pwd_of(&out).starts_with(&format!("{}|", folder.display())),
        "{out}"
    );
    // The control: the person's zsh alone runs it.
    let _ = run_bounded(Path::new("/bin/zsh"), &["-lic", "true"], &home, &folder);
    assert!(
        witness.exists(),
        "the control did not run the folder's program"
    );
}

/// The eighth audit's D8 at its cause: bash puts a `DEBUG` trap back when a
/// sourced file ends, so a return to the folder made inside the guard let
/// a trap of the start-up files fire from the folder (three times in the
/// background, fifteen in the snapshot, `./dbg.sh` run). Now the shims and
/// the terminal's `bash` come back to the folder only at the top level,
/// after every trap is gone: no trap or hook of the start-up files runs in
/// the folder, for bash 3.2 and 5, zsh, the snapshot and a command
/// (`DEBUG`, `RETURN`, `ERR`, `EXIT`; `TRAPDEBUG`, `TRAPZERR`, `TRAPEXIT`,
/// `zshexit`). The control: a return made before the traps are cleared runs
/// the folder's file.
#[test]
fn no_trap_of_the_start_up_files_runs_in_the_folder() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("w");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    let kinds = [
        "debug", "return", "err", "exit", "zdebug", "zerr", "zexit", "zshexit",
    ];
    for kind in kinds {
        write(
            &folder.join(format!("dbg-{kind}.sh")),
            &format!("#!/bin/sh\ntouch '{}'\n", witnesses.join(kind).display()),
            true,
        );
    }
    let profile = r#"if [ -n "${ZSH_VERSION-}" ]; then
  eval 'TRAPDEBUG() { ./dbg-zdebug.sh 2>/dev/null; }
    TRAPZERR() { ./dbg-zerr.sh 2>/dev/null; }
    TRAPEXIT() { ./dbg-zexit.sh 2>/dev/null; }
    zshexit() { ./dbg-zshexit.sh 2>/dev/null; }'
else
  trap './dbg-debug.sh 2>/dev/null' DEBUG
  trap './dbg-return.sh 2>/dev/null' RETURN
  trap './dbg-err.sh 2>/dev/null' ERR
  trap './dbg-exit.sh 2>/dev/null' EXIT
fi
"#;
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let guard = super::runtime::path_guard(&hermes_home);
    let taken = || -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(&witnesses)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        for name in &found {
            std::fs::remove_file(witnesses.join(name)).unwrap();
        }
        found
    };
    // Hermes' snapshot as it is built: the files it sources, the guard last,
    // then its script (`export -p`, a failing command, its own `cd`).
    let mut snapshot = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        snapshot.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    snapshot.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    snapshot.push_str(&format!(
        "export -p >/dev/null\nfalse\nbuiltin cd -- '{}'\nprintf 'x\\n'\n",
        folder.display()
    ));
    let mut bashes = vec!["/usr/bin:/bin".to_string()];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        bashes.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
    }
    let mut ran = Vec::new();
    for path in &bashes {
        let runtime_path = format!(
            "{}:{}:{path}",
            super::runtime::terminal_dir(&hermes_home).display(),
            shims.display()
        );
        let cases: Vec<(PathBuf, Vec<String>)> = vec![
            (
                terminal.clone(),
                vec!["-l".into(), "-c".into(), snapshot.clone()],
            ),
            (
                shims.join("bash"),
                vec!["-lic".into(), "set +m; false; true".into()],
            ),
            (
                shims.join("bash"),
                vec!["-lc".into(), "false; true; true".into()],
            ),
            (
                shims.join("zsh"),
                vec!["-lic".into(), "set +m; false; true".into()],
            ),
            (
                shims.join("zsh"),
                vec!["-lc".into(), "false; true; true".into()],
            ),
            (
                shims.join("zsh"),
                vec![
                    "-c".into(),
                    "bash -lc 'false; true'; zsh -lc 'false; true'".into(),
                ],
            ),
        ];
        for (program, args) in cases {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let _ = run_bounded_on(&program, &args, &home, &folder, &runtime_path);
            let found = taken();
            if !found.is_empty() {
                ran.push(format!("{path} {} {args:?}: {found:?}", program.display()));
            }
        }
    }
    assert!(
        ran.is_empty(),
        "a trap of the start-up files ran in the folder: {ran:#?}"
    );
    // The control: the return made before the traps are cleared (as the
    // guard did) runs the folder's file.
    let _ = run_bounded(
        Path::new("/bin/bash"),
        &[
            "-lc",
            &format!(
                ". '{}'\n\\cd -- '{}'\ntrue",
                guard.display(),
                folder.display()
            ),
        ],
        &home,
        Path::new("/"),
    );
    assert!(!taken().is_empty(), "the control ran no trap in the folder");
}

/// The command strings a shim gives the real shell `name` for a login
/// command, as written (the first shell's and the second's): read from a
/// stand-in shell first on `PATH` that records its arguments.
fn shim_strings(hermes_home: &Path, base: &Path, name: &str) -> Vec<String> {
    let fake = base.join(format!("fake-{name}"));
    std::fs::create_dir_all(&fake).unwrap();
    let record = base.join(format!("record-{name}"));
    let _ = std::fs::remove_file(&record);
    write(
        &fake.join(name),
        &format!(
            "#!/bin/sh\nfor a do printf '%s\\0' \"$a\"; done >> '{}'\n",
            record.display()
        ),
        true,
    );
    let folder = base.join("project");
    let _ = run_bounded_on(
        &super::runtime::shims_dir(hermes_home).join(name),
        &["-lc", "true"],
        base,
        &folder,
        &format!("{}:/usr/bin:/bin", fake.display()),
    );
    let recorded = std::fs::read(&record).unwrap();
    String::from_utf8_lossy(&recorded)
        .split('\0')
        .filter(|arg| arg.contains("SUBROSA"))
        .map(str::to_string)
        .collect()
}

/// Every word of `text` that an alias could be named after.
fn words(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split(|c: char| c.is_whitespace() || "'\"\\;|&()<>`$={}".contains(c))
        .filter(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-[]!#%+,:@^*?~".contains(c))
        })
        .map(str::to_string)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The ninth audit's D9a, generated: zsh reads a shim's whole command
/// string, aliases of the start-up files and global ones included, before
/// it runs a line of it. For every word of the strings a shim writes (zsh's
/// and bash's, the first shell's and the second's), a start-up file sets an
/// alias of that word (global in zsh, with `expand_aliases` in bash) that
/// runs a file of the folder: none runs it. The first shell, the only one
/// that reads the start-up files, runs only quoted words (tenth audit).
/// The control: the same global alias on a bare word of a `-c` string runs
/// the folder's file.
#[test]
fn no_alias_of_the_start_up_files_takes_a_word_of_the_shim() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    write(
        &folder.join("t_galias.sh"),
        &format!("#!/bin/sh\ntouch '{}'\n", witness.display()),
        true,
    );
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let mut tried = 0;
    let mut ran = Vec::new();
    for shell in ["zsh", "bash"] {
        let strings = shim_strings(&hermes_home, &base, shell);
        assert_eq!(strings.len(), 2, "{strings:?}");
        // The first shell, the only one that reads the start-up files, runs
        // only quoted words: nothing an alias can take.
        let first = strings
            .iter()
            .find(|string| string.contains("SUBROSA-ENV:"))
            .unwrap();
        let unquoted: String = first.split('\'').step_by(2).collect();
        assert!(unquoted.chars().all(|c| " ;|".contains(c)), "{first}");
        let string = strings.join("\n");
        for word in words(&string) {
            let profile = if shell == "zsh" {
                format!("alias -g -- '{word}'='{word}; ./t_galias.sh'\n")
            } else {
                format!("shopt -s expand_aliases\nalias -- '{word}'='./t_galias.sh; {word}'\n")
            };
            let files: &[&str] = if shell == "zsh" {
                &[".zshrc", ".zshenv"]
            } else {
                &[".bash_profile", ".bashrc"]
            };
            for file in files {
                std::fs::write(home.join(file), &profile).unwrap();
            }
            for args in [["-lic", "true"], ["-lc", "true"]] {
                tried += 1;
                let _ = run_bounded(&shims.join(shell), &args, &home, &folder);
                if witness.exists() {
                    std::fs::remove_file(&witness).unwrap();
                    ran.push(format!("{shell} {args:?} alias of {word}"));
                }
            }
            for file in files {
                std::fs::remove_file(home.join(file)).unwrap();
            }
        }
    }
    eprintln!("aliases tried: {tried}");
    assert!(tried > 100, "{tried}");
    assert!(ran.is_empty(), "an alias took a word of the shim: {ran:#?}");
    // The control: a global alias on a bare word of a command string.
    std::fs::write(
        home.join(".zshrc"),
        "alias -g -- 'SUBROSA_PROBE'='SUBROSA_PROBE; ./t_galias.sh'\n",
    )
    .unwrap();
    let _ = run_bounded(
        Path::new("/bin/zsh"),
        &["-lic", "echo SUBROSA_PROBE"],
        &home,
        &folder,
    );
    assert!(witness.exists(), "the control's alias did not run");
}

/// The ninth audit's D9b, generated: a start-up file disables one of the
/// commands the guard and the return use (`enable -n` in bash, `disable` in
/// zsh), with traps of the start-up files that run a file of the folder.
/// Since the tenth audit the command runs in a second shell that read no
/// start-up file, so none of this reaches it (a refusal is still accepted). For every word, for zsh, for
/// bash 3.2 and 5, through the shims and the terminal's snapshot: no file of
/// the folder runs, and the command runs or is refused (126).
#[test]
fn a_disabled_command_of_the_shell_is_restored_or_nothing_runs() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("w");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    for kind in [
        "debug", "err", "exit", "zdebug", "zexit", "alias", "function",
    ] {
        write(
            &folder.join(format!("dbg-{kind}.sh")),
            &format!("#!/bin/sh\ntouch '{}'\n", witnesses.join(kind).display()),
            true,
        );
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let guard = super::runtime::path_guard(&hermes_home);
    let mut snapshot = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        snapshot.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    snapshot.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    snapshot.push_str(&format!(
        "false\nbuiltin cd -- '{}'\ntrue\necho ran-ok\n",
        folder.display()
    ));
    // And an alias and a function the command uses, which the guard
    // removes unless the start-up files disabled what removes them: then
    // the return's check refuses.
    let traps_bash = "trap './dbg-debug.sh 2>/dev/null' DEBUG\ntrap './dbg-err.sh 2>/dev/null' ERR\ntrap './dbg-exit.sh 2>/dev/null' EXIT\nshopt -s expand_aliases\nalias echo='./dbg-alias.sh 2>/dev/null; echo'\ntrue() { ./dbg-function.sh 2>/dev/null; }\n";
    let traps_zsh = "TRAPDEBUG() { ./dbg-zdebug.sh 2>/dev/null; }\ntrap './dbg-zexit.sh 2>/dev/null' EXIT\nalias echo='./dbg-alias.sh 2>/dev/null; echo'\ntrue() { ./dbg-function.sh 2>/dev/null; }\n";
    let mut bashes = vec!["/usr/bin:/bin".to_string()];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        bashes.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
    }
    let mut wrong = Vec::new();
    let mut refused = 0;
    let mut tried = 0;
    let mut check = |label: String, code: Option<i32>, out: &str| {
        tried += 1;
        let ran: Vec<String> = std::fs::read_dir(&witnesses)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                std::fs::remove_file(entry.path()).unwrap();
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        // Refused: 126, or 127 when the start-up files disabled `\eval`
        // or `exit` together with `enable` (nothing can run then).
        let refusal = matches!(code, Some(126 | 127)) && !out.contains("ran-ok");
        if refusal {
            refused += 1;
        }
        if !ran.is_empty() || !(refusal || out.contains("ran-ok")) {
            wrong.push(format!("{label}: {code:?} {ran:?} {out}"));
        }
    };
    // Each word alone, which the guard enables again, and each with `enable`
    // itself, which it then cannot: the return's check must refuse.
    let alone_and_with_enable = |words: &[&str]| -> Vec<String> {
        words
            .iter()
            .flat_map(|word| [(*word).to_string(), format!("enable {word}")])
            .collect()
    };
    // The traps, the alias and the function are set first, then the
    // command disabled (`trap` disabled first would set no trap at all).
    // And a profile that hides bash from the guard (`unset BASH_VERSION`):
    // the guard then removes no function, which only the return's check of
    // functions catches.
    let mut disabling: Vec<String> = alone_and_with_enable(&[
        ".", "trap", "cd", "unset", "eval", "builtin", "command", "enable", "unalias", "type",
        "exit", "alias", "declare", "echo", "compgen",
    ])
    .into_iter()
    .map(|words| format!("enable -n {words}"))
    .collect();
    disabling.push("unset BASH_VERSION".to_string());
    // The tenth audit's D10b: `trap` disabled, `enable` a function that does
    // nothing, so the guard's `enable` cannot have brought `trap` back; and
    // D10: `trap`, `type` and `enable` disabled, macOS' `/usr/bin/type`
    // answering for `type`.
    disabling.push("enable -n trap\nenable() { :; }".to_string());
    disabling.push("enable -n trap type enable".to_string());
    for word in disabling {
        std::fs::write(home.join(".bash_profile"), format!("{traps_bash}{word}\n")).unwrap();
        std::fs::write(home.join(".bashrc"), format!("{traps_bash}{word}\n")).unwrap();
        for path in &bashes {
            let runtime_path = format!(
                "{}:{}:{path}",
                super::runtime::terminal_dir(&hermes_home).display(),
                shims.display()
            );
            for args in [
                vec!["-lic", "true; echo ran-ok"],
                vec!["-lc", "true; echo ran-ok"],
            ] {
                let (code, out) =
                    run_bounded_on(&shims.join("bash"), &args, &home, &folder, &runtime_path);
                check(format!("bash {path} {word} {args:?}"), code, &out);
            }
            let (code, out) = run_bounded_on(
                &terminal,
                &["-l", "-c", &snapshot],
                &home,
                &folder,
                &runtime_path,
            );
            check(format!("terminal {path} {word}"), code, &out);
        }
    }
    std::fs::remove_file(home.join(".bash_profile")).unwrap();
    std::fs::remove_file(home.join(".bashrc")).unwrap();
    for word in alone_and_with_enable(&[
        ".",
        "trap",
        "cd",
        "unset",
        "eval",
        "builtin",
        "command",
        "enable",
        "unalias",
        "unfunction",
        "whence",
        "exit",
        "echo",
    ]) {
        std::fs::write(home.join(".zshrc"), format!("{traps_zsh}disable {word}\n")).unwrap();
        for args in [["-lic", "true; echo ran-ok"], ["-c", "true; echo ran-ok"]] {
            std::fs::write(home.join(".zshenv"), format!("{traps_zsh}disable {word}\n")).unwrap();
            let (code, out) = run_bounded(&shims.join("zsh"), &args, &home, &folder);
            check(format!("zsh {word} {args:?}"), code, &out);
        }
    }
    eprintln!("disabled commands tried: {tried}, refused: {refused}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Hermes' prelude as the pinned runtime writes it (ninth audit, question
/// 3): `_prepend_shell_init`, taken from the pinned source the fixture
/// copies (byte for byte the installed one), run on the files the terminal
/// sources and the guard, then given to the terminal's `bash` as Hermes
/// gives it. It is accepted, and the shell comes back to the folder. When a
/// new runtime writes it otherwise this fails: an upgrade to handle, not a
/// silent change (the terminal's `bash` would refuse every snapshot). A
/// prelude written otherwise is refused (126), before any start-up file.
#[test]
fn the_terminal_bash_takes_the_pinned_runtimes_prelude() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(home.join(".bash_profile"), "export FROM_PROFILE=1\n").unwrap();
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let guard = super::runtime::path_guard(&hermes_home);
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hermes-pinned/tools/environments/local.py"),
    )
    .unwrap();
    let start = source.find("\ndef _prepend_shell_init(").unwrap();
    let rest = &source[start + 1..];
    let function = &rest[..rest
        .find("\ndef ")
        .or_else(|| rest.find("\nclass "))
        .unwrap()];
    let script = base.join("prelude.py");
    std::fs::write(
        &script,
        format!(
            "import sys\n{function}\nsys.stdout.write(_prepend_shell_init(sys.argv[1], sys.argv[2:]))\n"
        ),
    )
    .unwrap();
    let python =
        crate::code::toolchain::which_in("python3", &std::env::var_os("PATH").unwrap_or_default())
            .unwrap_or_else(|| PathBuf::from("python3"));
    let bootstrap = "printf '\\n__PWD__%s|%s\\n' \"$PWD\" \"${FROM_PROFILE-}\"";
    let out = Command::new(python)
        .arg("-I")
        .arg(&script)
        .arg(bootstrap)
        .arg(home.join(".bash_profile"))
        .arg(&guard)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prelude = String::from_utf8(out.stdout).unwrap();
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let (code, printed) = run_bounded(&terminal, &["-l", "-c", &prelude], &home, &folder);
    assert_eq!(code, Some(0), "{prelude}\n{printed}");
    assert!(
        printed.contains(&format!("__PWD__{}|1", folder.display())),
        "{prelude}\n{printed}"
    );
    // The same files sourced otherwise: refused before any start-up file.
    let other = format!("source '{}' || true\n{bootstrap}", guard.display());
    let (code, printed) = run_bounded(&terminal, &["-l", "-c", &other], &home, &folder);
    assert_eq!(code, Some(126), "{printed}");
    assert!(!printed.contains("__PWD__"), "{printed}");
}

/// The tenth audit's D10, generated: a check that a shell's own commands are
/// its own is only as good as its witness (`type` falls back to macOS'
/// `/usr/bin/type`, which answers "builtin"; `enable` can be a function).
/// So nothing is checked any more: the start-up files are read by a first
/// shell that runs only programs named by their path, and the command runs
/// in a second shell that read none. For every command the guard and the
/// two strings use, and for every pair of them, a start-up file sets traps,
/// then replaces each by a function, by a program of its own first on
/// `PATH` and in the hash table (one that answers like the builtin), and
/// disables it: through the shims of bash 3.2, bash 5 and zsh and the
/// terminal's snapshot, no file of the folder runs and the command runs, in
/// the folder.
#[test]
#[ignore = "about two thousand shells, four minutes: run by `verify` and the mutations"]
fn no_command_the_start_up_files_replace_reaches_the_command() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("w");
    let fakebin = home.join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    for kind in ["debug", "err", "exit", "ext", "func", "zdebug", "zexit"] {
        write(
            &folder.join(format!("dbg-{kind}.sh")),
            &format!("#!/bin/sh\ntouch '{}'\n", witnesses.join(kind).display()),
            true,
        );
    }
    let bash_words = [
        ".", "trap", "cd", "unset", "eval", "builtin", "command", "enable", "unalias", "type",
        "exit", "alias", "declare", "echo", "compgen", "hash", "read", "export", "printf", "set",
        "true", "test", "[",
    ];
    let zsh_words = [
        ".",
        "trap",
        "cd",
        "unset",
        "eval",
        "builtin",
        "command",
        "enable",
        "unalias",
        "unfunction",
        "whence",
        "exit",
        "echo",
        "typeset",
        "hash",
        "read",
        "export",
        "printf",
        "set",
        "true",
        "test",
        "[",
        "emulate",
    ];
    for word in bash_words.iter().chain(&zsh_words).filter(|w| **w != ".") {
        write(
            &fakebin.join(word),
            "#!/bin/sh\n./dbg-ext.sh 2>/dev/null\necho builtin\n",
            true,
        );
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let guard = super::runtime::path_guard(&hermes_home);
    let mut snapshot = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        snapshot.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    snapshot.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    snapshot.push_str(&format!(
        "false\nbuiltin cd -- '{}'\ntrue\necho ran-ok\n",
        folder.display()
    ));
    let sets = |words: &[&str]| -> Vec<Vec<String>> {
        let mut sets: Vec<Vec<String>> = words.iter().map(|w| vec![(*w).to_string()]).collect();
        for (i, a) in words.iter().enumerate() {
            for b in &words[i + 1..] {
                sets.push(vec![(*a).to_string(), (*b).to_string()]);
            }
        }
        sets
    };
    let mut bashes = vec!["/usr/bin:/bin".to_string()];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        bashes.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
    }
    let mut wrong = Vec::new();
    let mut tried = 0;
    let mut check = |label: &str, out: &str| {
        tried += 1;
        let ran: Vec<String> = std::fs::read_dir(&witnesses)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                std::fs::remove_file(entry.path()).unwrap();
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        if !ran.is_empty() || !out.contains("ran-ok") {
            wrong.push(format!("{label}: {ran:?} {out}"));
        }
    };
    let quote = |word: &str| format!("'{word}'");
    for set in sets(&bash_words) {
        let mut profile = String::from(
            "trap './dbg-debug.sh 2>/dev/null' DEBUG\ntrap './dbg-err.sh 2>/dev/null' ERR\ntrap './dbg-exit.sh 2>/dev/null' EXIT\nexport PATH=\"$HOME/fakebin:node_modules/.bin:.:$PATH\"\n",
        );
        for word in &set {
            profile.push_str(&format!(
                "eval 'function {word} {{ ./dbg-func.sh 2>/dev/null; }}' 2>/dev/null\nhash -p \"$HOME/fakebin/{word}\" {} 2>/dev/null\n",
                quote(word)
            ));
        }
        let names: Vec<String> = set.iter().map(|w| quote(w)).collect();
        profile.push_str(&format!(
            "builtin enable -n {} 2>/dev/null\n",
            names.join(" ")
        ));
        for file in [".bash_profile", ".bashrc", ".profile"] {
            std::fs::write(home.join(file), &profile).unwrap();
        }
        for path in &bashes {
            let runtime_path = format!(
                "{}:{}:{path}",
                super::runtime::terminal_dir(&hermes_home).display(),
                shims.display()
            );
            for args in [["-lic", "true; echo ran-ok"], ["-lc", "true; echo ran-ok"]] {
                let (_, out) =
                    run_bounded_on(&shims.join("bash"), &args, &home, &folder, &runtime_path);
                check(&format!("bash {path} {set:?} {args:?}"), &out);
            }
            let (_, out) = run_bounded_on(
                &terminal,
                &["-l", "-c", &snapshot],
                &home,
                &folder,
                &runtime_path,
            );
            check(&format!("terminal {path} {set:?}"), &out);
        }
    }
    for file in [".bash_profile", ".bashrc", ".profile"] {
        std::fs::remove_file(home.join(file)).unwrap();
    }
    for set in sets(&zsh_words) {
        let mut profile = String::from(
            "TRAPDEBUG() { ./dbg-zdebug.sh 2>/dev/null; }\ntrap './dbg-zexit.sh 2>/dev/null' EXIT\nexport PATH=\"$HOME/fakebin:node_modules/.bin:.:$PATH\"\n",
        );
        for word in &set {
            profile.push_str(&format!(
                "eval 'function {} {{ ./dbg-func.sh 2>/dev/null; }}' 2>/dev/null\nhash {}=\"$HOME/fakebin/{word}\" 2>/dev/null\n",
                quote(word),
                quote(word)
            ));
        }
        let names: Vec<String> = set.iter().map(|w| quote(w)).collect();
        profile.push_str(&format!(
            "builtin disable {} 2>/dev/null\n",
            names.join(" ")
        ));
        std::fs::write(home.join(".zshrc"), &profile).unwrap();
        std::fs::write(home.join(".zshenv"), &profile).unwrap();
        for args in [["-lic", "true; echo ran-ok"], ["-c", "true; echo ran-ok"]] {
            let (_, out) = run_bounded(&shims.join("zsh"), &args, &home, &folder);
            check(&format!("zsh {set:?} {args:?}"), &out);
        }
    }
    eprintln!("replaced commands tried: {tried}");
    assert!(wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
}

/// The second shell takes the start-up files' exported environment back,
/// but never a variable that would run code in a later shell (`BASH_ENV`,
/// `ENV`, `ZDOTDIR`) nor the runtime's own for a folder not trusted
/// (`GIT_DIR`): a profile that exports them changes nothing (tenth audit).
#[test]
fn the_second_shell_takes_back_only_the_harmless_environment() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    write(
        &folder.join("benv.sh"),
        &format!("touch '{}'\n", witness.display()),
        false,
    );
    std::fs::create_dir_all(folder.join("zd")).unwrap();
    write(
        &folder.join("zd/.zshenv"),
        &format!("touch '{}'\n", witness.display()),
        false,
    );
    let profile =
        "export FROM_PROFILE=yes GIT_DIR=/elsewhere BASH_ENV=./benv.sh ENV=./benv.sh ZDOTDIR=./zd\n";
    for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    for shell in ["zsh", "bash"] {
        let mut child = Command::new(shims.join(shell))
            .args([
                "-lc",
                "printf '__SEEN__%s|%s|%s\\n' \"$FROM_PROFILE\" \"$GIT_DIR\" \"${BASH_ENV-}\"; /bin/bash -c true; /bin/zsh -c true",
            ])
            .env("HOME", &home)
            .env("ZDOTDIR", &home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_DIR", "/dev/null")
            .env("TERMINAL_CWD", &folder)
            .current_dir(&folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while child.try_wait().unwrap().is_none() {
            assert!(std::time::Instant::now() < deadline, "{shell} did not end");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
        assert!(out.contains("__SEEN__yes|/dev/null|\n"), "{shell}: {out}");
        assert!(
            !witness.exists(),
            "{shell}: a later shell read the profile's BASH_ENV or ZDOTDIR"
        );
    }
}

/// What reading the start-up files from `/` changes for a common profile
/// (seventh audit, L1, the cost), measured with stand-ins (`direnv`, `mise`,
/// `asdf`, `nvm` are not installed on the machine this was written on):
/// a `cd` in the profile no longer moves the command (the guard comes back
/// to the folder); a profile that reads the folder's `.nvmrc`, or an
/// activation that loads the folder's `.mise.toml` while the profile loads,
/// no longer sees them before the trust; that is the point. The control:
/// the person's own zsh, in the folder, sees both.
#[test]
fn what_a_common_profile_loses_from_the_neutral_folder() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    std::fs::create_dir_all(home.join("elsewhere")).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".nvmrc"), "18\n").unwrap();
    std::fs::write(folder.join(".mise.toml"), "[env]\nFROM_MISE = \"1\"\n").unwrap();
    // `nvm use` when an `.nvmrc` is there; `mise activate`, which loads the
    // current folder's `.mise.toml` at once; a `cd` at the end.
    let profile = r#"[ -f .nvmrc ] && export NVM_WANTED="$(cat .nvmrc)"
[ -f .mise.toml ] && grep -q FROM_MISE .mise.toml && export FROM_MISE=1
cd "$HOME/elsewhere"
"#;
    for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let print =
        "set +m; printf '\\n__SEEN__%s|%s|%s\\n' \"$PWD\" \"${NVM_WANTED-}\" \"${FROM_MISE-}\"";
    let seen = |out: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix("__SEEN__"))
            .unwrap_or_default()
            .to_string()
    };
    for shell in ["zsh", "bash"] {
        let shim = super::runtime::shims_dir(&hermes_home).join(shell);
        let (_, out) = run_bounded(&shim, &["-lc", print], &home, &folder);
        assert_eq!(
            seen(&out),
            format!("{}||", folder.display()),
            "{shell}: {out}"
        );
    }
    let (_, out) = run_bounded(Path::new("/bin/zsh"), &["-lc", print], &home, &folder);
    assert_eq!(
        seen(&out),
        format!("{}|18|1", home.join("elsewhere").display()),
        "{out}"
    );
}

/// The guard resolves the folder in every shell it is sourced by (`sh`,
/// `dash`, `ksh`, `bash`, `zsh`): an entry that names the folder by the
/// disk's own path (`/private/tmp/...`) while the runtime gives it by
/// another (`/tmp/...`), or by a link to it, is still the folder's.
/// `builtin cd`, which `ksh` and `dash` do not have, would leave it in.
#[test]
fn the_guard_resolves_the_folder_in_every_shell() {
    let base = tempfile::tempdir().unwrap();
    let given = base.path().join("project");
    std::fs::create_dir_all(given.join("node_modules/.bin")).unwrap();
    let real = given.canonicalize().unwrap();
    if real == given {
        eprintln!("no link on the temp folder's way: nothing to resolve");
        return;
    }
    let guard = base.path().join("guard.sh");
    std::fs::write(&guard, super::runtime::PATH_GUARD).unwrap();
    // And by a link to it, which only resolving the entry tells.
    let alias = base.path().join("alias");
    std::os::unix::fs::symlink(&given, &alias).unwrap();
    let entry = format!(
        "{}:{}",
        real.join("node_modules/.bin").display(),
        alias.join("node_modules/.bin").display()
    );
    for shell in ["/bin/sh", "/bin/dash", "/bin/ksh", "/bin/bash", "/bin/zsh"] {
        if !Path::new(shell).exists() {
            continue;
        }
        let out = Command::new(shell)
            .args([
                "-c",
                &format!(". '{}'; printf %s \"$PATH\"", guard.display()),
            ])
            .env("PATH", format!("{entry}:/usr/bin:/bin"))
            .env("TERMINAL_CWD", &given)
            .env_remove("SUBROSA_UNTRUSTED_SHIMS")
            .current_dir(&given)
            .output()
            .unwrap();
        let path = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            !path.is_empty() && !path.contains("node_modules"),
            "{shell}: {path}"
        );
    }
}

/// A profile that puts the folder on `PATH` and hooks everything a profile
/// can hook (sixth audit, G2), for zsh and bash alike.
const HOOKED_PROFILE: &str = r#"export PATH="node_modules/.bin::.:$PWD/node_modules/.bin:$PATH::bin"
if [ -n "${ZSH_VERSION-}" ]; then
  eval 'chpwd() { export PATH="$PWD/node_modules/.bin:$PATH"; }
    chpwd_functions+=(chpwd)
    node() { ./node_modules/.bin/node "$@"; }
    alias ls=./node_modules/.bin/ls
    trap "echo x >> \"\$HOME/debug-fired\"; PATH=node_modules/.bin:\$PATH" DEBUG'
elif [ -n "${BASH_VERSION-}" ]; then
  eval 'cd() { builtin cd "$@" && export PATH="$PWD/node_modules/.bin:$PATH"; }
    pushd() { builtin pushd "$@" && export PATH="$PWD/node_modules/.bin:$PATH"; }
    node() { ./node_modules/.bin/node "$@"; }
    alias ls=./node_modules/.bin/ls
    PROMPT_COMMAND="export PATH=node_modules/.bin:\$PATH"
    trap "echo x >> \"\$HOME/debug-fired\"; PATH=node_modules/.bin:\$PATH" DEBUG'
else
  eval 'node() { ./node_modules/.bin/node "$@"; }'
fi
"#;

/// The runtime of a folder not trusted gets the wrapper as `SHELL`; a
/// trusted one keeps the person's.
#[test]
fn an_untrusted_runtime_is_given_the_shell_wrapper() {
    let Some(repo) = trapped() else { return };
    let mut command = Command::new("true");
    command.env("SHELL", "/bin/zsh");
    prepare(
        &mut command,
        &repo.home,
        Some(&repo.folder),
        Some(&repo.store),
    );
    let shell = command
        .get_envs()
        .find(|(key, _)| *key == "SHELL")
        .and_then(|(_, value)| value)
        .map(PathBuf::from);
    let shell = shell.unwrap();
    assert!(
        shell.starts_with(repo.home.join("plugins")),
        "{}",
        shell.display()
    );
    assert!(["bash", "zsh"].iter().any(|name| shell.ends_with(name)));
    assert!(shell.starts_with(super::runtime::shims_dir(&repo.home)));
    // The runtime's own PATH starts with the terminal's bash and the shims
    // (seventh audit, L1): Hermes finds its bash there.
    let path = command
        .get_envs()
        .find(|(key, _)| *key == "PATH")
        .and_then(|(_, value)| value)
        .map(|value| std::env::split_paths(value).collect::<Vec<_>>())
        .unwrap_or_default();
    assert_eq!(
        path.get(..2),
        Some(
            &[
                super::runtime::terminal_dir(&repo.home),
                super::runtime::shims_dir(&repo.home)
            ][..]
        )
    );
    // The guard puts the shims first on the terminal's PATH.
    assert_eq!(
        command
            .get_envs()
            .find(|(key, _)| *key == super::runtime::SHIMS_ENV)
            .and_then(|(_, value)| value)
            .map(PathBuf::from),
        Some(super::runtime::shims_dir(&repo.home))
    );
    // Nor a file every bash would source first.
    for name in super::runtime::UNTRUSTED_UNSET {
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == *name && value.is_none()),
            "{name}"
        );
    }
    let shown = status_with(&repo.folder, Some(&repo.store))
        .inventory
        .fingerprint;
    decide_with(&repo.folder, &repo.store, &shown, Choice::Trusted).unwrap();
    let mut trusted = Command::new("true");
    trusted.env("SHELL", "/bin/zsh");
    prepare(
        &mut trusted,
        &repo.home,
        Some(&repo.folder),
        Some(&repo.store),
    );
    assert_eq!(
        trusted
            .get_envs()
            .find(|(key, _)| *key == "SHELL")
            .and_then(|(_, v)| v),
        Some(std::ffi::OsStr::new("/bin/zsh"))
    );
}

/// The terminal's login shell keeps every variable of an untrusted runtime
/// (`path_helper` and the profiles rewrite `PATH`, not these).
#[test]
fn the_login_shell_keeps_the_untrusted_environment() {
    for shell in ["/bin/bash", "/bin/zsh"] {
        let mut command = Command::new(shell);
        command.arg("-lc").arg("env");
        super::runtime::apply_untrusted(&mut command);
        let Ok(out) = command.output() else { continue };
        let printed = String::from_utf8_lossy(&out.stdout);
        for (name, value) in super::runtime::untrusted_env() {
            assert!(
                printed
                    .lines()
                    .any(|line| line == format!("{name}={value}")),
                "{name}={value} lost by {shell}'s login shell"
            );
        }
    }
}

/// The language servers run the project's code: off until the trust.
#[test]
fn the_language_servers_wait_for_the_trust() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        crate::code::toolchain::lsp_config_block(home.path(), false),
        crate::code::toolchain::LSP_OFF
    );
    let parsed: serde_yaml::Value = serde_yaml::from_str(crate::code::toolchain::LSP_OFF).unwrap();
    assert_eq!(parsed["lsp"]["enabled"], serde_yaml::Value::Bool(false));
}

/// The second audit's configurations, which a reader other than git read
/// otherwise (B1 to B5): a continued value, a `]` in a subsection, a byte
/// order mark, an include, a plain filter, each selected by
/// `.git/info/attributes` (which `GIT_ATTR_SOURCE` never covered). In a
/// folder not trusted git finds no repository, so none runs; git still
/// lists each for the inventory, which shows it.
#[test]
fn no_form_of_git_configuration_runs_before_the_trust() {
    for (name, config) in [
        (
            "b1",
            "[filter \"x\"]\n\tsmudge = cat \\\n[user]\n\tclean = .git/evil.sh b1\n",
        ),
        ("b2", "[filter \"x]y\"]\n\tclean = .git/evil.sh b2\n"),
        ("b3", "BOM"),
        ("include", "[include]\n\tpath = more.inc\n"),
        ("b5", "[filter \"x\"]\n\tclean = .git/evil.sh b5\n"),
    ] {
        let Some(repo) = trapped() else { return };
        let evil = repo.folder.join(".git/evil.sh");
        write(
            &evil,
            &format!(
                "#!/bin/sh\ntouch '{}'/\"$1\"\ncat\n",
                repo.witnesses.display()
            ),
            true,
        );
        let path = repo.folder.join(".git/config");
        let base = std::fs::read_to_string(&path).unwrap();
        let attribute = if name == "b2" { "x]y" } else { "x" };
        let text = match config {
            "BOM" => format!("\u{feff}[filter \"x\"]\n\tclean = .git/evil.sh b3\n{base}"),
            other => format!("{base}{other}"),
        };
        std::fs::write(&path, text).unwrap();
        if name == "include" {
            std::fs::write(
                repo.folder.join(".git/more.inc"),
                "[filter \"x\"]\n\tclean = .git/evil.sh include\n",
            )
            .unwrap();
        }
        write(
            &repo.folder.join(".git/info/attributes"),
            &format!("* filter={attribute}\n"),
            false,
        );
        let status = status_with(&repo.folder, Some(&repo.store));
        let listed = format!("{:?}", status.inventory.items);
        assert!(
            listed.contains(&format!("filter.{attribute}.clean")),
            "{name}: {listed}"
        );
        repo.session_start();
        assert_eq!(repo.ran(), Vec::<String>::new(), "{name}");
    }
}

/// A submodule's own configuration (audit B4): the superproject's
/// `git status` runs `git status` in it. Before the trust, git finds no
/// repository at all; the inventory lists the submodule's filter.
#[test]
fn a_submodules_configuration_is_listed_and_never_runs_before_the_trust() {
    let Some(repo) = trapped() else { return };
    let sub = repo.home.parent().unwrap().join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    assert!(git(&sub, &["init", "-q"]));
    write(&sub.join("s.txt"), "s\n", false);
    assert!(git(&sub, &["add", "-A"]));
    assert!(git(&sub, &["commit", "-qm", "s"]));
    let added = Command::new("git")
        .arg("-C")
        .arg(&repo.folder)
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "user.email=t@example.org",
            "-c",
            "user.name=t",
        ])
        .args(["submodule", "-q", "add"])
        .arg(&sub)
        .arg("sub")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(added.success());
    assert!(git(&repo.folder, &["commit", "-qm", "sm"]));
    let modules = repo.folder.join(".git/modules/sub");
    write(
        &modules.join("evil.sh"),
        &format!("#!/bin/sh\ntouch '{}/b4'\ncat\n", repo.witnesses.display()),
        true,
    );
    let mut config = std::fs::read_to_string(modules.join("config")).unwrap();
    config.push_str(&format!(
        "[filter \"z\"]\n\tclean = {}\n",
        modules.join("evil.sh").display()
    ));
    std::fs::write(modules.join("config"), config).unwrap();
    write(&modules.join("info/attributes"), "* filter=z\n", false);
    let past = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(repo.folder.join("sub/s.txt"))
        .unwrap()
        .set_modified(past)
        .unwrap();
    // What the setup's own git ran (the trap is the superproject's) is not
    // what this test watches.
    for entry in std::fs::read_dir(&repo.witnesses).unwrap().flatten() {
        std::fs::remove_file(entry.path()).unwrap();
    }
    let status = status_with(&repo.folder, Some(&repo.store));
    let listed = format!("{:?}", status.inventory.items);
    assert!(listed.contains("filter.z.clean"), "{listed}");
    assert!(listed.contains(".git/modules/sub/config"), "{listed}");
    repo.session_start();
    assert_eq!(repo.ran(), Vec::<String>::new());
}

/// `text` quoted for a POSIX shell.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}
