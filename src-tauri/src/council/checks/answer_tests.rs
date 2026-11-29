//! Pass 7 of C7.3/C7.4, apart from `tests.rs` (the file-size ratchet: a
//! file above the ceiling never grows): the same-result question, the cut
//! reply, the billed cost the seat keeps. Pass 8: the separation.

use super::objection;
use super::{CheckFile, Ecosystem};

/// Pass 7: on the same result, the author is told the input ALONE: neither
/// the result the two gave, nor the rival. A proved contestation still
/// shows both results; anything else asks nothing.
#[test]
fn on_the_same_result_the_author_is_told_the_input_alone() {
    use super::answer::{asked, question, system, Asked};
    let files = vec![CheckFile {
        path: "tests/test_a.py".into(),
        content: "def test_a():\n    assert slugify('A') == 'a'\n".into(),
    }];
    let rival = objection::Rival {
        path: "slug.py".into(),
        content: "def slugify(text):\n    return 'RIVAL_BODY'\n".into(),
        call: "slugify".into(),
        args: vec![serde_json::json!("Hello World")],
        why: String::new(),
    };
    let same = objection::Contestation {
        proved: false,
        set_aside: Some(objection::SetAside::SameResult),
        input: "slugify(\"Hello World\")".into(),
        builder: Some(objection::Outcome::Value("\"Hello-World\"".into())),
        rival: Some(objection::Outcome::Value("\"Hello-World\"".into())),
        why: String::new(),
        detail: String::new(),
        proposal: Some(rival.clone()),
    };
    assert_eq!(asked(&same), Some(Asked::SameResult));
    for seed in [2, 3] {
        let message = question(
            "slugify(text: str) -> str",
            &files,
            Ecosystem::Pytest,
            &same,
            seed,
        );
        assert!(message.contains("slugify(\"Hello World\")"), "{message}");
        assert!(message.contains("slugify('A') == 'a'"), "{message}");
        assert!(
            !message.contains("Hello-World") && !message.contains("RIVAL_BODY"),
            "a result or the rival told: {message}"
        );
        let lower = message.to_ascii_lowercase();
        assert!(
            !lower.contains("gives:") && !lower.contains("implementation"),
            "{message}"
        );
    }
    let said = system(Asked::SameResult).to_ascii_lowercase();
    assert!(
        !said.contains("different results") && !said.contains("two implementations"),
        "{said}"
    );
    // Proved: both results, as before.
    let mut proved = same.clone();
    proved.proved = true;
    proved.set_aside = None;
    proved.rival = Some(objection::Outcome::Value("\"hello-world\"".into()));
    assert_eq!(asked(&proved), Some(Asked::Proved));
    let message = question(
        "slugify(text: str) -> str",
        &files,
        Ecosystem::Pytest,
        &proved,
        2,
    );
    assert!(
        message.contains("\"Hello-World\"") && message.contains("\"hello-world\""),
        "{message}"
    );
    // Red on the rival, a cut reply, unread: no question.
    for why in [
        objection::SetAside::ChecksRed,
        objection::SetAside::Cut,
        objection::SetAside::Unread,
    ] {
        let mut other = same.clone();
        other.set_aside = Some(why);
        assert_eq!(asked(&other), None);
    }
    // The same result with no rival kept asks nothing.
    let mut bare = same;
    bare.proposal = None;
    assert_eq!(asked(&bare), None);
}

/// A loopback operator that answers `status` with `headers` and `body` to
/// each of up to `n` requests, and keeps each request.
fn fake_operator(
    status: &'static str,
    headers: &'static str,
    body: String,
    n: usize,
) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(n) {
            let Ok(mut stream) = stream else { break };
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut buffer = vec![0u8; 65536];
            let mut read = 0;
            loop {
                let got = stream.read(&mut buffer[read..]).unwrap_or(0);
                if got == 0 {
                    break;
                }
                read += got;
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if read >= end + 4 + length {
                        break;
                    }
                }
            }
            kept.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buffer[..read]).to_string());
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    (port, seen)
}

/// Pass 7: a reply cut at its tokens (`finish_reason: length`), or empty,
/// is said with its cause and read as nothing, even when its text holds a
/// whole rival: one request, never a second. What Carpe Diem billed is
/// kept from its header.
#[test]
fn a_cut_reply_is_said_with_its_cause_and_proves_nothing() {
    let rival = "```subrosa-module\ndef slugify(text):\n    return text\n```\n```subrosa-rival\n{\"path\": \"slug.py\", \"call\": \"slugify\", \"args\": [\"a_b\"]}\n```";
    assert!(matches!(
        objection::read(Some(rival)),
        objection::Reply::Rival(_)
    ));
    let cut = serde_json::json!({
        "choices": [{"finish_reason": "length", "message": {"content": rival}}],
        "usage": {"prompt_tokens": 1500, "completion_tokens": 12000, "completion_tokens_details": {"reasoning_tokens": 11800}},
    });
    let empty = serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"content": ""}}],
        "usage": {"prompt_tokens": 1500, "completion_tokens": 9000, "completion_tokens_details": {"reasoning_tokens": 9000}},
    });
    let whole = serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"content": rival}}],
        "usage": {"prompt_tokens": 1500, "completion_tokens": 900},
    });
    for (what, value, wanted) in [
        ("cut", &cut, "finish_reason: length"),
        ("empty", &empty, "empty"),
    ] {
        let (port, seen) = fake_operator(
            "200 OK",
            "x-carpe-cost-usdc-micro: 8123\r\n",
            value.to_string(),
            2,
        );
        let seat = objection::CarpeSeat::new(Box::new(move || {
            Some((
                format!("http://127.0.0.1:{port}"),
                "cdm_test_only".to_string(),
            ))
        }));
        match super::ObjectionSeat::contest(&seat, "the message") {
            Err(objection::SeatFailure::Cut(cause)) => {
                assert!(
                    cause.contains(wanted) && cause.contains("reasoning"),
                    "{what}: {cause}"
                );
            }
            other => panic!("{what}: a cut reply was read: {other:?}"),
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(
            seen.lock().unwrap().len(),
            1,
            "{what}: one request, never a second"
        );
        let used = seat.used.lock().unwrap().clone();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].billed_micro, Some(8123), "{what}: the billed cost");
    }
    // A whole reply is read, its cost kept; without the header, none.
    let (port, _) = fake_operator("200 OK", "", whole.to_string(), 1);
    let seat = objection::CarpeSeat::new(Box::new(move || {
        Some((
            format!("http://127.0.0.1:{port}"),
            "cdm_test_only".to_string(),
        ))
    }));
    let reply = super::ObjectionSeat::contest(&seat, "the message").unwrap();
    assert!(matches!(
        objection::read(Some(&reply)),
        objection::Reply::Rival(_)
    ));
    assert_eq!(seat.used.lock().unwrap()[0].billed_micro, None);
    assert_eq!(objection::cut_cause(&whole), None);
}

/// Pass 8 (the pilot's decision): on a proved round the author's check
/// says what E must give by the card, and it judges the builder's code;
/// the rival only shows that it pins something. Red on the builder's code:
/// a catch, whether the rival passes or not (`h12`: the rival right, the
/// builder wrong; most falsified cards: both wrong). Green there and red
/// on the rival: the hole is closed. Green on both, or not run on one
/// side: it settles nothing, said with its cause.
#[test]
fn the_answer_judges_the_builders_code_and_the_rival_shows_it_pins() {
    use super::answer::{separates, FailsOn};
    assert_eq!(separates(Some(true), Some(false)), Ok(FailsOn::Builder));
    assert_eq!(separates(Some(false), Some(false)), Ok(FailsOn::Builder));
    assert_eq!(separates(Some(false), Some(true)), Ok(FailsOn::Rival));
    for (on_rival, on_builder, cause) in [
        (
            Some(true),
            Some(true),
            "passes on the rival and on the builder's code",
        ),
        (None, Some(false), "does not run on the rival"),
        (None, Some(true), "does not run on the rival"),
        (Some(true), None, "does not run on the builder's code"),
        (Some(false), None, "does not run on the builder's code"),
        (None, None, "does not run on the rival"),
    ] {
        match separates(on_rival, on_builder) {
            Err(said) => assert!(said.contains(cause), "{on_rival:?} {on_builder:?}: {said}"),
            Ok(side) => panic!("{on_rival:?} {on_builder:?} settled on {side:?}"),
        }
    }
}
