//! The bench of cuts of the trees (lot C7.7, pass 2; written by the
//! independent audit of the first pass, brought into the repository and
//! extended to the creation and the cleanup).
//!
//! A worker makes trees, merges them, or clears one, on a FILE database, and
//! dies at one of the named points of [`POINTS`] (it sends SIGKILL to its own
//! exact pid there: no cleanup, no unwinding). The restart (what a launch
//! makes: `ensure` again, `merge::recover`, `clean::sweep`) then runs, and
//! [`violations`] reads the invariants of ADR-0018 for trees: no tree made
//! twice or lost, one merge a card and never half of one in the person's
//! folder, nothing cleared outside the folder cleared.
//!
//! Two ways to run it. In the gate, [`every_point_is_cut_and_the_restart_settles`]
//! cuts the process in memory (the task unwinds at the point, which drops what
//! it held as a death does). On a machine of its own,
//! `scripts/code-team-cuts.py trees` runs [`cuts_worker`] as real processes
//! killed by SIGKILL, and a scenario whose worker was NOT killed at its point
//! is a failure, never a pass: every death it plans must happen. Neither pays
//! for anything.

// A bench of the test build: a fixture that cannot be set up panics, and the
// driver reads the worker's standard output.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::path::{Path, PathBuf};

use sqlx_sqlite::SqlitePool;

use super::merge::{self, CUTS, HOOKS};
use super::rows;
use super::tests_support::{card, card_ids, repository, sh};
use super::{clean, trees, Phase};
use crate::code::team::cards;
use crate::code::team::orchestrator::drive;
use crate::code::team::orchestrator::ledger::{self, Intent};
use crate::code::team::orchestrator::test_support::{mandate, price_of, seats};
use crate::code::team::orchestrator::{Outcome, Phase as LoopPhase};

/// Every point of the trees where the bench cuts: (scenario, point).
const POINTS: &[(&str, &str)] = &[
    ("create", "tree_after_row"),
    ("create", "tree_after_add"),
    ("merge", "merge_after_begin"),
    ("merge", "merge_between_tree_and_ref"),
    ("merge", "merge_after_apply"),
    ("clean", "clean_after_empty"),
    ("clean", "clean_after_forget"),
];

fn files_in_bulk() -> usize {
    std::env::var("SUBROSA_TCUT_FILES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(300)
}

async fn file_pool(dir: &Path) -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(crate::db::open::options(&dir.join("june.db")).create_if_missing(true))
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

struct World {
    pool: SqlitePool,
    root: PathBuf,
    data: PathBuf,
    mandate: String,
    base: PathBuf,
}

async fn world(dir: &Path) -> World {
    let base = dir.canonicalize().unwrap();
    World {
        pool: file_pool(&base).await,
        root: base.join("project"),
        data: base.join("data"),
        mandate: "m77".into(),
        base,
    }
}

async fn controlled(pool: &SqlitePool, root: &str, task: &str) {
    ledger::note(
        pool,
        &Intent {
            mandate_id: "m77",
            task_id: task,
            phase: LoopPhase::Decision,
            attempt: 0,
            turn: 0,
            role: "app",
            tree: root,
            paid: false,
            wanted_usd: 0.0,
            floor_usd: 0.0,
            detail: serde_json::json!({}),
        },
        Outcome::Done,
    )
    .await
    .unwrap();
    ledger::set_card_status(pool, task, "done").await.unwrap();
}

fn count_files(folder: &Path) -> usize {
    fn walk(path: &Path, n: &mut usize) {
        if let Ok(read) = std::fs::read_dir(path) {
            for entry in read.flatten() {
                if entry.file_name() == ".git" {
                    continue;
                }
                let p = entry.path();
                if p.is_dir() && !p.is_symlink() {
                    walk(&p, n);
                } else {
                    *n += 1;
                }
            }
        }
    }
    let mut n = 0;
    walk(folder, &mut n);
    n
}

/// The unkilled preparation of a scenario, in `dir`.
async fn setup(dir: &Path, scenario: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let base = dir.canonicalize().unwrap();
    let root = repository(&base);
    let files = files_in_bulk();
    for n in 0..files {
        let path = root.join(format!("bulk/d{}/f{n}.txt", n % 50));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("file {n}\n")).unwrap();
    }
    sh(&root, &["add", "-A"]);
    sh(&root, &["commit", "-q", "-m", "bulk"]);
    std::fs::create_dir_all(base.join("data")).unwrap();
    let pool = file_pool(&base).await;
    mandate(&pool, "m77").await;
    cards::create(
        &pool,
        "m77",
        &[
            card("alpha", &["bulk/"], 5.0),
            card("bravo", &["bulk/"], 5.0),
        ],
        1_000.0,
    )
    .await
    .unwrap();
    drive::start(
        &pool,
        &price_of,
        &drive::Launch {
            mandate_id: "m77",
            composition: "power",
            seats: &seats(),
            tree: &root.to_string_lossy(),
            brief: "x",
            parallel: 2,
            confirmed: true,
            surface_listening: true,
        },
    )
    .await
    .unwrap();
    if scenario == "merge" || scenario == "clean" {
        let ids = card_ids(&pool, "m77").await;
        let data = base.join("data");
        let a = trees::ensure(&pool, &data, "m77", &ids[0]).await.unwrap();
        let c = trees::ensure(&pool, &data, "m77", &ids[1]).await.unwrap();
        for n in 0..files {
            let (tree, who) = if n < files / 2 {
                (&a, "alpha")
            } else {
                (&c, "bravo")
            };
            let path = tree.path().join(format!("bulk/d{}/f{n}.txt", n % 50));
            std::fs::write(path, format!("file {n} edited by {who}\n")).unwrap();
        }
        let root_text = root.to_string_lossy().into_owned();
        if scenario == "merge" {
            controlled(&pool, &root_text, &ids[0]).await;
            controlled(&pool, &root_text, &ids[1]).await;
        } else {
            // A tree given up, with a link out of it and a canary beside it.
            std::os::unix::fs::symlink(base.join("data"), a.path().join("bulk/linkout")).unwrap();
            std::fs::write(base.join("data/canary"), "keep").unwrap();
            rows::advance(&pool, &a.id, Phase::Ready, Phase::Discarded, "bench")
                .await
                .unwrap();
        }
    }
}

/// What the scenario does, which a cut at `point` interrupts. `true` when a
/// step failed (a cut inside a blocking task comes back as an error): a death
/// ends the scenario there, as it would have ended the process.
async fn work(w: &World, scenario: &str) -> bool {
    let ids = card_ids(&w.pool, &w.mandate).await;
    match scenario {
        "create" => {
            for id in &ids {
                if trees::ensure(&w.pool, &w.data, &w.mandate, id)
                    .await
                    .is_err()
                {
                    return true;
                }
            }
        }
        "merge" => {
            for id in &ids {
                if merge::merge(&w.pool, &w.data, &w.mandate, id)
                    .await
                    .is_err()
                {
                    return true;
                }
            }
        }
        "clean" => {
            if let Some(a) = rows::of_task(&w.pool, &ids[0]).await.unwrap() {
                if clean::clear(&w.pool, &w.data, &a).await.is_err() {
                    return true;
                }
            }
        }
        other => panic!("{other}"),
    }
    false
}

/// What a launch makes after a death, then the invariants of ADR-0018 for
/// trees. Empty when they all hold.
async fn violations(w: &World, scenario: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let ids = card_ids(&w.pool, &w.mandate).await;
    let files = files_in_bulk();
    match scenario {
        "create" => {
            for id in &ids {
                if let Err(error) = trees::ensure(&w.pool, &w.data, &w.mandate, id).await {
                    out.push(format!("ensure after the restart failed: {}", error.code));
                }
            }
            let all = rows::of_mandate(&w.pool, &w.mandate).await.unwrap();
            if all.len() != 2 {
                out.push(format!("{} rows, not 2", all.len()));
            }
            let want = count_files(&w.root.join("bulk")) + 6;
            for row in &all {
                if row.phase != Phase::Ready {
                    out.push(format!("{} is {:?}", row.task_id, row.phase));
                }
                if count_files(&row.path()) != want {
                    out.push(format!(
                        "{}: the tree does not hold the project",
                        row.task_id
                    ));
                }
                if !sh(&row.path(), &["status", "--porcelain"]).is_empty() {
                    out.push(format!("{}: the tree is not clean", row.task_id));
                }
            }
            let listed = sh(&w.root, &["worktree", "list", "--porcelain"]);
            let n = listed
                .lines()
                .filter(|l| l.starts_with("worktree "))
                .count();
            if n != 3 {
                out.push(format!("git knows {n} worktrees, not 3"));
            }
            if sh(&w.root, &["branch", "--list", "subrosa/*"])
                .lines()
                .count()
                != 2
            {
                out.push("a tree's branch is missing or doubled".into());
            }
        }
        "merge" => {
            let _ = merge::recover(&w.pool, &w.data, &w.mandate).await;
            for id in &ids {
                if let Some(row) = rows::of_task(&w.pool, id).await.unwrap() {
                    if row.phase == Phase::Ready {
                        let _ = merge::merge(&w.pool, &w.data, &w.mandate, id).await;
                    }
                }
            }
            for row in rows::of_mandate(&w.pool, &w.mandate).await.unwrap() {
                let n = sh(
                    &w.root,
                    &[
                        "log",
                        "--format=%s",
                        "--grep",
                        &format!("({})", row.task_id),
                        "HEAD",
                    ],
                )
                .lines()
                .count();
                if !matches!(row.phase, Phase::Merged | Phase::Cleaned) {
                    out.push(format!("{} ends in {:?}", row.task_id, row.phase));
                }
                if n != 1 {
                    out.push(format!("{}: {n} merge commits", row.task_id));
                }
            }
            if !sh(&w.root, &["status", "--porcelain"]).is_empty() {
                out.push("the person's folder is not clean".into());
            }
            if !sh(&w.root, &["ls-files", "-u"]).is_empty()
                || w.root.join(".git/MERGE_HEAD").exists()
            {
                out.push("a half merge is in the person's folder".into());
            }
            let first = sh(
                &w.root,
                &["log", "--format=%H", "--grep=^bulk$", "-n1", "HEAD"],
            );
            let edited = sh(
                &w.root,
                &[
                    "diff",
                    "--name-only",
                    &format!("{first}..HEAD"),
                    "--",
                    "bulk",
                ],
            )
            .lines()
            .count();
            if edited != files {
                out.push(format!(
                    "the branch holds {edited} edited files, not {files}"
                ));
            }
            let settings = rows::settings(&w.pool, &w.mandate).await.unwrap().unwrap();
            if settings.expected_head != sh(&w.root, &["rev-parse", "HEAD"]) {
                out.push("the loop's expected head is not the branch".into());
            }
        }
        "clean" => {
            let _ = clean::sweep(&w.pool, &w.data, &w.mandate).await;
            let a = rows::of_task(&w.pool, &ids[0]).await.unwrap().unwrap();
            if a.phase != Phase::Cleaned || a.path().exists() {
                out.push(format!(
                    "the given-up tree is {:?}, folder there: {}",
                    a.phase,
                    a.path().exists()
                ));
            }
            if !sh(&w.root, &["branch", "--list", &a.branch]).is_empty() {
                out.push("the cleared tree's branch is still there".into());
            }
            if !w.base.join("data/canary").exists() {
                out.push("a file outside the tree was removed".into());
            }
            let c = rows::of_task(&w.pool, &ids[1]).await.unwrap().unwrap();
            if count_files(&c.path()) < files / 2 {
                out.push("the other tree lost files".into());
            }
            if count_files(&w.root.join("bulk")) != files {
                out.push("the person's folder lost files".into());
            }
        }
        other => panic!("{other}"),
    }
    out
}

/// In the gate: the process is cut in memory at each point, restarted, and
/// the invariants read. The point must be REACHED: a cut that never happens
/// proves nothing.
#[tokio::test]
async fn every_point_is_cut_and_the_restart_settles() {
    if super::tests_support::skip() {
        return;
    }
    std::env::set_var("SUBROSA_TCUT_FILES", "60");
    for (scenario, point) in POINTS {
        let dir = tempfile::tempdir().unwrap();
        setup(&dir.path().join("w"), scenario).await;
        let w = world(&dir.path().join("w")).await;
        let root = w.root.to_string_lossy().into_owned();
        CUTS.lock()
            .unwrap()
            .push(((*point).to_string(), root.clone()));
        let (pool, data, mandate_id) = (w.pool.clone(), w.data.clone(), w.mandate.clone());
        let died = tokio::spawn(async move {
            let w = World {
                base: data.parent().unwrap().to_path_buf(),
                root: PathBuf::from(&root),
                pool,
                data,
                mandate: mandate_id,
            };
            work(&w, scenario).await
        })
        .await;
        CUTS.lock()
            .unwrap()
            .retain(|(_, folder)| *folder != w.root.to_string_lossy());
        assert!(
            died.is_err() || died.is_ok_and(|failed| failed),
            "{scenario}/{point}: the worker was not cut there"
        );
        let found = violations(&w, scenario).await;
        assert!(found.is_empty(), "{scenario}/{point}: {found:?}");
    }
}

fn kill_self() {
    // SIGKILL on our OWN exact pid: a death with no cleanup, at an exact point.
    // SAFETY: `kill(2)` on the process's own pid.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGKILL);
    }
    std::thread::sleep(std::time::Duration::from_secs(5));
}

/// The real-process side, run by `scripts/code-team-cuts.py trees`:
/// `SUBROSA_TCUT_DIR`, `SUBROSA_TCUT_SCEN`, `SUBROSA_TCUT_PHASE` (setup, work,
/// verify) and, for work, `SUBROSA_TCUT_AT` (the point to die at).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "driven by scripts/code-team-cuts.py trees"]
async fn cuts_worker() {
    let dir = PathBuf::from(std::env::var("SUBROSA_TCUT_DIR").expect("SUBROSA_TCUT_DIR"));
    let scenario = std::env::var("SUBROSA_TCUT_SCEN").expect("SUBROSA_TCUT_SCEN");
    let phase = std::env::var("SUBROSA_TCUT_PHASE").expect("SUBROSA_TCUT_PHASE");
    if phase == "setup" {
        setup(&dir, &scenario).await;
        return;
    }
    let w = world(&dir).await;
    if phase == "work" {
        if let Ok(point) = std::env::var("SUBROSA_TCUT_AT") {
            HOOKS.lock().unwrap().push((
                point,
                w.root.to_string_lossy().into_owned(),
                std::sync::Arc::new(kill_self),
            ));
        }
        let _ = work(&w, &scenario).await;
        println!("WORKER_END");
        return;
    }
    let found = violations(&w, &scenario).await;
    for line in &found {
        println!("VIOLATION {line}");
    }
    println!(
        "{}",
        if found.is_empty() {
            "VERIFY_OK"
        } else {
            "VERIFY_FAIL"
        }
    );
    assert!(found.is_empty());
}
