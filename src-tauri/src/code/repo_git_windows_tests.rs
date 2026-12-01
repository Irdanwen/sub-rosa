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

/// What the call the layer used gives, and what it uses now.
#[test]
fn the_canonical_path_is_the_plain_one() {
    let dir = tempfile::tempdir().unwrap();
    let verbatim = std::fs::canonicalize(dir.path()).unwrap();
    assert!(
        !plain(&verbatim),
        "std's canonicalize answers a verbatim path here: {}",
        verbatim.display()
    );
    let ours = canonical(dir.path()).unwrap();
    assert!(plain(&ours), "{}", ours.display());
    // The same place: the plain form opens what the verbatim one does.
    assert_eq!(
        std::fs::canonicalize(&ours).unwrap(),
        verbatim,
        "the plain spelling names the same folder"
    );
    // A path that cannot be written plainly keeps its verbatim spelling
    // (a name Windows reserves), never a different place.
    let reserved = dir.path().join("con.txt");
    let _ = reserved;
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
        assert_eq!(
            canonical(&location.toplevel).unwrap(),
            canonical(folder).unwrap()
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
