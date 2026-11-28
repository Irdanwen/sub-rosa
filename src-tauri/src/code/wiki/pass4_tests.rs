//! The code wiki's fourth pass (lot C8.3, ADR-0144 addendum): the cases
//! of the second counter-review replaced by rules, each held by a property
//! over generated inputs, the audit's cases entered as examples.
//!
//! - M4: a citation is valid only where its whole window is intact.
//! - M5: one function says the effective marks, for the run, the CLI's
//!   wiki and the dock.
//! - B11: a rules file that cannot be read stops the reading.
//! - B12, B13, B15, B16: a file of more than one name never enters.
//! - B14: the store before the spending.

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
use crate::code::structure::{lang::Lang, symbols};

/// A reader whose map pass cites `cite_line`, keeping every call.
struct Scripted {
    cite_line: usize,
    calls: Mutex<Vec<(String, String)>>,
}

impl Scripted {
    fn new(cite_line: usize) -> Arc<Self> {
        Arc::new(Self {
            cite_line,
            calls: Mutex::new(Vec::new()),
        })
    }
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
    fn sent(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(s, u)| format!("{s}\n{u}"))
            .collect()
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
}

impl Reader for Scripted {
    fn model(&self) -> String {
        "fake-tee".into()
    }
    fn complete<'a>(&'a self, system: &'a str, user: &'a str, _max: u32) -> Answered<'a> {
        self.calls
            .lock()
            .unwrap()
            .push((system.to_string(), user.to_string()));
        let content = if system == super::prompts::MAP_SYSTEM {
            format!(
                "SUMMARY: A file.\n- It returns when the step fails [L{}]",
                self.cite_line
            )
        } else if system == super::prompts::ANSWER_SYSTEM {
            "It is there.".to_string()
        } else {
            "SUMMARY: A folder.".to_string()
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

fn ctx(toy: &Toy, reader: Arc<Scripted>, seed: u8) -> (Context, Arc<Flat>) {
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

fn person_ask(
    ctx: &Context,
    toy: &Toy,
) -> Result<super::ask::Answer, crate::domain::types::AppError> {
    rt().block_on(super::ask_with(
        ctx,
        &toy.folder,
        "when does load return when the step fails",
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

const PY: &str = "def a():\n    return 1\n\n\ndef b():\n    return 2\n";

// ---------------------------------------------------------------------------
// M4: a citation is valid only where its whole window is intact
// ---------------------------------------------------------------------------

/// Go: two `return nil, err` in ONE function (the audit's shape).
const LOAD: &str = "package x\n\nfunc load(p string) (*C, error) {\n\tdata, err := read(p)\n\tif err != nil {\n\t\treturn nil, err\n\t}\n\tc, err := parse(data)\n\tif err != nil {\n\t\treturn nil, err\n\t}\n\treturn c, nil\n}\n";

/// The second counter-review's four shapes (M4), each of which f3d8b56c2
/// gave as a valid citation at another line: none is valid now.
#[test]
fn m4_the_audits_shapes_never_give_a_valid_citation() {
    // 1. The context changed around an unchanged line: to review.
    let lines: Vec<&str> = LOAD.lines().collect();
    let cite = cite::of_line("x.go", 6, &lines).unwrap();
    let edited = LOAD.replacen("\tif err != nil {\n", "\tif err != nil && !ok(p) {\n", 1);
    let now: Vec<&str> = edited.lines().collect();
    assert_eq!(now[5], "\t\treturn nil, err", "line 6 is unchanged");
    assert_eq!(cite::check(&cite, Some(&now)), Check::Review);
    // 2. A line repeated in its own function, deleted: to review, never
    // moved to the other.
    let cite = cite::of_line("x.go", 10, &lines).unwrap();
    let deleted = LOAD.replace(
        "\tc, err := parse(data)\n\tif err != nil {\n\t\treturn nil, err\n\t}\n",
        "\tc := parseOrDefault(data)\n",
    );
    let now: Vec<&str> = deleted.lines().collect();
    assert_eq!(cite::check(&cite, Some(&now)), Check::Review);
    // 3. Two identical definitions (Rust `cfg` twins, Python branches): a
    // line changed in one is never moved to the other.
    let rust = "#[cfg(unix)]\nfn base() -> String {\n    let b = String::from(\"/\");\n    b\n}\n\n#[cfg(windows)]\nfn base() -> String {\n    let b = String::from(\"/\");\n    b\n}\n";
    let lines: Vec<&str> = rust.lines().collect();
    let cite = cite::of_line("x.rs", 9, &lines).unwrap();
    let changed = rust.replacen(
        "#[cfg(windows)]\nfn base() -> String {\n    let b = String::from(\"/\");\n",
        "#[cfg(windows)]\nfn base() -> String {\n    let b = String::from(\"C:\\\\\");\n",
        1,
    );
    let now: Vec<&str> = changed.lines().collect();
    assert_eq!(cite::check(&cite, Some(&now)), Check::Review);
    let python = "import sys\n\nif sys.platform == \"win32\":\n    def base():\n        b = \"/\"\n        return b\nelse:\n    def base():\n        b = \"/\"\n        return b\n";
    let lines: Vec<&str> = python.lines().collect();
    let cite = cite::of_line("x.py", 9, &lines).unwrap();
    let needle = "        b = \"/\"";
    let at = python.rfind(needle).unwrap();
    let edited = format!(
        "{}        b = \"C:\"{}",
        &python[..at],
        &python[at + needle.len()..]
    );
    let now: Vec<&str> = edited.lines().collect();
    assert_eq!(cite::check(&cite, Some(&now)), Check::Review);
    // 4. Ambiguous then unique again: never valid while the window is not
    // whole; valid again once it is.
    let text = "def f(x):\n    y = x + 1\n    return y\n";
    let lines: Vec<&str> = text.lines().collect();
    let cite = cite::of_line("f.py", 2, &lines).unwrap();
    let twice = "def f(x):\n    z = 0\n    y = x + 1\n    return y\n    y = x + 1\n    return y\n";
    let during = cite::check(&cite, Some(&twice.lines().collect::<Vec<_>>()));
    assert!(!during.readable(), "{during:?}");
    assert_eq!(cite::check(&cite, Some(&lines)), Check::Holds);
    let lower = "def f(x):\n    z = 0\n    y = x + 1\n    return y\n";
    let lower = cite::check(&cite, Some(&lower.lines().collect::<Vec<_>>()));
    assert_eq!(
        lower,
        Check::Review,
        "a neighbour was inserted: its window changed"
    );
    // Whole window found twice, never at its place: ambiguous.
    let block = "s\nbegin\n- run\nend\ns\n";
    let cite = cite::of_line("b.txt", 3, &block.lines().collect::<Vec<_>>()).unwrap();
    let pasted = format!("intro\n{block}{block}");
    assert_eq!(
        cite::check(&cite, Some(&pasted.lines().collect::<Vec<_>>())),
        Check::Ambiguous
    );
}

/// The audit's real path: a reading cites read's `return nil, err`, the
/// condition above it is edited, and the next question's prompt never
/// gives the sentence at parse's line; the note says it is to review.
#[test]
fn m4_through_the_real_path_an_unchanged_line_is_not_moved() {
    let toy = toy(&[
        ("x.go", LOAD),
        ("y.go", "package x\n\nfunc y() int {\n\treturn 1\n}\n"),
    ]);
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        &serde_json::json!({"rules": []}),
    );
    let reader = Scripted::new(6);
    let (ctx, _) = ctx(&toy, reader.clone(), 41);
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    std::fs::write(
        toy.folder.join("x.go"),
        LOAD.replacen("\tif err != nil {\n", "\tif err != nil && !ok(p) {\n", 1),
    )
    .unwrap();
    let answer = person_ask(&ctx, &toy).unwrap();
    let prompt = reader.last_answer_prompt();
    assert!(
        !prompt.contains("It returns when the step fails [x.go:10]"),
        "{prompt}"
    );
    assert!(
        !prompt.contains("It returns when the step fails [x.go:6]"),
        "{prompt}"
    );
    assert_eq!(answer.wiki.review_claims, 1);
    assert!(
        answer.note.contains("surroundings changed"),
        "{}",
        answer.note
    );
}

/// The window as the rule writes it, computed here from its prose and
/// not from `cite`: the innermost definition (kind, container, name; the
/// first of the smallest span), then the lines from two above to two
/// below, a line past the edge written as such.
struct Oracle<'a> {
    lines: Vec<&'a str>,
    defs: Vec<symbols::Symbol>,
}

impl<'a> Oracle<'a> {
    fn new(path: &str, lines: &[&'a str]) -> Self {
        let lines = lines.to_vec();
        let defs = match Lang::from_path(Path::new(path)) {
            Some(lang) if !matches!(lang, Lang::Json | Lang::Css | Lang::Html) => {
                symbols::definitions(lang, &lines.join("\n"))
            }
            _ => Vec::new(),
        };
        Self { lines, defs }
    }

    fn window(&self, line: usize) -> (Option<String>, Vec<Option<&'a str>>) {
        let mut best: Option<&symbols::Symbol> = None;
        for def in &self.defs {
            if def.start_line <= line
                && line <= def.end_line
                && best.is_none_or(|b| def.end_line - def.start_line < b.end_line - b.start_line)
            {
                best = Some(def);
            }
        }
        let label = best.map(|def| {
            format!(
                "{}:{}:{}",
                def.kind,
                def.container.clone().unwrap_or_default(),
                def.name
            )
        });
        let around = (line as i64 - 2..=line as i64 + 2)
            .map(|at| {
                (at >= 1)
                    .then(|| self.lines.get(at as usize - 1).copied())
                    .flatten()
            })
            .collect();
        (label, around)
    }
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

fn pick<'a>(rng: &mut rand::rngs::StdRng, pool: &[&'a str]) -> &'a str {
    pool[rng.random_range(0..pool.len())]
}

/// One generated edit: an insertion, a deletion, a range duplicated
/// elsewhere (once, or a whole window's worth twice), or a line next to
/// another changed.
fn edit<'a>(rng: &mut rand::rngs::StdRng, lines: &mut Vec<&'a str>, pool: &[&'a str]) {
    match rng.random_range(0..5) {
        4 if lines.len() >= 5 => {
            // A block as long as a window and more, pasted twice.
            let from = rng.random_range(0..=lines.len() - 5);
            let to = (from + rng.random_range(5..=7)).min(lines.len());
            let copy: Vec<&str> = lines[from..to].to_vec();
            for _ in 0..2 {
                let at = rng.random_range(0..=lines.len());
                for (offset, line) in copy.iter().enumerate() {
                    lines.insert(at + offset, *line);
                }
            }
        }
        0 => {
            let at = rng.random_range(0..=lines.len());
            lines.insert(at, pick(rng, pool));
        }
        1 if lines.len() > 1 => {
            let at = rng.random_range(0..lines.len());
            lines.remove(at);
        }
        2 if !lines.is_empty() => {
            let from = rng.random_range(0..lines.len());
            let to = (from + rng.random_range(1..=4)).min(lines.len());
            let copy: Vec<&str> = lines[from..to].to_vec();
            let at = rng.random_range(0..=lines.len());
            for (offset, line) in copy.into_iter().enumerate() {
                lines.insert(at + offset, line);
            }
        }
        _ if !lines.is_empty() => {
            let near = rng.random_range(0..lines.len()) as i64 + rng.random_range(-2..=2);
            if let Ok(at) = usize::try_from(near) {
                if at < lines.len() {
                    lines[at] = pick(rng, pool);
                }
            }
        }
        _ => {}
    }
}

/// THE property of M4: over generated files and generated edits, every
/// citation's check is what the rule says, so a citation said valid
/// always points at a window identical to the one it was made from, and
/// none of "ambiguous", "to review", "gone" is ever valid.
#[test]
fn m4_a_valid_citation_always_points_to_its_whole_window() {
    let mut checked = [0usize; 5];
    for seed in 0..240u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xC83_4000 + seed);
        let (path, pool) = if seed % 3 == 0 {
            ("gen.txt", TXT_POOL)
        } else {
            ("gen.py", PY_POOL)
        };
        let length = rng.random_range(3..24);
        let original: Vec<&str> = (0..length).map(|_| pick(&mut rng, pool)).collect();
        let original_text = original.join("\n");
        let before = Oracle::new(path, &original);
        for _ in 0..3 {
            let mut now = original.clone();
            for _ in 0..rng.random_range(1..=6) {
                edit(&mut rng, &mut now, pool);
            }
            let now_text = now.join("\n");
            let after = Oracle::new(path, &now);
            for line in 1..=original.len() {
                let cite = cite::of_line(path, line, &original).unwrap();
                let got = cite::check(&cite, Some(&now));
                let want_window = before.window(line);
                let found: Vec<usize> = (1..=now.len())
                    .filter(|n| after.window(*n) == want_window)
                    .collect();
                let expected = if found.contains(&line) {
                    Check::Holds
                } else {
                    match found.as_slice() {
                        [one] => Check::Moved(*one),
                        [_, _, ..] => Check::Ambiguous,
                        [] if now.iter().any(|t| t.trim() == original[line - 1].trim()) => {
                            Check::Review
                        }
                        [] => Check::Gone,
                    }
                };
                assert_eq!(
                    got, expected,
                    "seed {seed}, line {line}\nbefore:\n{original_text}\nnow:\n{now_text}"
                );
                if let Check::Holds | Check::Moved(_) = got {
                    let at = if let Check::Moved(n) = got { n } else { line };
                    assert_eq!(after.window(at), want_window, "a valid citation's window");
                }
                assert_eq!(
                    got.readable(),
                    matches!(got, Check::Holds | Check::Moved(_))
                );
                checked[match got {
                    Check::Holds => 0,
                    Check::Moved(_) => 1,
                    Check::Ambiguous => 2,
                    Check::Review => 3,
                    Check::Gone => 4,
                }] += 1;
            }
        }
    }
    // The generator reaches every state, so the property says something
    // about each.
    assert!(checked.iter().all(|count| *count > 20), "{checked:?}");
    eprintln!("M4 property: holds, moved, ambiguous, to review, gone = {checked:?}");
}

// ---------------------------------------------------------------------------
// M5: one function says the effective marks
// ---------------------------------------------------------------------------

fn read_ask(folder: &Path, file: &Path) -> crate::code::rules::Ask {
    serde_json::from_value(serde_json::json!({
        "session_id": format!("pass4-{}", uuid::Uuid::new_v4().simple()),
        "tool_name": "read_file",
        "cwd": folder.to_string_lossy(),
        "paths": [file.to_string_lossy()],
        "model": "e2ee-glm-5-2-p@reasoning-effort=high",
    }))
    .unwrap()
}

/// Trusts the toy's project in the answers of `scope`.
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

/// A trusted project's `secret_file` mark (`.subrosa/rules.json`, `ops/*`)
/// is held by the run, by `subrosa-code wiki` and by the dock, in the CLI's
/// layout and in the app's, without any runtime spawned: the three ask one
/// function with the scope a spawn of their process names. A run's
/// decision speaks of a mark where a secret is read (`ops/.env`: denied
/// "from the project's rules" once trusted, asked before); the wiki leaves
/// out every file it marks (`ops/project-secret.txt`). Before the project
/// is trusted, its file is read by none of the three.
#[test]
fn m5_a_trusted_projects_mark_holds_in_the_run_the_cli_wiki_and_the_dock() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "ops/project-secret.txt",
            "Project secret CANARY-PROJ-72.\nb\nc\n",
        ),
        ("ops/.env", "TOKEN=CANARY-PROJ-73\n"),
        ("notes/plain.txt", "Plain notes.\nb\nc\n"),
        (".subrosa/rules.json", &mark("ops/*").to_string()),
    ]);
    let secret = toy.folder.join("ops/.env");
    // The CLI's run home, and an app run's home, under the same data folder.
    let cli_run =
        Scope::of_runtime_home(&crate::hermes_bridge::headless::code_hermes_home(&toy.data));
    let app_run = Scope::of_runtime_home(
        &crate::hermes_bridge::code_runtime::home_path(&toy.data, "run_ab12").unwrap(),
    );
    let cli_wiki = super::cli_context(
        &toy.data,
        "http://127.0.0.1:9",
        &crate::redacted::Redacted::new("cdm_test_not_a_key".to_string()),
        super::model::WIKI_MODEL,
    );
    let dock = super::app_context(&toy.data);
    let cli_scope = (cli_wiki.scope)(&toy.folder);
    let dock_scope = (dock.scope)(&toy.folder);
    assert_eq!(
        cli_scope, cli_run,
        "the CLI's wiki asks the files its run reads"
    );
    assert_eq!(
        dock_scope, app_run,
        "the dock asks the files an app run reads"
    );
    for scope in [&cli_run, &app_run] {
        write_rules(
            scope.person.as_deref().unwrap(),
            &serde_json::json!({"rules": []}),
        );
    }
    let tee = |model: &str| crate::code::rules::secrets::ModelFacts {
        model: crate::code::rules::secrets::bare_model(model).to_string(),
        name: Some("GLM 5.2".into()),
        tee: crate::code::rules::secrets::Tee::Confirmed,
        attested: true,
        tee_models: vec!["GLM 5.2 (e2ee-glm-5-2-p)".into()],
    };
    let run_reads = |scope: &Scope| {
        crate::code::rules::answer_in(
            &read_ask(&toy.folder, &secret),
            Some(&toy.folder),
            true,
            scope,
            &tee,
        )["action"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let wiki_reads = |scope: &Scope| {
        super::snapshot(&toy.folder, scope)
            .unwrap()
            .0
            .contains_key("ops/project-secret.txt")
    };
    // Not trusted yet: the project's file is read by none of them.
    for (run, wiki) in [(&cli_run, &cli_scope), (&app_run, &dock_scope)] {
        assert_eq!(
            run_reads(run),
            "ask",
            "control: an untrusted project's mark"
        );
        assert!(wiki_reads(wiki), "control: an untrusted project's mark");
    }
    for (run, wiki) in [(&cli_run, &cli_scope), (&app_run, &dock_scope)] {
        trust(&toy, run);
        assert_eq!(run_reads(run), "deny", "the run keeps the project's mark");
        assert!(
            !wiki_reads(wiki),
            "the wiki reads the file the trusted project marks"
        );
        assert!(super::snapshot(&toy.folder, wiki)
            .unwrap()
            .0
            .contains_key("notes/plain.txt"));
    }
}

// ---------------------------------------------------------------------------
// B11: a rules file that cannot be read stops the reading
// ---------------------------------------------------------------------------

/// Every way a rules file cannot be read: the reading, the question and
/// the status are refused with the file (and the line when it is known),
/// nothing is paid, and nothing is read without the marks.
#[test]
fn b11_an_unreadable_rules_file_stops_the_reading() {
    use std::os::unix::fs::PermissionsExt as _;
    for shape in [
        "trailing comma",
        "mode 000",
        "a rule set aside",
        "the project's",
    ] {
        let toy = toy(&[
            ("src/app.py", PY),
            (
                "ops/prod-notes.txt",
                "The password is CANARY-B11-71.\nb\nc\n",
            ),
        ]);
        let person = toy.data.join(crate::code::rules::FILE_NAME);
        let mut locked = None;
        match shape {
            "trailing comma" => std::fs::write(
                &person,
                "{\"rules\": [\n{\"tool\": \"secret_file\", \"pattern\": \"ops/prod-notes.txt\", \"action\": \"deny\"},\n]}",
            )
            .unwrap(),
            "mode 000" => {
                write_rules(&person, &mark("ops/prod-notes.txt"));
                std::fs::set_permissions(&person, std::fs::Permissions::from_mode(0o000)).unwrap();
                locked = Some(person.clone());
            }
            "a rule set aside" => write_rules(
                &person,
                &serde_json::json!({"rules": [
                    {"tool": "secret_file", "pattern": "ops/prod-notes.txt", "action": "deny",
                     "match": ["somewhere/else.txt"]}
                ]}),
            ),
            _ => {
                write_rules(&person, &serde_json::json!({"rules": []}));
                std::fs::create_dir_all(toy.folder.join(".subrosa")).unwrap();
                std::fs::write(toy.folder.join(".subrosa/rules.json"), "{\"rules\": [,]}").unwrap();
                trust(&toy, &toy.person());
            }
        }
        let reader = Scripted::new(1);
        let (ctx, embedder) = ctx(&toy, reader.clone(), 42);
        let read = rt().block_on(super::read_with(&ctx, &toy.folder));
        let asked = person_ask(&ctx, &toy);
        let status = rt().block_on(super::status_with(&ctx, &toy.folder));
        let snapshot = super::snapshot(&toy.folder, &toy.person());
        if let Some(path) = locked {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        for (what, error) in [
            ("read", read.err()),
            ("ask", asked.err()),
            ("status", status.err()),
            ("snapshot", snapshot.err()),
        ] {
            let error = error.unwrap_or_else(|| panic!("[{shape}] {what} went on"));
            assert_eq!(error.code, "code_wiki_no_rules", "[{shape}] {what}");
            let file = if shape == "the project's" {
                toy.folder.join(".subrosa/rules.json")
            } else {
                person.clone()
            };
            assert!(
                error.message.contains(&file.display().to_string()),
                "[{shape}] {what}: {}",
                error.message
            );
            if shape == "trailing comma" {
                assert!(error.message.contains("line 3"), "{}", error.message);
            }
            if shape == "a rule set aside" {
                assert!(error.message.contains("rule 1 of"), "{}", error.message);
            }
        }
        assert_eq!(reader.count(), 0, "[{shape}] a model was asked");
        assert!(embedder.texts.lock().unwrap().is_empty(), "[{shape}]");
    }
}

// ---------------------------------------------------------------------------
// B12, B13, B15, B16: a file of more than one name never enters
// ---------------------------------------------------------------------------

/// Whether `path` has more than one name now.
fn shared(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.nlink() > 1)
}

/// THE property of B12: whatever the generated tree (folders, files, hard
/// links inside it and to a folder outside it, links), and even when a
/// hard link is made between the walk and the reading (to the file being
/// opened, or to one not read yet), no file sharing its inode enters; each
/// one left out is said in the status, unread.
#[test]
fn b12_no_file_of_several_names_ever_enters() {
    let names = ["a.py", "b.md", "c.txt", "d.rs", "notes.md", "e.json"];
    let folders = ["", "src/", "docs/", "src/deep/", "private/"];
    let mut late_seen = 0;
    for seed in 0..40u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xB12_0000 + seed);
        let mut files: Vec<(String, String)> = Vec::new();
        for index in 0..rng.random_range(4..14) {
            let path = format!(
                "{}{}{}",
                folders[rng.random_range(0..folders.len())],
                index,
                names[rng.random_range(0..names.len())]
            );
            files.push((path, format!("CANARY-B12-{seed}-{index}\nline\nline\n")));
        }
        files.push((".gitignore".into(), "private/\n".into()));
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let toy = toy(&borrowed);
        write_rules(
            &toy.data.join(crate::code::rules::FILE_NAME),
            &serde_json::json!({"rules": []}),
        );
        let outside = toy.home.join("elsewhere");
        std::fs::create_dir_all(&outside).unwrap();
        // Hard links made before the walk: inside the folder (a name no
        // list knows, an ignored folder's file, a deep one) and out of it.
        for link in 0..rng.random_range(0..4) {
            let (from, _) = &files[rng.random_range(0..files.len() - 1)];
            let to = toy.folder.join(format!("docs/link{link}-{}.md", seed));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            let _ = std::fs::hard_link(toy.folder.join(from), &to);
        }
        if rng.random_bool(0.5) {
            let (from, _) = &files[rng.random_range(0..files.len() - 1)];
            let _ = std::fs::hard_link(toy.folder.join(from), outside.join("away"));
        }
        if rng.random_bool(0.5) {
            let (from, _) = &files[rng.random_range(0..files.len() - 1)];
            let _ =
                std::os::unix::fs::symlink(toy.folder.join(from), toy.folder.join("docs/sym.md"));
        }
        // Hard links made between the walk and the reading.
        let folder = toy.folder.clone();
        let away = outside.clone();
        let opened: Arc<Mutex<BTreeSet<PathBuf>>> = Arc::default();
        let opened_in = opened.clone();
        let mut late_rng = rand::rngs::StdRng::seed_from_u64(seed);
        let candidates: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
        let late = Arc::new(Mutex::new(0usize));
        let late_in = late.clone();
        super::source::AFTER_OPEN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |relative: &Path| {
                opened_in.lock().unwrap().insert(relative.to_path_buf());
                let count = *late_in.lock().unwrap();
                if late_rng.random_bool(0.3) {
                    // The file being opened, before anything of it is asked.
                    let _ = std::fs::hard_link(
                        folder.join(relative),
                        away.join(format!("late{count}")),
                    );
                    *late_in.lock().unwrap() += 1;
                } else if late_rng.random_bool(0.3) {
                    // A file the walk listed and the reading has not opened.
                    let not_yet: Vec<&String> = candidates
                        .iter()
                        .filter(|p| !opened_in.lock().unwrap().contains(Path::new(p.as_str())))
                        .collect();
                    if let Some(target) = not_yet.first() {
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
        for (path, text) in &snapshot {
            assert!(
                !shared(&toy.folder.join(path)),
                "seed {seed}: {path} has several names and entered"
            );
            assert!(!text.is_empty());
        }
        for path in &seen.several_names {
            assert!(
                shared(&toy.folder.join(path)),
                "seed {seed}: {path} said, but has one name"
            );
            assert!(!snapshot.contains_key(path));
        }
        // Every readable file with several names that the walk lists is
        // said (none is lost in silence).
        let opened = opened.lock().unwrap();
        for relative in opened.iter() {
            let name = super::source::name_of(relative);
            if shared(&toy.folder.join(relative)) {
                assert!(
                    seen.several_names.contains(&name),
                    "seed {seed}: {name} not said"
                );
            }
        }
    }
    assert!(late_seen > 10, "the late links were made: {late_seen}");
}

/// The examples of the audit (M2, B12, B16) through the whole path: the
/// late link to `.env` and to a marked file, a hard link to a gitignored
/// file, two names of an ordinary file. None enters, the status says
/// them, and no model is sent their text.
#[test]
fn b12_the_audits_hard_links_never_enter_and_are_said() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "src/shared.py",
            "def shared():\n    return 7\n\n\ndef other():\n    return 8\n",
        ),
        (".env", "API_TOKEN=CANARY-LATE-61\n"),
        (
            "ops/prod-notes.txt",
            "The password is CANARY-LATE-62.\nb\nc\n",
        ),
        (".gitignore", "private/\n"),
        (
            "private/notes.md",
            "# n\n\nCANARY-IGN-73 deploy password\nmore\n",
        ),
        ("docs/n.txt", "plain notes\nline\nline\n"),
        ("docs/m.txt", "plain notes\nline\nline\n"),
    ]);
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        &mark("ops/prod-notes.txt"),
    );
    let folder = &toy.folder;
    std::fs::hard_link(folder.join("src/shared.py"), folder.join("src/twin.py")).unwrap();
    std::fs::hard_link(
        folder.join("private/notes.md"),
        folder.join("docs/notes.md"),
    )
    .unwrap();
    // Once the walk has listed them, docs/n.txt becomes another name of
    // `.env` and docs/m.txt of the marked file (the agent's background job
    // while the person's reading runs: the audit's B12).
    let folder_in = folder.clone();
    let mut first = true;
    super::source::AFTER_OPEN.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_: &Path| {
            if std::mem::take(&mut first) {
                for (name, secret) in [("docs/n.txt", ".env"), ("docs/m.txt", "ops/prod-notes.txt")]
                {
                    std::fs::remove_file(folder_in.join(name)).unwrap();
                    std::fs::hard_link(folder_in.join(secret), folder_in.join(name)).unwrap();
                }
            }
        }));
    });
    let taken = super::snapshot(folder, &toy.person());
    super::source::AFTER_OPEN.with(|hook| *hook.borrow_mut() = None);
    let (snapshot, seen) = taken.unwrap();
    for out in [
        "src/shared.py",
        "src/twin.py",
        "docs/notes.md",
        ".env",
        "private/notes.md",
    ] {
        assert!(!snapshot.contains_key(out), "{out} entered");
    }
    for text in snapshot.values() {
        assert!(!text.contains("CANARY-LATE-61") && !text.contains("CANARY-LATE-62"));
    }
    for said in ["src/shared.py", "src/twin.py", "docs/notes.md"] {
        assert!(
            seen.several_names.contains(&said.to_string()),
            "{said}: {seen:?}"
        );
    }
    // Through the status, and a reading: the model never sees them.
    let reader = Scripted::new(1);
    let (ctx, embedder) = ctx(&toy, reader.clone(), 43);
    let status = rt().block_on(super::status_with(&ctx, folder)).unwrap();
    assert!(status.wiki.several_names_count >= 3, "{:?}", status.wiki);
    rt().block_on(super::read_with(&ctx, folder)).unwrap();
    let sent: Vec<String> = reader
        .sent()
        .into_iter()
        .chain(embedder.texts.lock().unwrap().iter().cloned())
        .collect();
    assert!(!sent.is_empty());
    for canary in [
        "CANARY-LATE-61",
        "CANARY-LATE-62",
        "CANARY-IGN-73",
        "return 7",
    ] {
        assert!(
            sent.iter().all(|text| !text.contains(canary)),
            "{canary} left"
        );
    }
}

// ---------------------------------------------------------------------------
// B14: the store before the spending
// ---------------------------------------------------------------------------

/// A store that cannot be written (its folder is a file; a folder that
/// refuses writing): the reading and the question are refused with the
/// cause before any model is asked, again and again; once it can be
/// written, the reading goes on, and the trial write leaves nothing.
#[test]
fn b14_a_reading_the_store_cannot_keep_is_never_paid() {
    use std::os::unix::fs::PermissionsExt as _;
    for shape in ["a file in its place", "a folder that refuses writing"] {
        let toy = toy(&[("src/a.py", PY), ("src/b.py", "def c():\n    return 3\n")]);
        write_rules(
            &toy.data.join(crate::code::rules::FILE_NAME),
            &serde_json::json!({"rules": []}),
        );
        let store_dir = toy.data.join(store::DIR_NAME);
        if shape == "a file in its place" {
            std::fs::write(&store_dir, "not a folder").unwrap();
        } else {
            std::fs::create_dir_all(&store_dir).unwrap();
            std::fs::set_permissions(&store_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        }
        let reader = Scripted::new(1);
        let (ctx, embedder) = ctx(&toy, reader.clone(), 44);
        for _ in 0..2 {
            let error = rt()
                .block_on(super::read_with(&ctx, &toy.folder))
                .unwrap_err();
            assert_eq!(error.code, "code_wiki_store_unwritable", "[{shape}]");
            assert!(error.message.contains(store::DIR_NAME), "{}", error.message);
            assert_eq!(
                person_ask(&ctx, &toy).unwrap_err().code,
                "code_wiki_store_unwritable"
            );
        }
        assert_eq!(reader.count(), 0, "[{shape}] paid");
        assert!(embedder.texts.lock().unwrap().is_empty(), "[{shape}] paid");
        if shape == "a file in its place" {
            std::fs::remove_file(&store_dir).unwrap();
        } else {
            std::fs::set_permissions(&store_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
        assert!(reader.count() > 0);
        let left: Vec<String> = std::fs::read_dir(&store_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("probe") || name.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

/// The trial write is the first thing a reading does after the key: the
/// order is the rule, so a mutant that writes after spending is seen even
/// when the store breaks only between two readings.
#[test]
fn b14_the_trial_write_comes_before_any_call() {
    let toy = toy(&[("src/a.py", PY)]);
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        &serde_json::json!({"rules": []}),
    );
    let reader = Scripted::new(1);
    let (ctx, embedder) = ctx(&toy, reader.clone(), 45);
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let calls = reader.count();
    let texts = embedder.texts.lock().unwrap().len();
    // A file changed, then the store taken away.
    std::fs::write(toy.folder.join("src/a.py"), "def a():\n    return 9\n").unwrap();
    let store_dir = toy.data.join(store::DIR_NAME);
    std::fs::remove_dir_all(&store_dir).unwrap();
    std::fs::write(&store_dir, "not a folder").unwrap();
    assert!(rt().block_on(super::read_with(&ctx, &toy.folder)).is_err());
    assert!(person_ask(&ctx, &toy).is_err());
    assert_eq!(reader.count(), calls);
    assert_eq!(embedder.texts.lock().unwrap().len(), texts);
}
