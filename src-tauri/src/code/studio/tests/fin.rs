//! Lot C8.9, finishing (ADR-0148, addendum of 2026-11-30): the last low
//! defects of the third audit (D7 to D11, T1). Each test fails on
//! `aa43904b6`, the head the finishing started from.

use super::super as studio;
use super::*;

fn yes(card: &studio::Card) {
    assert!(studio::answer(
        &card.id,
        studio::Answer::Generate(PersonGesture::for_tests())
    ));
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

fn kept_files(run: &Run) -> Vec<PathBuf> {
    std::fs::read_dir(run.run.store().dir().join("studio-kept"))
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

const FIRST: &str = "ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png";

/// A folder made read-only for a test, given back its mode when dropped (so
/// the temporary folder can be removed).
#[cfg(unix)]
struct ReadOnly(PathBuf, u32);

#[cfg(unix)]
impl ReadOnly {
    fn new(path: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let old = std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o555)).unwrap();
        Self(path.to_path_buf(), old)
    }
}

#[cfg(unix)]
impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

/// An immutable flag (`uchg`) put on a path for a test, taken off when
/// dropped.
#[cfg(target_os = "macos")]
struct Locked(PathBuf);

#[cfg(target_os = "macos")]
impl Locked {
    fn new(path: &Path) -> Self {
        use std::os::unix::ffi::OsStrExt as _;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: chflags on a NUL-terminated path of a file the test owns.
        assert_eq!(unsafe { libc::chflags(c.as_ptr(), libc::UF_IMMUTABLE) }, 0);
        Self(path.to_path_buf())
    }
}

#[cfg(target_os = "macos")]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::ffi::OsStrExt as _;
        let c = std::ffi::CString::new(self.0.as_os_str().as_bytes()).unwrap();
        // SAFETY: as above.
        unsafe { libc::chflags(c.as_ptr(), 0) };
    }
}

// --- D7: a place that cannot be written is refused before the price ---------

/// A folder the person cannot write into (read-only, or under a read-only
/// folder that has not made its own yet) is refused at the quote with its
/// cause: nothing sent, nothing spent, no id. A read-only FILE in a folder
/// that can be written is still replaced (a rename does not need it).
#[cfg(unix)]
#[test]
fn a_place_that_cannot_be_written_is_refused_at_the_quote() {
    for case in ["set-readonly", "ancestor-readonly", "root-readonly"] {
        let run = run_of(&format!("ro-{case}"), Driver::App, 1.0);
        let prompt = format!("A teal anchor icon, read-only: {case}");
        let set = run.root.join(SET);
        let _guard = match case {
            "set-readonly" => {
                std::fs::create_dir_all(&set).unwrap();
                ReadOnly::new(&set)
            }
            "ancestor-readonly" => {
                std::fs::create_dir_all(run.root.join("ios/App")).unwrap();
                ReadOnly::new(&run.root.join("ios/App"))
            }
            _ => ReadOnly::new(&run.root),
        };
        let (status, refused) = run.quote(icon_request(&prompt, "z-image-turbo"));
        assert_eq!(status, 400, "{case}: {refused}");
        assert_eq!(refused["code"], "code_studio_way", "{case}: {refused}");
        assert!(refused.get("id").is_none(), "{case}: {refused}");
        let said = refused["error"].as_str().unwrap();
        assert!(said.contains("cannot be written"), "{case}: {said}");
        assert!(said.contains("Nothing was sent"), "{case}: {said}");
        assert!(paid_for(&prompt).is_empty());
        assert_eq!(run.guard.spent_usd(), 0.0);
    }
    // A read-only file replaced by a rename in a folder that can be written:
    // not refused, and said to be replaced.
    let run = run_of("ro-file", Driver::App, 1.0);
    put(&run, FIRST, b"mine");
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(run.root.join(FIRST), std::fs::Permissions::from_mode(0o444))
            .unwrap();
    }
    let (status, quote) = run.quote(icon_request(
        "A teal anchor icon, a read-only file",
        "z-image-turbo",
    ));
    assert_eq!(status, 200, "{quote}");
    assert_eq!(quote["replaces"], json!([FIRST]));
}

/// A place that became read-only between the quote and the generate is
/// refused before any card, and works once it can be written again.
#[cfg(unix)]
#[test]
fn a_place_made_read_only_after_the_quote_is_refused_before_the_card() {
    let run = run_of("ro-after", Driver::App, 1.0);
    let prompt = "A teal anchor icon, read-only after the quote";
    let (status, quote) = run.quote(icon_request(prompt, "z-image-turbo"));
    assert_eq!(status, 200, "{quote}");
    let id = quote["id"].as_str().unwrap().to_string();
    std::fs::create_dir_all(run.root.join(SET)).unwrap();
    let guard = ReadOnly::new(&run.root.join(SET));
    assert_eq!(run.step("begin", "call-ro-after-1", &id)["tracked"], true);
    let (status, refused) = run.generate(&id).join().unwrap();
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["code"], "code_studio_way", "{refused}");
    assert!(paid_for(prompt).is_empty());
    drop(guard);
    let (_, made) = again(&run, &id, "call-ro-after-2");
    assert_eq!(made["generated"], true, "{made}");
}

/// The immutable flag macOS gives a file or a folder (`uchg`): refused at
/// the quote, for a file that exists and for the folder that would hold it.
#[cfg(target_os = "macos")]
#[test]
fn a_locked_file_or_folder_is_refused_at_the_quote() {
    let run = run_of("uchg", Driver::App, 1.0);
    put(&run, FIRST, b"mine");
    let prompt = "A teal anchor icon, locked";
    {
        let _file = Locked::new(&run.root.join(FIRST));
        let (status, refused) = run.quote(icon_request(prompt, "z-image-turbo"));
        assert_eq!(status, 400, "{refused}");
        assert_eq!(refused["code"], "code_studio_way", "{refused}");
        assert!(refused["error"].as_str().unwrap().contains("locked"));
    }
    {
        let _folder = Locked::new(&run.root.join(SET));
        let (status, refused) = run.quote(icon_request(prompt, "z-image-turbo"));
        assert_eq!(status, 400, "{refused}");
        assert_eq!(refused["code"], "code_studio_way", "{refused}");
        assert!(refused["error"].as_str().unwrap().contains("locked"));
    }
    assert!(paid_for(prompt).is_empty());
    assert_eq!(run.guard.spent_usd(), 0.0);
    // Unlocked, it is quoted again.
    assert_eq!(
        run.quote(icon_request(prompt, "z-image-turbo")).0,
        200,
        "the flag is off"
    );
}

/// The writer is refused in the last instant (after the last look: the
/// folder became read-only, or a folder stands at a file's name): the
/// picture paid for is kept and offered again, never thrown away.
#[cfg(unix)]
#[test]
fn a_write_refused_in_the_last_instant_keeps_the_picture_paid_for() {
    for case in ["read-only", "folder-at-file"] {
        let run = run_of(&format!("refused-{case}"), Driver::App, 1.0);
        let prompt = format!("A teal anchor icon, refused in the last instant: {case}");
        let set = run.root.join(SET);
        let guard = Arc::new(Mutex::new(None));
        {
            let (set, case, guard) = (set.clone(), case.to_string(), guard.clone());
            studio::BEFORE_WRITE.lock().unwrap().insert(
                run.run.folder().to_path_buf(),
                Box::new(move || {
                    std::fs::create_dir_all(&set).unwrap();
                    if case == "read-only" {
                        *guard.lock().unwrap() = Some(ReadOnly::new(&set));
                    } else {
                        std::fs::create_dir(set.join("AppIcon-1024.png")).unwrap();
                    }
                }),
            );
        }
        let (status, quote) = run.quote(icon_request(&prompt, "z-image-turbo"));
        assert_eq!(status, 200, "{quote}");
        let id = quote["id"].as_str().unwrap().to_string();
        assert_eq!(run.step("begin", "call-refused-1", &id)["tracked"], true);
        let waiting = run.generate(&id);
        yes(&run.card());
        let (_, answer) = waiting.join().unwrap();
        let _ = run.step("end", "call-refused-1", &id);
        assert_eq!(answer["generated"], false, "{case}: {answer}");
        let said = answer["message"].as_str().unwrap();
        assert!(said.contains("The picture was paid for"), "{case}: {said}");
        assert!(said.contains("without paying again"), "{case}: {said}");
        assert_eq!(kept_files(&run).len(), 1, "{case}: the picture was lost");
        let ended = studio::outcomes_for(&run.session);
        assert_eq!(ended[0].kind, studio::OutcomeKind::Blocked, "{case}");
        assert!((run.guard.spent_usd() - 0.0055).abs() < 1e-9);
        // The way is clear: the same id writes the kept picture, no second
        // request, no second payment.
        guard.lock().unwrap().take();
        if case == "folder-at-file" {
            std::fs::remove_dir(set.join("AppIcon-1024.png")).unwrap();
        }
        let (card, made) = again(&run, &id, "call-refused-2");
        assert_eq!(card.kept_usd, Some(0.0055), "{case}");
        assert_eq!(made["generated"], true, "{case}: {made}");
        assert_eq!(paid_for(&prompt).len(), 1, "{case}: paid twice");
        assert!((run.guard.spent_usd() - 0.0055).abs() < 1e-9);
        assert!(kept_files(&run).is_empty());
    }
}

// --- D8: a cost far above the quote is said in the sentence on a failure ----

/// The agent reads the sentence, not the flag: a failure that states a cost
/// far above the quote says that the quote is counted instead.
#[test]
fn a_cost_far_above_the_quote_on_a_failure_is_said_in_the_sentence() {
    for (model, status) in [("failbig-400", 400), ("failbig-503", 503)] {
        let run = run_of(&format!("big-{model}"), Driver::App, 1.0);
        let answer = generated(
            &run,
            &format!("A kite icon, {model} states 99,999 dollars"),
            model,
            &format!("call-{model}"),
        );
        assert_eq!(answer["generated"], false, "{answer}");
        assert_eq!(answer["cost_usd"], 0.01, "{answer}");
        assert_eq!(answer["cost_overstated"], true, "{answer}");
        let said = answer["message"].as_str().unwrap();
        assert!(said.contains(&status.to_string()), "{said}");
        assert!(said.contains("far above the quote"), "{model}: {said}");
        assert!(said.contains("counted in the run's budget"), "{said}");
    }
}

// --- D9: the flag and the sentence are one fact ----------------------------

/// A 200 that holds no picture (no image, an unreadable one, plain words):
/// when no cost is stated the quote is counted, and the flag, the sentence
/// and the window's outcome all say that it may have been charged; when a
/// cost is stated, none of them does.
#[test]
fn an_answer_without_a_picture_says_the_same_thing_in_the_flag_and_the_sentence() {
    for (model, stated) in [
        ("nopic-model", false),
        ("garbage-model", false),
        ("text-model", false),
        ("nopic-cost-model", true),
    ] {
        let run = run_of(&format!("nopic-{model}"), Driver::App, 1.0);
        let answer = generated(
            &run,
            &format!("A kite icon, {model} has no picture"),
            model,
            &format!("call-{model}"),
        );
        assert_eq!(answer["generated"], false, "{model}: {answer}");
        let said = answer["message"].as_str().unwrap();
        let says = said.contains("may have charged");
        assert_eq!(says, !stated, "{model}: {said}");
        assert_eq!(
            answer["maybe_billed"],
            json!(!stated),
            "{model}: the flag and the sentence differ: {answer}"
        );
        let kind = studio::outcomes_for(&run.session)[0].kind;
        assert_eq!(
            kind == studio::OutcomeKind::Unconfirmed,
            !stated,
            "{model}: {kind:?}"
        );
        // Counted either way: the stated cost is the quote's, or the quote.
        assert_eq!(answer["cost_usd"], 0.01, "{model}");
        assert!((run.guard.spent_usd() - 0.01).abs() < 1e-9, "{model}");
        assert!(!run.root.join("ios").exists(), "{model}: wrote something");
    }
}

const SECOND: &str = "ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon-180.png";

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

// --- D10: the kept folder is swept at the start and at every quote ----------

fn aged(path: &Path, minutes: u64) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(minutes * 60))
        .unwrap();
}

fn kept_folder(run: &Run) -> PathBuf {
    let folder = run.run.store().dir().join("studio-kept");
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn orphan(folder: &Path, name: &str, age_minutes: u64, bytes: usize) -> PathBuf {
    let path = folder.join(format!("{name}.picture"));
    std::fs::write(&path, vec![7u8; bytes]).unwrap();
    aged(&path, age_minutes);
    path
}

/// A run that closed and a quote never asked again leave a picture on disk:
/// the next quote sweeps what is older than a quote lives, and what no quote
/// of this process holds; what is young stays.
#[test]
fn the_kept_folder_is_swept_at_every_quote() {
    let run = run_of("sweep-quote", Driver::App, 1.0);
    studio::sweep_kept_at_start(run.run.store().dir().parent().unwrap());
    let folder = kept_folder(&run);
    let old = orphan(&folder, "old", 31, 10);
    let orphaned = orphan(&folder, "orphan", 5, 10);
    let young = orphan(&folder, "young", 0, 10);
    let (status, quote) = run.quote(icon_request(
        "A teal anchor icon, a quote sweeps",
        "z-image-turbo",
    ));
    assert_eq!(status, 200, "{quote}");
    assert!(!old.exists(), "a picture older than a quote lives stayed");
    assert!(!orphaned.exists(), "a picture no quote holds stayed");
    assert!(young.exists(), "a picture just kept was swept");
}

/// At the start of the app no quote is alive, so every picture a run left
/// is swept (the stores are many, one folder each); a picture a live quote
/// holds is never swept.
#[test]
fn the_kept_folder_is_swept_at_the_start_but_never_a_live_quotes() {
    let run = run_of("sweep-start", Driver::App, 1.0);
    let folder = kept_folder(&run);
    let prompt = "A teal anchor icon, a live quote keeps its picture";
    let (id, answer) = in_flight(&run, prompt, "gated-p3-4", "call-sweep-start-1", || {
        std::fs::create_dir_all(run.root.join(SET)).unwrap();
        put(&run, SECOND, b"mine B");
        std::fs::remove_file(run.root.join(SECOND)).unwrap();
        put(&run, FIRST, b"mine A");
    });
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    // A run left this behind after the picture was kept (so no keep swept it).
    let left = orphan(&folder, "left-by-a-run", 5, 10);
    let live = kept_files(&run)
        .into_iter()
        .find(|path| path != &left)
        .unwrap();
    aged(&live, 5);
    studio::sweep_kept_at_start(run.run.store().dir().parent().unwrap());
    assert!(!left.exists(), "a picture nobody holds stayed at the start");
    assert!(live.exists(), "a live quote's picture was swept");
    let (_, made) = again(&run, &id, "call-sweep-start-2");
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(paid_for(prompt).len(), 1);
}

/// A quote being generated leaves the quotes while the person is asked
/// (and while the list is read again), which can outlast the grace: a sweep
/// another quote makes meanwhile never takes the picture that was paid for.
/// (Test hygiene, 2026-12-05: the test above was red on the NUC when a
/// neighbouring test quoted during its Generate; the picture was swept and
/// the Generate the person gave wrote nothing.)
#[test]
fn a_kept_picture_is_never_swept_while_its_quote_is_being_generated() {
    let run = run_of("sweep-in-hand", Driver::App, 1.0);
    let prompt = "A teal anchor icon, its picture is in hand";
    let (id, answer) = in_flight(&run, prompt, "gated-p3-7", "call-in-hand-1", || {
        std::fs::create_dir_all(run.root.join(SET)).unwrap();
        put(&run, SECOND, b"mine B");
        std::fs::remove_file(run.root.join(SECOND)).unwrap();
        put(&run, FIRST, b"mine A");
    });
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    let kept = kept_files(&run);
    assert_eq!(kept.len(), 1, "control: one picture kept: {kept:?}");
    let kept = kept[0].clone();
    // Past the grace: only a quote holding it keeps it from a sweep.
    aged(&kept, 5);
    assert_eq!(run.step("begin", "call-in-hand-2", &id)["tracked"], true);
    let waiting = run.generate(&id);
    // The card waits for the person: the quote is no longer in the quotes.
    let card = run.card();
    studio::sweep_kept_at_start(run.run.store().dir().parent().unwrap());
    assert!(
        kept.exists(),
        "the picture paid for was swept while the person was asked"
    );
    yes(&card);
    let (status, made) = waiting.join().unwrap();
    assert_eq!(status, 200, "{made}");
    let _ = run.step("end", "call-in-hand-2", &id);
    assert_eq!(made["generated"], true, "{made}");
    assert_eq!(paid_for(prompt).len(), 1, "paid twice");
}

/// The folder has a ceiling in number and in size: the oldest goes first,
/// what no quote holds before what one does.
#[test]
fn the_kept_folder_has_a_ceiling_in_number_and_in_size() {
    assert_eq!(studio::MAX_KEPT_FILES, 32);
    const {
        assert!(studio::MAX_KEPT_BYTES >= 64 * 1024 * 1024);
        assert!(studio::MAX_KEPT_BYTES <= 512 * 1024 * 1024);
    }
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("studio-kept");
    std::fs::create_dir_all(&folder).unwrap();
    let stale = orphan(&folder, "stale", 31, 100);
    let held = orphan(&folder, "held", 9, 100);
    let mut others = Vec::new();
    for n in 0..6u64 {
        others.push(orphan(&folder, &format!("other-{n}"), 8 - n, 100));
    }
    let live = std::collections::HashSet::from([held.clone(), stale.clone()]);
    // A held picture past a quote's life is gone, held or not.
    studio::sweep_kept_with(&folder, &live, 32, u64::MAX, u64::MAX);
    assert!(!stale.exists());
    // By number: 3 stay, the held one first, then the youngest.
    studio::sweep_kept_with(&folder, &live, 3, u64::MAX, u64::MAX);
    assert!(held.exists());
    let left: Vec<_> = others.iter().filter(|p| p.exists()).collect();
    assert_eq!(left, vec![&others[4], &others[5]]);
    // By size: 150 bytes keeps one 100-byte file, the held one.
    studio::sweep_kept_with(&folder, &live, 32, 150, u64::MAX);
    assert!(held.exists());
    assert!(others.iter().all(|p| !p.exists()));
}

/// (test hygiene, second pass, B8) A Generate that started within its
/// quote's life holds its paid picture past that life: the person may take
/// up to `ANSWER_WAIT` to answer the card, and a sweep at the 30th minute
/// lost a picture a Generate of the 29th was writing. Once the Generate is
/// over, the picture past its life goes, as before.
#[test]
fn a_picture_held_by_a_generate_outlives_its_quote_until_the_generate_ends() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("studio-kept");
    std::fs::create_dir_all(&folder).unwrap();
    let paid = orphan(&folder, "paid", 31, 100);
    let stale = orphan(&folder, "stale", 31, 100);
    let live = std::collections::HashSet::from([paid.clone(), stale.clone()]);
    let in_hand = studio::InHand::new(&Some(studio::Kept {
        file: paid.clone(),
        usd: 0.0,
        digest: Vec::new(),
    }));
    studio::sweep_kept_with(&folder, &live, 32, u64::MAX, u64::MAX);
    assert!(paid.exists(), "a picture a Generate holds was swept");
    assert!(
        !stale.exists(),
        "control: past its life, held by no Generate"
    );
    drop(in_hand);
    studio::sweep_kept_with(&folder, &live, 32, u64::MAX, u64::MAX);
    assert!(
        !paid.exists(),
        "the Generate is over: past its life, it goes"
    );
}

// --- D11: the kept picture is checked again before it is written -----------

/// A picture kept is written only if it is the picture that was kept: one
/// replaced on disk (even by a valid one) is refused, said, and not written.
#[test]
fn a_kept_picture_changed_on_disk_is_not_written() {
    let run = run_of("kept-tamper", Driver::App, 1.0);
    let prompt = "A teal anchor icon, the kept picture is replaced";
    let (id, answer) = in_flight(&run, prompt, "gated-p3-5", "call-tamper-1", || {
        put(&run, SECOND, b"mine B");
        std::fs::remove_file(run.root.join(SECOND)).unwrap();
        put(&run, FIRST, b"mine A");
    });
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    let kept = kept_files(&run);
    assert_eq!(kept.len(), 1);
    std::fs::write(&kept[0], picture(1024 + 8)).unwrap();
    assert_eq!(run.step("begin", "call-tamper-2", &id)["tracked"], true);
    let waiting = run.generate(&id);
    yes(&run.card());
    let (_, made) = waiting.join().unwrap();
    let _ = run.step("end", "call-tamper-2", &id);
    assert_eq!(made["generated"], false, "{made}");
    let said = made["message"].as_str().unwrap();
    assert!(said.contains("changed"), "{said}");
    assert!(said.contains("nothing was written"), "{said}");
    assert_eq!(std::fs::read(run.root.join(FIRST)).unwrap(), b"mine A");
    assert!(!run.root.join(SET).join("Contents.json").exists());
    assert!(kept_files(&run).is_empty(), "the changed picture stayed");
    assert_eq!(paid_for(prompt).len(), 1);
}

// --- T1: a list that changes while the picture is made writes nothing -------

/// One file removed and another made while the request is in flight (the
/// same number of files): nothing of the set is written, the files of the
/// person are as they left them, and the picture is kept.
#[test]
fn a_list_that_changes_while_the_picture_is_made_writes_nothing() {
    let run = run_of("t1", Driver::App, 1.0);
    put(&run, FIRST, b"mine A");
    let prompt = "A teal anchor icon, one file for another in flight";
    let (_, answer) = in_flight(&run, prompt, "gated-p3-6", "call-t1", || {
        std::fs::remove_file(run.root.join(FIRST)).unwrap();
        put(&run, SECOND, b"mine B");
    });
    assert_eq!(answer["replaces_changed"], true, "{answer}");
    assert_eq!(answer["generated"], false, "{answer}");
    let mut written: Vec<String> = std::fs::read_dir(run.root.join(SET))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    written.sort();
    assert_eq!(written, vec!["AppIcon-180.png".to_string()]);
    assert_eq!(std::fs::read(run.root.join(SECOND)).unwrap(), b"mine B");
    assert_eq!(kept_files(&run).len(), 1);
}

/// The start of the app sweeps the kept pictures of every store: the
/// maintenance that sees every store calls it (nothing else reaches the
/// stores of the runs a restart lost).
#[test]
fn the_maintenance_of_the_stores_sweeps_the_kept_pictures() {
    let source = include_str!("../../commands.rs");
    let maintain = source
        .split("fn maintain_in_background")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .unwrap();
    assert!(
        maintain.contains("crate::code::studio::sweep_kept_at_start(&root);"),
        "{maintain}"
    );
}
