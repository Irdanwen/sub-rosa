//! The real proposer against a fake operator on the loopback that keeps
//! every body it receives (lot C8.4, second pass, M2; the auditor's S1).
//! A child of `propose`: the proposer's credentials are private to it.
//! Fake keys only.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::CarpeProposer;
use crate::code::auto::authority::PersonGesture;
use crate::longform::chunk::Turn;

const KEY: &str = "sk-proj-FAKEFAKE0123456789abcdefFAKE";
const TOKEN: &str = "ghp_FAKEFAKEFAKEFAKE0123456789abcd";
const AWS: &str = "AKIAFAKEFAKE12345678";
const SPOKEN: &str = "s k tiret proj F A K E zero un deux trois";
const OPERATOR_KEY: &str = "cdm_FAKE_for_the_test";

fn operator(bodies: Arc<Mutex<Vec<String>>>, reply: String) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0usize;
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                if line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let mut body = vec![0u8; length];
            let _ = reader.read_exact(&mut body);
            bodies
                .lock()
                .unwrap()
                .push(format!("{head}\n{}", String::from_utf8_lossy(&body)));
            let answer = json!({"choices": [{"message": {"role": "assistant", "content": reply}}],
                                "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
            .to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nx-carpe-cost-usdc-micro: 700\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    port
}

fn turns() -> Vec<Turn> {
    [
        "We decided the export reads columns by header, not by position.".to_string(),
        format!("For the tests use the staging key {KEY}, and the CI token is {TOKEN}."),
        format!("The AWS one is {AWS}. Spelled out: {SPOKEN}."),
        "Done means a test with a renamed column passes.".to_string(),
    ]
    .iter()
    .enumerate()
    .map(|(index, text)| Turn {
        index,
        source: Some("mic".into()),
        start_ms: Some(i64::try_from(index).unwrap() * 60_000),
        end_ms: Some(i64::try_from(index).unwrap() * 60_000 + 30_000),
        text: text.clone(),
    })
    .collect()
}

/// The key, the token, the cloud key and the key spelled out never reach
/// the operator, the person or the run: the proposer masks every turn, the
/// spec is masked again before it is shown. The folder's secret files,
/// a hard link to `.env` among them, are not named.
#[tokio::test]
async fn no_key_said_in_the_meeting_reaches_the_operator() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("shop");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/export.rs"), "pub fn export() {}\n").unwrap();
    std::fs::write(folder.join(".env"), format!("TOKEN={KEY}\n")).unwrap();
    std::fs::hard_link(folder.join(".env"), folder.join("notes.txt")).unwrap();
    let outline = super::super::outline::outline_for(&folder, dir.path());
    // What the model is made to answer: the keys it was (not) given.
    let reply = json!({
        "title": "Export by header",
        "decisions": [{"text": "The export reads columns by header.", "turns": [0]}],
        "constraints": [
            {"text": format!("Tests authenticate with {KEY}."), "turns": [1]},
            {"text": format!("Spelled key: {SPOKEN}."), "turns": [2]}
        ],
        "acceptance": [{"text": "A test with a renamed column passes.", "turns": [3]}],
        "questions": [], "files": []
    })
    .to_string();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let port = operator(bodies.clone(), reply);
    let base = format!("http://127.0.0.1:{port}");
    let proposer = CarpeProposer {
        credentials: Box::new(move || {
            Some((
                base.clone(),
                crate::redacted::Redacted::new(OPERATOR_KEY.to_string()),
            ))
        }),
    };
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    let canonical = folder.canonicalize().unwrap();
    let task = crate::code::meeting::propose_with(
        &pool,
        &proposer,
        "note-s",
        "Export sync",
        &turns(),
        &canonical,
        &outline,
    )
    .await
    .unwrap();
    let done = crate::code::meeting::accept_with(
        &pool,
        &PersonGesture::for_tests(),
        &task.task.id,
        task.proposed.spec.clone(),
        &turns(),
        &outline,
    )
    .await
    .unwrap();
    let sent = bodies.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let body = &sent[0];
    // The meeting itself went (its other words), masked.
    assert!(body.contains("reads columns by header"), "{body}");
    let shown = serde_json::to_string(&task.proposed).unwrap();
    for (name, secret) in [
        ("key", KEY),
        ("token", TOKEN),
        ("aws", AWS),
        ("spoken", SPOKEN),
        ("spelled letters", "F A K E"),
    ] {
        assert!(!body.contains(secret), "the operator received the {name}");
        assert!(!shown.contains(secret), "the person is shown the {name}");
        assert!(!done.prompt.contains(secret), "the run gets the {name}");
    }
    for secret_file in [".env", "notes.txt"] {
        assert!(!outline.iter().any(|file| file == secret_file));
        assert!(!body.contains(&format!("] {secret_file}\\n")));
    }
    // No byte of a file, and the operator's key in its header alone.
    assert!(!body.contains("TOKEN="));
    let (head, payload) = body.split_once("\n\n").unwrap_or((body.as_str(), ""));
    assert!(head.contains(OPERATOR_KEY) && !payload.contains(OPERATOR_KEY));
}
