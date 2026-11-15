//! Lot C3.5, seventh and eighth passes (D6-1a, D7-1, D7-2, D7-7): a value
//! the project already makes readable is not kept, judged as a whole word,
//! with its key's name for a named field, in git's index or, outside git,
//! in the files `rg` reads. Fake values in projects made by the test.

use std::path::{Path, PathBuf};

use super::super::secret_formats::{Extraction, Origin};
use super::*;

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t.test")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t.test")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A project with `files`, as a repository (all added) or not.
fn project(files: &[(&str, &str)], repository: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    if repository {
        git(&root, &["init", "-q"]);
    }
    for (name, text) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    if repository {
        git(&root, &["add", "-A"]);
    }
    let served = root.join(".env");
    (dir, served)
}

/// An extraction: each value, named or not, and its keys.
fn extraction(values: &[(&str, bool, &[&str])]) -> Extraction {
    Extraction {
        values: values
            .iter()
            .map(|(value, _, _)| (*value).to_string())
            .collect(),
        origins: values
            .iter()
            .map(|(_, named, keys)| Origin {
                named: *named,
                keys: keys.iter().map(|key| (*key).to_string()).collect(),
            })
            .collect(),
        recognized: true,
    }
}

fn kept(served: &Path, values: &[(&str, bool, &[&str])]) -> Vec<String> {
    not_readable(served, extraction(values)).0
}

/// D7-1: a value found only inside a longer word is not readable; a whole
/// word is (the sixth audit's case).
#[test]
fn a_value_counts_as_readable_only_as_a_whole_word() {
    let (_dir, served) = project(
        &[
            (
                "src/a.rs",
                "// the demonstration of administrator tools, rootless, passwords\nlet x = \"sk_live_abc123def456ghi789\";\n",
            ),
            ("README.md", "run with 12345678 workers; e.g. Hunter2024!x\n"),
        ],
        true,
    );
    let values: Vec<(&str, bool, &[&str])> = [
        "demo",
        "root",
        "admins",
        "sk_live_abc123def456",
        "Hunter2024!",
        "12345678",
        "rootless",
        "zzzz-never",
    ]
    .iter()
    .map(|value| (*value, false, &[][..]))
    .collect();
    let mut kept = kept(&served, &values);
    kept.sort();
    assert_eq!(
        kept,
        [
            "Hunter2024!",
            "admins",
            "demo",
            "root",
            "sk_live_abc123def456",
            "zzzz-never"
        ]
    );
    // git itself matches whole words (`-w`): a value seen only inside a
    // longer word brings back no line at all (D7-1, D7-6).
    assert!(project_lines(&served, &["demo"]).unwrap().is_empty());
    assert_eq!(project_lines(&served, &["rootless"]).unwrap().len(), 1);
}

/// D7-1: a named field's value is readable only on a line that names its
/// key too (a `.env.example` with the same value under the same name).
#[test]
fn a_named_value_is_readable_only_beside_its_key() {
    let (_dir, served) = project(
        &[
            (".env.example", "DB_PASSWORD=Example-Pass-77\n"),
            (
                "README.md",
                "Example-Pass-77 and Other-Pass-88 are mentioned here.\n",
            ),
        ],
        true,
    );
    let values: &[(&str, bool, &[&str])] = &[
        ("Example-Pass-77", true, &["DB_PASSWORD"]),
        ("Other-Pass-88", true, &["API_TOKEN"]),
        ("Lone-Pass-99", true, &[]),
    ];
    assert_eq!(kept(&served, values), ["Other-Pass-88", "Lone-Pass-99"]);
    // The same value under a field not named: the whole word suffices.
    assert!(kept(&served, &[("Other-Pass-88", false, &["NOTE"])]).is_empty());
    let (counted, dropped) = not_readable(&served, extraction(values));
    assert_eq!(counted.len(), 2);
    assert_eq!(
        dropped,
        Dropped {
            named: 1,
            unnamed: 0
        }
    );
}

/// D7-7: git's index is searched, not the working tree: a change not
/// added does not count, nor a file not tracked; a tracked secret file is
/// never read.
#[test]
fn the_index_is_searched_not_the_working_tree() {
    let (_dir, served) = project(
        &[
            ("a.txt", "clean\n"),
            ("config/.env", "OLD=Tracked-Secret-77x\n"),
        ],
        true,
    );
    let root = served.parent().unwrap().to_path_buf();
    git(&root, &["commit", "-qm", "x"]);
    std::fs::write(root.join("a.txt"), "Unstaged-Value-11\n").unwrap();
    std::fs::write(root.join("new.txt"), "Untracked-Value-22\n").unwrap();
    std::fs::write(root.join("b.txt"), "Staged-Value-33\n").unwrap();
    git(&root, &["add", "b.txt"]);
    let values: &[(&str, bool, &[&str])] = &[
        ("Unstaged-Value-11", false, &[]),
        ("Untracked-Value-22", false, &[]),
        ("Staged-Value-33", false, &[]),
        ("Tracked-Secret-77x", false, &[]),
    ];
    assert_eq!(
        kept(&served, values),
        [
            "Unstaged-Value-11",
            "Untracked-Value-22",
            "Tracked-Secret-77x"
        ]
    );
}

/// D7-2: outside git, the files `rg` reads count (a secret file, a hidden
/// file do not); the root never is walked.
#[test]
fn outside_git_the_files_rg_reads_count() {
    let (_dir, served) = project(
        &[
            ("README.md", "Shown-Value-44 is in the docs.\n"),
            (".env.local", "X=Secret-Value-55\n"),
            (".hidden.txt", "Hidden-Value-66\n"),
        ],
        false,
    );
    let values: &[(&str, bool, &[&str])] = &[
        ("Shown-Value-44", false, &[]),
        ("Secret-Value-55", false, &[]),
        ("Hidden-Value-66", false, &[]),
    ];
    assert_eq!(
        kept(&served, values),
        ["Secret-Value-55", "Hidden-Value-66"]
    );
    assert!(project_lines(Path::new("/x.env"), &["Shown-Value-44"]).is_err());
}

/// When nothing can be said, every value is kept.
#[test]
fn when_nothing_can_be_said_every_value_is_kept() {
    let values: &[(&str, bool, &[&str])] = &[("Any-Value-77", false, &[])];
    assert!(project_lines(Path::new(".env"), &["Any-Value-77"]).is_err());
    assert_eq!(kept(Path::new(".env"), values), ["Any-Value-77"]);
    assert_eq!(kept(Path::new("/x.env"), values), ["Any-Value-77"]);
}

#[test]
fn whole_words_are_bounded_by_what_is_not_a_word() {
    assert!(whole_word("x = Hunter2024!;", "Hunter2024!"));
    assert!(!whole_word("Hunter2024!x", "Hunter2024!"));
    assert!(!whole_word("the demonstration", "demo"));
    assert!(!whole_word("my_root", "root"));
    assert!(whole_word("root", "root"));
    assert!(whole_word("(root)", "root"));
}

/// The served file itself never counts, though its name alone says no
/// secret (`config` of `.kube/`): found by the per-format real turn.
#[test]
fn the_served_file_itself_never_counts() {
    for repository in [false, true] {
        let (_dir, served) = project(&[("README.md", "A project.\n")], repository);
        let root = served.parent().unwrap().to_path_buf();
        let kube = root.join(".kube/config");
        std::fs::create_dir_all(kube.parent().unwrap()).unwrap();
        std::fs::write(
            &kube,
            "users:\n- name: admin\n  user:\n    token: Kb-Served-Token-77\n",
        )
        .unwrap();
        let docker = root.join(".docker/config.json");
        std::fs::create_dir_all(docker.parent().unwrap()).unwrap();
        std::fs::write(
            &docker,
            "{\"auths\":{\"x\":{\"auth\":\"QXV0aC1TZXJ2ZWQtODg=\"}}}",
        )
        .unwrap();
        if repository {
            git(&root, &["add", "-A", "-f"]);
        }
        let named: &[(&str, bool, &[&str])] = &[("Kb-Served-Token-77", true, &["token"])];
        assert_eq!(
            kept(&kube, named),
            ["Kb-Served-Token-77"],
            "repository: {repository}"
        );
        let named: &[(&str, bool, &[&str])] = &[("QXV0aC1TZXJ2ZWQtODg=", true, &["auth"])];
        assert_eq!(
            kept(&docker, named),
            ["QXV0aC1TZXJ2ZWQtODg="],
            "repository: {repository}"
        );
    }
}
