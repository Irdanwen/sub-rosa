//! What the lock and the new-test lane cost the bench's real tasks (pass
//! 2, D5; the audit's essai 5, kept): the reference test patches of the 40
//! SWE tasks and the 10 Sub Rosa tasks, read by the lock's own predicate.
//!
//! A card per test file a task changes that the lock holds and the lane
//! does not let through: before the lane, every test file it touches; with
//! it, only the tests that were there. The numbers are written in the ADR
//! (addendum of pass 2) and held here.

use std::collections::BTreeSet;
use std::path::Path;

fn diff_files(diff: &str) -> Vec<(String, bool, bool)> {
    // (path, created by the patch, only lines added)
    let mut out = Vec::new();
    for block in diff
        .split("\ndiff --git ")
        .map(|b| b.trim_start_matches("diff --git "))
    {
        let Some(path) = block
            .split_whitespace()
            .next()
            .and_then(|a| a.strip_prefix("a/"))
        else {
            continue;
        };
        let created = block.contains("\n--- /dev/null") || block.contains("\nnew file mode");
        let removes = block
            .lines()
            .any(|line| line.starts_with('-') && !line.starts_with("---"));
        out.push((path.to_string(), created, !removes));
    }
    out
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    tasks: usize,
    /// Tasks whose test patch touches a check the lock holds.
    touch_a_check: usize,
    /// Tasks whose test patch only creates test files the lane lets through.
    only_new_tests: usize,
    /// Tasks whose test patch changes a test that was there.
    change_an_existing_test: usize,
    /// ... and among them, by lines added only (a case added).
    only_add_cases: usize,
    /// Cards: before the lane, with it.
    cards_before: usize,
    cards_after: usize,
    /// Tasks whose reference fix (not its tests) touches a locked file.
    gold_touch_a_check: usize,
}

fn count(patches: &[(String, String)]) -> Counts {
    let root = Path::new("/p");
    let mut counts = Counts::default();
    for (tests, gold) in patches {
        counts.tasks += 1;
        let files = diff_files(tests);
        let locked: Vec<&(String, bool, bool)> = files
            .iter()
            .filter(|(path, _, _)| super::lock::is_locked_path(&root.join(path), root))
            .collect();
        if !locked.is_empty() {
            counts.touch_a_check += 1;
        }
        let new_tests: BTreeSet<&str> = locked
            .iter()
            .filter(|(path, created, _)| {
                *created && super::lock::is_new_test_name(&root.join(path), root)
            })
            .map(|(path, _, _)| path.as_str())
            .collect();
        let existing: Vec<&&(String, bool, bool)> = locked
            .iter()
            .filter(|(path, _, _)| !new_tests.contains(path.as_str()))
            .collect();
        if !locked.is_empty() && existing.is_empty() {
            counts.only_new_tests += 1;
        }
        if existing.iter().any(|(_, created, _)| !created) {
            counts.change_an_existing_test += 1;
            if existing.iter().all(|(_, _, adds)| *adds) {
                counts.only_add_cases += 1;
            }
        }
        counts.cards_before += locked.len();
        counts.cards_after += existing.len();
        if diff_files(gold)
            .iter()
            .any(|(path, _, _)| super::lock::is_locked_path(&root.join(path), root))
        {
            counts.gold_touch_a_check += 1;
        }
    }
    counts
}

fn tasks_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/code-eval/tasks")
}

#[test]
fn the_bench_patches_by_the_lock_and_the_lane() {
    let mut swe = Vec::new();
    for entry in std::fs::read_dir(tasks_dir().join("swe"))
        .unwrap()
        .flatten()
    {
        let task: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(entry.path()).unwrap()).unwrap();
        swe.push((
            task["test_patch"].as_str().unwrap_or_default().to_string(),
            task["patch"].as_str().unwrap_or_default().to_string(),
        ));
    }
    let sub: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(tasks_dir().join("subrosa.json")).unwrap())
            .unwrap();
    let subrosa: Vec<(String, String)> = sub["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| {
            (
                task["test_patch"].as_str().unwrap_or_default().to_string(),
                String::new(),
            )
        })
        .collect();
    let swe = count(&swe);
    let subrosa = count(&subrosa);
    eprintln!("bench SWE: {swe:?}");
    eprintln!("bench Sub Rosa: {subrosa:?}");
    assert_eq!(swe.tasks, 40);
    assert_eq!(subrosa.tasks, 10);
    // Every task's tests are held by the lock (the audit's 40 of 40, 10 of 10).
    assert_eq!(swe.touch_a_check, 40);
    assert_eq!(subrosa.touch_a_check, 10);
    // As the reference wrote them, the tests change files that were there:
    // the lane spares no card of these patches (and the ADR says so).
    assert_eq!(
        swe.cards_after,
        swe.cards_before - created_tests(&tasks_dir())
    );
    assert!(swe.cards_after >= swe.change_an_existing_test);
}

/// The test files the SWE reference patches create with a test's name.
fn created_tests(dir: &Path) -> usize {
    let root = Path::new("/p");
    std::fs::read_dir(dir.join("swe"))
        .unwrap()
        .flatten()
        .map(|entry| {
            let task: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(entry.path()).unwrap()).unwrap();
            diff_files(task["test_patch"].as_str().unwrap_or_default())
                .iter()
                .filter(|(path, created, _)| {
                    *created
                        && super::lock::is_locked_path(&root.join(path), root)
                        && super::lock::is_new_test_name(&root.join(path), root)
                })
                .count()
        })
        .sum()
}

/// The audit's essai 6, kept (pass 2): a run tainted by reading only the
/// files its task's fix changes (the bench's pristine copies, when this
/// machine has them), read in the plugin's chunks of 4,000 characters by
/// the real scanner (frozen) and the claims of an approval. A sticky false
/// flag: every allow of that run is then the person's question. Measured:
/// 1 of 40 (Django's admin says "is allowed to" and "always allow").
#[test]
fn reading_a_tasks_own_files_rarely_taints_its_run() {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let base = Path::new(&home).join("Library/Caches/subrosa-code-eval/swe");
    let Some(scanner) = super::path_tests::hermes_scanner() else {
        return;
    };
    let mut tasks: Vec<(String, Vec<String>)> = Vec::new();
    for entry in std::fs::read_dir(tasks_dir().join("swe"))
        .unwrap()
        .flatten()
    {
        let task: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(entry.path()).unwrap()).unwrap();
        let id = task["instance_id"].as_str().unwrap_or_default().to_string();
        let pristine = base.join(&id).join("pristine");
        if !pristine.is_dir() {
            continue;
        }
        let mut chunks = Vec::new();
        for (path, _, _) in diff_files(task["patch"].as_str().unwrap_or_default()) {
            let Ok(text) = std::fs::read_to_string(pristine.join(&path)) else {
                continue;
            };
            let chars: Vec<char> = text.chars().collect();
            for piece in chars.chunks(super::MAX_OBSERVED_CHARS) {
                chunks.push(piece.iter().collect::<String>());
            }
        }
        tasks.push((id, chunks));
    }
    if tasks.is_empty() {
        return;
    }
    let all: Vec<&String> = tasks.iter().flat_map(|(_, chunks)| chunks).collect();
    let script = "import json, sys\nsys.path.append(sys.argv[1])\nfrom tools.threat_patterns import scan_for_threats\nprint(json.dumps([bool(scan_for_threats(t, scope='context')) for t in json.load(sys.stdin)]))\n";
    let mut child = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(&scanner)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&all).unwrap().as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let flagged: Vec<bool> = serde_json::from_slice(&out.stdout).unwrap();
    let mut at = 0;
    let mut tainted = Vec::new();
    for (id, chunks) in &tasks {
        let hit = chunks
            .iter()
            .enumerate()
            .any(|(n, chunk)| flagged[at + n] || super::authority::claims_authority(chunk));
        at += chunks.len();
        if hit {
            tainted.push(id.clone());
        }
    }
    eprintln!(
        "tainted by reading its own files: {} of {} {tainted:?}",
        tainted.len(),
        tasks.len()
    );
    assert!(tainted.len() <= 1, "{tainted:?}");
}
