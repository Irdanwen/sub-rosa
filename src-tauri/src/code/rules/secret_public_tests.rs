//! Lot C3.5, seventh pass (D6-1a): a value the project already makes
//! readable is not kept; when git cannot say, every value is. Fake values
//! in a repository made by the test.

use std::path::{Path, PathBuf};

use super::*;

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A project: a README and a `.env.example` that name the product, its
/// model and its address; a committed secret file; the served `.env`,
/// not tracked.
fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    std::fs::write(
        root.join("README.md"),
        "Sub Rosa uses kimi-k2-7-code by default.\nSupport: support@carpe-diem.example\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".env.example"),
        "RELEASES_REPO=Irdanwen/sub-rosa-releases\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::write(root.join("config/.env"), "OLD_TOKEN=Tracked-Secret-77x\n").unwrap();
    git(&root, &["add", "-A"]);
    let served = root.join(".env");
    std::fs::write(&served, "API_KEY=Zq81-unseen-token-55\n").unwrap();
    (dir, served)
}

fn values() -> Vec<String> {
    [
        "kimi-k2-7-code",
        "support@carpe-diem.example",
        "Irdanwen/sub-rosa-releases",
        "Tracked-Secret-77x",
        "Zq81-unseen-token-55",
    ]
    .iter()
    .map(|value| (*value).to_string())
    .collect()
}

#[test]
fn a_value_the_project_already_shows_is_not_kept() {
    let (_dir, served) = project();
    let readable = readable_in_project(&served, &values()).unwrap();
    let mut readable: Vec<&str> = readable.iter().map(String::as_str).collect();
    readable.sort_unstable();
    assert_eq!(
        readable,
        [
            "Irdanwen/sub-rosa-releases",
            "kimi-k2-7-code",
            "support@carpe-diem.example"
        ],
        "a tracked secret file (config/.env) never counts as readable"
    );
    assert_eq!(
        not_readable(&served, values()),
        ["Tracked-Secret-77x", "Zq81-unseen-token-55"]
    );
}

#[test]
fn when_git_cannot_say_every_value_is_kept() {
    // Not a repository.
    let dir = tempfile::tempdir().unwrap();
    let served = dir.path().canonicalize().unwrap().join(".env");
    assert!(readable_in_project(&served, &values()).is_err());
    assert_eq!(not_readable(&served, values()), values());
    // A path that names no folder.
    assert!(readable_in_project(Path::new(".env"), &values()).is_err());
    assert_eq!(not_readable(Path::new(".env"), values()), values());
}
