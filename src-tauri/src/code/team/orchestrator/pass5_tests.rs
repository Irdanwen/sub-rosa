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
    // That is held by the source, not by the compiler's good will: no file builds one by hand,
    // and `verdict.rs` itself writes one only in `Case::new` (audit of 2026-12-04, C2: the file
    // is no longer exempt).
    for file in team_sources() {
        let text = code_of(&file);
        if file.file_name().is_some_and(|name| name == "verdict.rs") {
            continue;
        }
        assert!(
            !text.contains("Case {"),
            "{} builds a Case by hand",
            file.display()
        );
    }
}

/// The text of `verdict.rs` without comments, and without the two bodies that may write the
/// types by hand: `Case::new` and `held_private`.
fn verdict_without_its_constructors() -> (String, String) {
    let whole = code_of(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/code/team/orchestrator/verdict.rs"),
    );
    let cut = |text: &str, head: &str, close: &str| -> String {
        let start = text.find(head).unwrap_or_else(|| panic!("no {head}"));
        let rest = &text[start..];
        // A method ends at its closing brace in column 4, a function at column 0.
        let end = rest.find(close).expect("no end");
        format!("{}{}", &text[..start], &rest[end..])
    };
    let rest = cut(&whole, "pub fn new(system", "\n    }\n");
    let rest = cut(&rest, "pub fn held_private<", "\n}\n");
    (whole, rest)
}

#[test]
fn the_case_and_the_clearance_are_written_by_hand_only_where_they_are_made() {
    let (whole, rest) = verdict_without_its_constructors();
    // No literal of either type, nor a `Self {` (the file's only impls are theirs), outside the
    // constructors. `struct Case {` and `impl Case {` are declarations, not literals.
    for literal in [
        "Case {",
        "Cleared {",
        "Cleared<'_> {",
        "Cleared<'a> {",
        "Self {",
    ] {
        let hand = rest
            .match_indices(literal)
            .filter(|(at, _)| {
                let before = rest[..*at].trim_end();
                !(before.ends_with("struct")
                    || before.ends_with("impl")
                    || before.ends_with("impl<'a>"))
            })
            .count();
        assert_eq!(
            hand, 0,
            "verdict.rs writes `{literal}` outside its constructors"
        );
    }
    assert_eq!(
        whole.matches("Cleared { model }").count(),
        1,
        "one clearance, made once"
    );
    // Neither type can be made, copied or defaulted by a derive or an impl.
    for name in ["Case", "Cleared"] {
        let at = whole
            .find(&format!("pub struct {name}"))
            .unwrap_or_else(|| panic!("no {name}"));
        let attributes = whole[..at]
            .rsplit("\n\n")
            .next()
            .unwrap_or_default()
            .to_string();
        for forbidden in ["Default", "Copy"] {
            assert!(
                !attributes.contains(forbidden),
                "{name} derives {forbidden}"
            );
        }
        for forbidden in [
            format!("impl Default for {name}"),
            format!("impl Clone for {name}"),
            format!("impl Copy for {name}"),
            "impl From<".to_string(),
        ] {
            assert!(!whole.contains(&forbidden), "{forbidden}");
        }
    }
    // The clearance, unlike the case, is not even cloneable: one token, one call.
    let at = whole.find("pub struct Cleared").unwrap();
    assert!(!whole[..at].rsplit("\n\n").next().unwrap().contains("Clone"));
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

// --- C1: the paid call is named nowhere else, in any form -----------------------------------------

/// Every non-test source of the crate.
fn crate_sources() -> Vec<PathBuf> {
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
                || name == "bench.rs";
            if name.ends_with(".rs") && !is_test {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    out.sort();
    assert!(out.len() > 200, "the sources were not found");
    out
}

/// The files that name `word` as an identifier, with how many times, comments left out. An
/// import in braces, an alias, a helper and a macro body all have to write the name.
fn named_in_crate(word: &str) -> Vec<(String, usize)> {
    let pattern = regex::Regex::new(&format!(r"\b{word}\b")).unwrap();
    let mut found = Vec::new();
    for file in crate_sources() {
        let count = pattern.find_iter(&code_of(&file)).count();
        if count > 0 {
            let name = file
                .strip_prefix(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
                .unwrap()
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                // One spelling on every system (Windows writes `\`).
                .join("/");
            found.push((name, count));
        }
    }
    found
}

#[test]
fn the_team_paid_call_is_named_in_two_places_and_nowhere_else_whatever_its_form() {
    // The call needs a `Cleared` (a type only `held_private` makes), so a bypass written by hand
    // does not compile. This test is the second layer: it holds even if someone widens the
    // signature, because the NAME is what an alias, a braced import, a helper outside `team/` or
    // a macro cannot do without.
    assert_eq!(
        named_in_crate("completion_counted"),
        vec![
            ("code/team/orchestrator/effects.rs".to_string(), 1),
            ("council/deliberate.rs".to_string(), 1),
        ]
    );
    // The two plain completions the council's own seats use: the one that counts and the one
    // that sends. Neither may be called from anywhere but `deliberate.rs`.
    assert_eq!(
        named_in_crate("completion_once"),
        vec![("council/deliberate.rs".to_string(), 3)]
    );
    // The same call without the proof is private to `deliberate.rs`: three mentions, its
    // definition and its two uses (`completion` and `completion_counted`).
    assert_eq!(
        named_in_crate("completion_counted_unbarred"),
        vec![("council/deliberate.rs".to_string(), 3)]
    );
}

#[test]
fn the_calls_the_team_may_not_name_are_not_named_in_its_sources() {
    // `completion` (the council's own) is not the team's: the team never imports it.
    for file in team_sources() {
        let text = code_of(&file);
        assert!(
            !text.contains("deliberate::completion(")
                && !text.contains("deliberate::{completion")
                && !text.contains("deliberate::completion;"),
            "{} reaches the plain completion",
            file.display()
        );
    }
}

// --- C3: the app's case carries the work's flag --------------------------------------------------

#[test]
fn the_apps_case_is_made_with_the_flag_of_the_work() {
    let text = code_of(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/code/team/orchestrator/effects.rs"),
    );
    let body = body_of_fn(&text, "case");
    assert_eq!(body.matches("Case::new(").count(), 1, "{body}");
    // The last argument of `Case::new` is the work's own flag, written once, not a constant.
    let call = &body[body.find("Case::new(").unwrap()..];
    let squeezed: String = call.split_whitespace().collect();
    assert!(
        squeezed.contains("evidence.text),work.private_only,))")
            || squeezed.ends_with("work.private_only,))")
            || squeezed.contains("work.private_only,))\n"),
        "AppEffects::case does not pass work.private_only last: {call}"
    );
    assert!(!squeezed.contains("false,))") && !squeezed.contains("true,))"));
}
