//! The fourth pass of the Windows lot of C7.7 (audit of 2026-12-10, pass 3):
//! the walk of a tree leaves out only the entry named exactly `.git`, and
//! goes into a folder holding a `.git` that is no repository, as git does
//! (M1); a name is measured in UTF-16 units, an accented one too (N2); and a
//! repository that sets `core.longpaths` commits a long path whole (N1).
//! Each with a mutant it kills.

use std::collections::HashSet;
use std::path::Path;

use super::trees;

pub(super) fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

pub(super) fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A folder named `name` under `tree`, made through the verbatim form under
/// Windows, where Win32 would drop a trailing dot (`.git.` would be made as
/// `.git`).
fn make_dir(tree: &Path, name: &str) {
    #[cfg(windows)]
    let path = std::path::PathBuf::from(format!(
        r"\\?\{}\{}",
        tree.display(),
        name.replace('/', "\\")
    ));
    #[cfg(not(windows))]
    let path = tree.join(name);
    std::fs::create_dir_all(&path).unwrap();
}

/// A name of `length` UTF-16 units counted from `tree` (its separator
/// included), under `head`, made of `letter`, cut into folders of at most
/// 81 letters so that no single name passes 255 bytes (an accented letter
/// is two).
pub(super) fn spread(tree: &Path, head: &str, letter: char, length: usize) -> String {
    let mut left = length - units(&tree.to_string_lossy()) - 1 - units(head);
    assert!(left > 4, "tree {}", tree.display());
    let mut parts = Vec::new();
    while left > 81 {
        parts.push(letter.to_string().repeat(80));
        left -= 81;
    }
    parts.push(letter.to_string().repeat(left));
    format!("{head}{}", parts.join("/"))
}

// --- N2: an accented name, measured in UTF-16 units at its edges -------------------------------

/// `é` is one UTF-16 unit and two bytes: a folder of 247 units holding a
/// file of 259, both accented, is taken (it is well past 247 bytes), and a
/// folder of 248 units is named, with that length.
#[test]
fn an_accented_name_is_measured_in_utf16_units_at_its_edges() {
    let none = HashSet::new();

    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let folder = spread(tree, "src/", 'é', 247);
    let file = format!("{folder}/{}", "é".repeat(259 - 247 - 1));
    write(tree, &file, "x\n");
    let whole = format!("{}/{file}", tree.to_string_lossy());
    assert_eq!(units(&whole), 259);
    assert!(whole.len() > 300, "{}", whole.len());
    assert_eq!(trees::too_long_in_tree(tree, &none, &HashSet::new()), None);

    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let folder = spread(tree, "src/", 'é', 248);
    write(tree, &format!("{folder}/f"), "x\n");
    let found = trees::too_long_in_tree(tree, &none, &HashSet::new()).expect("the folder at 248");
    assert_eq!(found.name, format!("{folder}/"));
    assert_eq!((found.length, found.limit), (248, 247));
}

// --- M1: only `.git` itself is left out --------------------------------------------------------

/// A folder of 248 named exactly `.git` is left out, as git leaves it out
/// everywhere; a name that only looks like it (its case, an invisible
/// character, a trailing dot) is measured and named.
#[test]
fn only_the_entry_named_exactly_dot_git_is_left_out_of_the_walk() {
    let none = HashSet::new();
    for (look, left_out) in [
        (".git", true),
        (".GIT", false),
        (".Git", false),
        (".g\u{200C}it", false),
        (".git\u{200B}", false),
        (".git.", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        let parent = spread(tree, "vendor/", 'v', 248 - 1 - units(look));
        let name = format!("{parent}/{look}");
        make_dir(tree, &name);
        let found = trees::too_long_in_tree(tree, &none, &HashSet::new());
        if left_out {
            assert_eq!(found, None, "{look:?}");
        } else {
            assert_eq!(
                found,
                Some(trees::TooLong {
                    name: format!("{name}/"),
                    length: 248,
                    limit: 247
                }),
                "{look:?}"
            );
        }
    }
}

/// A folder holding a `.git` is gone into, whatever that `.git` is: a file
/// that leads nowhere or an empty folder (no repository, git goes into
/// it), or a folder that looks like a repository (measured too, the
/// cautious side). The file of 300 under it is named.
#[test]
fn a_folder_holding_a_dot_git_is_measured_inside() {
    let none = HashSet::new();
    for shape in ["file", "empty", "repository"] {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        match shape {
            "file" => write(tree, "vendor/lib/.git", "gitdir: ../../.git/modules/lib\n"),
            "empty" => make_dir(tree, "vendor/lib/.git"),
            _ => write(tree, "vendor/lib/.git/HEAD", "ref: refs/heads/main\n"),
        }
        write(tree, "vendor/lib/short.txt", "x\n");
        let inside = spread(tree, "vendor/lib/", 'v', 300);
        write(tree, &inside, "x\n");
        let found = trees::too_long_in_tree(tree, &none, &HashSet::new()).expect(shape);
        assert!(found.name.starts_with("vendor/lib/v"), "{shape}: {found:?}");
        assert!(found.length > found.limit, "{shape}: {found:?}");
    }
}

// --- Under Windows, against the real git -------------------------------------------------------

#[cfg(windows)]
mod on_windows {
    use super::super::tests_support::{bench, card, card_ids, sh, skip, Bench};
    use super::super::trees;
    use super::{units, write};

    async fn one_card() -> (Bench, String) {
        let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
        let task = card_ids(&b.pool, &b.mandate).await.remove(0);
        (b, task)
    }

    fn tip(b: &Bench, branch: &str) -> String {
        sh(&b.root, &["rev-parse", &format!("refs/heads/{branch}")])
    }

    /// A name of `length` characters counted from `tree`, under `head/`.
    fn sized(tree: &std::path::Path, head: &str, letter: char, length: usize) -> String {
        let rest = length - units(&tree.to_string_lossy()) - 1 - units(head);
        assert!(rest > 4 && rest < 250, "tree {}", tree.display());
        format!("{head}{}", letter.to_string().repeat(rest))
    }

    /// M1: `vendor/lib/` holds a `.git` that is no repository (a file that
    /// leads nowhere, then an empty folder), and under it a folder of 262
    /// next to a short file, beside a change of `src/a.rs`. Git goes into
    /// `vendor/lib/` and only warns of the long folder: the commit is
    /// refused by its name, as Sub Rosa's caution, nothing is committed and
    /// every file stays. Once the folder is shorter, all of it is committed,
    /// the empty `.git` folder still there.
    #[tokio::test]
    async fn a_long_folder_under_a_dot_git_that_is_no_repository_is_refused_by_name() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let t = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        let path = t.path();
        write(&path, "src/a.rs", "pub fn a() -> u32 { 10 }\n");
        write(&path, "vendor/lib/short.txt", "short\n");
        let folder = sized(&path, "vendor/lib/", 'v', 262);
        let file = format!("{folder}/x.rs");
        write(&path, &file, "pub fn x() {}\n");

        for shape in ["file", "empty"] {
            let git = path.join("vendor/lib/.git");
            if shape == "file" {
                std::fs::write(&git, "gitdir: ../../.git/modules/lib\n").unwrap();
            } else {
                std::fs::remove_file(&git).unwrap();
                std::fs::create_dir(&git).unwrap();
            }
            let error = trees::commit_work(&b.data, &t, "the turn's work").unwrap_err();
            assert_eq!(error.code, trees::LONG_PATH, "{shape}: {error:?}");
            assert!(
                error.message.contains(&format!("{folder}/: 262 > 247"))
                    && error.message.contains("Sub Rosa did not commit")
                    && error.message.contains("core.longpaths")
                    && error.message.contains("Nothing was committed")
                    && !error.message.contains("Git could not commit"),
                "{shape}: {error:?}"
            );
            assert_eq!(tip(&b, &t.branch), t.base_commit, "{shape}");
            assert_eq!(
                sh(&path, &["diff", "--cached", "--name-only"]),
                "",
                "{shape}"
            );
            assert!(path.join(&file).is_file(), "{shape}");
            assert!(path.join("vendor/lib/short.txt").is_file(), "{shape}");
            assert_eq!(
                std::fs::read_to_string(path.join("src/a.rs")).unwrap(),
                "pub fn a() -> u32 { 10 }\n"
            );
        }

        std::fs::rename(path.join(&folder), path.join("vendor/lib/short")).unwrap();
        let commit = trees::commit_work(&b.data, &t, "the turn's work")
            .unwrap_or_else(|error| panic!("{error:?}"))
            .expect("a commit");
        let names = sh(&path, &["show", "--name-only", "--format=", &commit]);
        for want in ["src/a.rs", "vendor/lib/short.txt", "vendor/lib/short/x.rs"] {
            assert!(names.lines().any(|line| line == want), "{want}: {names}");
        }
    }

    /// N1: where the repository sets `core.longpaths`, git writes long
    /// paths and the walk is not asked: a folder of 262 made in the turn is
    /// committed whole, with the change next to it.
    #[tokio::test]
    async fn a_long_folder_is_committed_whole_where_the_repository_sets_core_longpaths() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        sh(&b.root, &["config", "core.longpaths", "true"]);
        let t = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        let path = t.path();
        write(&path, "src/a.rs", "pub fn a() -> u32 { 10 }\n");
        let folder = sized(&path, "src/", 'q', 262);
        let file = format!("{folder}/x.rs");
        write(&path, &file, "pub fn x() {}\n");
        assert_eq!(units(&path.join(&file).to_string_lossy()), 267);

        let commit = trees::commit_work(&b.data, &t, "the turn's work")
            .unwrap_or_else(|error| panic!("{error:?}"))
            .expect("a commit");
        let names = sh(&path, &["show", "--name-only", "--format=", &commit]);
        assert!(
            names.lines().any(|line| line == "src/a.rs") && names.lines().any(|line| line == file),
            "{names}"
        );
        assert_eq!(tip(&b, &t.branch), commit);
    }
}
