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
/// `TERMINAL_CWD`; a folder's plugins never load; git is disarmed only in a
/// folder not trusted.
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
    assert!(env(&command, "GIT_ATTR_SOURCE").is_some());
    let keys: Vec<String> = command
        .get_envs()
        .filter(|(key, _)| key.to_string_lossy().starts_with("GIT_CONFIG_KEY_"))
        .filter_map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        .collect();
    for key in [
        "core.hooksPath",
        "filter.trap.clean",
        "filter.trap.smudge",
        "diff.trap.textconv",
    ] {
        assert!(keys.contains(&key.to_string()), "{key}: {keys:?}");
    }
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
    assert!(env(&trusted, "GIT_ATTR_SOURCE").is_none());
    assert!(env(&trusted, "GIT_CONFIG_COUNT").is_none());
    assert!(still(Some(&spawned), Some(&repo.folder), Some(&repo.store)));
    // A runtime this process did not record is taken as untrusted.
    assert!(!still(None, Some(&repo.folder), Some(&repo.store)));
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

/// A SHA-256 repository has its own empty tree: the attributes' source is
/// taken in the repository's format, or `git add` fails there.
#[test]
fn git_disarmed_still_works_in_a_sha256_repository() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    std::fs::create_dir_all(&folder).unwrap();
    if !git(&folder, &["init", "-q", "--object-format=sha256"]) {
        eprintln!("git without SHA-256: skipped");
        return;
    }
    write(&folder.join("a.txt"), "a\n", false);
    let status = status_with(&folder, None);
    assert_eq!(
        status.inventory.git.object_format.as_deref(),
        Some("sha256")
    );
    let mut add = Command::new("git");
    add.arg("-C").arg(&folder).args(["add", "a.txt"]);
    prepare(&mut add, &base.join("home"), Some(&folder), None);
    assert!(
        add.status().unwrap().success(),
        "git add in a SHA-256 repository"
    );
}

/// An inventory that is not complete cannot be disarmed key by key (an
/// `include` names drivers no one read): git finds no repository there at
/// all, and nothing of it runs (security review, failing closed).
#[test]
fn git_finds_no_repository_in_a_folder_it_cannot_disarm() {
    let Some(repo) = trapped() else { return };
    // The trap's filter moves to an included file the inventory never reads.
    let config = std::fs::read_to_string(repo.folder.join(".git/config")).unwrap();
    let config = config.replace(
        "[filter \"trap\"]\n\tclean = .git/trap.sh\n\tsmudge = .git/trap.sh\n",
        "[include]\n\tpath = trap.inc\n",
    );
    std::fs::write(repo.folder.join(".git/config"), config).unwrap();
    std::fs::write(
        repo.folder.join(".git/trap.inc"),
        "[filter \"trap\"]\n\tclean = .git/trap.sh\n\tsmudge = .git/trap.sh\n",
    )
    .unwrap();
    assert_eq!(
        status_with(&repo.folder, Some(&repo.store))
            .inventory
            .incomplete,
        Some("git_include")
    );
    let mut status = Command::new("git");
    status
        .arg("-C")
        .arg(&repo.folder)
        .args(["status", "--porcelain=2", "--branch"]);
    prepare(
        &mut status,
        &repo.home,
        Some(&repo.folder),
        Some(&repo.store),
    );
    let out = status.output().unwrap();
    assert!(!out.status.success(), "git found the repository");
    assert_eq!(repo.ran(), Vec::<String>::new());
}
