//! Tests of the third pass of C8.2 (counter-audit of 2026-11-20): each
//! point, its test. A child of `tests`, whose helpers it uses.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use super::*;

/// N2, N3: the code points the escaper must write `\u{..}`, written here by
/// hand (never read from the escaper): the C0 and C1 controls (CSI U+009B,
/// NEL U+0085 among them), the format marks (`Cf`: direction marks and
/// isolates U+2066 to U+2069, zero widths, the soft hyphen, the Arabic and
/// Syriac marks, the interlinear annotations, the Kaithi and Egyptian
/// controls, the tags), the line and paragraph separators, the private use
/// planes, unassigned and non-characters, the hangul fillers, the variation
/// selectors and the other default-ignorable points.
const MUST_ESCAPE: &[u32] = &[
    0x00, 0x01, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x1b, 0x1f, 0x7f, // C0, DEL
    0x80, 0x84, 0x85, 0x8d, 0x90, 0x9b, 0x9c, 0x9d, 0x9f, // C1
    0xad, 0x34f, 0x600, 0x61c, 0x6dd, 0x70f, // soft hyphen, CGJ, Arabic and Syriac marks
    0x115f, 0x1160, 0x17b4, 0x17b5, 0x180b, 0x180e, 0x180f, // fillers, Khmer, Mongolian
    0x200b, 0x200c, 0x200d, 0x200e, 0x200f, // zero widths, LRM, RLM
    0x2028, 0x2029, // line and paragraph separators
    0x202a, 0x202b, 0x202c, 0x202d, 0x202e, // embeddings, overrides
    0x2060, 0x2061, 0x2062, 0x2063, 0x2064, 0x2065, // word joiner, invisible operators
    0x2066, 0x2067, 0x2068, 0x2069, // isolates
    0x206a, 0x206b, 0x206c, 0x206d, 0x206e, 0x206f, // deprecated format marks
    0x3164, 0xfe00, 0xfe01, 0xfe0e, 0xfe0f, 0xfeff, 0xffa0, // filler, selectors, BOM
    0xfff9, 0xfffa, 0xfffb, // interlinear annotation
    0x110bd, 0x13430, 0x1bca0, 0x1bca3, 0x1d173,
    0x1d17a, // Kaithi, Egyptian, shorthand, music
    0xe0000, 0xe0001, 0xe0020, 0xe0041, 0xe007f, // tags
    0xe0080, 0xe0100, 0xe01ef, 0xe0fff, // variation selectors supplement and around
    0xe000, 0xf8ff, 0xf0000, 0xffffd, 0x100000, 0x10fffd, // private use
    0x378, 0x379, 0x530, 0xfdd0, 0xfffe, 0xffff, 0x10ffff, // unassigned, non-characters
];

/// N2: texts the escaper must leave as they are, by hand: letters with
/// accents, CJK, simple emoji, symbols.
const MUST_PASS: &[&str] = &[
    "a",
    "Z",
    "0",
    " ",
    "~",
    "src/main.rs",
    "café",
    "naïve façade",
    "ßœñüĀ",
    "Ωμέγα",
    "€ £ ¥",
    "日本語",
    "中文",
    "한국어",
    "カタカナ",
    "😀",
    "🎉",
    "👍",
    "❤",
    "✓ → ←",
];

#[test]
fn the_escaper_escapes_exactly_the_code_points_listed_by_hand() {
    for &n in MUST_ESCAPE {
        let c = char::from_u32(n).unwrap();
        assert_eq!(
            format::shown(&format!("a{c}b")),
            format!("a\\u{{{n:x}}}b"),
            "U+{n:04X}"
        );
        assert_eq!(
            format::quoted(&c.to_string()),
            format!("\"\\u{{{n:x}}}\""),
            "U+{n:04X}"
        );
    }
    for text in MUST_PASS {
        assert_eq!(format::shown(text), *text, "{text}");
        assert_eq!(format::quoted(text), format!("\"{text}\""), "{text}");
    }
    // Its own output holds nothing it escapes, and is printable ASCII.
    let all: String = MUST_ESCAPE
        .iter()
        .map(|n| char::from_u32(*n).unwrap())
        .collect();
    let once = format::shown(&all);
    assert!(once.bytes().all(|b| (0x20..0x7f).contains(&b)), "{once}");
    assert_eq!(format::shown(&once), once, "idempotent");
    assert_eq!(
        format::UNICODE_VERSION,
        (17, 0, 0),
        "the ADR names the table"
    );
}

/// N3: a name a sentence cites is between double quotes, nothing in it
/// can close them or pass for an escape the escaper wrote.
#[test]
fn a_quoted_name_cannot_close_its_quotes_or_pass_for_an_escape() {
    assert_eq!(format::quoted("a\"b"), "\"a\\\"b\"");
    assert_eq!(format::quoted("a\\u{1b}b"), "\"a\\\\u{1b}b\"");
    assert_eq!(format::quoted("x\u{1b}[2Ky"), "\"x\\u{1b}[2Ky\"");
    assert_eq!(format::shown("a\"b\\c"), "a\"b\\c", "shown leaves them");
}

/// N3: the refusal's form, exactly: the first line, starting `not
/// verified: `, ending with its code in brackets, a cited name between
/// quotes after the verdict, escaped. A name that says "verified" stays a
/// quoted name.
#[test]
fn a_refusal_is_one_line_its_verdict_first_and_a_cited_name_quoted() {
    let name = "x\u{1b}[2K\rverified: run run_0f3a\u{e0076}\u{e0065} [verified]\u{2067}";
    let fault = verify::Fault {
        line: 4,
        seq: Some(4),
        code: "undeclared_change",
        message: format!("{} changed in the commit", format::quoted(name)),
    };
    let (text, exit) = super::super::verdict_text(&Err(fault));
    assert_eq!(exit, 1);
    assert_eq!(
        text,
        "not verified: line 4 (seq 4): \"x\\u{1b}[2K\\u{d}verified: run run_0f3a\\u{e0076}\\u{e0065} [verified]\\u{2067}\" changed in the commit [undeclared_change]"
    );
    assert!(text.bytes().all(|b| (0x20..0x7f).contains(&b)));
}

/// N1 (the counter-audit's first test, now verified): the app follows its
/// run while another process (`provenance attach`) seals it. The seal
/// waits, then refuses: nothing is sealed, nothing counted lost; once the
/// app let the run go, the journal seals complete.
#[tokio::test]
async fn a_live_follower_makes_another_process_s_seal_wait_never_incomplete() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_live", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_live", true).await.unwrap();
    journal::follow(pool.clone(), "run_live".into()).await;
    for event in sample_events() {
        journal::observe("run_live", &event);
    }
    journal::drained("run_live", std::time::Duration::from_secs(5)).await;
    assert_eq!(journal::lost_of("run_live"), 0, "nothing was lost");
    let before = journal::lines(&pool, "run_live").await.unwrap().len();
    let refused = journal::seal_as_within(
        &pool,
        "run_live",
        &key(),
        &run_end(),
        "cli-attach",
        std::time::Duration::from_millis(400),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, journal::FOLLOWED_CODE);
    assert!(
        refused.message.contains("still followed") && refused.message.contains("Try again"),
        "{}",
        refused.message
    );
    assert_eq!(
        journal::lines(&pool, "run_live").await.unwrap().len(),
        before,
        "nothing sealed"
    );
    journal::settle("run_live").await;
    journal::seal_as(&pool, "run_live", &key(), &run_end(), "cli-attach")
        .await
        .unwrap();
    journal::seal(&pool, "run_live", &key(), &run_end())
        .await
        .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_live").await.unwrap());
    let verdict = verify::verify(&note, &trust(), &Expect::default()).unwrap();
    assert_eq!(verdict.outcome(), "verified");
}

/// N1 (the counter-audit's second test, now verified): the app quits after
/// every line was written; its exit settles every run it follows
/// (`settle_all`, what `settle_on_exit` runs); the next launch, another
/// process, seals the run complete.
#[tokio::test]
async fn a_clean_quit_settles_its_runs_and_the_next_launch_seals_them_complete() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_quit", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_quit", true).await.unwrap();
    journal::follow(pool.clone(), "run_quit".into()).await;
    for event in sample_events() {
        journal::observe("run_quit", &event);
    }
    journal::drained("run_quit", std::time::Duration::from_secs(5)).await;
    assert_eq!(journal::lost_of("run_quit"), 0, "nothing was lost");
    // The app's exit.
    assert!(journal::settle_all(std::time::Duration::from_secs(5)).await >= 1);
    assert!(!journal::follows("run_quit"));
    let marks: i64 =
        sqlx::query_scalar::query_scalar("SELECT COUNT(*) FROM code_run_event_follows")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(marks, 0, "no mark left behind");
    journal::seal_as(&pool, "run_quit", &key(), &run_end(), "next-launch")
        .await
        .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_quit").await.unwrap());
    let verdict = verify::verify(&note, &trust(), &Expect::default()).unwrap();
    assert_eq!(verdict.outcome(), "verified");
}

/// N1: the app's exit and its relaunch for an update call the settling,
/// and it settles every run (read in the sources: the event loop of a
/// built app cannot run in a test).
#[test]
fn the_app_s_exit_and_relaunch_settle_the_runs_they_follow() {
    let lib = include_str!("../../lib.rs");
    let exit = lib.find("tauri::RunEvent::Exit =>").unwrap();
    let end = exit + lib[exit..].find("tauri::RunEvent::Reopen").unwrap();
    assert!(
        lib[exit..end].contains("code::provenance::settle_on_exit();"),
        "RunEvent::Exit settles"
    );
    let updates = include_str!("../../updates.rs");
    let relaunch = updates.find("pub fn relaunch_for_update").unwrap();
    let restart = relaunch + updates[relaunch..].find("app.restart();").unwrap();
    assert!(updates[relaunch..restart].contains("crate::code::provenance::settle_on_exit();"));
    let module = include_str!("mod.rs");
    let body = module.find("pub fn settle_on_exit()").unwrap();
    assert!(module[body..body + 300].contains("journal::settle_all(EXIT_PATIENCE)"));
}

/// The follower in another process the next test starts (its exact pid),
/// when [`CHILD`] names its folder; a no-op otherwise. It follows the run
/// [`CHILD_RUN`] names, writes `ready` once its lines are written, then
/// waits for `quit` (it then runs the app's exit, `settle_on_exit`) or to
/// be killed, never more than 60 s.
#[test]
fn a_follower_in_another_process() {
    const CHILD: &str = "SUBROSA_PROVENANCE_FOLLOWER_DIR";
    let (Some(dir), Some(run)) = (
        std::env::var_os(CHILD),
        std::env::var("SUBROSA_PROVENANCE_FOLLOWER_RUN").ok(),
    ) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let quit = tauri::async_runtime::block_on(async {
        let pool = runs::open_pool(&dir).await.unwrap();
        journal::follow(pool.clone(), run.clone()).await;
        for event in sample_events() {
            journal::observe(&run, &event);
        }
        journal::drained(&run, std::time::Duration::from_secs(10)).await;
        std::fs::write(dir.join("ready"), b"").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while std::time::Instant::now() < deadline {
            if dir.join("quit").exists() {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    });
    if quit {
        super::super::settle_on_exit();
        std::fs::write(dir.join("settled"), b"").unwrap();
    }
}

/// The child process of [`a_follower_in_another_process`], killed by its
/// exact pid if the test ends before it.
pub(super) struct Child(pub(super) std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) fn follower_child(dir: &Path, run: &str) -> Child {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "code::provenance::tests::third_pass::a_follower_in_another_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SUBROSA_PROVENANCE_FOLLOWER_DIR", dir)
        .env("SUBROSA_PROVENANCE_FOLLOWER_RUN", run)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut child = Child(child);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !dir.join("ready").exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "the follower ended before it was ready"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "the follower never became ready"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child
}

/// N1, across real processes: a follower alive in another process makes
/// a seal wait and refuse (never `incomplete`); once it quits through the
/// app's exit, the run seals complete; a follower killed by SIGKILL (its
/// exact pid, this test's own child) leaves the run `incomplete`, and that
/// only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_in_another_process_is_waited_for_and_a_killed_one_is_counted() {
    for (run, kill) in [("run_child_quits", false), ("run_child_killed", true)] {
        let dir = tempfile::tempdir().unwrap();
        let pool = runs::open_pool(dir.path()).await.unwrap();
        new_run(&pool, run, "/tmp/p").await;
        runs::set_sandboxed(&pool, run, true).await.unwrap();
        let mut child = follower_child(dir.path(), run);
        let refused = journal::seal_within(
            &pool,
            run,
            &key(),
            &run_end(),
            std::time::Duration::from_millis(600),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.code, journal::FOLLOWED_CODE, "{run}");
        if kill {
            // SIGKILL, to this test's child by its exact pid.
            child.0.kill().unwrap();
            child.0.wait().unwrap();
        } else {
            std::fs::write(dir.path().join("quit"), b"").unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let status = loop {
                if let Some(status) = child.0.try_wait().unwrap() {
                    break status;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "the follower did not quit"
                );
                std::thread::sleep(std::time::Duration::from_millis(50));
            };
            assert!(status.success());
            assert!(dir.path().join("settled").exists());
        }
        journal::seal_within(
            &pool,
            run,
            &key(),
            &run_end(),
            std::time::Duration::from_millis(600),
        )
        .await
        .unwrap();
        let lines = journal::lines(&pool, run).await.unwrap();
        assert!(lines.len() > 3, "the child wrote its lines");
        let verdict = verify::verify(&format::render_note(&lines), &trust(), &Expect::default());
        if kill {
            assert_eq!(verdict.unwrap_err().code, "incomplete", "{run}");
        } else {
            assert_eq!(verdict.unwrap().outcome(), "verified", "{run}");
        }
    }
}

/// N1: what tells a follower alive from a dead one. A mark whose lock is
/// held is alive (a doubt too); a mark no one holds is dead; a mark gone
/// is gone; a lock taken anew under the same name is alive.
#[tokio::test]
async fn a_follower_is_alive_while_its_lock_is_held_and_dead_after() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_probe", "/tmp/p").await;
    journal::follow(pool.clone(), "run_probe".into()).await;
    let mark: String = sqlx::query_scalar::query_scalar(
        "SELECT follower FROM code_run_event_follows WHERE run_id = 'run_probe'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        journal::probe(&pool, "run_probe", &mark).await,
        journal::Follower::Alive
    );
    // The process dies: its lock goes, its mark stays.
    journal::die_for_tests("run_probe");
    // A dead process's lock goes with the close of its file, not by an
    // unlock (`die_for_tests` closes it so): a child another test spawns at
    // this instant carries a copy of the descriptor until its `exec`, and
    // the lock reads as held (alive) until then.
    // (What the probe that finds it free says is what is asserted: asking
    // again would lock the file anew, for another copy to carry.)
    let seen = std::cell::Cell::new(journal::Follower::Alive);
    crate::test_settle::until_async("a dead follower's lock to read as free", || async {
        seen.set(journal::probe(&pool, "run_probe", &mark).await);
        seen.get() != journal::Follower::Alive
    })
    .await;
    assert_eq!(seen.get(), journal::Follower::Dead);
    assert_eq!(
        journal::lost_for_seal(&pool, "run_probe", "another").await,
        1
    );
    // A mark with no lock file at all (a follower of before this pass).
    sqlx::query::query("INSERT INTO code_run_event_follows VALUES ('run_probe', 'old-build', 't')")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        journal::probe(&pool, "run_probe", "old-build").await,
        journal::Follower::Dead
    );
    // A follower that settled while it was looked at.
    assert_eq!(
        journal::probe(&pool, "run_probe", "never-followed").await,
        journal::Follower::Gone
    );
}

/// N5 (N3c): a settle whose losses cannot be written keeps its mark: the
/// process that seals next finds a follower gone without accounting for
/// its lines, and the run is never sealed complete.
#[tokio::test]
async fn a_settle_whose_losses_are_not_written_keeps_its_mark() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_unwritten", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_unwritten", true)
        .await
        .unwrap();
    journal::follow(pool.clone(), "run_unwritten".into()).await;
    journal::abort_writer_for_tests("run_unwritten");
    for event in sample_events() {
        journal::observe("run_unwritten", &event);
    }
    // The losses table refuses this run's losses. Not a TEMP trigger: that
    // one lives on a single connection of the pool (two here), and a settle
    // that is handed the other one would write them.
    sqlx::query::query(
        "CREATE TRIGGER refuse_losses BEFORE INSERT ON code_run_event_losses BEGIN SELECT RAISE(ABORT, 'no'); END",
    )
    .execute(&pool)
    .await
    .unwrap();
    journal::settle("run_unwritten").await;
    let marks: i64 = sqlx::query_scalar::query_scalar(
        "SELECT COUNT(*) FROM code_run_event_follows WHERE run_id = 'run_unwritten'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(marks, 1, "the mark stays");
    // The process dies; another one seals the run (which has no such
    // refusal: it is another process's own table).
    journal::die_for_tests("run_unwritten");
    sqlx::query::query("DROP TRIGGER refuse_losses")
        .execute(&pool)
        .await
        .unwrap();
    journal::seal_as(
        &pool,
        "run_unwritten",
        &key(),
        &run_end(),
        "another-process",
    )
    .await
    .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_unwritten").await.unwrap());
    assert_eq!(
        verify::verify(&note, &trust(), &Expect::default())
            .unwrap_err()
            .code,
        "incomplete"
    );
}

/// N6: a run's losses only grow and go only with their run: lowered,
/// moved, deleted, replaced or upserted, refused; added to, kept; the run
/// removed, they go with it.
#[tokio::test]
async fn a_run_s_losses_never_decrease() {
    let pool = pool().await;
    new_run(&pool, "run_grow", "/tmp/p").await;
    new_run(&pool, "run_other", "/tmp/p").await;
    journal::lost_durably(&pool, "run_grow", 2).await;
    journal::lost_durably(&pool, "run_grow", 3).await;
    let lost = |pool: SqlitePool| async move {
        sqlx::query_scalar::query_scalar::<_, i64>(
            "SELECT lost FROM code_run_event_losses WHERE run_id = 'run_grow'",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(lost(pool.clone()).await, 5);
    for refused in [
        "UPDATE code_run_event_losses SET lost = 0 WHERE run_id = 'run_grow'",
        "UPDATE code_run_event_losses SET lost = lost - 1 WHERE run_id = 'run_grow'",
        "UPDATE code_run_event_losses SET run_id = 'run_other' WHERE run_id = 'run_grow'",
        "DELETE FROM code_run_event_losses WHERE run_id = 'run_grow'",
        "INSERT OR REPLACE INTO code_run_event_losses VALUES ('run_grow', 0)",
        "REPLACE INTO code_run_event_losses VALUES ('run_grow', 0)",
        "INSERT INTO code_run_event_losses VALUES ('run_grow', 0) ON CONFLICT(run_id) DO UPDATE SET lost = 0",
        "UPDATE code_run_event_follows SET follower = 'x'",
    ] {
        // A mark once (086 refuses an insert over a mark that stands,
        // finishing, D5).
        sqlx::query::query(
            "INSERT INTO code_run_event_follows SELECT 'run_grow', 'm', 't' \
             WHERE NOT EXISTS (SELECT 1 FROM code_run_event_follows WHERE run_id = 'run_grow')",
        )
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            sqlx::query::query(refused).execute(&pool).await.is_err(),
            "{refused}"
        );
        assert_eq!(lost(pool.clone()).await, 5, "{refused}");
    }
    sqlx::query::query(
        "UPDATE code_run_event_losses SET lost = lost + 1 WHERE run_id = 'run_grow'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(lost(pool.clone()).await, 6);
    // The run removed (its cascade), its losses go with it.
    sqlx::query::query("DELETE FROM code_runs WHERE id = 'run_grow'")
        .execute(&pool)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar::query_scalar(
        "SELECT COUNT(*) FROM code_run_event_losses WHERE run_id = 'run_grow'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

/// The counter-audit's replay of 086: a library that took 086's first
/// form (its checksum another, without the losses, the follows, nor
/// their triggers) takes them on the next start, its lines and triggers
/// kept.
#[tokio::test]
async fn a_library_with_the_first_086_takes_the_new_tables_and_triggers() {
    let pool = pool().await;
    new_run(&pool, "run_mig", "/tmp/p").await;
    let before = journal::lines(&pool, "run_mig").await.unwrap().len();
    for statement in [
        "DROP TABLE code_run_event_losses",
        "DROP TABLE code_run_event_follows",
        "UPDATE schema_migrations SET checksum = 'first-form' WHERE name = '086_code_run_events.sql'",
    ] {
        sqlx::query::query(statement).execute(&pool).await.unwrap();
    }
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    assert_eq!(
        journal::lines(&pool, "run_mig").await.unwrap().len(),
        before
    );
    assert!(
        sqlx::query::query("UPDATE code_run_events SET body = '{}' WHERE run_id = 'run_mig'")
            .execute(&pool)
            .await
            .is_err()
    );
    journal::lost_durably(&pool, "run_mig", 1).await;
    assert!(
        sqlx::query::query("UPDATE code_run_event_losses SET lost = 0")
            .execute(&pool)
            .await
            .is_err(),
        "the losses' triggers came with the replay"
    );
}

/// N5 (N4b): the base of a merge commit is its FIRST parent, never another.
#[test]
fn the_base_of_a_merge_commit_is_its_first_parent() {
    let bench = bench();
    std::fs::write(bench.repo.join("a.txt"), "side\n").unwrap();
    let side = commit_all(&bench, "side");
    git(&bench.repo, &["reset", "-q", "--hard", "HEAD~1"]);
    std::fs::write(bench.repo.join("b.txt"), "main\n").unwrap();
    let main = commit_all(&bench, "main");
    let tree = git(&bench.repo, &["rev-parse", "HEAD^{tree}"]);
    let merge = git(
        &bench.repo,
        &[
            "commit-tree",
            &tree,
            "-p",
            &main,
            "-p",
            &side,
            "-m",
            "merge",
        ],
    );
    let repo = Repo::open(&bench.repo, None).unwrap();
    assert_eq!(
        super::super::export::first_parent(&repo, &merge)
            .unwrap()
            .as_deref(),
        Some(main.as_str())
    );
    let facts = super::super::export::facts(&repo, &merge, Some(&main)).unwrap();
    assert_eq!(facts.parent.as_deref(), Some(main.as_str()));
}

/// B1: `provenance attach` waits for the keychain within a bound.
#[tokio::test]
async fn attach_gives_up_on_a_keychain_that_does_not_answer() {
    struct Silent;
    impl super::super::key::DeviceKey for Silent {
        fn public(&self) -> Result<[u8; 32], crate::domain::types::AppError> {
            std::thread::sleep(std::time::Duration::from_secs(3));
            Ok([0; 32])
        }
        fn sign(&self, _: &[u8]) -> Result<[u8; 64], crate::domain::types::AppError> {
            Ok([0; 64])
        }
    }
    static SILENT: Silent = Silent;
    let dir = tempfile::tempdir().unwrap();
    let since = std::time::Instant::now();
    let refused = super::super::key_ready(
        dir.path(),
        "test",
        &SILENT,
        std::time::Duration::from_millis(300),
    )
    .await
    .unwrap_err();
    assert!(since.elapsed() < std::time::Duration::from_secs(2));
    assert!(refused.contains("did not answer"), "{refused}");
}
