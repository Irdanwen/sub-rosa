//! The run mirror (lot C6.1, ADR-0130): what it says, what it never says,
//! and when it is written.
use super::*;
use crate::code::runs::{self, NewRun, Source};
use crate::code::timeline::{Attribution, Step};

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

async fn start(pool: &SqlitePool, folder: &str, session: Option<&str>) {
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
            source: Source::App,
        },
    )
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
    for column in crate::account::columns_of("code_run_mirrors").unwrap().1 {
        let value = match *column {
            "budget_usd" | "spent_usd" => json!(row.get::<Option<f64>, _>(*column)),
            "step_count" => json!(row.get::<i64, _>(*column)),
            _ => json!(row.get::<Option<String>, _>(*column)),
        };
        map.insert((*column).to_string(), value);
    }
    Some(map)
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
fn the_project_is_the_folders_last_name_never_its_path() {
    assert_eq!(project_name("/Users/someone/clients/acme/app"), "app");
    assert_eq!(project_name("/Users/someone/app/"), "app");
    assert_eq!(project_name(r"C:\Users\someone\app"), "app");
    for folder in ["/", "", "C:", "/a/..", "/srv/cdm_live_0123456789abcdef"] {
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
fn a_file_name_is_kept_only_relative_inside_the_folder() {
    assert_eq!(safe_relative("src/main.rs").as_deref(), Some("src/main.rs"));
    assert_eq!(safe_relative(".env").as_deref(), Some(".env"));
    for path in [
        "/etc/passwd",
        "~/notes.txt",
        "../outside.rs",
        "src/../../x",
        r"C:\secret.txt",
        r"\\server\share",
        "file:///etc/hosts",
        "keys/cdm_live_0123456789abcdef.txt",
        "",
    ] {
        assert_eq!(safe_relative(path), None, "{path}");
    }
}

#[test]
fn a_title_naming_a_path_or_holding_a_token_is_dropped() {
    assert_eq!(safe_title("Fix the login test\nmore"), "Fix the login test");
    assert_eq!(safe_title("Open /Users/someone/secret.txt"), "");
    assert_eq!(safe_title("use key cdm_abcdef0123456789"), "");
    assert_eq!(safe_title("call with Bearer abc.def"), "");
    assert_eq!(
        safe_title(&"t".repeat(400)).chars().count(),
        MAX_TITLE_CHARS
    );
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

#[test]
fn the_digest_keeps_the_last_steps_inside_its_bound() {
    let long = "d/".repeat(55) + "x";
    let rows: Vec<StepRow> = (0..60)
        .map(|n| StepRow {
            n,
            attribution: "tool".into(),
            tool_name: Some("patch".into()),
            files: vec![long.clone(), long.clone(), long.clone(), long.clone()],
            cost_usd: Some(0.5),
            at: "2026-11-16T10:00:00.000Z".into(),
        })
        .collect();
    let text = digest(&rows);
    assert!(text.len() <= MAX_STEPS_BYTES, "{}", text.len());
    let steps: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(!steps.is_empty() && steps.len() <= MAX_STEPS);
    assert_eq!(steps.last().unwrap()["n"], 59, "the newest step is kept");
    assert_eq!(steps.last().unwrap()["files"], 4);
}

#[tokio::test]
async fn the_mirror_says_where_a_run_is_without_a_path_or_a_token() {
    let pool = library().await;
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at,hermes_session_id) VALUES('t','Make the tests pass','p','running','default','now','now','s-1')")
        .execute(&pool)
        .await
        .unwrap();
    start(&pool, "/Users/someone/clients/acme-secret/app", Some("s-1")).await;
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
    let row = mirror(&pool).await.expect("a mirror");
    assert_eq!(row["project"], "app");
    assert_eq!(row["title"], "Make the tests pass");
    assert_eq!(row["status"], "running");
    assert_eq!(row["phase"], "working");
    assert_eq!(row["step_count"], 1);
    let text = serde_json::to_string(&row).unwrap();
    for leak in ["/Users", "acme-secret", ".ssh", "..", "cdm_", "someone"] {
        assert!(!text.contains(leak), "the mirror carries {leak}: {text}");
    }
    let steps: Vec<Value> = serde_json::from_str(row["steps"].as_str().unwrap()).unwrap();
    assert_eq!(steps[0]["files"], 5);
    assert_eq!(steps[0]["names"], json!(["src/lib.rs", "README.md"]));
    // The writer's row passes the receiver's check.
    admit_row(OBJECT, &row).unwrap();
}

#[tokio::test]
async fn a_refresh_that_changes_nothing_writes_nothing_and_cost_moves_by_the_cent() {
    let pool = library().await;
    start(&pool, "/w/app", None).await;
    let first = mirror(&pool).await.unwrap()["updated_at"].clone();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    runs::set_session(&pool, RUN, "s-2").await.unwrap();
    runs::set_spent(&pool, RUN, 0.001).await.unwrap();
    assert_eq!(mirror(&pool).await.unwrap()["updated_at"], first);
    runs::set_spent(&pool, RUN, 0.0234).await.unwrap();
    let row = mirror(&pool).await.unwrap();
    assert_ne!(row["updated_at"], first);
    assert_eq!(row["spent_usd"], 0.02);
}

#[tokio::test]
async fn the_phase_follows_the_run_and_an_ended_run_stays_ended() {
    let pool = library().await;
    start(&pool, "/w/app", None).await;
    set_phase(&pool, RUN, Phase::Waiting).await.unwrap();
    assert_eq!(mirror(&pool).await.unwrap()["phase"], "waiting");
    // A step keeps the phase the events gave.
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
    // A resumed run works again.
    runs::set_status(&pool, RUN, "running", None).await.unwrap();
    let resumed = mirror(&pool).await.unwrap();
    assert_eq!(resumed["phase"], "working");
    assert_eq!(resumed["ended_at"], Value::Null);
}

#[tokio::test]
async fn the_phase_writer_coalesces_what_the_events_report() {
    use crate::code::event::TurnStatus;
    let pool = library().await;
    start(&pool, "/w/app", None).await;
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
    // Another run's events are not this run's phases.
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
async fn a_temporary_chats_run_has_no_mirror() {
    let pool = library().await;
    start(&pool, "/w/app", Some("s-3")).await;
    assert!(mirror(&pool).await.is_some());
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at,hermes_session_id,ephemeral) VALUES('t','Private','p','running','default','now','now','s-3',1)")
        .execute(&pool)
        .await
        .unwrap();
    runs::set_mode(&pool, RUN, "plan").await.unwrap();
    assert!(mirror(&pool).await.is_none());
}

#[tokio::test]
async fn deleting_a_run_deletes_its_mirror() {
    let pool = library().await;
    start(&pool, "/w/app", None).await;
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
async fn a_received_mirror_is_refused_unless_its_writer_could_have_made_it() {
    let pool = library().await;
    start(&pool, "/w/app", None).await;
    let good = mirror(&pool).await.unwrap();
    admit_row(OBJECT, &good).unwrap();
    let with = |field: &str, value: Value| {
        let mut row = good.clone();
        row.insert(field.into(), value);
        row
    };
    let steps = |names: Value| {
        json!(serde_json::to_string(&json!([{"n":1,"by":"tool","tool":"patch","files":1,"names":names,"cost":null,"at":"x"}])).unwrap())
    };
    let refused = [
        with("project", json!("/Users/someone/app")),
        with("project", json!("clients/app")),
        with("title", json!("see /etc/passwd")),
        with("title", json!("key cdm_0123456789abcdef")),
        with("model", json!("~/models/x")),
        with("status", json!("approved")),
        with("phase", json!("resume")),
        with("engine", json!("bash")),
        with("spent_usd", json!(-1.0)),
        with("spent_usd", json!("1")),
        with("step_count", json!(-1)),
        with("run_id", json!("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f51")),
        with("steps", steps(json!(["/abs/path"]))),
        with("steps", steps(json!(["../up"]))),
        with("steps", steps(json!(["a", "b", "c", "d"]))),
        with("steps", json!("not json")),
        with(
            "steps",
            json!(serde_json::to_string(&vec![json!({"names":[]}); MAX_STEPS + 1]).unwrap()),
        ),
        with("title", json!("t".repeat(MAX_TITLE_CHARS + 1))),
    ];
    for row in refused {
        assert_eq!(
            admit_row(OBJECT, &row).unwrap_err().code,
            "sync_format_invalid",
            "{row:?}"
        );
    }
    // Under another object, the same row is refused too.
    assert!(admit_row("0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f51", &good).is_err());
}
