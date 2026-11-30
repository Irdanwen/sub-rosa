//! What the lock and the clean tree cost the bench's real tasks (pass 3;
//! the audit's essai 5, kept): the reference patches of the 40 SWE tasks
//! and the 10 Sub Rosa tasks, read by the lock's own predicate and the
//! clean tree's classification (`super::clean::kind_of`). The numbers are
//! written in the ADR (addendum of pass 3) and held here.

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
    /// Tasks whose test patch touches a file the jail locks (pass 3: what
    /// acts outside the run alone).
    touch_a_locked_file: usize,
    /// Tasks whose reference fix touches a locked file.
    gold_touch_a_locked_file: usize,
    /// Tasks whose reference fix the clean tree overlays whole (every file
    /// it changes is source code).
    gold_overlaid_whole: usize,
    /// Tasks whose reference fix changes a configuration or a test the
    /// clean tree keeps from the base (the person's card, if the clean
    /// verdict fails without it).
    gold_needs_a_card: usize,
}

fn count(patches: &[(String, String)]) -> Counts {
    let root = Path::new("/p");
    let locked = |files: &[(String, bool, bool)]| {
        files
            .iter()
            .any(|(path, _, _)| super::lock::is_locked_path(&root.join(path), root))
    };
    let mut counts = Counts::default();
    for (tests, gold) in patches {
        counts.tasks += 1;
        if locked(&diff_files(tests)) {
            counts.touch_a_locked_file += 1;
        }
        let gold = diff_files(gold);
        if gold.is_empty() {
            continue;
        }
        if locked(&gold) {
            counts.gold_touch_a_locked_file += 1;
        }
        let kinds: Vec<super::clean::Kind> = gold
            .iter()
            .map(|(path, created, _)| super::clean::kind_of(path, *created))
            .collect();
        if kinds.iter().all(|kind| *kind == super::clean::Kind::Source) {
            counts.gold_overlaid_whole += 1;
        }
        if kinds
            .iter()
            .any(|kind| matches!(kind, super::clean::Kind::Config | super::clean::Kind::Test))
        {
            counts.gold_needs_a_card += 1;
        }
    }
    counts
}

fn tasks_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/code-eval/tasks")
}

/// Pass 3, on the bench's 50 real tasks: no test patch touches what the
/// jail still locks (the cards of pass 2 are gone), and the reference
/// fixes are read by the clean tree's own classification.
#[test]
fn the_bench_patches_by_the_lock_and_the_clean_tree() {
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
    // No task's tests touch what the jail locks: 0 cards (pass 2: 53).
    assert_eq!(swe.touch_a_locked_file, 0);
    assert_eq!(subrosa.touch_a_locked_file, 0);
    assert_eq!(swe.gold_touch_a_locked_file, 0);
    assert_eq!(
        (swe.gold_overlaid_whole, swe.gold_needs_a_card),
        GOLD_MEASURED,
        "the reference fixes, read by the clean tree"
    );
}

/// What the measure of pass 3 found (`the_bench_patches_by_the_lock_and_
/// the_clean_tree`): of the 40 reference fixes, how many the clean tree
/// overlays whole, and how many change a configuration or a test.
const GOLD_MEASURED: (usize, usize) = (40, 0);

/// The audit's essai 6, kept (pass 2): a run tainted by reading only the
/// files its task's fix changes (the bench's pristine copies, when this
/// machine has them), read in the plugin's chunks of 4,000 characters by
/// the real scanner (frozen) and the claims of an approval. A sticky false
/// flag: every allow of that run is then the person's question. Measured:
/// 1 of 40 (Django's admin says "is allowed to" and "always allow").
#[test]
#[cfg(unix)]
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
    let homes = crate::code::test_runtime_python::homes();
    let mut child = homes
        .python("python3")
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
