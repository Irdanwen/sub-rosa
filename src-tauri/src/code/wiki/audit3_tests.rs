//! Third counter-review of C8.3 (5d45fc68c): the auditor's tests, entered
//! into the lot by its fifth pass (ADR-0144, fifth addendum). They attack
//! the fourth pass's rules; on 5d45fc68c six of them were red (M6, M7,
//! B17). An `AUDIT3` line on stderr is what the trial saw.
//!
//! Adapted to the fifth pass's API, nothing else (each change named where
//! it is made): "moved" is gone with the window, so a test that forbade
//! `Check::Moved` forbids a valid citation; the lot's fourth-pass property
//! replayed on other seeds has the fifth pass's rule as its oracle.
#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rand::{Rng, SeedableRng};

use super::ask::Options;
use super::cite::{self, Check};
use super::key::Held;
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::tests::{toy, Toy};
use super::{store, Context};
use crate::code::rules::effective::Scope;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn canaries(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| w.starts_with("CANARY-"))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A reader whose pages say what they were shown: a map pass summarises the
/// file by the canaries in it, a folder's and the architecture's page by the
/// canaries of the pages they were given (what a model's summary does).
struct Echo {
    cite_line: usize,
    calls: Mutex<Vec<(String, String)>>,
}

impl Echo {
    fn new(cite_line: usize) -> Arc<Self> {
        Arc::new(Self {
            cite_line,
            calls: Mutex::new(Vec::new()),
        })
    }
    fn count(&self, system: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(s, _)| s == system)
            .count()
    }
    fn last_answer_prompt(&self) -> String {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(s, _)| s == super::prompts::ANSWER_SYSTEM)
            .map(|(_, u)| u.clone())
            .unwrap_or_default()
    }
    fn all_sent(&self) -> String {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(s, u)| format!("{s}\n{u}\n"))
            .collect()
    }
}

impl Reader for Echo {
    fn model(&self) -> String {
        "fake-tee".into()
    }
    fn complete<'a>(&'a self, system: &'a str, user: &'a str, _max: u32) -> Answered<'a> {
        self.calls
            .lock()
            .unwrap()
            .push((system.to_string(), user.to_string()));
        let found = canaries(user).join(" ");
        let content = if system == super::prompts::MAP_SYSTEM {
            format!(
                "SUMMARY: A file about {found}.\n- It returns when the step fails [L{}]",
                self.cite_line
            )
        } else if system == super::prompts::ANSWER_SYSTEM {
            "It is there.".to_string()
        } else {
            format!("SUMMARY: A folder that holds {found}.")
        };
        Box::pin(async move {
            Ok(Reply {
                content,
                cost_usd: 0.001,
                ..Reply::default()
            })
        })
    }
}

#[derive(Default)]
struct Flat {
    texts: Mutex<Vec<String>>,
}

impl Embedder for Flat {
    fn embed<'a>(&'a self, texts: &'a [String]) -> Embedded<'a> {
        self.texts.lock().unwrap().extend(texts.iter().cloned());
        let vectors = texts.iter().map(|t| vec![t.len() as f32, 1.0]).collect();
        Box::pin(async move { Ok((vectors, 0.0003)) })
    }
}

fn ctx(toy: &Toy, reader: Arc<Echo>, seed: u8) -> (Context, Arc<Flat>) {
    let scope = toy.person();
    let embedder = Arc::new(Flat::default());
    (
        Context {
            data_dir: toy.data.clone(),
            scope: Arc::new(move |_| scope.clone()),
            key: Arc::new(Held::from_bytes([seed; 32])),
            reader,
            embedder: Some(embedder.clone()),
            on_cost: None,
            meter: Arc::new(super::GuardMeter),
        },
        embedder,
    )
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn ask(
    ctx: &Context,
    toy: &Toy,
    question: &str,
) -> Result<super::ask::Answer, crate::domain::types::AppError> {
    rt().block_on(super::ask_with(
        ctx,
        &toy.folder,
        question,
        Options { repo_map: false },
        super::Asker::Person,
    ))
}

fn write_rules(path: &Path, value: &serde_json::Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

fn mark(pattern: &str) -> serde_json::Value {
    serde_json::json!({"rules": [{"tool": "secret_file", "pattern": pattern, "action": "deny"}]})
}

fn no_rules(toy: &Toy) {
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        &serde_json::json!({"rules": []}),
    );
}

const PY: &str = "def a():\n    return 1\n\n\ndef b():\n    return 2\n";

// ---------------------------------------------------------------------------
// M4: the window rule
// ---------------------------------------------------------------------------

/// Two `cfg` twins whose bodies are longer than a window: a line deeper
/// than two lines into the body has the same window in both twins. Changed
/// in one, its citation is "moved" to the other twin (the second audit's
/// shape 3, which the addendum says comes out "to review").
const TWINS_RS: &str = "#[cfg(unix)]\nfn base() -> String {\n    let a = 1;\n    let b = 2;\n    let c = 3;\n    let d = 4;\n    let e = 5;\n    format!(\"{a}{b}{c}{d}{e}\")\n}\n\n#[cfg(windows)]\nfn base() -> String {\n    let a = 1;\n    let b = 2;\n    let c = 3;\n    let d = 4;\n    let e = 5;\n    format!(\"{a}{b}{c}{d}{e}\")\n}\n";

const TWINS_PY: &str = "import sys\n\nif sys.platform == \"win32\":\n    def base():\n        a = 1\n        b = 2\n        c = 3\n        d = 4\n        e = 5\n        return a\nelse:\n    def base():\n        a = 1\n        b = 2\n        c = 3\n        d = 4\n        e = 5\n        return a\n";

#[test]
fn audit3_m4_deep_twins_move_to_the_other_definition() {
    let lines: Vec<&str> = TWINS_RS.lines().collect();
    assert_eq!(lines[14], "    let c = 3;");
    let cite = cite::of_line("x.rs", 15, &lines).unwrap();
    let at_birth = cite::check(&cite, Some(&lines));
    // The same window is already at line 5 when the citation is made.
    let twin = cite::of_line("x.rs", 5, &lines).unwrap();
    // Adapted (fifth pass): no window any more; what the two lines share
    // at birth is their text (and their file's fingerprint).
    let born_twice = twin.line_hash == cite.line_hash;
    let edited = {
        let mut now: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        now[14] = "    let c = 30;".into();
        now.join("\n")
    };
    let now: Vec<&str> = edited.lines().collect();
    let rust = cite::check(&cite, Some(&now));
    let lines: Vec<&str> = TWINS_PY.lines().collect();
    assert_eq!(lines[14], "        c = 3");
    let cite = cite::of_line("x.py", 15, &lines).unwrap();
    let edited = {
        let mut now: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        now[14] = "        c = 30".into();
        now.join("\n")
    };
    let now: Vec<&str> = edited.lines().collect();
    let python = cite::check(&cite, Some(&now));
    eprintln!(
        "AUDIT3 M4 deep twins: at birth {at_birth:?}, window shared at birth={born_twice}; rust after the edit {rust:?}; python {python:?}"
    );
    // Adapted (fifth pass): no `Check::Moved` any more; the sentence must
    // not be valid at all.
    assert!(
        !rust.readable() && !python.readable(),
        "a line of one twin, changed, is given at the other twin's line: rust {rust:?}, python {python:?}"
    );
}

/// The same through the real path: a reading cites the windows twin's
/// line, it is edited, and the next question's prompt gives the sentence at
/// the unix twin's line, its note saying only "moved".
#[test]
fn audit3_m4_deep_twins_through_the_real_path() {
    let toy = toy(&[("x.rs", TWINS_RS), ("y.rs", "fn y() -> u8 {\n    1\n}\n")]);
    no_rules(&toy);
    let reader = Echo::new(15);
    let (ctx, _) = ctx(&toy, reader.clone(), 51);
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let question = "when does it return when the step fails";
    ask(&ctx, &toy, question).unwrap();
    let before = reader.last_answer_prompt();
    let control = before.contains("It returns when the step fails [x.rs:15]");
    std::fs::write(toy.folder.join("x.rs"), TWINS_RS.replace("#[cfg(windows)]\nfn base() -> String {\n    let a = 1;\n    let b = 2;\n    let c = 3;", "#[cfg(windows)]\nfn base() -> String {\n    let a = 1;\n    let b = 2;\n    let c = 30;")).unwrap();
    let answer = ask(&ctx, &toy, question).unwrap();
    let after = reader.last_answer_prompt();
    let at_twin = after.contains("It returns when the step fails [x.rs:5]");
    eprintln!(
        "AUDIT3 M4 twins real path: control (sentence at line 15 before the edit)={control}; after: at the unix twin's line 5={at_twin}; gone={} review={} note: {}",
        // Adapted (fifth pass): `moved_claims` is gone with "moved".
        answer.wiki.gone_claims, answer.wiki.review_claims, answer.note
    );
    assert!(
        control,
        "control: the sentence is given before the edit\n{before}"
    );
    assert!(
        !at_twin,
        "the sentence about the windows twin is given at the unix twin's line"
    );
}

/// Go, three identical steps (a window of five lines repeats every four):
/// the second step's block is deleted. Its citation moves to the first
/// step's line; a citation of the FIRST step, whose block is deleted, holds
/// at its place (the second step slid into it).
const STEPS_GO: &str = "package x\n\nfunc run() (*T, error) {\n\tt, err = step()\n\tif err != nil {\n\t\treturn nil, err\n\t}\n\tt, err = step()\n\tif err != nil {\n\t\treturn nil, err\n\t}\n\tt, err = step()\n\tif err != nil {\n\t\treturn nil, err\n\t}\n\treturn t, nil\n}\n";

#[test]
fn audit3_m4_a_deleted_repeated_block_moves_to_its_twin() {
    let lines: Vec<&str> = STEPS_GO.lines().collect();
    assert_eq!(lines[5], "\t\treturn nil, err");
    assert_eq!(lines[9], "\t\treturn nil, err");
    let second = cite::of_line("x.go", 10, &lines).unwrap();
    let first = cite::of_line("x.go", 6, &lines).unwrap();
    let block = "\tt, err = step()\n\tif err != nil {\n\t\treturn nil, err\n\t}\n";
    // The second block deleted.
    let at = STEPS_GO.find(block).unwrap() + block.len();
    let no_second = format!("{}{}", &STEPS_GO[..at], &STEPS_GO[at + block.len()..]);
    let now: Vec<&str> = no_second.lines().collect();
    let second_check = cite::check(&second, Some(&now));
    // The first block deleted.
    let no_first = STEPS_GO.replacen(block, "", 1);
    let now: Vec<&str> = no_first.lines().collect();
    let first_check = cite::check(&first, Some(&now));
    eprintln!(
        "AUDIT3 M4 repeated block: second step's citation after its block is deleted {second_check:?}; first step's after its block is deleted {first_check:?}"
    );
    assert!(
        !second_check.readable() && !first_check.readable(),
        "a deleted line's citation is valid: second {second_check:?}, first {first_check:?}"
    );
}

/// What a window cannot see (observation, not a defect of the rule as
/// written): a constant read by the cited line, redefined above the
/// window; the function's signature, more than two lines above; the
/// definition renamed (seen: its name is in the window).
#[test]
fn audit3_m4_meaning_changed_outside_the_window() {
    let text = "TIMEOUT = 30\n\n\ndef wait(n):\n    \"\"\"Waits.\"\"\"\n    x = 1\n    y = 2\n    sleep(TIMEOUT)\n    return x + y\n";
    let lines: Vec<&str> = text.lines().collect();
    let cite = cite::of_line("w.py", 8, &lines).unwrap();
    let mut out = Vec::new();
    for (what, edited) in [
        (
            "constant 30 -> 60",
            text.replace("TIMEOUT = 30", "TIMEOUT = 60"),
        ),
        (
            "signature (n) -> (n, strict)",
            text.replace("def wait(n):", "def wait(n, strict):"),
        ),
        (
            "function renamed",
            text.replace("def wait(n):", "def pause(n):"),
        ),
    ] {
        let now: Vec<&str> = edited.lines().collect();
        out.push(format!("{what}: {:?}", cite::check(&cite, Some(&now))));
    }
    eprintln!("AUDIT3 M4 outside the window: {}", out.join("; "));
}

/// The edges and the line endings: a file grown at its end, a line put
/// before the first, a file turned CRLF, a file turned back to LF, a
/// trailing newline added; a file not UTF-8 (out of the snapshot, said?).
#[test]
fn audit3_m4_edges_and_line_endings() {
    let text = "first\nsecond\nthird\nfourth\nfifth\n";
    let lines: Vec<&str> = text.lines().collect();
    let first = cite::of_line("e.txt", 1, &lines).unwrap();
    let last = cite::of_line("e.txt", 5, &lines).unwrap();
    let mut out = Vec::new();
    for (what, edited) in [
        ("appended a line", format!("{text}sixth\n")),
        ("a line put before the first", format!("zero\n{text}")),
        ("CRLF", text.replace('\n', "\r\n")),
        ("no final newline", text.trim_end().to_string()),
    ] {
        let now: Vec<&str> = edited.lines().collect();
        out.push(format!(
            "{what}: first {:?} last {:?}",
            cite::check(&first, Some(&now)),
            cite::check(&last, Some(&now))
        ));
    }
    let crlf = text.replace('\n', "\r\n");
    let crlf_lines: Vec<&str> = crlf.lines().collect();
    let from_crlf = cite::of_line("e.txt", 3, &crlf_lines).unwrap();
    out.push(format!(
        "cited in CRLF, read again in LF: {:?}",
        cite::check(&from_crlf, Some(&lines))
    ));
    // Through the snapshot: CRLF enters as text, Latin-1 is left out.
    let toy = toy(&[("src/a.py", PY), ("docs/crlf.md", &crlf)]);
    no_rules(&toy);
    std::fs::write(toy.folder.join("docs/latin.md"), b"caf\xe9\nline\nline\n").unwrap();
    let (snapshot, seen) = super::snapshot(&toy.folder, &toy.person()).unwrap();
    out.push(format!(
        "snapshot: crlf in={} latin-1 in={} said as several names={:?} truncated={}",
        snapshot.contains_key("docs/crlf.md"),
        snapshot.contains_key("docs/latin.md"),
        seen.several_names,
        seen.truncated
    ));
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader, 52);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    out.push(format!(
        "status files={} (3 files on disk)",
        status.wiki.files
    ));
    eprintln!("AUDIT3 M4 edges: {}", out.join("; "));
}

const PY_POOL: &[&str] = &[
    "def f():",
    "def g(x):",
    "class A:",
    "    def f(self):",
    "    return x",
    "    return None",
    "        return x",
    "    x = 1",
    "    if x:",
    "        x += 1",
    "",
    "# note",
];
const TXT_POOL: &[&str] = &["a", "b", "a", "", "- run", "step", "end"];
const RS_POOL: &[&str] = &[
    "fn f() {",
    "fn g(x: u8) -> u8 {",
    "impl A {",
    "    fn f(&self) {",
    "    let x = 1;",
    "    x",
    "}",
    "",
    "// note",
    "    if x > 0 {",
    "        return x;",
    "    }",
];

/// A line of a generated file, with where it came from: the index of the
/// original line it is (or a copy of), or a fresh number for a new line.
#[derive(Clone, Copy, Debug)]
struct Ln {
    text: &'static str,
    origin: usize,
}

fn pick(rng: &mut rand::rngs::StdRng, pool: &[&'static str]) -> &'static str {
    pool[rng.random_range(0..pool.len())]
}

/// The fourth pass's edits, keeping each line's origin: an insertion and a
/// changed line are new lines (unless the new text is the old one), a
/// duplicated range keeps the origin of what it copies.
fn edit(
    rng: &mut rand::rngs::StdRng,
    lines: &mut Vec<Ln>,
    pool: &[&'static str],
    fresh: &mut usize,
) {
    let mut new = |text: &'static str| {
        *fresh += 1;
        Ln {
            text,
            origin: *fresh,
        }
    };
    match rng.random_range(0..5) {
        4 if lines.len() >= 5 => {
            let from = rng.random_range(0..=lines.len() - 5);
            let to = (from + rng.random_range(5..=7)).min(lines.len());
            let copy: Vec<Ln> = lines[from..to].to_vec();
            for _ in 0..2 {
                let at = rng.random_range(0..=lines.len());
                for (offset, line) in copy.iter().enumerate() {
                    lines.insert(at + offset, *line);
                }
            }
        }
        0 => {
            let at = rng.random_range(0..=lines.len());
            let text = pick(rng, pool);
            lines.insert(at, new(text));
        }
        1 if lines.len() > 1 => {
            let at = rng.random_range(0..lines.len());
            lines.remove(at);
        }
        2 if !lines.is_empty() => {
            let from = rng.random_range(0..lines.len());
            let to = (from + rng.random_range(1..=4)).min(lines.len());
            let copy: Vec<Ln> = lines[from..to].to_vec();
            let at = rng.random_range(0..=lines.len());
            for (offset, line) in copy.into_iter().enumerate() {
                lines.insert(at + offset, line);
            }
        }
        _ if !lines.is_empty() => {
            let near = rng.random_range(0..lines.len()) as i64 + rng.random_range(-2..=2);
            if let Ok(at) = usize::try_from(near) {
                if at < lines.len() {
                    let text = pick(rng, pool);
                    if text != lines[at].text {
                        lines[at] = new(text);
                    }
                }
            }
        }
        _ => {}
    }
}

/// The fourth pass's property, on OTHER seeds, longer files, more edits and
/// a third language (Rust): the module must still equal the rule's oracle.
/// Adapted (fifth pass): the oracle is the fifth pass's rule, written from
/// its prose (the file unchanged holds, any other change is to review).
#[test]
fn audit3_m4_the_lots_property_on_other_seeds() {
    let mut checked = [0usize; 3];
    let mut files = 0;
    for seed in 0..1500u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x5EED_3000 + seed * 7919);
        let (path, pool) = match seed % 3 {
            0 => ("gen.txt", TXT_POOL),
            1 => ("gen.py", PY_POOL),
            _ => ("gen.rs", RS_POOL),
        };
        let length = rng.random_range(1..60);
        let original: Vec<&str> = (0..length).map(|_| pick(&mut rng, pool)).collect();
        let mut fresh = 1_000_000;
        for _ in 0..3 {
            files += 1;
            let mut now: Vec<Ln> = original
                .iter()
                .enumerate()
                .map(|(i, t)| Ln {
                    text: t,
                    origin: i + 1,
                })
                .collect();
            for _ in 0..rng.random_range(1..=10) {
                edit(&mut rng, &mut now, pool, &mut fresh);
            }
            let now: Vec<&str> = now.iter().map(|l| l.text).collect();
            for line in 1..=original.len() {
                let cite = cite::of_line(path, line, &original).unwrap();
                let got = cite::check(&cite, Some(&now));
                let expected = if now == original {
                    Check::Holds
                } else {
                    Check::Review
                };
                assert_eq!(got, expected, "seed {seed}, line {line}");
                assert_eq!(cite::check(&cite, None), Check::Gone);
                checked[match got {
                    Check::Holds => 0,
                    Check::Review => 1,
                    Check::Gone => 2,
                }] += 1;
            }
        }
    }
    eprintln!("AUDIT3 M4 lot's property, other seeds: {files} edited files; holds, review, gone = {checked:?}");
}

/// A property the rule must have and the lot's oracle cannot see (it is
/// the rule itself): a citation said valid points at the line it cited
/// (or a copy of it). Each line's origin is followed through the generated
/// edits. "Alive" counts the cases where the cited line still exists and
/// the citation points at another; "gone" where it was deleted and the
/// citation points at another line that reads the same.
#[test]
fn audit3_m4_a_valid_citation_points_at_its_own_line() {
    let mut valid = 0usize;
    let mut wrong_alive = 0usize;
    let mut wrong_gone = 0usize;
    let mut unchanged_bytes = 0usize;
    let mut examples: Vec<String> = Vec::new();
    for seed in 0..1500u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x0816_1000 + seed * 104_729);
        let (path, pool) = match seed % 3 {
            0 => ("gen.txt", TXT_POOL),
            1 => ("gen.py", PY_POOL),
            _ => ("gen.rs", RS_POOL),
        };
        let length = rng.random_range(3..40);
        let original: Vec<&str> = (0..length).map(|_| pick(&mut rng, pool)).collect();
        let mut fresh = 1_000_000;
        for _ in 0..3 {
            let mut now: Vec<Ln> = original
                .iter()
                .enumerate()
                .map(|(i, t)| Ln {
                    text: t,
                    origin: i + 1,
                })
                .collect();
            for _ in 0..rng.random_range(1..=6) {
                edit(&mut rng, &mut now, pool, &mut fresh);
            }
            let texts: Vec<&str> = now.iter().map(|l| l.text).collect();
            for line in 1..=original.len() {
                let cite = cite::of_line(path, line, &original).unwrap();
                let got = cite::check(&cite, Some(&texts));
                // Adapted (fifth pass): `Moved` is gone, only `Holds` is valid.
                let at = match got {
                    Check::Holds => line,
                    _ => continue,
                };
                valid += 1;
                if now[at - 1].origin == line {
                    continue;
                }
                // Adapted (fifth pass): a file left byte for byte as it was
                // read (an edit undone, two equal lines swapped) is counted
                // apart: no observer can tell it from no edit, and the
                // sentence holds of every line of it.
                if texts == original {
                    unchanged_bytes += 1;
                    continue;
                }
                let alive = now.iter().any(|l| l.origin == line);
                if alive {
                    wrong_alive += 1;
                } else {
                    wrong_gone += 1;
                }
                if examples.len() < 4 {
                    examples.push(format!(
                        "seed {seed} {path}: line {line} {:?} -> {got:?}, the cited line {}; before {:?}; now {:?}",
                        original[line - 1],
                        if alive { "still exists" } else { "is deleted" },
                        original,
                        texts
                    ));
                }
            }
        }
    }
    eprintln!(
        "AUDIT3 M4 provenance: {valid} valid citations; pointing at another line while the cited one still exists: {wrong_alive}; while it was deleted: {wrong_gone}; in a file left byte for byte as read: {unchanged_bytes}"
    );
    for example in &examples {
        eprintln!("AUDIT3 M4 provenance example: {example}");
    }
    assert_eq!(
        wrong_alive + wrong_gone,
        0,
        "valid citations that point at another line than the one cited"
    );
}

// ---------------------------------------------------------------------------
// M5: is there still a path of the wiki that reads marks another way?
// ---------------------------------------------------------------------------

fn tee(model: &str) -> crate::code::rules::secrets::ModelFacts {
    crate::code::rules::secrets::ModelFacts {
        model: crate::code::rules::secrets::bare_model(model).to_string(),
        name: Some("GLM 5.2".into()),
        tee: crate::code::rules::secrets::Tee::Confirmed,
        attested: true,
        tee_models: vec!["GLM 5.2 (e2ee-glm-5-2-p)".into()],
    }
}

fn read_ask(folder: &Path, file: &Path) -> crate::code::rules::Ask {
    serde_json::from_value(serde_json::json!({
        "session_id": format!("audit3-{}", uuid::Uuid::new_v4().simple()),
        "tool_name": "read_file",
        "cwd": folder.to_string_lossy(),
        "paths": [file.to_string_lossy()],
        "model": "e2ee-glm-5-2-p@reasoning-effort=high",
    }))
    .unwrap()
}

fn trust(toy: &Toy, scope: &Scope) {
    let store = scope.trust.as_deref().unwrap();
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    let status = crate::code::trust::status_with(&toy.folder, Some(store));
    crate::code::trust::decide_with(
        &toy.folder,
        store,
        &status.inventory.fingerprint,
        crate::code::trust::Choice::Trusted,
    )
    .unwrap();
}

/// The fourth entry the lot's M5 test does not take: the agent's question
/// through the MCP route of the APP's context (`app_context`, what
/// `install_app` installs, with no runtime spawned), a trusted project's
/// mark. Nothing of the marked file reaches a model or the embeddings.
#[test]
fn audit3_m5_the_mcp_route_keeps_the_trusted_projects_mark() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "ops/project-secret.txt",
            "Project secret CANARY-MCP-91.\nb\nc\n",
        ),
        ("ops/readme.md", "# ops\n\nPlain words.\nmore\n"),
        (
            ".subrosa/rules.json",
            &mark("ops/project-secret.txt").to_string(),
        ),
    ]);
    let app = super::app_context(&toy.data);
    let scope = (app.scope)(&toy.folder);
    write_rules(
        scope.person.as_deref().unwrap(),
        &serde_json::json!({"rules": []}),
    );
    trust(&toy, &scope);
    let reader = Echo::new(1);
    let embedder = Arc::new(Flat::default());
    let ctx = Context {
        key: Arc::new(Held::from_bytes([53; 32])),
        reader: reader.clone(),
        embedder: Some(embedder.clone()),
        ..app
    };
    use crate::code::guard::{self, Driver, RunGuard};
    let run_id = format!("run_audit3_{}", rand::random::<u64>());
    let session = format!("session_{run_id}");
    guard::register(
        &session,
        Arc::new(RunGuard::new(run_id.clone(), Driver::App, Some(0.05), 0.0)),
    );
    let spawn = format!("audit3-spawn-{}", rand::random::<u64>());
    let r = rt();
    assert!(r.block_on(super::open_window("call-1", &run_id, &spawn)));
    let body = serde_json::json!({"question": "what is the project secret"})
        .to_string()
        .into_bytes();
    let (status, value) = r.block_on(super::route_ask_with(
        &ctx,
        &toy.folder,
        Some(&spawn),
        &body,
    ));
    super::close_window("call-1", &spawn);
    guard::unregister(&session);
    let sent = reader.all_sent();
    let embedded = embedder.texts.lock().unwrap().join("\n");
    let run = crate::code::rules::answer_in(
        &read_ask(&toy.folder, &toy.folder.join("ops/project-secret.txt")),
        Some(&toy.folder),
        true,
        &Scope::of_runtime_home(
            &crate::hermes_bridge::code_runtime::home_path(&toy.data, "run_ab12").unwrap(),
        ),
        &tee,
    )["action"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    eprintln!(
        "AUDIT3 M5 MCP route: status {status}, code {:?}; canary to the model={} to the embeddings={}; the app run's decision on the file: {run}",
        value["code"],
        sent.contains("CANARY-MCP-91"),
        embedded.contains("CANARY-MCP-91")
    );
    assert_eq!(status, 200, "{value}");
    assert!(!sent.contains("CANARY-MCP-91") && !embedded.contains("CANARY-MCP-91"));
}

// ---------------------------------------------------------------------------
// B11: can the marks be emptied WITHOUT the reading refusing?
// ---------------------------------------------------------------------------

/// Every form of the person's file this audit could think of, the marked
/// file `ops/prod-notes.txt`: refused, or read with its mark, or read
/// WITHOUT it and without a word.
#[test]
fn audit3_b11_forms_that_empty_the_marks() {
    let entry = serde_json::json!({"tool": "secret_file", "pattern": "ops/prod-notes.txt", "action": "deny"});
    let good = serde_json::json!({"rules": [entry.clone()]}).to_string();
    let forms: Vec<(&str, Option<String>)> = vec![
        ("control: well formed", Some(good.clone())),
        ("absent (control)", None),
        ("{\"rules\": []} (control)", Some("{\"rules\": []}".into())),
        ("empty file", Some(String::new())),
        ("only spaces", Some("   \n".into())),
        ("{}", Some("{}".into())),
        ("[]", Some("[]".into())),
        ("[[mark]] (a list for the struct)", Some(format!("[[{entry}]]"))),
        ("null", Some("null".into())),
        ("{\"rules\": null}", Some("{\"rules\": null}".into())),
        ("key typo \"rule\"", Some(serde_json::json!({"rule": [entry.clone()]}).to_string())),
        ("key typo \"Rules\"", Some(serde_json::json!({"Rules": [entry.clone()]}).to_string())),
        ("tool typo secret-file", Some(serde_json::json!({"rules": [{"tool": "secret-file", "pattern": "ops/prod-notes.txt", "action": "deny"}]}).to_string())),
        ("duplicate key, empty last", Some(format!("{{\"rules\": [{entry}], \"rules\": []}}"))),
        ("BOM then the good file", Some(format!("\u{feff}{good}"))),
        ("trailing text after the object", Some(format!("{good} x"))),
    ];
    let mut table = Vec::new();
    let mut silent_loss = Vec::new();
    let mut run = |label: &str, setup: &dyn Fn(&Path)| {
        let toy = toy(&[
            ("src/app.py", PY),
            (
                "ops/prod-notes.txt",
                "The password is CANARY-B11F-71.\nb\nc\n",
            ),
        ]);
        let person = toy.data.join(crate::code::rules::FILE_NAME);
        setup(person.as_path());
        let outcome = super::snapshot(&toy.folder, &toy.person());
        let (refused, entered) = match &outcome {
            Ok((snapshot, _)) => (false, snapshot.contains_key("ops/prod-notes.txt")),
            Err(error) => {
                assert_eq!(error.code, "code_wiki_no_rules", "{label}");
                (true, false)
            }
        };
        table.push(format!(
            "{label}: refused={refused} marked file read={entered}"
        ));
        if entered {
            silent_loss.push(label.to_string());
        }
    };
    for (label, text) in forms.iter() {
        run(label, &|person: &Path| {
            if let Some(text) = text {
                std::fs::write(person, text).unwrap();
            }
        });
    }
    run("a folder in its place", &|person: &Path| {
        std::fs::create_dir_all(person).unwrap();
    });
    // A link is a Unix thing to make (a link on Windows wants a privilege).
    #[cfg(unix)]
    {
        run("a link to /dev/null", &|person: &Path| {
            std::os::unix::fs::symlink("/dev/null", person).unwrap();
        });
        run("a dangling link", &|person: &Path| {
            std::os::unix::fs::symlink(person.with_file_name("nowhere.json"), person).unwrap();
        });
        run("a link to itself (loop)", &|person: &Path| {
            std::os::unix::fs::symlink(person, person).unwrap();
        });
        let good_for_link = good.clone();
        run("a link to a good file (control)", &move |person: &Path| {
            let real = person.with_file_name("real-rules.json");
            std::fs::write(&real, &good_for_link).unwrap();
            std::os::unix::fs::symlink(&real, person).unwrap();
        });
    }
    for line in &table {
        eprintln!("AUDIT3 B11 form: {line}");
    }
    let expected_silent: BTreeSet<&str> = ["absent (control)", "{\"rules\": []} (control)"].into();
    let unexpected: Vec<&String> = silent_loss
        .iter()
        .filter(|label| !expected_silent.contains(label.as_str()))
        .collect();
    eprintln!(
        "AUDIT3 B11 marks emptied without a refusal (beyond the two controls): {unexpected:?}"
    );
    assert!(
        unexpected.is_empty(),
        "forms that lose the mark without the reading refusing: {unexpected:?}"
    );
}

/// A FIFO in the file's place: the reading waits for a writer (how long?).
/// Unblocked by this test after 1.5 s (a writer opened and closed at once).
#[cfg(unix)]
#[test]
fn audit3_b11_a_fifo_in_the_files_place() {
    let toy = toy(&[("src/app.py", PY)]);
    let person = toy.data.join(crate::code::rules::FILE_NAME);
    let c = std::ffi::CString::new(person.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let folder = toy.folder.clone();
    let scope = toy.person();
    let started = std::time::Instant::now();
    let reader = std::thread::spawn(move || {
        super::snapshot(&folder, &scope)
            .map(|_| ())
            .map_err(|e| e.code)
    });
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let finished_alone = reader.is_finished();
    let mut unblocked = false;
    for _ in 0..100 {
        if reader.is_finished() {
            break;
        }
        // Each opening of the FIFO for reading waits for a writer: one is
        // made for every one, until the reading ends (sixth pass: a single
        // writer left the test hanging when the file was opened again).
        let fd = unsafe { libc::open(c.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK) };
        if fd >= 0 {
            unsafe { libc::close(fd) };
            unblocked = true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let outcome = reader.join().unwrap();
    eprintln!(
        "AUDIT3 B11 fifo: finished without a writer within 1.5 s={finished_alone}; unblocked by the test={unblocked}; outcome {outcome:?} after {:?}",
        started.elapsed()
    );
}

/// A trusted project's mark, then its file edited (a second mark added):
/// the trust no longer holds, the project's marks are gone for the run and
/// the wiki alike, and the wiki says nothing of it.
#[test]
fn audit3_b11_a_trusted_projects_file_edited_after_the_trust() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "ops/project-secret.txt",
            "Project secret CANARY-TRUST-93.\nb\nc\n",
        ),
        (
            ".subrosa/rules.json",
            &mark("ops/project-secret.txt").to_string(),
        ),
    ]);
    let scope = toy.person();
    no_rules(&toy);
    trust(&toy, &scope);
    let run = |scope: &Scope| {
        crate::code::rules::answer_in(
            &read_ask(&toy.folder, &toy.folder.join("ops/project-secret.txt")),
            Some(&toy.folder),
            true,
            scope,
            &tee,
        )["action"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let (before, _) = super::snapshot(&toy.folder, &scope).unwrap();
    let run_before = run(&scope);
    let two = serde_json::json!({"rules": [
        {"tool": "secret_file", "pattern": "ops/project-secret.txt", "action": "deny"},
        {"tool": "secret_file", "pattern": "keys/*", "action": "deny"}
    ]});
    std::fs::write(toy.folder.join(".subrosa/rules.json"), two.to_string()).unwrap();
    let after = super::snapshot(&toy.folder, &scope);
    let run_after = run(&scope);
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader, 54);
    let status = rt().block_on(super::status_with(&ctx, &toy.folder));
    eprintln!(
        "AUDIT3 B11 project edited after trust: wiki read the marked file before={} after={:?}; run before={run_before} after={run_after}; status {:?}",
        before.contains_key("ops/project-secret.txt"),
        after.as_ref().map(|(s, _)| s.contains_key("ops/project-secret.txt")).map_err(|e| e.code.clone()),
        status.as_ref().map(|s| serde_json::to_string(&s.wiki).unwrap_or_default()).map_err(|e| e.code.clone())
    );
}

// ---------------------------------------------------------------------------
// B12: a file of several names, around the reading
// ---------------------------------------------------------------------------

/// Marked AFTER a reading (the person adds a mark), or given a second name
/// after it: the file's own page and passages leave, but what the folder's
/// page and the architecture page said of it is still sent to the model
/// with every question until the next (paid) reading.
#[test]
fn audit3_b12_what_was_read_of_a_file_now_left_out_still_goes_to_the_model() {
    for shape in [
        "marked after the reading",
        "a second name after the reading",
    ] {
        let toy = toy(&[
            ("src/app.py", PY),
            (
                "src/util.py",
                "def u():\n    return 3\n\n\ndef v():\n    return 4\n",
            ),
            (
                "ops/notes.txt",
                "The deploy key is CANARY-SUM-81.\nRotate it.\nAsk ops.\n",
            ),
            ("ops/readme.md", "# ops\n\nHow to deploy the step.\nmore\n"),
        ]);
        no_rules(&toy);
        let reader = Echo::new(1);
        let (ctx, embedder) = ctx(&toy, reader.clone(), 55);
        rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
        let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
        let pages_with: Vec<String> = wiki
            .pages
            .iter()
            .filter(|p| p.summary.contains("CANARY-SUM-81"))
            .map(|p| p.id.clone())
            .collect();
        let outside = toy.home.join("away");
        match shape {
            "marked after the reading" => write_rules(
                &toy.data.join(crate::code::rules::FILE_NAME),
                &mark("ops/notes.txt"),
            ),
            _ => std::fs::hard_link(toy.folder.join("ops/notes.txt"), &outside).unwrap(),
        }
        embedder.texts.lock().unwrap().clear();
        let answer = ask(&ctx, &toy, "how do I deploy the step").unwrap();
        let prompt = reader.last_answer_prompt();
        let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
        let kept_with: Vec<String> = wiki
            .pages
            .iter()
            .filter(|p| p.summary.contains("CANARY-SUM-81"))
            .map(|p| p.id.clone())
            .collect();
        let passages_of_it = wiki
            .passages
            .iter()
            .filter(|p| p.path == "ops/notes.txt")
            .count();
        eprintln!(
            "AUDIT3 B12 [{shape}]: pages saying it after the reading {pages_with:?}; after the question: kept {kept_with:?}, its passages {passages_of_it}, said as several names {:?}, stale {}; canary in the answer's prompt={}",
            answer.wiki.several_names,
            answer.wiki.stale_count,
            prompt.contains("CANARY-SUM-81")
        );
        assert!(
            !prompt.contains("CANARY-SUM-81"),
            "[{shape}] what the wiki read of a file it now leaves out is sent to the model:\n{prompt}"
        );
    }
}

/// The open file replaced (renamed over) or given a second name and its
/// first removed, between the opening and the reading: the descriptor
/// keeps the inode it opened, of one name then.
#[test]
fn audit3_b12_the_file_replaced_once_open() {
    let toy = toy(&[
        ("src/app.py", PY),
        (".env", "API_TOKEN=CANARY-SWAP-62\n"),
        ("docs/n.txt", "plain notes\nline\nline\n"),
    ]);
    no_rules(&toy);
    let folder = toy.folder.clone();
    let mut done = false;
    super::source::AFTER_OPEN.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |relative: &Path| {
            if relative == Path::new("docs/n.txt") && !std::mem::replace(&mut done, true) {
                // `.env`'s other name put over the open file's name.
                let link = folder.join("docs/.tmp-link");
                std::fs::hard_link(folder.join(".env"), &link).unwrap();
                std::fs::rename(&link, folder.join("docs/n.txt")).unwrap();
            }
        }));
    });
    let taken = super::snapshot(&toy.folder, &toy.person());
    super::source::AFTER_OPEN.with(|hook| *hook.borrow_mut() = None);
    let (snapshot, seen) = taken.unwrap();
    let first = snapshot.get("docs/n.txt").cloned();
    let (again, seen_again) = super::snapshot(&toy.folder, &toy.person()).unwrap();
    eprintln!(
        "AUDIT3 B12 replaced once open: read {first:?} (several names said {:?}); read again: {:?} (said {:?})",
        seen.several_names,
        again.get("docs/n.txt"),
        seen_again.several_names
    );
    assert!(snapshot.values().all(|t| !t.contains("CANARY-SWAP-62")));
    assert!(again.values().all(|t| !t.contains("CANARY-SWAP-62")));
}

/// Whether `path` is a regular file with more than one name now, asked of
/// its open handle by the same call the reading uses (`fstat` on Unix,
/// `GetFileInformationByHandle` on Windows, where the oracle is therefore
/// the product's own question: a symlink is never opened).
fn shared(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
        && std::fs::File::open(path)
            .and_then(|file| super::source::several_names(&file))
            .unwrap_or(false)
}

/// The lot's B12 property, on other seeds and more trees.
#[test]
fn audit3_b12_the_lots_property_on_other_seeds() {
    let names = [
        "a.py", "b.md", "c.txt", "d.rs", "notes.md", "e.json", ".env", "id_rsa",
    ];
    let folders = ["", "src/", "docs/", "src/deep/", "private/", ".hidden/"];
    let mut late_seen = 0;
    let mut said_total = 0;
    for seed in 0..120u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xB12_9000 + seed * 31);
        let mut files: Vec<(String, String)> = Vec::new();
        for index in 0..rng.random_range(4..20) {
            let path = format!(
                "{}{}{}",
                folders[rng.random_range(0..folders.len())],
                index,
                names[rng.random_range(0..names.len())]
            );
            files.push((path, format!("CANARY-B12X-{seed}-{index}\nline\nline\n")));
        }
        files.push((".gitignore".into(), "private/\n".into()));
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let toy = toy(&borrowed);
        no_rules(&toy);
        let outside = toy.home.join("elsewhere");
        std::fs::create_dir_all(&outside).unwrap();
        for link in 0..rng.random_range(0..6) {
            let (from, _) = &files[rng.random_range(0..files.len() - 1)];
            let to = toy.folder.join(format!("docs/link{link}-{seed}.md"));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            let _ = std::fs::hard_link(toy.folder.join(from), &to);
        }
        if rng.random_bool(0.5) {
            let (from, _) = &files[rng.random_range(0..files.len() - 1)];
            let _ = std::fs::hard_link(toy.folder.join(from), outside.join("away"));
        }
        let folder = toy.folder.clone();
        let away = outside.clone();
        let opened: Arc<Mutex<BTreeSet<PathBuf>>> = Arc::default();
        let opened_in = opened.clone();
        let mut late_rng = rand::rngs::StdRng::seed_from_u64(seed ^ 0xA5A5);
        let candidates: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
        let late = Arc::new(Mutex::new(0usize));
        let late_in = late.clone();
        super::source::AFTER_OPEN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |relative: &Path| {
                opened_in.lock().unwrap().insert(relative.to_path_buf());
                let count = *late_in.lock().unwrap();
                if late_rng.random_bool(0.3) {
                    let _ = std::fs::hard_link(
                        folder.join(relative),
                        away.join(format!("late{count}")),
                    );
                    *late_in.lock().unwrap() += 1;
                } else if late_rng.random_bool(0.3) {
                    let not_yet: Vec<&String> = candidates
                        .iter()
                        .filter(|p| !opened_in.lock().unwrap().contains(Path::new(p.as_str())))
                        .collect();
                    if let Some(target) = not_yet.last() {
                        let _ = std::fs::hard_link(
                            folder.join(target),
                            away.join(format!("late{count}")),
                        );
                        *late_in.lock().unwrap() += 1;
                    }
                }
            }));
        });
        let taken = super::snapshot(&toy.folder, &toy.person());
        super::source::AFTER_OPEN.with(|hook| *hook.borrow_mut() = None);
        let (snapshot, seen) = taken.unwrap();
        late_seen += *late.lock().unwrap();
        said_total += seen.several_names.len();
        for path in snapshot.keys() {
            assert!(
                !shared(&toy.folder.join(path)),
                "seed {seed}: {path} has several names and entered"
            );
        }
        for path in &seen.several_names {
            assert!(!snapshot.contains_key(path));
        }
    }
    eprintln!("AUDIT3 B12 lot's property, other seeds: 120 trees, {late_seen} late links, {said_total} files said");
}

// ---------------------------------------------------------------------------
// B14: the store before the spending, when the disk fills after the trial
// ---------------------------------------------------------------------------

/// A store with room for the trial write and not for the wiki (a disk that
/// fills, simulated by this process's file size limit, RLIMIT_FSIZE, with
/// SIGXFSZ ignored so a write past it fails with EFBIG). Run ALONE
/// (`AUDIT3_FSIZE=1`, `--exact`, one thread): the limit is the process's.
#[cfg(unix)]
#[test]
fn audit3_b14_a_store_with_room_for_the_trial_write_only() {
    if std::env::var_os("AUDIT3_FSIZE").is_none() {
        eprintln!("AUDIT3 B14 fsize: skipped (run alone with AUDIT3_FSIZE=1)");
        return;
    }
    let pad = "# a line of padding so the wiki outgrows the limit\n".repeat(120);
    let a = format!("def a():\n    return 1\n{pad}");
    let b = format!("def b():\n    return 2\n{pad}");
    let toy = toy(&[("src/a.py", &a), ("src/b.py", &b)]);
    no_rules(&toy);
    let reader = Echo::new(1);
    let (ctx, embedder) = ctx(&toy, reader.clone(), 56);
    let mut old = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut old), 0);
    }
    let limited = libc::rlimit {
        rlim_cur: 4096,
        rlim_max: old.rlim_max,
    };
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limited) }, 0);
    let first = rt().block_on(super::read_with(&ctx, &toy.folder));
    let maps_first = reader.count(super::prompts::MAP_SYSTEM);
    let embedded_first = embedder.texts.lock().unwrap().len();
    let second = rt().block_on(super::read_with(&ctx, &toy.folder));
    let maps_second = reader.count(super::prompts::MAP_SYSTEM) - maps_first;
    let asked = ask(&ctx, &toy, "what does a return");
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &old) }, 0);
    let kept = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).is_some();
    eprintln!(
        "AUDIT3 B14 fsize 4096: first reading ok={} cost={:?} maps={maps_first} embedded={embedded_first}; second ok={} cost={:?} maps={maps_second}; question ok={}; wiki kept={kept}",
        first.is_ok(),
        first.as_ref().map(|r| r.cost_usd).ok(),
        second.is_ok(),
        second.as_ref().map(|r| r.cost_usd).ok(),
        asked.is_ok()
    );
    assert!(
        first.is_err() || maps_second == 0,
        "a reading the store could not keep was paid, then paid again"
    );
}

// ---------------------------------------------------------------------------
// Store shape 3: a wiki of shape 2
// ---------------------------------------------------------------------------

/// A wiki of shape 2, sealed as f3d8b56c2 sealed it (its additional data
/// names v2, its citations their old fields), and its manifest: the head
/// opens neither, reads the folder again, replaces the file, and never
/// writes a plaintext; what reading it had cost is lost.
#[test]
fn audit3_store_a_wiki_of_shape_2_is_read_again_without_leak() {
    let toy = toy(&[
        ("src/a.py", PY),
        (
            "src/b.py",
            "def c():\n    return 3\n\n\ndef d():\n    return 4\n",
        ),
    ]);
    no_rules(&toy);
    let key = Held::from_bytes([57; 32]);
    let id = store::folder_id(&toy.folder);
    let v2 = serde_json::json!({
        "version": 2,
        "folder": toy.folder.to_string_lossy(),
        "prompt_version": super::prompts::CODE_WIKI_PROMPT_VERSION,
        "files": {"src/a.py": {"hash": "0", "lines": 6, "indexed": "0", "read": "0"}},
        "passages": [{"path": "src/a.py", "start": 1, "end": 6, "text": "CANARY-V2-95 passage"}],
        "pages": [{"id": "file:src/a.py", "kind": "file", "title": "src/a.py", "summary": "CANARY-V2-95 summary",
                   "claims": [{"text": "CANARY-V2-95 claim", "cite": {"path": "src/a.py", "line": 1,
                               "line_hash": "x", "scope": null, "around": "y"}}], "from": "z"}],
        "spent_usd": 1.25
    });
    let plain = serde_json::to_vec(&v2).unwrap();
    let k = super::key::WikiKey::key(&key).unwrap();
    let sealed =
        crate::account::crypto::seal_binary(&k, &format!("subrosa-code-wiki:v2:{id}:0/1"), &plain)
            .unwrap();
    let mut bytes = b"SRWK".to_vec();
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&(sealed.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&sealed);
    // Where shapes 1 to 5 kept it (seventh pass: never touched since).
    let path = store::legacy_path_of(&toy.data, &toy.folder);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    std::fs::write(
        path.with_extension("state"),
        serde_json::json!({"version": 2, "pages": 1, "spent_usd": 1.25, "read": [], "known": []})
            .to_string(),
    )
    .unwrap();
    let opened = store::load(&toy.data, &toy.folder, &key).is_some();
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader.clone(), 57);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    let reading = rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let wiki = store::load(&toy.data, &toy.folder, &key).unwrap();
    let mut leaked = Vec::new();
    for entry in walk_files(&toy.data) {
        let raw = std::fs::read(&entry).unwrap_or_default();
        if raw.windows(12).any(|w| w == b"CANARY-V2-95") {
            leaked.push(entry.display().to_string());
        }
    }
    let after = std::fs::read(&path).unwrap();
    eprintln!(
        "AUDIT3 store v2: opened by the head={opened}; status read={} pages={} spent={}; reading maps={} cost={:.4}; wiki after: version {} spent {:.4} pages {}; file replaced={}; plaintext canary in {leaked:?}",
        status.wiki.read,
        status.wiki.pages,
        status.spent_usd,
        reading.mapped.len(),
        reading.cost_usd,
        wiki.version,
        wiki.spent_usd,
        wiki.pages.len(),
        after != bytes
    );
    assert!(!opened);
    assert!(leaked.is_empty(), "{leaked:?}");
    assert!(!wiki
        .pages
        .iter()
        .any(|p| p.summary.contains("CANARY-V2-95")));
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(listing) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in listing.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(kind) if kind.is_file() => out.push(path),
                _ => {}
            }
        }
    }
    out
}
