//! The second pass of C7.7: what the independent audit found, each with a test
//! that goes through the product's own loop, executor and git with a fake
//! operator in place of the model (or, where the loop adds nothing, through
//! the merge itself), and a mutant.

use std::path::Path;

use serde_json::json;

use super::merge::{self, Sent};
use super::rows;
use super::tests_support::{
    bench, card, card_ids, git_ok, sh, skip, try_bench, window, Bench, Effs, Operator_,
};
use super::watch;
use super::{trees, Phase};
use crate::code::team::orchestrator::drive::Drove;
use crate::code::team::orchestrator::ledger::{self, Intent};
use crate::code::team::orchestrator::{Outcome, Phase as LoopPhase};

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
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

fn head(root: &Path) -> String {
    sh(root, &["rev-parse", "HEAD"])
}

fn count_files(folder: &Path) -> usize {
    std::fs::read_dir(folder).map_or(0, |read| read.flatten().count())
}

/// What the card says to the pilot, in its log.
async fn said(b: &Bench) -> Vec<String> {
    let mut out = Vec::new();
    for card in crate::code::team::cards::list(&b.pool, &b.mandate)
        .await
        .unwrap()
    {
        for entry in card.log.iter().filter(|entry| entry.author == "app") {
            out.push(format!("{}: {}", card.status, entry.text));
        }
    }
    out
}

/// A loop of one card in a parallel loop, its builder writing `files`.
async fn one_card_loop(
    scope: &[&str],
    files: &[(String, String)],
) -> (Bench, Effs, Operator_, String) {
    let b = bench(&[card("only", scope, 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    op.writes(&ids[0], &refs);
    (b, fx, op, ids[0].clone())
}

// --- D1: a task of more than 2,000 files ---------------------------------------------------

#[tokio::test]
async fn a_task_of_more_than_two_thousand_files_is_refused_and_its_tree_kept() {
    if skip() {
        return;
    }
    let files: Vec<(String, String)> = (0..2_001)
        .map(|n| (format!("bulk/f{n}.txt"), format!("file {n}\n")))
        .collect();
    let (b, fx, op, task) = one_card_loop(&["bulk/"], &files).await;
    let before = head(&b.root);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    // Nothing of it is in the person's branch or folder: not 2,000, not one.
    assert_eq!(head(&b.root), before);
    assert!(!b.root.join("bulk").exists());
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    // The tree is kept, whole, and the person reads why.
    let tree = rows::of_task(&b.pool, &task).await.unwrap().unwrap();
    assert_eq!(tree.phase, Phase::Paused, "{tree:?}");
    assert_eq!(count_files(&tree.path().join("bulk")), 2_001);
    let said = said(&b).await.join("\n");
    assert!(said.contains("more than 2000 files"), "{said}");
}

#[tokio::test]
async fn a_folder_with_more_changes_than_the_status_lists_is_never_written_over() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    // The person's own changes: more than the status lists.
    for n in 0..2_001 {
        write(&b.root, &format!("junk/f{n}.txt"), "x\n");
    }
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert_eq!(got, Err(Sent::TooManyChanges));
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 1 }\n"
    );
}

// --- D2: a file the person's repository ignores ---------------------------------------------

#[tokio::test]
async fn a_task_that_unignores_a_path_never_overwrites_the_persons_ignored_file() {
    if skip() {
        return;
    }
    let files = vec![
        (".gitignore".to_string(), ".env\n".to_string()),
        (
            "secrets.local".to_string(),
            "written by the task\n".to_string(),
        ),
    ];
    let (b, fx, op, _task) = one_card_loop(&[".gitignore", "secrets.local"], &files).await;
    write(&b.root, ".gitignore", ".env\nsecrets.local\n");
    sh(&b.root, &["add", ".gitignore"]);
    sh(&b.root, &["commit", "-q", "-m", "ignore"]);
    write(&b.root, "secrets.local", "THE PERSON'S SECRET\n");
    let before = head(&b.root);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert_eq!(
        std::fs::read_to_string(b.root.join("secrets.local")).unwrap(),
        "THE PERSON'S SECRET\n"
    );
    assert_eq!(head(&b.root), before);
    let said = said(&b).await.join("\n");
    assert!(said.contains("secrets.local"), "{said}");
}

// --- D3, D7: what the repository's rules may make git run ------------------------------------

#[tokio::test]
async fn a_merge_driver_the_repository_names_is_never_run_and_the_reason_is_said() {
    if skip() {
        return;
    }
    let files = vec![(
        "src/a.rs".to_string(),
        "pub fn a() -> u32 { 10 }\n".to_string(),
    )];
    let (b, fx, op, _task) = one_card_loop(&["src/a.rs"], &files).await;
    let marker = b.dir.path().join("PWNED-merge-driver");
    let git = b.root.join(".git");
    let mut config = std::fs::read_to_string(git.join("config")).unwrap();
    config.push_str(&format!(
        "[merge \"evil\"]\n\tname = evil\n\tdriver = sh -c 'touch {m}; cp %B %A' x %O %A %B\n",
        // `/`: git reads a `\` in a value as an escape (Windows).
        m = marker.display().to_string().replace('\\', "/")
    ));
    std::fs::write(git.join("config"), config).unwrap();
    std::fs::create_dir_all(git.join("info")).unwrap();
    std::fs::write(git.join("info/attributes"), "src/a.rs merge=evil\n").unwrap();
    let before = head(&b.root);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert!(!marker.exists(), "git ran the driver");
    assert_eq!(head(&b.root), before);
    let said = said(&b).await.join("\n");
    assert!(
        said.contains("merge driver") && said.contains("merge.evil.driver"),
        "{said}"
    );
    assert!(!said.contains("2.38"), "{said}");
}

#[tokio::test]
async fn a_change_of_the_rules_after_the_first_turn_refuses_the_merge() {
    if skip() {
        return;
    }
    let files = vec![(
        "src/a.rs".to_string(),
        "pub fn a() -> u32 { 10 }\n".to_string(),
    )];
    let (b, fx, op, task) = one_card_loop(&["src/a.rs"], &files).await;
    // A stray process, after the turn is over and before the merge.
    let attributes = b.root.join(".git/info/attributes");
    fx.at_control.lock().unwrap().push((
        task.clone(),
        attributes.to_string_lossy().into_owned(),
        "src/a.rs merge=union\n".into(),
    ));
    let before = head(&b.root);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert_eq!(head(&b.root), before);
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 1 }\n"
    );
    let said = said(&b).await.join("\n");
    assert!(
        said.contains("configuration or attributes") && said.contains("info/attributes"),
        "{said}"
    );
}

#[test]
fn a_merge_git_did_not_compute_says_gits_words_and_no_old_version() {
    let sentence = Sent::Unsupported("fatal: Operation not permitted".into()).sentence();
    assert!(sentence.contains("Operation not permitted"), "{sentence}");
    assert!(!sentence.contains("2.38"), "{sentence}");
    assert_eq!(Sent::Unsupported(String::new()).code(), "git_failed");
}

// --- D4: the branch of another card -----------------------------------------------------------

#[tokio::test]
async fn a_write_to_another_cards_branch_is_seen_and_the_apps_own_moves_are_not() {
    if skip() {
        return;
    }
    let b = bench(
        &[
            card("alpha", &["src/a.rs"], 5.0),
            card("bravo", &["src/b.rs"], 5.0),
        ],
        2,
    )
    .await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let c = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    let scope = vec!["src/a.rs".to_string()];
    let marks = watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    let look = |marks: &watch::Marks| {
        watch::escapes(&b.data, &b.root, &a.path(), &scope, &[], marks).unwrap()
    };
    // The turn's own tree commits on its own branch: its own.
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    sh(&a.path(), &["add", "-A"]);
    sh(&a.path(), &["commit", "-q", "-m", "mine"]);
    assert_eq!(look(&marks).escapes, vec![], "its own branch is its own");
    // The app's own git commits on the other card's branch: not a write.
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    trees::commit_work(&b.data, &c, "work").unwrap();
    assert_eq!(
        look(&marks).escapes,
        vec![],
        "the app's own git is not a write"
    );
    // A turn that starts after that plants a commit on the other card's
    // branch: seen. (A write into a branch the app moved during the SAME turn
    // is not told apart from the app's own; said in `watch.rs`.)
    let marks = watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    let tip = sh(&b.root, &["rev-parse", &format!("refs/heads/{}", c.branch)]);
    let planted = sh(
        &b.root,
        &[
            "commit-tree",
            &format!("{tip}^{{tree}}"),
            "-p",
            &tip,
            "-m",
            "planted",
        ],
    );
    sh(
        &b.root,
        &["update-ref", &format!("refs/heads/{}", c.branch), &planted],
    );
    let seen = look(&marks);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == "git" && e.names.iter().any(|n| n.ends_with(&c.branch))),
        "{:?}",
        seen.escapes
    );
}

// --- D5: Windows ------------------------------------------------------------------------------

/// Builders in parallel on this system work: the launch starts and the
/// first tree is made, Windows included now that the loop records its
/// folder plainly (the path refusals of a share or a path only the verbatim
/// form writes are their own tests). Never "the folder is on no branch" for a
/// folder that has one.
#[tokio::test]
async fn parallel_on_this_system_works_or_is_refused_in_a_clear_sentence() {
    if !git_ok() {
        eprintln!("skipped: the trusted git here is older than the app requires");
        return;
    }
    let b = try_bench(&[card("alpha", &["src/a.rs"], 5.0)], 2)
        .await
        .unwrap_or_else(|error| panic!("the launch is refused: {error:?}"));
    assert!(!b.root.to_string_lossy().starts_with(r"\\?\"));
    let ids = card_ids(&b.pool, &b.mandate).await;
    let row = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap_or_else(|error| panic!("no tree is made: {error:?}"));
    assert_eq!(row.phase, Phase::Ready);
    assert!(row.path().is_dir());
    assert!(!row.root.starts_with(r"\\?\"), "{}", row.root);
    // Git took the tree's path: it lists the tree as one of its own.
    let listed = sh(&b.root, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains(&ids[0]), "{listed}");
}

// --- D6: the sentences of the watch and of the merge ------------------------------------------

#[test]
fn the_sentences_of_a_merge_and_of_the_watch_are_in_every_language() {
    use crate::i18n::{with_locale, Locale};
    let names = vec!["src/a.rs".to_string(), "b.txt".to_string()];
    let sents = [
        Sent::NotControlled,
        Sent::Conflict(names.clone()),
        Sent::BaseMoved,
        Sent::Dirty(names.clone()),
        Sent::Unsupported("why".into()),
        Sent::TooManyChanges,
        Sent::Driver(names.clone()),
        Sent::RulesChanged(names.clone()),
        Sent::Busy,
        Sent::Changed(names.clone()),
        Sent::NotReady,
    ];
    let mut sentences: Vec<String> = sents.iter().map(Sent::sentence).collect();
    for place in ["main", "git", "scope", "chain", "limit", "b-card"] {
        sentences.push(
            watch::Escape {
                place: place.into(),
                names: names.clone(),
            }
            .sentence(),
        );
    }
    assert!(sentences.iter().all(|s| !s.contains('{')), "{sentences:?}");
    for locale in [Locale::Fr, Locale::De, Locale::Es, Locale::It, Locale::PtBr] {
        let there: Vec<String> = with_locale(locale, || {
            let mut out: Vec<String> = sents.iter().map(Sent::sentence).collect();
            for place in ["main", "git", "scope", "chain", "limit", "b-card"] {
                out.push(
                    watch::Escape {
                        place: place.into(),
                        names: names.clone(),
                    }
                    .sentence(),
                );
            }
            out
        });
        for (english, other) in sentences.iter().zip(&there) {
            assert_ne!(english, other, "{locale:?}: {english}");
            assert!(!other.contains('{'), "{locale:?}: {other}");
        }
    }
}

// --- The survivors of the audit's mutants ------------------------------------------------------

/// A merge of a task into a branch the person has left: the same commit under
/// another branch name is a moved base all the same (A2).
#[tokio::test]
async fn a_branch_renamed_on_the_same_commit_is_a_moved_base() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    sh(&b.root, &["switch", "-q", "-c", "elsewhere"]);
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert_eq!(got, Err(Sent::BaseMoved));
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 1 }\n"
    );
}

/// A file in conflict in the tree is never committed as if it were whole (A3).
#[tokio::test]
async fn a_tree_that_holds_a_file_in_conflict_is_not_committed() {
    if skip() {
        return;
    }
    use std::io::Write as _;
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let mut oids = Vec::new();
    for text in ["base\n", "ours\n", "theirs\n"] {
        write(&a.path(), "scratch.txt", text);
        oids.push(sh(&a.path(), &["hash-object", "-w", "scratch.txt"]));
    }
    std::fs::remove_file(a.path().join("scratch.txt")).unwrap();
    sh(&a.path(), &["update-index", "--force-remove", "src/a.rs"]);
    let info = format!(
        "100644 {} 1\tsrc/a.rs\n100644 {} 2\tsrc/a.rs\n100644 {} 3\tsrc/a.rs\n",
        oids[0], oids[1], oids[2]
    );
    let mut child = crate::code::repo_git::test_git()
        .current_dir(a.path())
        .args(["update-index", "--index-info"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(info.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0]).await;
    let error = got.unwrap_err();
    assert_eq!(error.code, "code_team_tree_conflicted", "{error:?}");
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 1 }\n"
    );
}

/// An index of the person's that names a file inside `.git` is refused before
/// anything is written (A1).
#[tokio::test]
async fn an_index_of_the_person_naming_a_git_file_is_refused_before_the_merge() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    // The index as git wrote it, with one entry more: a path inside `.git`.
    let listed = sh(&b.root, &["ls-files", "-s"]);
    let mut entries: Vec<(String, String)> = listed
        .lines()
        .filter_map(|line| {
            let (meta, path) = line.split_once('\t')?;
            Some((path.to_string(), meta.split(' ').nth(1)?.to_string()))
        })
        .collect();
    let some = entries[0].1.clone();
    entries.push((".git/hooks/evil".to_string(), some));
    entries.sort();
    let mut body = b"DIRC".to_vec();
    body.extend(2u32.to_be_bytes());
    body.extend(u32::try_from(entries.len()).unwrap().to_be_bytes());
    for (name, oid) in &entries {
        let mut stat = [0u8; 40];
        stat[24..28].copy_from_slice(&0o100_644u32.to_be_bytes());
        body.extend(stat);
        body.extend((0..20).map(|i| u8::from_str_radix(&oid[2 * i..2 * i + 2], 16).unwrap()));
        body.extend(u16::try_from(name.len()).unwrap().to_be_bytes());
        body.extend(name.as_bytes());
        let total = (62 + name.len() + 8) & !7;
        body.extend(std::iter::repeat_n(0u8, total - (62 + name.len())));
    }
    let digest = sha1_smol::Sha1::from(&body).digest().bytes();
    body.extend(digest);
    std::fs::write(b.root.join(".git/index"), body).unwrap();
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0]).await;
    let error = got.unwrap_err();
    assert_eq!(error.code, "code_git_index_unsafe", "{error:?}");
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 1 }\n"
    );
}

/// A restart settles the merges of a folder one at a time with the others:
/// it waits for the folder's lock (A14).
#[tokio::test]
async fn a_restart_waits_for_the_folders_lock_before_it_settles_a_merge() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    let root = b.root.to_string_lossy().into_owned();
    merge::CUTS
        .lock()
        .unwrap()
        .push(("merge_after_begin".into(), root.clone()));
    let (pool, data, mandate, task) = (
        b.pool.clone(),
        b.data.clone(),
        b.mandate.clone(),
        ids[0].clone(),
    );
    let cut = tokio::spawn(async move { merge::merge(&pool, &data, &mandate, &task).await }).await;
    merge::CUTS
        .lock()
        .unwrap()
        .retain(|(_, folder)| *folder != root);
    assert!(cut.is_err());
    let guard = merge::alone(&root).await;
    let (pool, data, mandate) = (b.pool.clone(), b.data.clone(), b.mandate.clone());
    let restart = tokio::spawn(async move { merge::recover(&pool, &data, &mandate).await });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(
        !restart.is_finished(),
        "the restart settled a merge while the folder was held"
    );
    drop(guard);
    let said = restart.await.unwrap().unwrap();
    assert_eq!(said.len(), 1);
}

/// A card that has spent all its budget is not serialized into a copy with
/// nothing to spend: the pilot is told why (A7).
#[tokio::test]
async fn a_serialization_of_a_card_with_nothing_left_is_refused_and_said() {
    if skip() {
        return;
    }
    use crate::code::team::orchestrator::drive;
    let cards = vec![
        card("wanderer", &["src/a.rs"], 5.0),
        card("steady", &["src/a.rs", "src/b.rs"], 5.0),
    ];
    let b = bench(&cards, 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    let rogue = b.root.join("src/d.rs");
    op.writes(
        &ids[0],
        &[
            ("src/a.rs", "pub fn a() -> u32 { 10 }\n"),
            (&rogue.to_string_lossy(), "pub fn d() -> u32 { 666 }\n"),
        ],
    );
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    sqlx::query::query("UPDATE code_team_tasks SET spent_usd = budget_usd WHERE id = ?")
        .bind(&ids[0])
        .execute(&b.pool)
        .await
        .unwrap();
    let decided = drive::decide(
        &b.pool,
        &fx,
        &b.mandate,
        drive::Decision::Serialize {
            task_id: ids[0].clone(),
            after_task_id: ids[1].clone(),
        },
    )
    .await;
    let error = decided.unwrap_err();
    assert_eq!(error.code, "code_team_serialize_no_budget", "{error:?}");
}

/// The app moving its own refs excuses those refs alone: a foreign ref slipped
/// into `packed-refs` at the same time is still seen, entry by entry.
#[tokio::test]
async fn a_foreign_packed_ref_is_seen_while_the_app_moves_its_own() {
    if skip() {
        return;
    }
    let b = bench(
        &[
            card("alpha", &["src/a.rs"], 5.0),
            card("bravo", &["src/b.rs"], 5.0),
        ],
        2,
    )
    .await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let c = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    let scope = vec!["src/a.rs".to_string()];
    let marks = watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    // The app commits on the other card's branch, and packs that ref.
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    trees::commit_work(&b.data, &c, "work").unwrap();
    let tip = sh(&b.root, &["rev-parse", &format!("refs/heads/{}", c.branch)]);
    let packed = b.root.join(".git/packed-refs");
    std::fs::write(&packed, format!("{tip} refs/heads/{}\n", c.branch)).unwrap();
    let look = || watch::escapes(&b.data, &b.root, &a.path(), &scope, &[], &marks).unwrap();
    assert_eq!(
        look().escapes,
        vec![],
        "the app's own packed ref is its own"
    );
    // The task slips a foreign ref in beside it.
    std::fs::write(
        &packed,
        format!("{tip} refs/heads/{}\n{tip} refs/heads/foreign\n", c.branch),
    )
    .unwrap();
    let seen = look();
    assert!(
        seen.escapes.iter().any(|e| e.place == "git"
            && e.names
                .contains(&"packed-refs:refs/heads/foreign".to_string())),
        "{:?}",
        seen.escapes
    );
}

// --- The packed refs are read as git reads them -------------------------------------------------

const OID: &str = "1111111111111111111111111111111111111111";
const OID2: &str = "2222222222222222222222222222222222222222";
const HEADER: &str = "# pack-refs with: peeled fully-peeled sorted";

fn packed_print(content: &[u8]) -> Result<std::collections::BTreeMap<String, String>, String> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("packed-refs"), content).unwrap();
    watch::git_print(dir.path())
}

#[test]
fn packed_refs_are_kept_entry_by_entry_with_their_header_and_their_digest() {
    let got = packed_print(
        format!("{HEADER}\n{OID} refs/heads/a\n^{OID2}\n{OID2} refs/tags/t\n").as_bytes(),
    )
    .unwrap();
    assert_eq!(got["packed-refs#header"], HEADER);
    assert_eq!(got["packed-refs:refs/heads/a"], format!("{OID}^{OID2}"));
    assert_eq!(got["packed-refs:refs/tags/t"], OID2);
    assert_eq!(got["packed-refs#order"], "refs/heads/a\nrefs/tags/t");
}

#[test]
fn what_git_would_read_otherwise_is_a_failure_to_check_never_a_shorter_list() {
    let twice = format!("{OID} refs/heads/a\n{OID2} refs/heads/a\n");
    let middle = format!("{OID} refs/heads/a\n# changed\n{OID2} refs/heads/b\n");
    let orphan = format!("^{OID}\n{OID} refs/heads/a\n");
    let second_peel = format!("{OID} refs/heads/a\n^{OID}\n^{OID2}\n");
    for (what, content) in [
        ("twice", twice.as_bytes().to_vec()),
        ("comment in the middle", middle.as_bytes().to_vec()),
        ("orphan peel", orphan.as_bytes().to_vec()),
        ("second peel", second_peel.as_bytes().to_vec()),
        ("no commit", b"refs/heads/a\n".to_vec()),
        (
            "not UTF-8",
            [
                format!("{OID} refs/heads/").as_bytes(),
                &[0xff, 0xfe, b'\n'],
            ]
            .concat(),
        ),
    ] {
        assert!(packed_print(&content).is_err(), "{what}");
    }
}

#[test]
fn a_changed_header_a_reordered_file_and_a_foreign_entry_are_all_seen() {
    let base =
        packed_print(format!("{HEADER}\n{OID} refs/heads/a\n{OID2} refs/heads/b\n").as_bytes())
            .unwrap();
    let header = packed_print(
        format!("# pack-refs with: other\n{OID} refs/heads/a\n{OID2} refs/heads/b\n").as_bytes(),
    )
    .unwrap();
    assert_eq!(
        watch::print_changes(&base, &header, &[]),
        vec!["packed-refs".to_string(), "packed-refs#header".to_string()]
    );
    // Same entries in another order (a header without `sorted`): no entry
    // differs, the whole file does.
    let loose = "# pack-refs with: peeled";
    let base_loose =
        packed_print(format!("{loose}\n{OID} refs/heads/a\n{OID2} refs/heads/b\n").as_bytes())
            .unwrap();
    let reordered =
        packed_print(format!("{loose}\n{OID2} refs/heads/b\n{OID} refs/heads/a\n").as_bytes())
            .unwrap();
    assert_eq!(
        watch::print_changes(&base_loose, &reordered, &[]),
        vec!["packed-refs".to_string()]
    );
    // An excused entry explains the digest, and nothing else.
    let moved =
        packed_print(format!("{HEADER}\n{OID} refs/heads/a\n{OID} refs/heads/b\n").as_bytes())
            .unwrap();
    assert_eq!(
        watch::print_changes(&base, &moved, &["packed-refs:refs/heads/b"]),
        Vec::<String>::new()
    );
    assert_eq!(
        watch::print_changes(&base, &moved, &[]),
        vec![
            "packed-refs".to_string(),
            "packed-refs:refs/heads/b".to_string()
        ]
    );
}

#[cfg(unix)]
#[test]
fn packed_refs_replaced_by_a_link_is_seen_and_never_followed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("packed-refs"),
        format!("{OID} refs/heads/a\n"),
    )
    .unwrap();
    let before = watch::git_print(dir.path()).unwrap();
    std::fs::remove_file(dir.path().join("packed-refs")).unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, format!("{OID} refs/heads/a\n")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.path().join("packed-refs")).unwrap();
    let after = watch::git_print(dir.path()).unwrap();
    assert!(after["packed-refs"].starts_with("link:"), "{after:?}");
    assert!(!after.keys().any(|k| k.starts_with("packed-refs:")));
    assert!(
        watch::print_changes(&before, &after, &["packed-refs:refs/heads/a"])
            .contains(&"packed-refs".to_string())
    );
    // A fifo or a folder is no packed refs file.
    std::fs::remove_file(dir.path().join("packed-refs")).unwrap();
    std::fs::create_dir(dir.path().join("packed-refs")).unwrap();
    assert!(watch::git_print(dir.path()).is_err());
}

#[test]
fn a_giant_packed_refs_is_refused_not_read() {
    let dir = tempfile::tempdir().unwrap();
    // Distinct names so the refusal is the size's, not a duplicate's.
    let mut text = String::new();
    let mut n = 0;
    while (text.len() as u64) <= watch::MAX_PACKED_BYTES {
        text.push_str(&format!("{OID} refs/heads/b{n:09}\n"));
        n += 1;
    }
    std::fs::write(dir.path().join("packed-refs"), text).unwrap();
    let why = watch::git_print(dir.path()).unwrap_err();
    assert!(why.contains("too large"), "{why}");
}

// --- The net of the packed refs: the file rebuilt, without the refs the app moved ----------------

const OID3: &str = "3333333333333333333333333333333333333333";

#[test]
fn packed_refs_that_cannot_be_read_back_as_written_are_refused() {
    let sorted = format!("{HEADER}\n{OID} refs/heads/b\n{OID} refs/heads/a\n");
    let unsorted_without_the_word =
        format!("# pack-refs with: peeled\n{OID} refs/heads/b\n{OID} refs/heads/a\n");
    assert!(
        packed_print(sorted.as_bytes()).is_err(),
        "out of order under `sorted`"
    );
    assert!(packed_print(unsorted_without_the_word.as_bytes()).is_ok());
    for (what, content) in [
        ("a carriage return", format!("{OID} refs/heads/a\r\n")),
        (
            "a carriage return inside",
            format!("{OID} refs/heads/a\rx\n"),
        ),
        (
            "a non hexadecimal oid",
            format!("{} refs/heads/a\n", "z".repeat(40)),
        ),
        ("a short oid", "1234 refs/heads/a\n".to_string()),
        (
            "a non hexadecimal peeled oid",
            format!("{OID} refs/heads/a\n^{}\n", "g".repeat(40)),
        ),
        ("no final newline", format!("{OID} refs/heads/a")),
        ("a blank line", format!("{OID} refs/heads/a\n\n")),
    ] {
        assert!(packed_print(content.as_bytes()).is_err(), "{what}");
    }
}

/// The app moves a ref of its own; the task reorders the other lines, or
/// changes bytes no entry shows. Every one is seen, the app's move alone is not.
#[test]
fn the_packed_refs_net_excuses_the_apps_ref_and_nothing_else() {
    let skip = ["packed-refs:refs/heads/app"];
    let base = packed_print(
        format!("{HEADER}\n{OID} refs/heads/a\n{OID} refs/heads/app\n{OID2} refs/heads/b\n")
            .as_bytes(),
    )
    .unwrap();
    let app_moved = packed_print(
        format!("{HEADER}\n{OID} refs/heads/a\n{OID3} refs/heads/app\n{OID2} refs/heads/b\n")
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(
        watch::print_changes(&base, &app_moved, &skip),
        Vec::<String>::new()
    );
    // The app's ref added and another at the same time: the other is seen.
    let with_other = packed_print(
        format!("{HEADER}\n{OID} refs/heads/a\n{OID3} refs/heads/app\n{OID2} refs/heads/b\n{OID} refs/heads/c\n").as_bytes(),
    )
    .unwrap();
    assert_eq!(
        watch::print_changes(&base, &with_other, &skip),
        vec![
            "packed-refs".to_string(),
            "packed-refs:refs/heads/c".to_string()
        ]
    );
    // The app's ref dropped, and the others reordered (no `sorted` word).
    let loose = "# pack-refs with: peeled";
    let before = packed_print(
        format!("{loose}\n{OID} refs/heads/z\n{OID} refs/heads/app\n{OID2} refs/heads/y\n")
            .as_bytes(),
    )
    .unwrap();
    let after =
        packed_print(format!("{loose}\n{OID2} refs/heads/y\n{OID} refs/heads/z\n").as_bytes())
            .unwrap();
    assert_eq!(
        watch::print_changes(&before, &after, &skip),
        vec!["packed-refs".to_string()]
    );
    // Only the app's ref differs, and by its position alone: excused.
    let moved_up = packed_print(
        format!("{loose}\n{OID} refs/heads/app\n{OID} refs/heads/z\n{OID2} refs/heads/y\n")
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(
        watch::print_changes(&before, &moved_up, &skip),
        Vec::<String>::new()
    );
    // A print that cannot be rebuilt is never "the same".
    let mut broken = base.clone();
    broken.insert("packed-refs#order".into(), "refs/heads/missing".into());
    assert_eq!(
        watch::print_changes(&broken, &broken, &[]),
        vec!["packed-refs".to_string()]
    );
}

/// A tree cleared whole is forgotten by git: its branch and its worktree entry
/// go with the folder (no cut: the ordinary way).
#[cfg(unix)]
#[tokio::test]
async fn a_tree_cleared_whole_leaves_no_branch_nor_worktree_behind() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert!(!sh(&b.root, &["branch", "--list", &a.branch]).is_empty());
    rows::advance(&b.pool, &a.id, Phase::Ready, Phase::Discarded, "test")
        .await
        .unwrap();
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    let done = super::clean::clear(&b.pool, &b.data, &row).await.unwrap();
    assert!(done.whole);
    assert_eq!(sh(&b.root, &["branch", "--list", &a.branch]), "");
    assert_eq!(
        sh(&b.root, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count(),
        1
    );
}

/// A tree the pilot has paused is still a neighbour whose writes are looked
/// at: a turn elsewhere that writes into it is seen (A10).
#[tokio::test]
async fn a_paused_neighbour_is_still_watched() {
    if skip() {
        return;
    }
    let b = bench(
        &[
            card("alpha", &["src/a.rs"], 5.0),
            card("bravo", &["src/b.rs"], 5.0),
        ],
        2,
    )
    .await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let c = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    let snapshot = ledger::load(&b.pool, &b.mandate).await.unwrap();
    let ready =
        crate::code::team::orchestrator::parallel_glue::watched(&b.pool, &snapshot, &ids[0])
            .await
            .unwrap();
    assert_eq!(ready.len(), 1);
    rows::advance(
        &b.pool,
        &c.id,
        Phase::Ready,
        Phase::Paused,
        "the pilot decides",
    )
    .await
    .unwrap();
    let paused =
        crate::code::team::orchestrator::parallel_glue::watched(&b.pool, &snapshot, &ids[0])
            .await
            .unwrap();
    assert_eq!(paused.len(), 1, "a paused tree is still watched");
    assert_eq!(paused[0].task, ids[1]);
    let _ = a;
}

/// A tree recorded with the identity (0, 0) is not one that can be cleared
/// safely: it is refused, whatever is on the disk (A13).
#[cfg(unix)]
#[tokio::test]
async fn a_tree_whose_identity_was_never_recorded_is_not_cleared() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    rows::advance(&b.pool, &a.id, Phase::Ready, Phase::Discarded, "test")
        .await
        .unwrap();
    sqlx::query::query("UPDATE code_team_trees SET dev = '0', ino = '0' WHERE id = ?")
        .bind(&a.id)
        .execute(&b.pool)
        .await
        .unwrap();
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    assert_eq!(row.identity(), Some((0, 0)));
    let error = super::clean::clear(&b.pool, &b.data, &row)
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_clean_unsupported", "{error:?}");
    assert!(row.path().is_dir());
}

/// A task that brought nothing the branch lacks is merged as nothing: the
/// branch does not move (A17).
#[tokio::test]
async fn a_task_that_brought_nothing_leaves_the_branch_where_it_was() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    controlled(&b, &ids[0]).await;
    let before = head(&b.root);
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert_eq!(got, Ok(merge::Merged::Nothing));
    assert_eq!(head(&b.root), before);
    let row = rows::of_task(&b.pool, &a.task_id).await.unwrap().unwrap();
    assert_eq!(row.phase, Phase::Merged);
}

/// The merge commit has the person's branch first and the task's work second
/// (A18).
#[tokio::test]
async fn the_merge_commit_has_the_persons_branch_first_and_the_tasks_work_second() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    let before = head(&b.root);
    let got = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert!(matches!(got, Ok(merge::Merged::Commit { .. })), "{got:?}");
    assert_eq!(sh(&b.root, &["rev-parse", "HEAD^1"]), before);
    assert_eq!(
        sh(&b.root, &["rev-parse", "HEAD^2"]),
        sh(&b.root, &["rev-parse", &format!("refs/heads/{}", a.branch)])
    );
}

/// A fifo where `packed-refs` stood reads as an empty file if it is opened and
/// read: it is refused before (no byte of it is ever taken for the file).
#[cfg(unix)]
#[test]
fn a_fifo_in_place_of_packed_refs_is_refused_not_read_as_empty() {
    use std::os::unix::ffi::OsStrExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("packed-refs");
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: a fifo made at a path of the test's own folder.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let why = watch::git_print(dir.path()).unwrap_err();
    assert!(why.contains("not a plain file"), "{why}");
}
