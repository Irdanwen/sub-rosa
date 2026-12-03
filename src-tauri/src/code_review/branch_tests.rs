//! The fork of a chat in Code mode follows its source's run (lot X2, second
//! pass, ADR-0153 addendum).

use super::*;

const SOURCE: &str = "20261201_090000_c0de01";
const FORK: &str = "20261201_090500_fork01";
const TWIG: &str = "20261201_091000_twig01";
const OTHER: &str = "20261201_080000_other1";

fn data() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn code_mode(data_dir: &Path, session: &str, run: &str) {
    super::super::write_timeline_record_for_tests(data_dir, session, run, Path::new("/p"));
}

#[test]
fn a_fork_of_a_chat_in_code_mode_follows_its_run() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    assert!(adopt(data.path(), SOURCE, FORK).unwrap());
    let followed = followed(data.path(), FORK).unwrap();
    assert_eq!(followed.source, SOURCE);
    assert_eq!(followed.run_id, "run_aa");
    assert_eq!(root_of(data.path(), FORK), SOURCE);
    // It reads and writes the review of its source, the same folder and run.
    assert_eq!(
        super::super::record_in(data.path(), FORK),
        super::super::record_in(data.path(), SOURCE)
    );
    assert_eq!(
        super::super::store_in(data.path(), FORK),
        super::super::store_in(data.path(), SOURCE)
    );
}

#[test]
fn a_fork_of_a_fork_follows_the_same_run_not_a_chain() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    assert!(adopt(data.path(), FORK, TWIG).unwrap());
    assert_eq!(root_of(data.path(), TWIG), SOURCE);
    assert_eq!(
        of_run(data.path(), SOURCE, "run_aa"),
        [FORK.to_string(), TWIG.to_string()]
    );
}

#[test]
fn a_fork_of_a_chat_that_is_not_in_code_mode_records_nothing() {
    let data = data();
    assert!(!adopt(data.path(), SOURCE, FORK).unwrap());
    assert!(!dir(data.path()).exists());
    assert_eq!(root_of(data.path(), FORK), FORK);
}

#[test]
fn a_fork_means_nothing_once_its_source_left_the_run() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    // Another run on the same chat: the fork is not on it.
    code_mode(data.path(), SOURCE, "run_bb");
    assert_eq!(root_of(data.path(), FORK), FORK);
    // Its record is still the run's, for a home being given back.
    assert_eq!(of_run(data.path(), SOURCE, "run_aa"), [FORK.to_string()]);
    assert!(of_run(data.path(), SOURCE, "run_bb").is_empty());
    // Code mode off: nothing follows.
    std::fs::remove_dir_all(data.path().join("code-review")).unwrap();
    assert!(followed(data.path(), FORK).is_none());
}

#[test]
fn a_chat_with_a_code_mode_of_its_own_is_nobodys_fork() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    code_mode(data.path(), FORK, "run_ff");
    assert!(!adopt(data.path(), SOURCE, FORK).unwrap());
    assert_eq!(root_of(data.path(), FORK), FORK);
    // Nor a mark made before it had one.
    let data = self::data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    code_mode(data.path(), FORK, "run_ff");
    assert_eq!(root_of(data.path(), FORK), FORK);
}

#[test]
fn a_chat_is_never_its_own_fork_and_ids_are_checked() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    assert!(!adopt(data.path(), SOURCE, SOURCE).unwrap());
    assert!(!adopt(data.path(), SOURCE, "bad\nid").unwrap());
    assert!(!adopt(data.path(), SOURCE, " ").unwrap());
}

#[test]
fn one_run_keeps_a_bounded_number_of_forks() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    for n in 0..MAX_BRANCHES {
        assert!(adopt(data.path(), SOURCE, &format!("20261201_1000{n:02}_f")).unwrap());
    }
    let refused = adopt(data.path(), SOURCE, "20261201_109999_f").unwrap_err();
    assert_eq!(refused.code, "code_branch_limit");
    // A fork already kept is recorded again without counting twice.
    assert!(adopt(data.path(), SOURCE, "20261201_100000_f").unwrap());
}

#[test]
fn the_forks_of_a_run_are_forgotten_with_it() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    code_mode(data.path(), OTHER, "run_zz");
    adopt(data.path(), OTHER, TWIG).unwrap();
    forget_run(data.path(), "run_aa");
    assert!(of_run(data.path(), SOURCE, "run_aa").is_empty());
    assert_eq!(of_run(data.path(), OTHER, "run_zz"), [TWIG.to_string()]);
}

#[test]
fn a_damaged_mark_follows_nothing() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    let path = file(data.path(), FORK).unwrap();
    std::fs::write(&path, b"{ not json").unwrap();
    assert_eq!(root_of(data.path(), FORK), FORK);
}

/// Writes a mark by hand, as the file of `branch` (what a copy or a forgery
/// would leave), bypassing `adopt`'s own checks.
fn write_mark(data_dir: &Path, file_of: &str, mark: &Mark) {
    std::fs::create_dir_all(dir(data_dir)).unwrap();
    std::fs::write(
        file(data_dir, file_of).unwrap(),
        serde_json::to_vec(mark).unwrap(),
    )
    .unwrap();
}

/// A mark is the file of the branch it names: the same file copied under
/// another chat's name follows nothing, so a chat cannot be sent to a run by
/// a copied record.
#[test]
fn a_mark_copied_under_another_chats_name_follows_nothing() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    let copied: Mark = read(&file(data.path(), FORK).unwrap()).unwrap();
    write_mark(data.path(), TWIG, &copied);
    assert!(followed(data.path(), TWIG).is_none());
    assert_eq!(root_of(data.path(), TWIG), TWIG);
    // The fork it was made for still follows.
    assert_eq!(root_of(data.path(), FORK), SOURCE);
}

/// More marks than the limit (written by hand, past `adopt`'s refusal) are
/// carried at most 16 at a time: a run's export has a ceiling.
#[test]
fn a_run_carries_at_most_the_limit_even_if_more_marks_exist() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    for n in 0..(MAX_BRANCHES + 4) {
        let branch = format!("20261201_1000{n:02}_f");
        write_mark(
            data.path(),
            &branch,
            &Mark {
                version: VERSION,
                branch: branch.clone(),
                source: SOURCE.to_string(),
                run_id: "run_aa".to_string(),
            },
        );
    }
    let carried = of_run(data.path(), SOURCE, "run_aa");
    assert_eq!(carried.len(), MAX_BRANCHES);
    // The ones kept are the first by id: the choice is stable.
    let mut sorted = carried.clone();
    sorted.sort();
    assert_eq!(carried, sorted);
}

// A fork shares its source's run (ADR-0153 addendum), so no gesture made from
// a fork may stop, replace, restart or move that run. The gestures of the
// review's surface that can start or stop a run are a closed list, and each
// is tested for the fork.

use super::super::{fork_folder_refusal, start_on_record, StartOnRecord};

/// Starting Code mode again from a fork: on the run's own folder it goes on
/// as it is, on any other it is refused. Only the chat itself replaces its
/// run (kills the mutant that lets a fork change its source's folder).
#[test]
fn a_fork_never_replaces_the_run_it_follows() {
    let run = Path::new("/p/one");
    let other = Path::new("/p/two");
    assert_eq!(start_on_record(run, run, true), StartOnRecord::Keep);
    assert_eq!(start_on_record(run, run, false), StartOnRecord::Keep);
    assert_eq!(start_on_record(run, other, true), StartOnRecord::RefuseFork);
    assert_eq!(start_on_record(run, other, false), StartOnRecord::Replace);
    assert_eq!(fork_folder_refusal().code, "code_branch_folder");
}

/// A folder inside the run's, or the folder that holds it, is another
/// folder: only the same one keeps the run (kills a prefix comparison).
#[test]
fn a_nested_folder_is_another_folder() {
    let outer = Path::new("/p/one");
    let inner = Path::new("/p/one/sub");
    for (recorded, asked) in [(outer, inner), (inner, outer)] {
        assert_eq!(
            start_on_record(recorded, asked, true),
            StartOnRecord::RefuseFork
        );
        assert_eq!(
            start_on_record(recorded, asked, false),
            StartOnRecord::Replace
        );
    }
}

/// What a fork resolves to, for every gesture that reads or writes the
/// review: its source's store, so one run and one record. The same fork asked
/// to start on its source's own folder finds the source's record.
#[test]
fn every_gesture_of_a_fork_lands_on_its_sources_record() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    let source = super::super::record_in(data.path(), SOURCE);
    assert_eq!(super::super::record_in(data.path(), FORK), source);
    assert_eq!(
        super::super::store_in(data.path(), FORK),
        super::super::store_in(data.path(), SOURCE)
    );
    // Which is the folder `code_review_start` compares a fork's ask with.
    let super::super::CodeRecord::Timeline { folder, .. } = source else {
        panic!("the source is in Code mode");
    };
    assert_eq!(
        start_on_record(&folder, &folder, root_of(data.path(), FORK) != FORK),
        StartOnRecord::Keep
    );
    assert_eq!(
        start_on_record(
            &folder,
            Path::new("/elsewhere"),
            root_of(data.path(), FORK) != FORK
        ),
        StartOnRecord::RefuseFork
    );
}

/// What each command of the review does to a run. A command the window can
/// invoke is on this list or the test fails, so a new gesture that starts or
/// stops a run has to be placed here and given its test for the fork.
#[derive(Debug, PartialEq, Eq)]
enum Does {
    /// Starts, keeps or replaces the run (`start_on_record` decides for a fork).
    Starts,
    /// Stops the run, which a fork's source loses with it (ADR-0153).
    Stops,
    /// Reads or acts on files: never the run.
    Neither,
}

const REVIEW_COMMANDS: &[(&str, Does)] = &[
    ("code_review_start", Does::Starts),
    ("code_review_stop", Does::Stops),
    ("code_review_status", Does::Neither),
    ("code_review_changes", Does::Neither),
    ("code_review_keep_repository", Does::Neither),
    ("code_review_keep", Does::Neither),
    ("code_review_revert", Does::Neither),
    ("code_review_hunk", Does::Neither),
];

/// The closed list, from the commands the app REGISTERS (the handler list of
/// `lib.rs`), not from the text of `mod.rs`: a review command added, renamed
/// or removed makes the list differ, and a run is started and stopped by two
/// of them only.
#[test]
fn a_run_is_started_and_stopped_by_two_gestures_only() {
    let registered: std::collections::BTreeSet<&str> = include_str!("../lib.rs")
        .lines()
        .filter_map(|line| line.trim().strip_prefix("code_review::"))
        .filter_map(|rest| rest.strip_suffix(','))
        .collect();
    let known: std::collections::BTreeSet<&str> =
        REVIEW_COMMANDS.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        registered, known,
        "a review command is registered that this list does not place (or the reverse)"
    );
    let doing = |what: Does| -> Vec<&str> {
        REVIEW_COMMANDS
            .iter()
            .filter(|(_, does)| *does == what)
            .map(|(name, _)| *name)
            .collect()
    };
    assert_eq!(doing(Does::Starts), ["code_review_start"]);
    assert_eq!(doing(Does::Stops), ["code_review_stop"]);
    // No other function of the crate stops a run for a chat.
    let commands_rs = include_str!("../code/commands.rs");
    assert_eq!(commands_rs.matches("code_runtime::finish(").count(), 1);
}

/// The window is told a chat is a fork of the one that serves it, which is
/// what asks the person before a stop (M-b): true for a fork of a chat in Code
/// mode, false for the chat itself, a fork of nothing, and another chat.
#[test]
fn the_status_says_when_a_chat_is_a_fork() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    assert!(super::super::from_fork_in(data.path(), FORK));
    assert!(super::super::from_fork_in(
        data.path(),
        &format!(" {FORK} ")
    ));
    assert!(!super::super::from_fork_in(data.path(), SOURCE));
    assert!(!super::super::from_fork_in(data.path(), OTHER));
}

fn block_on<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(work)
}

/// The status the window reads says `from_fork` for an active fork, and only
/// then (X2, pass 5, M-c): a fork of a chat in Code mode is told, the same
/// fork with Code mode inactive is not, a chat that is no fork is not. Kills
/// the status that never says it, that always says it, and that forgets
/// `active`.
#[test]
fn the_status_is_told_from_fork_for_an_active_fork_only() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    use super::super::{CodeReviewStatus, INACTIVE};
    let active = CodeReviewStatus {
        active: true,
        ..INACTIVE
    };
    let told = |session: &str, status: CodeReviewStatus| {
        super::super::told_fork_in(data.path(), session, status).from_fork
    };
    // An active fork.
    assert!(told(FORK, active.clone()));
    // The same fork, its Code mode inactive.
    assert!(!told(FORK, INACTIVE));
    // The chat that is no fork, active.
    assert!(!told(SOURCE, active.clone()));
    assert!(!told(OTHER, active.clone()));
    // The rest of the status is kept.
    assert_eq!(
        super::super::told_fork_in(data.path(), OTHER, active.clone()),
        active
    );
}

/// What both commands that report a status read, RUN on a data folder of the
/// test's own (X2, final, B-f; the commands only add the app's handle to it).
/// The chat asked is the one read and the one told: a fork of a chat in Code
/// mode is told, on its source's record; the source is not; a chat with no
/// record is inactive; a chat that cannot be named is refused. Kills the
/// status read for another chat (the empty id, the wrong store), the one
/// that never finds the folder, and the one told as inactive.
#[test]
fn the_status_of_a_chat_is_read_and_told_on_the_folder_given() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    adopt(data.path(), SOURCE, FORK).unwrap();
    let read = |session: &str| block_on(super::super::load_status(data.path(), session));
    // The fork reads its source's record and is told it is a fork.
    let fork = read(FORK).unwrap();
    assert!(fork.status.active);
    assert!(fork.status.from_fork);
    assert_eq!(fork.status.folder.as_deref(), Some("/p"));
    assert_eq!(fork.store, super::super::store_in(data.path(), SOURCE));
    assert!(fork.record.is_some());
    // The source itself is active and no fork; spaces around the id change nothing.
    for session in [SOURCE, " 20261201_090000_c0de01 "] {
        let source = read(session).unwrap();
        assert!(source.status.active, "{session:?}");
        assert!(!source.status.from_fork, "{session:?}");
        assert!(source.record.is_some());
    }
    // A chat with no Code mode: inactive, no record, no fork.
    let other = read(OTHER).unwrap();
    assert!(!other.status.active);
    assert!(!other.status.from_fork);
    assert!(other.record.is_none());
    // A chat that is nobody's: refused, and nothing is read.
    for blank in ["", "   "] {
        let refused = read(blank).err().expect("a blank chat is refused");
        assert_eq!(refused.code, "code_review_invalid");
    }
    // The fork of a chat whose Code mode ended is no longer told as one.
    std::fs::remove_dir_all(data.path().join("code-review")).unwrap();
    let gone = read(FORK).unwrap();
    assert!(!gone.status.from_fork);
    assert!(gone.record.is_none());
}

/// The two commands each read their status through `load_status`, on the
/// folder the app gives, and nothing else sets the field. A test that READS
/// the source (a command takes the app's handle, which only a running app
/// has), so it holds the text and no more: what it kills is counted apart
/// as killed by reading (X2, final, B-e). Kills R3 and R4.
#[test]
fn the_two_commands_that_report_a_status_read_it_through_one_function() {
    let source = include_str!("mod.rs");
    let body = |name: &str| {
        let from = source
            .find(&format!("pub async fn {name}("))
            .unwrap_or_else(|| panic!("{name} is gone"));
        let rest = &source[from..];
        let end = rest.find("\n}\n").map_or(rest.len(), |at| at + 3);
        rest[..end].to_string()
    };
    for command in ["code_review_status", "code_review_changes"] {
        let body = body(command);
        assert_eq!(
            body.matches("load_status(&base, &request.session_id)")
                .count(),
            1,
            "{command} reads its status through load_status, once"
        );
        assert_eq!(
            body.matches("data_dir(&app)?").count(),
            1,
            "{command} gives the app's data folder, once"
        );
        assert!(!body.contains("from_fork ="), "{command} sets it by hand");
    }
    // The field is assigned in `told_fork_in` and nowhere else.
    assert_eq!(source.matches(".from_fork =").count(), 1);
}

/// Asked before the runtime makes the fork: the limit and the meeting's chat
/// are refused with nothing made (kills the mutants that check after, or not).
#[test]
fn a_branch_is_refused_before_it_is_made_when_the_run_is_full() {
    let data = data();
    code_mode(data.path(), SOURCE, "run_aa");
    assert!(may_branch(data.path(), SOURCE, false, true).is_ok());
    for n in 0..MAX_BRANCHES - 1 {
        adopt(data.path(), SOURCE, &format!("20261201_1000{n:02}_f")).unwrap();
    }
    // 15 kept: one more fits.
    assert!(may_branch(data.path(), SOURCE, false, true).is_ok());
    adopt(data.path(), SOURCE, "20261201_109000_f").unwrap();
    // 16 kept: the 17th is refused, from the chat itself and from a fork of it.
    let refused = may_branch(data.path(), SOURCE, false, true).unwrap_err();
    assert_eq!(refused.code, "code_branch_limit");
    let from_a_fork = may_branch(data.path(), "20261201_100000_f", false, true).unwrap_err();
    assert_eq!(from_a_fork.code, "code_branch_limit");
    // The same sentence as the refusal that comes after (one voice).
    assert_eq!(
        refused.message,
        adopt(data.path(), SOURCE, "20261201_109999_f")
            .unwrap_err()
            .message
    );
    // Another run's chat is not full.
    code_mode(data.path(), OTHER, "run_zz");
    assert!(may_branch(data.path(), OTHER, false, true).is_ok());
}

#[test]
fn a_chat_that_is_not_in_code_mode_may_always_be_branched() {
    let data = data();
    assert!(may_branch(data.path(), SOURCE, false, true).is_ok());
    assert!(may_branch(data.path(), SOURCE, false, false).is_ok());
}

/// A chat born of a meeting is branched only where it has a runtime of its
/// own: in Code mode and under a jail. Anywhere else the branch would be
/// made and then refused on every message.
#[test]
fn a_meetings_chat_is_branched_only_where_it_has_its_own_runtime() {
    let data = data();
    // In Code mode, jailed: allowed.
    code_mode(data.path(), SOURCE, "run_aa");
    assert!(may_branch(data.path(), SOURCE, true, true).is_ok());
    // No jail on this computer: refused, in a sentence.
    let refused = may_branch(data.path(), SOURCE, true, false).unwrap_err();
    assert_eq!(refused.code, "code_branch_meeting");
    assert!(refused.message.contains("cannot be branched"));
    // Code mode stopped: refused.
    let stopped = self::data();
    let refused = may_branch(stopped.path(), SOURCE, true, true).unwrap_err();
    assert_eq!(refused.code, "code_branch_meeting");
    // A fork of the meeting's chat is judged on its source's run.
    adopt(data.path(), SOURCE, FORK).unwrap();
    assert!(may_branch(data.path(), FORK, true, true).is_ok());
}
