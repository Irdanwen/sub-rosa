//! L362: the git layer under Windows. `std::fs::canonicalize` answers a
//! verbatim path (`\\?\C:\...`); the layer used it in five places, for the
//! folder it locates, a `.git` file's target, a worktree's own file, a
//! `commondir` and a view's folder. These tests run a real git in a real
//! repository and a real linked worktree.
use super::*;

fn git_in(folder: &Path, args: &[&str]) -> bool {
    test_git()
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
        .map(|o| {
            if !o.status.success() {
                println!("git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            }
            o.status.success()
        })
        .unwrap_or(false)
}

fn plain(path: &Path) -> bool {
    !path.to_string_lossy().starts_with(r"\\?\")
}

/// A repository with one commit, and a linked worktree of it.
fn repository(base: &Path) -> (PathBuf, PathBuf) {
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    assert!(git_in(&repo, &["init"]));
    std::fs::write(repo.join("a.txt"), "alpha\n").unwrap();
    assert!(git_in(&repo, &["add", "."]));
    assert!(git_in(&repo, &["commit", "-m", "one"]));
    let wt = base.join("wt");
    assert!(git_in(
        &repo,
        &["worktree", "add", wt.to_str().unwrap(), "-b", "other"]
    ));
    (repo, wt)
}

/// The fact the layer rested on without saying it: the standard library
/// answers a verbatim path under Windows.
#[test]
fn the_standard_canonical_path_is_verbatim_here() {
    let dir = tempfile::tempdir().unwrap();
    let verbatim = std::fs::canonicalize(dir.path()).unwrap();
    assert!(
        !plain(&verbatim),
        "std's canonicalize answers a verbatim path here: {}",
        verbatim.display()
    );
}

#[test]
fn a_repository_and_its_worktree_are_located_in_plain_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, wt) = repository(dir.path());
    for folder in [&repo, &wt] {
        let location = inspect(folder).unwrap_or_else(|why| panic!("{folder:?}: {why:?}"));
        for path in [&location.toplevel, &location.git_dir, &location.common_dir] {
            assert!(plain(path), "{}", path.display());
        }
        // The same place as the folder asked about, whatever the spelling.
        assert_eq!(
            std::fs::canonicalize(&location.toplevel).unwrap(),
            std::fs::canonicalize(folder).unwrap()
        );
    }
    let linked = inspect(&wt).unwrap();
    let main = inspect(&repo).unwrap();
    assert_eq!(
        linked.common_dir, main.git_dir,
        "a worktree shares the main git folder"
    );
    assert!(linked.git_dir.ends_with("worktrees\\wt") || linked.git_dir.ends_with("worktrees/wt"));
}

#[test]
fn git_reads_through_a_view_of_a_repository_and_of_its_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, wt) = repository(dir.path());
    let data = dir.path().join("data");
    for folder in [&repo, &wt] {
        let view = View::open(folder, false, &data)
            .unwrap_or_else(|| panic!("no view opens on {}", folder.display()));
        assert!(plain(&view.toplevel) && plain(&view.folder));
        let listed = output(view.command().args(["ls-files"])).unwrap();
        assert!(
            listed.status.success(),
            "{}: {}",
            folder.display(),
            String::from_utf8_lossy(&listed.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&listed.stdout).trim(), "a.txt");
        let head = output(view.command().args(["rev-parse", "--verify", "HEAD"])).unwrap();
        assert!(head.status.success());
    }
}

/// What the other layers do with a location: git run with its `GIT_DIR` and
/// `GIT_WORK_TREE` (`on_repository`, the panel's and the timeline's). Git
/// answers "not a git repository" to a verbatim `GIT_DIR` (exit 128), so
/// every command of a repository found by `canonicalize` failed.
#[test]
fn git_runs_on_the_repository_the_layer_found() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, wt) = repository(dir.path());
    for folder in [&repo, &wt] {
        let location = inspect(folder).unwrap();
        let listed = output(on_repository(&location, None, &[], false).arg("ls-files")).unwrap();
        assert!(
            listed.status.success(),
            "{}: exit {:?}: {}",
            folder.display(),
            listed.status.code(),
            String::from_utf8_lossy(&listed.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&listed.stdout).trim(), "a.txt");
        let status =
            output(on_repository(&location, None, &[], false).args(["status", "--short"])).unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
    }
}

/// The configuration file git is given through `GIT_CONFIG_GLOBAL` is named
/// plainly: git answers "unknown error occurred while reading the
/// configuration files" to a verbatim path (the panel's identity file, made
/// under a data folder `canonicalize` had spelled so).
#[test]
fn a_configuration_file_is_given_to_git_by_its_plain_path() {
    let dir = tempfile::tempdir().unwrap();
    let verbatim = dir.path().canonicalize().unwrap();
    assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
    let file = verbatim.join("identity-config");
    std::fs::write(&file, "[user]\n\tname = Someone\n").unwrap();
    // The spelling itself.
    assert!(!plain_path(&file).to_string_lossy().starts_with(r"\\?\"));
    assert_eq!(plain_path(&file).canonicalize().unwrap(), file);
    // What git is given, and what git makes of it.
    let command = base(Some(&file), &[], &Jail::none());
    let given = command
        .get_envs()
        .find(|(name, _)| *name == "GIT_CONFIG_GLOBAL")
        .and_then(|(_, value)| value.map(std::path::PathBuf::from))
        .unwrap();
    assert!(!given.to_string_lossy().starts_with(r"\\?\"), "{given:?}");
    let read = output(
        base(Some(&file), &[], &Jail::none())
            .env_remove("GIT_DIR")
            .current_dir(dir.path())
            .args(["config", "--global", "--get", "user.name"]),
    )
    .unwrap();
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&read.stdout).trim(), "Someone");
}

/// A data folder spelled verbatim (what `std::fs::canonicalize` gives, and
/// what a caller that used it hands down) still gives git a plain `GIT_DIR`:
/// the view of a repository opens and reads, and a bare store answers
/// instead of "not in a git directory" (L362, review under Windows).
#[test]
fn a_verbatim_data_folder_still_gives_git_a_plain_git_dir() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, _wt) = repository(dir.path());
    let data = std::fs::canonicalize(dir.path()).unwrap().join("data");
    assert!(!plain(&data), "the test needs a verbatim spelling");
    let view = View::open(&repo, false, &data).expect("a view opens under a verbatim data folder");
    let listed = output(view.command().args(["ls-files"])).unwrap();
    assert!(listed.status.success());
    assert_eq!(String::from_utf8_lossy(&listed.stdout).trim(), "a.txt");

    // Git itself cannot create a folder by a verbatim path: made plainly.
    let bare = dir.path().join("bare");
    assert!(git_in(
        dir.path(),
        &["init", "--bare", bare.to_str().unwrap()]
    ));
    let verbatim = std::fs::canonicalize(&bare).unwrap();
    assert!(!plain(&verbatim));
    let out =
        output(bare_in(&verbatim, &[], Jail::none()).args(["rev-parse", "--git-dir"])).unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
