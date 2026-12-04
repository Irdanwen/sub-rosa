//! The fifth pass of C7.7 (audit of 2026-12-04, B10 and B11): the barrier of a
//! confidential team is not left to whoever calls it.
//!
//! - A `Case` cannot be made without saying whether the team is confidential
//!   (the flag has no default), and the loop refuses a case the effects made
//!   without the flag its own work gave them.
//! - No model of the team is called outside the places that hold the barrier:
//!   a seat of the council only through `AppEffects::judge`, after
//!   `held_private`; a session seat only through `make_turn`, after `held`.
//!   A seat of objection wired tomorrow without the guard turns this red.

use std::path::{Path, PathBuf};

use super::drive::{self, Drove};
use super::test_support::{answer, mandate_with_cards, pool, price_of, Script, HANDOFF};
use super::{ledger, Status};
use crate::code::team::roles::{Catalog, Roles, CONFIDENTIAL};

// --- B10: the flag has no open default ---------------------------------------------------------

#[test]
fn a_case_says_whether_its_team_is_confidential_and_has_no_other_way_to_be_made() {
    assert!(super::verdict::Case::new("s", "u", true).private_only());
    assert!(!super::verdict::Case::new("s", "u", false).private_only());
    // The field is private to `verdict`: a literal `Case { .. }` anywhere else does not compile.
    // That is held by the source, not by the compiler's good will: no file builds one by hand.
    for file in team_sources() {
        let text = code_of(&file);
        let own = file.file_name().is_some_and(|name| name == "verdict.rs");
        assert!(
            own || !text.contains("Case {"),
            "{} builds a Case by hand",
            file.display()
        );
    }
}

/// An implementation of `case` that forgets the flag is a bug the loop sees: nothing is reserved,
/// nothing is asked.
#[tokio::test]
async fn a_case_made_without_the_confidential_flag_is_never_asked() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    let roles = Roles::shipped().unwrap();
    let found = roles.composition(CONFIDENTIAL).unwrap();
    let every: Vec<String> = found
        .models
        .values()
        .flatten()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let catalog = Catalog::new(
        every
            .iter()
            .map(|id| (id.clone(), Some("private".to_string()))),
    );
    let roster = roles
        .roster(CONFIDENTIAL, &Default::default(), &catalog)
        .unwrap();
    let seats: Vec<ledger::SeatRow> = roster
        .seats
        .iter()
        .map(|seat| ledger::SeatRow {
            role: seat.role.clone(),
            model: seat.model.clone(),
        })
        .collect();
    drive::start(
        &pool,
        &price_of,
        &drive::Launch {
            parallel: 0,
            mandate_id: "m1",
            composition: CONFIDENTIAL,
            seats: &seats,
            tree: "/t1",
            brief: "A small Rust project.",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await
    .unwrap();
    let fx = Script::default();
    for model in &every {
        fx.declared
            .lock()
            .unwrap()
            .insert(model.clone(), "private".into());
    }
    *fx.unflagged_cases.lock().unwrap() = true;
    drive::drive(&pool, &fx, "m1").await;
    let drove = answer(&pool, &fx, HANDOFF).await;
    let Drove::Stopped(why) = drove else {
        panic!("not stopped: {drove:?}");
    };
    assert!(why.contains("confidential"), "{why}");
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0);
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.row.status, Status::Failed);
    assert!(
        snapshot.lines.iter().all(|line| line.role != "verdict"),
        "a verdict line was reserved"
    );
}

// --- B11: no call of a model outside the barrier -----------------------------------------------

/// Every non-test source of `code::team`.
fn team_sources() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let is_test = name.ends_with("_tests.rs")
                || name.starts_with("tests")
                || name == "test_support.rs"
                || name == "bench.rs"
                || name == "cuts.rs";
            if name.ends_with(".rs") && !is_test {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/code/team"),
        &mut out,
    );
    out.sort();
    assert!(out.len() > 20, "the sources were not found");
    out
}

/// The file without its comments (a call named in a comment is not a call) and without what
/// follows `#[cfg(test)]` at the top level of a module.
fn code_of(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What calls a model of the team without a session: the council's completions and anything that
/// reaches the chat endpoint by name.
const COMPLETIONS: [&str; 6] = [
    "deliberate::completion",
    "completion_counted(",
    "completion_once(",
    "complete_raw(",
    "chat/completions",
    "chat_completion(",
];

fn body_of_fn<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text
        .find(&format!("async fn {name}("))
        .unwrap_or_else(|| panic!("no fn {name}"));
    let rest = &text[start..];
    // The next function of the impl closes this body.
    let end = rest[10..]
        .find("\n    fn ")
        .into_iter()
        .chain(rest[10..].find("\n    async fn "))
        .min()
        .map_or(rest.len(), |at| at + 10);
    &rest[..end]
}

#[test]
fn no_model_of_the_team_is_called_outside_the_judge_that_holds_the_barrier() {
    // One site is one line, however many of the names it carries.
    let mut sites = Vec::new();
    for file in team_sources() {
        let text = code_of(&file);
        let mut offset = 0;
        for line in text.split('\n') {
            if let Some(call) = COMPLETIONS.iter().find(|call| line.contains(**call)) {
                sites.push((file.clone(), *call, offset, text.clone()));
            }
            offset += line.len() + 1;
        }
    }
    let shown: Vec<String> = sites
        .iter()
        .map(|(file, call, _, _)| format!("{} {call}", file.display()))
        .collect();
    assert_eq!(
        sites.len(),
        1,
        "the only call of a model outside a session is the judge's, and the barrier goes with it: {shown:?}"
    );
    let (file, _, at, text) = &sites[0];
    assert!(file.ends_with("orchestrator/effects.rs"), "{shown:?}");
    let judge = body_of_fn(text, "judge");
    let judge_at = text.find(judge).unwrap();
    assert!(
        (judge_at..judge_at + judge.len()).contains(at),
        "the call is not inside AppEffects::judge"
    );
    // The barrier comes first in the same function, before the call.
    let barrier = judge.find("held_private(").expect("no barrier in judge");
    assert!(barrier < *at - judge_at, "the barrier is after the call");
}

#[test]
fn a_session_seat_is_run_only_after_the_turn_gate_and_the_seats_are_asked_only_by_the_loop() {
    let (mut runs, mut judges) = (Vec::new(), Vec::new());
    for file in team_sources() {
        let text = code_of(&file);
        for (at, _) in text.match_indices("operator.run(") {
            runs.push((file.clone(), at, text.clone()));
        }
        // Where the loop asks the seats of the verdict (the trait's own declaration and its
        // implementations are `fn judge`, not a call).
        for (at, _) in text.match_indices(".judge(") {
            judges.push((file.clone(), at, text.clone()));
        }
    }
    assert_eq!(
        runs.len(),
        1,
        "{:?}",
        runs.iter().map(|r| &r.0).collect::<Vec<_>>()
    );
    let (file, at, text) = &runs[0];
    assert!(file.ends_with("orchestrator/executor.rs"));
    let gate = text.find("held(policy, turn)").expect("no turn gate");
    assert!(gate < *at, "the turn is run before its gate");
    // The one call is written twice: under `cfg(test)` (scoped to the line for the script) and
    // without.
    assert_eq!(
        judges.len(),
        2,
        "{:?}",
        judges.iter().map(|j| &j.0).collect::<Vec<_>>()
    );
    assert!(judges
        .iter()
        .all(|j| j.0.ends_with("orchestrator/drive.rs")));
    let (file, at, text) = &judges[0];
    assert!(file.ends_with("orchestrator/drive.rs"));
    // Before the loop asks, it checked every seat and the case's own flag.
    let check = text
        .find("declared_private(fx.privacy(model)")
        .expect("no seat check");
    let flag = text.find("case.private_only()").expect("no flag check");
    assert!(
        check < *at && flag < *at,
        "the seats are asked before their check"
    );
}
