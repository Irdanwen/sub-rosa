//! The third pass of C7.7: the low defects the second audit left (B1 to B7),
//! each with a test that fails on the old code and a mutant that it kills.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::json;

use super::merge::{self, Sent};
use super::rows;
use super::tests_support::{
    bench, card, card_ids, cleanup_refused_without_identity, sh, skip, Bench,
};
use super::{clean, trees, watch};
use crate::code::team::orchestrator::ledger::{self, Intent};
use crate::code::team::orchestrator::{Outcome, Phase as LoopPhase};

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn head(root: &Path) -> String {
    sh(root, &["rev-parse", "HEAD"])
}

async fn controlled(b: &Bench, task: &str) {
    ledger::note(
        &b.pool,
        &Intent {
            mandate_id: &b.mandate,
            task_id: task,
            phase: LoopPhase::Decision,
            attempt: 0,
            turn: 0,
            role: "app",
            tree: &b.root.to_string_lossy(),
            paid: false,
            wanted_usd: 0.0,
            floor_usd: 0.0,
            detail: json!({}),
        },
        Outcome::Done,
    )
    .await
    .unwrap();
    ledger::set_card_status(&b.pool, task, "done")
        .await
        .unwrap();
}

async fn log_of(b: &Bench) -> Vec<String> {
    let mut out = Vec::new();
    for card in crate::code::team::cards::list(&b.pool, &b.mandate)
        .await
        .unwrap()
    {
        out.extend(
            card.log
                .iter()
                .filter(|entry| entry.author == "app")
                .map(|entry| entry.text.clone()),
        );
    }
    out
}

// --- B1: a merge driver under any name, a link of the git folder repointed -----------------

/// A driver named with a dash, a digit, a dot, or as `recursive` is refused
/// for what it is: the reason is `Driver`, with the key as written.
#[tokio::test]
async fn a_merge_driver_under_any_name_is_refused_as_a_driver() {
    if skip() {
        return;
    }
    for (section, key) in [
        ("my-evil_2", "driver"),
        ("x.y", "driver"),
        ("evil", "recursive"),
        ("UPPER-9", "driver"),
    ] {
        let b = bench(&[card("only", &["src/a.rs"], 5.0)], 2).await;
        let ids = card_ids(&b.pool, &b.mandate).await;
        let marker = b.dir.path().join("PWNED");
        let git = b.root.join(".git");
        let mut config = std::fs::read_to_string(git.join("config")).unwrap();
        config.push_str(&format!(
            "[merge \"{section}\"]\n\t{key} = sh -c 'touch {m}' x\n",
            // `/`: git reads a `\` in a value as an escape (Windows).
            m = marker.display().to_string().replace('\\', "/")
        ));
        std::fs::write(git.join("config"), config).unwrap();
        let t = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
            .await
            .unwrap();
        write(&t.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
        controlled(&b, &ids[0]).await;
        let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
            .await
            .unwrap();
        assert!(!marker.exists(), "{section}: the driver ran");
        let Err(Sent::Driver(names)) = got else {
            panic!("{section}.{key}: not refused as a driver: {got:?}");
        };
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].ends_with(&format!(".{key}")), "{names:?}");
    }
}

/// A link of the git folder pointed elsewhere is a write, whatever it pointed at.
#[cfg(unix)]
#[test]
fn a_link_in_the_git_folder_pointed_elsewhere_is_seen() {
    let dir = tempfile::tempdir().unwrap();
    let git = dir.path().join(".git");
    std::fs::create_dir_all(git.join("hooks")).unwrap();
    std::os::unix::fs::symlink("/nonexistent/a", git.join("hooks/pre-commit")).unwrap();
    let before = watch::git_print(&git).unwrap();
    assert_eq!(
        before.get("hooks/pre-commit").map(String::as_str),
        Some("link:/nonexistent/a")
    );
    std::fs::remove_file(git.join("hooks/pre-commit")).unwrap();
    std::os::unix::fs::symlink("/nonexistent/b", git.join("hooks/pre-commit")).unwrap();
    let after = watch::git_print(&git).unwrap();
    let changed = watch::print_changes(&before, &after, &[]);
    assert_eq!(changed, vec!["hooks/pre-commit".to_string()], "{changed:?}");
}

// --- B2: a file the person's index flags hide ------------------------------------------------

async fn flagged(flag: &str) {
    let b = bench(&[card("only", &["src/a.rs", "src/b.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    sh(&b.root, &["update-index", flag, "src/a.rs"]);
    write(&b.root, "src/a.rs", "PERSON LOCAL EDIT\n");
    assert_eq!(
        sh(&b.root, &["status", "--porcelain"]),
        "",
        "{flag} hides it"
    );
    let t = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&t.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&t.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    controlled(&b, &ids[0]).await;
    let before = head(&b.root);
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let Err(Sent::Dirty(names)) = &got else {
        panic!("{flag}: {got:?}");
    };
    // The path git refused, not every path the task touches, and not git's text.
    assert_eq!(names, &vec!["src/a.rs".to_string()], "{flag}");
    let sentence = got.unwrap_err().sentence();
    for raw in ["error:", "not uptodate", "Cannot merge", "Entry '"] {
        assert!(!sentence.contains(raw), "{flag}: {sentence}");
    }
    assert!(sentence.contains("src/a.rs"), "{sentence}");
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "PERSON LOCAL EDIT\n"
    );
    assert_eq!(head(&b.root), before);
}

#[tokio::test]
async fn a_file_flagged_assume_unchanged_refuses_the_merge_in_a_catalog_sentence() {
    if skip() {
        return;
    }
    flagged("--assume-unchanged").await;
}

#[tokio::test]
async fn a_file_flagged_skip_worktree_refuses_the_merge_in_a_catalog_sentence() {
    if skip() {
        return;
    }
    flagged("--skip-worktree").await;
}

// --- B3, B4: the reach of the watch's limit, and its blind spots -------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_limit_of_the_watch_is_the_whole_turn_and_the_person_branch_is_excused_when_the_app_merged(
) {
    if skip() {
        return;
    }
    let b = bench(
        &[
            card("alpha", &["src/a.rs"], 5.0),
            card("bravo", &["src/b.rs"], 5.0),
            card("charlie", &["src/c.rs"], 5.0),
        ],
        3,
    )
    .await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let c = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    let d = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[2])
        .await
        .unwrap();
    let scope = vec!["src/a.rs".to_string()];
    let base = head(&b.root);
    sh(&b.root, &["commit", "-q", "--allow-empty", "-m", "other"]);
    let other = head(&b.root);
    sh(&b.root, &["reset", "-q", "--hard", &base]);
    let git_names = |marks: &watch::Marks| -> Vec<String> {
        watch::escapes(&b.data, &b.root, &a.path(), &scope, &[], marks)
            .unwrap()
            .escapes
            .into_iter()
            .filter(|escape| escape.place == "git")
            .flat_map(|escape| escape.names)
            .collect()
    };
    let take = || watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    // (a) a branch the app moved DURING the turn: a write to it is not seen.
    let marks = take();
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    trees::commit_work(&b.data, &c, "work").unwrap();
    sh(
        &b.root,
        &["update-ref", &format!("refs/heads/{}", c.branch), &other],
    );
    let seen = git_names(&marks);
    assert!(
        !seen.iter().any(|name| name.contains(&c.branch)),
        "the stated limit changed, say it in watch.rs: {seen:?}"
    );
    // (b) a branch the app did not move this turn: seen.
    sh(
        &b.root,
        &["update-ref", &format!("refs/heads/{}", d.branch), &other],
    );
    assert!(git_names(&marks)
        .iter()
        .any(|name| name.contains(&d.branch)));
    sh(
        &b.root,
        &["update-ref", &format!("refs/heads/{}", d.branch), &base],
    );
    // (c) a branch the app moved in an EARLIER turn: seen.
    let later = take();
    sh(
        &b.root,
        &["update-ref", &format!("refs/heads/{}", c.branch), &base],
    );
    assert!(git_names(&later)
        .iter()
        .any(|name| name.contains(&c.branch)));
    // (d) the app merged during the turn: the person's branch is excused.
    let merged = take();
    watch::note_merge(&b.root, BTreeSet::new());
    sh(&b.root, &["update-ref", "refs/heads/main", &other]);
    assert!(
        !git_names(&merged)
            .iter()
            .any(|name| name == "refs/heads/main"),
        "the stated limit changed, say it in watch.rs"
    );
    sh(&b.root, &["update-ref", "refs/heads/main", &base]);
    // (e) no merge of the app in the turn: the person's branch moved is seen.
    let quiet = take();
    sh(&b.root, &["update-ref", "refs/heads/main", &other]);
    assert!(git_names(&quiet)
        .iter()
        .any(|name| name == "refs/heads/main"));
    sh(&b.root, &["update-ref", "refs/heads/main", &base]);
}

/// What `watch.rs` names as blind spots are blind: if one of them is ever
/// seen, the list in the module's prose is stale.
#[test]
fn the_blind_spots_named_in_the_watch_are_blind() {
    let dir = tempfile::tempdir().unwrap();
    let git = dir.path().join(".git");
    for file in ["HEAD", "worktrees/w/HEAD", "worktrees/w/gitdir"] {
        write(&git, file, "x\n");
    }
    write(&git, "objects/pack/p.pack", "one");
    write(&git, "worktrees/w/hooks/pre-commit", "one");
    let before = watch::git_print(&git).unwrap();
    write(&git, "objects/pack/p.pack", "two");
    write(&git, "objects/ab/cdef", "new");
    write(&git, "worktrees/w/hooks/pre-commit", "two");
    let after = watch::git_print(&git).unwrap();
    assert_eq!(
        watch::print_changes(&before, &after, &[]),
        Vec::<String>::new()
    );
    // while a rule file of the same worktree is seen.
    write(&git, "worktrees/w/gitdir", "y\n");
    let after = watch::git_print(&git).unwrap();
    assert_eq!(
        watch::print_changes(&before, &after, &[]),
        vec!["worktrees/w/gitdir".to_string()]
    );
}

#[test]
fn the_module_prose_names_the_blind_spots() {
    let prose = include_str!("watch.rs");
    for named in [
        "`objects/` (loose objects and packs)",
        "`worktrees/<other>/hooks/`",
        "the person's own branch, on any turn in which the app merged",
        "the window is the writer's WHOLE turn",
    ] {
        assert!(prose.contains(named), "{named}");
    }
}

/// A file the repository ignores that a merged task made is said to the
/// person before the cleanup erases it; a build folder is not listed.
#[tokio::test]
async fn an_ignored_file_a_task_made_is_said_before_the_cleanup_erases_it() {
    if skip() {
        return;
    }
    let b = bench(&[card("only", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let exclude = b.root.join(".git/info/exclude");
    let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
    text.push_str("*.local\nbuild/\n");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(&exclude, text).unwrap();
    let t = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&t.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&t.path(), ".env.local", "SECRET=1\n");
    write(&t.path(), "build/out.o", "x");
    controlled(&b, &ids[0]).await;
    let merged = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert!(merged.is_ok(), "{merged:?}");
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    if cleanup_refused_without_identity(&b, &row).await {
        return;
    }
    let cleared = clean::clear(&b.pool, &b.data, &row).await.unwrap();
    assert!(cleared.whole);
    assert!(!b.root.join(".env.local").exists());
    let said = log_of(&b).await.join("\n");
    assert!(said.contains(".env.local"), "{said}");
    assert!(!said.contains("build"), "{said}");
    assert_eq!(said.matches(".env.local").count(), 1, "{said}");
}

#[test]
fn the_ignored_files_sentence_is_in_every_language() {
    use crate::i18n::{with_locale, Locale};
    let names = vec![".env.local".to_string()];
    let english = clean::ignored_sentence(&names);
    assert!(english.contains(".env.local") && !english.contains('{'));
    for locale in [Locale::Fr, Locale::De, Locale::Es, Locale::It, Locale::PtBr] {
        let there = with_locale(locale, || clean::ignored_sentence(&names));
        assert_ne!(english, there, "{locale:?}");
        assert!(
            there.contains(".env.local") && !there.contains('{'),
            "{there}"
        );
    }
}

// --- B5: a repository git cannot read ----------------------------------------------------------

/// Where git cannot read the repository's configuration (a file it includes
/// that the process may not read; under macOS also one outside the
/// repository), the reason is git's, never "on no branch".
#[cfg(unix)]
#[tokio::test]
async fn a_configuration_git_cannot_read_gives_its_reason_not_no_branch() {
    use std::os::unix::fs::PermissionsExt as _;
    if skip() {
        return;
    }
    let b = bench(&[card("only", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let outside = b.dir.path().join("outside.cfg");
    std::fs::write(&outside, "[user]\n\tname = x\n").unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&outside).is_ok() {
        eprintln!("skipped: this process reads a file with no permission (root)");
        return;
    }
    let git = b.root.join(".git");
    let mut config = std::fs::read_to_string(git.join("config")).unwrap();
    config.push_str(&format!("[include]\n\tpath = {}\n", outside.display()));
    std::fs::write(git.join("config"), config).unwrap();
    let got = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0]).await;
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o600)).unwrap();
    let error = got.unwrap_err();
    assert_eq!(error.code, "code_team_git_unreadable", "{error:?}");
    assert!(
        error.message.contains("Git could not read this repository"),
        "{}",
        error.message
    );
    assert!(!error.message.contains("on no branch"), "{}", error.message);
}

/// A detached head is still said as one.
#[tokio::test]
async fn a_detached_head_is_still_no_branch() {
    if skip() {
        return;
    }
    let b = bench(&[card("only", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let commit = head(&b.root);
    sh(&b.root, &["checkout", "-q", "--detach", &commit]);
    let error = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_detached", "{error:?}");
}

/// The include of a readable file outside the repository: where the app's git
/// has no profile the tree is made, where it has one (macOS) the reason is
/// said, never "on no branch".
#[tokio::test]
async fn an_include_outside_the_repository_works_or_says_why() {
    if skip() {
        return;
    }
    let b = bench(&[card("only", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let outside = b.dir.path().join("outside.cfg");
    std::fs::write(&outside, "[user]\n\tname = x\n").unwrap();
    let git = b.root.join(".git");
    let mut config = std::fs::read_to_string(git.join("config")).unwrap();
    config.push_str(&format!("[include]\n\tpath = {}\n", outside.display()));
    std::fs::write(git.join("config"), config).unwrap();
    match trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0]).await {
        Ok(row) => assert!(row.path().is_dir()),
        Err(error) => {
            assert_eq!(error.code, "code_team_git_unreadable", "{error:?}");
        }
    }
}

// --- B6: builders in parallel refused at the launch where git cannot take the path ------------

/// The launch reads the folder as it records it, plain wherever Windows has a
/// plain name for it: what is still verbatim has none (past 260 characters,
/// a volume with no drive letter), and a share cannot prove its trees.
#[test]
fn a_path_git_cannot_take_refuses_builders_in_parallel_at_the_launch() {
    let verbatim = r"\\?\C:\project";
    let refused = trees::path_refusal(2, verbatim, true).unwrap();
    assert_eq!(refused.code, "code_team_windows_path");
    assert!(
        refused.message.contains("git does not take"),
        "{}",
        refused.message
    );
    let share = trees::path_refusal(2, r"\\srv\share\project", true).unwrap();
    assert_eq!(share.code, "code_team_windows_share");
    assert!(share.message.contains("network share"), "{}", share.message);
    // One builder at a time, another system, a plain path: allowed.
    assert!(trees::path_refusal(0, verbatim, true).is_none());
    assert!(trees::path_refusal(2, verbatim, false).is_none());
    assert!(trees::path_refusal(2, r"C:\project", true).is_none());
    assert!(trees::path_refusal(2, "/home/me/project", true).is_none());
}

/// Through the launch itself (Windows): a verbatim spelling of a place with a
/// plain name starts, and the loop records the plain one; a share and a path
/// only the verbatim form can write are refused, with nothing started.
#[cfg(windows)]
#[tokio::test]
async fn a_launch_with_builders_in_parallel_records_a_plain_path_or_is_refused_at_once() {
    use crate::code::team::orchestrator::drive;
    use crate::code::team::orchestrator::test_support::{mandate, pool, price_of, seats};
    async fn start(tree: &str, parallel: i64) -> (sqlx_sqlite::SqlitePool, Result<(), String>) {
        let pool = pool().await;
        mandate(&pool, "m77").await;
        crate::code::team::cards::create(
            &pool,
            "m77",
            &[card("only", &["src/a.rs"], 5.0)],
            1_000.0,
        )
        .await
        .unwrap();
        let seated = seats();
        let launch = drive::Launch {
            mandate_id: "m77",
            composition: "power",
            seats: &seated,
            tree,
            brief: "A small Rust project.",
            parallel,
            confirmed: true,
            surface_listening: true,
        };
        let started = drive::start(&pool, &price_of, &launch)
            .await
            .map(|_| ())
            .map_err(|error| error.code);
        (pool, started)
    }
    async fn recorded(pool: &sqlx_sqlite::SqlitePool) -> Option<String> {
        sqlx::query::query("SELECT tree FROM code_team_loops WHERE mandate_id = 'm77'")
            .fetch_optional(pool)
            .await
            .unwrap()
            .map(|row| sqlx::row::Row::get(&row, "tree"))
    }
    let (pool, started) = start(r"\\?\C:\project", 2).await;
    assert_eq!(started, Ok(()));
    assert_eq!(recorded(&pool).await.as_deref(), Some(r"C:\project"));

    let (pool, started) = start(r"\\?\UNC\srv\share\project", 2).await;
    assert_eq!(started, Err("code_team_windows_share".to_string()));
    assert!(recorded(&pool).await.is_none());
    assert!(rows::settings(&pool, "m77").await.unwrap().is_none());

    let long = format!(r"\\?\C:\{}", "a".repeat(300));
    let (pool, started) = start(&long, 2).await;
    assert_eq!(started, Err("code_team_windows_path".to_string()));
    assert!(recorded(&pool).await.is_none());

    // A device path (`\\.\C:\...`) is refused by name at the launch, not
    // left to fail at the first tree (audit of the Windows pass, B3).
    for device in [r"\\.\C:\project", "//./C:/project", r"\??\C:\project"] {
        let (pool, started) = start(device, 2).await;
        assert_eq!(
            started,
            Err("code_team_windows_path".to_string()),
            "{device}"
        );
        assert!(recorded(&pool).await.is_none(), "{device}");
    }

    // One builder at a time still starts there.
    let (_pool, started) = start(&long, 0).await;
    assert_eq!(started, Ok(()));
}
