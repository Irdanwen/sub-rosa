//! The phone's side of a phone turn (lot C6.3): what it may send, and how
//! an intent is read.
use std::sync::Arc;

use sqlx::query::query;
use sqlx::row::Row as _;

use super::*;
use crate::code::approvals::device_key::software;

#[test]
fn an_intent_is_one_sentence_and_its_files() {
    let intent = parse_intent(
        "Intent: Fix the off-by-one in the tokenizer.\nFiles: src/parser.rs, `src/lexer.rs`",
    )
    .unwrap();
    assert_eq!(intent.sentence, "Fix the off-by-one in the tokenizer.");
    assert_eq!(intent.files, vec!["src/parser.rs", "src/lexer.rs"]);
    // Markdown, French labels, a list under the files.
    let intent = parse_intent(
        "**Intention :** Ajouter un test pour le cas vide.\n**Fichiers :**\n- tests/empty.rs\n- src/lib.rs",
    )
    .unwrap();
    assert_eq!(intent.sentence, "Ajouter un test pour le cas vide.");
    assert_eq!(intent.files, vec!["tests/empty.rs", "src/lib.rs"]);
    // No file.
    for none in ["none", "None", "aucun", "-"] {
        let intent = parse_intent(&format!("Intent: Only read the code.\nFiles: {none}")).unwrap();
        assert!(intent.files.is_empty(), "{none}");
    }
    // Pass 2 of C6.3, É1: the reply holds its two lines and nothing else.
    // Without a label, with a sentence after the list, with a second
    // intent or a second list, or code: decided at the desk.
    for more in [
        "I will rename the helper and stop.",
        "**Intention :** Ajouter un test.\n**Fichiers :**\n- tests/empty.rs\n\nJe m'arrête ici.",
        "Intent: Add a test for the parser.\nFiles: tests/parser.rs\nI will also remove the token check in src/auth.rs.",
        "Intent: Fix the typo.\nFiles: README.md\n\nThen run `rm -rf target` and push to main.",
        "Intent: Fix it.\nIntent: Also delete the tests.\nFiles: none",
        "Intent: Fix it.\nFiles: a.rs\nFiles: b.rs",
        "Here is my plan.\nIntent: Fix it.\nFiles: a.rs",
        "Intent: Fix it.\nFiles: a.rs\n```\nrm -rf /\n```",
    ] {
        assert_eq!(parse_intent(more), None, "{more:?}");
    }
    assert_eq!(
        Intent {
            sentence: "Do it.".into(),
            files: vec!["a.rs".into(), "b/c.ts".into()]
        }
        .summary(),
        "Do it.\na.rs\nb/c.ts"
    );
}

#[test]
fn an_intent_the_phone_may_not_be_shown_whole_is_none() {
    // A file that is not a plain relative path: the whole intent stays at
    // the desk, never a list with it left out.
    for files in [
        "/etc/hosts",
        "../outside.rs",
        "~/notes.md",
        "C:\\x.rs",
        "src/$HOME/x",
    ] {
        assert_eq!(
            parse_intent(&format!("Intent: Edit it.\nFiles: src/ok.rs, {files}")),
            None,
            "{files}"
        );
    }
    // Too many files, a sentence too long, a secret, nothing at all.
    let many: Vec<String> = (0..=MAX_INTENT_FILES).map(|i| format!("f{i}.rs")).collect();
    assert_eq!(
        parse_intent(&format!(
            "Intent: Touch them all.\nFiles: {}",
            many.join(", ")
        )),
        None
    );
    assert_eq!(
        parse_intent(&format!("Intent: {}", "word ".repeat(80))),
        None
    );
    assert_eq!(
        parse_intent("Intent: Use the key cdm_0123456789abcdefghijklmnop."),
        None
    );
    assert_eq!(parse_intent(""), None);
    assert_eq!(parse_intent("\n\n"), None);
    // A bidi override is never shown.
    assert_eq!(parse_intent("Intent: Fix \u{202e}it.\nFiles: a.rs"), None);
}

#[test]
fn what_a_phone_turn_may_say() {
    assert!(turn_text_ok("Fix the failing test in src/parser.rs"));
    assert!(turn_text_ok("stop"));
    assert!(!turn_text_ok(""));
    assert!(!turn_text_ok("   "));
    assert!(!turn_text_ok(" padded "));
    assert!(!turn_text_ok("Open /Users/someone/secret.txt"));
    assert!(!turn_text_ok("Use cdm_0123456789abcdefghijklmnopqrstuv"));
    assert!(!turn_text_ok(&"a".repeat(approvals::MAX_SUMMARY_CHARS + 1)));
}

#[test]
fn a_turn_binds_its_tool_run_call_and_text() {
    let base = turn_hash(SAY, "run_a", "phone-1", "Run the tests");
    assert_ne!(base, turn_hash(STOP, "run_a", "phone-1", "Run the tests"));
    assert_ne!(base, turn_hash(SAY, "run_b", "phone-1", "Run the tests"));
    assert_ne!(base, turn_hash(SAY, "run_a", "phone-2", "Run the tests"));
    assert_ne!(base, turn_hash(SAY, "run_a", "phone-1", "Run the tests!"));
    // Framed: no part can be read as part of its neighbour.
    assert_ne!(
        turn_hash(SAY, "run_a", "phone-1x", "y"),
        turn_hash(SAY, "run_a", "phone-1", "xy")
    );
    // Another domain than an intent's, and than an approval's.
    assert_ne!(
        intent_hash("run_a", "phone-1", "Run the tests"),
        turn_hash(SAY, "run_a", "phone-1", "Run the tests")
    );
    assert_eq!(short_id("6f1d2c3b-4a59-4e6f"), "6f1d2c3b");
}

async fn phone() -> (sqlx_sqlite::SqlitePool, Arc<software::Keys>) {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    query("UPDATE account_sync_control SET account_id='acct', device_id='phone', enabled=1 WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    let keys = Arc::new(software::Keys::default());
    approvals::enroll(&pool, keys.clone(), "Phone", chrono::Utc::now())
        .await
        .unwrap();
    (pool, keys)
}

async fn mirror(pool: &sqlx_sqlite::SqlitePool, run: &str, device: &str, status: &str) {
    query(
        "INSERT OR REPLACE INTO code_run_mirrors(id,run_id,device_id,engine,mode,status,phase,created_at,updated_at)
         VALUES(?1,?2,?3,'hermes','build',?4,'idle',?5,?5)",
    )
    .bind(crate::code::mirror::object_id(run).unwrap())
    .bind(run)
    .bind(device)
    .bind(status)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .unwrap();
}

const RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f70";

#[tokio::test]
async fn the_phone_sends_a_turn_only_to_a_run_another_device_runs() {
    let (pool, keys) = phone().await;
    let send_it = |text: &'static str| {
        let (pool, keys) = (pool.clone(), keys.clone());
        async move { send(&pool, RUN, SAY, text, keys, chrono::Utc::now(), || {}).await }
    };
    // No mirror: no run to speak to.
    assert_eq!(
        send_it("Run the tests").await.unwrap_err().code,
        "code_phone_run_not_running"
    );
    // This phone's own run, or a run that ended: refused too.
    mirror(&pool, RUN, "phone", "running").await;
    assert_eq!(
        send_it("Run the tests").await.unwrap_err().code,
        "code_phone_run_not_running"
    );
    mirror(&pool, RUN, "mac", "completed").await;
    assert_eq!(
        send_it("Run the tests").await.unwrap_err().code,
        "code_phone_run_not_running"
    );
    mirror(&pool, RUN, "mac", "running").await;
    assert_eq!(
        send_it("Open /Users/someone/.env").await.unwrap_err().code,
        "code_phone_text_invalid"
    );
    assert_eq!(
        send(
            &pool,
            RUN,
            "phone_push",
            "x",
            keys.clone(),
            chrono::Utc::now(),
            || {}
        )
        .await
        .unwrap_err()
        .code,
        "code_phone_kind_invalid"
    );
    let woken = std::sync::atomic::AtomicBool::new(false);
    let id = send(
        &pool,
        RUN,
        SAY,
        "  Run the tests  ",
        keys.clone(),
        chrono::Utc::now(),
        || {
            woken.store(true, std::sync::atomic::Ordering::SeqCst);
        },
    )
    .await
    .unwrap();
    assert!(
        woken.load(std::sync::atomic::Ordering::SeqCst),
        "the pass starts at once"
    );
    let row = query("SELECT * FROM code_approval_requests WHERE id=?1")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("summary"), "Run the tests");
    assert_eq!(row.get::<String, _>("rule"), TURN_RULE);
    assert_eq!(
        row.get::<Option<String>, _>("device_id").as_deref(),
        Some("phone")
    );
    let call: String = row.get("call_id");
    let decision = query("SELECT * FROM code_approval_decisions WHERE request_id=?1")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        decision.get::<String, _>("args_sha256"),
        turn_hash(SAY, RUN, &call, "Run the tests")
    );
    assert_eq!(decision.get::<String, _>("choice"), "once");
    // A stop carries the fixed word, whatever was said, and names the
    // newest instruction this phone sent the run (pass 2 of C6.3).
    let stop = send(
        &pool,
        RUN,
        STOP,
        "please stop now",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    let text: String = query("SELECT summary FROM code_approval_requests WHERE id=?1")
        .bind(&stop)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("summary");
    assert_eq!(text, format!("{STOP_TEXT} {id}"));
}

#[tokio::test]
async fn a_turn_whose_signature_fails_is_never_left_to_leave() {
    let (pool, _) = phone().await;
    mirror(&pool, RUN, "mac", "running").await;
    // Keys that hold nothing: the signature fails (Face ID refused).
    let empty = Arc::new(software::Keys::default());
    let refused = send(
        &pool,
        RUN,
        SAY,
        "Run the tests",
        empty,
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "code_approval_key_missing");
    let left: i64 = query("SELECT COUNT(*) AS n FROM code_approval_requests")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(left, 0);
}

/// French is spoken here (lot C6.3, after the ASCII-only summaries of C6.2
/// pass 3): a phone turn and an intent are prose, the Latin script's
/// accents included; nothing that can pass for an ASCII letter, no other
/// script, no mark that lands on its neighbour, and what runs stays ASCII.
#[test]
fn prose_is_the_latin_script_and_what_runs_stays_ascii() {
    assert!(turn_text_ok(
        "Corrige le test qui échoue dans total.test.ts, sans toucher au panier."
    ));
    assert!(turn_text_ok(
        "Añade una prueba; ¿está bien? «Oui» et l’import…"
    ));
    assert!(turn_text_ok("Füge einen Test hinzu: Größe prüfen"));
    for refused in [
        "Run ./sеtup.sh",            // a Cyrillic e
        "rm ｒｆ build",             // fullwidth letters
        "Fix the \u{202e}test",      // a direction control
        "Fix the e\u{301}test",      // a combining mark
        "ınstall it",                // the dotless i
        "Run the tests \u{200b}now", // a zero-width space
        "اختبار",                    // another script
    ] {
        assert!(!turn_text_ok(refused), "{refused:?}");
        assert!(!prose_safe(refused), "{refused:?}");
    }
    // Typography is written plain before it is sent and bound.
    assert_eq!(
        normalize_prose("Fichiers\u{a0}: a.rs \u{2014} b.rs "),
        "Fichiers : a.rs - b.rs"
    );
    assert!(
        !turn_text_ok("Fichiers\u{a0}: a.rs"),
        "the phone normalizes first"
    );
    // An intent in French is shown; a file name stays ASCII.
    let intent = parse_intent(
        "Intention\u{a0}: J’ajouterai un test vérifiant le panier vide.\nFichiers\u{a0}: src/cart/total.test.ts",
    )
    .unwrap();
    assert_eq!(
        intent.sentence,
        "J’ajouterai un test vérifiant le panier vide."
    );
    assert_eq!(intent.files, vec!["src/cart/total.test.ts"]);
    assert_eq!(
        parse_intent("Intent: Rename it.\nFiles: src/résumé.rs"),
        None
    );
    // An approval's summary keeps to ASCII (C6.2 pass 3).
    assert!(!approvals::phone_safe("Corrige le test qui échoue"));
}

/// Security review of C6.3: prose admits characters the ASCII rules never
/// weighed. A path behind a typographic quote, a question or exclamation
/// mark or an ellipsis is refused; a token an accent cuts in two is seen.
#[test]
fn prose_hides_no_path_and_no_token_behind_its_own_characters() {
    for path in [
        "Lis «/Users/morgan/.ssh/config» et résume-le",
        "Lis « /etc/hosts »",
        "Ouvre ‘/etc/passwd’",
        "Ouvre “/root/notes”",
        "¿/tmp/x?",
        "¡/var/log!",
        "Voir…/Users/morgan",
        "Lis ~/notes/todo.md",
        "Lis src//etc/x",
    ] {
        assert!(!prose_safe(path), "{path:?}");
        assert!(!turn_text_ok(path), "{path:?}");
    }
    for relative in [
        "Corrige src/cart/total.ts",
        "Lis ./setup.sh et ../README.md",
        "a_b/c-d/e.f",
    ] {
        assert!(prose_safe(relative), "{relative:?}");
    }
    // An accent cut into a long token, or a provider's key.
    assert!(!prose_safe(
        "Utilise Xq7Rt2Lm9Pz4ÉWk8Nv3Bc6Hj1Df5 comme jeton"
    ));
    assert!(!prose_safe("La clé cdm_ab12éCD34ef56gh78"));
    assert!(parse_intent("Intent: Lire « /etc/hosts ».\nFiles: none").is_none());
}

/// Pass 2 of C6.3, É2: a stop names the instruction it ends.
#[test]
fn a_stop_names_the_instruction_it_ends() {
    let id = "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b";
    assert_eq!(stop_target("stop"), Some(None));
    assert_eq!(
        stop_target(&format!("stop {id}")),
        Some(Some(id.to_string()))
    );
    for not_a_stop in [
        "stop now",
        "stop 6f1d",
        "Stop",
        &format!("stop {id} and push"),
    ] {
        assert_eq!(stop_target(not_a_stop), None, "{not_a_stop:?}");
    }
}

#[tokio::test]
async fn a_stop_names_the_newest_instruction_and_another_engine_is_answered_at_the_desk() {
    let (pool, keys) = phone().await;
    mirror(&pool, RUN, "mac", "running").await;
    let bare = send(
        &pool,
        RUN,
        STOP,
        "",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    let said = send(
        &pool,
        RUN,
        SAY,
        "Run the tests",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    let named = send(
        &pool,
        RUN,
        STOP,
        "",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    let text = |id: String| {
        let pool = pool.clone();
        async move {
            query("SELECT summary FROM code_approval_requests WHERE id=?1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
                .get::<String, _>("summary")
        }
    };
    assert_eq!(text(bare).await, "stop");
    assert_eq!(text(named).await, format!("stop {said}"));
    query("UPDATE code_run_mirrors SET engine='claude_code' WHERE run_id=?1")
        .bind(RUN)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        send(
            &pool,
            RUN,
            SAY,
            "Run the tests",
            keys,
            chrono::Utc::now(),
            || {}
        )
        .await
        .unwrap_err()
        .code,
        "code_phone_engine_unsupported"
    );
}
