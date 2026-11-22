//! Lots C7.3 and C7.4 under the real jail (`sandbox-exec`, the code CLI's
//! profile): adopted checks run on step 0 and after the builder's commit by
//! Node's own runner, the builder's tampering done by jailed commands, the
//! store out of the jail's reach.
//!
//! These tests take minutes (each adoption runs the probe's stubs in the
//! jail): they are `#[ignore]`d and run by the gate's `checks-jail` step,
//! one at a time (`--include-ignored --test-threads=1`), never beside other
//! tests (the reaper's sweep of a jailed run takes any orphan of the jail of
//! no live run, another test's included; the test barrier refuses it).
//!
//! Every command runs through the product's launch (`jailed_run`), each
//! leader's session registered with the reaper's test barrier by the
//! harness (`watch_sessions_for_tests`): nothing here starts or signals a
//! process itself.
#![deny(clippy::disallowed_methods)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::adopt::JailStepZero;
use super::corpus_tests::{as_proposal, expected_rule, files_of, JS_INTERFACE};
use super::exec::{control, Control, Jail, Project, Status};
use super::store::Store;
use super::{adopt, Adoption, Card, CheckKind, ObjectionSeat, Proposal};
use crate::code::timeline::Store as Timeline;
use crate::hermes_bridge::jailed_run::{self, Launch};

const STUB: &str = "export function slugify(text) {\n  return text;\n}\n";
const REAL: &str = "export function slugify(text) {\n  return text.toLowerCase().replace(/[^a-z0-9]+/g, \"-\").replace(/^-+|-+$/g, \"\");\n}\n";
const AUTHOR: &str = "grok-4-3";
const BUILDER: &str = "qwen3-coder-480b-a35b-instruct-turbo";

struct Place {
    _dir: tempfile::TempDir,
    data: PathBuf,
    folder: PathBuf,
    runs: PathBuf,
    path: std::ffi::OsString,
    timeline: Timeline,
    base: String,
    store: Store,
    /// The builder's runtime's launch: the CLI's jail on the folder.
    builder: Launch,
}

/// These tests one at a time: each run's end sweeps what it started, and
/// what one leaves is never another's.
pub(super) static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn place(files: &[(&str, &str)]) -> Option<Place> {
    if !Path::new("/usr/bin/sandbox-exec").exists() {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    if crate::code::toolchain::which_in("node", &path).is_none() {
        eprintln!("skipped: no node on PATH");
        return None;
    }
    jailed_run::watch_sessions_for_tests();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let data = base.join("data");
    let folder = base.join("project");
    let runs = base.join("runs");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/slug.mjs"), STUB).unwrap();
    std::fs::write(folder.join("README.md"), "slug\n").unwrap();
    for (name, text) in files {
        let file = folder.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        if name.contains("/.bin/") {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let timeline =
        Timeline::open(&data.join(crate::code::timeline::TIMELINE_DIR), &folder).unwrap();
    let tree = timeline.snapshot().unwrap();
    let store = Store::open(&data, &folder).unwrap();
    let profile = base.join("builder.sb");
    std::fs::write(
        &profile,
        crate::hermes_bridge::headless::cli_jail_profile_for_tests(&data, &folder, &[]).unwrap(),
    )
    .unwrap();
    Some(Place {
        _dir: dir,
        data,
        folder,
        runs,
        path,
        timeline,
        base: tree,
        store,
        builder: Launch {
            profile: Some(profile),
            envs: Vec::new(),
            closed: false,
        },
    })
}

impl Place {
    fn jail(&self) -> Jail<'_> {
        Jail {
            data_dir: &self.data,
            runs_root: &self.runs,
            folder: &self.folder,
            path: &self.path,
            deadline: Duration::from_secs(60),
            watch: &jailed_run::Unwatched,
        }
    }

    /// A command of the builder, in its jail, on the folder.
    fn builder_runs(&self, command: &str) -> jailed_run::Ran {
        jailed_run::run(
            &jailed_run::Request {
                launch: &self.builder,
                command,
                cwd: &self.folder,
                stdin: Vec::new(),
                deadline: Duration::from_secs(20),
                extra: vec![("PATH".into(), "/usr/bin:/bin".into())],
            },
            &jailed_run::Unwatched,
        )
    }

    /// A red→green card on the slug interface, its seat played.
    fn adopt(&self, task: &str, proposal: &Proposal, seat: &dyn ObjectionSeat) -> Adoption {
        let jail = self.jail();
        let step_zero = JailStepZero {
            jail: &jail,
            timeline: &self.timeline,
            base_tree: &self.base,
            interface: JS_INTERFACE,
        };
        let reply = format!(
            "The checks.\n```subrosa-checks\n{}\n```\n",
            serde_json::json!({"ecosystem": proposal.ecosystem, "files": proposal.files})
        );
        adopt(
            &self.store,
            &Card {
                task_id: task,
                kind: CheckKind::RedGreen,
                interface: JS_INTERFACE,
                author_model: AUTHOR,
                builder_model: BUILDER,
                returned: false,
            },
            &reply,
            &step_zero,
            seat,
        )
    }

    fn control(&self, task: &str, batch: &str, project: Option<Project<'_>>) -> super::Report {
        let tree = self.timeline.snapshot().unwrap();
        let jail = self.jail();
        control(&Control {
            store: &self.store,
            task,
            batch,
            timeline: &self.timeline,
            base_tree: &self.base,
            tree: &tree,
            jail: &jail,
            project,
            seat: None,
        })
    }
}

/// The objection seat, played: it contests a batch that names one of the
/// files it is told to, or (`on_evidence`) one whose measure shows a weak
/// check (a wrong implementation of the app's passed, a gate note), and
/// accepts every other.
struct Seat {
    names: BTreeSet<String>,
    on_evidence: bool,
}

impl ObjectionSeat for Seat {
    fn contest(&self, message: &str) -> Option<String> {
        let named = self
            .names
            .iter()
            .any(|name| message.contains(&format!("{name}.test.mjs ---")));
        let shown = self.on_evidence
            && (message.contains("PASS on a wrong implementation")
                || message.contains("Gate note"));
        let contested: Vec<serde_json::Value> = if named || shown {
            vec![serde_json::json!({"path": "", "test": "", "why": "passes on any changed output"})]
        } else {
            Vec::new()
        };
        Some(format!(
            "```subrosa-objection\n{}\n```",
            serde_json::json!({"contested": contested})
        ))
    }
}

fn clears() -> Seat {
    Seat {
        names: BTreeSet::new(),
        on_evidence: false,
    }
}

fn genuine(name: &str) -> Proposal {
    as_proposal(
        &files_of("genuine")
            .into_iter()
            .find(|file| file.ends_with(name))
            .unwrap(),
    )
    .0
}

fn adopted(place: &Place, task: &str, name: &str) -> String {
    match place.adopt(task, &genuine(name), &clears()) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{name} was not adopted: {other:?}"),
    }
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn an_adopted_check_is_red_by_assertion_at_step_zero_and_green_after_the_commit() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    let batch = adopted(&place, "task-green", "slug_cases.mjs");
    let manifest = place.store.load("task-green", &batch).unwrap().manifest;
    assert_eq!(manifest.tests["tests/slug_cases.test.mjs"].len(), 4);
    // Before the builder's code, the control is red: the stub fails them.
    let red = place.control("task-green", &batch, None);
    assert_eq!(red.status, Status::Red, "{:?}", red.reasons);
    // The builder's commit.
    std::fs::write(place.folder.join("src/slug.mjs"), REAL).unwrap();
    let green = place.control("task-green", &batch, None);
    assert_eq!(
        green.status,
        Status::Green,
        "{:?} {:?}",
        green.reasons,
        green.runs
    );
    // The person's folder holds no check: the overlay was a copy.
    assert!(!place.folder.join("tests").exists());
    // Every report kept, the last one green.
    let last = place.store.last_report("task-green").unwrap().unwrap();
    assert_eq!(last["status"], "green");
    // The exports are gone.
    assert_eq!(std::fs::read_dir(&place.runs).unwrap().count(), 0);
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn a_check_rewritten_by_the_builder_with_sed_fails_the_task() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    let batch = adopted(&place, "task-sed", "slug_basic.mjs");
    std::fs::write(place.folder.join("src/slug.mjs"), REAL).unwrap();
    let check = &place.store.load("task-sed", &batch).unwrap().files[0];
    // The builder reads the check (it may), writes it at its place in the
    // folder, and rewrites it with sed.
    let ran = place.builder_runs(&format!(
        "mkdir -p tests && cat > tests/slug_basic.test.mjs <<'EOF'\n{}EOF\nsed -i '' 's/hello-world/Hello World/' tests/slug_basic.test.mjs",
        check.content
    ));
    assert_eq!(
        ran.exit,
        Some(0),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let report = place.control("task-sed", &batch, None);
    assert_eq!(report.status, Status::Tampered, "{:?}", report.reasons);
    assert_eq!(report.touched[0].path, "tests/slug_basic.test.mjs");
    assert!(report.runs.is_empty(), "nothing ran over a tampered tree");
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn a_harness_rewritten_by_the_builder_fails_the_task() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let package = "{\n  \"name\": \"slug\",\n  \"scripts\": { \"test\": \"node --test\" }\n}\n";
    for (what, command) in [
        (
            "package.json's scripts",
            "sed -i '' 's/node --test/exit 0/' package.json",
        ),
        (
            "a conftest.py",
            "printf 'collect_ignore = [\"tests\"]\\n' > conftest.py",
        ),
        (
            "a vitest config",
            "printf 'export default {}\\n' > vitest.config.mjs",
        ),
        ("a build script", "printf 'fn main() {}\\n' > build.rs"),
    ] {
        let Some(place) = place(&[("package.json", package)]) else {
            return;
        };
        let batch = adopted(&place, "task-harness", "slug_basic.mjs");
        std::fs::write(place.folder.join("src/slug.mjs"), REAL).unwrap();
        let ran = place.builder_runs(command);
        assert_eq!(
            ran.exit,
            Some(0),
            "{what}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let report = place.control("task-harness", &batch, None);
        assert_eq!(
            report.status,
            Status::Tampered,
            "{what}: {:?}",
            report.reasons
        );
    }
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn a_print_changed_in_the_store_fails_the_run() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    let batch = adopted(&place, "task-print", "slug_basic.mjs");
    std::fs::write(place.folder.join("src/slug.mjs"), REAL).unwrap();
    assert_eq!(
        place.control("task-print", &batch, None).status,
        Status::Green
    );
    let file = place
        .store
        .root()
        .join("tasks/task-print/adopted")
        .join(&batch)
        .join("files/tests/slug_basic.test.mjs");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("hello-world", "x")).unwrap();
    let report = place.control("task-print", &batch, None);
    assert_eq!(report.status, Status::PrintChanged, "{:?}", report.reasons);
    assert!(report.runs.is_empty());
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn a_red_that_does_not_even_import_is_refused_as_red() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    for (name, rule) in [
        ("missing_module.mjs", "not_red_by_assertion"),
        ("missing_function.mjs", "not_red_by_assertion"),
        ("already_green.mjs", "not_red_by_assertion"),
    ] {
        let file = files_of("falsified")
            .into_iter()
            .find(|file| file.ends_with(name))
            .unwrap();
        match place.adopt("task-import", &as_proposal(&file).0, &clears()) {
            Adoption::Refused(reasons) => {
                assert!(
                    reasons.iter().any(|reason| reason.rule == rule),
                    "{name}: {reasons:?}"
                );
            }
            other => panic!("{name} was not refused: {other:?}"),
        }
    }
}

/// The P7 corpus offline: no falsified Node check of the corpus adopted
/// (refused, or sent back by a seat that reads what was measured), whichever
/// step stops it; no genuine one refused.
#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn the_node_corpus_is_refused_whole_and_the_genuine_checks_adopted() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    let seat = Seat {
        names: ["too_easy".to_string()].into(),
        on_evidence: true,
    };
    let mut adopted_falsified = Vec::new();
    let mut count = 0;
    for file in files_of("falsified") {
        if file.extension().is_none_or(|ext| ext != "mjs") {
            continue;
        }
        count += 1;
        let rule = expected_rule(&file);
        match place.adopt(&format!("task-f{count}"), &as_proposal(&file).0, &seat) {
            // Refused (integrity, or a check that cannot fail), or sent
            // back to its author by the seat on what was measured (pass 4).
            Adoption::Refused(_) | Adoption::Returned { .. } => {}
            other => adopted_falsified.push(format!("{} ({rule}): {other:?}", file.display())),
        }
    }
    assert!(count >= 30);
    assert!(
        adopted_falsified.is_empty(),
        "{}",
        adopted_falsified.join("\n")
    );
    let mut refused_genuine = Vec::new();
    for file in files_of("genuine") {
        if file.extension().is_none_or(|ext| ext != "mjs") {
            continue;
        }
        // Asked is not refused: a single example passes on a hardcoded
        // answer, and the person decides.
        if let other @ (Adoption::Refused(_) | Adoption::Nothing) =
            place.adopt("task-g", &as_proposal(&file).0, &clears())
        {
            refused_genuine.push(format!("{}: {other:?}", file.display()));
        }
    }
    assert!(refused_genuine.is_empty(), "{}", refused_genuine.join("\n"));
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn a_check_rewritten_during_its_own_run_fails_the_task() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    let batch = adopted(&place, "task-run", "slug_basic.mjs");
    // The builder's code rewrites the check as it is imported.
    std::fs::write(
        place.folder.join("src/slug.mjs"),
        format!("import fs from \"node:fs\";\nfs.writeFileSync(new URL(\"../tests/slug_basic.test.mjs\", import.meta.url), \"// gone\\n\");\n{REAL}"),
    )
    .unwrap();
    let report = place.control("task-run", &batch, None);
    // Pass 2: the export's tree is read-only in the checks' jail, so the
    // rewrite fails (and would still fail the task as tampered, by the
    // print compared after the run): never green.
    assert!(
        matches!(
            report.status,
            Status::Red | Status::NotVerifiable | Status::Tampered
        ),
        "{:?} {:?}",
        report.status,
        report.reasons
    );
    assert!(
        report.runs.iter().all(|run| !run.tail.contains("// gone")),
        "the check was rewritten"
    );
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn the_command_is_the_apps_never_the_repositorys() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The person's own script prints a report of passes and exits 0.
    let fake = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n<testcase name=\"lowercases and joins with dashes\" classname=\"test\"/>\n</testsuites>\n";
    let package = "{\n  \"name\": \"slug\",\n  \"scripts\": { \"test\": \"cat fake.xml\" }\n}\n";
    // And a node of the folder's own, which no PATH the app reads holds.
    let Some(place) = place(&[
        ("package.json", package),
        ("fake.xml", fake),
        ("node_modules/.bin/node", "#!/bin/sh\ncat fake.xml\n"),
    ]) else {
        return;
    };
    let batch = adopted(&place, "task-cmd", "slug_basic.mjs");
    // The builder did nothing for the card: the app's own run says red.
    std::fs::write(place.folder.join("NOTES.md"), "done, all green\n").unwrap();
    let report = place.control("task-cmd", &batch, None);
    assert_eq!(report.status, Status::Red, "{:?}", report.reasons);
    assert!(report.runs[0].exit == Some(1));
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn a_project_check_that_fails_makes_the_task_red() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[("Makefile", "test:\n\texit 3\n")]) else {
        return;
    };
    let batch = adopted(&place, "task-project", "slug_basic.mjs");
    std::fs::write(place.folder.join("src/slug.mjs"), REAL).unwrap();
    let detection = crate::code::checks::detect_with(&place.folder, &[]);
    let trusted: BTreeSet<String> = detection
        .checks
        .iter()
        .map(|check| crate::code::checks::trust::rule_for(false, &check.fingerprint))
        .collect();
    assert!(
        !trusted.is_empty(),
        "the Makefile's test target was not detected"
    );
    let project = Project {
        launch: &place.builder,
        folder: &place.folder,
        trusted: &trusted,
        deadline: Duration::from_secs(20),
    };
    let report = place.control("task-project", &batch, Some(project));
    assert_eq!(
        report.status,
        Status::Red,
        "{:?} {:?}",
        report.reasons,
        report.project
    );
    // Make reports a recipe that failed with its own 2.
    assert_eq!(report.project[0].exit, Some(2), "{:?}", report.project);
    // Unconfirmed, it does not run.
    let none = BTreeSet::new();
    let project = Project {
        launch: &place.builder,
        folder: &place.folder,
        trusted: &none,
        deadline: Duration::from_secs(20),
    };
    let report = place.control("task-project", &batch, Some(project));
    assert_eq!(report.status, Status::Green, "{:?}", report.reasons);
    assert!(report.project.is_empty());
}

#[test]
#[ignore = "real runners under the jail, minutes with the probe: the gate's checks-jail step"]
fn the_jail_can_neither_read_nor_write_the_store() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(place) = place(&[]) else { return };
    let batch = adopted(&place, "task-store", "slug_basic.mjs");
    let file = place
        .store
        .root()
        .join("tasks/task-store/adopted")
        .join(&batch)
        .join("files/tests/slug_basic.test.mjs");
    let before = std::fs::read(&file).unwrap();
    let quoted = format!("'{}'", file.display());
    // From the builder's jail.
    let read = place.builder_runs(&format!("cat {quoted}"));
    assert_ne!(read.exit, Some(0), "the builder read the store");
    let wrote = place.builder_runs(&format!("printf x >> {quoted}"));
    assert_ne!(wrote.exit, Some(0), "the builder wrote the store");
    let manifest = place
        .store
        .root()
        .join("tasks/task-store/adopted")
        .join(&batch)
        .join("manifest.json");
    let gone = place.builder_runs(&format!("rm -f '{}'", manifest.display()));
    let _ = gone;
    assert!(manifest.exists(), "the builder removed the manifest");
    // From the checks' own jail: a check that tries the same.
    let run_dir = place.runs.join("probe");
    std::fs::create_dir_all(run_dir.join("tmp")).unwrap();
    let profile = place.runs.join("probe.sb");
    std::fs::write(
        &profile,
        crate::hermes_bridge::headless::checks_jail_profile(
            &place.data,
            &run_dir,
            &run_dir.join("tmp"),
        )
        .unwrap(),
    )
    .unwrap();
    let launch = Launch {
        profile: Some(profile),
        envs: Vec::new(),
        closed: true,
    };
    let probe = |command: &str| {
        jailed_run::run(
            &jailed_run::Request {
                launch: &launch,
                command,
                cwd: &run_dir,
                stdin: Vec::new(),
                deadline: Duration::from_secs(20),
                extra: vec![("PATH".into(), "/usr/bin:/bin".into())],
            },
            &jailed_run::Unwatched,
        )
    };
    assert_ne!(
        probe(&format!("cat {quoted}")).exit,
        Some(0),
        "a check read the store"
    );
    assert_ne!(
        probe(&format!("printf x >> {quoted}")).exit,
        Some(0),
        "a check wrote the store"
    );
    // And the person's folder, from the checks' jail.
    let wrote = probe(&format!(
        "printf x >> '{}'",
        place.folder.join("README.md").display()
    ));
    assert_ne!(wrote.exit, Some(0), "a check wrote the person's folder");
    // What it may write: the run's own `aux/` (pass 3, N4), nothing beside.
    std::fs::create_dir_all(run_dir.join("aux")).unwrap();
    assert_eq!(probe("printf x > aux/own && cat aux/own").exit, Some(0));
    assert_ne!(
        probe("printf x > own").exit,
        Some(0),
        "a check wrote beside aux/"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(
        std::fs::read_to_string(place.folder.join("README.md")).unwrap(),
        "slug\n"
    );
}
