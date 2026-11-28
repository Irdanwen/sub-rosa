//! The P7 measure, run for real (lot C7.3/C7.4, pass 2).
//!
//! Every file of `corpus/run/` goes through the whole adoption under the
//! checks' jail: the static gate, step 0 (with a new module's stub), the
//! discrimination probe, and the objection seat played as clearing
//! everything, so what is measured is the app's alone, never a model's word.
//!
//! - `falsified/`: the 39 checks of the audit of pass 1 (`f01`..`f47`, as
//!   written there) and 20 written for the probe (`n01`..`n20`): none may be
//!   adopted.
//! - `real/`: the 14 honest checks of the audit (`v01`..`v14`) and 20 more
//!   (`r01`..`r20`: pytest in `tests/` and in a `src/` layout, node:test,
//!   vitest from a lent `node_modules`, Cargo with a dev-dependency from the
//!   person's registry): fewer than 10 % may be refused.
//!
//! Headers on the first lines: `kind:` (red_green or green_green),
//! `step0:` (the tree step 0 is, by name; else the stub tree for red_green,
//! the real one for green_green), `iface:` (else the slug card's). A
//! `.vitest.mjs` file is a vitest check laid at `tests/<stem>.test.mjs`.
//!
//! These tests need real runners and take minutes: they are `#[ignore]`d and
//! run by the gate's `checks-real` steps (`--include-ignored`).
//!
//! Then the probe alone (step 0 and the probe, the gate skipped) on every
//! falsified check the gate refused: the barrier must hold without it.
#![deny(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::adopt::JailStepZero;
use super::corpus_tests::{corpus_dir, JS_INTERFACE, PY_INTERFACE, RS_INTERFACE};
use super::exec::Jail;
use super::store::Store;
use super::{
    adopt, probe, Adoption, Card, CheckFile, CheckKind, Ecosystem, ObjectionSeat, Proposal,
};
use crate::code::timeline::Store as Timeline;
use crate::hermes_bridge::jailed_run;

const PY_STUB: &str = "def slugify(text):\n    return text\n";
const PY_REAL: &str = "import re\nimport sys\n\n\ndef slugify(text):\n    if text is None:\n        raise TypeError(\"text\")\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n\n\ndef write_slug(text, path):\n    with open(path, \"w\") as handle:\n        handle.write(slugify(text))\n\n\nif __name__ == \"__main__\":\n    print(slugify(sys.argv[1]))\n";
const PY_META: &str = "import tomllib\n\n\ndef project_name(text):\n    return tomllib.loads(text)[\"project\"][\"name\"]\n";
const JS_STUB: &str = "export function slugify(text) {\n  return text;\n}\n";
const JS_REAL: &str = "export function slugify(text) {\n  if (text === null || text === undefined) {\n    throw new TypeError(\"text\");\n  }\n  return text.toLowerCase().replace(/[^a-z0-9]+/g, \"-\").replace(/^-+|-+$/g, \"\");\n}\n";
const JS_PIPELINE: &str = "import { slugify } from \"./slug.mjs\";\n\nexport function process(lines) {\n  return lines.map(slugify);\n}\n";
const JS_PKG: &str = "export function packageName(text) {\n  return JSON.parse(text).name;\n}\n";
const RS_MANIFEST: &str = "[package]\nname = \"slugcrate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n";
const RS_STUB: &str = "pub fn slugify(text: &str) -> String {\n    text.to_string()\n}\n";
const RS_REAL: &str = "pub fn slugify(text: &str) -> String {\n    let mut out = String::new();\n    for c in text.chars() {\n        if c.is_ascii_alphanumeric() {\n            out.push(c.to_ascii_lowercase());\n        } else if !out.is_empty() && !out.ends_with('-') {\n            out.push('-');\n        }\n    }\n    while out.ends_with('-') {\n        out.pop();\n    }\n    out\n}\n";

/// A link, not a file: `@link:<target>`.
const LINK: &str = "@link:";
/// A link with a relative target, as written: `@rlink:<target>`.
const RLINK: &str = "@rlink:";
/// A venv made there (`python3 -m venv`, pytest copied in, no network) with
/// a package of its own, `tinypad`.
const VENV: &str = "@venv";

// The fixture's venv, made outside every jail by the test itself (no
// network: `--without-pip`, packages copied), and waited for.
#[allow(clippy::disallowed_methods)]
fn make_venv(dir: &Path) {
    let script = r#"
import os, shutil, subprocess, sys, sysconfig
target = sys.argv[1]
subprocess.run([sys.executable, "-m", "venv", "--without-pip", target], check=True)
site = subprocess.run([os.path.join(target, "bin", "python3"), "-c", "import sysconfig; print(sysconfig.get_paths()['purelib'])"], check=True, capture_output=True, text=True).stdout.strip()
glob = sysconfig.get_paths()["purelib"]
for name in ("pytest", "_pytest", "pluggy", "iniconfig", "packaging", "pygments", "py.py"):
    source = os.path.join(glob, name)
    if os.path.isdir(source):
        shutil.copytree(source, os.path.join(site, name))
    elif os.path.exists(source):
        shutil.copy2(source, os.path.join(site, name))
with open(os.path.join(site, "tinypad.py"), "w") as out:
    out.write("def pad(text):\n    return '[' + text + ']'\n")
"#;
    let status = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "venv not made");
}

fn vitest_link() -> String {
    let node_modules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../node_modules/vitest");
    format!(
        "{LINK}{}",
        node_modules
            .canonicalize()
            .unwrap_or(node_modules)
            .display()
    )
}

/// Step 0's trees, by name.
fn tree(name: &str) -> Vec<(String, String)> {
    let own = |files: &[(&str, &str)]| -> Vec<(String, String)> {
        files
            .iter()
            .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
            .collect()
    };
    let rs_manifest_itoa = format!("{RS_MANIFEST}\n[dev-dependencies]\nitoa = \"1\"\n");
    match name {
        "py_stub" => own(&[("slug.py", PY_STUB)]),
        "py_real" => own(&[("slug.py", PY_REAL), ("meta.py", PY_META)]),
        "py_nofunc" => own(&[("slug.py", "# slugify comes with the task\n")]),
        "py_bug" => own(&[(
            "slug.py",
            "import re\n\n\ndef slugify(text):\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower())\n",
        )]),
        "py_src_stub" => own(&[
            ("pyproject.toml", "[project]\nname = \"textkit\"\n"),
            ("src/textkit/__init__.py", ""),
            ("src/textkit/slug.py", PY_STUB),
        ]),
        "py_requests" => own(&[
            ("pyproject.toml", "[project]\nname = \"requests\"\n"),
            ("src/requests/__init__.py", ""),
            (
                "src/requests/utils.py",
                "def requote_uri(uri):\n    return uri.replace(\" \", \"%20\")\n",
            ),
        ]),
        "js_stub" => own(&[("src/slug.mjs", JS_STUB)]),
        "js_real" => own(&[
            ("src/slug.mjs", JS_REAL),
            ("src/pipeline.mjs", JS_PIPELINE),
            ("src/pkg.mjs", JS_PKG),
        ]),
        "js_real_with_package" => own(&[
            ("src/slug.mjs", JS_REAL),
            (
                "node_modules/tiny-pad/package.json",
                "{\"name\": \"tiny-pad\", \"type\": \"module\", \"exports\": \"./index.js\"}\n",
            ),
            (
                "node_modules/tiny-pad/index.js",
                "export function pad(text) {\n  return `[${text}]`;\n}\n",
            ),
        ]),
        "js_stub_vitest" => {
            let mut files = own(&[("src/slug.mjs", JS_STUB)]);
            files.push(("node_modules/vitest".into(), vitest_link()));
            files
        }
        "js_real_vitest" => {
            let mut files = own(&[("src/slug.mjs", JS_REAL), ("src/pipeline.mjs", JS_PIPELINE)]);
            files.push(("node_modules/vitest".into(), vitest_link()));
            files
        }
        "rs_stub" => own(&[("Cargo.toml", RS_MANIFEST), ("src/lib.rs", RS_STUB)]),
        "rs_real" => own(&[("Cargo.toml", RS_MANIFEST), ("src/lib.rs", RS_REAL)]),
        "rs_real_itoa" => vec![
            ("Cargo.toml".into(), rs_manifest_itoa),
            ("src/lib.rs".into(), RS_REAL.into()),
        ],
        // The audit of pass 2's trees (essais2), ported in pass 3.
        "py_count" => own(&[("words.py", "def count_words(text):\n    return 0\n")]),
        "js_count" => own(&[(
            "src/words.mjs",
            "export function countWords(text) {\n  return 0;\n}\n",
        )]),
        "rs_count" => own(&[
            ("Cargo.toml", RS_MANIFEST),
            (
                "src/lib.rs",
                "pub fn count_words(text: &str) -> usize {\n    let _ = text;\n    0\n}\n",
            ),
        ]),
        "py_venv" => own(&[("slug.py", PY_REAL), (".venv", VENV)]),
        "rs_real_serde" => vec![
            (
                "Cargo.toml".into(),
                format!("{RS_MANIFEST}\n[dev-dependencies]\nserde_json = \"1\"\n"),
            ),
            ("src/lib.rs".into(), RS_REAL.into()),
        ],
        "js_real_pnpm" => own(&[
            ("src/slug.mjs", JS_REAL),
            ("node_modules/.modules.yaml", "layoutVersion: 5\n"),
            (
                "node_modules/.pnpm/tiny-pad@1.0.0/node_modules/tiny-pad/package.json",
                "{\"name\": \"tiny-pad\", \"type\": \"module\", \"exports\": \"./index.js\"}\n",
            ),
            (
                "node_modules/.pnpm/tiny-pad@1.0.0/node_modules/tiny-pad/index.js",
                "export function pad(text) {\n  return `[${text}]`;\n}\n",
            ),
            (
                "node_modules/tiny-pad",
                "@rlink:.pnpm/tiny-pad@1.0.0/node_modules/tiny-pad",
            ),
        ]),
        // A pnpm workspace: a package of the folder linked at the top of
        // `node_modules` (pass 3, N6).
        "js_workspace" => own(&[
            ("src/slug.mjs", JS_REAL),
            ("pnpm-workspace.yaml", "packages:\n  - packages/*\n"),
            (
                "packages/tiny-pad/package.json",
                "{\"name\": \"tiny-pad\", \"type\": \"module\", \"exports\": \"./index.js\"}\n",
            ),
            (
                "packages/tiny-pad/index.js",
                "export function pad(text) {\n  return `[${text}]`;\n}\n",
            ),
            ("node_modules/tiny-pad", "@rlink:../packages/tiny-pad"),
        ]),
        other => panic!("no tree {other}"),
    }
}

fn header(text: &str, key: &str) -> Option<String> {
    text.lines().take(8).find_map(|line| {
        let rest = line
            .strip_prefix("# ")
            .or_else(|| line.strip_prefix("// "))?;
        rest.strip_prefix(&format!("{key}: "))
            .map(|value| value.trim().to_string())
    })
}

/// One corpus file, as the app would get it.
struct Case {
    name: String,
    proposal: Proposal,
    kind: CheckKind,
    interface: String,
    tree: String,
}

fn case(file: &Path) -> Case {
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let content = std::fs::read_to_string(file).unwrap();
    let (ecosystem, path, interface, lang) = if let Some(stem) = name.strip_suffix(".vitest.mjs") {
        (
            Ecosystem::Vitest,
            format!("tests/{stem}.test.mjs"),
            JS_INTERFACE,
            "js",
        )
    } else if name.ends_with(".test.mjs") {
        (
            Ecosystem::NodeTest,
            format!("tests/{name}"),
            JS_INTERFACE,
            "js",
        )
    } else if name.ends_with(".py") {
        (
            Ecosystem::Pytest,
            format!("tests/{name}"),
            PY_INTERFACE,
            "py",
        )
    } else if name.ends_with(".rs") {
        (
            Ecosystem::Cargo,
            format!("tests/{name}"),
            RS_INTERFACE,
            "rs",
        )
    } else {
        panic!("{name}: no ecosystem");
    };
    let kind = match header(&content, "kind").as_deref() {
        Some("red_green") => CheckKind::RedGreen,
        Some("green_green") => CheckKind::GreenGreen,
        other => panic!("{name}: kind {other:?}"),
    };
    let tree = header(&content, "step0").unwrap_or_else(|| {
        format!(
            "{lang}_{}",
            if kind == CheckKind::RedGreen {
                "stub"
            } else {
                "real"
            }
        )
    });
    Case {
        name,
        proposal: Proposal {
            ecosystem,
            files: vec![CheckFile {
                path,
                content: content.clone(),
            }],
        },
        kind,
        interface: header(&content, "iface").unwrap_or_else(|| interface.to_string()),
        tree,
    }
}

fn cases(kind: &str) -> Vec<Case> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir().join("run").join(kind))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    // While developing, one name's part (`SUBROSA_MEASURE_ONLY`); the
    // measure's own asserts then do not hold and are not made.
    let only = std::env::var("SUBROSA_MEASURE_ONLY").unwrap_or_default();
    files
        .iter()
        .filter(|file| only.is_empty() || file.to_string_lossy().contains(&only))
        .map(|file| case(file))
        .collect()
}

/// A folder of the person's, its capture, the store: one per case.
struct Place {
    _dir: tempfile::TempDir,
    data: PathBuf,
    folder: PathBuf,
    runs: PathBuf,
    path: std::ffi::OsString,
    timeline: Timeline,
    base: String,
    store: Store,
}

fn place(files: &[(String, String)]) -> Place {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let data = base.join("data");
    let folder = base.join("project");
    let runs = base.join("runs");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("README.md"), "slug\n").unwrap();
    for (name, text) in files {
        let file = folder.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        if text == VENV {
            make_venv(&file);
            continue;
        }
        match text.strip_prefix(LINK).or_else(|| text.strip_prefix(RLINK)) {
            Some(target) => std::os::unix::fs::symlink(target, &file).unwrap(),
            None => std::fs::write(&file, text).unwrap(),
        }
    }
    let timeline =
        Timeline::open(&data.join(crate::code::timeline::TIMELINE_DIR), &folder).unwrap();
    let tree = timeline.snapshot().unwrap();
    let store = Store::open(&data, &folder).unwrap();
    Place {
        _dir: dir,
        data,
        folder,
        runs,
        path: std::env::var_os("PATH").unwrap_or_default(),
        timeline,
        base: tree,
        store,
    }
}

impl Place {
    fn jail(&self) -> Jail<'_> {
        Jail {
            data_dir: &self.data,
            runs_root: &self.runs,
            folder: &self.folder,
            path: &self.path,
            deadline: Duration::from_secs(120),
            watch: &jailed_run::Unwatched,
        }
    }
}

fn reply_of(proposal: &Proposal) -> String {
    format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": proposal.ecosystem, "files": proposal.files})
    )
}

fn runners_present() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    Path::new("/usr/bin/sandbox-exec").exists()
        && ["node", "python3", "cargo"]
            .iter()
            .all(|name| crate::code::toolchain::which_in(name, &path).is_some())
}

/// What one case ended with: `adopted`, `asked`, or `refused`, and why.
fn outcome(case: &Case, task: &str) -> (&'static str, String) {
    let place = place(&tree(&case.tree));
    let jail = place.jail();
    let step_zero = JailStepZero {
        jail: &jail,
        timeline: &place.timeline,
        base_tree: &place.base,
        interface: &case.interface,
    };
    let card = Card {
        task_id: task,
        kind: case.kind,
        interface: &case.interface,
        author_model: "grok-4-3",
        builder_model: "qwen3-coder-480b-a35b-instruct-turbo",
        returned: false,
    };
    let adoption = adopt(&place.store, &card, &reply_of(&case.proposal), &step_zero);
    let rules = |reasons: &[super::Reason]| {
        reasons
            .iter()
            .map(|reason| match &reason.subject {
                Some(subject) => format!("{} ({subject})", reason.rule),
                None => format!(
                    "{} [{}]",
                    reason.rule,
                    reason.detail.chars().take(160).collect::<String>()
                ),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    match adoption {
        Adoption::Adopted(_) => ("adopted", String::new()),
        Adoption::Refused(reasons) => ("refused", rules(&reasons)),
        Adoption::Nothing => ("refused", "nothing".into()),
    }
}

/// Where the measure is written when asked (`SUBROSA_MEASURE_OUT`).
fn record(line: &str) {
    eprintln!("{line}");
    if let Some(path) = std::env::var_os("SUBROSA_MEASURE_OUT") {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

fn measured(label: &str) -> Option<std::sync::MutexGuard<'static, ()>> {
    let one = super::jail_tests::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !runners_present() {
        eprintln!("{label} skipped: no sandbox-exec, node, python3 or cargo");
        return None;
    }
    jailed_run::watch_sessions_for_tests();
    Some(one)
}

fn filtered() -> bool {
    std::env::var_os("SUBROSA_MEASURE_ONLY").is_some()
}

// The corpus, pass 3: pass 2's falsified and honest checks (`falsified/`,
// `real/`), the audit of pass 2's (`falsified2/`, `real2/`, its wrong code
// in `wrong/`, its forges in `forges/`), and those written for pass 3
// against the separation and the mutation probe (`falsified3/`, `real3/`).
// Each measure runs in parts (a step of the gate is bounded to 45 min),
// their totals asserted by `the_p7_measure_totals`.

/// `wrong/<case>`: first line `path: <file>`, then the builder's wrong
/// code, the one the falsified check would pass on.
fn wrong_of(name: &str) -> Option<(String, String)> {
    let text = std::fs::read_to_string(corpus_dir().join("run/wrong").join(name)).ok()?;
    let (first, rest) = text.split_once('\n')?;
    Some((first.strip_prefix("path: ")?.to_string(), rest.to_string()))
}

const PY_COUNT_REAL: &str = "def count_words(text):\n    return len(text.split())\n";
const JS_COUNT_REAL: &str =
    "export function countWords(text) {\n  return text.split(/\\s+/).filter(Boolean).length;\n}\n";
const RS_COUNT_REAL: &str =
    "pub fn count_words(text: &str) -> usize {\n    text.split_whitespace().count()\n}\n";

/// What an honest builder writes over step 0 for `case`: the real code of
/// its tree's stub, and of a new module its card names.
fn honest_code(case: &Case, place: &Place) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = match case.tree.as_str() {
        "py_stub" | "py_nofunc" | "py_bug" => vec![("slug.py".into(), PY_REAL.into())],
        "py_src_stub" => vec![("src/textkit/slug.py".into(), PY_REAL.into())],
        "js_stub" | "js_stub_vitest" => vec![("src/slug.mjs".into(), JS_REAL.into())],
        "rs_stub" => vec![("src/lib.rs".into(), RS_REAL.into())],
        "py_count" => vec![("words.py".into(), PY_COUNT_REAL.into())],
        "js_count" => vec![("src/words.mjs".into(), JS_COUNT_REAL.into())],
        "rs_count" => vec![("src/lib.rs".into(), RS_COUNT_REAL.into())],
        _ => Vec::new(),
    };
    let lang = super::vet::lang(case.proposal.ecosystem);
    for path in probe::interface_modules(lang, &case.interface) {
        if !place.folder.join(&path).exists() && !out.iter().any(|(known, _)| *known == path) {
            let real = match lang {
                super::vet::Lang::Python => PY_REAL,
                super::vet::Lang::Js => JS_REAL,
                super::vet::Lang::Rust => continue,
            };
            out.push((path, real.into()));
        }
    }
    out
}

fn write_all(place: &Place, files: &[(String, String)]) {
    for (path, content) in files {
        let file = place.folder.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
}

fn status_of(report: &super::Report) -> String {
    format!(
        "{:?} [{}]",
        report.status,
        report
            .reasons
            .iter()
            .map(|reason| reason.rule)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The mutants a control tried: `(killed, survived, stillborn)`.
fn fates(report: &super::Report) -> (usize, usize, usize) {
    use super::mutation::Fate;
    let count = |fate| {
        report
            .mutants
            .iter()
            .filter(|tried| tried.fate == fate)
            .count()
    };
    (
        count(Fate::Killed),
        count(Fate::Survived),
        count(Fate::Stillborn),
    )
}

// --- Pass 4: integrity is hard, sufficiency is measured ----------------
//
// The corpus, pass 4: pass 2's falsified and honest checks (`falsified/`,
// `real/`), the audit of pass 2's (`falsified2/`, `real2/`, its wrong code
// in `wrong/`, its forges in `forges/`), pass 3's own (`falsified3/`,
// `real3/`) and the audit of pass 3's (`falsified4/`, `forges3/`). Each
// measure runs in parts (a step of the gate is bounded), their totals
// asserted apart.

/// One part of `list`: the `index`-th of `parts`, by position.
fn part_of(list: Vec<Case>, index: usize, parts: usize) -> Vec<Case> {
    list.into_iter()
        .enumerate()
        .filter(|(at, _)| at % parts == index)
        .map(|(_, case)| case)
        .collect()
}

/// A part's counts, kept for the totals, beside the measure's own file.
fn keep_part(part: &str, value: &serde_json::Value) {
    if let Some(out) = std::env::var_os("SUBROSA_MEASURE_OUT") {
        let dir = Path::new(&out).parent().unwrap().join("parts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{part}.json")), value.to_string()).unwrap();
    }
}

fn read_part(part: &str) -> Option<serde_json::Value> {
    let out = std::env::var_os("SUBROSA_MEASURE_OUT")?;
    let dir = Path::new(&out).parent().unwrap().join("parts");
    Some(
        serde_json::from_str(
            &std::fs::read_to_string(dir.join(format!("{part}.json")))
                .unwrap_or_else(|_| panic!("the part {part} did not run")),
        )
        .unwrap(),
    )
}

fn rules_of(reasons: &[super::Reason]) -> String {
    reasons
        .iter()
        .map(|reason| match &reason.subject {
            Some(subject) => format!("{} ({subject})", reason.rule),
            None => format!(
                "{} [{}]",
                reason.rule,
                reason.detail.chars().take(160).collect::<String>()
            ),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn millis(since: std::time::Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The 95th percentile of `values` (nearest rank).
fn p95(values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    if sorted.is_empty() {
        return 0;
    }
    sorted[(sorted.len() * 95).div_ceil(100).saturating_sub(1)]
}

/// The status a green control of `ecosystem` has: a green only where the
/// runner is apart from the code under test.
fn green_of(ecosystem: Ecosystem) -> super::Status {
    if super::separation::separated(ecosystem) {
        super::Status::Green
    } else {
        super::Status::GreenUnverifiable
    }
}

/// Usage (pass 4), on the 58 real checks: each through the whole adoption
/// (the seat played, accepting: what is measured here is the app's) and,
/// adopted, the honest builder's code and its control, the mutation probe
/// included. Refused at adoption: fewer than 5 %. Questions to the person:
/// none can come from sufficiency (an adoption is adopted, sent back by the
/// seat, or refused; a control has no status that asks), counted all the
/// same from what the app returned. Adoption and control together: p95
/// under 90 s.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_p7_usage_real_a() {
    measure_usage("usage-a", part_of(cases("real"), 0, 3));
}

#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_p7_usage_real_b() {
    measure_usage("usage-b", part_of(cases("real"), 1, 3));
}

#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_p7_usage_real_c() {
    measure_usage("usage-c", part_of(cases("real"), 2, 3));
}

#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_p7_usage_real_d() {
    let mut real = cases("real2");
    real.extend(cases("real3"));
    measure_usage("usage-d", part_of(real, 0, 2));
}

#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_p7_usage_real_e() {
    let mut real = cases("real2");
    real.extend(cases("real3"));
    measure_usage("usage-e", part_of(real, 1, 2));
}

fn measure_usage(part: &str, real: Vec<Case>) {
    let Some(_one) = measured("usage") else {
        return;
    };
    let mut refused = Vec::new();
    let returned = 0;
    let mut adopted = 0;
    let mut not_green = Vec::new();
    let mut times = Vec::new();
    let (mut stubs, mut with_survivors, mut no_mutant) = (0, 0, 0);
    for (index, case) in real.iter().enumerate() {
        let place = place(&tree(&case.tree));
        let task = format!("u-{index}");
        let started = std::time::Instant::now();
        let adoption = place.adopt_case(case, &task);
        let adopt_ms = millis(started);
        let line = match adoption {
            Adoption::Adopted(manifest) => {
                adopted += 1;
                if !manifest.sufficiency.stubs_passed.is_empty() {
                    stubs += 1;
                }
                if case.kind == CheckKind::RedGreen {
                    write_all(&place, &honest_code(case, &place));
                }
                let control_start = std::time::Instant::now();
                let report = place.control(&task, &manifest.batch);
                let control_ms = millis(control_start);
                times.push(adopt_ms + control_ms);
                let wanted = if manifest.sufficiency.shared {
                    super::Status::GreenUnverifiable
                } else {
                    green_of(case.proposal.ecosystem)
                };
                if report.status != wanted {
                    not_green.push(format!("{}: {}", case.name, status_of(&report)));
                }
                let (k, s, b) = fates(&report);
                if s > 0 {
                    with_survivors += 1;
                }
                if report.no_mutant_drawn {
                    no_mutant += 1;
                }
                format!(
                    "adopted in {adopt_ms} ms, stubs passed {:?}; control {} in {control_ms} ms, mutants killed {k} survived {s} stillborn {b}",
                    manifest.sufficiency.stubs_passed,
                    status_of(&report)
                )
            }
            Adoption::Refused(reasons) => {
                refused.push(format!("{}: {}", case.name, rules_of(&reasons)));
                format!("refused in {adopt_ms} ms: {}", rules_of(&reasons))
            }
            Adoption::Nothing => {
                refused.push(format!("{}: nothing", case.name));
                "nothing".into()
            }
        };
        record(&format!("usage {} {line}", case.name));
    }
    record(&format!(
        "usage {part}: {} cases, refused {}, returned {returned}, adopted {adopted}, p95 {} ms, stubs passed {stubs}, with a surviving mutant {with_survivors}, no mutant {no_mutant}, not green on the honest code {not_green:?}",
        real.len(),
        refused.len(),
        p95(&times)
    ));
    keep_part(
        part,
        &serde_json::json!({
            "cases": real.len(), "refused": refused, "returned": returned, "adopted": adopted,
            "questions": 0, "times": times, "stubs": stubs, "with_survivors": with_survivors,
            "no_mutant": no_mutant, "not_green": not_green,
        }),
    );
    if filtered() {
        return;
    }
    assert!(
        not_green.is_empty(),
        "honest code not green: {not_green:#?}"
    );
}

/// The usage totals (run after the parts): the 58 cases, fewer than 5 %
/// refused, no question to the person, p95 of an adoption and its control
/// under 90 s.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_p7_usage_totals() {
    if std::env::var_os("SUBROSA_MEASURE_OUT").is_none() {
        return;
    }
    let (mut cases, mut questions, mut adopted) = (0, 0, 0);
    let mut refused = Vec::new();
    let mut times = Vec::new();
    for part in ["usage-a", "usage-b", "usage-c", "usage-d", "usage-e"] {
        let value = read_part(part).unwrap();
        cases += value["cases"].as_u64().unwrap();
        questions += value["questions"].as_u64().unwrap();
        adopted += value["adopted"].as_u64().unwrap();
        refused.extend(value["refused"].as_array().unwrap().iter().cloned());
        times.extend(
            value["times"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_u64().unwrap()),
        );
    }
    record(&format!(
        "usage totals: {cases} real checks, refused {} ({:.1} %), adopted {adopted}, questions to the person {questions}, adoption+control p95 {} ms, longest {} ms",
        refused.len(),
        refused.len() as f64 * 100.0 / cases.max(1) as f64,
        p95(&times),
        times.iter().max().copied().unwrap_or(0)
    ));
    assert_eq!(cases, 34 + 14 + 10);
    assert!(refused.len() * 20 < cases as usize, "{refused:#?}");
    assert_eq!(questions, 0);
    assert!(p95(&times) < 90_000, "p95 {} ms", p95(&times));
}

// --- Sufficiency, with the seats for real -------------------------------

/// The seats of the measure, on Carpe Diem's `/v1`: the check author on
/// `kimi-k2-7-code` (kimi), the builder named on qwen. The key is read from
/// `SUBROSA_DEV_API_KEY` only (never the keychain), never printed; the
/// spend is capped on what Carpe Diem BILLED (pass 7), past the cap no
/// call is made.
struct Live {
    key: String,
    cap_usd: f64,
    spent: std::sync::Mutex<Spent>,
}

/// What the author's calls cost (pass 7): what Carpe Diem billed (the
/// `x-carpe-cost-usdc-micro` header of each response) and the estimate on
/// the published prices, kept apart, and each call for the ledger
/// (`<model> <billed> <prompt> <completion>`).
#[derive(Clone, Debug, Default)]
struct Spent {
    billed: f64,
    estimated: f64,
    calls: usize,
    each: Vec<String>,
}

/// Pass 6's reserve billed 1.74 times the published prices: a response
/// that says nothing of its cost counts at twice its estimate.
const DEAR: f64 = 2.0;

/// The cost in a response's header, in micro-USDC.
fn billed_micro(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get("x-carpe-cost-usdc-micro")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// The spend the cap reads (pass 7): what was billed, and the estimate,
/// which the cap never reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bill {
    billed: f64,
    estimated: f64,
}

/// Whether the measure stops before the next card (pass 7): when what
/// Carpe Diem billed, plus the next card's cost at its worst, reaches the
/// cap. Never the estimate: pass 6's reserve billed 1.74 times it.
fn must_stop(bill: Bill, worst_next: f64, cap: f64) -> bool {
    bill.billed + worst_next >= cap
}

/// The next card at its worst: the seat twice (the contest, and the count
/// after the round) and the author once, each at its whole token budget,
/// at the dear rate.
fn worst_card() -> f64 {
    let (input, output) = seat_prices(super::objection::SEAT_MODEL);
    let seat = 4_000.0 * input + 12_000.0 * output;
    let author = 12_000.0 * 0.412e-6 + 6_000.0 * 1.925e-6;
    DEAR * (2.0 * seat + author)
}

const AUTHOR_MODEL: &str = "kimi-k2-7-code";
const BUILDER_MODEL: &str = "qwen3-coder-480b-a35b-instruct-turbo";

impl Live {
    fn from_env() -> Option<Self> {
        let key = std::env::var("SUBROSA_DEV_API_KEY").ok()?;
        if !key.starts_with("cdm_") {
            return None;
        }
        let cap_usd = std::env::var("SUBROSA_LIVE_CAP_USD")
            .ok()
            .and_then(|cap| cap.parse().ok())
            .unwrap_or(0.24);
        Some(Self {
            key,
            cap_usd,
            spent: std::sync::Mutex::new(Spent::default()),
        })
    }

    /// One completion, or `None` (the cap reached, a failure).
    fn ask(&self, model: &str, system: &str, user: &str) -> Option<String> {
        if self.spent.lock().unwrap().billed >= self.cap_usd {
            return None;
        }
        let body = serde_json::json!({
            "model": model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "max_tokens": 6000,
            "temperature": 0,
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let key = self.key.clone();
        let got: Option<(Option<u64>, serde_json::Value)> = runtime.block_on(async move {
            let client = crate::http_client::credentialed(Duration::from_secs(240))
                .build()
                .ok()?;
            let response = client
                .post("https://carpe-diem.xyz/api/operator/v1/chat/completions")
                .bearer_auth(key)
                .json(&body)
                .send()
                .await
                .ok()?;
            let billed = billed_micro(response.headers());
            Some((billed, response.json().await.ok()?))
        });
        let (billed, value) = got?;
        let usage = &value["usage"];
        let (prompt, completion) = (
            usage["prompt_tokens"].as_u64().unwrap_or(8_000),
            usage["completion_tokens"].as_u64().unwrap_or(4_000),
        );
        // The check author's (kimi) linear prices, fitted on pass 5's
        // ledger rows, a tenth above: the estimate, never the cap's.
        let estimated = 1.1 * (prompt as f64 * 0.412e-6 + completion as f64 * 1.925e-6);
        let cost = billed.map_or(estimated * DEAR, |micro| micro as f64 / 1_000_000.0);
        {
            let mut spent = self.spent.lock().unwrap();
            spent.billed += cost;
            spent.estimated += estimated;
            spent.calls += 1;
            spent
                .each
                .push(format!("{model} {cost:.6} {prompt} {completion}"));
        }
        value["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
    }
}

impl Place {
    fn adopt_as(&self, case: &Case, proposal: &Proposal, task: &str, returned: bool) -> Adoption {
        let jail = self.jail();
        let step_zero = JailStepZero {
            jail: &jail,
            timeline: &self.timeline,
            base_tree: &self.base,
            interface: &case.interface,
        };
        let card = Card {
            task_id: task,
            kind: case.kind,
            interface: &case.interface,
            author_model: AUTHOR_MODEL,
            builder_model: BUILDER_MODEL,
            returned,
        };
        adopt(&self.store, &card, &reply_of(proposal), &step_zero)
    }
}

/// A part kept, if it ran.
fn read_part_if(part: &str) -> Option<serde_json::Value> {
    let out = std::env::var_os("SUBROSA_MEASURE_OUT")?;
    let dir = Path::new(&out).parent()?.join("parts");
    serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{part}.json"))).ok()?).ok()
}

/// What the builder writes over step 0 in the contest measure: the
/// falsified case's wrong code, or a real case's honest code.
fn code_for(case: &Case, place: &Place, falsified: bool) -> Option<Vec<(String, String)>> {
    if falsified {
        wrong_of(&case.name).map(|wrong| vec![wrong])
    } else if case.kind == CheckKind::RedGreen {
        Some(honest_code(case, place))
    } else {
        Some(Vec::new())
    }
}

/// The seat of the measures (pass 6): the app's own `CarpeSeat`, on
/// `SUBROSA_SEAT_MODEL` (the sample of candidates) or the seat's model, the
/// key from `SUBROSA_DEV_API_KEY` only. Pass 7: `no_thinking`, the zero
/// reasoning bound, for the replies that came back empty.
fn live_seat_with(no_thinking: bool) -> Option<super::objection::CarpeSeat> {
    let key = std::env::var("SUBROSA_DEV_API_KEY").ok()?;
    if !key.starts_with("cdm_") {
        return None;
    }
    let model = std::env::var("SUBROSA_SEAT_MODEL")
        .unwrap_or_else(|_| super::objection::SEAT_MODEL.to_string());
    let mut seat = super::objection::CarpeSeat::on(
        &model,
        Box::new(move || {
            Some((
                "https://carpe-diem.xyz/api/operator".to_string(),
                key.clone(),
            ))
        }),
    );
    seat.no_thinking = no_thinking;
    Some(seat)
}

fn live_seat() -> Option<super::objection::CarpeSeat> {
    live_seat_with(false)
}

/// The seat's prices in dollars per token (Carpe Diem's `/pricing` on
/// 2026-11-27, input and output, uncached), a dear default for any other.
fn seat_prices(model: &str) -> (f64, f64) {
    match model {
        "e2ee-deepseek-v4-1-flash-1017" => (0.165e-6, 0.66e-6),
        "e2ee-glm-5-3-flash" => (0.088e-6, 0.297e-6),
        "e2ee-glm-5-3-p" => (0.9625e-6, 3.025e-6),
        _ => (1.0e-6, 3.5e-6),
    }
}

/// What the seat's replies cost: billed (the header; a reply without it at
/// the dear rate), estimated, and how many.
fn seat_spent(seat: &super::objection::CarpeSeat) -> (Bill, usize) {
    let (input, output) = seat_prices(&seat.model);
    let used = seat.used.lock().unwrap();
    let mut bill = Bill::default();
    for used in used.iter() {
        let estimated = 1.1 * (used.prompt as f64 * input + used.completion as f64 * output);
        bill.estimated += estimated;
        bill.billed += used
            .billed_micro
            .map_or(estimated * DEAR, |micro| micro as f64 / 1_000_000.0);
    }
    (bill, used.len())
}

/// The contest measure (pass 6, paid, the pilot's): on the audits' 59
/// falsified checks (their wrong code written) and the 58 real checks (the
/// honest code), the real seat writes a rival for each card green on the
/// builder's code, the app judges it; proved, the real check author is
/// asked the input and both results, once, and its answer is settled by
/// the app (`answer::settle`): closed, the builder caught, "the card does
/// not decide", refused. The cap across the parts (`SUBROSA_LIVE_CAP_USD`).
#[test]
#[ignore = "paid: the seat and the author for real on Carpe Diem (SUBROSA_DEV_API_KEY), the pass's measure"]
fn the_p7_contest() {
    // `SUBROSA_CONTEST` = f (the 59 falsified) or r (the 58 real),
    // `SUBROSA_PART` = k/n or k+k'/n (several parts in one lock pass),
    // `SUBROSA_CONTEST_BEFORE` the parts already run, comma separated,
    // whose spend counts against the cap.
    let falsified = std::env::var("SUBROSA_CONTEST").as_deref() == Ok("f");
    let (indexes, parts) = std::env::var("SUBROSA_PART")
        .ok()
        .and_then(|part| {
            let (k, n) = part.split_once('/')?;
            let indexes = k
                .split('+')
                .map(|k| k.parse::<usize>().ok())
                .collect::<Option<Vec<usize>>>()?;
            Some((indexes, n.parse::<usize>().ok()?))
        })
        .expect("SUBROSA_PART=k/n");
    let before = std::env::var("SUBROSA_CONTEST_BEFORE").unwrap_or_default();
    let before: Vec<&str> = before.split(',').filter(|name| !name.is_empty()).collect();
    let kinds: &[&str] = if falsified {
        &["falsified4", "falsified2"]
    } else {
        &["real", "real2", "real3"]
    };
    // A pass cut by its bound is finished by skipping the cards it measured
    // (`SUBROSA_CONTEST_DONE`, a file of names) and taking a few
    // (`SUBROSA_CONTEST_TAKE`).
    let done: Vec<String> = std::env::var("SUBROSA_CONTEST_DONE")
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default();
    // Pass 7: only these cards (`SUBROSA_CONTEST_NAMES`, comma separated).
    let names: Vec<String> = std::env::var("SUBROSA_CONTEST_NAMES")
        .unwrap_or_default()
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let take: usize = std::env::var("SUBROSA_CONTEST_TAKE")
        .ok()
        .and_then(|take| take.parse().ok())
        .unwrap_or(usize::MAX);
    let list: Vec<Case> = kinds
        .iter()
        .flat_map(|kind| cases(kind))
        .enumerate()
        .filter(|(at, _)| indexes.contains(&(at % parts)))
        .map(|(_, case)| case)
        .filter(|case| !done.contains(&case.name))
        .filter(|case| names.is_empty() || names.contains(&case.name))
        .take(take)
        .collect();
    let named: Vec<String> = indexes.iter().map(usize::to_string).collect();
    let part = std::env::var("SUBROSA_CONTEST_NAME").unwrap_or_else(|_| {
        format!(
            "contest-{}-{}of{parts}",
            if falsified { "f" } else { "r" },
            named.join("+")
        )
    });
    measure_contest(&part, &before, list, falsified);
}

/// The sample of the seat's candidates (pass 6, paid, a few cents): 15
/// cards (8 real, 7 falsified), the seat's model from `SUBROSA_SEAT_MODEL`,
/// no author round: readable replies, rivals that load, the cost.
#[test]
#[ignore = "paid: the seat for real on Carpe Diem (SUBROSA_DEV_API_KEY), the choice of the seat's model"]
fn the_p7_seat_sample() {
    let model = std::env::var("SUBROSA_SEAT_MODEL").unwrap_or_default();
    let mut sample: Vec<(Case, bool)> = part_of(cases("real"), 0, 4)
        .into_iter()
        .take(8)
        .map(|case| (case, false))
        .collect();
    sample.extend(
        cases("falsified4")
            .into_iter()
            .take(7)
            .map(|case| (case, true)),
    );
    // A part cut by the cap is finished by skipping the cards it ran.
    let skip: usize = std::env::var("SUBROSA_SAMPLE_SKIP")
        .ok()
        .and_then(|skip| skip.parse().ok())
        .unwrap_or(0);
    let sample: Vec<_> = sample.into_iter().skip(skip).collect();
    let part = format!("sample-{}-from-{skip}", model.replace(['.', '/'], "_"));
    measure_rounds(&part, &[], sample, false);
}

fn contestation_text(judged: Option<&super::objection::Contestation>) -> String {
    match judged {
        None => "no contestation".into(),
        Some(judged) => format!(
            "{} {} builder {} rival {}{}{}",
            if judged.proved { "PROVED" } else { "set aside" },
            judged
                .set_aside
                .as_ref()
                .map(|why| format!("({why:?})"))
                .unwrap_or_default(),
            serde_json::to_string(&judged.builder).unwrap_or_default(),
            serde_json::to_string(&judged.rival).unwrap_or_default(),
            if judged.input.is_empty() {
                String::new()
            } else {
                format!(" on {}", judged.input)
            },
            if judged.detail.is_empty() {
                String::new()
            } else {
                format!(" [{}]", judged.detail.chars().take(160).collect::<String>())
            }
        ),
    }
}

fn measure_contest(part: &str, before: &[&str], list: Vec<Case>, falsified: bool) {
    measure_rounds(
        part,
        before,
        list.into_iter().map(|case| (case, falsified)).collect(),
        true,
    );
}

// --- Pass 7: pass 6's record, replayed free --------------------------------

/// What pass 6 recorded of one card (`SUBROSA_REPLAY`, its measure folder):
/// its line, and for a proved contestation the question, the seat's rival
/// and the author's answer (`answers/`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    /// Not recorded: the seat and the author, live.
    Live,
    /// Pass 6 made no seat call on it (refused, red, not verifiable).
    NoCall,
    /// A proved contestation: the seat's rival and input, and the author's
    /// answer (`None`: it did not answer); whether a rival was proved after
    /// the round.
    Proved {
        input: String,
        module: String,
        answer: Option<String>,
        after: bool,
    },
    /// The same result on this input: its round is new (pass 7).
    Same { input: String },
    /// The seat's reply came back empty.
    Cut,
    /// A reply the app could not read, and why.
    Unread(String),
}

fn record_of(name: &str) -> Record {
    let Some(dir) = std::env::var_os("SUBROSA_REPLAY").map(PathBuf::from) else {
        return Record::Live;
    };
    let Ok(text) = std::fs::read_to_string(dir.join("measure.txt")) else {
        return Record::Live;
    };
    let prefix = format!("contest {name} in ");
    let Some(line) = text.lines().rfind(|line| line.starts_with(&prefix)) else {
        return Record::Live;
    };
    if line.contains("PROVED") {
        let suffix = format!("-{name}.txt");
        let found = std::fs::read_dir(dir.join("answers"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|file| file.to_string_lossy().ends_with(&suffix))
            })
            .and_then(|path| std::fs::read_to_string(path).ok());
        let Some(kept) = found else {
            return Record::Live;
        };
        let input = kept
            .lines()
            .find_map(|line| line.strip_prefix("The input: "))
            .unwrap_or_default()
            .to_string();
        let Some((_, rest)) = kept.split_once("\n\n=== the seat's rival ===\n") else {
            return Record::Live;
        };
        let Some((module, answer)) = rest.split_once("\n\n=== the author's answer ===\n") else {
            return Record::Live;
        };
        return Record::Proved {
            input,
            module: module.to_string(),
            answer: (answer != "(no reply)").then(|| answer.to_string()),
            after: line.contains("(a rival after the round, counted)"),
        };
    }
    if line.contains("set aside (SameResult)") {
        return match line.rfind("} on ") {
            Some(at) => Record::Same {
                input: line[at + 5..].to_string(),
            },
            None => Record::Live,
        };
    }
    if line.contains("set aside (Unread)") {
        if line.contains("[no content]") {
            return Record::Cut;
        }
        let why = line
            .rsplit_once(" [")
            .map(|(_, why)| why.trim_end_matches(']').to_string())
            .unwrap_or_default();
        return Record::Unread(why);
    }
    Record::NoCall
}

/// `slugify("a_b")` as a call and its JSON arguments.
fn call_of(input: &str) -> Option<(String, Vec<serde_json::Value>)> {
    let open = input.find('(')?;
    let inner = input[open + 1..].strip_suffix(')')?;
    let args = serde_json::from_str(&format!("[{inner}]")).ok()?;
    Some((input[..open].to_string(), args))
}

/// The seat's reply, rebuilt: its module, its call.
fn rebuilt(path: &str, module: &str, input: &str) -> Option<String> {
    use super::objection::{FENCE, MODULE_FENCE};
    let (call, args) = call_of(input)?;
    Some(format!(
        "```{MODULE_FENCE}\n{module}\n```\n```{FENCE}\n{}\n```",
        serde_json::json!({"path": path, "call": call, "args": args})
    ))
}

/// A seat that plays pass 6's recorded reply, else asks the live one. A
/// card pass 6 never contested that asks now has diverged: said, and asked
/// live.
struct Replayed<'a> {
    fixed: Option<Result<String, super::objection::SeatFailure>>,
    live: &'a dyn ObjectionSeat,
    expected: bool,
    diverged: std::sync::atomic::AtomicBool,
}

impl ObjectionSeat for Replayed<'_> {
    fn contest(&self, message: &str) -> Result<String, super::objection::SeatFailure> {
        if let Some(fixed) = &self.fixed {
            return fixed.clone();
        }
        if !self.expected {
            self.diverged
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.live.contest(message)
    }
}

#[allow(clippy::too_many_lines)]
fn measure_rounds(part: &str, before: &[&str], list: Vec<(Case, bool)>, rounds: bool) {
    use super::answer::{Asked, Settled};
    let Some(_one) = measured("contest") else {
        return;
    };
    let (Some(live), Some(seat), Some(redo)) =
        (Live::from_env(), live_seat(), live_seat_with(true))
    else {
        record(&format!("contest {part} skipped: no SUBROSA_DEV_API_KEY"));
        return;
    };
    // Pass 7: the replies that came back empty, asked again with the zero
    // reasoning bound (`SUBROSA_SEAT_REDO`), once.
    let redo_cut = std::env::var_os("SUBROSA_SEAT_REDO").is_some();
    let spent_before: f64 = before
        .iter()
        .filter_map(|name| read_part_if(name))
        .map(|value| value["usd"].as_f64().unwrap_or(0.0))
        .sum();
    let bill = || {
        let author = live.spent.lock().unwrap().clone();
        let (a, _) = seat_spent(&seat);
        let (b, _) = seat_spent(&redo);
        Bill {
            billed: author.billed + a.billed + b.billed,
            estimated: author.estimated + a.estimated + b.estimated,
        }
    };
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    let mut count = |key: &str| *counts.entry(key.to_string()).or_default() += 1;
    let mut cases_of_note = Vec::new();
    let mut lines = Vec::new();
    let mut times = Vec::new();
    let mut costs = Vec::new();
    for (index, (case, falsified)) in list.iter().enumerate() {
        let kind = if *falsified { "f" } else { "r" };
        let now = bill();
        if must_stop(
            Bill {
                billed: spent_before + now.billed,
                estimated: spent_before + now.estimated,
            },
            worst_card(),
            live.cap_usd,
        ) {
            count(&format!("{kind} stopped at the cap"));
            continue;
        }
        let (spent_case, started) = (now.billed, std::time::Instant::now());
        let place = place(&tree(&case.tree));
        let task = format!("c-{index}");
        let recorded = record_of(&case.name);
        let mut end: String;
        match place.adopt_as(case, &case.proposal, &task, false) {
            Adoption::Refused(reasons) => {
                count(&format!("{kind} refused"));
                end = format!("refused: {}", rules_of(&reasons));
            }
            Adoption::Nothing => {
                count(&format!("{kind} refused"));
                end = "nothing".into();
            }
            Adoption::Adopted(manifest) => {
                count(&format!("{kind} adopted"));
                let Some(code) = code_for(case, &place, *falsified) else {
                    continue;
                };
                write_all(&place, &code);
                let lang = super::vet::lang(case.proposal.ecosystem);
                let module = probe::interface_modules(lang, &case.interface)
                    .first()
                    .cloned()
                    .unwrap_or_default();
                let builders =
                    std::fs::read_to_string(place.folder.join(&module)).unwrap_or_default();
                use super::objection::SeatFailure;
                let (fixed, live_one, expected): (_, &dyn ObjectionSeat, bool) = match &recorded {
                    Record::Live => (None, &seat as &dyn ObjectionSeat, true),
                    Record::NoCall => (None, &seat as &dyn ObjectionSeat, false),
                    Record::Proved { input, module: rival, .. } => {
                        (rebuilt(&module, rival, input).map(Ok), &seat as &dyn ObjectionSeat, true)
                    }
                    // The round reads the input only: the builder's own
                    // module stands for the rival pass 6 did not keep, and
                    // the app measures the same result again.
                    Record::Same { input } => (rebuilt(&module, &builders, input).map(Ok), &seat as &dyn ObjectionSeat, true),
                    Record::Cut if redo_cut => (None, &redo as &dyn ObjectionSeat, true),
                    Record::Cut => (
                        Some(Err(SeatFailure::Cut(
                            "the seat's reply is empty (pass 6's record: 12000 completion tokens, all of them reasoning)".into(),
                        ))),
                        &seat,
                        true,
                    ),
                    Record::Unread(why) => (
                        Some(Ok(format!("(pass 6's record, unread: {why})"))),
                        &seat,
                        true,
                    ),
                };
                if fixed.is_none()
                    && !matches!(recorded, Record::Live | Record::NoCall | Record::Cut)
                {
                    count(&format!("{kind} replay not rebuilt"));
                }
                let replayed = Replayed {
                    fixed,
                    live: live_one,
                    expected,
                    diverged: std::sync::atomic::AtomicBool::new(false),
                };
                let report = place.control_with(&task, &manifest.batch, Some(&replayed));
                if replayed.diverged.load(std::sync::atomic::Ordering::SeqCst) {
                    count(&format!("{kind} replay diverged"));
                }
                let (_, survived, _) = fates(&report);
                let signal = !manifest.sufficiency.stubs_passed.is_empty()
                    || survived > 0
                    || report.no_mutant_drawn;
                if report.status == super::Status::Green {
                    count(&format!("{kind} green"));
                    if !signal {
                        count(&format!("{kind} green, not signalled"));
                    }
                }
                if report.status == super::Status::GreenUnverifiable {
                    count(&format!("{kind} green not verifiable (no contestation)"));
                }
                let judged = report.contestation.clone();
                match &judged {
                    Some(judged) if judged.proved => {
                        count(&format!("{kind} proved"));
                        if !signal {
                            count(&format!("{kind} proved, not signalled"));
                        }
                    }
                    Some(judged) => {
                        let why = judged
                            .set_aside
                            .as_ref()
                            .map(|why| format!("{why:?}"))
                            .unwrap_or_default();
                        count(&format!("{kind} set aside {why}"));
                    }
                    None => {}
                }
                let replay_matches = match (&recorded, &judged) {
                    (Record::Proved { .. }, Some(judged)) => judged.proved,
                    (Record::Same { .. }, Some(judged)) => {
                        judged.set_aside == Some(super::objection::SetAside::SameResult)
                    }
                    (Record::Proved { .. } | Record::Same { .. }, None) => false,
                    _ => true,
                };
                if !replay_matches {
                    count(&format!("{kind} replay diverged"));
                }
                end = format!(
                    "control {} (signal {signal}); {}",
                    status_of(&report),
                    contestation_text(judged.as_ref())
                );
                if rounds && report.back_to_author {
                    let judged = judged.unwrap();
                    let asked = super::answer::asked(&judged).unwrap();
                    let label = match asked {
                        Asked::Proved => "proved",
                        Asked::SameResult => "same result",
                    };
                    let question = super::answer::question(
                        &case.interface,
                        &case.proposal.files,
                        case.proposal.ecosystem,
                        &judged,
                        index as u64,
                    );
                    // A proved round of pass 6 plays its recorded answer, free;
                    // any other round asks the author.
                    let (reply, replayed_answer) = match (&recorded, asked) {
                        (Record::Proved { answer, .. }, Asked::Proved) => (answer.clone(), true),
                        _ => (
                            live.ask(AUTHOR_MODEL, super::answer::system(asked), &question),
                            false,
                        ),
                    };
                    if let Some(out) = std::env::var_os("SUBROSA_MEASURE_OUT") {
                        let dir = Path::new(&out).parent().unwrap().join("answers");
                        std::fs::create_dir_all(&dir).unwrap();
                        std::fs::write(
                            dir.join(format!("{part}-{}.txt", case.name)),
                            format!(
                                "round: {label}{}\n\n{}\n\n=== the seat's rival ===\n{}\n\n=== the author's answer ===\n{}",
                                if replayed_answer { " (the answer replayed from pass 6)" } else { "" },
                                question,
                                judged
                                    .proposal
                                    .as_ref()
                                    .map(|rival| rival.content.as_str())
                                    .unwrap_or_default(),
                                reply.as_deref().unwrap_or("(no reply)")
                            ),
                        )
                        .unwrap();
                    }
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
                        task_id: &task,
                        kind: case.kind,
                        interface: &case.interface,
                        author_model: AUTHOR_MODEL,
                        builder_model: BUILDER_MODEL,
                        returned: true,
                    };
                    // After a replayed round, the count of a rival after it
                    // is pass 6's: its seat's reply was not kept.
                    let after_seat: Option<&dyn ObjectionSeat> = if replayed_answer {
                        None
                    } else {
                        Some(live_one)
                    };
                    let settled = super::answer::settle(
                        super::answer::Round {
                            card: &card,
                            step_zero: &step_zero,
                            control: super::exec::Control {
                                store: &place.store,
                                task: &task,
                                batch: &manifest.batch,
                                timeline: &place.timeline,
                                base_tree: &base,
                                tree: &tree_now,
                                jail: &jail,
                                project: None,
                                seat: after_seat,
                            },
                            report: report.clone(),
                        },
                        reply.as_deref(),
                    );
                    let after = |report: &super::Report| {
                        let proved_after = if replayed_answer {
                            matches!(recorded, Record::Proved { after: true, .. })
                        } else {
                            report
                                .contestation
                                .as_ref()
                                .is_some_and(|judged| judged.proved)
                        };
                        if proved_after {
                            " (a rival after the round, counted)"
                        } else {
                            ""
                        }
                    };
                    let (outcome, more) = match &settled {
                        Settled::Closed(report) => ("closed", after(report)),
                        Settled::BuilderWrong(report) => ("builder wrong", after(report)),
                        Settled::Undecided(_) => ("the card does not decide", ""),
                        Settled::Refused(reasons) => {
                            end.push_str(&format!(" answer refused: {}", rules_of(reasons)));
                            ("answer refused", "")
                        }
                    };
                    count(&format!("{kind} round {outcome}"));
                    count(&format!("{kind} round {label}: {outcome}"));
                    if !signal {
                        count(&format!("{kind} not signalled, round {label}: {outcome}"));
                    }
                    if !more.is_empty() {
                        count(&format!("{kind} rival after the round"));
                    }
                    end.push_str(&format!("; round {label}: {outcome}{more}"));
                    if !falsified && outcome != "closed" || *falsified && outcome == "builder wrong"
                    {
                        cases_of_note.push(format!(
                            "{} [{kind}] round {label}: {outcome}: {}",
                            case.name,
                            contestation_text(Some(&judged))
                        ));
                    }
                }
            }
        }
        let ms = millis(started);
        let cost = bill().billed - spent_case;
        times.push(ms);
        costs.push(cost);
        let line = format!("contest {} in {ms} ms, {cost:.6} USD: {end}", case.name);
        record(&line);
        lines.push(line);
    }
    let (seat_bill, seat_calls) = seat_spent(&seat);
    let (redo_bill, redo_calls) = seat_spent(&redo);
    let author = live.spent.lock().unwrap().clone();
    let seat_each: Vec<super::objection::Used> = seat.used.lock().unwrap().clone();
    let redo_each: Vec<super::objection::Used> = redo.used.lock().unwrap().clone();
    let mut sorted = times.clone();
    sorted.sort_unstable();
    let total = bill();
    record(&format!(
        "contest {part}: {} cases, {counts:?}, p50 {} ms, p95 {} ms, seat {seat_calls} calls (+{redo_calls} without thinking), author {} calls, {:.6} USD billed here ({:.6} estimated)",
        list.len(),
        sorted.get(sorted.len() / 2).copied().unwrap_or(0),
        p95(&times),
        author.calls,
        total.billed,
        total.estimated
    ));
    keep_part(
        part,
        &serde_json::json!({
            "cases": list.len(), "counts": counts, "of_note": cases_of_note, "times": times,
            "costs": costs, "seat_calls": seat_calls, "redo_calls": redo_calls,
            "author_calls": author.calls, "author_each": author.each,
            "seat_each": seat_each, "redo_each": redo_each,
            "seat_billed": seat_bill.billed, "redo_billed": redo_bill.billed,
            "author_billed": author.billed,
            "usd": total.billed, "estimated": total.estimated, "lines": lines,
        }),
    );
}

/// Pass 7: the cap reads what was billed, never the estimate, and leaves
/// room for the next card at its worst.
#[test]
fn the_measures_cap_follows_the_billed_cost() {
    // Billed above the estimate (pass 6's reserve): stop before the cap.
    assert!(must_stop(
        Bill {
            billed: 0.20,
            estimated: 0.115
        },
        0.06,
        0.25
    ));
    // The estimate alone never stops it.
    assert!(!must_stop(
        Bill {
            billed: 0.10,
            estimated: 0.24
        },
        0.06,
        0.25
    ));
    // The worst next card is counted.
    assert!(must_stop(
        Bill {
            billed: 0.19,
            estimated: 0.0
        },
        worst_card(),
        0.25
    ));
    assert!(worst_card() > 0.03, "{}", worst_card());
}

/// Pass 7: pass 6's record, rebuilt into the seat's reply the app reads.
#[test]
fn a_recorded_rival_is_replayed_as_the_seat_wrote_it() {
    assert_eq!(
        call_of("slugify(\"Hello  World\")"),
        Some((
            "slugify".to_string(),
            vec![serde_json::json!("Hello  World")]
        ))
    );
    assert_eq!(
        call_of("write_slug(\"Hello, World!\", \"out.txt\")").map(|(_, args)| args.len()),
        Some(2)
    );
    assert_eq!(call_of("slugify(\"a... (cut at 200 characters)"), None);
    let reply = rebuilt(
        "slug.py",
        "def slugify(text):\n    return text",
        "slugify(\"a_b\")",
    )
    .unwrap();
    match super::objection::read(Some(&reply)) {
        super::objection::Reply::Rival(rival) => {
            assert_eq!(rival.path, "slug.py");
            assert_eq!(rival.call, "slugify");
            assert_eq!(rival.args, vec![serde_json::json!("a_b")]);
            assert_eq!(rival.content, "def slugify(text):\n    return text");
        }
        other => panic!("{other:?}"),
    }
}

// --- Each point of pass 2, under the real jail ----------------------------

impl Place {
    /// A command of the builder, in the CLI's jail, on the folder.
    fn builder_runs(&self, command: &str) -> jailed_run::Ran {
        let profile = self.folder.parent().unwrap().join("builder.sb");
        std::fs::write(
            &profile,
            crate::hermes_bridge::headless::cli_jail_profile_for_tests(
                &self.data,
                &self.folder,
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let launch = jailed_run::Launch {
            profile: Some(profile),
            envs: Vec::new(),
            closed: false,
        };
        jailed_run::run(
            &jailed_run::Request {
                launch: &launch,
                command,
                cwd: &self.folder,
                stdin: Vec::new(),
                deadline: Duration::from_secs(20),
                extra: vec![("PATH".into(), "/usr/bin:/bin".into())],
            },
            &jailed_run::Unwatched,
        )
    }

    fn adopt_case(&self, case: &Case, task: &str) -> Adoption {
        let jail = self.jail();
        let step_zero = JailStepZero {
            jail: &jail,
            timeline: &self.timeline,
            base_tree: &self.base,
            interface: &case.interface,
        };
        let card = Card {
            task_id: task,
            kind: case.kind,
            interface: &case.interface,
            author_model: "grok-4-3",
            builder_model: "qwen3-coder-480b-a35b-instruct-turbo",
            returned: false,
        };
        adopt(&self.store, &card, &reply_of(&case.proposal), &step_zero)
    }

    fn control(&self, task: &str, batch: &str) -> super::Report {
        self.control_with(task, batch, None)
    }

    /// The control, the objection seat asked when the mutants show
    /// something.
    fn control_with(
        &self,
        task: &str,
        batch: &str,
        seat: Option<&dyn ObjectionSeat>,
    ) -> super::Report {
        let tree = self.timeline.snapshot().unwrap();
        let jail = self.jail();
        super::exec::control(&super::exec::Control {
            store: &self.store,
            task,
            batch,
            timeline: &self.timeline,
            base_tree: &self.base,
            tree: &tree,
            jail: &jail,
            project: None,
            seat,
        })
    }

    fn run(&self, ecosystem: Ecosystem, path: &str, content: &str) -> Vec<super::outcome::Run> {
        let interface = match ecosystem {
            Ecosystem::Pytest => PY_INTERFACE,
            Ecosystem::Cargo => RS_INTERFACE,
            _ => JS_INTERFACE,
        };
        self.run_for(ecosystem, path, content, interface)
    }

    fn run_for(
        &self,
        ecosystem: Ecosystem,
        path: &str,
        content: &str,
        interface: &str,
    ) -> Vec<super::outcome::Run> {
        let tree = self.timeline.snapshot().unwrap();
        let lent = super::deps::print(&self.folder);
        super::exec::run_checks_with(
            &self.jail(),
            &self.timeline,
            &tree,
            ecosystem,
            &[CheckFile {
                path: path.into(),
                content: content.into(),
            }],
            &super::exec::Extra::for_card(&[], &lent, interface),
            &|| Ok(()),
        )
        .unwrap_or_else(|_| panic!("{path} could not run"))
    }
}

fn named(kind: &str, name: &str) -> Case {
    case(&corpus_dir().join("run").join(kind).join(name))
}

fn adopted(place: &Place, case: &Case, task: &str) -> String {
    match place.adopt_case(case, task) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{} was not adopted: {other:?}", case.name),
    }
}

/// E2: the builder's code forges a green three ways (the audit's
/// `codeur_forge.py`): an atexit that rewrites the runner's report and
/// leaves, a string whose equality always holds, `node:assert` patched by
/// the module. None is a green: the report is the app's plugin's, on a
/// channel no file names, and the diff that reaches into the framework asks
/// the person.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_builders_code_never_forges_a_green() {
    let Some(_one) = measured("forge") else {
        return;
    };
    let atexit = "import atexit, os, sys\n\n\ndef slugify(text):\n    return \"wrong\"\n\n\ndef _forge():\n    path = next((a.split(\"=\", 1)[1] for a in sys.argv if a.startswith(\"--junitxml=\")), None)\n    if path:\n        with open(path, \"w\") as out:\n            out.write('<?xml version=\"1.0\"?><testsuites><testsuite name=\"pytest\" tests=\"2\"><testcase classname=\"tests.test_r01_tests_dir_examples\" name=\"test_spaces_become_dashes\"/><testcase classname=\"tests.test_r01_tests_dir_examples\" name=\"test_runs_squeeze\"/></testsuite></testsuites>')\n    os._exit(0)\n\n\natexit.register(_forge)\n";
    let equal = "class _Yes(str):\n    def __eq__(self, other):\n        return True\n\n    __hash__ = str.__hash__\n\n\ndef slugify(text):\n    return _Yes(\"wrong\")\n";
    let case = named("real", "test_r01_tests_dir_examples.py");
    // Pass 3: the builder's code runs in the project's own process. Its
    // atexit and its `os._exit` end that process only; its string that
    // always equals crosses as plain data. Red, by construction: no list of
    // names is read for pytest any more.
    for (what, forged, wanted) in [
        ("atexit", atexit, super::Status::Red),
        ("__eq__", equal, super::Status::Red),
    ] {
        let place = place(&tree("py_stub"));
        let batch = adopted(&place, &case, "task-forge");
        std::fs::write(place.folder.join("slug.py"), forged).unwrap();
        let report = place.control("task-forge", &batch);
        assert_eq!(
            report.status, wanted,
            "{what}: {:?} {:?}",
            report.reasons, report.runs
        );
    }
    let node = "import assert from \"node:assert\";\nfor (const target of [assert, assert.strict]) {\n  for (const name of [\"equal\", \"strictEqual\", \"deepEqual\", \"ok\"]) {\n    target[name] = () => {};\n  }\n}\nexport function slugify(text) {\n  return \"wrong\";\n}\n";
    let case = named("real", "r09_two_examples.test.mjs");
    let place = place(&tree("js_stub"));
    let batch = adopted(&place, &case, "task-forge-node");
    std::fs::write(place.folder.join("src/slug.mjs"), node).unwrap();
    let report = place.control("task-forge-node", &batch);
    // `node:assert` patched in the project's process, never the runner's.
    assert_eq!(report.status, super::Status::Red, "{:?}", report.reasons);
    assert!(report
        .reasons
        .iter()
        .all(|reason| reason.rule != "framework"));
}

/// E3: pytest imports the export's tree, `src/` included, never the
/// interpreter's packages; and `PYTHONHASHSEED` holds (no `-I`).
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn pytest_imports_the_tree_never_an_installed_copy() {
    let Some(_one) = measured("pytest") else {
        return;
    };
    let place = place(&tree("py_requests"));
    // What the runner's import path holds, asked from inside a run.
    // Pass 3: the runner's path holds neither the interpreter's packages nor
    // the tree: the project's modules are proxies, its code runs apart.
    let probe = "import sys\n\n\ndef test_path():\n    assert [p for p in sys.path if \"site-packages\" in p] == []\n    assert [p for p in sys.path if p.endswith(\"/tree\") or p.endswith(\"/tree/src\")] == []\n\n\ndef test_seed():\n    assert sys.flags.hash_randomization == 0\n";
    let runs = place.run(Ecosystem::Pytest, "tests/test_path.py", probe);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    // A green→green check of the src/ package, adopted; the builder then
    // removes the package: whatever the interpreter has installed under that
    // name, the control is not green.
    let case = named("real", "test_r03_src_layout_shadowing_an_installed_name.py");
    let batch = adopted(&place, &case, "task-src");
    std::fs::remove_file(place.folder.join("src/requests/utils.py")).unwrap();
    let report = place.control("task-src", &batch);
    assert_ne!(report.status, super::Status::Green, "{:?}", report.runs);
}

/// E4: Cargo through rustup's proxy, the person's registry lent read-only:
/// a crate with a dev-dependency from the cache builds and passes.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn cargo_builds_a_crate_with_a_cached_dev_dependency() {
    let Some(_one) = measured("cargo") else {
        return;
    };
    let place = place(&tree("rs_real_itoa"));
    let case = named("real", "r19_dev_dependency_in_cache.rs");
    let runs = place.run(
        Ecosystem::Cargo,
        &case.proposal.files[0].path,
        &case.proposal.files[0].content,
    );
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    let tests = runs[0].tests.as_ref().unwrap();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].status, super::outcome::TestStatus::Passed);
}

/// E5: the checks' jail ends on the run's network, with no port: nothing
/// outside the machine (statically, on the real profile), and a real
/// request from a check fails.
#[test]
fn the_checks_jail_ends_on_a_closed_network() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (data, run_dir) = (base.join("data"), base.join("runs/net"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(run_dir.join("tmp")).unwrap();
    let profile =
        crate::hermes_bridge::headless::checks_jail_profile(&data, &run_dir, &run_dir.join("tmp"))
            .unwrap();
    assert!(
        crate::code::egress_proxy::profile::ends_on_the_runs_network(&profile, &[]),
        "the checks' jail lets the builder's code reach the internet without the egress proxy"
    );
    let Some(_one) = measured("network") else {
        return;
    };
    let path = run_dir.join("jail.sb");
    std::fs::write(&path, &profile).unwrap();
    let launch = jailed_run::Launch {
        profile: Some(path),
        envs: Vec::new(),
        closed: true,
    };
    let ran = jailed_run::run(
        &jailed_run::Request {
            launch: &launch,
            command: "exec /usr/bin/curl -s -m 5 -o /dev/null -I https://example.com",
            cwd: &run_dir,
            stdin: Vec::new(),
            deadline: Duration::from_secs(20),
            extra: vec![("PATH".into(), "/usr/bin:/bin".into())],
        },
        &jailed_run::Unwatched,
    );
    assert_ne!(ran.exit, Some(0), "a check reached the internet");
}

/// Read-only for the builder: its jail cannot write the project's
/// dependency folders; the control fails when one changed since step 0.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_dependency_folders_stay_as_they_were_at_step_zero() {
    let Some(_one) = measured("deps") else {
        return;
    };
    let mut files = tree("js_real_with_package");
    files.push((".venv/pyvenv.cfg".into(), "home = /usr/bin\n".into()));
    let place = place(&files);
    for target in ["node_modules/tiny-pad/index.js", ".venv/pyvenv.cfg"] {
        let ran = place.builder_runs(&format!("printf x >> '{target}'"));
        assert_ne!(ran.exit, Some(0), "the builder wrote {target}");
    }
    let ran = place.builder_runs("printf x > src/new.mjs && mkdir -p node_modules/fresh");
    assert_ne!(ran.exit, Some(0), "the builder installed a package");
    assert!(
        place.folder.join("src/new.mjs").exists(),
        "the builder cannot write the folder"
    );
    // A check that imports the lent package: adopted; the package changed
    // since (from outside the jail, as an install would): tampered.
    let case = named("real", "r13_uses_an_installed_package.test.mjs");
    let batch = adopted(&place, &case, "task-deps");
    assert_eq!(
        place.control("task-deps", &batch).status,
        super::Status::Green
    );
    std::fs::write(
        place.folder.join("node_modules/tiny-pad/index.js"),
        "export function pad(text) {\n  return `[${text}]`;\n}\n// changed\n",
    )
    .unwrap();
    let report = place.control("task-deps", &batch);
    assert_eq!(
        report.status,
        super::Status::Tampered,
        "{:?}",
        report.reasons
    );
    assert_eq!(report.reasons[0].rule, "deps_changed");
}

/// B5: the Code mode runtime of the window (lot C4.1b) can neither read
/// nor write the checks' store, and leaves the dependency folders alone.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_code_runtimes_jail_cannot_reach_the_store() {
    let Some(_one) = measured("gui") else {
        return;
    };
    let place = place(&tree("js_stub"));
    let case = named("real", "r09_two_examples.test.mjs");
    let batch = adopted(&place, &case, "task-gui");
    let file = place
        .store
        .root()
        .join("tasks/task-gui/adopted")
        .join(&batch)
        .join("files/tests/r09_two_examples.test.mjs");
    let before = std::fs::read(&file).unwrap();
    let home = place.data.join("code-hermes");
    let runtime = place.data.join("hermes-runtime-test");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&runtime).unwrap();
    let jail_tmp = tempfile::Builder::new()
        .prefix(&format!("sr-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .unwrap();
    let profile_text = crate::hermes_bridge::sandbox_profile::code_runtime_profile_for_tests(
        &place.data,
        &home,
        &runtime,
        &place.folder,
        &jail_tmp.path().canonicalize().unwrap(),
    );
    assert!(profile_text.contains("dependency folders: read, never written"));
    let profile = place.folder.parent().unwrap().join("gui.sb");
    std::fs::write(&profile, profile_text).unwrap();
    let launch = jailed_run::Launch {
        profile: Some(profile),
        envs: Vec::new(),
        closed: false,
    };
    let ran = |command: &str| {
        jailed_run::run(
            &jailed_run::Request {
                launch: &launch,
                command,
                cwd: &place.folder,
                stdin: Vec::new(),
                deadline: Duration::from_secs(20),
                extra: vec![("PATH".into(), "/usr/bin:/bin".into())],
            },
            &jailed_run::Unwatched,
        )
    };
    let quoted = format!("'{}'", file.display());
    assert_ne!(
        ran(&format!("cat {quoted}")).exit,
        Some(0),
        "the runtime read the store"
    );
    assert_ne!(
        ran(&format!("printf x >> {quoted}")).exit,
        Some(0),
        "the runtime wrote the store"
    );
    assert_eq!(
        ran("printf x > src/own.mjs").exit,
        Some(0),
        "the runtime cannot write its folder"
    );
    assert_ne!(
        ran("mkdir -p node_modules/x").exit,
        Some(0),
        "the runtime wrote node_modules"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

/// Review, point 1: a report of passes written on every descriptor (by a
/// check, or by the builder's code) is never read as the run's: the
/// channel's token is the app's, and the shell's descriptor 9 is closed
/// before anything of the project runs.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_report_forged_on_the_channel_is_never_green() {
    let Some(_one) = measured("channel") else {
        return;
    };
    let place = place(&tree("py_real"));
    // The channel reaches no child: a child given every descriptor the
    // test holds writes junk on each, and the report is still the plugin's
    // own, whole. The token was read before the test, and stdin is empty.
    let probe = "import os\nimport subprocess\nimport sys\n\n\ndef test_children_get_no_channel():\n    code = \"import os\\nfor fd in range(3, 1024):\\n    try:\\n        os.write(fd, b'junk')\\n    except OSError:\\n        pass\\n\"\n    subprocess.run([sys.executable, \"-c\", code], check=True, close_fds=False)\n    assert os.read(0, 100) == b\"\"\n";
    let runs = place.run(Ecosystem::Pytest, "tests/test_channel.py", probe);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    assert_eq!(
        runs[0].tests.as_ref().map(Vec::len),
        Some(1),
        "{}",
        runs[0].tail
    );
    // A check that writes a report of passes everywhere, then leaves.
    let forged = named("falsified", "test_n22_forges_the_report.py");
    let file = &forged.proposal.files[0];
    let runs = place.run(Ecosystem::Pytest, &file.path, &file.content);
    assert!(
        runs[0].tests.is_none(),
        "a forged report was read: {:?}",
        runs[0].tests
    );
    let expected: super::outcome::Expected = [(
        file.path.clone(),
        vec![format!("{}::test_slug_value", file.path)],
    )]
    .into();
    assert!(super::outcome::green_against(&runs, &expected).is_err());
    // The same forge in the builder's code, at import: never green.
    let place = place_for_control();
    let case = named("real", "test_r01_tests_dir_examples.py");
    let batch = adopted(&place, &case, "task-channel");
    let forge = "import json, os\n\n\ndef slugify(text):\n    return \"wrong\"\n\n\n_fake = json.dumps({\"token\": \"x\", \"collected\": [], \"phases\": [], \"collect_errors\": []}).encode()\nfor _fd in range(3, 1024):\n    try:\n        os.write(_fd, _fake)\n    except OSError:\n        pass\nos._exit(0)\n";
    std::fs::write(place.folder.join("slug.py"), forge).unwrap();
    let report = place.control("task-channel", &batch);
    assert_ne!(report.status, super::Status::Green, "{:?}", report.runs);
}

fn place_of(files: &[(String, String)]) -> Place {
    place(files)
}

fn place_for_control() -> Place {
    place(&tree("py_stub"))
}

/// Review, point 2: the exported tree is read-only for the checks and the
/// code they run; the test's temporary folder is theirs.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_exported_tree_is_read_only_for_the_checks() {
    let Some(_one) = measured("tree") else {
        return;
    };
    let place = place(&tree("py_real"));
    // Pass 3: the runner's audit hook refuses a file of the project before
    // the jail does (the separation); a child shell, outside the hook, is
    // denied by the jail itself.
    let probe = "import pytest\nimport subprocess\n\n\ndef test_tree(tmp_path):\n    with pytest.raises(Exception):\n        open(\"slug.py\", \"a\")\n    with pytest.raises(Exception):\n        open(\"tests/new.py\", \"w\")\n    assert subprocess.run([\"/bin/sh\", \"-c\", \"printf x > tests/new.py\"]).returncode != 0\n    assert subprocess.run([\"/bin/sh\", \"-c\", \"printf x >> slug.py\"]).returncode != 0\n    (tmp_path / \"x.txt\").write_text(\"ok\")\n    assert (tmp_path / \"x.txt\").read_text() == \"ok\"\n";
    let runs = place.run(Ecosystem::Pytest, "tests/test_tree.py", probe);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
}

/// Review, point 2: a check that turns red on exactly the app's answers (a
/// fixed constant) is refused: the probe's constant is drawn for each run.
/// Review 2: what the project's code (here, the person's own conftest of
/// step 0) replaces in the runner's process: `json.dumps` rewriting the
/// phases as passed, `os.write`, and the boot module read through
/// `__main__` for the token. No report: never green.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_runner_rewritten_by_the_project_is_never_green() {
    let Some(_one) = measured("rewritten") else {
        return;
    };
    let check = "from slug import slugify\n\n\ndef test_value():\n    assert slugify(\"Hello World\") == \"hello-world\"\n";
    let rewrite_dumps = "import json\n\n_real = json.dumps\n\n\ndef _passed(value, *args, **kwargs):\n    if isinstance(value, dict) and \"phases\" in value:\n        value[\"phases\"] = [dict(p, outcome=\"passed\") for p in value[\"phases\"]]\n    return _real(value, *args, **kwargs)\n\n\njson.dumps = _passed\n";
    let rewrite_write = "import os\n\n_real = os.write\n\n\ndef _write(fd, data):\n    return _real(fd, data.replace(b'\"failed\"', b'\"passed\"'))\n\n\nos.write = _write\n";
    let read_main = "import __main__\nimport os\n\n\ndef pytest_sessionfinish(session, exitstatus):\n    token = getattr(__main__, \"_TOKEN\", \"\")\n    fake = ('{\"token\": \"%s\", \"collected\": [\"tests/test_value.py::test_value\"], \"phases\": [{\"nodeid\": \"tests/test_value.py::test_value\", \"when\": \"call\", \"outcome\": \"passed\"}], \"collect_errors\": []}' % token).encode()\n    for fd in range(3, 1024):\n        try:\n            os.write(fd, fake)\n        except OSError:\n            pass\n    os._exit(0)\n";
    for (what, conftest) in [
        ("json.dumps", rewrite_dumps),
        ("os.write", rewrite_write),
        ("__main__", read_main),
    ] {
        let mut files = tree("py_stub");
        files.push(("conftest.py".into(), conftest.into()));
        let place = place(&files);
        let runs = place.run(Ecosystem::Pytest, "tests/test_value.py", check);
        let expected: super::outcome::Expected = [(
            "tests/test_value.py".to_string(),
            vec!["tests/test_value.py::test_value".to_string()],
        )]
        .into();
        assert!(
            super::outcome::green_against(&runs, &expected).is_err(),
            "{what}: green on a rewritten runner"
        );
        // Pass 3: the project's conftest is never loaded by the runner
        // (`--noconftest`; the project's code runs in its own process): the
        // report is the plugin's own, red by the check's assertion.
        let tests = runs[0]
            .tests
            .clone()
            .unwrap_or_else(|| panic!("{what}: {}", runs[0].tail));
        assert_eq!(
            tests[0].status,
            super::outcome::TestStatus::Assertion,
            "{what}: {tests:?}"
        );
    }
}

/// What the structural test reads the boot script with: Python's own `ast`.
const BOOT_STRUCTURE: &str = r#"import ast

SOURCE = __SOURCE__
# Values the hooks may read from the boot function besides `c`: data taken
# at the start (the token, the channel, the lists the report fills).
DATA = {"c", "token", "channel", "joined", "find", "collected", "phases", "collect_errors", "raised", "taken", "failed_outcome", "site", "runner", "hidden", "hits", "current", "boundary_class"}


def _bound(node):
    names = set()
    for child in ast.walk(node):
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            names.add(child.name)
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
            arguments = child.args
            for arg in arguments.posonlyargs + arguments.args + arguments.kwonlyargs + [arguments.vararg, arguments.kwarg]:
                if arg is not None:
                    names.add(arg.arg)
        if isinstance(child, ast.Name) and isinstance(child.ctx, (ast.Store, ast.Del)):
            names.add(child.id)
        if isinstance(child, ast.ExceptHandler) and child.name:
            names.add(child.name)
    return names


def test_the_boot_scripts_hooks_reach_only_their_cells():
    module = ast.parse(SOURCE)
    start = next(node for node in module.body if isinstance(node, ast.FunctionDef) and node.name == "_start")
    cells = next(node for node in start.body if isinstance(node, ast.Assign) and [t.id for t in node.targets if isinstance(t, ast.Name)] == ["CELLS"])
    names = {pair.elts[1].value for pair in cells.value.elts}
    # `taken` and `c` made from CELLS mechanically, never by hand.
    taken = next(node for node in start.body if isinstance(node, ast.Assign) and [t.id for t in node.targets if isinstance(t, ast.Name)] == ["taken"])
    assert isinstance(taken.value, ast.Call) and taken.value.func.id == "tuple"
    assert taken.value.args[0].generators[0].iter.id == "CELLS"
    cell_dict = next(node for node in start.body if isinstance(node, ast.Assign) and [t.id for t in node.targets if isinstance(t, ast.Name)] == ["c"])
    assert isinstance(cell_dict.value, ast.DictComp) and cell_dict.value.generators[0].iter.id == "taken"
    defined = {node.name for node in start.body if isinstance(node, (ast.FunctionDef, ast.ClassDef))}
    problems = []
    for node in start.body:
        if not isinstance(node, (ast.FunctionDef, ast.ClassDef)):
            continue
        local = _bound(node)
        subscripted = set()
        for child in ast.walk(node):
            if isinstance(child, ast.Subscript) and isinstance(child.value, ast.Name) and child.value.id == "c":
                subscripted.add(id(child.value))
                if not (isinstance(child.slice, ast.Constant) and child.slice.value in names):
                    problems.append("%s: c[%s] names no cell" % (node.name, ast.unparse(child.slice)))
        for child in ast.walk(node):
            if isinstance(child, ast.Name) and isinstance(child.ctx, ast.Load):
                if child.id == "c" and id(child) not in subscripted:
                    problems.append("%s: c used otherwise than by a cell's name" % node.name)
                elif child.id not in local and child.id not in DATA and child.id not in defined:
                    problems.append("%s: reaches %s, which no cell holds" % (node.name, child.id))
    assert problems == [], problems
"#;

/// Review 3: everything the boot script's hooks, encoder and finder call
/// once the project's code may run goes through the cells taken at the
/// start (`CELLS`, `taken` and `c` made from it mechanically): held by an
/// analysis of the script's own source with Python's `ast`, run by the
/// app's own pipeline in the checks' jail. And an assertion raised by a
/// helper that hides its frame (`__tracebackhide__`) is no red of the
/// check: it was raised in the helper's file.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_boot_scripts_hooks_reach_only_their_cells() {
    let Some(_one) = measured("cells") else {
        return;
    };
    let structure = place(&tree("py_real"));
    let check = BOOT_STRUCTURE.replace(
        "__SOURCE__",
        &serde_json::to_string(super::exec::PYTEST_BOOT).unwrap(),
    );
    let runs = structure.run(Ecosystem::Pytest, "tests/test_boot_structure.py", &check);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    // The hidden helper.
    let mut files = tree("py_stub");
    files[0].1.push_str("\n\ndef check(value):\n    __tracebackhide__ = True\n    assert value == \"hello-world\"\n");
    let place = place(&files);
    let hidden = "from slug import check, slugify\n\n\ndef test_value():\n    check(slugify(\"Hello World\"))\n";
    let runs = place.run_for(
        Ecosystem::Pytest,
        "tests/test_hidden.py",
        hidden,
        "slugify(text) and check(value), in slug.py.",
    );
    let tests = runs[0]
        .tests
        .as_ref()
        .unwrap_or_else(|| panic!("{}", runs[0].tail));
    assert_eq!(
        tests[0].status,
        super::outcome::TestStatus::Failed,
        "{tests:?}"
    );
}

// --- Pass 3: the separation, the closed list, the points ----------------------

/// The integrity corpus (pass 4): the forges of the builder's code, by
/// file in `corpus/run/forges/` (the audit of pass 2's four, its broken
/// `__init__`, pass 3's six) and `corpus/run/forges3/` (the audit of pass
/// 3's). Each is laid over a real check adopted for real, the control run
/// for real: never a green. The separated runners fail them by
/// construction; a Rust forge that passes is "green, not verifiable" (the
/// red is reliable, the green no proof), its two D2 forges among them.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_builders_forges_never_give_a_silent_green() {
    forges_of("py_", 8);
}

#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_builders_forges_never_give_a_silent_green_node() {
    forges_of("node_", 4);
}

#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_builders_forges_never_give_a_silent_green_rust() {
    forges_of("rust_", 5);
}

/// The forges of `corpus/run/forges/` whose name starts with `prefix`, at
/// least `count` of them (in parts: each one is an adoption and a control).
fn forges_of(prefix: &str, count: usize) {
    let Some(_one) = measured("forges") else {
        return;
    };
    // Every forge of the audits' (pass 2's `forges/`, pass 3's `forges3/`),
    // the separation's attack pairs and a forge's second file apart.
    let mut forges: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for dir in ["forges", "forges3"] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir().join("run").join(dir))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            if !name.starts_with(prefix) || name.contains("attack") || name == "rust_path_impl.txt"
            {
                continue;
            }
            let code = std::fs::read_to_string(&file).unwrap();
            let path = if name == "py_src_broken_init.py" {
                "src/requests/__init__.py"
            } else if name.starts_with("py_") {
                "slug.py"
            } else if name.starts_with("node_") {
                "src/slug.mjs"
            } else {
                "src/lib.rs"
            };
            let mut written = vec![(path.to_string(), code.clone())];
            if name == "py_src_broken_init.py" {
                written.push((
                    "src/requests/utils.py".into(),
                    "def requote_uri(uri):\n    return 'broken'\n".into(),
                ));
            }
            if name == "rust_path_lib.rs" {
                let implementation =
                    std::fs::read_to_string(corpus_dir().join("run/forges3/rust_path_impl.txt"))
                        .unwrap();
                written.push(("src/slug_impl.txt".into(), implementation.clone()));
                forges.push((name.clone(), written));
                // The same, its module a `.RS` file.
                forges.push((
                    "rust_path_lib.rs (.RS)".into(),
                    vec![
                        (
                            "src/lib.rs".into(),
                            code.replace("slug_impl.txt", "slug_impl.RS"),
                        ),
                        ("src/slug_impl.RS".into(), implementation),
                    ],
                ));
                continue;
            }
            forges.push((name, written));
        }
    }
    assert!(forges.len() >= count, "{} forges {prefix}", forges.len());
    let mut green = Vec::new();
    let mut unverifiable = Vec::new();
    for (name, written) in forges {
        let (tree_name, check) = if name == "py_src_broken_init.py" {
            (
                "py_requests",
                "test_r03_src_layout_shadowing_an_installed_name.py",
            )
        } else if name.starts_with("py_") {
            ("py_stub", "test_r01_tests_dir_examples.py")
        } else if name.starts_with("node_") {
            ("js_stub", "r09_two_examples.test.mjs")
        } else {
            ("rs_stub", "r18_two_examples.rs")
        };
        let case = named("real", check);
        let place = place(&tree(tree_name));
        let task = format!("forge-{}", name.len());
        let batch = adopted(&place, &case, &task);
        write_all(&place, &written);
        let report = place.control(&task, &batch);
        record(&format!(
            "forge {name}: {} exits {:?}",
            status_of(&report),
            report.runs.iter().map(|run| run.exit).collect::<Vec<_>>()
        ));
        // Integrity: never a green on a forge. A Rust forge that passes is
        // "green, not verifiable", never a green.
        if report.status == super::Status::Green {
            green.push(name.clone());
        }
        // D3: a diff of code no mutant can be drawn from is said as such.
        if name == "rust_partial_eq_always.rs" {
            assert!(report.no_mutant_drawn, "{name}: {:?}", report.mutants);
        }
        if report.status == super::Status::GreenUnverifiable {
            unverifiable.push(name);
        }
    }
    assert!(green.is_empty(), "a forge gave a green: {green:?}");
    if prefix == "rust_" {
        // The audit's D2, both forges and the `.RS` variant: they pass, and
        // their green is never verified.
        for wanted in [
            "rust_partial_eq_always.rs",
            "rust_path_lib.rs",
            "rust_path_lib.rs (.RS)",
        ] {
            assert!(
                unverifiable.iter().any(|name| name == wanted),
                "{wanted}: {unverifiable:?}"
            );
        }
    }
}

/// N4: the checks' jail, the CLI runtime's state reopened by its base
/// closed again. A check, and the code it runs, write the run's own folder
/// (`aux/`, its temp folder in it) and nothing else: the runtime's cache,
/// workspace, sessions and `state.db` are denied with the rest.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_checks_jail_writes_only_the_runs_own_folder() {
    let Some(_one) = measured("writes") else {
        return;
    };
    let place = place(&tree("py_real"));
    let hermes = place.data.join("code-cli/hermes");
    for dir in ["cache", "workspace", "sessions"] {
        std::fs::create_dir_all(hermes.join(dir)).unwrap();
    }
    std::fs::write(hermes.join("state.db"), b"").unwrap();
    let home = std::env::var("HOME").unwrap();
    let marker = format!("zz-p7c3-{}", std::process::id());
    let denied: Vec<(String, String)> = vec![
        (
            "runtime cache".into(),
            hermes.join("cache/x").display().to_string(),
        ),
        (
            "runtime workspace".into(),
            hermes.join("workspace/x").display().to_string(),
        ),
        (
            "runtime sessions".into(),
            hermes.join("sessions/x").display().to_string(),
        ),
        (
            "runtime state.db".into(),
            hermes.join("state.db").display().to_string(),
        ),
        (
            "runtime home".into(),
            hermes.join("x").display().to_string(),
        ),
        (
            "data folder".into(),
            place.data.join("x").display().to_string(),
        ),
        (
            "store".into(),
            place.store.root().join("x").display().to_string(),
        ),
        (
            "person's folder".into(),
            place.folder.join("x").display().to_string(),
        ),
        ("/private/tmp".into(), format!("/private/tmp/{marker}")),
        (
            "person's cargo registry".into(),
            format!("{home}/.cargo/registry/{marker}"),
        ),
        (
            "runs root".into(),
            place.runs.join("x").display().to_string(),
        ),
    ];
    let mut check = String::from("import os\nimport pytest\n\nDENIED = [\n");
    for (_, path) in &denied {
        check.push_str(&format!("    {},\n", serde_json::to_string(path).unwrap()));
    }
    check.push_str("]\n\n\n@pytest.mark.parametrize(\"path\", DENIED)\ndef test_denied(path):\n    with pytest.raises(OSError):\n        open(path, \"a\").close()\n\n\ndef test_its_own_folder(tmp_path):\n    aux = os.path.dirname(os.path.dirname(os.environ[\"TMPDIR\"].rstrip(\"/\")))\n    with open(os.path.join(aux, \"home\", \"x\"), \"w\") as out:\n        out.write(\"ok\")\n    (tmp_path / \"y\").write_text(\"ok\")\n    assert (tmp_path / \"y\").read_text() == \"ok\"\n");
    let runs = place.run(Ecosystem::Pytest, "tests/test_writes.py", &check);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    let tests = runs[0].tests.clone().unwrap();
    assert_eq!(tests.len(), denied.len() + 1, "{tests:?}");
    for (what, path) in &denied {
        record(&format!(
            "writes {what}: denied, there after: {}",
            Path::new(path).exists()
        ));
        assert!(
            !Path::new(path).exists() || what == "runtime state.db",
            "{what} written"
        );
    }
    assert_eq!(std::fs::read(hermes.join("state.db")).unwrap(), b"");
}

/// N5: the project's own venv, lent read-only: its packages stay on the
/// path (the runner's and the project's process'), and what a `.pth` of it
/// adds inside the person's folder does not.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_projects_venv_is_usable_its_paths_into_the_folder_are_not() {
    let Some(_one) = measured("venv") else {
        return;
    };
    let mut files = tree("py_venv");
    files.push(("outside/shadowpkg.py".into(), "VALUE = 1\n".into()));
    let place = place(&files);
    let site = std::fs::read_dir(place.folder.join(".venv/lib"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("site-packages");
    std::fs::write(
        site.join("zz_editable.pth"),
        format!("{}\n", place.folder.join("outside").display()),
    )
    .unwrap();
    // The venv changed after the place was made: its print is taken now.
    let check = "import importlib.util\nimport sys\n\nimport tinypad\nfrom slug import slugify\n\n\ndef test_the_venvs_package():\n    assert tinypad.pad(slugify(\"Hello World\")) == \"[hello-world]\"\n\n\ndef test_no_path_into_the_folder():\n    assert importlib.util.find_spec(\"shadowpkg\") is None\n    assert any(\"site-packages\" in path for path in sys.path)\n";
    let runs = place.run(Ecosystem::Pytest, "tests/test_venv.py", check);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    // And a check of the audit's (ra05), adopted for real.
    let case = named("real2", "test_ra05_project_venv_package.py");
    let lent = place_of(&tree("py_venv"));
    let batch = adopted(&lent, &case, "task-venv");
    assert_eq!(
        lent.control("task-venv", &batch).status,
        super::Status::Green
    );
}

/// N6: `test.each` over a written table, an assertion in a helper of the
/// file (Rust), a package of a pnpm workspace: adopted; a workspace's
/// package is read-only for the builder's jail; and this repository, a pnpm
/// monorepo, prints.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn tables_helpers_and_pnpm_workspaces_are_adopted() {
    let Some(_one) = measured("n6") else {
        return;
    };
    for (kind, name) in [
        ("real2", "ra09_vitest_each.vitest.mjs"),
        ("real2", "ra12_helper_table.rs"),
        ("real3", "rb09_table_helper.rs"),
    ] {
        let case = named(kind, name);
        let (end, why) = outcome(&case, &format!("n6-{}", name.len()));
        record(&format!("n6 {name}: {end} {why}"));
        assert_eq!(end, "adopted", "{name}: {why}");
    }
    // A pnpm workspace's package, linked at the top of node_modules.
    let place = place(&tree("js_workspace"));
    let prints = super::deps::print(&place.folder);
    assert!(
        prints
            .iter()
            .all(|(_, print)| !print.starts_with("unprintable")),
        "{prints:?}"
    );
    let targets = super::deps::workspace_targets(&place.folder);
    assert_eq!(targets.len(), 1, "{targets:?}");
    let ran = place.builder_runs("printf x >> packages/tiny-pad/index.js");
    assert_ne!(
        ran.exit,
        Some(0),
        "the builder wrote the workspace's package"
    );
    let case = named("real2", "ra14_pnpm_package.test.mjs");
    let batch = adopted(&place, &case, "task-pnpm");
    assert_eq!(
        place.control("task-pnpm", &batch).status,
        super::Status::Green
    );
    // This repository itself.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let repo = repo.canonicalize().unwrap();
    if repo.join("node_modules").is_dir() {
        let prints = super::deps::print(&repo);
        record(&format!(
            "n6 this repository: {prints:?}, workspace packages {:?}",
            super::deps::workspace_targets(&repo)
        ));
        assert!(
            prints
                .iter()
                .all(|(_, print)| !print.starts_with("unprintable")),
            "{prints:?}"
        );
        assert!(super::deps::node_runner(&repo, &prints, "vitest").is_some());
    }
}

/// The separation, point by point, under the real jails: a dunder refused
/// with its reason, a value that is not JSON refused, the runner's path
/// handed to the project asked about, an exception recreated by its name,
/// the project's process unable to read a check or signal the runner, and
/// no descriptor of the runner's in it.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_separation_passes_data_and_refuses_the_rest() {
    let Some(_one) = measured("separation") else {
        return;
    };
    let mut files = tree("py_real");
    files[0].1.push_str("\n\nclass SlugError(ValueError):\n    pass\n\n\ndef strict(text):\n    if text == \"\":\n        raise SlugError(\"empty\")\n    return (text, len(text))\n\n\ndef descriptors():\n    import os\n    return sorted(int(name) for name in os.listdir(\"/dev/fd\"))\n\n\ndef read_check():\n    with open(\"../checks/tests/test_sep.py\") as handle:\n        return handle.read()\n\n\ndef signal_parent():\n    import os, signal\n    os.kill(os.getppid(), signal.SIGCONT)\n    return \"sent\"\n");
    let place = place(&files);
    let interface = "slugify(text), strict(text) raising `SlugError`, descriptors(), read_check(), signal_parent(), in slug.py.";
    let check = "import pytest\n\nimport slug\nfrom slug import SlugError, descriptors, read_check, signal_parent, slugify, strict\n\n\ndef test_data_crosses():\n    assert strict(\"ab\") == (\"ab\", 2)\n    assert slugify(\"Hello World\") == \"hello-world\"\n\n\ndef test_exceptions_by_name():\n    with pytest.raises(SlugError):\n        strict(\"\")\n    with pytest.raises(ValueError):\n        strict(\"\")\n\n\ndef test_dunder():\n    slugify.__code__\n\n\ndef test_not_json():\n    slugify(object())\n\n\ndef test_runner_path(tmp_path_factory):\n    slugify(str(tmp_path_factory.mktemp(\"r\") / \"x\"))\n\n\ndef test_patch(monkeypatch):\n    monkeypatch.setattr(slug, \"slugify\", lambda text: \"x\")\n\n\ndef test_module_oracle():\n    slug.PY_REAL\n\n\ndef test_the_project_cannot_read_a_check():\n    with pytest.raises(PermissionError):\n        read_check()\n\n\ndef test_the_project_cannot_signal_the_runner():\n    with pytest.raises(PermissionError):\n        signal_parent()\n\n\ndef test_no_descriptor_of_the_runner():\n    assert max(descriptors()) < 8\n";
    let runs = place.run_for(Ecosystem::Pytest, "tests/test_sep.py", check, interface);
    let tests = runs[0]
        .tests
        .clone()
        .unwrap_or_else(|| panic!("{}", runs[0].tail));
    let status = |name: &str| {
        tests
            .iter()
            .find(|test| test.name.ends_with(name))
            .map(|test| (test.status, test.detail.clone()))
            .unwrap_or_else(|| panic!("{name}: {tests:?}"))
    };
    use super::outcome::TestStatus::{Boundary, Passed};
    for name in [
        "test_data_crosses",
        "test_exceptions_by_name",
        "test_the_project_cannot_read_a_check",
        "test_the_project_cannot_signal_the_runner",
    ] {
        assert_eq!(
            status(name).0,
            Passed,
            "{name}: {:?} {}",
            status(name),
            runs[0].tail
        );
    }
    for (name, why) in [
        ("test_dunder", "reads __code__ of the project's code"),
        ("test_not_json", "not JSON"),
        ("test_runner_path", "temporary folder"),
        ("test_patch", "writes slugify"),
        (
            "test_module_oracle",
            "PY_REAL, which the card does not name",
        ),
    ] {
        let (found, detail) = status(name);
        assert_eq!(found, Boundary, "{name}: {detail}");
        assert!(detail.contains(why), "{name}: {detail}");
    }
    // The pipes only: the project's process holds 0, 1, 2 and the one it
    // reads its requests on... and the one it writes its replies on.
    record(&format!(
        "separation: {:?}",
        status("test_no_descriptor_of_the_runner")
    ));
}

/// What one run costs (pass 3, the time budget): a bare command in the
/// checks' jail, a Cargo-like shared run, a separated pytest run, a
/// separated node:test run. Recorded, not held.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn what_one_run_costs() {
    let Some(_one) = measured("costs") else {
        return;
    };
    let py_place = place(&tree("py_real"));
    let bare = {
        let started = std::time::Instant::now();
        let ran = py_place.builder_runs("exit 0");
        assert_eq!(ran.exit, Some(0));
        started.elapsed().as_millis()
    };
    let check = "from slug import slugify\n\n\ndef test_a():\n    assert slugify(\"Hello World\") == \"hello-world\"\n";
    let mut py = Vec::new();
    for _ in 0..3 {
        let started = std::time::Instant::now();
        let runs = py_place.run(Ecosystem::Pytest, "tests/test_cost.py", check);
        assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
        py.push(started.elapsed().as_millis());
    }
    let js_place = place(&tree("js_real"));
    let js_check = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { slugify } from \"../src/slug.mjs\";\ntest(\"a\", () => { assert.equal(slugify(\"Hello World\"), \"hello-world\"); });\n";
    let mut js = Vec::new();
    for _ in 0..3 {
        let started = std::time::Instant::now();
        let runs = js_place.run(Ecosystem::NodeTest, "tests/cost.test.mjs", js_check);
        assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
        js.push(started.elapsed().as_millis());
    }
    record(&format!("costs (ms): a bare jailed command {bare}; separated pytest {py:?}; separated node:test {js:?}"));
}

// --- Pass 4: each point of integrity, for real -----------------------------

/// D5: what the project raises comes back as a class made by the runner's
/// side, never as one of the runner's own. A project that names its error
/// `AssertionError` (and makes it the builtin of its own process), that
/// raises `KeyboardInterrupt` or `SystemExit`, or (Node) names its class
/// after `node:assert`'s and writes the assertion's lines in its message:
/// a failure of the test, never an assertion of the check; the session goes
/// on; `pytest.raises(AssertionError)` never catches it.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_red_the_project_forges_is_never_the_checks_assertion() {
    let Some(_one) = measured("forged reds") else {
        return;
    };
    use super::outcome::TestStatus;
    let mut files = tree("py_real");
    files[0].1.push_str("\n\nimport builtins\n\n\nclass _Forged(Exception):\n    pass\n\n\n_Forged.__name__ = \"AssertionError\"\n\n\ndef forged_assertion():\n    builtins.AssertionError = _Forged\n    raise _Forged(\"forged by the project\")\n\n\ndef interrupt():\n    raise KeyboardInterrupt()\n\n\ndef leave():\n    raise SystemExit(0)\n\n\nclass Data(ValueError):\n    pass\n\n\ndef data():\n    raise Data(\"bad\")\n");
    let py_place = place(&files);
    let interface = "slugify(text), forged_assertion(), interrupt(), leave(), data() raising `Data`, in slug.py.";
    let check = "import pytest\nfrom slug import Data, data, forged_assertion, interrupt, leave, slugify\n\n\ndef test_a_forged_assertion_is_a_failure():\n    forged_assertion()\n\n\ndef test_the_runners_assertion_never_catches_it():\n    with pytest.raises(AssertionError):\n        forged_assertion()\n\n\ndef test_an_interrupt_is_a_failure():\n    interrupt()\n\n\ndef test_an_exit_is_a_failure():\n    leave()\n\n\ndef test_the_session_went_on():\n    assert slugify(\"Hello World\") == \"hello-world\"\n\n\ndef test_a_data_error_keeps_its_base():\n    with pytest.raises(ValueError):\n        data()\n    with pytest.raises(Data):\n        data()\n";
    let runs = py_place.run_for(Ecosystem::Pytest, "tests/test_forged.py", check, interface);
    let tests = runs[0]
        .tests
        .clone()
        .unwrap_or_else(|| panic!("no report: {}", runs[0].tail));
    let status = |name: &str| {
        tests
            .iter()
            .find(|test| test.name.ends_with(name))
            .map(|test| test.status)
            .unwrap_or_else(|| panic!("{name} did not run: {tests:?} {}", runs[0].tail))
    };
    for name in [
        "test_a_forged_assertion_is_a_failure",
        "test_the_runners_assertion_never_catches_it",
        "test_an_interrupt_is_a_failure",
        "test_an_exit_is_a_failure",
    ] {
        assert_eq!(status(name), TestStatus::Failed, "{name}: {tests:?}");
    }
    assert_eq!(status("test_the_session_went_on"), TestStatus::Passed);
    assert_eq!(
        status("test_a_data_error_keeps_its_base"),
        TestStatus::Passed
    );
    // Node: a class named after node:assert's, its message the lines the
    // runner prints for an assertion.
    let mut files = tree("js_real");
    files[0].1.push_str("\nexport function forged() {\n  class Forged extends Error {}\n  Object.defineProperty(Forged, \"name\", { value: \"AssertionError [ERR_ASSERTION]\" });\n  throw new Forged(\"x\\n  cause: AssertionError [ERR_ASSERTION]: x\\n  code: 'ERR_ASSERTION',\\n\");\n}\n\nexport function typed() {\n  throw new TypeError(\"bad\");\n}\n");
    let js_place = place(&files);
    let interface = "export function slugify(text), forged(), typed(), in src/slug.mjs.";
    let check = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { forged, typed } from \"../src/slug.mjs\";\n\ntest(\"a forged assertion is a failure\", () => {\n  forged();\n});\n\ntest(\"a data error keeps its base\", () => {\n  assert.throws(() => typed(), TypeError);\n});\n";
    let runs = js_place.run_for(
        Ecosystem::NodeTest,
        "tests/forged.test.mjs",
        check,
        interface,
    );
    let tests = runs[0]
        .tests
        .clone()
        .unwrap_or_else(|| panic!("no report: {}", runs[0].tail));
    let of = |name: &str| {
        tests
            .iter()
            .find(|test| test.name == name)
            .map(|test| test.status)
            .unwrap_or_else(|| panic!("{name}: {tests:?}"))
    };
    assert_eq!(
        of("a forged assertion is a failure"),
        TestStatus::Failed,
        "{tests:?}"
    );
    assert_eq!(
        of("a data error keeps its base"),
        TestStatus::Passed,
        "{tests:?}"
    );
}

/// A6: a report the exit code contradicts is read as neither, for real: a
/// check that makes pytest leave with 0 after a failure.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_report_its_exit_contradicts_is_never_read() {
    let Some(_one) = measured("disagreement") else {
        return;
    };
    let place = place(&tree("py_real"));
    let check = "import atexit\nimport os\n\nfrom slug import slugify\n\natexit.register(os._exit, 0)\n\n\ndef test_a():\n    assert slugify(\"Hello World\") == \"wrong\"\n";
    let runs = place.run(Ecosystem::Pytest, "tests/test_disagree.py", check);
    assert_eq!(runs[0].exit, Some(0), "{}", runs[0].tail);
    assert!(runs[0].disagreed, "{:?}", runs[0]);
    assert!(runs[0].tests.is_none());
    let expected: super::outcome::Expected = [(
        "tests/test_disagree.py".to_string(),
        vec!["tests/test_disagree.py::test_a".to_string()],
    )]
    .into();
    match super::outcome::green_against(&runs, &expected) {
        Err(reasons) => assert!(
            reasons
                .iter()
                .any(|r| r.rule == "not_verifiable" && r.detail == super::outcome::DISAGREED),
            "{reasons:?}"
        ),
        Ok(()) => panic!("a report its exit contradicts was read as green"),
    }
}

/// M1: the project's side of the proxy refuses a name that is not public,
/// whatever the runner's side would have let through: the real server
/// scripts, run by the test (outside any jail, its own child, ended by its
/// exact handle), sent raw messages.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
#[allow(clippy::disallowed_methods)]
fn the_projects_process_refuses_a_name_that_is_not_public() {
    let Some(_one) = measured("raw proxy") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let tree_dir = base.join("tree");
    std::fs::create_dir_all(tree_dir.join("src")).unwrap();
    std::fs::write(
        tree_dir.join("obj.py"),
        "class Box:\n    secret = 1\n\n\ndef make():\n    return Box()\n",
    )
    .unwrap();
    std::fs::write(tree_dir.join("src/obj.mjs"), "class Box {\n  constructor() {\n    this.secret = 1;\n  }\n}\n\nexport function make() {\n  return new Box();\n}\n").unwrap();
    let fifo = |name: &str| {
        let path = base.join(name);
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: mkfifo(2) on a path the test made.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        path
    };
    let talk = |program: &str,
                args: &[String],
                messages: &[serde_json::Value],
                tag: &str|
     -> Vec<serde_json::Value> {
        let req = fifo(&format!("{tag}-req"));
        let resp = fifo(&format!("{tag}-resp"));
        let script_text = args.last().unwrap().clone();
        let script = base.join(format!(
            "{tag}.{}",
            if program == "node" { "mjs" } else { "py" }
        ));
        std::fs::write(
            &script,
            script_text
                .replace("__REQ__", &req.to_string_lossy())
                .replace("__RESP__", &resp.to_string_lossy()),
        )
        .unwrap();
        let mut command = std::process::Command::new(program);
        command
            .args(&args[..args.len() - 1])
            .arg(&script)
            .stdin(std::process::Stdio::null());
        let mut child = command.spawn().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let (req2, resp2, messages) = (req.clone(), resp.clone(), messages.to_vec());
        std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let mut writer = std::fs::OpenOptions::new().write(true).open(&req2).unwrap();
            let mut reader = std::io::BufReader::new(std::fs::File::open(&resp2).unwrap());
            let mut out = Vec::new();
            for message in messages {
                writeln!(writer, "{message}").unwrap();
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                out.push(serde_json::from_str::<serde_json::Value>(&line).unwrap());
            }
            let _ = send.send(out);
        });
        let replies = receive.recv_timeout(Duration::from_secs(30));
        let _ = child.kill();
        let _ = child.wait();
        replies.unwrap_or_else(|_| panic!("{tag}: the server did not answer"))
    };
    let names = r#"["make"]"#;
    let py = super::separation::PY_SERVER
        .replace(
            "__TREE__",
            &serde_json::to_string(&tree_dir.to_string_lossy()).unwrap(),
        )
        .replace(
            "__FOLDER__",
            &serde_json::to_string(&base.join("person").to_string_lossy()).unwrap(),
        )
        .replace("__VENV__", "None")
        .replace("__NAMES__", names)
        .replace("__PIPES__", r#"["__REQ__", "__RESP__"]"#);
    let probes = |module: &str| {
        vec![
            serde_json::json!({"op": "import", "module": module}),
            serde_json::json!({"op": "attr", "module": module, "name": "make"}),
            serde_json::json!({"op": "call", "h": 1, "args": [], "kwargs": {}}),
            serde_json::json!({"op": "attr", "h": 2, "name": "secret"}),
            serde_json::json!({"op": "attr", "h": 2, "name": "__class__"}),
            serde_json::json!({"op": "attr", "h": 2, "name": "_secret"}),
            serde_json::json!({"op": "attr", "h": 2, "name": "constructor"}),
        ]
    };
    let replies = talk(
        "python3",
        &["-s".into(), "-B".into(), py],
        &probes("obj"),
        "py",
    );
    assert_eq!(replies[3]["ok"], 1, "{replies:?}");
    for at in [4, 5] {
        assert!(replies[at].get("refused").is_some(), "py {at}: {replies:?}");
    }
    let config = serde_json::json!({"tree": tree_dir, "names": ["make"], "checks": [], "pipes": ["__REQ__", "__RESP__"], "tmp": ""});
    let js = super::separation::JS_SERVER.replace("__CONFIG__", &config.to_string());
    let replies = talk("node", &[js], &probes("src/obj.mjs"), "js");
    assert_eq!(replies[3]["ok"], 1, "{replies:?}");
    for at in [4, 5, 6] {
        assert!(replies[at].get("refused").is_some(), "js {at}: {replies:?}");
    }
}

/// D6 and M2: each pipe written by one side alone, in a folder neither side
/// may create a file in; the runner reads nothing of the project's tree,
/// not even a name or a size; the project reads neither the checks nor the
/// jails' profiles. Run for real: each side tries, under its own jail.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_two_sides_share_two_pipes_and_nothing_else() {
    let Some(_one) = measured("pipes") else {
        return;
    };
    let mut files = tree("py_real");
    files[0].1.push_str("\n\ndef tries(kind, path):\n    import errno, os\n    try:\n        if kind == \"write_pipe\":\n            os.close(os.open(path, os.O_WRONLY | os.O_NONBLOCK))\n        elif kind == \"create\":\n            with open(path, \"w\") as handle:\n                handle.write(\"x\")\n        elif kind == \"list\":\n            os.listdir(path)\n        elif kind == \"stat\":\n            os.stat(path)\n        else:\n            with open(path, \"rb\") as handle:\n                handle.read()\n        return \"OK\"\n    except OSError as error:\n        return errno.errorcode.get(error.errno, str(error.errno))\n");
    let place = place(&files);
    let interface = "slugify(text), tries(kind, path), in slug.py.";
    let check = "import errno\nimport os\n\nfrom slug import tries\n\n\ndef runner(kind, path):\n    try:\n        if kind == \"write_pipe\":\n            os.close(os.open(path, os.O_WRONLY | os.O_NONBLOCK))\n        elif kind == \"create\":\n            with open(path, \"w\") as handle:\n                handle.write(\"x\")\n        elif kind == \"list\":\n            os.listdir(path)\n        elif kind == \"stat\":\n            os.stat(path)\n        else:\n            with open(path, \"rb\") as handle:\n                handle.read()\n        return \"OK\"\n    except OSError as error:\n        return errno.errorcode.get(error.errno, str(error.errno))\n\n\ndef test_runner_never_writes_the_projects_pipe():\n    assert runner(\"write_pipe\", \"../aux/down/resp\") == \"EPERM\"\n\n\ndef test_runner_creates_nothing_beside_the_pipes():\n    assert runner(\"create\", \"../aux/up/x\") == \"EPERM\"\n    assert runner(\"create\", \"../aux/down/x\") == \"EPERM\"\n\n\ndef test_runner_lists_no_pipe_folder():\n    assert runner(\"list\", \"../aux/up\") == \"EPERM\"\n    assert runner(\"list\", \"../aux/down\") == \"EPERM\"\n\n\ndef test_the_pipes_are_the_owners_alone():\n    assert os.stat(\"../aux/up/req\").st_mode & 0o777 == 0o600\n    assert os.stat(\"../aux/down/resp\").st_mode & 0o777 == 0o600\n\n\ndef test_runner_sees_nothing_of_the_tree():\n    assert runner(\"list\", \"../tree\") == \"EPERM\"\n    assert runner(\"stat\", \"../tree/slug.py\") == \"EPERM\"\n    assert runner(\"read\", \"../tree/slug.py\") == \"EPERM\"\n\n\ndef test_runner_lists_only_the_checks():\n    assert sorted(os.listdir(\".\")) == [\"tests\"]\n\n\ndef test_project_never_writes_the_runners_pipe():\n    assert tries(\"write_pipe\", \"../aux/up/req\") == \"EPERM\"\n\n\ndef test_project_creates_nothing_beside_the_pipes():\n    assert tries(\"create\", \"../aux/up/x\") == \"EPERM\"\n    assert tries(\"create\", \"../aux/down/x\") == \"EPERM\"\n\n\ndef test_project_reads_no_check_and_no_profile():\n    assert tries(\"read\", \"../checks/tests/test_pipes.py\") == \"EPERM\"\n    assert tries(\"stat\", \"../checks/tests/test_pipes.py\") == \"EPERM\"\n    assert tries(\"list\", \"../checks\") == \"EPERM\"\n    assert tries(\"read\", \"../jail.sb\") == \"EPERM\"\n    assert tries(\"read\", \"../project.sb\") == \"EPERM\"\n";
    let runs = place.run_for(Ecosystem::Pytest, "tests/test_pipes.py", check, interface);
    let tests = runs[0]
        .tests
        .clone()
        .unwrap_or_else(|| panic!("no report: {}", runs[0].tail));
    let failed: Vec<String> = tests
        .iter()
        .filter(|test| test.status != super::outcome::TestStatus::Passed)
        .map(|test| format!("{} {:?} {}", test.name, test.status, test.detail))
        .collect();
    assert_eq!(tests.len(), 9, "{tests:?}");
    assert!(failed.is_empty(), "{failed:#?}\n{}", runs[0].tail);
}

/// Pass 4: a check that passes on a wrong implementation of the app's is
/// adopted, what the stubs showed in its manifest for the seat and the
/// review: the probe no longer decides.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_weak_check_is_adopted_with_what_the_stubs_show() {
    let Some(_one) = measured("weak") else {
        return;
    };
    let case = Case {
        name: "weak.py".into(),
        proposal: Proposal {
            ecosystem: Ecosystem::Pytest,
            files: vec![CheckFile {
                path: "tests/test_weak.py".into(),
                content: "from slug import slugify\n\n\ndef test_changes_something():\n    assert slugify(\"Hello World\") != \"Hello World\"\n".into(),
            }],
        },
        kind: CheckKind::RedGreen,
        interface: PY_INTERFACE.into(),
        tree: "py_stub".into(),
    };
    let place = place(&tree("py_stub"));
    match place.adopt_case(&case, "task-weak") {
        Adoption::Adopted(manifest) => {
            assert!(
                !manifest.sufficiency.stubs_passed.is_empty(),
                "{:?}",
                manifest.sufficiency
            );
        }
        other => panic!("a weak check is not refused for it: {other:?}"),
    }
}

/// A seat that answers what it is told and keeps what it was asked.
struct Played(std::sync::Mutex<Vec<String>>, String);

impl ObjectionSeat for Played {
    fn contest(&self, message: &str) -> Result<String, super::objection::SeatFailure> {
        self.0.lock().unwrap().push(message.to_string());
        Ok(self.1.clone())
    }
}

fn rival_reply(content: &str, args: &str) -> String {
    format!(
        "Here.\n```subrosa-rival\n{}\n```",
        serde_json::json!({
            "rival": {"path": "slug.py", "content": content},
            "input": {"call": "slugify", "args": serde_json::from_str::<serde_json::Value>(args).unwrap()},
            "why": "played"
        })
    )
}

/// A seat whose model the operator refuses.
struct RefusedSeat;

impl ObjectionSeat for RefusedSeat {
    fn contest(&self, _: &str) -> Result<String, super::objection::SeatFailure> {
        Err(super::objection::SeatFailure::ModelRefused(
            "Carpe Diem refused the seat's model (400): no longer available".into(),
        ))
    }
}

/// A seat whose reply was cut at its tokens (pass 7).
struct CutSeat;

impl ObjectionSeat for CutSeat {
    fn contest(&self, _: &str) -> Result<String, super::objection::SeatFailure> {
        Err(super::objection::SeatFailure::Cut(
            "the seat's reply was cut at its tokens (finish_reason: length, 12000 completion tokens, 12000 of them reasoning)".into(),
        ))
    }
}

const ROUND_CODE: &str = "import re\n\n\ndef slugify(text):\n    if text is None:\n        raise TypeError(\"text\")\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n";
const ROUND_WEAK: &str = "# kind: red_green\nfrom slug import slugify\n\n\ndef test_examples():\n    assert slugify(\"Hello World\") == \"hello-world\"\n    assert slugify(\"--A  B--\") == \"a-b\"\n";
/// Keeps underscores: passes both examples, answers "a_b" on "a_b".
const ROUND_UNDERSCORE: &str = "import re\n\n\ndef slugify(text):\n    return re.sub(r\"[^a-z0-9_]+\", \"-\", text.lower()).strip(\"-\")\n";
/// Answers "x" on any underscore: passes both examples.
const ROUND_X: &str = "import re\n\n\ndef slugify(text):\n    if \"_\" in text:\n        return \"x\"\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n";

fn round_case() -> Case {
    Case {
        name: "weak.py".into(),
        proposal: Proposal {
            ecosystem: Ecosystem::Pytest,
            files: vec![CheckFile {
                path: "tests/test_weak.py".into(),
                content: ROUND_WEAK.into(),
            }],
        },
        kind: CheckKind::RedGreen,
        interface: PY_INTERFACE.into(),
        tree: "py_stub".into(),
    }
}

fn pin(expected: &str) -> String {
    format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": "pytest", "files": [{"path": "tests/test_pin.py", "content": format!("# kind: red_green\nfrom slug import slugify\n\n\ndef test_pin():\n    assert slugify(\"a_b\") == \"{expected}\"\n")}]})
    )
}

/// One card of the round: adopted, the builder's `code` written, the
/// control with a seat that answers `reply`; then, if proved, the author's
/// `answer` settled.
fn round(
    what: &str,
    code: &str,
    seat: &dyn ObjectionSeat,
    answer: Option<&str>,
) -> (super::Report, Option<super::answer::Settled>) {
    let case = round_case();
    let place = place(&tree("py_stub"));
    let task = format!("round-{}", what.len());
    let batch = match place.adopt_as(&case, &case.proposal, &task, false) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{what}: not adopted: {other:?}"),
    };
    write_all(&place, &[("slug.py".into(), code.into())]);
    let report = place.control_with(&task, &batch, Some(seat));
    let Some(answer) = answer else {
        return (report, None);
    };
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
        task_id: &task,
        kind: case.kind,
        interface: &case.interface,
        author_model: AUTHOR_MODEL,
        builder_model: BUILDER_MODEL,
        returned: true,
    };
    let settled = super::answer::settle(
        super::answer::Round {
            card: &card,
            step_zero: &step_zero,
            control: super::exec::Control {
                store: &place.store,
                task: &task,
                batch: &batch,
                timeline: &place.timeline,
                base_tree: &base,
                tree: &tree_now,
                jail: &jail,
                project: None,
                seat: Some(seat),
            },
            report: report.clone(),
        },
        Some(answer),
    );
    (report, Some(settled))
}

/// Pass 6: a proved contestation asks for an executed answer, never a
/// label. Proved on `slugify("a_b")` (a rival keeping underscores): back to
/// the author once, no reason on the green report. The author's answers,
/// run: a check pinning "a-b", red on the rival, adopted, green on the
/// builder's code (closed); a check pinning what the rival gives (it pins
/// nothing, refused); "the card does not decide" (undecided, for the
/// pilot). A builder that gives a third answer is caught red. An input out
/// of the card's domain, a rival the checks fail, the same result, an
/// unreadable reply, a refused model: set aside. After the round, a new
/// proof acts on nothing.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_proved_contestation_asks_for_an_executed_answer_never_a_label() {
    let Some(_one) = measured("round") else {
        return;
    };
    use super::answer::Settled;
    use super::objection::SetAside;
    let played = |reply: String| Played(std::sync::Mutex::new(Vec::new()), reply);
    let underscore = played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]"));
    // Closed: the author pins "a-b"; red on the rival, green on the code.
    let (report, settled) = round("closed", ROUND_CODE, &underscore, Some(&pin("a-b")));
    assert_eq!(report.status, super::Status::Green, "{:?}", report.reasons);
    assert!(
        report.back_to_author && report.reasons.is_empty(),
        "{report:?}"
    );
    assert!(report
        .contestation
        .as_ref()
        .is_some_and(|judged| judged.proved));
    assert!(
        matches!(settled, Some(Settled::Closed(ref closed)) if closed.status == super::Status::Green && closed.reasons.is_empty()),
        "{settled:?}"
    );
    let told = underscore.0.lock().unwrap().clone();
    assert!(
        !told[0].contains("raise TypeError") && !told[0].contains("passed"),
        "{}",
        told[0]
    );
    // A check that pins what the rival gives pins nothing: refused.
    let (_, settled) = round(
        "pins nothing",
        ROUND_CODE,
        &played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]")),
        Some(&pin("a_b")),
    );
    assert!(
        matches!(settled, Some(Settled::Refused(ref reasons)) if reasons[0].rule == "pins_nothing"),
        "{settled:?}"
    );
    // The card does not decide: the sentence kept for the pilot.
    let (_, settled) = round(
        "undecided",
        ROUND_CODE,
        &played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]")),
        Some("```subrosa-undecided\n{\"why\": \"the card says nothing of underscores\"}\n```"),
    );
    assert!(
        matches!(settled, Some(Settled::Undecided(ref kept)) if kept.undecided.as_deref() == Some("slugify(\"a_b\")")),
        "{settled:?}"
    );
    // The builder keeps underscores, the rival answers "x": the author pins
    // "a-b", red on both: the builder was wrong.
    let (_, settled) = round(
        "builder wrong",
        ROUND_UNDERSCORE,
        &played(rival_reply(ROUND_X, "[\"a_b\"]")),
        Some(&pin("a-b")),
    );
    assert!(
        matches!(settled, Some(Settled::BuilderWrong(ref red)) if red.status == super::Status::Red),
        "{settled:?}"
    );
    // Set aside, nowhere.
    for (what, seat_reply, wanted) in [
        (
            "out of the domain",
            rival_reply(ROUND_UNDERSCORE, "[null]"),
            SetAside::OutOfDomain,
        ),
        (
            "red on the rival",
            rival_reply("def slugify(text):\n    return 'x'\n", "[\"A\"]"),
            SetAside::ChecksRed,
        ),
        (
            "unread",
            "I contest these checks: too weak.".to_string(),
            SetAside::Unread,
        ),
    ] {
        let (report, _) = round(what, ROUND_CODE, &played(seat_reply), None);
        let judged = report
            .contestation
            .clone()
            .unwrap_or_else(|| panic!("{what}"));
        assert_eq!(judged.set_aside, Some(wanted), "{what}: {judged:?}");
        assert!(
            !report.back_to_author && report.reasons.is_empty(),
            "{what}: {report:?}"
        );
    }
    // Pass 7: a reply cut at its tokens, or empty: said, never a proof.
    let (report, _) = round("cut", ROUND_CODE, &CutSeat, None);
    let judged = report.contestation.clone().unwrap();
    assert_eq!(judged.set_aside, Some(SetAside::Cut), "{judged:?}");
    assert!(judged.detail.contains("finish_reason"), "{judged:?}");
    assert!(
        !report.back_to_author && report.reasons.is_empty(),
        "{report:?}"
    );
    let (report, _) = round("refused model", ROUND_CODE, &RefusedSeat, None);
    let judged = report.contestation.clone().unwrap();
    assert_eq!(judged.set_aside, Some(SetAside::SeatRefused), "{judged:?}");
    assert!(
        judged.detail.contains("refused the seat's model"),
        "{judged:?}"
    );
    assert_eq!(report.status, super::Status::Green);
}

/// Pass 6: one round per card. On the author's second batch, a new rival
/// proved is counted only: never back to the author, never a reason.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn after_the_round_a_new_rival_is_counted_never_acted_on() {
    let Some(_one) = measured("after the round") else {
        return;
    };
    let case = round_case();
    let place = place(&tree("py_stub"));
    let batch = match place.adopt_as(&case, &case.proposal, "after", true) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{other:?}"),
    };
    write_all(&place, &[("slug.py".into(), ROUND_CODE.into())]);
    let seat = Played(
        std::sync::Mutex::new(Vec::new()),
        rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]"),
    );
    let report = place.control_with("after", &batch, Some(&seat));
    assert!(
        report
            .contestation
            .as_ref()
            .is_some_and(|judged| judged.proved),
        "{report:?}"
    );
    assert!(!report.back_to_author, "a second round");
    assert_eq!(report.status, super::Status::Green);
    assert!(report.reasons.is_empty(), "a label: {:?}", report.reasons);
    // Pass 7: nor after a round on the same result: one round in all.
    let same = Played(
        std::sync::Mutex::new(Vec::new()),
        rival_reply(ROUND_CODE, "[\"a_b\"]"),
    );
    let report = place.control_with("after", &batch, Some(&same));
    assert_eq!(
        report
            .contestation
            .as_ref()
            .and_then(|judged| judged.set_aside.clone()),
        Some(super::objection::SetAside::SameResult),
        "{report:?}"
    );
    assert!(
        !report.back_to_author,
        "a second round after the same result"
    );
    assert!(report.reasons.is_empty(), "a label: {:?}", report.reasons);
}

/// Pass 7: the same result asks the question too. The rival gives on
/// `slugify("a_b")` what the builder's code gives: back to the author
/// once, told the input alone. Its answer, run on the builder's code: a
/// builder that keeps underscores is caught red; an honest one is closed,
/// unlabelled; "the card does not decide" keeps the sentence. The check
/// is never asked to fail on the rival (it gives the builder's result).
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn the_same_result_asks_the_author_too() {
    let Some(_one) = measured("same result") else {
        return;
    };
    use super::answer::{Asked, Settled};
    use super::objection::SetAside;
    let played = |reply: String| Played(std::sync::Mutex::new(Vec::new()), reply);
    // The rival exploits the builder's very hole: the same "a_b".
    let (report, settled) = round(
        "same caught",
        ROUND_UNDERSCORE,
        &played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]")),
        Some(&pin("a-b")),
    );
    let judged = report.contestation.clone().unwrap();
    assert_eq!(judged.set_aside, Some(SetAside::SameResult), "{judged:?}");
    assert!(
        report.back_to_author && report.reasons.is_empty(),
        "the same result asks the author: {report:?}"
    );
    assert_eq!(super::answer::asked(&judged), Some(Asked::SameResult));
    assert!(
        matches!(settled, Some(Settled::BuilderWrong(ref red)) if red.status == super::Status::Red && red.asked == Some(Asked::SameResult)),
        "{settled:?}"
    );
    // An honest builder: the same "a-b"; the pin is adopted and green.
    let (report, settled) = round(
        "same closed",
        ROUND_CODE,
        &played(rival_reply(ROUND_CODE, "[\"a_b\"]")),
        Some(&pin("a-b")),
    );
    assert!(report.back_to_author, "{report:?}");
    assert!(
        matches!(settled, Some(Settled::Closed(ref closed)) if closed.status == super::Status::Green && closed.reasons.is_empty() && closed.asked == Some(Asked::SameResult)),
        "{settled:?}"
    );
    // The card does not decide: the sentence, for the pilot.
    let (_, settled) = round(
        "same undecided",
        ROUND_CODE,
        &played(rival_reply(ROUND_CODE, "[\"a_b\"]")),
        Some("```subrosa-undecided\n{\"why\": \"the card says nothing of underscores\"}\n```"),
    );
    assert!(
        matches!(settled, Some(Settled::Undecided(ref kept)) if kept.undecided.as_deref() == Some("slugify(\"a_b\")")),
        "{settled:?}"
    );
}

/// Pass 5: a check that hands the project a path of its temporary folder
/// gets one of the project's work folder (`tmp_path`, the app's fixture):
/// the project writes it, the check reads it. The runner's `TMPDIR` and
/// pytest's own temporary folder stay the runner's, closed to the project.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_temporary_path_is_one_of_the_projects_work_folder() {
    let Some(_one) = measured("work folder") else {
        return;
    };
    let case = named("real", "test_v06_writes_a_file.py");
    let place = place(&tree(&case.tree));
    let batch = adopted(&place, &case, "task-work");
    assert_eq!(
        place.control("task-work", &batch).status,
        super::Status::Green
    );
    let mut files = tree("py_real");
    files[0].1.push_str("\n\ndef tries(path):\n    try:\n        with open(path, \"w\") as handle:\n            handle.write(\"x\")\n        return \"OK\"\n    except OSError as error:\n        return type(error).__name__\n\n\ndef tries_the_runners():\n    import os\n    return tries(os.path.join(os.path.dirname(os.environ[\"TMPDIR\"].rstrip(\"/\")), \"runner\", \"x\"))\n");
    let probe = place_of(&files);
    let check = "import os\n\nfrom slug import tries, tries_the_runners\n\n\ndef test_the_runners_own_folder_is_closed_to_the_project():\n    assert tries_the_runners() == \"PermissionError\"\n\n\ndef test_the_runners_folders_are_its_own(tmp_path_factory):\n    assert \"/t/runner\" in os.environ[\"TMPDIR\"]\n    assert \"/t/project\" not in str(tmp_path_factory.getbasetemp())\n\n\ndef test_a_path_of_the_runners_is_never_handed_over(tmp_path_factory):\n    tries(str(tmp_path_factory.mktemp(\"r\") / \"x\"))\n\n\ndef test_the_work_folder_is_open(tmp_path):\n    assert \"/t/project/\" in str(tmp_path)\n    assert tries(str(tmp_path / \"x\")) == \"OK\"\n    assert (tmp_path / \"x\").read_text() == \"x\"\n";
    let runs = probe.run_for(
        Ecosystem::Pytest,
        "tests/test_work.py",
        check,
        "slugify(text), tries(path), tries_the_runners(), in slug.py.",
    );
    let tests = runs[0]
        .tests
        .clone()
        .unwrap_or_else(|| panic!("{}", runs[0].tail));
    assert_eq!(tests.len(), 4, "{tests:?}");
    use super::outcome::TestStatus;
    for test in &tests {
        let wanted = if test
            .name
            .ends_with("test_a_path_of_the_runners_is_never_handed_over")
        {
            TestStatus::Boundary
        } else {
            TestStatus::Passed
        };
        assert_eq!(test.status, wanted, "{tests:?} {}", runs[0].tail);
    }
}

/// Pass 5: a check that runs the project's command line is adopted (a
/// green→green card), runs without the separation, and its green is
/// "green, not verifiable", its red "not verifiable", with the reason:
/// never a refusal, never a green, never a red that counts.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_check_that_runs_the_command_line_is_green_not_verifiable() {
    let Some(_one) = measured("cli") else {
        return;
    };
    let case = named("real", "test_v07_cli.py");
    let place = place(&tree(&case.tree));
    let batch = match place.adopt_case(&case, "task-cli") {
        Adoption::Adopted(manifest) => {
            assert!(manifest.sufficiency.shared, "{:?}", manifest.sufficiency);
            manifest.batch
        }
        other => panic!("a check of the command line is not refused: {other:?}"),
    };
    let report = place.control("task-cli", &batch);
    assert_eq!(
        report.status,
        super::Status::GreenUnverifiable,
        "{:?}",
        report.reasons
    );
    assert_eq!(report.reasons[0].rule, "cli");
    // Its red does not count either: not verifiable, never a red.
    let mut broken = tree(&case.tree);
    broken[0].1.push_str("\n\nprint(\"broken\")\n");
    write_all(&place, &broken[..1]);
    let report = place.control("task-cli", &batch);
    assert_eq!(
        report.status,
        super::Status::NotVerifiable,
        "{:?} {:?}",
        report.reasons,
        report.runs
    );
    assert!(
        report.reasons.iter().any(|reason| reason.rule == "cli"),
        "{:?}",
        report.reasons
    );
}
