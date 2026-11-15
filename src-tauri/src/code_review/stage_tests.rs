//! The review serves as staging (lot C5.1): a hunk kept with "stage" is
//! staged in the repository, so the person commits one hunk at a time.

use std::path::{Path, PathBuf};

use super::hunks::{act_with, HunkAction, HunkRef};
use super::store_in;
use super::timeline_review::{self, Review};
use crate::code::git_panel::git;
use crate::code::repo_git::{test_git, Hooks};
use crate::code::timeline::{RunTimeline, Store};

const LINES: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nm\nn\n";

fn sh(folder: &Path, args: &[&str]) {
    let output = test_git().current_dir(folder).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn show(folder: &Path, spec: &str) -> String {
    let output = test_git()
        .current_dir(folder)
        .args(["show", spec])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn hunks_of(store: &Store, review: &Review, name: &str) -> Vec<String> {
    let changes = timeline_review::changes(store, review).unwrap().changes;
    let Some(change) = changes.into_iter().find(|change| change.path == name) else {
        return Vec::new();
    };
    let mut hunks: Vec<String> = Vec::new();
    for line in change.diff.unwrap_or_default().split_inclusive('\n') {
        if line.starts_with("@@ ") {
            hunks.push(String::new());
        }
        if let Some(current) = hunks.last_mut() {
            current.push_str(line);
        }
    }
    hunks
}

struct Bench {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    data: PathBuf,
    record: PathBuf,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    std::fs::create_dir_all(&folder).unwrap();
    sh(&folder, &["init", "-q", "-b", "main"]);
    sh(&folder, &["config", "user.name", "Person"]);
    sh(&folder, &["config", "user.email", "person@example.org"]);
    sh(&folder, &["config", "commit.gpgsign", "false"]);
    std::fs::write(folder.join("a.txt"), LINES).unwrap();
    sh(&folder, &["add", "a.txt"]);
    sh(&folder, &["commit", "-q", "-m", "start"]);
    Bench {
        data: base.join("data"),
        record: store_in(&base.join("data"), "session-1"),
        folder,
        _dir: dir,
    }
}

/// Two hunks kept and staged one at a time make two commits, each with
/// its hunk alone; the working tree is never touched.
#[test]
fn each_hunk_kept_and_staged_is_its_own_commit() {
    let bench = bench();
    let store = Store::open(&bench.data.join("code-timeline"), &bench.folder).unwrap();
    let run = RunTimeline::start("run_stage", store.clone()).unwrap();
    let base = run.steps()[0].tree.clone();
    let mut review =
        timeline_review::begin(&bench.record, &store, "session-1", "run_stage", &base).unwrap();
    let edited = LINES.replace("b\n", "B\n").replace("m\n", "M\n");
    std::fs::write(bench.folder.join("a.txt"), &edited).unwrap();
    let repo = git::Repo::open(&bench.folder, Some(&bench.data)).unwrap();

    let first = hunks_of(&store, &review, "a.txt");
    assert_eq!(first.len(), 2);
    let hunk = HunkRef {
        index: 0,
        text: first[0].clone(),
    };
    act_with(
        &bench.record,
        &store,
        &mut review,
        "a.txt",
        &hunk,
        HunkAction::Keep,
        true,
    )
    .unwrap();
    git::commit(&repo, "First part", Hooks::Off).unwrap();
    assert_eq!(
        show(&bench.folder, "HEAD:a.txt"),
        LINES.replace("b\n", "B\n")
    );
    assert_eq!(
        std::fs::read_to_string(bench.folder.join("a.txt")).unwrap(),
        edited
    );

    let second = hunks_of(&store, &review, "a.txt");
    assert_eq!(second.len(), 1);
    let hunk = HunkRef {
        index: 0,
        text: second[0].clone(),
    };
    act_with(
        &bench.record,
        &store,
        &mut review,
        "a.txt",
        &hunk,
        HunkAction::Keep,
        true,
    )
    .unwrap();
    git::commit(&repo, "Second part", Hooks::Off).unwrap();
    assert_eq!(show(&bench.folder, "HEAD:a.txt"), edited);
    assert_eq!(
        show(&bench.folder, "HEAD~1:a.txt"),
        LINES.replace("b\n", "B\n")
    );
    assert!(hunks_of(&store, &review, "a.txt").is_empty());
}

/// A hunk that does not apply to what the index holds is neither staged
/// nor kept; a revert is never staged.
#[test]
fn a_hunk_that_does_not_apply_to_the_index_is_not_kept() {
    let bench = bench();
    let store = Store::open(&bench.data.join("code-timeline"), &bench.folder).unwrap();
    let run = RunTimeline::start("run_stage2", store.clone()).unwrap();
    let base = run.steps()[0].tree.clone();
    let mut review =
        timeline_review::begin(&bench.record, &store, "session-1", "run_stage2", &base).unwrap();
    std::fs::write(bench.folder.join("a.txt"), LINES.replace("b\n", "B\n")).unwrap();
    // The person staged something else on those lines meanwhile.
    std::fs::write(bench.folder.join("a.txt"), LINES.replace("b\n", "X\n")).unwrap();
    sh(&bench.folder, &["add", "a.txt"]);
    std::fs::write(bench.folder.join("a.txt"), LINES.replace("b\n", "B\n")).unwrap();
    let hunks = hunks_of(&store, &review, "a.txt");
    let hunk = HunkRef {
        index: 0,
        text: hunks[0].clone(),
    };
    let before = review.base_tree.clone();
    let refused = act_with(
        &bench.record,
        &store,
        &mut review,
        "a.txt",
        &hunk,
        HunkAction::Keep,
        true,
    );
    assert_eq!(refused.unwrap_err().code, "code_git_hunk_not_staged");
    assert_eq!(review.base_tree, before);
    let refused = act_with(
        &bench.record,
        &store,
        &mut review,
        "a.txt",
        &hunk,
        HunkAction::Revert,
        true,
    );
    assert_eq!(refused.unwrap_err().code, "code_review_stage_keep_only");
}
