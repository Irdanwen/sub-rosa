//! The second pass of the Windows lot of C7.7 (audit of 2026-12-06): a
//! folder inside a tree past 247 characters refused by name, a tree git
//! could not make given up by name and never tried again, a path the builder
//! made too long said by name, and the three properties the audit's mutants
//! (n1, n3, n4) showed no test held. Each with a mutant it kills.

use super::tests_support::{refusal_branch_allowed, repository, sh, skip, system_identity};
use super::trees;
use crate::domain::types::AppError;

// --- n1: the plain spelling is never one Win32 would read as another place --------------------

/// A verbatim name that Win32 would change once written plainly (a trailing
/// dot or space, a reserved name, `.` and `..`, a forward slash, a forbidden
/// character) stays verbatim, so the launch refuses it rather than record
/// another place. Pure: unchanged on every system, and made plain under
/// Windows only where the plain name is the same place.
#[test]
fn a_verbatim_name_windows_would_read_as_another_place_stays_verbatim() {
    for path in [
        r"\\?\C:\x\dir.",
        r"\\?\C:\x\sp ",
        r"\\?\C:\x\con",
        r"\\?\C:\x\nul.txt",
        r"\\?\C:\x\a\..\b",
        r"\\?\C:\x\.\b",
        r"\\?\C:\x/y",
        r"\\?\C:\x\a*b",
    ] {
        let plain = trees::plain_tree(path);
        assert_eq!(plain, path, "{path}");
        let refused = trees::path_refusal(2, &plain, true).expect(path);
        assert_eq!(refused.code, "code_team_windows_path", "{path}");
    }
    if cfg!(windows) {
        assert_eq!(trees::plain_tree(r"\\?\C:\x\dir"), r"C:\x\dir");
    }
}

// --- n4: lengths are UTF-16 units, as Windows counts them ---------------------------------------

/// The longest file and the longest folder of a listing, in the units
/// Windows counts: an accented letter is one, not two.
#[test]
fn the_longest_names_are_counted_in_the_units_windows_counts() {
    let names: [&[u8]; 5] = [
        b"README.md",
        "\u{e9}/f".as_bytes(),
        "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}/\u{fc}.rs".as_bytes(),
        b"src/a.rs",
        b"",
    ];
    assert_eq!(
        trees::longest_of(names),
        trees::Longest {
            file: 10,
            folder: 5
        }
    );
    // At the edge: 200 + 1 + 58 is 259, allowed; one letter more is not.
    let accented = "\u{e9}".repeat(58);
    let longest = trees::longest_of([accented.as_bytes()]);
    assert_eq!(longest.file, 58);
    assert!(trees::long_path_refusal(200, longest, false, true).is_none());
    let one_more = format!("{accented}\u{e9}");
    let refused =
        trees::long_path_refusal(200, trees::longest_of([one_more.as_bytes()]), false, true)
            .expect("one past the limit");
    assert!(refused.message.contains("260 characters"), "{refused:?}");
    // A folder of accented letters, at its edge (200 + 1 + 46 is 247).
    let folder = format!("{}/f", "\u{e9}".repeat(46));
    assert!(
        trees::long_path_refusal(200, trees::longest_of([folder.as_bytes()]), false, true)
            .is_none()
    );
    let deeper = format!("{}/f", "\u{e9}".repeat(47));
    assert!(
        trees::long_path_refusal(200, trees::longest_of([deeper.as_bytes()]), false, true)
            .is_some()
    );
}

// --- n3: `core.longpaths=false` is a refusal, not a setting -------------------------------------

/// Only a value git reads as true lets the trees pass 260 characters: unset,
/// `false` and its spellings refuse.
#[test]
fn only_a_true_core_longpaths_lets_git_write_long_paths() {
    if skip() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let base = crate::code::repo_git::canonical(dir.path()).unwrap();
    let root = repository(&base);
    let repo = crate::code::git_panel::git::Repo::open(&root, None).unwrap();
    assert!(!trees::sets_longpaths(&repo), "unset");
    for (value, allowed) in [
        ("false", false),
        ("true", true),
        ("no", false),
        ("yes", true),
        ("off", false),
        ("on", true),
        ("0", false),
        ("1", true),
    ] {
        sh(&root, &["config", "core.longpaths", value]);
        assert_eq!(
            trees::sets_longpaths(&repo),
            allowed,
            "core.longpaths={value}"
        );
    }
}

// --- B4: git's "Filename too long" said by name, with its remedy --------------------------------

#[test]
fn git_s_filename_too_long_is_said_by_name_with_its_remedy() {
    use crate::i18n::{with_locale, Locale};
    let why = "fatal: cannot create directory at 'src/ddd': Filename too long";
    let made = trees::too_long_to_make(why, true).expect("named");
    assert_eq!(made.code, trees::LONG_PATH);
    assert!(made.message.contains("core.longpaths"), "{made:?}");
    assert!(made.message.contains(why), "{made:?}");
    assert!(trees::too_long_to_make(why, false).is_none());
    assert!(trees::too_long_to_make("fatal: 'x' is already checked out", true).is_none());

    // Git's words, held in variables: fixtures, not sentences to translate.
    let stat = "fatal: unable to stat 'src/lll.rs': Filename too long";
    let corrupt = "fatal: index file corrupt";
    let raw = AppError::new("code_git_failed", stat);
    let turn = trees::too_long_in_turn(raw.clone(), true);
    assert_eq!(turn.code, trees::LONG_PATH);
    assert!(turn.message.contains("core.longpaths"), "{turn:?}");
    assert!(turn.message.contains("unable to stat"), "{turn:?}");
    assert!(turn.message.contains("Nothing was committed"), "{turn:?}");
    assert_eq!(
        trees::too_long_in_turn(raw.clone(), false).code,
        "code_git_failed"
    );
    let other = AppError::new("code_git_failed", corrupt);
    assert_eq!(trees::too_long_in_turn(other, true).message, corrupt);

    for locale in [Locale::Fr, Locale::De, Locale::Es, Locale::It, Locale::PtBr] {
        let there = with_locale(locale, || trees::too_long_to_make(why, true).unwrap());
        assert_ne!(there.message, made.message, "{locale:?}");
        assert!(
            there.message.contains(why) && !there.message.contains('{'),
            "{locale:?}: {there:?}"
        );
        let there = with_locale(locale, || trees::too_long_in_turn(raw.clone(), true));
        assert_ne!(there.message, turn.message, "{locale:?}");
        assert!(
            there.message.contains("unable to stat") && !there.message.contains('{'),
            "{locale:?}: {there:?}"
        );
    }
}

// --- B6: the guard of the two cleanup tests -------------------------------------------------------

/// The two cleanup tests may check only a refusal where the system is
/// Windows and records no folder identity. And this system's identity is the
/// one expected: Unix records one; Windows records none until the
/// windows-identity lot, whose merge makes this test fail, so the two
/// cleanup tests are read again (then this line changes).
#[test]
fn the_cleanup_tests_check_only_a_refusal_where_windows_has_no_identity() {
    assert_eq!(refusal_branch_allowed(true, None), Ok(()));
    assert!(refusal_branch_allowed(true, Some((1, 2))).is_err());
    assert!(refusal_branch_allowed(false, None).is_err());
    assert!(refusal_branch_allowed(false, Some((1, 2))).is_err());
    let here = system_identity();
    if cfg!(windows) {
        assert_eq!(
            here, None,
            "Windows records a folder identity now: verify the two cleanup tests again (tests_pass3 and tests_pass4) against the real cleanup, then update this guard"
        );
    } else if cfg!(unix) {
        assert!(here.is_some_and(|found| found != (0, 0)), "{here:?}");
    }
}

// --- M1 and B4 under Windows, against the real git ------------------------------------------------

#[cfg(windows)]
mod on_windows {
    use std::path::Path;

    use super::super::tests_support::{bench, card, card_ids, sh, skip, Bench};
    use super::super::{layout, rows, trees, Phase};

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn units(path: &Path) -> usize {
        path.to_string_lossy().encode_utf16().count()
    }

    /// Commits `<folder>/f` in the bench's folder, `folder` sized so that in
    /// the tree of `task` it is `length` characters long, and its file two
    /// more: the file alone is within 259.
    fn commit_inner_folder(b: &Bench, task: &str, length: usize) -> String {
        let tree = layout::path_of(&b.root, task).unwrap();
        let rel = length - units(&tree) - 1;
        assert!(rel > 8 && rel < 250, "tree {}", units(&tree));
        let folder = format!("src/{}", "d".repeat(rel - "src/".len()));
        write(&b.root, &format!("{folder}/f"), "short\n");
        sh(&b.root, &["add", "-A"]);
        sh(&b.root, &["commit", "-q", "-m", "a deep folder"]);
        folder
    }

    async fn one_card() -> (Bench, String) {
        let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
        let task = card_ids(&b.pool, &b.mandate).await.remove(0);
        (b, task)
    }

    /// M1: a folder inside the tree at 252 characters, holding a file of
    /// 254, is refused by name at the launch and at the first tree, with no
    /// row and nothing on the disk; `core.longpaths=false` written in the
    /// repository changes nothing; once it is true, git makes the tree whole.
    #[tokio::test]
    async fn an_inner_folder_past_247_is_refused_at_the_launch_and_at_the_first_tree() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let root = b.root.to_string_lossy().into_owned();
        let folder = commit_inner_folder(&b, &task, 252);

        let at_launch =
            trees::launch_refusal(2, &root, &[task.as_str()]).expect("refused at the launch");
        assert_eq!(at_launch.code, trees::LONG_PATH, "{at_launch:?}");
        assert!(
            at_launch.message.contains("252 characters")
                && at_launch.message.contains("the 247 Windows"),
            "{}",
            at_launch.message
        );
        let error = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        assert!(rows::of_task(&b.pool, &task).await.unwrap().is_none());
        assert!(!b.root.join(".subrosa").exists());

        sh(&b.root, &["config", "core.longpaths", "false"]);
        let still = trees::launch_refusal(2, &root, &[task.as_str()]).map(|e| e.code);
        assert_eq!(still.as_deref(), Some(trees::LONG_PATH));
        let error = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        assert!(rows::of_task(&b.pool, &task).await.unwrap().is_none());

        sh(&b.root, &["config", "core.longpaths", "true"]);
        assert!(trees::launch_refusal(2, &root, &[task.as_str()]).is_none());
        let row = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        assert!(row.path().join(&folder).join("f").is_file());
    }

    /// M1, the edge: a folder inside the tree at exactly 247 is taken, and
    /// git makes the tree.
    #[tokio::test]
    async fn an_inner_folder_at_247_is_taken_and_its_tree_made() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let root = b.root.to_string_lossy().into_owned();
        let folder = commit_inner_folder(&b, &task, 247);
        assert!(trees::launch_refusal(2, &root, &[task.as_str()]).is_none());
        let row = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(row.phase, Phase::Ready);
        assert!(row.path().join(&folder).join("f").is_file());
    }

    /// M1: a row already `creating` (written by a build that did not measure
    /// the folders) meets git's "Filename too long" once: the row is given
    /// up, the refusal is named, nothing is on the disk, and asking again
    /// gives the same refusal without asking git.
    #[tokio::test]
    async fn a_tree_git_could_not_make_is_given_up_by_name_and_never_tried_again() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let root = b.root.to_string_lossy().into_owned();
        commit_inner_folder(&b, &task, 252);
        let head = sh(&b.root, &["rev-parse", "HEAD"]);
        let main_ref = sh(&b.root, &["symbolic-ref", "HEAD"]);
        let rel = layout::rel_of(&task).unwrap();
        let branch = layout::branch_of(&task).unwrap();
        rows::insert_creating(
            &b.pool, &b.mandate, &task, &root, &rel, &branch, &head, &main_ref,
        )
        .await
        .unwrap();

        let error = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        assert!(
            error.message.contains("core.longpaths") && error.message.contains("Filename too long"),
            "{error:?}"
        );
        let row = rows::of_task(&b.pool, &task).await.unwrap().unwrap();
        assert_eq!(row.phase, Phase::Discarded, "{row:?}");
        assert!(!row.path().exists(), "git left a folder: {row:?}");

        let again = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(again.code, trees::LONG_PATH, "{again:?}");
        assert_eq!(again.message, error.message);
        let row = rows::of_task(&b.pool, &task).await.unwrap().unwrap();
        assert_eq!(row.phase, Phase::Discarded, "{row:?}");
        let listed = sh(&b.root, &["worktree", "list", "--porcelain"]);
        assert_eq!(
            listed
                .lines()
                .filter(|line| line.starts_with("worktree "))
                .count(),
            1,
            "{listed}"
        );
    }

    /// B4: the builder writes a file whose path is 270 characters (Rust
    /// writes it): the commit of the turn is refused by name with its
    /// remedy, nothing is committed, and the file stays in the tree. The
    /// walk of the tree names it before git is asked (pass 3), with its
    /// length and the limit; git's own "Filename too long" is said the same
    /// way (`git_s_filename_too_long_is_said_by_name_with_its_remedy`).
    #[tokio::test]
    async fn a_path_made_too_long_in_the_turn_is_refused_by_name_and_the_tree_kept() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let t = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        let stem = 270 - units(&t.path()) - 1 - "src/".len() - ".rs".len();
        assert!(stem > 60 && stem < 250, "tree {}", units(&t.path()));
        let name = format!("src/{}.rs", "l".repeat(stem));
        write(&t.path(), &name, "pub fn l() {}\n");
        assert_eq!(units(&t.path().join(&name)), 270);

        let error = trees::commit_work(&b.data, &t, "the turn's work").unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        assert!(
            error.message.contains("core.longpaths")
                && error.message.contains("Nothing was committed")
                && error.message.contains(&format!("{name}: 270 > 259")),
            "{error:?}"
        );
        assert_eq!(
            sh(&b.root, &["rev-parse", &format!("refs/heads/{}", t.branch)]),
            t.base_commit
        );
        assert!(t.path().join(&name).is_file());
    }
}
