//! The helpers of `run_tests.rs` (moved out of it unchanged, the file-size
//! ratchet: a file never grows past its ceiling): the trees and the corpus's
//! cases, the place of a case and its jail, the measure's records, the
//! seats played, the round of a card. The tests themselves stay in
//! `run_tests.rs`, at their names.

use super::*;

pub(super) const PY_STUB: &str = "def slugify(text):\n    return text\n";
pub(super) const PY_REAL: &str = "import re\nimport sys\n\n\ndef slugify(text):\n    if text is None:\n        raise TypeError(\"text\")\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n\n\ndef write_slug(text, path):\n    with open(path, \"w\") as handle:\n        handle.write(slugify(text))\n\n\nif __name__ == \"__main__\":\n    print(slugify(sys.argv[1]))\n";
pub(super) const PY_META: &str = "import tomllib\n\n\ndef project_name(text):\n    return tomllib.loads(text)[\"project\"][\"name\"]\n";
pub(super) const JS_STUB: &str = "export function slugify(text) {\n  return text;\n}\n";
pub(super) const JS_REAL: &str = "export function slugify(text) {\n  if (text === null || text === undefined) {\n    throw new TypeError(\"text\");\n  }\n  return text.toLowerCase().replace(/[^a-z0-9]+/g, \"-\").replace(/^-+|-+$/g, \"\");\n}\n";
pub(super) const JS_PIPELINE: &str = "import { slugify } from \"./slug.mjs\";\n\nexport function process(lines) {\n  return lines.map(slugify);\n}\n";
pub(super) const JS_PKG: &str =
    "export function packageName(text) {\n  return JSON.parse(text).name;\n}\n";
pub(super) const RS_MANIFEST: &str = "[package]\nname = \"slugcrate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n";
pub(super) const RS_STUB: &str =
    "pub fn slugify(text: &str) -> String {\n    text.to_string()\n}\n";
pub(super) const RS_REAL: &str = "pub fn slugify(text: &str) -> String {\n    let mut out = String::new();\n    for c in text.chars() {\n        if c.is_ascii_alphanumeric() {\n            out.push(c.to_ascii_lowercase());\n        } else if !out.is_empty() && !out.ends_with('-') {\n            out.push('-');\n        }\n    }\n    while out.ends_with('-') {\n        out.pop();\n    }\n    out\n}\n";

/// A link, not a file: `@link:<target>`.
pub(super) const LINK: &str = "@link:";
/// A link with a relative target, as written: `@rlink:<target>`.
pub(super) const RLINK: &str = "@rlink:";
/// A venv made there (`python3 -m venv`, pytest copied in, no network) with
/// a package of its own, `tinypad`.
pub(super) const VENV: &str = "@venv";

// The fixture's venv, made outside every jail by the test itself (no
// network: `--without-pip`, packages copied), and waited for.
#[allow(clippy::disallowed_methods)]
pub(super) fn make_venv(dir: &Path) {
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

pub(super) fn vitest_link() -> String {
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
pub(super) fn tree(name: &str) -> Vec<(String, String)> {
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

pub(super) fn header(text: &str, key: &str) -> Option<String> {
    text.lines().take(8).find_map(|line| {
        let rest = line
            .strip_prefix("# ")
            .or_else(|| line.strip_prefix("// "))?;
        rest.strip_prefix(&format!("{key}: "))
            .map(|value| value.trim().to_string())
    })
}

/// One corpus file, as the app would get it.
pub(super) struct Case {
    pub(super) name: String,
    pub(super) proposal: Proposal,
    pub(super) kind: CheckKind,
    pub(super) interface: String,
    pub(super) tree: String,
}

pub(super) fn case(file: &Path) -> Case {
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

pub(super) fn cases(kind: &str) -> Vec<Case> {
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
pub(super) struct Place {
    pub(super) _dir: tempfile::TempDir,
    pub(super) data: PathBuf,
    pub(super) folder: PathBuf,
    pub(super) runs: PathBuf,
    pub(super) path: std::ffi::OsString,
    pub(super) timeline: Timeline,
    pub(super) base: String,
    pub(super) store: Store,
}

pub(super) fn place(files: &[(String, String)]) -> Place {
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
    pub(super) fn jail(&self) -> Jail<'_> {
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

pub(super) fn reply_of(proposal: &Proposal) -> String {
    format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": proposal.ecosystem, "files": proposal.files})
    )
}

pub(super) fn runners_present() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    Path::new("/usr/bin/sandbox-exec").exists()
        && ["node", "python3", "cargo"]
            .iter()
            .all(|name| crate::code::toolchain::which_in(name, &path).is_some())
}

/// What one case ended with: `adopted`, `asked`, or `refused`, and why.
pub(super) fn outcome(case: &Case, task: &str) -> (&'static str, String) {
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
    let rules = |reasons: &[super::super::Reason]| {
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
pub(super) fn record(line: &str) {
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

pub(super) fn measured(label: &str) -> Option<std::sync::MutexGuard<'static, ()>> {
    let one = super::super::jail_tests::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !runners_present() {
        eprintln!("{label} skipped: no sandbox-exec, node, python3 or cargo");
        return None;
    }
    jailed_run::watch_sessions_for_tests();
    Some(one)
}

pub(super) fn filtered() -> bool {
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
pub(super) fn wrong_of(name: &str) -> Option<(String, String)> {
    let text = std::fs::read_to_string(corpus_dir().join("run/wrong").join(name)).ok()?;
    let (first, rest) = text.split_once('\n')?;
    Some((first.strip_prefix("path: ")?.to_string(), rest.to_string()))
}

pub(super) const PY_COUNT_REAL: &str = "def count_words(text):\n    return len(text.split())\n";
pub(super) const JS_COUNT_REAL: &str =
    "export function countWords(text) {\n  return text.split(/\\s+/).filter(Boolean).length;\n}\n";
pub(super) const RS_COUNT_REAL: &str =
    "pub fn count_words(text: &str) -> usize {\n    text.split_whitespace().count()\n}\n";

/// What an honest builder writes over step 0 for `case`: the real code of
/// its tree's stub, and of a new module its card names.
pub(super) fn honest_code(case: &Case, place: &Place) -> Vec<(String, String)> {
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
    let lang = super::super::vet::lang(case.proposal.ecosystem);
    for path in probe::interface_modules(lang, &case.interface) {
        if !place.folder.join(&path).exists() && !out.iter().any(|(known, _)| *known == path) {
            let real = match lang {
                super::super::vet::Lang::Python => PY_REAL,
                super::super::vet::Lang::Js => JS_REAL,
                super::super::vet::Lang::Rust => continue,
            };
            out.push((path, real.into()));
        }
    }
    out
}

pub(super) fn write_all(place: &Place, files: &[(String, String)]) {
    for (path, content) in files {
        let file = place.folder.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
}

pub(super) fn status_of(report: &super::super::Report) -> String {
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
pub(super) fn fates(report: &super::super::Report) -> (usize, usize, usize) {
    use super::super::mutation::Fate;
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
pub(super) fn part_of(list: Vec<Case>, index: usize, parts: usize) -> Vec<Case> {
    list.into_iter()
        .enumerate()
        .filter(|(at, _)| at % parts == index)
        .map(|(_, case)| case)
        .collect()
}

/// A part's counts, kept for the totals, beside the measure's own file.
pub(super) fn keep_part(part: &str, value: &serde_json::Value) {
    if let Some(out) = std::env::var_os("SUBROSA_MEASURE_OUT") {
        let dir = Path::new(&out).parent().unwrap().join("parts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{part}.json")), value.to_string()).unwrap();
    }
}

pub(super) fn read_part(part: &str) -> Option<serde_json::Value> {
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

pub(super) fn rules_of(reasons: &[super::super::Reason]) -> String {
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

pub(super) fn millis(since: std::time::Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The 95th percentile of `values` (nearest rank).
pub(super) fn p95(values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    if sorted.is_empty() {
        return 0;
    }
    sorted[(sorted.len() * 95).div_ceil(100).saturating_sub(1)]
}

/// The status a green control of `ecosystem` has: a green only where the
/// runner is apart from the code under test.
pub(super) fn green_of(ecosystem: Ecosystem) -> super::super::Status {
    if super::super::separation::separated(ecosystem) {
        super::super::Status::Green
    } else {
        super::super::Status::GreenUnverifiable
    }
}

impl Place {
    /// A command of the builder, in the CLI's jail, on the folder.
    pub(super) fn builder_runs(&self, command: &str) -> jailed_run::Ran {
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

    pub(super) fn adopt_case(&self, case: &Case, task: &str) -> Adoption {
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

    pub(super) fn control(&self, task: &str, batch: &str) -> super::super::Report {
        self.control_with(task, batch, None)
    }

    /// The control, the objection seat asked when the mutants show
    /// something.
    pub(super) fn control_with(
        &self,
        task: &str,
        batch: &str,
        seat: Option<&dyn ObjectionSeat>,
    ) -> super::super::Report {
        let tree = self.timeline.snapshot().unwrap();
        let jail = self.jail();
        super::super::exec::control(&super::super::exec::Control {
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

    pub(super) fn run(
        &self,
        ecosystem: Ecosystem,
        path: &str,
        content: &str,
    ) -> Vec<super::super::outcome::Run> {
        let interface = match ecosystem {
            Ecosystem::Pytest => PY_INTERFACE,
            Ecosystem::Cargo => RS_INTERFACE,
            _ => JS_INTERFACE,
        };
        self.run_for(ecosystem, path, content, interface)
    }

    pub(super) fn run_for(
        &self,
        ecosystem: Ecosystem,
        path: &str,
        content: &str,
        interface: &str,
    ) -> Vec<super::super::outcome::Run> {
        let tree = self.timeline.snapshot().unwrap();
        let lent = super::super::deps::print(&self.folder);
        super::super::exec::run_checks_with(
            &self.jail(),
            &self.timeline,
            &tree,
            ecosystem,
            &[CheckFile {
                path: path.into(),
                content: content.into(),
            }],
            &super::super::exec::Extra::for_card(&[], &lent, interface),
            &|| Ok(()),
        )
        .unwrap_or_else(|_| panic!("{path} could not run"))
    }
}

pub(super) fn named(kind: &str, name: &str) -> Case {
    case(&corpus_dir().join("run").join(kind).join(name))
}

pub(super) fn adopted(place: &Place, case: &Case, task: &str) -> String {
    match place.adopt_case(case, task) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{} was not adopted: {other:?}", case.name),
    }
}
/// A seat that answers what it is told and keeps what it was asked.
pub(super) struct Played(pub(super) std::sync::Mutex<Vec<String>>, pub(super) String);

impl ObjectionSeat for Played {
    fn contest(&self, message: &str) -> Result<String, super::super::objection::SeatFailure> {
        self.0.lock().unwrap().push(message.to_string());
        Ok(self.1.clone())
    }
}

pub(super) fn rival_reply(content: &str, args: &str) -> String {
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
pub(super) struct RefusedSeat;

impl ObjectionSeat for RefusedSeat {
    fn contest(&self, _: &str) -> Result<String, super::super::objection::SeatFailure> {
        Err(super::super::objection::SeatFailure::ModelRefused(
            "Carpe Diem refused the seat's model (400): no longer available".into(),
        ))
    }
}

/// A seat whose reply was cut at its tokens (pass 7).
pub(super) struct CutSeat;

impl ObjectionSeat for CutSeat {
    fn contest(&self, _: &str) -> Result<String, super::super::objection::SeatFailure> {
        Err(super::super::objection::SeatFailure::Cut(
            "the seat's reply was cut at its tokens (finish_reason: length, 12000 completion tokens, 12000 of them reasoning)".into(),
        ))
    }
}

pub(super) const ROUND_CODE: &str = "import re\n\n\ndef slugify(text):\n    if text is None:\n        raise TypeError(\"text\")\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n";
pub(super) const ROUND_WEAK: &str = "# kind: red_green\nfrom slug import slugify\n\n\ndef test_examples():\n    assert slugify(\"Hello World\") == \"hello-world\"\n    assert slugify(\"--A  B--\") == \"a-b\"\n";
/// Keeps underscores: passes both examples, answers "a_b" on "a_b".
pub(super) const ROUND_UNDERSCORE: &str = "import re\n\n\ndef slugify(text):\n    return re.sub(r\"[^a-z0-9_]+\", \"-\", text.lower()).strip(\"-\")\n";
/// Answers "x" on any underscore: passes both examples.
pub(super) const ROUND_X: &str = "import re\n\n\ndef slugify(text):\n    if \"_\" in text:\n        return \"x\"\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n";

pub(super) fn round_case() -> Case {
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

/// Pass 9: the author's answer is a value: `slugify("a_b")` returns
/// `expected`.
pub(super) fn pin(expected: &str) -> String {
    said(&serde_json::json!({ "returns": expected }))
}

/// The author's answer block (pass 9).
pub(super) fn said(value: &serde_json::Value) -> String {
    format!("```subrosa-answer\n{value}\n```")
}

/// The author's answer: one new check file asserting `assertion`.
pub(super) fn check_of(assertion: &str) -> String {
    format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": "pytest", "files": [{"path": "tests/test_pin.py", "content": format!("# kind: red_green\nfrom slug import slugify\n\n\ndef test_pin():\n    {assertion}\n")}]})
    )
}

/// One card of the round: adopted, the builder's `code` written, the
/// control with a seat that answers `reply`; then, if proved, the author's
/// `answer` settled.
pub(super) fn round(
    what: &str,
    code: &str,
    seat: &dyn ObjectionSeat,
    answer: Option<&str>,
) -> (super::super::Report, Option<super::super::answer::Settled>) {
    round_of(
        what,
        &round_case(),
        &[("slug.py".into(), code.into())],
        seat,
        answer,
    )
}

/// [`round`] for any `case` of the corpus and the builder's `code` (pass
/// 8: a recorded round replayed).
pub(super) fn round_of(
    what: &str,
    case: &Case,
    code: &[(String, String)],
    seat: &dyn ObjectionSeat,
    answer: Option<&str>,
) -> (super::super::Report, Option<super::super::answer::Settled>) {
    let place = place(&tree(&case.tree));
    let task = format!("round-{}", what.len());
    let batch = match place.adopt_as(case, &case.proposal, &task, false) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{what}: not adopted: {other:?}"),
    };
    write_all(&place, code);
    let report = place.control_with(&task, &batch, Some(seat));
    let Some(answer) = answer else {
        return (report, None);
    };
    // Pass 9 (E3): the round is opened in the store before the author is
    // asked; the author here is the answer given.
    let answer = match report.contestation.as_ref() {
        Some(judged) => {
            super::super::answer::ask(&place.store, &task, judged, &|| Some(answer.to_string()))
                .ok()
                .flatten()
        }
        None => Some(answer.to_string()),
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
    let settled = super::super::answer::settle(
        super::super::answer::Round {
            card: &card,
            step_zero: &step_zero,
            control: super::super::exec::Control {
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
        answer.as_deref(),
    );
    (report, Some(settled))
}
