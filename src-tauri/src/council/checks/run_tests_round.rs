//! Pass 9 of C7.3/C7.4, apart from `run_tests.rs` (the file-size ratchet):
//! the author answers with a value and the app writes the check (E1, E2);
//! one round per card, held by the store (E3); a precondition the stub of
//! step 0 already meets (B3); a check that does not run on one side (B2).
//! On the real runners, under the jails.

use super::super::answer::Settled;
use super::*;

/// One round: the card adopted, the builder's `code` written, the control
/// with `seat`, then `tamper` (what the test changes before the round: the
/// builder's tree, or the report), the author asked (the round opened in
/// the store first) and its `answer` settled.
pub(super) fn round_with(
    what: &str,
    case: &Case,
    code: &[(String, String)],
    seat: &dyn ObjectionSeat,
    answer: &str,
    tamper: &dyn Fn(&Place, &mut super::super::Report),
) -> (super::super::Report, Settled, Place) {
    let place = place(&tree(&case.tree));
    let task = format!("p9-{}", what.len());
    let batch = match place.adopt_as(case, &case.proposal, &task, false) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{what}: not adopted: {other:?}"),
    };
    write_all(&place, code);
    let mut report = place.control_with(&task, &batch, Some(seat));
    assert!(report.back_to_author, "{what}: no round: {report:?}");
    tamper(&place, &mut report);
    let judged = report.contestation.clone().unwrap();
    let reply =
        super::super::answer::ask(&place.store, &task, &judged, &|| Some(answer.to_string()))
            .unwrap();
    let settled = settle_on(&place, case, &task, &batch, &report, reply.as_deref());
    (report, settled, place)
}

/// The round of `report` settled with `reply`, on the folder as it is now.
pub(super) fn settle_on(
    place: &Place,
    case: &Case,
    task: &str,
    batch: &str,
    report: &super::super::Report,
    reply: Option<&str>,
) -> Settled {
    let jail = place.jail();
    let base = place.base.clone();
    let tree_now = place.timeline.snapshot().unwrap();
    let step_zero = JailStepZero {
        jail: &jail,
        timeline: &place.timeline,
        base_tree: &base,
        interface: &case.interface,
    };
    let card = Card {
        task_id: task,
        kind: case.kind,
        interface: &case.interface,
        author_model: AUTHOR_MODEL,
        builder_model: BUILDER_MODEL,
        returned: true,
    };
    super::super::answer::settle(
        super::super::answer::Round {
            card: &card,
            step_zero: &step_zero,
            control: super::super::exec::Control {
                store: &place.store,
                task,
                batch,
                timeline: &place.timeline,
                base_tree: &base,
                tree: &tree_now,
                jail: &jail,
                project: None,
                seat: None,
            },
            report: report.clone(),
        },
        reply,
    )
}

pub(super) fn untouched(_: &Place, _: &mut super::super::Report) {}

pub(super) fn played(reply: String) -> Played {
    Played(std::sync::Mutex::new(Vec::new()), reply)
}

pub(super) fn rule_of(settled: &Settled) -> Option<&'static str> {
    match settled {
        Settled::Refused(reasons) => reasons.first().map(|reason| reason.rule),
        _ => None,
    }
}

/// Pass 9 (E1, E2): the author answers with a value and the app writes the
/// check: closed on the honest code (the app's check, as its template
/// wrote it, adopted in the batch), the builder caught by that check's
/// assertion. The audit's free code (r3, a module the project lacks; r7,
/// a `TypeError` of the check itself) is no answer; nor a value with
/// another input. A red that is not the assertion's (the builder's module
/// does not even load) is "not run": refused, never a catch.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_author_answers_a_value_and_the_app_writes_the_check() {
    let Some(_one) = measured("pass 9 value") else {
        return;
    };
    let case = round_case();
    let code = |text: &str| vec![("slug.py".to_string(), text.to_string())];
    // Closed: "a-b" by the card; red on the rival, green on the code.
    let (_, settled, place) = round_with(
        "closed",
        &case,
        &code(ROUND_CODE),
        &played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]")),
        &pin("a-b"),
        &untouched,
    );
    let Settled::Closed(closed) = &settled else {
        panic!("{settled:?}");
    };
    assert_eq!(closed.status, super::super::Status::Green, "{closed:?}");
    let loaded = place.store.load(&closed.task, &closed.batch).unwrap();
    let written = loaded
        .files
        .iter()
        .find(|file| file.path == "tests/test_subrosa_round.py")
        .unwrap_or_else(|| panic!("{:?}", loaded.files));
    assert!(
        written.content.starts_with("# Written by Sub Rosa")
            && written.content.contains("from slug import slugify")
            && written.content.contains("[\\\"a_b\\\"]"),
        "{}",
        written.content
    );
    // Caught: the builder keeps underscores; red by the app's assertion.
    let (_, settled, _) = round_with(
        "caught",
        &case,
        &code(ROUND_UNDERSCORE),
        &played(rival_reply(ROUND_CODE, "[\"a_b\"]")),
        &pin("a-b"),
        &untouched,
    );
    assert!(
        matches!(settled, Settled::BuilderWrong(ref red) if red.status == super::super::Status::Red),
        "{settled:?}"
    );
    // The audit's E1 essays, as the author wrote them: code, refused.
    for (what, answer) in [
        (
            "r3 a module the project lacks",
            check_of("import requests_toolbelt\n    assert slugify(\"a_b\") == \"a-b\""),
        ),
        (
            "r7 a TypeError of the check",
            check_of("assert slugify(\"a_b\") == \"a-b\"\n    len(3)"),
        ),
        (
            "a value with another input",
            said(
                &serde_json::json!({"returns": "hello_world", "input": "slugify(\"Hello World\")"}),
            ),
        ),
    ] {
        let (_, settled, _) = round_with(
            what,
            &case,
            &code(ROUND_CODE),
            &played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]")),
            &answer,
            &untouched,
        );
        assert!(
            matches!(rule_of(&settled), Some("answer_is_code" | "unreadable")),
            "{what}: {settled:?}"
        );
    }
    // E1: the builder's module no longer loads when the round runs: the
    // app's check is red, but not by its assertion. Not run, refused.
    let (_, settled, _) = round_with(
        "not loaded",
        &case,
        &code(ROUND_CODE),
        &played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]")),
        &pin("a-b"),
        &|place, _| {
            write_all(
                place,
                &[("slug.py".to_string(), "def slugify(text:\n".to_string())],
            );
        },
    );
    assert!(
        matches!(settled, Settled::Refused(ref reasons) if reasons[0].rule == "pins_nothing" && reasons[0].detail.contains("does not run on the builder's code")),
        "{settled:?}"
    );
}

/// Pass 9 (E2, B3): a precondition written in prose ("never an empty
/// string"). The author may say E raises only an exception the card's
/// text names: a `ValueError` the card never writes is refused, never
/// run. The right value, `""`, is what the stub of step 0 already gives:
/// the app's check is held only to run there, and the hole is closed.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_precondition_is_read_by_the_cards_words() {
    let Some(_one) = measured("pass 9 precondition") else {
        return;
    };
    let mut case = round_case();
    case.interface = format!(
        "{} The caller never passes an empty string: what slugify gives on an empty string is not this card's concern.",
        case.interface
    );
    let rival_empty = "import re\n\n\ndef slugify(text):\n    if text == \"\":\n        return \"x\"\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n";
    let code = vec![("slug.py".to_string(), ROUND_CODE.to_string())];
    let (_, settled, _) = round_with(
        "a ValueError",
        &case,
        &code,
        &played(rival_reply(rival_empty, "[\"\"]")),
        &said(&serde_json::json!({"raises": "ValueError"})),
        &untouched,
    );
    assert_eq!(rule_of(&settled), Some("raises_unnamed"), "{settled:?}");
    let (_, settled, _) = round_with(
        "the empty result",
        &case,
        &code,
        &played(rival_reply(rival_empty, "[\"\"]")),
        &pin(""),
        &untouched,
    );
    assert!(
        matches!(settled, Settled::Closed(ref closed) if closed.status == super::super::Status::Green),
        "{settled:?}"
    );
}

/// Pass 9 (B2): the app's check does not run on the rival (its module
/// does not load there): refused at the separation, before anything is
/// adopted, even with the builder's code red by the assertion.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_check_that_does_not_run_on_one_side_settles_nothing() {
    let Some(_one) = measured("pass 9 one side") else {
        return;
    };
    let case = round_case();
    let (_, settled, place) = round_with(
        "rival not loaded",
        &case,
        &[("slug.py".to_string(), ROUND_UNDERSCORE.to_string())],
        &played(rival_reply(ROUND_CODE, "[\"a_b\"]")),
        &pin("a-b"),
        &|_, report| {
            let judged = report.contestation.as_mut().unwrap();
            judged.proposal.as_mut().unwrap().content = "def slugify(text:\n".into();
        },
    );
    assert!(
        matches!(settled, Settled::Refused(ref reasons) if reasons[0].rule == "pins_nothing" && reasons[0].detail.contains("does not run on the rival")),
        "{settled:?}"
    );
    let task = format!("p9-{}", "rival not loaded".len());
    assert_eq!(place.store.batches(&task).len(), 1, "a batch adopted");
}

/// Pass 9 (E3): one round per card, held by the store. The audit's essay:
/// a first round, then the same batch controlled again, the card replayed
/// after a restart, the same report settled twice. Pass 8 adopted four
/// answers on one card; one now, every other case counted and said.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn one_round_per_card_is_held_by_the_store() {
    let Some(_one) = measured("pass 9 one round") else {
        return;
    };
    let case = round_case();
    let place = place(&tree(&case.tree));
    let task = "once";
    let batch = match place.adopt_as(&case, &case.proposal, task, false) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{other:?}"),
    };
    write_all(&place, &[("slug.py".into(), ROUND_CODE.into())]);
    let seat = played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]"));
    let first = place.control_with(task, &batch, Some(&seat));
    assert!(first.back_to_author && !first.round_taken, "{first:?}");
    let judged = first.contestation.clone().unwrap();
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let author = || {
        asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(pin("a-b"))
    };
    let reply = super::super::answer::ask(&place.store, task, &judged, &author).unwrap();
    let mut adopted = 0;
    let one = settle_on(&place, &case, task, &batch, &first, reply.as_deref());
    if matches!(one, Settled::Closed(_)) {
        adopted += 1;
    }
    assert!(matches!(one, Settled::Closed(_)), "{one:?}");
    // The same batch controlled again: a contestation, no round.
    let again = place.control_with(task, &batch, Some(&seat));
    assert!(
        again
            .contestation
            .as_ref()
            .is_some_and(|judged| judged.proved),
        "{again:?}"
    );
    assert!(!again.back_to_author && again.round_taken, "{again:?}");
    assert!(super::super::answer::ask(&place.store, task, &judged, &author).is_err());
    // The same report settled twice: refused, nothing adopted.
    for report in [&first, &again] {
        let settled = settle_on(&place, &case, task, &batch, report, Some(&pin("a-b")));
        if matches!(settled, Settled::Closed(_)) {
            adopted += 1;
        }
        assert_eq!(rule_of(&settled), Some("round_taken"), "{settled:?}");
    }
    // A restart: the store opened again on the same data.
    let restarted = Store::open(&place.data, &place.folder).unwrap();
    assert!(restarted.round_opened(task));
    let tree_now = place.timeline.snapshot().unwrap();
    let jail = place.jail();
    let after = super::super::exec::control(&super::super::exec::Control {
        store: &restarted,
        task,
        batch: &batch,
        timeline: &place.timeline,
        base_tree: &place.base,
        tree: &tree_now,
        jail: &jail,
        project: None,
        seat: Some(&seat),
    });
    assert!(!after.back_to_author && after.round_taken, "{after:?}");
    assert_eq!(adopted, 1, "answers adopted on one card");
    assert_eq!(
        asked.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the author asked"
    );
    let counted = restarted.rounds_refused(task);
    assert_eq!(counted.get("contested again"), Some(&2), "{counted:?}");
    assert_eq!(counted.get("opened"), Some(&1), "{counted:?}");
    assert_eq!(counted.get("settled"), Some(&2), "{counted:?}");
}

/// Pass 9 (B4, the rest of the audit's D6): neither side lists the run's
/// folder (its names: the tree, the checks, the jails' profiles), and the
/// runner reads neither profile. Each side still reads its own.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn neither_side_lists_the_run_folder() {
    let Some(_one) = measured("pass 9 run folder") else {
        return;
    };
    let mut files = tree("py_real");
    files[0].1.push_str("\n\ndef lists(path):\n    import os\n    try:\n        return \"listed: \" + \",\".join(sorted(os.listdir(path)))\n    except OSError as error:\n        return type(error).__name__\n");
    let probe = place_of(&files);
    let check = "import os\n\nfrom slug import lists\n\n\ndef runner(what, path):\n    try:\n        if what == \"list\":\n            os.listdir(path)\n        else:\n            open(path).read()\n        return \"done\"\n    except OSError as error:\n        return type(error).__name__\n\n\ndef test_the_project_does_not_list_the_run():\n    assert lists(\"..\") == \"PermissionError\"\n\n\ndef test_the_project_lists_its_own():\n    assert lists(\".\").startswith(\"listed: \")\n\n\ndef test_the_runner_does_not_list_the_run():\n    assert runner(\"list\", \"..\") == \"PermissionError\"\n\n\ndef test_the_runner_reads_no_profile():\n    assert runner(\"read\", \"../project.sb\") == \"PermissionError\"\n    assert runner(\"read\", \"../jail.sb\") == \"PermissionError\"\n\n\ndef test_the_runner_lists_its_own():\n    assert runner(\"list\", \".\") == \"done\"\n";
    let runs = probe.run_for(
        Ecosystem::Pytest,
        "tests/test_run_folder.py",
        check,
        "slugify(text), lists(path), in slug.py.",
    );
    let tests = runs[0]
        .tests
        .clone()
        .unwrap_or_else(|| panic!("{}", runs[0].tail));
    assert_eq!(tests.len(), 5, "{tests:?}");
    for test in &tests {
        assert_eq!(
            test.status,
            super::super::outcome::TestStatus::Passed,
            "{tests:?} {}",
            runs[0].tail
        );
    }
}
