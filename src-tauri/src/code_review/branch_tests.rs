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
