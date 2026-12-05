//! The code wiki's ninth pass (lot C8.3, ADR-0144, ninth addendum): forgetting
//! the other keys' wikis is safe by construction. The code that erases was
//! the last thing the confirmation of the eighth pass found wrong, five times
//! over, all of them low: it is made so that no link, no race and no guess
//! about whose wiki is whose can take it to a file that is not the wiki's.
//!
//! - B36: nothing is erased through a link. The store's folder is opened
//!   once, and everything below is done by descriptor (`openat` with
//!   `O_NOFOLLOW`, `unlinkat`), the key folder's identity checked again
//!   under the lock.
//! - B37: a program that does not know which wiki is its own forgets none.
//! - B39: a wiki is forgotten whole or not at all (its manifest is renamed
//!   first), the lock never makes a folder, and a forgetting cut short is
//!   finished by the next forgetting or status.
//! - B40: erasing is the person's gesture, confirmed: the note does not
//!   give the command, the dock asks, the command line wants `--yes`.
//! - B38: the auditor's tests that kill the mutants the eighth pass's suite
//!   let through (any folder starting with `k`, a wiki already gone counted
//!   as forgotten, no in-process lock).
#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::key::WikiKey;
use super::pass7_tests::{ctx, ctx_key, files_of, read_folder, rt, status};
use super::pass8_tests::{manifest_of, others, Others as World};
use super::store;
use crate::domain::types::AppError;

/// A key that is never asked, named like the app's.
struct Never;

impl WikiKey for Never {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        panic!("the keychain was asked");
    }
    fn account(&self) -> Option<&'static str> {
        Some("app")
    }
}

/// Every entry under `root`, a link never followed: path to what it is, a
/// file with its bytes' length and sum.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(at) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // One separator on every system (a key is cut at its `/`).
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                let to = std::fs::read_link(&path).unwrap();
                out.insert(rel, format!("link->{}", to.display()));
            } else if meta.is_dir() {
                out.insert(rel.clone(), "dir".into());
                walk(base, &path, out);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                let sum: u64 = bytes.iter().map(|b| u64::from(*b)).sum();
                out.insert(rel, format!("file {} {sum}", bytes.len()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn dir_of(o: &World, seed: u8) -> PathBuf {
    store::dir_of(&o.f.data, &[seed; 32])
}

/// What forgetting the others does for the program that reads with key 91.
fn forget(o: &World) -> store::Others {
    let mine = ctx(o.f_ref(), o.reader.clone(), o.embedder.clone(), 91);
    rt().block_on(super::forget_others_with(&mine, &o.f.folder, true))
        .unwrap()
}

impl World {
    fn f_ref(&self) -> &super::pass7_tests::Fx {
        &self.f
    }
    /// Whether the wiki of key 91 is whole.
    fn own_whole(&self) -> bool {
        let mine = ctx(&self.f, self.reader.clone(), self.embedder.clone(), 91);
        let s = status(&mine, &self.f.folder).wiki;
        s.read
            && s.damaged_parts == 0
            && store::load(&self.f.data, &self.f.folder, mine.key.as_ref()).is_some()
    }
}

/// A folder outside the store that keeps files named as a wiki's: what a
/// link must never take the forgetting to.
fn victim(root: &Path, folder: &Path) -> PathBuf {
    let v = root.join("victim");
    std::fs::create_dir_all(&v).unwrap();
    let id = store::folder_id(folder);
    for name in [
        format!("{id}.wiki"),
        format!("{id}.state"),
        format!("{id}.abc123.part"),
        "bystander.txt".to_string(),
    ] {
        std::fs::write(v.join(name), b"VICTIM").unwrap();
    }
    v
}

/// Makes `to` stand where the folder `name` of the store was, the folder
/// itself kept beside under `aside`.
#[cfg(unix)]
fn replace_by_link(o: &World, seed: u8, to: &Path, aside: &str) -> PathBuf {
    let dir = dir_of(o, seed);
    let kept = o.f.data.join(aside);
    std::fs::rename(&dir, &kept).unwrap();
    std::os::unix::fs::symlink(to, &dir).unwrap();
    kept
}

// ---------------------------------------------------------------------------
// B36: nothing is erased through a link
// ---------------------------------------------------------------------------

/// (ninth pass, B36) A link where another key's folder was, to a folder
/// outside the store: nothing of it is erased and no lock file is made in
/// it. The eighth pass erased its three files of the wiki's name and made a
/// `.lock` there (`raw/link-foreign.json` of the audit). The link is left,
/// counted and told; the other key's real folder is forgotten as asked.
#[cfg(unix)]
#[test]
fn b36_a_link_in_place_of_another_keys_folder_to_a_foreign_folder_is_left() {
    let o = others();
    let v = victim(o.f.data.parent().unwrap(), &o.f.folder);
    let before = tree(&v);
    replace_by_link(&o, 93, &v, "aside93");
    let done = forget(&o);
    assert_eq!(
        done,
        store::Others {
            forgotten: 1,
            linked: 1,
            ..store::Others::default()
        },
        "{done:?}"
    );
    assert_eq!(
        tree(&v),
        before,
        "files outside the store were erased through a link"
    );
    assert!(o.own_whole());
    assert!(!manifest_of(&o, 92, &o.f.folder), "92's real wiki stays");
    assert!(
        o.f.data
            .join("aside93")
            .join(format!("{}.wiki", store::folder_id(&o.f.folder)))
            .is_file(),
        "the folder behind the link was touched"
    );
}

/// (ninth pass, B36) A link to the folder of the key in use: its wiki is
/// untouched, byte for byte (the eighth pass took its files from 7 to 1:
/// `raw/link-own.json`).
#[cfg(unix)]
#[test]
fn b36_a_link_in_place_of_another_keys_folder_to_the_current_keys_own_is_left() {
    let o = others();
    let own = dir_of(&o, 91);
    replace_by_link(&o, 93, &own, "aside93");
    let before = tree(&own);
    let done = forget(&o);
    assert_eq!(done.linked, 1, "{done:?}");
    assert_eq!(
        tree(&own),
        before,
        "the key in use lost files through a link"
    );
    assert!(o.own_whole(), "the wiki in use was erased through a link");
}

/// (ninth pass, B36) A link that stands where a folder was only after it
/// was listed: it is refused when the folder is opened (told as a link), not
/// followed. Without `O_NOFOLLOW` the open would follow it and the identity
/// check alone would catch it, told as a folder that went: the count of
/// links tells the two apart.
#[cfg(unix)]
#[test]
fn b36_a_folder_swapped_for_a_link_after_it_was_listed_is_refused_as_a_link() {
    let o = others();
    let own = dir_of(&o, 91);
    let before = tree(&own);
    let (data, d93) = (o.f.data.clone(), dir_of(&o, 93));
    let swapped = Arc::new(AtomicBool::new(false));
    let flag = swapped.clone();
    let target = own.clone();
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, key| {
            if step == "listed"
                && Some(key) == d93.file_name()
                && d93.is_dir()
                && !d93.is_symlink()
                && !flag.swap(true, Ordering::SeqCst)
            {
                std::fs::rename(&d93, data.join("aside93")).unwrap();
                std::os::unix::fs::symlink(&target, &d93).unwrap();
            }
            Ok(())
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert!(swapped.load(Ordering::SeqCst), "control: the swap happened");
    assert_eq!(done.linked, 1, "{done:?}");
    assert_eq!(tree(&own), before);
    assert!(o.own_whole());
}

/// (ninth pass, B36) Another real folder that took the listed folder's name
/// before it was opened is not the folder that was listed: it is left, and
/// the folder moved away is left too. Without the identity check the decoy's
/// wiki files go.
#[cfg(unix)]
#[test]
fn b36_a_folder_replaced_by_another_one_after_it_was_listed_is_left() {
    let o = others();
    let decoy = o.f.data.join("decoy");
    std::fs::create_dir_all(&decoy).unwrap();
    let id = store::folder_id(&o.f.folder);
    for name in [format!("{id}.wiki"), format!("{id}.state")] {
        std::fs::write(decoy.join(name), b"DECOY").unwrap();
    }
    let before = tree(&decoy);
    let (data, d93, moved) = (o.f.data.clone(), dir_of(&o, 93), decoy.clone());
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, key| {
            if step == "listed"
                && Some(key) == d93.file_name()
                && d93.is_dir()
                && !data.join("aside93").exists()
            {
                std::fs::rename(&d93, data.join("aside93")).unwrap();
                std::fs::rename(&moved, &d93).unwrap();
            }
            Ok(())
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert_eq!(done.forgotten, 1, "only 92's wiki goes: {done:?}");
    assert_eq!(tree(&dir_of(&o, 93)), before, "the decoy was forgotten");
    assert!(
        o.f.data
            .join("aside93")
            .join(format!("{id}.wiki"))
            .is_file(),
        "the folder moved away was forgotten"
    );
}

/// (ninth pass, B36) The identity is checked again under the lock: a folder
/// swapped for a link after it was opened and locked is not forgotten, and
/// nothing of the folder behind the link, nor of the key in use, is touched.
/// Without the second check the open folder, no longer at its name, is
/// forgotten all the same.
#[cfg(unix)]
#[test]
fn b36_a_folder_swapped_after_the_lock_is_taken_is_left_whole() {
    let o = others();
    let own = dir_of(&o, 91);
    let before = tree(&own);
    let (data, d93, target) = (o.f.data.clone(), dir_of(&o, 93), own.clone());
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, key| {
            if step == "locked" && Some(key) == d93.file_name() && d93.is_dir() && !d93.is_symlink()
            {
                std::fs::rename(&d93, data.join("aside93")).unwrap();
                std::os::unix::fs::symlink(&target, &d93).unwrap();
            }
            Ok(())
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    // Only 93's folder is swapped (the hook answers to its name alone): the
    // other key's wiki is forgotten at its own turn, 93's is left.
    assert_eq!(done.forgotten, 1, "{done:?}");
    assert_eq!(done.linked + done.failed + done.busy, 0, "{done:?}");
    assert_eq!(tree(&own), before);
    let id = store::folder_id(&o.f.folder);
    assert!(
        o.f.data
            .join("aside93")
            .join(format!("{id}.wiki"))
            .is_file(),
        "the folder that was swapped away was forgotten"
    );
}

/// (ninth pass, B36) A hundred and fifty rounds of the race the audit ran: a
/// thread swaps another key's folder for a link, to the folder of the key in
/// use or to a folder outside the store, and back, while the forgetting
/// goes. Whatever interleaves, the key in use keeps every byte and the
/// foreign folder every file.
#[cfg(unix)]
#[test]
fn b36_a_folder_swapped_for_links_while_forgetting_never_costs_a_file_outside_it() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let folder = root.path().join("repo");
    std::fs::create_dir_all(&folder).unwrap();
    let id = store::folder_id(&folder);
    let store_dir = data.join(store::DIR_NAME);
    let own = store_dir.join(store::key_dir(&[1; 32]));
    let other = store_dir.join(store::key_dir(&[2; 32]));
    let aside = store_dir.join("aside");
    let foreign = victim(root.path(), &folder);
    let foreign_before = tree(&foreign);
    for round in 0..150 {
        for dir in [&own, &other] {
            std::fs::create_dir_all(dir).unwrap();
            for name in [
                format!("{id}.wiki"),
                format!("{id}.state"),
                format!("{id}.beef{round:04}.part"),
            ] {
                std::fs::write(dir.join(name), format!("canary {round}")).unwrap();
            }
        }
        let own_before = tree(&own);
        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let (stop, own, other, aside, foreign) = (
                stop.clone(),
                own.clone(),
                other.clone(),
                aside.clone(),
                foreign.clone(),
            );
            std::thread::spawn(move || {
                let mut turn = 0;
                while !stop.load(Ordering::SeqCst) {
                    if std::fs::rename(&other, &aside).is_ok() {
                        let target = if turn % 2 == 0 { &own } else { &foreign };
                        let _ = std::os::unix::fs::symlink(target, &other);
                        std::thread::sleep(std::time::Duration::from_micros(150));
                        let _ = std::fs::remove_file(&other);
                        let _ = std::fs::rename(&aside, &other);
                        turn += 1;
                    }
                }
            })
        };
        for _ in 0..3 {
            let _ = store::forget_others(&data, &folder, &own);
        }
        stop.store(true, Ordering::SeqCst);
        swapper.join().unwrap();
        assert_eq!(
            tree(&own),
            own_before,
            "round {round}: the key in use lost a file"
        );
        assert_eq!(
            tree(&foreign),
            foreign_before,
            "round {round}: a foreign folder lost a file"
        );
        std::fs::remove_dir_all(&store_dir).unwrap();
    }
}

/// (ninth pass, B36) What the status counts: a link named like a key's
/// folder is not a wiki, and is told apart.
#[cfg(unix)]
#[test]
fn b36_the_status_counts_real_folders_and_not_links() {
    let o = others();
    let v = victim(o.f.data.parent().unwrap(), &o.f.folder);
    replace_by_link(&o, 93, &v, "aside93");
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let found = store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91)));
    assert_eq!(found.count, 1, "{found:?}");
    assert_eq!(found.linked, 1, "{found:?}");
    assert_eq!(status(&mine, &o.f.folder).wiki.other_wikis, 1);
}

// ---------------------------------------------------------------------------
// B37: without knowing its own wiki, a program forgets none
// ---------------------------------------------------------------------------

fn nothing_went(o: &World) {
    for seed in [91, 92, 93] {
        assert!(manifest_of(o, seed, &o.f.folder), "{seed}'s wiki went");
    }
    assert!(manifest_of(o, 92, &o.other_folder));
}

/// (ninth pass, B37) No key held and no pointer: the program counts its own
/// wiki among the others, so it forgets none. The eighth pass counted 3 and
/// erased 3 (`raw/blind-no-pointer.json`). The refusal says why.
#[test]
fn b37_a_program_without_a_key_or_a_pointer_forgets_nothing() {
    let o = others();
    std::fs::remove_file(o.f.data.join(store::DIR_NAME).join("app.owner")).unwrap();
    let blind = ctx_key(&o.f.data, o.reader.clone(), None, Arc::new(Never));
    let error = rt()
        .block_on(super::forget_others_with(&blind, &o.f.folder, true))
        .unwrap_err();
    assert_eq!(error.code, "code_wiki_owner_unknown");
    assert!(
        error
            .message
            .contains("does not know which of the wikis is its own"),
        "{}",
        error.message
    );
    nothing_went(&o);
}

/// (ninth pass, B37) A pointer that names a folder that is not there is no
/// pointer: the key made again left it behind.
#[test]
fn b37_a_pointer_to_a_folder_that_is_gone_is_not_known() {
    let o = others();
    std::fs::write(
        o.f.data.join(store::DIR_NAME).join("app.owner"),
        "k0000000000000000",
    )
    .unwrap();
    let blind = ctx_key(&o.f.data, o.reader.clone(), None, Arc::new(Never));
    let error = rt()
        .block_on(super::forget_others_with(&blind, &o.f.folder, true))
        .unwrap_err();
    assert_eq!(error.code, "code_wiki_owner_unknown");
    nothing_went(&o);
}

/// (ninth pass, B37) The command line and the dock refuse the same way, and
/// a key held that has no wiki yet is known all the same and forgets the
/// others (its folder is named by its key, it needs none to exist).
#[test]
fn b37_the_command_line_and_the_dock_refuse_too_and_a_key_held_is_known() {
    use super::cli::{parse, work};
    use super::commands::{dispatch, WikiAction, WikiRequest};
    let o = others();
    std::fs::remove_file(o.f.data.join(store::DIR_NAME).join("app.owner")).unwrap();
    let blind = ctx_key(&o.f.data, o.reader.clone(), None, Arc::new(Never));
    let list = [
        "forget",
        "--dir",
        o.f.folder.to_str().unwrap(),
        "--others",
        "--yes",
    ];
    let args = parse(list.iter().map(|word| (*word).to_string())).unwrap();
    assert_eq!(
        rt().block_on(work(&args, &blind)),
        crate::code::cli::EXIT_FAILED
    );
    let request = WikiRequest {
        action: WikiAction::ForgetOthers,
        session_id: "s".into(),
        question: None,
        confirmed: true,
    };
    assert!(rt()
        .block_on(dispatch(&blind, &o.f.folder, &request))
        .is_err());
    nothing_went(&o);
    // A key held with no wiki of its own.
    let fresh = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 94);
    let done = rt()
        .block_on(super::forget_others_with(&fresh, &o.f.folder, true))
        .unwrap();
    assert_eq!(done.forgotten, 3, "{done:?}");
}

// ---------------------------------------------------------------------------
// B39: whole or not at all, and never a folder made
// ---------------------------------------------------------------------------

/// The files of this folder's wiki that remain in a key's folder, the lock
/// aside.
fn left(o: &World, seed: u8) -> Vec<String> {
    let id = store::folder_id(&o.f.folder);
    files_of(&dir_of(o, seed))
        .into_keys()
        .filter(|name| name.contains(&id) && !name.ends_with(".lock"))
        .collect()
}

/// (ninth pass, B39) A forgetting cut short just after the manifest was
/// renamed leaves no wiki: no reader sees one, and the parts that remain are
/// cleared by the next status of the folder's own key (92) or the next
/// forgetting (93). The eighth pass could stop between its removals, the
/// manifest last, and leave a wiki missing its parts.
#[cfg(unix)]
#[test]
fn b39_a_forgetting_cut_after_the_rename_leaves_none_and_the_next_one_finishes_it() {
    let o = others();
    let id = store::folder_id(&o.f.folder);
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(|step, _key| {
            if step == "renamed" {
                Err("cut".into())
            } else {
                Ok(())
            }
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert_eq!(done.failed, 2, "{done:?}");
    assert_eq!(done.forgotten, 0, "{done:?}");
    for seed in [92u8, 93] {
        assert!(
            !manifest_of(&o, seed, &o.f.folder),
            "{seed}: a manifest is left"
        );
        let names = left(&o, seed);
        assert!(
            names.contains(&format!(".forgetting-{id}")),
            "{seed}: the cut leaves its mark: {names:?}"
        );
        assert!(
            names.len() >= 3,
            "{seed}: the parts are still there: {names:?}"
        );
    }
    // The key's own status finishes its folder.
    let c92 = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 92);
    assert!(!status(&c92, &o.f.folder).wiki.read);
    assert_eq!(
        left(&o, 92),
        Vec::<String>::new(),
        "the status left it unfinished"
    );
    assert!(
        manifest_of(&o, 92, &o.other_folder),
        "another folder's wiki went"
    );
    // The next forgetting of the others finishes the other one's.
    assert!(left(&o, 93).len() >= 3);
    // No wiki is kept, but the remains are cleared by the confirmed gesture
    // and counted as what it removed (C8.3 fin, B41).
    let done = forget(&o);
    assert_eq!(
        done,
        store::Others {
            forgotten: 1,
            ..store::Others::default()
        },
        "{done:?}"
    );
    assert_eq!(left(&o, 93), Vec::<String>::new());
    assert_eq!(forget(&o), store::Others::default());
    assert!(o.own_whole());
}

/// (ninth pass, B39) A forgetting cut short in the middle of the clearing:
/// the state is gone, the parts and the mark remain, and the next one
/// finishes. The wiki is none all along.
#[cfg(unix)]
#[test]
fn b39_a_forgetting_cut_in_the_clearing_is_finished_by_the_next() {
    let o = others();
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(|step, _key| {
            if step == "state" {
                Err("cut".into())
            } else {
                Ok(())
            }
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert_eq!(done.failed, 2, "{done:?}");
    for seed in [92u8, 93] {
        let names = left(&o, seed);
        assert!(
            !names.iter().any(|name| name.ends_with(".state")),
            "{names:?}"
        );
        assert!(
            names.iter().any(|name| name.ends_with(".part")),
            "{names:?}"
        );
        assert!(!manifest_of(&o, seed, &o.f.folder));
    }
    forget(&o);
    for seed in [92u8, 93] {
        assert_eq!(left(&o, seed), Vec::<String>::new());
    }
}

/// (ninth pass, B39) A wiki kept again at the place where a forgetting was
/// cut short is not touched by finishing that forgetting: only the mark
/// goes, not the parts beside it, which are the new wiki's.
#[cfg(unix)]
#[test]
fn b39_finishing_a_cut_forgetting_never_takes_the_parts_of_a_wiki_kept_since() {
    let o = others();
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(|step, _key| {
            if step == "renamed" {
                Err("cut".into())
            } else {
                Ok(())
            }
        })),
    );
    forget(&o);
    store::on_forget_step(&o.f.folder, None);
    let c92 = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 92);
    read_folder(&c92, &o.f.folder).unwrap();
    assert!(manifest_of(&o, 92, &o.f.folder), "control: kept again");
    let s = status(&c92, &o.f.folder).wiki;
    assert!(s.read && s.damaged_parts == 0, "{s:?}");
    let id = store::folder_id(&o.f.folder);
    // A status finishes the cut forgetting under the wiki's lock. It waits
    // out a spawned child's copy of the lock's descriptor for a moment
    // (`store::forget`, `LOCK_TRANSIENT`); on a machine loaded past that
    // moment it is Busy, so it is asked again until the mark is gone.
    crate::test_settle::until("the mark is cleared", || {
        let _ = status(&c92, &o.f.folder);
        !left(&o, 92).contains(&format!(".forgetting-{id}"))
    });
    assert!(
        !left(&o, 92).contains(&format!(".forgetting-{id}")),
        "the mark is cleared"
    );
    let again = status(&c92, &o.f.folder).wiki;
    assert!(again.read && again.damaged_parts == 0, "{again:?}");
    assert!(
        store::load(&o.f.data, &o.f.folder, c92.key.as_ref()).is_some_and(|w| w.damaged_parts == 0),
        "the wiki kept since lost parts to the finishing"
    );
}

/// (test hygiene, 2026-12-05) A wiki's lock that reads as held for an
/// instant is not another process's: a process this one spawns while the
/// lock is let go carries a copy of its descriptor from its fork to its
/// `exec`. The forgetting waits that moment out and goes through; a lock
/// held past it is still Busy (`b32_a_wiki_another_process_is_writing_is_left_and_counted`).
#[cfg(unix)]
#[test]
fn a_lock_let_go_within_an_instant_is_not_another_process_s() {
    let o = others();
    let d93 = dir_of(&o, 93);
    let held = store::try_lock(&d93, &o.f.folder)
        .unwrap()
        .expect("control: the lock is taken");
    let slot = Arc::new(Mutex::new(Some(held)));
    let (hand, released) = (slot.clone(), Arc::new(AtomicBool::new(false)));
    let flag = released.clone();
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, key| {
            // Right before the lock is asked for: it is let go a moment
            // later, as a spawned child's copy is.
            if step == "opened" && Some(key) == d93.file_name() {
                if let Some(lock) = hand.lock().unwrap().take() {
                    let flag = flag.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        flag.store(true, Ordering::SeqCst);
                        drop(lock);
                    });
                }
            }
            Ok(())
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert!(slot.lock().unwrap().is_none(), "control: the hook ran");
    assert_eq!(
        done,
        store::Others {
            forgotten: 2,
            ..store::Others::default()
        },
        "a lock let go within an instant was counted another process's"
    );
    assert!(released.load(Ordering::SeqCst), "control: it was let go");
    assert!(!manifest_of(&o, 93, &o.f.folder));
    assert!(o.own_whole());
}

/// (ninth pass, B39) A key's folder that goes while the forgetting runs is
/// not made again by the lock (the eighth pass recreated it:
/// `raw/vanished.json`), and the others are forgotten all the same. Its own
/// forgetting, for a key whose folder is not there, makes none either.
#[test]
fn b39_a_key_folder_that_vanishes_is_not_made_again() {
    let o = others();
    let d93 = dir_of(&o, 93);
    let gone = d93.clone();
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, _key| {
            if step == "listed" && gone.is_dir() {
                std::fs::remove_dir_all(&gone).unwrap();
            }
            Ok(())
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    // 92 comes first (sorted) and is forgotten; the hook removed 93 at its
    // listing, or 92 at its own: whichever it was, the other is forgotten
    // and no folder was made.
    assert_eq!(done.failed, 0, "{done:?}");
    assert!(done.forgotten <= 1, "{done:?}");
    let vanished: Vec<u8> = [92u8, 93]
        .into_iter()
        .filter(|seed| !dir_of(&o, *seed).exists())
        .collect();
    assert_eq!(
        vanished.len(),
        1,
        "one folder went and none came back: {vanished:?}"
    );
    // A key with no folder at all forgets its wiki without making one.
    let fresh = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 95);
    store::remember_owner(&o.f.data, "app", &[95; 32]).unwrap();
    let own = dir_of(&o, 95);
    assert!(!own.exists());
    assert!(!rt()
        .block_on(super::forget_with(&fresh, &o.f.folder))
        .unwrap());
    assert!(
        !own.exists(),
        "forgetting made the folder of a key that had none"
    );
}

/// (ninth pass, B39 and B38) A wiki that is already gone when the lock is
/// taken is not counted as forgotten, and does not stop the others.
#[test]
fn b39_a_wiki_that_went_before_the_lock_is_not_counted() {
    let o = others();
    let id = store::folder_id(&o.f.folder);
    let (d92, d93) = (dir_of(&o, 92), dir_of(&o, 93));
    let locks = Arc::new(AtomicUsize::new(0));
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, _key| {
            // 92 is listed first; its manifest goes just before its lock.
            if step == "opened" && locks.fetch_add(1, Ordering::SeqCst) == 0 {
                std::fs::remove_file(d92.join(format!("{id}.wiki"))).unwrap();
            }
            let _ = &d93;
            Ok(())
        })),
    );
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert_eq!(
        done.forgotten, 1,
        "a wiki already gone was counted: {done:?}"
    );
    assert_eq!(done.failed, 0, "{done:?}");
}

// ---------------------------------------------------------------------------
// B40: erasing is the person's gesture, and confirmed
// ---------------------------------------------------------------------------

/// (ninth pass, B40) The sentence the model reads gives no command: it says
/// the person can forget the other wikis from the dock, in six languages.
#[test]
fn b40_the_note_does_not_give_the_command_that_erases() {
    use crate::i18n::Locale;
    let state = super::ask::State {
        other_wikis: 1,
        ..super::ask::State::default()
    };
    let said = |locale| crate::i18n::with_locale(locale, || super::ask::note_of(&state));
    for (locale, words) in [
        (
            Locale::En,
            "The person can forget them from the dock of Code mode",
        ),
        (
            Locale::Fr,
            "La personne peut les oublier depuis le dock du mode Code",
        ),
        (
            Locale::De,
            "Die Person kann sie über das Dock des Code-Modus vergessen",
        ),
        (
            Locale::Es,
            "La persona puede olvidarlos desde el dock del modo Code",
        ),
        (
            Locale::It,
            "La persona può dimenticarli dal dock della modalità Code",
        ),
        (
            Locale::PtBr,
            "A pessoa pode esquecê-los pelo dock do modo Code",
        ),
    ] {
        let note = said(locale);
        assert!(note.contains(words), "{locale:?}: {note}");
        for command in ["subrosa-code", "--others", "--yes", "wiki forget"] {
            assert!(
                !note.contains(command),
                "{locale:?}: the note gives the command: {note}"
            );
        }
    }
    let none = super::ask::note_of(&super::ask::State::default());
    assert!(!none.contains("dock of Code mode"), "{none}");
}

/// (ninth pass, B40) Without the person's yes nothing is erased: the library
/// call, the dock's request (no `confirmed`) and the command line (no
/// `--yes`, no terminal) all refuse and name why; with it they forget.
#[test]
fn b40_nothing_is_erased_without_a_yes() {
    use super::cli::{parse, work};
    use super::commands::{dispatch, WikiAction, WikiRequest};
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let error = rt()
        .block_on(super::forget_others_with(&mine, &o.f.folder, false))
        .unwrap_err();
    assert_eq!(error.code, "code_wiki_unconfirmed");
    // The dock: a request that does not say the person confirmed.
    let bare: WikiRequest =
        serde_json::from_value(serde_json::json!({"action": "forget_others", "sessionId": "s1"}))
            .unwrap();
    assert!(!bare.confirmed);
    assert_eq!(bare.action, WikiAction::ForgetOthers);
    assert!(rt().block_on(dispatch(&mine, &o.f.folder, &bare)).is_err());
    // The command line, run where nobody can be asked.
    let list = ["forget", "--dir", o.f.folder.to_str().unwrap(), "--others"];
    let args = parse(list.iter().map(|word| (*word).to_string())).unwrap();
    assert!(!args.yes);
    assert_eq!(
        rt().block_on(work(&args, &mine)),
        crate::code::cli::EXIT_FAILED,
        "stdin is not a terminal here"
    );
    nothing_went(&o);
    // With the yes, each does it.
    let said: WikiRequest = serde_json::from_value(
        serde_json::json!({"action": "forget_others", "sessionId": "s1", "confirmed": true}),
    )
    .unwrap();
    rt().block_on(dispatch(&mine, &o.f.folder, &said)).unwrap();
    assert!(!manifest_of(&o, 92, &o.f.folder) && !manifest_of(&o, 93, &o.f.folder));
    assert!(manifest_of(&o, 91, &o.f.folder));
    // `--yes` goes with `--others` only.
    let list = ["forget", "--dir", "/x", "--yes"];
    let refused = parse(list.iter().map(|word| (*word).to_string())).unwrap_err();
    assert!(
        refused.contains("--yes goes with forget --others"),
        "{refused}"
    );
}

/// (ninth pass, B40) At a terminal the person is told how many wikis and how
/// many bytes before anything goes, and only a yes forgets: no, an empty
/// line and an end of input are refusals.
#[test]
fn b40_a_terminal_is_asked_how_many_and_how_much_and_only_yes_forgets() {
    use super::cli::{confirmed, parse};
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let found = store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91)));
    assert_eq!(found.count, 2);
    let expected: u64 = [92u8, 93]
        .iter()
        .flat_map(|seed| {
            let id = store::folder_id(&o.f.folder);
            files_of(&dir_of(&o, *seed))
                .into_iter()
                .filter(move |(name, _)| name.starts_with(&id) && !name.ends_with(".lock"))
                .map(|(_, bytes)| bytes.len() as u64)
        })
        .sum();
    assert_eq!(found.bytes, expected, "the size told is what they take");
    assert_eq!(
        status(&mine, &o.f.folder).wiki.other_bytes,
        expected,
        "the status tells the size too"
    );
    let list = ["forget", "--dir", o.f.folder.to_str().unwrap(), "--others"];
    let args = parse(list.iter().map(|word| (*word).to_string())).unwrap();
    let ask = |args: &super::cli::WikiArgs, line: &str, terminal: bool| {
        let mut asked: Vec<u8> = Vec::new();
        let answer = confirmed(args, &mine, &mut line.as_bytes(), &mut asked, terminal);
        (answer, String::from_utf8(asked).unwrap())
    };
    let (answer, asked) = ask(&args, "yes\n", true);
    assert!(answer.unwrap());
    assert!(asked.contains("2 other wiki(s)"), "{asked}");
    assert!(asked.contains(&format!("{expected} bytes")), "{asked}");
    for no in ["no\n", "\n", "", "nope\n", "yes please\n"] {
        assert!(!ask(&args, no, true).0.unwrap(), "{no:?}");
    }
    assert!(ask(&args, "Y\n", true).0.unwrap());
    // A script is not asked, and says it needs `--yes`.
    let (answer, asked) = ask(&args, "yes\n", false);
    assert_eq!(answer.unwrap_err().code, "code_wiki_unconfirmed");
    assert_eq!(asked, "");
    // `--yes` is the yes already.
    let mut with_yes = args.clone();
    with_yes.yes = true;
    let (answer, asked) = ask(&with_yes, "", false);
    assert!(answer.unwrap());
    assert_eq!(asked, "");
    nothing_went(&o);
}

// ---------------------------------------------------------------------------
// B38: the auditor's tests, in the suite
// ---------------------------------------------------------------------------

/// (g3, g1) Forgetting the others removes this folder's wiki files and
/// nothing else of the other keys' folders (their locks stay), and nothing
/// of what only looks like a key's folder: twelve names that are not a key's
/// (wrong length, case, a suffix, a leading space), a file named like a key
/// folder, a real-looking key folder that keeps only another folder's wiki,
/// a stray manifest in the data folder.
#[test]
fn b38_lookalike_names_and_other_files_are_never_touched() {
    let o = others();
    let store_dir = o.f.data.join(store::DIR_NAME);
    let id = store::folder_id(&o.f.folder);
    let manifest = std::fs::read(dir_of(&o, 92).join(format!("{id}.wiki"))).unwrap();
    for name in [
        "k0123456789abcdeF",
        "k0123456789abcde",
        "k0123456789abcdef0",
        "k0123456789abcdex",
        "0123456789abcdef",
        "k0123456789abcdef.bak",
        "kdeadbeefdeadbeef.old",
        "K0123456789abcdef",
        " k0123456789abcdef",
        "k0123456789abcdef ",
        ".k0123456789abcdef",
        "k0123456789abcdef.",
    ] {
        let d = store_dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{id}.wiki")), &manifest).unwrap();
        std::fs::write(d.join(format!("{id}.state")), b"x").unwrap();
    }
    std::fs::write(store_dir.join("k1111111111111111"), b"i am a file").unwrap();
    let d2 = store_dir.join("k2222222222222222");
    std::fs::create_dir_all(&d2).unwrap();
    let other_id = store::folder_id(&o.other_folder);
    std::fs::write(d2.join(format!("{other_id}.wiki")), b"other folder").unwrap();
    std::fs::write(o.f.data.join(format!("{id}.wiki")), b"stray").unwrap();
    std::fs::write(store_dir.join("cli.owner"), store::key_dir(&[93; 32])).unwrap();
    let before = tree(&o.f.data);
    let found = store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91)));
    assert_eq!(found.count, 2, "a lookalike was counted: {found:?}");
    let done = forget(&o);
    let after = tree(&o.f.data);
    assert_eq!(done.forgotten, 2, "{done:?}");
    let gone: Vec<&String> = before.keys().filter(|k| !after.contains_key(*k)).collect();
    let (k92, k93) = (store::key_dir(&[92; 32]), store::key_dir(&[93; 32]));
    for key in &gone {
        assert!(
            key.contains(&k92) || key.contains(&k93),
            "a lookalike or a foreign entry went: {key}"
        );
        let name = key.rsplit('/').next().unwrap();
        assert!(
            name.starts_with(&id),
            "something else than the wiki went: {key}"
        );
        assert!(!name.ends_with(".lock"), "a lock file went: {key}");
    }
    for (key, value) in &after {
        assert_eq!(
            before.get(key),
            Some(value),
            "something appeared or changed: {key}"
        );
    }
    assert!(o.own_whole());
    assert!(manifest_of(&o, 92, &o.other_folder));
}

/// (g9) The forgetting waits for the folder's lock inside the process, as a
/// reading, a question and a status do: while another task holds it,
/// forgetting does not run, and once it is given back it does. (The file
/// lock alone would let a second forgetting in this process see the first's
/// wiki as busy.)
#[test]
fn b38_forgetting_waits_for_the_folders_lock_inside_the_process() {
    let o = others();
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    let folder = o.f.folder.canonicalize().unwrap();
    let held = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    rt().block_on(async {
        let lock = super::folder_lock(&folder);
        let guard = lock.lock().await;
        let waiting = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            super::forget_others_with(&mine, &folder, true),
        )
        .await;
        assert!(waiting.is_err(), "it ran while the folder's lock was held");
        held.lock().unwrap().push("waited");
        drop(guard);
        let done = super::forget_others_with(&mine, &folder, true)
            .await
            .unwrap();
        assert_eq!(done.forgotten, 2, "{done:?}");
    });
    assert_eq!(held.lock().unwrap().len(), 1);
}

/// (g4) Two forgettings together never see each other's wiki as busy: both
/// finish with the two others forgotten between them, none failing, the key
/// in use whole.
#[test]
fn b38_two_forgettings_at_once_forget_each_wiki_once() {
    for round in 0..20 {
        let o = others();
        let mine = Arc::new(ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91));
        let folder = o.f.folder.clone();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let (mine, folder, barrier) = (mine.clone(), folder.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    rt().block_on(super::forget_others_with(&mine, &folder, true))
                })
            })
            .collect();
        let results: Vec<store::Others> = handles
            .into_iter()
            .map(|handle| handle.join().unwrap().unwrap())
            .collect();
        let forgotten: usize = results.iter().map(|r| r.forgotten).sum();
        let busy: usize = results.iter().map(|r| r.busy).sum();
        let failed: usize = results.iter().map(|r| r.failed).sum();
        assert_eq!(
            (forgotten, busy, failed),
            (2, 0, 0),
            "round {round}: {results:?}"
        );
        assert!(o.own_whole(), "round {round}");
    }
}

// ---------------------------------------------------------------------------
// The end of the lot (C8.3 fin): B41 and B44
// ---------------------------------------------------------------------------

/// Cuts every forgetting at `step`, as a crash would (the hook is removed by
/// the caller).
fn cut_every_forgetting_at(o: &World, step: &'static str) {
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |label, _key| {
            if label == step {
                Err("cut".into())
            } else {
                Ok(())
            }
        })),
    );
}

/// (B41) What a forgetting of ANOTHER key's wiki cut short leaves (its mark,
/// its state, its parts) is no wiki, but it is counted, told by the status
/// and cleared by the same confirmed gesture as a wiki, never without it. The
/// ninth pass counted manifests only: the dock offered nothing and the
/// remains stayed until a wiki of the folder came to be forgotten again.
#[cfg(unix)]
#[test]
fn b41_the_remains_of_a_cut_forgetting_of_another_key_are_counted_and_cleared_when_confirmed() {
    let o = others();
    cut_every_forgetting_at(&o, "renamed");
    let cut = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert_eq!(cut.failed, 2, "{cut:?}");
    for seed in [92u8, 93] {
        assert!(!manifest_of(&o, seed, &o.f.folder), "{seed}: a manifest");
        assert!(left(&o, seed).len() >= 3, "{seed}: no remains");
    }
    // Counted, with what they take, and told by the status (the dock's
    // button shows on this count).
    let found = store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91)));
    assert_eq!(found.count, 2, "{found:?}");
    let kept: u64 = [92u8, 93]
        .iter()
        .map(|seed| {
            let id = store::folder_id(&o.f.folder);
            files_of(&dir_of(&o, *seed))
                .iter()
                .filter(|(name, _)| name.contains(&id) && !name.ends_with(".lock"))
                .map(|(_, bytes)| bytes.len() as u64)
                .sum::<u64>()
        })
        .sum();
    assert_eq!(found.bytes, kept, "the bytes told are the remains' bytes");
    let mine = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    assert_eq!(status(&mine, &o.f.folder).wiki.other_wikis, 2);
    // A status of this key never touches another key's folder.
    assert!(left(&o, 92).len() >= 3 && left(&o, 93).len() >= 3);
    // Without the person's yes, nothing goes.
    let before = tree(&o.f.data);
    let refused = rt().block_on(super::forget_others_with(&mine, &o.f.folder, false));
    assert!(refused.is_err());
    assert_eq!(
        tree(&o.f.data),
        before,
        "an unconfirmed gesture removed something"
    );
    // With it, the remains are cleared as a wiki is, and counted so.
    let done = forget(&o);
    assert_eq!(done.forgotten, 2, "{done:?}");
    assert_eq!((done.failed, done.busy, done.linked), (0, 0, 0), "{done:?}");
    for seed in [92u8, 93] {
        assert_eq!(left(&o, seed), Vec::<String>::new(), "{seed}");
    }
    assert_eq!(
        store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91))).count,
        0
    );
    assert!(
        manifest_of(&o, 92, &o.other_folder),
        "another folder's wiki"
    );
    assert!(o.own_whole());
}

/// (B41) A mark that is a link is remains too, and clearing it removes the
/// link and never its target.
#[cfg(unix)]
#[test]
fn b41_a_mark_that_is_a_link_is_cleared_and_its_target_is_left() {
    let o = others();
    let id = store::folder_id(&o.f.folder);
    let d93 = dir_of(&o, 93);
    for name in left(&o, 93) {
        std::fs::remove_file(d93.join(name)).unwrap();
    }
    let v = victim(o.f.data.parent().unwrap(), &o.f.folder);
    let target = v.join(format!("{id}.wiki"));
    std::os::unix::fs::symlink(&target, d93.join(format!(".forgetting-{id}"))).unwrap();
    let before = tree(&v);
    let found = store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91)));
    assert_eq!(found.count, 2, "{found:?}");
    let done = forget(&o);
    assert_eq!(done.forgotten, 2, "{done:?}");
    assert_eq!(left(&o, 93), Vec::<String>::new());
    assert_eq!(tree(&v), before, "the target of the link was touched");
    assert!(o.own_whole());
}

/// (B41) The folder's own forgetting still says nothing was kept when it
/// only cleared remains: `false`, as before.
#[cfg(unix)]
#[test]
fn b41_clearing_the_remains_of_the_own_folder_says_nothing_was_kept() {
    let o = others();
    cut_every_forgetting_at(&o, "renamed");
    let own = ctx(&o.f, o.reader.clone(), o.embedder.clone(), 91);
    assert!(rt()
        .block_on(super::forget_with(&own, &o.f.folder))
        .is_err());
    store::on_forget_step(&o.f.folder, None);
    assert!(left(&o, 91).len() >= 3, "the cut left no remains");
    let said = rt()
        .block_on(super::forget_with(&own, &o.f.folder))
        .unwrap();
    assert!(!said, "remains were told as a wiki forgotten");
    assert_eq!(left(&o, 91), Vec::<String>::new());
}

/// (B44, h5) The lock file of another key's folder is a link: it is never
/// followed (no `O_NOFOLLOW` would make a file where it points, or write to
/// the one there). The folder is counted failed, the other is forgotten.
#[cfg(unix)]
#[test]
fn b44_a_lock_file_that_is_a_link_is_never_followed() {
    for dangling in [true, false] {
        let o = others();
        let id = store::folder_id(&o.f.folder);
        let outside = o.f.data.parent().unwrap().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let foreign = outside.join("foreign.lock");
        if !dangling {
            std::fs::write(&foreign, b"FOREIGN").unwrap();
        }
        let lock = dir_of(&o, 92).join(format!("{id}.lock"));
        let _ = std::fs::remove_file(&lock);
        std::os::unix::fs::symlink(&foreign, &lock).unwrap();
        let own = tree(&dir_of(&o, 91));
        let done = forget(&o);
        if dangling {
            assert!(!foreign.exists(), "a file was made through the link");
        } else {
            assert_eq!(std::fs::read(&foreign).unwrap(), b"FOREIGN");
        }
        assert_eq!((done.forgotten, done.failed), (1, 1), "{done:?}");
        assert!(
            manifest_of(&o, 92, &o.f.folder),
            "the wiki behind the link went"
        );
        assert!(!manifest_of(&o, 93, &o.f.folder));
        assert_eq!(tree(&dir_of(&o, 91)), own);
        assert!(o.own_whole());
    }
}

/// (B44, m1d) A link is listed, then a real folder takes its place before
/// it is opened: the listing refused a link, so it is counted as one, and
/// nothing is touched. Without the refusal at the listing the open would
/// find a real folder, which is not the entry listed: the same safety, but
/// told as a folder that went. The two layers are not equivalent for the
/// count, and this is the test that tells them apart. (The swap runs at the
/// step `listed`, which a link refused at the listing never reaches: it is
/// there for the code that lets a link through, and never fires otherwise.)
#[cfg(unix)]
#[test]
fn b44_a_link_listed_and_then_replaced_by_a_real_folder_is_counted_as_a_link() {
    let o = others();
    let v = victim(o.f.data.parent().unwrap(), &o.f.folder);
    let aside = replace_by_link(&o, 93, &v, "aside93");
    let d93 = dir_of(&o, 93);
    let (back, gone) = (aside, d93);
    let swapped = Arc::new(AtomicBool::new(false));
    let flag = swapped.clone();
    store::on_forget_step(
        &o.f.folder,
        Some(Box::new(move |step, key| {
            if step == "listed"
                && Some(key) == gone.file_name()
                && !flag.swap(true, Ordering::SeqCst)
            {
                std::fs::remove_file(&gone).unwrap();
                std::fs::rename(&back, &gone).unwrap();
            }
            Ok(())
        })),
    );
    let (victim_before, own_before) = (tree(&v), tree(&dir_of(&o, 91)));
    let done = forget(&o);
    store::on_forget_step(&o.f.folder, None);
    assert_eq!(
        tree(&v),
        victim_before,
        "a file outside the store was touched"
    );
    assert_eq!(tree(&dir_of(&o, 91)), own_before);
    assert_eq!(
        done.linked,
        1,
        "told as something else than a link (swapped: {}): {done:?}",
        swapped.load(Ordering::SeqCst)
    );
    assert_eq!(done.forgotten, 1, "{done:?}");
    assert!(o.own_whole());
}

// ---------------------------------------------------------------------------
// Windows (C8.3 fin): the store is worked by path there, and a junction is
// what an attacker can make without a privilege
// ---------------------------------------------------------------------------

/// Makes a directory junction at `link` to `target` (`mklink /J` needs no
/// privilege, unlike a symbolic link).
#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "mklink /J failed: {}",
        String::from_utf8_lossy(&made.stdout)
    );
}

/// (Windows) A junction where another key's folder was is left, counted as
/// a link and told, and what it points at is not touched: the folder of a
/// key is looked at without following a reparse point, and one that is
/// found to be one is never opened. The current key's own wiki stays whole,
/// and the real folder of the other key that is not a junction is forgotten
/// as asked.
#[cfg(windows)]
#[test]
fn b36_a_junction_in_place_of_another_keys_folder_is_left_and_counted() {
    let o = others();
    let v = victim(o.f.data.parent().unwrap(), &o.f.folder);
    let d93 = dir_of(&o, 93);
    let kept = o.f.data.join("aside93");
    std::fs::rename(&d93, &kept).unwrap();
    junction(&d93, &v);
    let (victim_before, own_before) = (tree(&v), tree(&dir_of(&o, 91)));
    let found = store::others_found(&o.f.data, &o.f.folder, Some(&dir_of(&o, 91)));
    assert_eq!((found.count, found.linked), (1, 1), "{found:?}");
    let done = forget(&o);
    assert_eq!(
        (done.forgotten, done.linked, done.failed),
        (1, 1, 0),
        "{done:?}"
    );
    assert_eq!(
        tree(&v),
        victim_before,
        "what the junction leads to was touched"
    );
    assert_eq!(tree(&dir_of(&o, 91)), own_before);
    assert!(o.own_whole());
    assert!(
        manifest_of(&o, 92, &o.other_folder),
        "another folder's wiki went"
    );
    assert!(
        !files_of(&kept).is_empty(),
        "the folder the junction replaced was touched"
    );
}
