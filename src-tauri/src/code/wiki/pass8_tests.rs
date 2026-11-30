//! The code wiki's eighth pass (lot C8.3, ADR-0144, eighth addendum): the
//! finish before the merge. Five small defects of the seventh pass.
//!
//! - B35: the wiki's lock is held through every write of a reading and of
//!   a question, the last save included.
//! - B34: the wiki's own folder is not one of "the other wikis".
//! - B31: the state in clear keeps no part's exact size, a block's only.
//! - B33: the room asked has a written margin, and the worst page the
//!   store takes has it too.
//! - B32: the other keys' wikis of a folder are forgotten when the person
//!   asks (`wiki forget --others`, the dock's button), and never alone.
//!
//! The tests of B34 and B35 are green on the seventh pass's head by
//! construction: they are there to kill mutants that head survived (n6) or
//! that only the auditor's tests killed (n1b).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::key::{Held, WikiKey};
use super::pass7_tests::{
    ask, code, ctx, ctx_key, dir_bytes, files_of, fx, kdir, read_folder, rt, status, Echo, Fx,
    Kept, NotHeld,
};
use super::store;
use crate::domain::types::AppError;

/// A key that is never asked: `status` and the forgetting of other keys'
/// wikis name no keychain.
struct Never;

impl WikiKey for Never {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        panic!("the keychain was asked");
    }
    fn account(&self) -> Option<&'static str> {
        Some("app")
    }
}

fn files(list: &[(&str, String)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(path, text)| ((*path).to_string(), text.clone()))
        .collect()
}

// ---------------------------------------------------------------------------
// B35: the lock is held through every write
// ---------------------------------------------------------------------------

/// (n1a, n1b) Every write of a reading, its last save included, and of a
/// question, is made while the wiki's lock is held: a hook on each write
/// asks for the lock and must be refused. A lock given back before the last
/// save of a reading (n1b) or before a question's (n1a) lets a second
/// process read a manifest this one is about to replace.
#[test]
fn b35_the_lock_is_held_through_every_write_of_a_reading_and_of_a_question() {
    let f = fx(&files(&[
        ("src/a.py", code("CANARY-H1", 4)),
        ("src/b.py", code("CANARY-H2", 4)),
        ("src/c.py", code("CANARY-H3", 4)),
    ]));
    let (reader, embedder) = (Echo::rich(), Kept::new(store::EXPECTED_DIMENSION));
    let ctx = ctx(&f, reader, embedder, 81);
    let dir = kdir(&f, ctx.key.as_ref());
    let seen: Arc<Mutex<Vec<(store::Write, bool)>>> = Arc::default();
    let watch = |label: &'static str| {
        let (seen, dir, folder) = (seen.clone(), dir.clone(), f.folder.clone());
        let _ = label;
        store::on_write(
            &f.data,
            Some(Box::new(move |write| {
                let refused = store::try_lock(&dir, &folder).ok().flatten().is_none();
                seen.lock().unwrap().push((write, refused));
                Ok(())
            })),
        );
    };
    // A reading.
    watch("reading");
    let reading = read_folder(&ctx, &f.folder);
    store::on_write(&f.data, None);
    reading.unwrap();
    let writes = std::mem::take(&mut *seen.lock().unwrap());
    let manifests = writes
        .iter()
        .filter(|(write, _)| *write == store::Write::Manifest)
        .count();
    assert!(
        manifests >= 2,
        "control: a reading saves more than once ({writes:?})"
    );
    assert_eq!(
        writes.last().map(|(write, _)| *write),
        Some(store::Write::State),
        "control: the last write is a save's"
    );
    let free: Vec<_> = writes.iter().filter(|(_, held)| !held).collect();
    assert!(
        free.is_empty(),
        "a write of a reading without the lock: {free:?}"
    );
    // A question after a change, which saves what it indexed.
    std::fs::write(
        f.folder.join("src/b.py"),
        code("CANARY-H2", 4) + "\ndef later(value):\n    return value\n",
    )
    .unwrap();
    watch("question");
    let answered = ask(&ctx, &f.folder, "what does step_1 return");
    store::on_write(&f.data, None);
    answered.unwrap();
    let writes = std::mem::take(&mut *seen.lock().unwrap());
    assert!(
        writes.len() >= 3,
        "control: the question saved something ({writes:?})"
    );
    let free: Vec<_> = writes.iter().filter(|(_, held)| !held).collect();
    assert!(
        free.is_empty(),
        "a write of a question without the lock: {free:?}"
    );
    // And once it is over, the lock is free again.
    let after = store::try_lock(&dir, &f.folder).unwrap();
    assert!(after.is_some(), "the lock is still held after the work");
}

// ---------------------------------------------------------------------------
// B34: the wiki itself is not one of the others
// ---------------------------------------------------------------------------

/// (n6) A key that reads its folder alone sees no other wiki: its own is
/// not counted, in the state, in an answer, or when forgetting the others.
/// Another key's wiki is counted at once (control).
#[test]
fn b34_the_wiki_itself_is_not_one_of_the_others() {
    let f = fx(&files(&[
        ("src/a.py", code("CANARY-N1", 3)),
        ("src/b.py", code("CANARY-N2", 3)),
    ]));
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let mine = ctx(&f, reader.clone(), embedder.clone(), 82);
    read_folder(&mine, &f.folder).unwrap();
    let alone = status(&mine, &f.folder).wiki;
    assert!(alone.read, "control: the wiki is read");
    assert_eq!(alone.other_wikis, 0, "its own counted among the others");
    let answer = ask(&mine, &f.folder, "what does step_0 return").unwrap();
    assert_eq!(answer.wiki.other_wikis, 0, "an answer counts its own wiki");
    // Forgetting the others leaves it, and says there were none.
    let done = rt()
        .block_on(super::forget_others_with(&mine, &f.folder))
        .unwrap();
    assert_eq!(done, store::Others::default(), "{done:?}");
    assert!(
        store::load(&f.data, &f.folder, mine.key.as_ref()).is_some(),
        "forgetting the others removed the wiki itself"
    );
    // Control: another key's wiki is one of the others, once.
    let other = ctx(&f, reader, embedder, 83);
    read_folder(&other, &f.folder).unwrap();
    assert_eq!(status(&mine, &f.folder).wiki.other_wikis, 1);
    assert_eq!(status(&other, &f.folder).wiki.other_wikis, 1);
}

// ---------------------------------------------------------------------------
// B31: the state in clear keeps a block, never an exact size
// ---------------------------------------------------------------------------

/// (head) Every size in the state is a whole block, the part's rounded up,
/// and the exact size of a part sealed from a guessed small file is in no
/// state: the auditor's guess (path and content known, the part sealed with
/// a key of the guesser's own) no longer matches a size. On f742a29c7 every
/// guessed file that has a part was confirmed by its exact size (the audit:
/// 3 of 6, 0 decoys).
#[test]
fn b31_the_state_in_clear_keeps_no_exact_size() {
    let small: [(&str, &str); 6] = [
        (".gitignore", "target/\nnode_modules/\n"),
        ("VERSION", "1.4.2\nstable\n"),
        ("config/port.toml", "port = 8080\nhost = \"0.0.0.0\"\n"),
        ("scripts/run.sh", "#!/bin/sh\nexec python3 -m app\n"),
        (
            "src/__init__.py",
            "from .core import main\n__all__ = [\"main\"]\n",
        ),
        ("NOTICE", "MIT\nsee LICENSE\n"),
    ];
    let mut owned: Vec<(String, String)> = small
        .iter()
        .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
        .collect();
    owned.push(("src/a.py".into(), code("CANARY-Z1", 3)));
    owned.push(("src/b.py".into(), code("CANARY-Z2", 3)));
    let f = fx(&owned);
    let (reader, embedder) = (Echo::new(), Kept::new(16));
    let victim = ctx(&f, reader, embedder.clone(), 84);
    read_folder(&victim, &f.folder).unwrap();
    let dir = kdir(&f, victim.key.as_ref());
    let state = store::load_manifest(&dir, &f.folder).unwrap();
    assert!(!state.parts.is_empty(), "control: the state names parts");
    for (file, size, _) in &state.parts {
        assert_eq!(size % store::SIZE_BLOCK, 0, "{file}: {size} is not a block");
        let real = std::fs::metadata(dir.join(file)).unwrap().len();
        assert_eq!(*size, real.div_ceil(store::SIZE_BLOCK) * store::SIZE_BLOCK);
        assert_ne!(*size, real, "{file}: the exact size is told");
    }
    let sizes: BTreeSet<u64> = state.parts.iter().map(|(_, size, _)| *size).collect();
    // The guesser seals the same file with a key of his own, and compares.
    let (mut confirmed, mut guessed) = (0, 0);
    for (path, text) in small {
        let g = fx(&[(path.to_string(), text.to_string())]);
        let guesser = ctx(&g, Echo::new(), Kept::new(16), 85);
        read_folder(&guesser, &g.folder).unwrap();
        // A file the wiki keeps no part for is guessed by nothing.
        let Some(exact) = store::part_files(&g.data, &g.folder, guesser.key.as_ref())
            .into_iter()
            .find(|(chunk, _, _)| chunk == &store::chunk_of_file(path))
            .map(|(_, _, bytes)| bytes)
        else {
            continue;
        };
        guessed += 1;
        assert_ne!(
            exact % store::SIZE_BLOCK,
            0,
            "control: {path} is no whole block"
        );
        confirmed += usize::from(sizes.contains(&exact));
    }
    assert!(guessed >= 2, "control: {guessed} guesses have a part");
    assert_eq!(
        confirmed, 0,
        "{confirmed} of 6 guessed files confirmed by their exact size"
    );
    // The key still reads its wiki, and a part gone is still seen.
    assert_eq!(status(&victim, &f.folder).wiki.damaged_parts, 0);
}

/// The block's arithmetic: a ratchet. 4 KiB, a whole number of blocks, no
/// size below one block for a part that exists, an exact multiple stays.
#[test]
fn b31_a_size_is_rounded_up_to_a_block_of_4_kib() {
    assert_eq!(store::SIZE_BLOCK, 4096);
    assert_eq!(store::block_up(0), 0);
    assert_eq!(store::block_up(1), 4096);
    assert_eq!(store::block_up(457), 4096);
    assert_eq!(store::block_up(4096), 4096);
    assert_eq!(store::block_up(4097), 8192);
    assert_eq!(
        store::block_up(u64::MAX),
        u64::MAX,
        "saturates, never wraps"
    );
}

// ---------------------------------------------------------------------------
// B33: the worst case has a real margin
// ---------------------------------------------------------------------------

/// (head) A reading of 200 files whose pages keep the most a page may
/// (64 sentences): the room asked covers the store's peak by at least 10 %.
/// On f742a29c7 it covered it by 0.26 %, the margin of a rounding. The
/// margin is written (`ROOM_MARGIN_PERCENT`) and held at 10 or more.
#[test]
fn b33_the_worst_case_has_a_margin_of_at_least_ten_percent() {
    // Read through `black_box` so a margin under the floor is a red test,
    // not a constant clippy folds away or a build that fails.
    let written = std::hint::black_box(super::ROOM_MARGIN_PERCENT);
    assert!(written >= 10, "the margin written is {written} %");
    let files: Vec<(String, String)> = (0..200)
        .map(|i| {
            (
                format!("src/m{}/f{i:03}.py", i % 10),
                code(&format!("CANARY-W{i}"), 20),
            )
        })
        .collect();
    let f = fx(&files);
    let ctx = ctx(&f, Echo::wide(), Kept::new(store::EXPECTED_DIMENSION), 86);
    let dir = kdir(&f, ctx.key.as_ref());
    // The peak: the store's bytes before each write (the manifest's comes
    // once every part of its save is on disk beside the old ones).
    let peak = Arc::new(Mutex::new(0u64));
    let (seen, at) = (peak.clone(), dir.clone());
    store::on_write(
        &f.data,
        Some(Box::new(move |_| {
            let now = dir_bytes(&at);
            let mut most = seen.lock().unwrap();
            *most = (*most).max(now);
            Ok(())
        })),
    );
    let reading = read_folder(&ctx, &f.folder);
    store::on_write(&f.data, None);
    reading.unwrap();
    let wiki = store::load(&f.data, &f.folder, ctx.key.as_ref()).unwrap();
    let widest = wiki.pages.iter().map(|p| p.claims.len()).max().unwrap_or(0);
    assert!(
        widest >= 60,
        "control: the widest page keeps {widest} sentences"
    );
    let room = super::ROOMS
        .lock()
        .unwrap()
        .get(&f.data)
        .copied()
        .expect("no room");
    let peak = (*peak.lock().unwrap()).max(dir_bytes(&dir));
    let ratio = room.needed as f64 / peak as f64;
    eprintln!(
        "B33 worst case: room {} for a peak of {peak}: {:.2} % over",
        room.needed,
        (ratio - 1.0) * 100.0
    );
    assert!(
        room.needed >= peak,
        "the room ({}) is under the peak ({peak})",
        room.needed
    );
    assert!(
        room.needed as u128 * 100 >= peak as u128 * 110,
        "the room asked ({}) is less than 10 % over the peak ({peak}): {:.2} %",
        room.needed,
        (ratio - 1.0) * 100.0
    );
}

// ---------------------------------------------------------------------------
// B32: the other keys' wikis, forgotten when the person asks
// ---------------------------------------------------------------------------

/// Three keys that read the same folder, one that read another folder, an
/// older wiki and a program's pointer, all under one data folder.
struct Others {
    f: Fx,
    reader: Arc<Echo>,
    embedder: Arc<Kept>,
    other_folder: PathBuf,
    legacy: PathBuf,
}

fn others() -> Others {
    let f = fx(&files(&[
        ("src/a.py", code("CANARY-F1", 3)),
        ("src/b.py", code("CANARY-F2", 3)),
    ]));
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let other_folder = f.folder.parent().unwrap().join("repo2");
    std::fs::create_dir_all(&other_folder).unwrap();
    std::fs::write(other_folder.join("x.py"), code("CANARY-F3", 3)).unwrap();
    let other_folder = other_folder.canonicalize().unwrap();
    for seed in [91, 92, 93] {
        let c = ctx(&f, reader.clone(), embedder.clone(), seed);
        read_folder(&c, &f.folder).unwrap();
    }
    // Key 92 reads another folder too: it is not this folder's to forget.
    let b = ctx(&f, reader.clone(), embedder.clone(), 92);
    read_folder(&b, &other_folder).unwrap();
    store::remember_owner(&f.data, "app", &[91; 32]).unwrap();
    let legacy = store::legacy_path_of(&f.data, &f.folder);
    std::fs::write(&legacy, b"an older wiki").unwrap();
    Others {
        f,
        reader,
        embedder,
        other_folder,
        legacy,
    }
}

fn manifest_of(o: &Others, seed: u8, folder: &Path) -> bool {
    store::path_of(&o.f.data, folder, &Held::from_bytes([seed; 32])).exists()
}

/// (m32a, m32b) The other keys' wikis of this folder go, the person having
/// asked, and only they: not this key's, not another key's wiki of another
/// folder, not the older place, not the program's pointer. Asked again,
/// there is nothing to forget.
#[test]
fn b32_forgetting_the_others_removes_the_other_keys_wikis_of_this_folder_and_only_them() {
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    assert_eq!(status(&mine, &o.f.folder).wiki.other_wikis, 2, "control");
    let before = files_of(&kdir(&o.f, mine.key.as_ref()));
    let done = rt()
        .block_on(super::forget_others_with(&mine, &o.f.folder))
        .unwrap();
    assert_eq!(
        done,
        store::Others {
            forgotten: 2,
            busy: 0
        }
    );
    assert!(manifest_of(&o, 91, &o.f.folder), "its own wiki went");
    assert!(!manifest_of(&o, 92, &o.f.folder), "92's wiki stays");
    assert!(!manifest_of(&o, 93, &o.f.folder), "93's wiki stays");
    for seed in [92u8, 93] {
        let left: Vec<String> = files_of(&store::dir_of(&o.f.data, &[seed; 32]))
            .into_keys()
            .filter(|name| {
                name.starts_with(&store::folder_id(&o.f.folder)) && !name.ends_with(".lock")
            })
            .collect();
        assert!(
            left.is_empty(),
            "{seed}: {left:?} left of this folder's wiki"
        );
    }
    assert!(
        manifest_of(&o, 92, &o.other_folder),
        "another folder's wiki of 92 went"
    );
    assert!(o.legacy.is_file(), "the older place was touched");
    assert!(
        store::owner_dir(&o.f.data, &NotHeld(Held::from_bytes([91; 32]))).is_some(),
        "the program's pointer went"
    );
    assert_eq!(
        files_of(&kdir(&o.f, mine.key.as_ref())),
        before,
        "this key's own folder changed"
    );
    let after = status(&mine, &o.f.folder).wiki;
    assert!(after.read && after.damaged_parts == 0, "{after:?}");
    assert_eq!(after.other_wikis, 0);
    let again = rt()
        .block_on(super::forget_others_with(&mine, &o.f.folder))
        .unwrap();
    assert_eq!(again, store::Others::default());
}

/// (m32d, m32e) Nothing forgets them on its own: a status, a question, a
/// reading, and the forgetting of this key's own wiki leave them all.
#[test]
fn b32_nothing_forgets_the_others_on_its_own() {
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let kept = |o: &Others| {
        (
            manifest_of(o, 92, &o.f.folder),
            manifest_of(o, 93, &o.f.folder),
        )
    };
    assert_eq!(kept(&o), (true, true), "control");
    status(&mine, &o.f.folder);
    ask(&mine, &o.f.folder, "what does step_0 return").unwrap();
    std::fs::write(o.f.folder.join("src/a.py"), code("CANARY-F1", 4)).unwrap();
    read_folder(&mine, &o.f.folder).unwrap();
    assert_eq!(
        kept(&o),
        (true, true),
        "a status, a question or a reading forgot them"
    );
    let forgot = rt()
        .block_on(super::forget_with(&mine, &o.f.folder))
        .unwrap();
    assert!(forgot, "control: its own wiki was forgotten");
    assert!(!manifest_of(&o, 91, &o.f.folder));
    assert_eq!(
        kept(&o),
        (true, true),
        "forgetting its own wiki forgot the others"
    );
    // And a key that has none of its own sees them all, and removes none.
    let fresh = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 94);
    assert_eq!(status(&fresh, &o.f.folder).wiki.other_wikis, 2);
    assert_eq!(kept(&o), (true, true));
}

/// (m32c) A wiki another process holds the lock of is left, and counted;
/// the others go.
#[test]
fn b32_a_wiki_another_process_is_writing_is_left_and_counted() {
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let theirs = store::dir_of(&o.f.data, &[92; 32]);
    let held = store::try_lock(&theirs, &o.f.folder).unwrap();
    assert!(held.is_some(), "control: the lock is taken");
    let done = rt()
        .block_on(super::forget_others_with(&mine, &o.f.folder))
        .unwrap();
    assert_eq!(
        done,
        store::Others {
            forgotten: 1,
            busy: 1
        }
    );
    assert!(
        manifest_of(&o, 92, &o.f.folder),
        "a wiki being written went"
    );
    assert!(!manifest_of(&o, 93, &o.f.folder));
    drop(held);
    let later = rt()
        .block_on(super::forget_others_with(&mine, &o.f.folder))
        .unwrap();
    assert_eq!(
        later,
        store::Others {
            forgotten: 1,
            busy: 0
        }
    );
    assert!(!manifest_of(&o, 92, &o.f.folder));
}

/// (m32h) It asks no keychain: a program whose key is not read yet (the
/// app at launch) forgets the other keys' wikis all the same, and each of
/// them is "another" one, as `status` counts them.
#[test]
fn b32_forgetting_the_others_asks_no_keychain() {
    let o = others();
    let blind = ctx_key(&o.f.data, o.reader.clone(), None, Arc::new(Never));
    let done = rt()
        .block_on(super::forget_others_with(&blind, &o.f.folder))
        .unwrap();
    // The pointer names 91's folder: it is this program's own, left.
    assert_eq!(
        done,
        store::Others {
            forgotten: 2,
            busy: 0
        }
    );
    assert!(manifest_of(&o, 91, &o.f.folder));
}

/// (m32f, m32g) The command line: `forget --others` forgets the others and
/// not this key's wiki; `forget` alone forgets this key's and not the
/// others; `--others` goes with `forget` alone. The dock's request does the
/// same through its action.
#[test]
fn b32_the_command_line_and_the_dock_ask_for_it_by_name() {
    use super::cli::{parse, work};
    use super::commands::{dispatch, WikiAction, WikiRequest};
    let words = |list: &[&str]| {
        list.iter()
            .map(|word| (*word).to_string())
            .collect::<Vec<_>>()
    };
    let parsed = parse(words(&["forget", "--dir", "/x", "--others"]).into_iter()).unwrap();
    assert!(parsed.others && parsed.action == "forget");
    let plain = parse(words(&["forget", "--dir", "/x"]).into_iter()).unwrap();
    assert!(!plain.others);
    for action in ["status", "read", "ask"] {
        let mut list = vec![action, "--dir", "/x", "--others"];
        if action == "ask" {
            list.extend(["--question", "q"]);
        }
        let refused = parse(words(&list).into_iter()).unwrap_err();
        assert!(
            refused.contains("--others goes with forget"),
            "{action}: {refused}"
        );
    }
    // The command line.
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let args = |folder: &Path, others: bool| {
        let mut list = vec!["forget", "--dir", folder.to_str().unwrap()];
        if others {
            list.push("--others");
        }
        parse(words(&list).into_iter()).unwrap()
    };
    let code = rt().block_on(work(&args(&o.f.folder, true), &mine));
    assert_eq!(code, crate::code::cli::EXIT_COMPLETED);
    assert!(manifest_of(&o, 91, &o.f.folder), "--others forgot its own");
    assert!(!manifest_of(&o, 92, &o.f.folder) && !manifest_of(&o, 93, &o.f.folder));
    // The dock: the same through its action, and the plain action is its own.
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let request = |action: WikiAction| WikiRequest {
        action,
        session_id: "s".into(),
        question: None,
    };
    let value = rt()
        .block_on(dispatch(
            &mine,
            &o.f.folder,
            &request(WikiAction::ForgetOthers),
        ))
        .unwrap();
    assert_eq!(value, serde_json::json!({"forgotten": 2, "busy": 0}));
    assert!(manifest_of(&o, 91, &o.f.folder));
    assert!(!manifest_of(&o, 92, &o.f.folder));
    let again: WikiRequest =
        serde_json::from_value(serde_json::json!({"action": "forget_others", "sessionId": "s1"}))
            .unwrap();
    assert_eq!(again.action, WikiAction::ForgetOthers);
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let value = rt()
        .block_on(dispatch(&mine, &o.f.folder, &request(WikiAction::Forget)))
        .unwrap();
    assert_eq!(value, serde_json::json!(true));
    assert!(!manifest_of(&o, 91, &o.f.folder), "forget kept its own");
    assert!(manifest_of(&o, 92, &o.f.folder), "forget took the others");
    let code = rt().block_on(work(
        &args(&o.f.folder, false),
        &ctx(&o.f, o.reader.clone(), o.embedder.clone(), 92),
    ));
    assert_eq!(code, crate::code::cli::EXIT_COMPLETED);
    assert!(
        !manifest_of(&o, 92, &o.f.folder),
        "plain forget kept its own"
    );
    assert!(
        manifest_of(&o, 93, &o.f.folder),
        "plain forget took the others"
    );
}

/// (m32i) The sentence that says how to forget them is the person's in the
/// six languages, command line included.
#[test]
fn b32_the_way_to_forget_them_is_said_in_six_languages() {
    use crate::i18n::Locale;
    let state = super::ask::State {
        other_wikis: 1,
        ..super::ask::State::default()
    };
    let said = |locale| crate::i18n::with_locale(locale, || super::ask::note_of(&state));
    let english = said(Locale::En);
    assert!(
        english.contains("To forget them, ask for it with `subrosa-code wiki forget --others`"),
        "{english}"
    );
    for (locale, words) in [
        (
            Locale::Fr,
            "Pour les oublier, demandez-le avec `subrosa-code wiki forget --others`",
        ),
        (
            Locale::De,
            "Um sie zu vergessen, fordern Sie es mit `subrosa-code wiki forget --others`",
        ),
        (
            Locale::Es,
            "Para olvidarlos, pídalo con `subrosa-code wiki forget --others`",
        ),
        (
            Locale::It,
            "Per dimenticarli, chiedilo con `subrosa-code wiki forget --others`",
        ),
        (
            Locale::PtBr,
            "Para esquecê-los, peça com `subrosa-code wiki forget --others`",
        ),
    ] {
        let note = said(locale);
        assert!(note.contains(words), "{locale:?}: {note}");
        assert!(
            !note.contains("To forget them"),
            "{locale:?}: English left: {note}"
        );
    }
    // Said only when there is something to forget.
    let none = super::ask::note_of(&super::ask::State::default());
    assert!(!none.contains("forget --others"), "{none}");
}
