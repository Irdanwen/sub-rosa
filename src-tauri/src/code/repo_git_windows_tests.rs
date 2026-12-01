//! PROBE (L362): what each `canonicalize` of `repo_git` gives under Windows.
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
                println!(
                    "git {args:?} failed: {}",
                    String::from_utf8_lossy(&o.stderr)
                );
            }
            o.status.success()
        })
        .unwrap_or(false)
}

#[test]
fn probe_verbatim_paths() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_path_buf();
    println!("tempdir: {}", base.display());
    println!(
        "canonicalize(tempdir): {}",
        std::fs::canonicalize(&base).unwrap().display()
    );
    let repo = base.join("repo");
    assert!(git_in(&repo, &["init"]));
    std::fs::write(repo.join("a.txt"), "alpha\n").unwrap();
    assert!(git_in(&repo, &["add", "."]));
    assert!(git_in(&repo, &["commit", "-m", "one"]));
    // Site 1: inspect on a plain repository.
    println!("inspect(repo) = {:?}", inspect(&repo));
    // Site 5 and the view's git commands.
    let data = base.join("data");
    let view = View::open(&repo, false, &data);
    println!("View::open(repo) is_some = {}", view.is_some());
    if let Some(view) = &view {
        let out = output(view.command().args(["ls-files"]));
        println!(
            "view ls-files = {:?}",
            out.map(|o| (
                o.status.code(),
                String::from_utf8_lossy(&o.stdout).to_string(),
                String::from_utf8_lossy(&o.stderr).to_string()
            ))
        );
        println!("view.folder = {}", view.folder.display());
    }
    // Sites 2, 3 and 4: a linked worktree (a `.git` file, a `commondir`).
    let wt = base.join("wt");
    assert!(git_in(
        &repo,
        &["worktree", "add", wt.to_str().unwrap(), "-b", "other"]
    ));
    println!(
        ".git of wt = {:?}",
        std::fs::read_to_string(wt.join(".git"))
    );
    println!("inspect(wt) = {:?}", inspect(&wt));
    let view = View::open(&wt, false, &data);
    println!("View::open(wt) is_some = {}", view.is_some());
}
