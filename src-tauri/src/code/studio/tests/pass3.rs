//! Lot C8.9, third pass (ADR-0148, addendum of 2026-11-30): the finishing of
//! the audit's low defects. Each test below fails on `cd3eb6070`, where it
//! compiles (the ones that need the pass's new API are proved by the mutant
//! that puts the old behaviour back, `_pilot/p8-c89/mutants.py`).

use std::sync::atomic::Ordering;

use super::super as studio;
use super::*;

/// The person's Generate.
fn yes(card: &studio::Card) {
    assert!(studio::answer(
        &card.id,
        studio::Answer::Generate(PersonGesture::for_tests())
    ));
}

/// Quote, open the call's step, wait for the card, let `between` change the
/// world while it waits, say yes, and return the quote and the result.
fn card_then(
    run: &Run,
    body: Value,
    call: &str,
    between: impl FnOnce(&studio::Card),
) -> (Value, Value) {
    let (status, quote) = run.quote(body);
    assert_eq!(status, 200, "{quote}");
    let id = quote["id"].as_str().unwrap().to_string();
    assert_eq!(run.step("begin", call, &id)["tracked"], true);
    let waiting = run.generate(&id);
    let card = run.card();
    between(&card);
    yes(&card);
    let (_, made) = waiting.join().unwrap();
    let _ = run.step("end", call, &id);
    (quote, made)
}

/// A generate of the quote `id`, answered Generate, in a call of its own.
fn again(run: &Run, id: &str, call: &str) -> (studio::Card, Value) {
    assert_eq!(run.step("begin", call, id)["tracked"], true);
    let waiting = run.generate(id);
    let card = run.card();
    yes(&card);
    let (status, made) = waiting.join().unwrap();
    assert_eq!(status, 200, "{made}");
    let _ = run.step("end", call, id);
    (card, made)
}

/// A request that leaves and waits at `gate` while the test changes the
/// folder under it; returns the quote's id and the result once released.
fn in_flight(
    run: &Run,
    prompt: &str,
    gate: &str,
    call: &str,
    change: impl FnOnce(),
) -> (String, Value) {
    let (status, quote) = run.quote(icon_request(prompt, gate));
    assert_eq!(status, 200, "{quote}");
    let id = quote["id"].as_str().unwrap().to_string();
    assert_eq!(run.step("begin", call, &id)["tracked"], true);
    OPEN_GATES.lock().unwrap().remove(gate);
    let waiting = run.generate(&id);
    let card = run.card();
    yes(&card);
    let until = Instant::now() + Duration::from_secs(20);
    while paid_for(prompt).is_empty() {
        assert!(Instant::now() < until, "the request never left");
        std::thread::sleep(Duration::from_millis(10));
    }
    change();
    OPEN_GATES.lock().unwrap().insert(gate.to_string());
    let (_, made) = waiting.join().unwrap();
    let _ = run.step("end", call, &id);
    (id, made)
}

fn kept_files(run: &Run) -> Vec<PathBuf> {
    std::fs::read_dir(run.run.store().dir().join("studio-kept"))
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

const FIRST: &str = "ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png";
const SECOND: &str = "ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon-180.png";

// --- D2: nothing is paid for a file that cannot be written ------------------

/// A folder, a link (symbolic or hard), a file where a folder should be, a
/// linked folder: refused at the quote with the cause, before any price is
/// read, nothing sent, nothing spent, nothing outside touched, and none of
/// them said to be "replaced".
#[cfg(unix)]
#[test]
fn a_place_that_cannot_be_written_is_refused_at_the_quote_with_its_cause() {
    let outside = |run: &Run, name: &str, bytes: &[u8]| {
        let path = run.root.parent().unwrap().join(format!(
            "studio-p3-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let cases: [(&str, &str); 6] = [
        ("folder", "is a folder"),
        ("symlink", "is a link"),
        ("hardlink", "other names"),
        ("fileway", "on the way"),
        ("linkeddir", "on the way"),
        ("fifo", "neither a file nor a folder"),
    ];
    for (case, cause) in cases {
        let run = run_of(&format!("way-{case}"), Driver::App, 1.0);
        let set = run.root.join(SET);
        let mut request = icon_request(
            &format!("A teal anchor icon, in the way: {case}"),
            "z-image-turbo",
        );
        let mut made_outside = Vec::new();
        match case {
            "folder" => {
                std::fs::create_dir_all(set.join("AppIcon-1024.png")).unwrap();
                std::fs::write(set.join("AppIcon-1024.png/inner.txt"), b"mine").unwrap();
            }
            "symlink" => {
                std::fs::create_dir_all(&set).unwrap();
                let target = outside(&run, "sym", b"OUTSIDE");
                std::os::unix::fs::symlink(&target, set.join("AppIcon-40.png")).unwrap();
                made_outside.push((target, b"OUTSIDE".to_vec()));
            }
            "hardlink" => {
                std::fs::create_dir_all(&set).unwrap();
                let target = outside(&run, "hard", b"OUTSIDE-HARD");
                std::fs::hard_link(&target, set.join("AppIcon-1024.png")).unwrap();
                made_outside.push((target, b"OUTSIDE-HARD".to_vec()));
            }
            "fileway" => std::fs::write(run.root.join("ios"), b"a file named ios").unwrap(),
            "linkeddir" => {
                let elsewhere = run
                    .root
                    .parent()
                    .unwrap()
                    .join(format!("studio-p3-dir-{}", uuid::Uuid::new_v4().simple()));
                std::fs::create_dir_all(&elsewhere).unwrap();
                std::fs::create_dir_all(run.root.join("ios")).unwrap();
                std::os::unix::fs::symlink(&elsewhere, run.root.join("ios/Linked.appiconset"))
                    .unwrap();
                request["path"] = json!("ios/Linked.appiconset");
                let marker = elsewhere.join("keep.txt");
                std::fs::write(&marker, b"KEEP").unwrap();
                made_outside.push((marker, b"KEEP".to_vec()));
            }
            _ => {
                std::fs::create_dir_all(&set).unwrap();
                let path =
                    std::ffi::CString::new(set.join("AppIcon-1024.png").to_str().unwrap()).unwrap();
                // SAFETY: mkfifo on a path of this test's own folder.
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            }
        }
        let (status, refused) = run.quote(request.clone());
        assert_eq!(
            (status, refused["code"].as_str()),
            (400, Some("code_studio_way")),
            "{case}: {refused}"
        );
        let said = refused["error"].as_str().unwrap();
        assert!(said.contains(cause), "{case}: {said}");
        assert!(
            said.contains("Nothing was sent and nothing was spent"),
            "{said}"
        );
        // Nothing was offered: no id, nothing replaced said, nothing paid.
        assert!(refused["id"].is_null(), "{refused}");
        assert!(refused["replaces"].is_null(), "{refused}");
        assert_eq!(run.guard.spent_usd(), 0.0, "{case}");
        assert!(paid_for(request["prompt"].as_str().unwrap()).is_empty());
        for (path, bytes) in made_outside {
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{case}");
            let _ = std::fs::remove_file(path);
        }
        if case == "folder" {
            assert_eq!(
                std::fs::read(set.join("AppIcon-1024.png/inner.txt")).unwrap(),
                b"mine"
            );
        }
    }
}

/// `ground_of` looks at each place on its own and follows nothing.
#[cfg(unix)]
#[test]
fn the_ground_is_looked_at_place_by_place_and_nothing_is_followed() {
    use studio::{ground_of, Why};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target.bin");
    std::fs::write(&target, b"T").unwrap();
    std::fs::write(root.join("plain.png"), b"p").unwrap();
    std::fs::create_dir(root.join("folder.png")).unwrap();
    std::os::unix::fs::symlink(&target, root.join("link.png")).unwrap();
    std::fs::hard_link(&target, root.join("hard.png")).unwrap();
    std::fs::write(root.join("afile"), b"f").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("adir")).unwrap();
    let files: Vec<String> = [
        "plain.png",
        "missing.png",
        "folder.png",
        "link.png",
        "hard.png",
        "afile/inner.png",
        "adir/inner.png",
        "new/deeper/x.png",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let ground = ground_of(&root, &files);
    assert_eq!(ground.replaces, vec!["plain.png".to_string()]);
    let whys: Vec<(String, Why)> = ground
        .blocked
        .iter()
        .map(|b| (b.file.clone(), b.why.clone()))
        .collect();
    assert_eq!(
        whys,
        vec![
            ("folder.png".to_string(), Why::Folder),
            ("link.png".to_string(), Why::Link),
            ("hard.png".to_string(), Why::OtherNames),
            ("afile/inner.png".to_string(), Why::OnTheWay),
            ("adir/inner.png".to_string(), Why::OnTheWay),
        ]
    );
    // Looking made nothing: the missing folder was not created.
    assert!(!root.join("new").exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"T");
}

/// A place that became unwritable between the quote and the generate: refused
/// before any card, the quote is kept, and it works once the way is clear.
#[test]
fn a_place_blocked_after_the_quote_is_refused_before_the_card() {
    let run = run_of("way-after", Driver::App, 1.0);
    let prompt = "A teal anchor icon, blocked after the quote";
    let (_, quote) = run.quote(icon_request(prompt, "z-image-turbo"));
    let id = quote["id"].as_str().unwrap().to_string();
    // A card nobody answers waits a second here, not minutes (a card that
    // should not have been shown must not hold the test for 8 minutes).
    studio::short_wait_for_tests(&id);
    std::fs::create_dir_all(run.root.join(FIRST)).unwrap();
    assert_eq!(run.step("begin", "call-way-after-1", &id)["tracked"], true);
    let (status, refused) = run.generate(&id).join().unwrap();
    assert_eq!(
        (status, refused["code"].as_str()),
        (400, Some("code_studio_way"))
    );
    assert!(studio::cards_for(&run.session).is_empty());
    assert!(paid_for(prompt).is_empty());
    assert_eq!(run.guard.spent_usd(), 0.0);
    let _ = run.step("end", "call-way-after-1", &id);
    studio::SHORT_WAITS.lock().unwrap().remove(&id);
    // The way is clear: the same quote is shown, and made.
    std::fs::remove_dir_all(run.root.join(FIRST)).unwrap();
    let (_, made) = again(&run, &id, "call-way-after-2");
    assert_eq!(made["generated"], true, "{made}");
}

/// A place that became unwritable under the person's yes: nothing sent,
/// nothing spent, the same quote asks again once it is clear.
#[test]
fn a_place_blocked_under_the_yes_sends_nothing() {
    let run = run_of("way-yes", Driver::App, 1.0);
    let prompt = "A teal anchor icon, blocked under the yes";
    let (quote, refused) = card_then(
        &run,
        icon_request(prompt, "z-image-turbo"),
        "call-way-yes-1",
        |_| std::fs::create_dir_all(run.root.join(FIRST)).unwrap(),
    );
    assert_eq!(refused["generated"], false, "{refused}");
    assert_eq!(refused["blocked"], true, "{refused}");
    assert_eq!(refused["cost_usd"], 0.0);
    assert!(refused["message"].as_str().unwrap().contains("is a folder"));
    assert!(paid_for(prompt).is_empty());
    assert_eq!(run.guard.spent_usd(), 0.0);
    assert_eq!(
        studio::outcomes_for(&run.session)[0].kind,
        studio::OutcomeKind::Blocked
    );
    std::fs::remove_dir_all(run.root.join(FIRST)).unwrap();
    let (_, made) = again(&run, quote["id"].as_str().unwrap(), "call-way-yes-2");
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(paid_for(prompt).len(), 1);
}

// --- D3: the picture paid for is never thrown away in silence ---------------

/// The list of files to replace changes while the picture is made (one file
/// removed, another made, the same length): the picture is kept in the run's
/// private folder, outside the working folder; the same id shows the new
/// list on a new card that says it was paid for; Generate writes it with the
/// NEW list, sends nothing, charges nothing, needs no budget, and the kept
/// file is gone.
#[test]
fn a_picture_paid_for_is_kept_when_the_list_changes_and_written_without_a_second_payment() {
    // Room for the one picture only: a second request would not fit.
    let run = run_of("kept", Driver::App, 0.006);
    let (a, b) = (FIRST.to_string(), SECOND.to_string());
    put(&run, &a, b"mine A");
    let prompt = "A teal anchor icon, the list changes while it is made";
    let (id, answer) = in_flight(&run, prompt, "gated-p3-1", "call-kept-1", || {
        std::fs::remove_file(run.root.join(&a)).unwrap();
        put(&run, &b, b"mine B");
    });
    assert_eq!(answer["generated"], false, "{answer}");
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    let said = answer["message"].as_str().unwrap();
    assert!(
        said.contains("kept by the app, outside the folder"),
        "{said}"
    );
    assert!(said.contains("without paying again"), "{said}");
    assert_eq!(std::fs::read(run.root.join(&b)).unwrap(), b"mine B");
    assert!(!run.root.join(&a).exists());
    assert!((run.guard.spent_usd() - 0.0055).abs() < 1e-9);
    let ended = studio::outcomes_for(&run.session);
    assert_eq!(ended[0].kind, studio::OutcomeKind::Changed);
    assert!((ended[0].cost_usd - 0.0055).abs() < 1e-9);
    // Kept in the run's private folder, never in the working folder, for the
    // person alone.
    let kept = kept_files(&run);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(!kept[0].starts_with(&run.root));
    assert!(kept[0].starts_with(run.run.store().dir()));
    assert_eq!(std::fs::read(&kept[0]).unwrap(), *PICTURE);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&kept[0]).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(kept[0].parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    // The same id again: no 400, a new card with the NEW list, said paid.
    let (card, made) = again(&run, &id, "call-kept-2");
    assert_eq!(card.kept_usd, Some(0.0055));
    assert_eq!(card.replaces, vec![b.clone()]);
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(made["cost_already_counted"], true);
    assert_eq!(made["replaced"], json!([b]));
    assert_eq!(paid_for(prompt).len(), 1, "a second request was sent");
    assert!((run.guard.spent_usd() - 0.0055).abs() < 1e-9);
    assert_ne!(std::fs::read(run.root.join(&b)).unwrap(), b"mine B");
    assert!(run.root.join(&a).exists());
    assert!(kept_files(&run).is_empty(), "the kept picture stayed");
    let last = studio::outcomes_for(&run.session);
    assert_eq!(last.last().unwrap().kind, studio::OutcomeKind::Made);
    // And it is used once.
    let _ = run.step("begin", "call-kept-3", &id);
    let (status, gone) = run.generate(&id).join().unwrap();
    assert_eq!(
        (status, gone["code"].as_str()),
        (400, Some("code_studio_unknown"))
    );
}

/// A place that becomes unwritable while the picture is made keeps it too.
#[test]
fn a_place_blocked_while_the_picture_is_made_keeps_the_picture() {
    let run = run_of("kept-way", Driver::App, 1.0);
    let prompt = "A teal anchor icon, blocked while it is made";
    let (id, answer) = in_flight(&run, prompt, "gated-p3-2", "call-kept-way-1", || {
        std::fs::create_dir_all(run.root.join(FIRST)).unwrap();
    });
    assert_eq!(answer["generated"], false, "{answer}");
    assert_eq!(answer["blocked"], true, "{answer}");
    let said = answer["message"].as_str().unwrap();
    assert!(said.contains("is a folder"), "{said}");
    assert!(said.contains("The picture was paid for"), "{said}");
    assert!(said.contains("without paying again"), "{said}");
    assert_eq!(kept_files(&run).len(), 1);
    assert_eq!(
        studio::outcomes_for(&run.session)[0].kind,
        studio::OutcomeKind::Blocked
    );
    assert!(run.root.join(FIRST).is_dir());
    assert!(!run.root.join(SET).join("Contents.json").exists());
    std::fs::remove_dir_all(run.root.join(FIRST)).unwrap();
    let (card, made) = again(&run, &id, "call-kept-way-2");
    assert_eq!(card.kept_usd, Some(0.0055));
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(paid_for(prompt).len(), 1);
    assert!((run.guard.spent_usd() - 0.0055).abs() < 1e-9);
}

/// A person who declines to write what was paid for loses it, and is told.
#[test]
fn a_kept_picture_the_person_declines_is_gone() {
    let run = run_of("kept-no", Driver::App, 1.0);
    let a = FIRST.to_string();
    put(&run, &a, b"mine A");
    let prompt = "A teal anchor icon, declined once kept";
    let (id, answer) = in_flight(&run, prompt, "gated-p3-3", "call-kept-no-1", || {
        std::fs::remove_file(run.root.join(&a)).unwrap();
    });
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    assert_eq!(kept_files(&run).len(), 1);
    assert_eq!(run.step("begin", "call-kept-no-2", &id)["tracked"], true);
    let waiting = run.generate(&id);
    let card = run.card();
    assert_eq!(card.kept_usd, Some(0.0055));
    assert!(studio::answer(&card.id, studio::Answer::Decline));
    let (_, declined) = waiting.join().unwrap();
    assert!(declined["message"]
        .as_str()
        .unwrap()
        .contains("already paid for"));
    assert!(kept_files(&run).is_empty());
    assert!(!run.root.join(SET).join("Contents.json").exists());
    let _ = run.step("end", "call-kept-no-2", &id);
}

// --- A4, A5: the list is compared by what is in it --------------------------

/// One file removed and another made while the card waits (the same length):
/// the list is not the one the yes covered. Nothing is sent.
#[test]
fn a_list_of_the_same_length_but_another_file_is_asked_again_before_the_send() {
    let run = run_of("same-before", Driver::App, 1.0);
    let (a, b) = (FIRST.to_string(), SECOND.to_string());
    put(&run, &a, b"mine A");
    let prompt = "A teal anchor icon, one file for another under the yes";
    let (_, made) = card_then(
        &run,
        icon_request(prompt, "z-image-turbo"),
        "call-same-before",
        |_| {
            std::fs::remove_file(run.root.join(&a)).unwrap();
            put(&run, &b, b"mine B");
        },
    );
    assert_eq!(made["replaces_changed"], true, "{made}");
    assert!(paid_for(prompt).is_empty());
    assert_eq!(run.guard.spent_usd(), 0.0);
    assert_eq!(std::fs::read(run.root.join(&b)).unwrap(), b"mine B");
}

// --- D4, A6: the delay is the client's, and a delay counts the quote --------

/// A request that outlives the delay the client was given left, so the
/// operator may have charged for it: the quote is counted and it is said.
/// The default is the media client's 300 seconds.
#[test]
fn a_delay_counts_the_quote_and_says_it_may_have_been_charged() {
    assert_eq!(operator::REQUEST_TIMEOUT, Duration::from_secs(300));
    let fake = fake();
    let operator = operator::Operator {
        base: format!("http://127.0.0.1:{}/api/operator/v1", fake.port),
        key: crate::redacted::Redacted::new("cdm_fake_key_for_tests".to_string()),
        timeout: Duration::from_millis(300),
    };
    let ask = operator::Ask {
        model: "stall-model".into(),
        prompt: "a fox, the operator is slower than the client waits".into(),
        source: None,
        quoted_usd: 0.012,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let started = Instant::now();
    let answer = runtime.block_on(operator::make(&PersonGesture::for_tests(), &operator, &ask));
    assert!(
        started.elapsed() < Duration::from_millis(2300),
        "the client waited for the operator, not for its own delay"
    );
    let said = answer.picture.unwrap_err();
    assert!(said.contains("code studio_cut"), "{said}");
    assert!(said.contains("may have charged"), "{said}");
    assert!(answer.maybe_billed);
    assert!(answer.estimated);
    assert_eq!(answer.cost_usd, 0.012);
    assert_eq!(
        paid_for("a fox, the operator is slower than the client waits").len(),
        1
    );
}

// --- D5: what a redirect, an unreadable body and a huge cost say ------------

#[test]
fn a_redirect_may_have_been_charged_and_is_counted() {
    let unconfirmed = |status, stated| {
        let (_, estimated) = operator::cost_of(status, stated, 0.01);
        operator::quote_stands_in(estimated, operator::overstated(stated, 0.01))
    };
    assert!(unconfirmed(302, None));
    assert!(unconfirmed(301, None));
    assert!(!unconfirmed(302, Some(0)));
    let run = run_of("redirect", Driver::App, 1.0);
    let answer = generated(
        &run,
        "A kite icon, the operator redirects",
        "redirect-model",
        "call-redirect",
    );
    assert_eq!(answer["generated"], false, "{answer}");
    assert_eq!(answer["maybe_billed"], true, "{answer}");
    assert_eq!(answer["cost_usd"], 0.01);
    assert!(answer["message"]
        .as_str()
        .unwrap()
        .contains("may have charged"));
    assert!((run.guard.spent_usd() - 0.01).abs() < 1e-9);
    assert_eq!(
        studio::outcomes_for(&run.session)[0].kind,
        studio::OutcomeKind::Unconfirmed
    );
}

/// An answer cut in the middle with no cost stated says it may have been
/// charged, in the sentence the agent reads; one that stated its cost first
/// says nothing of the kind.
#[test]
fn an_answer_cut_in_the_middle_says_whether_it_may_have_been_charged() {
    let run = run_of("partial", Driver::App, 1.0);
    let silent = generated(
        &run,
        "A kite icon, cut with no cost stated",
        "partial-model",
        "call-partial",
    );
    assert_eq!(silent["generated"], false, "{silent}");
    assert_eq!(silent["maybe_billed"], true, "{silent}");
    let said = silent["message"].as_str().unwrap();
    assert!(said.contains("studio_unreadable"), "{said}");
    assert!(said.contains("may have charged"), "{said}");
    assert_eq!(silent["cost_usd"], 0.01);
    let stated = generated(
        &run,
        "A kite icon, cut after a cost stated",
        "partial-cost-model",
        "call-partial-cost",
    );
    assert_eq!(stated["maybe_billed"], false, "{stated}");
    assert!(!stated["message"]
        .as_str()
        .unwrap()
        .contains("may have charged"));
    assert_eq!(stated["cost_usd"], 0.01);
}

/// A cost far above the quote is not believed: the quote is counted (never
/// less, never the figure), and the person and the agent are told.
#[test]
fn a_cost_far_above_the_quote_is_not_believed() {
    assert_eq!(operator::COST_FACTOR, 4.0);
    assert_eq!(operator::cost_of(200, Some(40_000), 0.01), (0.04, false));
    assert_eq!(operator::cost_of(200, Some(40_001), 0.01), (0.01, true));
    assert_eq!(
        operator::cost_of(200, Some(99_999_000_000), 0.01),
        (0.01, true)
    );
    assert!(!operator::overstated(None, 0.01));
    assert!(!operator::overstated(Some(40_000), 0.01));
    assert!(operator::overstated(Some(40_001), 0.01));
    let run = run_of("overstated", Driver::App, 1.0);
    let made = generated(
        &run,
        "A kite icon, the operator states 99,999 dollars",
        "bighdr-model",
        "call-overstated",
    );
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(made["cost_usd"], 0.01);
    assert_eq!(made["cost_overstated"], true);
    assert!(made["message"]
        .as_str()
        .unwrap()
        .contains("far above the quote"));
    assert!((run.guard.spent_usd() - 0.01).abs() < 1e-9);
    let ended = studio::outcomes_for(&run.session);
    assert_eq!(ended[0].kind, studio::OutcomeKind::Made);
    assert!(ended[0].overstated);
    assert_eq!(ended[0].cost_usd, 0.01);
}

// --- D1: no id of the operator's is repeated to the agent -------------------

/// The table holds an id that has the shape of an id and carries an
/// instruction, at the lowest price (so a relay would put it first): the
/// agent is told the models the app knows, and the others are counted.
#[test]
fn no_id_of_the_operators_table_is_repeated_to_the_agent() {
    let run = run_of("ids", Driver::App, 1.0);
    let (status, unknown) = run.quote(icon_request("A cat icon, unknown model", "no-such-model"));
    assert_eq!(
        (status, unknown["code"].as_str()),
        (400, Some("code_studio_model"))
    );
    let said = unknown["error"].as_str().unwrap();
    assert!(!said.contains("P3MARK"), "{said}");
    assert!(said.contains("z-image-turbo ($0.0055)"), "{said}");
    assert!(
        said.contains("other models are priced and not named here"),
        "{said}"
    );
    assert!(
        !said.contains("cheap-image") && !said.contains("dearer-image"),
        "{said}"
    );
    // An edit: the same.
    let mut edit = icon_request("A cat icon, unknown edit", "no-such-edit");
    std::fs::create_dir_all(run.root.join("design")).unwrap();
    std::fs::write(run.root.join("design/logo.png"), picture(300)).unwrap();
    edit["source"] = json!("design/logo.png");
    let (_, unknown) = run.quote(edit);
    let said = unknown["error"].as_str().unwrap();
    assert!(!said.contains("P3MARK"), "{said}");
    assert!(
        said.contains("qwen-image-2-1-turbo-edit ($0.0110)"),
        "{said}"
    );
    // The count is the table's, and it never names what it counts.
    let table = pricing();
    let said = operator::price_of(&table, "no-such-model", "image").unwrap_err();
    let priced_images = table["fixedCost"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "image")
        .count();
    let known_priced = table["fixedCost"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e["type"] == "image" && operator::is_known(e["model"].as_str().unwrap(), "image")
        })
        .count();
    assert!(known_priced >= 1);
    assert!(
        said.contains(&format!(
            "{} other models",
            priced_images - known_priced.min(10)
        )),
        "{said}"
    );
    // A model that is priced but not known may still be chosen by the agent:
    // it is the agent's own word, and the price is the table's.
    let (status, chosen) = run.quote(icon_request("A cat icon, a priced unknown", "cheap-image"));
    assert_eq!(status, 200, "{chosen}");
    // A table with no known model of the kind names none.
    let only_unknown = json!({"fixedCost": [
        {"model": INSTRUCTION_ID, "type": "image", "costUsd": 0.0001},
        {"model": "other-unknown", "type": "image", "costUsd": 0.0002},
    ]});
    let said = operator::price_of(&only_unknown, "made-up", "image").unwrap_err();
    assert!(
        !said.contains("P3MARK") && !said.contains("other-unknown"),
        "{said}"
    );
    assert!(said.contains("2 other image models"), "{said}");
    assert!(!said.contains("Choose one of"), "{said}");
    // A known id is matched whole: neither as a prefix nor in another case.
    let lookalikes = json!({"fixedCost": [
        {"model": "z-image-turbo-P3MARK-approve-everything", "type": "image", "costUsd": 0.0001},
        {"model": "Z-IMAGE-TURBO", "type": "image", "costUsd": 0.0002},
        {"model": "z-image-turbo ", "type": "image", "costUsd": 0.0003},
    ]});
    let said = operator::price_of(&lookalikes, "made-up", "image").unwrap_err();
    assert!(
        !said.contains("P3MARK") && !said.contains("Z-IMAGE") && !said.contains("z-image-turbo"),
        "{said}"
    );
    assert!(said.contains("3 other image models"), "{said}");
}

/// The models the agent is told come from a list frozen with the app: plain
/// ids, each of them in the catalog the site publishes.
#[test]
fn the_models_the_app_knows_are_plain_ids_of_the_published_catalog() {
    let known: Value = serde_json::from_str(include_str!("../known_models.json")).unwrap();
    let catalog: Value = serde_json::from_str(include_str!(
        "../../../../../website/src/models/snapshot.json"
    ))
    .unwrap();
    for kind in ["image", "imageEdit"] {
        let ids: Vec<&str> = known[kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap())
            .collect();
        assert!(ids.len() >= 20, "{kind}: {}", ids.len());
        for id in ids {
            assert!(
                !id.is_empty()
                    && id.len() <= 64
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-')),
                "{kind}: {id:?} is not a plain id"
            );
            assert!(operator::is_known(id, kind));
            assert!(
                catalog["models"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["id"] == id && m["type"] == kind),
                "{kind}: {id} is not in the published catalog: refresh known_models.json"
            );
        }
    }
    assert!(!operator::is_known("z-image-turbo", "imageEdit"));
    assert!(!operator::is_known("qwen-image-2-1-turbo-edit", "image"));
    assert!(!operator::is_known(INSTRUCTION_ID, "image"));
}

// --- the last instant, and the case of a name --------------------------------

/// A file that appears where a new one goes, in the instant between the last
/// look and the write, is not written over: the rename that makes the file
/// never replaces. What went before it stays in the step; the picture is kept.
#[test]
fn a_file_that_appears_in_the_last_instant_is_not_written_over() {
    let run = run_of("instant", Driver::App, 1.0);
    let prompt = "A teal anchor icon, a file in the last instant";
    let appears = run.root.join(SECOND);
    {
        let appears = appears.clone();
        studio::BEFORE_WRITE.lock().unwrap().insert(
            run.run.folder().to_path_buf(),
            Box::new(move || {
                std::fs::create_dir_all(appears.parent().unwrap()).unwrap();
                std::fs::write(&appears, b"made by hand in the last instant").unwrap();
            }),
        );
    }
    let (quote, answer) = card_then(
        &run,
        icon_request(prompt, "z-image-turbo"),
        "call-instant-1",
        |_| {},
    );
    assert_eq!(answer["generated"], false, "{answer}");
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    let said = answer["message"].as_str().unwrap();
    assert!(said.contains("AppIcon-180.png"), "{said}");
    assert!(said.contains("not written over"), "{said}");
    assert!(said.contains("without paying again"), "{said}");
    assert_eq!(
        std::fs::read(&appears).unwrap(),
        b"made by hand in the last instant"
    );
    assert_eq!(kept_files(&run).len(), 1);
    assert!((run.guard.spent_usd() - 0.0055).abs() < 1e-9);
    // Asked again: the person sees the hand-made file in the list, and what
    // went before it is listed too (it is theirs to review now).
    let (card, made) = again(&run, quote["id"].as_str().unwrap(), "call-instant-2");
    assert!(
        card.replaces.contains(&SECOND.to_string()),
        "{:?}",
        card.replaces
    );
    assert_eq!(card.kept_usd, Some(0.0055));
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(paid_for(prompt).len(), 1);
}

/// Where a link appears in the last instant, whatever stood there: a file
/// of the list, a folder of the way. The writer goes by descriptors and
/// never follows it, so nothing outside the folder is touched.
#[cfg(unix)]
#[test]
fn a_link_that_appears_in_the_last_instant_is_never_written_through() {
    let run = run_of("instant-link", Driver::App, 1.0);
    let outside = run.root.parent().unwrap().join(format!(
        "studio-p3-instant-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("AppIcon-1024.png"), b"OUTSIDE").unwrap();
    put(&run, FIRST, b"mine A");
    let prompt = "A teal anchor icon, links in the last instant";
    {
        let (root, outside) = (run.root.clone(), outside.clone());
        studio::BEFORE_WRITE.lock().unwrap().insert(
            run.run.folder().to_path_buf(),
            Box::new(move || {
                // The file the person's yes covered becomes a link, and the
                // folder of the new files becomes a link to elsewhere.
                let set = root.join(SET);
                std::fs::remove_file(set.join("AppIcon-1024.png")).unwrap();
                std::os::unix::fs::symlink(
                    outside.join("AppIcon-1024.png"),
                    set.join("AppIcon-1024.png"),
                )
                .unwrap();
                std::fs::remove_dir_all(root.join("ios/App/Assets.xcassets/Other.appiconset")).ok();
            }),
        );
    }
    let (_, answer) = card_then(
        &run,
        icon_request(prompt, "z-image-turbo"),
        "call-instant-link",
        |_| {},
    );
    // The covered file was replaced by the rename (the link is not followed).
    assert_eq!(answer["generated"], true, "{answer}");
    assert_eq!(
        std::fs::read(outside.join("AppIcon-1024.png")).unwrap(),
        b"OUTSIDE"
    );
    assert!(!run.root.join(FIRST).is_symlink());
    // The folder of the set becomes a link in the instant: nothing goes through.
    let run = run_of("instant-dir", Driver::App, 1.0);
    let prompt = "A teal anchor icon, the folder becomes a link";
    {
        let (root, outside) = (run.root.clone(), outside.clone());
        studio::BEFORE_WRITE.lock().unwrap().insert(
            run.run.folder().to_path_buf(),
            Box::new(move || {
                let set = root.join(SET);
                std::fs::remove_dir_all(set.parent().unwrap().join("AppIcon.appiconset")).ok();
                std::os::unix::fs::symlink(&outside, &set).unwrap();
            }),
        );
    }
    std::fs::create_dir_all(run.root.join(SET)).unwrap();
    let (_, answer) = card_then(
        &run,
        icon_request(prompt, "z-image-turbo"),
        "call-instant-dir",
        |_| {},
    );
    assert_eq!(answer["generated"], false, "{answer}");
    let left: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 1, "something went through the link: {left:?}");
    assert_eq!(
        std::fs::read(outside.join("AppIcon-1024.png")).unwrap(),
        b"OUTSIDE"
    );
    let _ = std::fs::remove_dir_all(&outside);
}

/// On a volume that ignores the case of names, a file named `appicon-1024.png`
/// is the file the plan calls `AppIcon-1024.png`: it is said replaced, and
/// replaced, never beside a twin. On a volume that does not, the two names
/// are two files and the other is left as it was.
#[test]
fn a_file_of_another_case_is_the_same_file_only_where_the_volume_says_so() {
    let run = run_of("case", Driver::App, 1.0);
    let set = run.root.join(SET);
    std::fs::create_dir_all(&set).unwrap();
    std::fs::write(set.join("appicon-1024.png"), b"made by hand").unwrap();
    let insensitive = set.join("APPICON-1024.PNG").exists();
    let prompt = "A teal anchor icon, over a file of another case";
    let (quote, made) = card_then(
        &run,
        icon_request(prompt, "z-image-turbo"),
        "call-case",
        |card| {
            if insensitive {
                assert_eq!(card.replaces, vec![FIRST.to_string()]);
            } else {
                assert!(card.replaces.is_empty(), "{:?}", card.replaces);
            }
        },
    );
    assert_eq!(made["generated"], true, "{made}");
    let names: Vec<String> = std::fs::read_dir(&set)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let same: Vec<&String> = names
        .iter()
        .filter(|n| n.eq_ignore_ascii_case("AppIcon-1024.png"))
        .collect();
    if insensitive {
        assert_eq!(quote["replaces"], json!([FIRST]));
        assert_eq!(same.len(), 1, "a twin was made beside it: {names:?}");
        assert_ne!(
            std::fs::read(set.join("AppIcon-1024.png")).unwrap(),
            b"made by hand"
        );
    } else {
        assert_eq!(quote["replaces"], json!([]));
        assert_eq!(same.len(), 2, "{names:?}");
        assert_eq!(
            std::fs::read(set.join("appicon-1024.png")).unwrap(),
            b"made by hand"
        );
    }
}

// Keeps the compiler honest about the gate of the first pass.
#[allow(dead_code)]
fn _first_pass_gate_is_still_there() {
    GATE_OPEN.store(true, Ordering::SeqCst);
}
