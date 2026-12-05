//! The fourth pass of C7.7: what the third audit left (2026-12-04), each with
//! a test that fails on the old code and a mutant that it kills.

use std::path::Path;

use serde_json::json;

use super::merge::{self, Sent};
use super::rows;
use super::tests_support::{bench, card, card_ids, sh, skip, Bench};
use super::{clean, trees};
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

// --- B1 (audit): the shapes of a verbatim path, pure, so Windows runs them too ----------------

/// The refusal is of a verbatim path whatever follows `\\?\`: a drive in
/// either case, a UNC share, a volume. It is pure, so the PC runs it as well.
#[test]
fn the_verbatim_refusal_reads_every_shape_of_a_verbatim_path() {
    for (path, windows, parallel, refused) in [
        (r"\\?\C:\p", true, 1, true),
        (r"\\?\c:\p", true, 8, true),
        (r"\\?\UNC\srv\share\p", true, 2, true),
        (r"\\?\Volume{1234}\p", true, 2, true),
        (r"\\?\C:\p", true, 0, false),
        (r"\\?\C:\p", false, 2, false),
        (r"\\.\C:\p", true, 2, false),
        (r"//?/C:/p", true, 2, false),
        (r"C:\p", true, 2, false),
        ("", true, 2, false),
        (r"\\?\C:\p", true, -1, false),
    ] {
        let got = trees::verbatim_refusal(parallel, path, windows);
        assert_eq!(
            got.is_some(),
            refused,
            "{path:?} windows={windows} parallel={parallel}"
        );
    }
}

// --- B2: past ten ignored files, the sentence says how many more ---------------------------------

fn names(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("f{n:02}.local")).collect()
}

#[test]
fn the_ignored_files_sentence_counts_the_ones_it_does_not_name() {
    let ten = clean::ignored_sentence(&names(10));
    assert!(ten.contains("f09.local") && !ten.contains("more"), "{ten}");
    let eleven = clean::ignored_sentence(&names(11));
    assert!(
        eleven.contains("f09.local") && !eleven.contains("f10.local"),
        "{eleven}"
    );
    assert!(eleven.contains("and 1 more"), "{eleven}");
    let fourteen = clean::ignored_sentence(&names(14));
    assert!(fourteen.contains("and 4 more"), "{fourteen}");
    assert!(!fourteen.contains("f10.local"), "{fourteen}");
}

#[test]
fn the_count_of_the_ignored_files_not_named_is_in_every_language() {
    use crate::i18n::{with_locale, Locale};
    let many = names(14);
    let english = clean::ignored_sentence(&many);
    assert!(
        english.contains("and 4 more") && !english.contains('{'),
        "{english}"
    );
    for locale in [Locale::Fr, Locale::De, Locale::Es, Locale::It, Locale::PtBr] {
        let there = with_locale(locale, || clean::ignored_sentence(&many));
        assert_ne!(english, there, "{locale:?}");
        assert!(
            there.contains("f09.local") && there.contains('4') && !there.contains('{'),
            "{locale:?}: {there}"
        );
        assert!(!there.contains("f10.local"), "{locale:?}: {there}");
    }
}

/// End to end: fourteen ignored files erased with a tree, the log says ten and the four others.
#[tokio::test]
async fn fourteen_ignored_files_erased_are_said_ten_named_and_four_counted() {
    if skip() {
        return;
    }
    let b = bench(&[card("only", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let exclude = b.root.join(".git/info/exclude");
    let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
    text.push_str("*.local\n");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(&exclude, text).unwrap();
    let t = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&t.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    for name in names(14) {
        write(&t.path(), &name, "x");
    }
    controlled(&b, &ids[0]).await;
    let merged = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert!(merged.is_ok(), "{merged:?}");
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    let cleared = clean::clear(&b.pool, &b.data, &row).await.unwrap();
    assert!(cleared.whole);
    let said = log_of(&b).await.join("\n");
    assert!(
        said.contains("f09.local") && !said.contains("f10.local"),
        "{said}"
    );
    assert!(said.contains("and 4 more"), "{said}");
}

// --- B3: every flagged file the merge touches is named, not only the one git cites ------------

async fn two_flagged(first: &str, second: &str) {
    let b = bench(
        &[card("only", &["src/a.rs", "src/b.rs", "src/c.rs"], 5.0)],
        2,
    )
    .await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    sh(&b.root, &["update-index", first, "src/a.rs"]);
    sh(&b.root, &["update-index", second, "src/b.rs"]);
    // A file the person flagged that the task does not touch is theirs alone.
    sh(&b.root, &["update-index", "--assume-unchanged", "src/d.rs"]);
    write(&b.root, "src/d.rs", "PERSON LOCAL EDIT D\n");
    write(&b.root, "src/a.rs", "PERSON LOCAL EDIT A\n");
    write(&b.root, "src/b.rs", "PERSON LOCAL EDIT B\n");
    assert_eq!(
        sh(&b.root, &["status", "--porcelain"]),
        "",
        "{first} {second}"
    );
    let t = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&t.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&t.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    write(&t.path(), "src/c.rs", "pub fn c() -> u32 { 30 }\n");
    controlled(&b, &ids[0]).await;
    let before = head(&b.root);
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let Err(Sent::Dirty(names)) = &got else {
        panic!("{first} {second}: {got:?}");
    };
    // Both flagged files, and not the one the person left alone.
    assert_eq!(
        names,
        &vec!["src/a.rs".to_string(), "src/b.rs".to_string()],
        "{first} {second}"
    );
    let sentence = got.unwrap_err().sentence();
    assert!(
        sentence.contains("src/a.rs") && sentence.contains("src/b.rs"),
        "{sentence}"
    );
    assert!(
        !sentence.contains("src/c.rs") && !sentence.contains("src/d.rs"),
        "{sentence}"
    );
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "PERSON LOCAL EDIT A\n"
    );
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/b.rs")).unwrap(),
        "PERSON LOCAL EDIT B\n"
    );
    assert_eq!(head(&b.root), before);
}

#[tokio::test]
async fn two_files_flagged_assume_unchanged_are_both_named() {
    if skip() {
        return;
    }
    two_flagged("--assume-unchanged", "--assume-unchanged").await;
}

#[tokio::test]
async fn two_files_flagged_skip_worktree_are_both_named() {
    if skip() {
        return;
    }
    two_flagged("--skip-worktree", "--skip-worktree").await;
}

#[tokio::test]
async fn a_file_of_each_flag_is_named_with_the_other() {
    if skip() {
        return;
    }
    two_flagged("--assume-unchanged", "--skip-worktree").await;
}
