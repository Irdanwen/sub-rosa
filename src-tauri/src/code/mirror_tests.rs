//! The run mirror (lot C6.1, ADR-0130): what it says, what it never says,
//! when it is written, and what a receiver admits.
use super::writer::TEST_NOW;
use super::*;
use crate::code::runs::{self, NewRun, Source};
use crate::code::timeline::{Attribution, Step};
use serde_json::Map;

const RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f50";
const OBJECT: &str = "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f50";

async fn library() -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

async fn start_as(pool: &SqlitePool, folder: &str, session: Option<&str>, source: Source) {
    runs::create(
        pool,
        &NewRun {
            id: RUN,
            folder,
            session_id: session,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: Some(2.0),
            source,
        },
    )
    .await
    .unwrap();
}

/// A run of the code CLI: no chat, so it has a mirror.
async fn start(pool: &SqlitePool, folder: &str) {
    start_as(pool, folder, None, Source::Cli).await;
}

async fn chat(pool: &SqlitePool, id: &str, title: &str, session: &str, temporary: bool) {
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at,hermes_session_id,ephemeral) VALUES(?,?,'p','running','default','now','now',?,?)")
        .bind(id)
        .bind(title)
        .bind(session)
        .bind(temporary)
        .execute(pool)
        .await
        .unwrap();
}

fn step(n: u32, files: &[&str]) -> Step {
    Step {
        n,
        attribution: Attribution::Tool,
        tool_call_id: Some(format!("call_{n}")),
        tool_name: Some("patch".into()),
        args_digest: Some("digest".into()),
        strategy: None,
        tree: format!("tree{n}"),
        before_tree: None,
        files: files.iter().map(|f| (*f).to_string()).collect(),
        uncertain: Vec::new(),
        rewound_to: None,
        cost_usd: Some(0.01),
        at: "2026-11-16T10:00:00.000Z".into(),
    }
}

async fn mirror(pool: &SqlitePool) -> Option<Map<String, Value>> {
    let row = query("SELECT * FROM code_run_mirrors WHERE id=?")
        .bind(OBJECT)
        .fetch_optional(pool)
        .await
        .unwrap()?;
    let mut map = Map::new();
    for column in COLUMNS {
        let value = match *column {
            "budget_usd" | "spent_usd" => json!(row.get::<Option<f64>, _>(*column)),
            "step_count" => json!(row.get::<i64, _>(*column)),
            _ => json!(row.get::<Option<String>, _>(*column)),
        };
        map.insert((*column).to_string(), value);
    }
    Some(map)
}

/// Runs `body` on a simulated clock starting three hours ago; `advance`
/// moves it.
fn at_ms(offset_seconds: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() - 3 * 3600 * 1000 + offset_seconds * 1000
}

#[test]
fn a_run_id_names_its_uuid_and_nothing_else_has_a_mirror() {
    assert_eq!(object_id(RUN).as_deref(), Some(OBJECT));
    for id in [
        "run_1",
        "0192f4a1b2c37d4e8f9a0b1c2d3e4f50",
        "run_0192F4A1B2C37D4E8F9A0B1C2D3E4F50",
        "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f5",
        "run_0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f50",
    ] {
        assert_eq!(object_id(id), None, "{id}");
    }
}

#[test]
fn the_project_is_the_folders_last_name_or_empty_never_a_path() {
    assert_eq!(project_name("/Users/someone/clients/acme/app"), "app");
    assert_eq!(project_name("/Users/someone/app/"), "app");
    assert_eq!(project_name(r"C:\Users\someone\app"), "app");
    assert_eq!(project_name("/Users/x/task-board"), "task-board");
    assert_eq!(project_name("/Users/x/risk-model"), "risk-model");
    assert_eq!(project_name("/Users/x/old .. copy"), "old .. copy");
    for folder in [
        "/",
        "",
        "C:",
        "/a/..",
        "/Users/x/backup ~",
        "/Users/x/$HOME",
        "/srv/cdm_live_0123456789abcdef",
        "/Users/x/AKIAIOSFODNN7EXAMPLE",
        "/Users/x/a\u{FF0F}b",
    ] {
        assert_eq!(project_name(folder), "", "{folder}");
    }
    assert_eq!(
        project_name(&format!("/x/{}", "p".repeat(300)))
            .chars()
            .count(),
        MAX_PROJECT_CHARS
    );
}

#[test]
fn a_file_name_is_kept_only_as_plain_segments_inside_the_folder() {
    for kept in [
        "src/main.rs",
        ".env",
        ".env.production",
        "src/disk-cache.rs",
        "lib/task-queue.ts",
        "notes.txt~",
        ".ssh/id_ed25519",
    ] {
        assert_eq!(safe_relative(kept).as_deref(), Some(kept), "{kept}");
    }
    for path in [
        "/etc/passwd",
        "~/notes.txt",
        "~morgan/secret.txt",
        "../outside.rs",
        "src/../../x",
        "src//x",
        "./x",
        r"C:\secret.txt",
        r"\\server\share",
        "src\\x",
        "file:///etc/hosts",
        "$HOME/.ssh/id_rsa",
        "%USERPROFILE%/x",
        "a\u{FF0F}b",
        "a\u{2215}b",
        "keys/cdm_live_0123456789abcdef.txt",
        "secrets/AKIAIOSFODNN7EXAMPLE.txt",
        " src/x.rs",
        "",
    ] {
        assert_eq!(safe_relative(path), None, "{path}");
    }
}

#[test]
fn a_title_with_a_path_mark_or_a_secret_is_dropped_whole() {
    assert_eq!(safe_title("Fix the login test\nmore"), "Fix the login test");
    assert_eq!(safe_title("Fix the task-runner"), "Fix the task-runner");
    assert_eq!(safe_title("disk-usage report"), "disk-usage report");
    for title in [
        "Open /Users/someone/secret.txt",
        "see </Users/morgan/.ssh/id_rsa>",
        "PATH:/Users/morgan/clients/acme",
        "a;/etc/passwd",
        "{/Users/morgan/x}",
        "file:/etc/passwd",
        "~morgan/secret.txt",
        "$HOME/.ssh/id_rsa",
        "%USERPROFILE%\\Desktop\\x",
        "\u{ff0f}Users\u{ff0f}morgan\u{ff0f}x",
        "Users/morgan/Documents/clients/acme-confidential",
        "backup ~",
        "use key cdm_abcdef0123456789",
        "call with Bearer abc.def",
        "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI-K7MDENG-bPxRfiCYEXAMPLEKEY",
        "AKIAIOSFODNN7EXAMPLE",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.abcdefghijk",
        "xoxb-1234567890-abcdefghij",
        "AIzaSyA1234567890abcdefghijklmnopqrstu",
        "password: hunter2",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "deploy with 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    ] {
        assert_eq!(safe_title(title), "", "{title}");
    }
    assert_eq!(
        safe_title(&"t".repeat(400)).chars().count(),
        MAX_TITLE_CHARS
    );
}

/// L82, the title that is prose: one separator between two words, a
/// credential's name with nothing given, a tilde that means "about".
#[test]
fn a_title_that_is_prose_is_kept() {
    for title in [
        "Fix CI/CD pipeline",
        "Fix I/O error handling",
        "Split client/server code",
        "24/7 monitoring",
        "Reset password flow",
        "Add a password manager",
        "Passwort zur\u{fc}cksetzen",
        "Restablecer contrase\u{f1}a",
        "Redefinir senha",
        "R\u{e9}initialiser le mot de passe",
        "Reimposta la password",
        "Why \u{e9} the password reset slow",
        "Estimate ~5 minutes",
        "Fix the authorization bug",
        "Add private key support",
    ] {
        assert_eq!(safe_title(title), title, "{title}");
    }
}

/// L82, read after the fix by a fresh eye: titles a developer really writes
/// in each of the six languages, the ones that name a credential or hold a
/// slash among them. None may be emptied, which would cost a person the name
/// of their own run for nothing.
#[test]
fn real_project_titles_in_six_languages_are_kept() {
    for title in [
        "Refactor auth/session handling",
        "Add OAuth authorization flow",
        "Support HTTP/2 and TLS 1.3",
        "Migrate to Node 20/22",
        "Corriger le formulaire de mot de passe oubli\u{e9}",
        "Autorisation des webhooks Stripe",
        "Behebe den Fehler im Kennwort-Dialog",
        "Passwort-Manager Integration",
        "Aggiungi la validazione della password",
        "A\u{f1}adir recuperaci\u{f3}n de contrase\u{f1}a",
        "Cambiar la clave de API del panel",
        "Nova chave de API para o painel",
        "Corrigir o login com senha incorreta",
        "Fix token refresh bug",
        "Add token bucket rate limiter",
        "Private key rotation docs",
        "Parse JSON/YAML config",
        "Upgrade React 18 -> 19",
    ] {
        assert_eq!(safe_title(title), title, "{title}");
    }
    // What stays dropped on purpose: a leading or trailing slash is a path
    // on its face, and a name followed by a colon is a credential given.
    for title in ["Add GET /users endpoint", "Tela de senha: layout"] {
        assert_eq!(safe_title(title), "", "{title}");
    }
}

/// L82, the title that is a path or a credential given, in the six
/// languages, with every look-alike of a separator.
#[test]
fn a_title_that_holds_a_path_or_a_given_credential_is_dropped() {
    for title in [
        // Look-alikes of a slash: box drawing, a Philippine mark, fullwidth,
        // fraction, division and big solidus.
        "Open \u{2571}Users\u{2571}morgan\u{2571}x",
        "Open \u{1735}Users\u{1735}morgan",
        "Users\u{2571}morgan",
        "Users\u{1735}morgan",
        "\u{ff0f}etc",
        "a\u{2044}b\u{2044}c",
        "a\u{2215}b\u{2215}c",
        "a\u{29f8}b\u{29f8}c",
        // A relative path: a root, a file name, a share, a drive.
        "Users/morgan",
        "Fix src/main.rs",
        "DOMAIN\\morgan",
        "C:\\Users\\morgan",
        "see ../secret",
        "backup ~",
        "open ~morgan/x",
        // A credential given, in each language.
        "my password is hunter2",
        "password: hunter2",
        "password hunter2",
        "mon mot de passe est abc",
        "mot de passe : abc",
        "mdp=abc",
        "Passwort: abc",
        "das Passwort ist abc",
        "la password \u{e8} abc",
        "chiave segreta: abc",
        "contrase\u{f1}a: abc",
        "la contrasena es abc",
        "clave privada = abc",
        "senha: abc",
        "a senha \u{e9} abc",
        "chave secreta: abc",
    ] {
        assert_eq!(safe_title(title), "", "{title}");
    }
}

/// L82, strict: a field that is not a title does not carry the name of a
/// credential at all, whatever the language, and a separator's look-alike
/// is a mark wherever it stands.
#[test]
fn the_names_of_a_credential_and_every_look_alike_slash_are_marks() {
    for name in [
        "password",
        "mot de passe",
        "Mots de passe",
        "Passwort",
        "Kennwort",
        "parola d'ordine",
        "chiave privata",
        "contrase\u{f1}a",
        "CONTRASENA",
        "clave de api",
        "palavra-passe",
        "senha",
        "chave secreta",
        "cl\u{e9} priv\u{e9}e",
    ] {
        assert!(has_secret(name), "{name}");
        assert!(has_secret(&format!("ok {name} ok")), "{name}");
    }
    // Not a name inside another word.
    assert!(!has_secret("compassword"));
    assert!(!has_secret("the sendmdpx module"));
    // Every character Unicode's confusable table reads as a slash is a
    // mark, found from the table itself and not from a list.
    let mut slashes = 0;
    for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
        let mut buffer = [0_u8; 4];
        let alone: &str = c.encode_utf8(&mut buffer);
        let skeleton: String = unicode_security::confusable_detection::skeleton(alone).collect();
        if skeleton == "/" || skeleton == "\\" {
            slashes += 1;
            assert!(has_path_marks(alone), "U+{:04X}", c as u32);
        }
    }
    // The table holds at least the ones the product was shown missing.
    assert!(slashes >= 6, "{slashes}");
    for c in [
        '\u{2571}', '\u{1735}', '\u{ff0f}', '\u{2044}', '\u{2215}', '\u{29f8}',
    ] {
        assert!(has_path_marks(&c.to_string()), "U+{:04X}", c as u32);
    }
    assert!(!has_path_marks("Fix the build"));
    // What only holds a slash in its reading is not one: `c/o` is U+2105.
    for c in ['\u{2105}', '\u{2030}', '%'] {
        assert!(!has_path_marks(&c.to_string()), "U+{:04X}", c as u32);
    }
}

#[test]
fn a_secret_is_found_at_the_start_of_a_word_not_inside_a_name() {
    for plain in [
        "task-board",
        "src/disk-cache.rs",
        "risk-model",
        "meta-llama-3-3-70b-instruct-fp8-turbo",
        "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f50",
        "claude-sonnet-5-5",
    ] {
        assert!(!has_secret(plain), "{plain}");
    }
    assert!(has_secret("sk-abcdefgh12345"));
    assert!(has_path_marks("a/b") && has_path_marks("~") && has_path_marks("${HOME}"));
    assert!(!has_path_marks("Fix the build"));
    assert_eq!(
        safe_model("kimi-k2-7-code").as_deref(),
        Some("kimi-k2-7-code")
    );
    assert_eq!(safe_model("vendor/model"), None);
    assert_eq!(safe_tool("mcp:search").as_deref(), Some("mcp:search"));
    assert_eq!(safe_tool("/bin/rm -rf"), None);
}

#[test]
fn only_the_events_that_move_a_run_change_its_phase() {
    use crate::code::event::{ApprovalKind, TurnStatus};
    let turn = |id: &str| CodeEvent::TurnStarted { turn_id: id.into() };
    assert_eq!(phase_after(&turn("t1")), Some(Phase::Working));
    assert_eq!(
        phase_after(&CodeEvent::ApprovalRequested {
            request_id: "r".into(),
            kind: ApprovalKind::Command,
            command: None,
            description: None,
            choices: Vec::new(),
            rule: None,
        }),
        Some(Phase::Waiting)
    );
    assert_eq!(
        phase_after(&CodeEvent::TurnFinished {
            turn_id: "t1".into(),
            status: TurnStatus::Completed,
        }),
        Some(Phase::Idle)
    );
    assert_eq!(
        phase_after(&CodeEvent::ToolProgress {
            call_id: "c".into(),
            text: "a delta".into(),
        }),
        None
    );
}

fn step_rows(count: i64, names: usize, long: usize) -> Vec<StepRow> {
    (0..count)
        .map(|n| StepRow {
            n,
            attribution: "tool".into(),
            tool_name: Some("patch".into()),
            files: (0..names)
                .map(|i| format!("d/{}-{i}", "x".repeat(long)))
                .collect(),
            cost_usd: Some(0.5),
            at: "2026-11-16T10:00:00.000Z".into(),
        })
        .collect()
}

#[test]
fn the_digest_keeps_the_last_steps_and_names_only_the_newest() {
    let text = digest(&step_rows(60, 4, 100));
    assert!(text.len() <= MAX_STEPS_BYTES, "{}", text.len());
    let steps: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(steps.len(), MAX_STEPS);
    assert_eq!(steps.last().unwrap()["n"], 59, "the newest step is kept");
    assert_eq!(steps.last().unwrap()["files"], 4);
    assert_eq!(steps.last().unwrap()["names"].as_array().unwrap().len(), 3);
    assert_eq!(steps[0]["names"], json!([]), "older steps carry a count");
}

#[test]
fn past_its_bound_the_digest_drops_names_before_steps() {
    let rows = step_rows(6, 3, 100);
    let named = super::writer::digest_within(&rows, 100_000);
    let unnamed_len = {
        let mut copy = step_rows(6, 0, 0);
        for (row, original) in copy.iter_mut().zip(&rows) {
            row.files = vec![String::new(); original.files.len()];
        }
        super::writer::digest_within(&copy, 100_000).len()
    };
    assert!(named.len() > unnamed_len + 100);
    let bounded = super::writer::digest_within(&rows, unnamed_len + 10);
    let steps: Vec<Value> = serde_json::from_str(&bounded).unwrap();
    assert_eq!(steps.len(), 6, "the steps stay");
    assert!(steps.iter().all(|s| s["names"] == json!([])));
    let tight = super::writer::digest_within(&rows, unnamed_len / 2);
    let steps: Vec<Value> = serde_json::from_str(&tight).unwrap();
    assert!(steps.len() < 6 && steps.last().unwrap()["n"] == 5);
}

#[tokio::test]
async fn the_mirror_says_where_a_run_is_without_a_path_or_a_token() {
    let pool = library().await;
    chat(&pool, "t", "Make the tests pass", "s-1", false).await;
    start_as(
        &pool,
        "/Users/someone/clients/acme-secret/app",
        Some("s-1"),
        Source::App,
    )
    .await;
    runs::set_status(&pool, RUN, "running", None).await.unwrap();
    TEST_NOW
        .scope(std::cell::Cell::new(at_ms(3 * 3600 + 60)), async {
            runs::put_step(
                &pool,
                RUN,
                &step(
                    1,
                    &[
                        "src/lib.rs",
                        "/Users/someone/.ssh/id_ed25519",
                        "../sibling/.env",
                        "token_cdm_0123456789abcdef.txt",
                        "README.md",
                    ],
                ),
            )
            .await
            .unwrap();
        })
        .await;
    let row = mirror(&pool).await.expect("a mirror");
    assert_eq!(row["project"], "app");
    assert_eq!(row["title"], "Make the tests pass");
    assert_eq!(row["status"], "running");
    assert_eq!(row["phase"], "working");
    assert_eq!(row["step_count"], 1);
    let text = serde_json::to_string(&row).unwrap();
    for leak in ["/Users", "acme-secret", "..", "cdm_", "someone"] {
        assert!(!text.contains(leak), "the mirror carries {leak}: {text}");
    }
    let steps: Vec<Value> = serde_json::from_str(row["steps"].as_str().unwrap()).unwrap();
    assert_eq!(steps[0]["files"], 5);
    assert_eq!(steps[0]["names"], json!(["src/lib.rs", "README.md"]));
    admit_row(OBJECT, &row, None).unwrap();
}

#[tokio::test]
async fn steps_and_cost_coalesce_for_the_interval_and_cost_moves_by_five_cents() {
    let pool = library().await;
    let clock = std::cell::Cell::new(at_ms(0));
    TEST_NOW
        .scope(clock, async {
            start(&pool, "/w/app").await;
            let first = mirror(&pool).await.unwrap()["updated_at"].clone();
            TEST_NOW.with(|c| c.set(c.get() + 5_000));
            runs::set_spent(&pool, RUN, 0.07).await.unwrap();
            runs::put_step(&pool, RUN, &step(1, &["a.rs"]))
                .await
                .unwrap();
            let held = mirror(&pool).await.unwrap();
            assert_eq!(held["updated_at"], first, "written inside the interval");
            assert_eq!(held["step_count"], 0);
            TEST_NOW.with(|c| c.set(c.get() + 30_000));
            runs::set_spent(&pool, RUN, 0.07).await.unwrap();
            let row = mirror(&pool).await.unwrap();
            assert_ne!(row["updated_at"], first);
            assert_eq!(row["spent_usd"], 0.05);
            assert_eq!(row["step_count"], 1, "what waited went with it");
            // Nothing changed: nothing is written, however late.
            let written = row["updated_at"].clone();
            TEST_NOW.with(|c| c.set(c.get() + 60_000));
            runs::set_spent(&pool, RUN, 0.06).await.unwrap();
            assert_eq!(mirror(&pool).await.unwrap()["updated_at"], written);
            // A phase moves at once.
            set_phase(&pool, RUN, Phase::Waiting).await.unwrap();
            assert_eq!(mirror(&pool).await.unwrap()["phase"], "waiting");
            let waiting = mirror(&pool).await.unwrap()["updated_at"].clone();
            TEST_NOW.with(|c| c.set(c.get() + 60_000));
            set_phase(&pool, RUN, Phase::Waiting).await.unwrap();
            assert_eq!(
                mirror(&pool).await.unwrap()["updated_at"],
                waiting,
                "a phase it already has writes nothing"
            );
        })
        .await;
}

#[tokio::test]
async fn the_phase_follows_the_run_and_an_ended_run_stays_ended() {
    let pool = library().await;
    start(&pool, "/w/app").await;
    set_phase(&pool, RUN, Phase::Waiting).await.unwrap();
    assert_eq!(mirror(&pool).await.unwrap()["phase"], "waiting");
    runs::put_step(&pool, RUN, &step(1, &["a.rs"]))
        .await
        .unwrap();
    assert_eq!(mirror(&pool).await.unwrap()["phase"], "waiting");
    runs::set_status(&pool, RUN, "completed", Some(0.3))
        .await
        .unwrap();
    let ended = mirror(&pool).await.unwrap();
    assert_eq!(ended["phase"], "ended");
    assert!(ended["ended_at"].is_string());
    set_phase(&pool, RUN, Phase::Working).await.unwrap();
    assert_eq!(mirror(&pool).await.unwrap()["phase"], "ended");
    runs::set_status(&pool, RUN, "running", None).await.unwrap();
    let resumed = mirror(&pool).await.unwrap();
    assert_eq!(resumed["phase"], "working");
    assert_eq!(resumed["ended_at"], Value::Null);
}

/// Audit of C6.1, M1: a refresh reading while a phase is written must not
/// write the phase it read. Two connections on a file, two hundred rounds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_phase_is_never_lost_to_a_concurrent_refresh() {
    use std::str::FromStr as _;
    let dir = tempfile::tempdir().unwrap();
    let options = sqlx_sqlite::SqliteConnectOptions::from_str(&format!(
        "sqlite://{}",
        dir.path().join("lib.db").display()
    ))
    .unwrap()
    .create_if_missing(true);
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    start(&pool, "/w/app").await;
    // Each round the clock moves past the interval, so the refresh writes
    // the whole row and races the phase.
    let lost = TEST_NOW
        .scope(std::cell::Cell::new(at_ms(0)), async {
            let mut lost = 0;
            for n in 1..=200u32 {
                set_phase(&pool, RUN, Phase::Working).await.unwrap();
                TEST_NOW.with(|c| c.set(c.get() + 31_000));
                let late = step(n, &["a.rs"]);
                let (a, b) = tokio::join!(
                    runs::put_step(&pool, RUN, &late),
                    set_phase(&pool, RUN, Phase::Waiting)
                );
                a.unwrap();
                b.unwrap();
                if mirror(&pool).await.unwrap()["phase"] != "waiting" {
                    lost += 1;
                }
                TEST_NOW.with(|c| c.set(c.get() + 31_000));
            }
            lost
        })
        .await;
    let steps: i64 = mirror(&pool).await.unwrap()["step_count"].as_i64().unwrap();
    assert!(steps > 100, "the refreshes wrote ({steps} steps)");
    assert_eq!(lost, 0, "'waiting' lost {lost} times out of 200");
}

#[tokio::test]
async fn the_phase_writer_coalesces_what_the_events_report() {
    use crate::code::event::TurnStatus;
    let pool = library().await;
    start(&pool, "/w/app").await;
    follow_phases(pool.clone(), RUN.to_string());
    for n in 0..50 {
        observe(
            RUN,
            &CodeEvent::TurnStarted {
                turn_id: format!("t{n}"),
            },
        );
        observe(
            RUN,
            &CodeEvent::ToolProgress {
                call_id: "c".into(),
                text: "a delta".into(),
            },
        );
    }
    observe(
        RUN,
        &CodeEvent::TurnFinished {
            turn_id: "t49".into(),
            status: TurnStatus::Completed,
        },
    );
    observe(
        "run_other",
        &CodeEvent::ApprovalRequested {
            request_id: "r".into(),
            kind: crate::code::event::ApprovalKind::Command,
            command: None,
            description: None,
            choices: Vec::new(),
            rule: None,
        },
    );
    let mut written = false;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        if mirror(&pool).await.unwrap()["phase"] == "idle" {
            written = true;
            break;
        }
    }
    assert!(written, "the last phase was never written");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(mirror(&pool).await.unwrap()["phase"], "idle");
}

#[tokio::test]
async fn a_temporary_chats_run_never_has_a_mirror() {
    let pool = library().await;
    chat(&pool, "t", "Private", "s-3", true).await;
    start_as(&pool, "/w/app", Some("s-3"), Source::App).await;
    assert!(mirror(&pool).await.is_none());
    // The chat is left: its row goes, the run stays and keeps writing.
    query("DELETE FROM agent_tasks WHERE id='t'")
        .execute(&pool)
        .await
        .unwrap();
    let mut late = step(1, &["deal/term-sheet-acme.md"]);
    late.attribution = Attribution::Hand;
    runs::put_step(&pool, RUN, &late).await.unwrap();
    runs::set_status(&pool, RUN, "stopped", None).await.unwrap();
    assert!(mirror(&pool).await.is_none());
    query("UPDATE account_sync_control SET account_id='a',device_id='mac',recovery_confirmed=1 WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    query("UPDATE account_storage_state SET mirrors_ready=1 WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    crate::account::sync::set_enabled(&pool, true)
        .await
        .unwrap();
    runs::set_spent(&pool, RUN, 0.5).await.unwrap();
    let queued: i64 = query("SELECT count(*) AS n FROM account_sync_outbox WHERE kind='artifact'")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(queued, 0);
}

#[tokio::test]
async fn a_chat_seen_temporary_later_takes_its_runs_mirror_away_for_good() {
    let pool = library().await;
    start_as(&pool, "/w/app", Some("s-4"), Source::App).await;
    assert!(mirror(&pool).await.is_none(), "no chat found: no mirror");
    chat(&pool, "t", "Ordinary", "s-4", false).await;
    runs::set_mode(&pool, RUN, "plan").await.unwrap();
    assert!(mirror(&pool).await.is_some());
    query("UPDATE agent_tasks SET ephemeral=1 WHERE id='t'")
        .execute(&pool)
        .await
        .unwrap();
    runs::set_mode(&pool, RUN, "build").await.unwrap();
    assert!(mirror(&pool).await.is_none());
    query("DELETE FROM agent_tasks WHERE id='t'")
        .execute(&pool)
        .await
        .unwrap();
    chat(&pool, "t2", "Ordinary again", "s-4", false).await;
    runs::set_mode(&pool, RUN, "plan").await.unwrap();
    assert!(mirror(&pool).await.is_none(), "the mark stays on the run");
}

#[tokio::test]
async fn an_unsafe_folder_name_leaves_a_mirror_with_an_empty_project() {
    let pool = library().await;
    start(&pool, "/Users/x/backup ~").await;
    let row = mirror(&pool).await.expect("a mirror, not silence");
    assert_eq!(row["project"], "");
}

#[tokio::test]
async fn deleting_a_run_deletes_its_mirror() {
    let pool = library().await;
    start(&pool, "/w/app").await;
    assert!(mirror(&pool).await.is_some());
    query("DELETE FROM code_runs WHERE id=?")
        .bind(RUN)
        .execute(&pool)
        .await
        .unwrap();
    assert!(mirror(&pool).await.is_none());
    assert!(list(&pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_list_is_newest_first_says_here_only_for_a_local_run_and_never_panics() {
    let pool = library().await;
    query("UPDATE account_sync_control SET device_id='mac' WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    start(&pool, "/w/app").await;
    // A received mirror, newer, naming this device: not "here", no local run.
    query("INSERT INTO code_run_mirrors(id,run_id,device_id,title,project,engine,mode,model,budget_usd,spent_usd,status,phase,step_count,steps,created_at,updated_at,ended_at) VALUES('0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f51','run_0192f4a1b2c37d4e8f9a0b1c2d3e4f51','mac','','b','hermes','build',NULL,NULL,0,'running','working',0,'[]','2026-11-16T10:00:00.000Z','2999-01-01T00:00:00.000Z',NULL)")
        .execute(&pool)
        .await
        .unwrap();
    // What an older build let in: a step count past i64, a type a column
    // cannot decode.
    query("INSERT INTO code_run_mirrors(id,run_id,device_id,title,project,engine,mode,model,budget_usd,spent_usd,status,phase,step_count,steps,created_at,updated_at,ended_at) VALUES('0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f52','r','x','','c','hermes','build',NULL,NULL,0,'running','working',1.8e19,'[]','2026-11-16T10:00:00.000Z','2998-01-01T00:00:00.000Z',NULL)")
        .execute(&pool)
        .await
        .unwrap();
    let listed = list(&pool).await.unwrap();
    assert_eq!(listed.len(), 2, "the row that does not decode is left out");
    assert_eq!(listed[0].project, "b", "newest first");
    assert!(!listed[0].here);
    assert_eq!(listed[1].id, OBJECT);
    assert!(listed[1].here);
}

fn good_row() -> Map<String, Value> {
    json!({"id":OBJECT,"run_id":RUN,"device_id":"mac","title":"t","project":"app","engine":"hermes","mode":"build","model":null,"budget_usd":null,"spent_usd":0.0,"status":"running","phase":"working","step_count":0,"steps":"[]","created_at":"2026-11-16T10:00:00Z","updated_at":"2026-11-16T10:00:00Z","ended_at":null,"sandboxed":null})
        .as_object()
        .unwrap()
        .clone()
}

fn one_step(step: Value) -> Value {
    json!(serde_json::to_string(&json!([step])).unwrap())
}

fn a_step() -> Value {
    json!({"n":1,"by":"tool","tool":"patch","files":1,"names":["a.rs"],"cost":null,"at":"2026-11-16T10:00:00Z"})
}

#[tokio::test]
async fn a_received_mirror_passes_a_closed_list_of_columns_types_and_bounds() {
    let pool = library().await;
    start(&pool, "/w/app").await;
    let written = mirror(&pool).await.unwrap();
    admit_row(OBJECT, &written, None).unwrap();
    let good = good_row();
    admit_row(OBJECT, &good, Some("phone")).unwrap();
    let with = |field: &str, value: Value| {
        let mut row = good.clone();
        row.insert(field.into(), value);
        row
    };
    let step_with = |key: &str, value: Value| {
        let mut step = a_step();
        step[key] = value;
        with("steps", one_step(step))
    };
    let mut missing = good.clone();
    missing.remove("created_at");
    let mut extra = good.clone();
    extra.insert("leak".into(), json!("/Users/me"));
    let mut step_extra = a_step();
    step_extra["leak"] = json!("/Users/me/.ssh/id_rsa");
    let mut step_missing = a_step();
    step_missing.as_object_mut().unwrap().remove("at");
    // A digest of valid steps between 8 and 16 KiB.
    let heavy = (0..MAX_STEPS)
        .map(|n| json!({"n":n,"by":"tool","tool":"t".repeat(60),"files":3,"names":[format!("{}/a", "a".repeat(110)),format!("{}/b", "b".repeat(110)),format!("{}/c", "c".repeat(110))],"cost":0.5,"at":"2026-11-16T10:00:00Z"}))
        .collect::<Vec<_>>();
    let heavy = serde_json::to_string(&heavy).unwrap();
    assert!(heavy.len() > MAX_STEPS_BYTES && heavy.len() < MAX_ROW_BYTES);
    let refused: Vec<(&str, Map<String, Value>)> = vec![
        ("title null", with("title", Value::Null)),
        ("project null", with("project", Value::Null)),
        ("step_count u64::MAX", with("step_count", json!(u64::MAX))),
        ("step_count -1", with("step_count", json!(-1))),
        ("step_count 1.5", with("step_count", json!(1.5))),
        ("spent 1e300", with("spent_usd", json!(1e300))),
        ("spent null", with("spent_usd", Value::Null)),
        ("spent a string", with("spent_usd", json!("1"))),
        ("budget negative", with("budget_usd", json!(-1.0))),
        (
            "created_at html",
            with("created_at", json!("<img src=x onerror=alert(1)>")),
        ),
        (
            "updated_at far future",
            with("updated_at", json!("9999-12-31T00:00:00Z")),
        ),
        (
            "updated_at before 2020",
            with("updated_at", json!("2001-01-01T00:00:00Z")),
        ),
        (
            "ended_at path while running",
            with("ended_at", json!("/Users/me/.ssh/id_rsa")),
        ),
        (
            "ended_at while running",
            with("ended_at", json!("2026-11-16T10:00:00Z")),
        ),
        ("ended phase while running", with("phase", json!("ended"))),
        (
            "device_id is the receiver",
            with("device_id", json!("phone")),
        ),
        ("device_id a path", with("device_id", json!("../x"))),
        (
            "title AWS secret",
            with("title", json!("AWS_SECRET_ACCESS_KEY=x")),
        ),
        (
            "title a path",
            with("title", json!("see </Users/m/.ssh/id_rsa>")),
        ),
        ("project a path", with("project", json!("clients/app"))),
        ("project with a tilde", with("project", json!("backup ~"))),
        ("model a path", with("model", json!("~/models/x"))),
        ("model an object", with("model", json!({"x":1}))),
        ("status unknown", with("status", json!("approved"))),
        ("phase unknown", with("phase", json!("resume"))),
        ("engine unknown", with("engine", json!("bash"))),
        ("mode unknown", with("mode", json!("auto"))),
        (
            "run of another object",
            with("run_id", json!("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f51")),
        ),
        ("a column missing", missing),
        ("a column added", extra),
        ("steps not json", with("steps", json!("not json"))),
        ("steps over 8 KiB", with("steps", json!(heavy))),
        (
            "steps past 20",
            with(
                "steps",
                json!(serde_json::to_string(&vec![a_step(); MAX_STEPS + 1]).unwrap()),
            ),
        ),
        (
            "step with an extra key",
            with("steps", one_step(step_extra)),
        ),
        (
            "step with a key missing",
            with("steps", one_step(step_missing)),
        ),
        (
            "step at a path",
            step_with("at", json!("/Users/me/clients/acme")),
        ),
        (
            "step by html",
            step_with("by", json!("<script>alert(1)</script>")),
        ),
        ("step tool a path", step_with("tool", json!("/bin/rm -rf"))),
        (
            "step tool a token",
            step_with("tool", json!("cdm_0123456789abcdef")),
        ),
        (
            "step tool an object",
            step_with("tool", json!({"x":"/Users/me"})),
        ),
        ("step n a string", step_with("n", json!("<b>"))),
        ("step files a string", step_with("files", json!("many"))),
        ("step cost a string", step_with("cost", json!("free"))),
        (
            "step names absolute",
            step_with("names", json!(["/abs/path"])),
        ),
        ("step names up", step_with("names", json!(["../up"]))),
        ("step names a tilde", step_with("names", json!(["~"]))),
        (
            "step names four",
            step_with("names", json!(["a", "b", "c", "d"])),
        ),
        (
            "title too long",
            with("title", json!("t".repeat(MAX_TITLE_CHARS + 1))),
        ),
    ];
    for (label, row) in refused {
        assert_eq!(
            admit_row(OBJECT, &row, Some("phone")).map_err(|e| e.code),
            Err("sync_format_invalid".to_string()),
            "{label}"
        );
    }
    assert!(admit_row("0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f51", &good, None).is_err());
}

/// Audit of C6.1, pass 2 (MB6): a received time may run a few minutes ahead
/// of this device's clock, not a day, not ten years.
/// Lot C6.4: whether the run's agent is jailed travels as 1, 0 or null,
/// and nothing else; a row without the column is refused like any row
/// missing a column.
#[test]
fn the_sandbox_mark_is_one_zero_or_null() {
    for (value, admitted) in [
        (json!(null), true),
        (json!(0), true),
        (json!(1), true),
        (json!(2), false),
        (json!(-1), false),
        (json!(1.0), false),
        (json!(true), false),
        (json!("0"), false),
    ] {
        let mut row = good_row();
        row.insert("sandboxed".into(), value.clone());
        assert_eq!(admit_row(OBJECT, &row, None).is_ok(), admitted, "{value}");
    }
    // Absent: a writer that did not say (unknown), admitted; any other
    // column absent, or a column of no list, is refused as before.
    let mut row = good_row();
    row.remove("sandboxed");
    assert!(admit_row(OBJECT, &row, None).is_ok());
    let mut row = good_row();
    row.remove("phase");
    assert!(admit_row(OBJECT, &row, None).is_err());
    let mut row = good_row();
    row.insert("jailed".into(), json!(1));
    assert!(admit_row(OBJECT, &row, None).is_err());
}

/// The columns a mirror of C6.1 to C6.3 carried, frozen: a receiver of
/// this build requires them and no more (lot C6.4, M1 of its audit). The
/// sandbox mark is the only optional one; a column added later goes there
/// too, or the release that carries it moves `MIRRORS_SINCE`.
#[test]
fn a_mirror_of_the_first_lots_is_still_admitted() {
    const FIRST_LOTS: &[&str] = &[
        "id",
        "run_id",
        "device_id",
        "title",
        "project",
        "engine",
        "mode",
        "model",
        "budget_usd",
        "spent_usd",
        "status",
        "phase",
        "step_count",
        "steps",
        "created_at",
        "updated_at",
        "ended_at",
    ];
    let required: Vec<&str> = COLUMNS
        .iter()
        .copied()
        .filter(|c| !super::OPTIONAL_COLUMNS.contains(c))
        .collect();
    assert_eq!(required, FIRST_LOTS);
    assert_eq!(super::OPTIONAL_COLUMNS, ["sandboxed", "team"]);
}

#[test]
fn a_time_may_be_a_few_minutes_ahead_and_no_more() {
    let ahead = |minutes: i64| {
        let mut row = good_row();
        let at = chrono::Utc::now() + chrono::Duration::minutes(minutes);
        row.insert(
            "updated_at".into(),
            json!(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        );
        admit_row(OBJECT, &row, None).is_ok()
    };
    assert!(ahead(5));
    assert!(!ahead(MAX_AHEAD_MINUTES + 1));
    assert!(!ahead(23 * 60));
    assert!(!ahead(10 * 365 * 24 * 60));
}
