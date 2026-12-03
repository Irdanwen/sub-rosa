//! The forks of a chat in Code mode go in and out of its run's home with it
//! (lot X2, second pass, ADR-0153 addendum).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use super::*;

const SOURCE: &str = "20261201_090000_c0de01";
const FORK: &str = "20261201_090500_fork01";
const SANDBOXED: &str = "/d/hermes-sandboxed";
const RUN: &str = "/d/hermes-code-run_ab";

fn session(id: &str, parent: Option<&str>, text: &str) -> Value {
    json!({"id": id, "parent_session_id": parent, "messages": [
        {"role": "user", "content": text, "timestamp": 1.0, "session_id": id}
    ]})
}

/// Two homes, each a map of session id to its one-session export; every
/// request is kept.
struct Homes {
    held: RefCell<BTreeMap<(String, String), Value>>,
    asked: RefCell<Vec<(String, Value)>>,
}

impl Homes {
    fn new(held: &[(&str, Value)]) -> Self {
        Self {
            held: RefCell::new(
                held.iter()
                    .map(|(home, session)| {
                        (
                            (
                                (*home).to_string(),
                                session["id"].as_str().unwrap_or("").to_string(),
                            ),
                            session.clone(),
                        )
                    })
                    .collect(),
            ),
            asked: RefCell::new(Vec::new()),
        }
    }

    fn op(&self, home: &Path, request: Value) -> Result<(u16, Value), AppError> {
        let home = home.to_string_lossy().into_owned();
        self.asked
            .borrow_mut()
            .push((home.clone(), request.clone()));
        let id = request["session_id"].as_str().unwrap_or("").to_string();
        if request["op"] == "export_session" {
            return Ok(match self.held.borrow().get(&(home, id)) {
                Some(session) => (200, json!([session])),
                None => (404, json!("no such session")),
            });
        }
        for session in request["sessions"].as_array().cloned().unwrap_or_default() {
            let id = session["id"].as_str().unwrap_or("").to_string();
            self.held.borrow_mut().insert((home.clone(), id), session);
        }
        Ok((200, json!({"ok": true})))
    }

    fn holds(&self, home: &str, id: &str) -> bool {
        self.held
            .borrow()
            .contains_key(&(home.to_string(), id.to_string()))
    }
}

#[test]
fn a_fork_goes_into_the_run_home_with_its_chat_and_is_given() {
    let homes = Homes::new(&[
        (SANDBOXED, session(SOURCE, None, "hello")),
        (SANDBOXED, session(FORK, Some(SOURCE), "hello again")),
    ]);
    let op = |home: &Path, request: Value| homes.op(home, request);
    let handoff = take_in_with_branches(
        &op,
        Path::new(SANDBOXED),
        Path::new(RUN),
        SOURCE,
        &[FORK.to_string()],
    )
    .unwrap();
    assert!(homes.holds(RUN, FORK), "the fork was not taken in");
    assert_eq!(handoff.given.get(FORK), Some(&Some(SOURCE.to_string())));
    // The revision is the chat's own: a fork never moves it.
    let alone = take_in_with(&op, Path::new(SANDBOXED), Path::new(RUN), SOURCE).unwrap();
    assert_eq!(handoff.revision, alone.revision);
}

#[test]
fn a_fork_made_in_the_run_comes_back_with_its_chat() {
    let homes = Homes::new(&[(SANDBOXED, session(SOURCE, None, "hello"))]);
    let op = |home: &Path, request: Value| homes.op(home, request);
    let handoff =
        take_in_with_branches(&op, Path::new(SANDBOXED), Path::new(RUN), SOURCE, &[]).unwrap();
    // The runtime forks inside the run's home.
    homes.held.borrow_mut().insert(
        (RUN.to_string(), FORK.to_string()),
        session(FORK, Some(SOURCE), "made in the run"),
    );
    // Without the app's record of the fork, it is lost with the home.
    give_back_with_branches(&op, Path::new(SANDBOXED), Path::new(RUN), &handoff, &[]).unwrap();
    assert!(!homes.holds(SANDBOXED, FORK));
    // With it, it is imported next to its chat.
    let returned = give_back_with_branches(
        &op,
        Path::new(SANDBOXED),
        Path::new(RUN),
        &handoff,
        &[FORK.to_string()],
    )
    .unwrap();
    assert!(
        matches!(returned, Returned::Imported { ref ids } if ids.contains(&FORK.to_string())),
        "{returned:?}"
    );
    assert!(homes.holds(SANDBOXED, FORK));
}

#[test]
fn a_fork_that_names_another_chat_as_parent_is_refused_not_imported() {
    let homes = Homes::new(&[(SANDBOXED, session(SOURCE, None, "hello"))]);
    let op = |home: &Path, request: Value| homes.op(home, request);
    let handoff =
        take_in_with_branches(&op, Path::new(SANDBOXED), Path::new(RUN), SOURCE, &[]).unwrap();
    homes.held.borrow_mut().insert(
        (RUN.to_string(), FORK.to_string()),
        session(FORK, Some("20261201_000000_other1"), "forged"),
    );
    let returned = give_back_with_branches(
        &op,
        Path::new(SANDBOXED),
        Path::new(RUN),
        &handoff,
        &[FORK.to_string()],
    )
    .unwrap();
    assert!(matches!(returned, Returned::Kept { .. }), "{returned:?}");
    assert!(!homes.holds(SANDBOXED, FORK));
}

#[test]
fn a_fork_the_chats_home_does_not_hold_is_left_out_not_failed() {
    let homes = Homes::new(&[(SANDBOXED, session(SOURCE, None, "hello"))]);
    let op = |home: &Path, request: Value| homes.op(home, request);
    // The fork was made in an earlier run's home that went back without it:
    // the take in goes on without it.
    let handoff = take_in_with_branches(
        &op,
        Path::new(SANDBOXED),
        Path::new(RUN),
        SOURCE,
        &[FORK.to_string()],
    )
    .unwrap();
    assert!(!handoff.given.contains_key(FORK));
    assert!(!homes.holds(RUN, FORK));
    assert!(homes.holds(RUN, SOURCE));
}

#[test]
fn a_home_that_fails_to_read_a_fork_stops_the_take_in() {
    let fails = |_: &Path, request: Value| -> Result<(u16, Value), AppError> {
        if request["session_id"] == FORK {
            Ok((500, json!("broken")))
        } else {
            Ok((200, json!([session(SOURCE, None, "hello")])))
        }
    };
    let taken = take_in_with_branches(
        &fails,
        Path::new(SANDBOXED),
        Path::new(RUN),
        SOURCE,
        &[FORK.to_string()],
    );
    assert!(taken.is_err());
}

/// A fork's export may carry a session the root's already did (the chat it
/// forks, or another fork): each id goes in once, or the import is refused
/// as a duplicate and the run's conversation is lost.
#[test]
fn a_session_two_exports_both_carry_goes_in_once() {
    const TWIG: &str = "20261201_091000_twig01";
    let homes = Homes::new(&[
        (SANDBOXED, session(SOURCE, None, "hello")),
        (SANDBOXED, session(FORK, Some(SOURCE), "a fork")),
        (SANDBOXED, session(TWIG, Some(FORK), "a twig")),
    ]);
    let two_sessions = |home: &Path, request: Value| -> Result<(u16, Value), AppError> {
        if request["op"] == "export_session" && request["session_id"] == FORK {
            // The fork's export carries its chat again, and its own twig.
            return Ok((
                200,
                json!([
                    session(FORK, Some(SOURCE), "a fork"),
                    session(SOURCE, None, "hello"),
                    session(TWIG, Some(FORK), "a twig")
                ]),
            ));
        }
        homes.op(home, request)
    };
    let handoff = take_in_with_branches(
        &two_sessions,
        Path::new(SANDBOXED),
        Path::new(RUN),
        SOURCE,
        &[FORK.to_string(), TWIG.to_string()],
    )
    .unwrap();
    assert_eq!(handoff.given.len(), 3);
    let imported: Vec<String> = homes
        .asked
        .borrow()
        .iter()
        .filter(|(_, request)| request["op"] == "replace_session")
        .flat_map(|(_, request)| request["sessions"].as_array().cloned().unwrap_or_default())
        .filter_map(|session| session["id"].as_str().map(str::to_string))
        .collect();
    let mut once = imported.clone();
    once.sort();
    once.dedup();
    assert_eq!(imported.len(), 3, "{imported:?}");
    assert_eq!(once.len(), 3, "{imported:?}");
}
