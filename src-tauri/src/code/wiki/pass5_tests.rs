//! The code wiki's fifth pass (lot C8.3, ADR-0144, fifth addendum): rules
//! that guess nothing, each held by a test that was red on 5d45fc68c (the
//! third counter-review's trials) and by a mutant.
//!
//! - M6: a citation is valid only while its file has not changed.
//! - M7: a page is worth no more than its worst source.
//! - M8: the store's trial write has a name of its own and needs no lock.
//! - B17: the rules file is read by one strict shape.
//! - B18: the first save that fails stops the reading; the trial is the
//!   wiki's size.
//! - B19, B21: the project's rules fallen and the files of several names
//!   are said by the status, a reading and an answer's note.
//! - B22: a name made between the two questions of a file's names, and a
//!   file of two names left out unread (a FIFO, whose reading shows).
#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rand::{Rng, SeedableRng};

use super::ask::Options;
use super::cite::{self, Check};
use super::key::{Held, WikiKey};
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::tests::{toy, Toy};
use super::{source, store, Context};
use crate::code::rules::effective::Scope;
use crate::domain::types::AppError;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

type OnMap = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// A reader whose pages say the canaries they were shown, as a model's
/// summary does: a file's page cites `cite_line`, a folder's and the
/// architecture's page repeat the canaries of the pages they were given in
/// their summary and in a fact citing the first source given. Keeps every
/// call; runs `on_map` once, at the first map call.
struct Echo {
    cite_line: usize,
    calls: Mutex<Vec<(String, String)>>,
    on_map: OnMap,
}

impl Echo {
    fn new(cite_line: usize) -> Arc<Self> {
        Arc::new(Self {
            cite_line,
            calls: Mutex::new(Vec::new()),
            on_map: Mutex::new(None),
        })
    }
    fn calls(&self) -> Vec<(String, String)> {
        self.calls.lock().unwrap().clone()
    }
    fn count(&self, system: &str) -> usize {
        self.calls().iter().filter(|(s, _)| s == system).count()
    }
    fn sent_since(&self, from: usize) -> String {
        self.calls()[from..]
            .iter()
            .map(|(s, u)| format!("{s}\n{u}\n"))
            .collect()
    }
}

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

impl Reader for Echo {
    fn model(&self) -> String {
        "fake-tee".into()
    }
    fn complete<'a>(&'a self, system: &'a str, user: &'a str, _max: u32) -> Answered<'a> {
        self.calls
            .lock()
            .unwrap()
            .push((system.to_string(), user.to_string()));
        if system == super::prompts::MAP_SYSTEM {
            if let Some(hook) = self.on_map.lock().unwrap().take() {
                hook();
            }
        }
        let found = canaries(user).join(" ");
        let content = if system == super::prompts::MAP_SYSTEM {
            format!(
                "SUMMARY: A file about {found}.\n- It says {found} [L{}]",
                self.cite_line
            )
        } else if system == super::prompts::ANSWER_SYSTEM {
            "It is there.".to_string()
        } else {
            let first = cite::written(user)
                .into_iter()
                .find(|w| w.path.is_some())
                .map(|w| format!(" [{}:{}]", w.path.unwrap(), w.line))
                .unwrap_or_default();
            format!("SUMMARY: A folder that holds {found}.\n- It holds {found}{first}")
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

/// A key this process holds for a reading, never for `status`: what the
/// app's status sees before its first reading (the manifest's path).
struct NotHeld(Held);

impl WikiKey for NotHeld {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        self.0.key()
    }
    /// A keychain's key, not read yet: its program is known (seventh
    /// pass, M11), and `status` finds its folder by what a save left.
    fn account(&self) -> Option<&'static str> {
        Some("app")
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

fn ask(ctx: &Context, toy: &Toy, question: &str) -> Result<super::ask::Answer, AppError> {
    rt().block_on(super::ask_with(
        ctx,
        &toy.folder,
        question,
        Options { repo_map: false },
        super::Asker::Person,
    ))
}

fn write_rules(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn mark(pattern: &str) -> String {
    serde_json::json!({"rules": [{"tool": "secret_file", "pattern": pattern, "action": "deny"}]})
        .to_string()
}

fn no_rules(toy: &Toy) {
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        "{\"rules\": []}",
    );
}

const PY: &str = "def a():\n    return 1\n\n\ndef b():\n    return 2\n";

// ---------------------------------------------------------------------------
// M6: a citation is valid only while its file has not changed
// ---------------------------------------------------------------------------

/// A line of a generated file and where it came from: the original line it
/// is (or a copy of), or a fresh number for a line written since.
#[derive(Clone, Copy, Debug)]
struct Ln {
    text: &'static str,
    origin: usize,
}

const POOLS: &[(&str, &[&str])] = &[
    ("gen.txt", &["a", "b", "a", "", "- run", "step", "end"]),
    (
        "gen.py",
        &[
            "def f():",
            "def g(x):",
            "class A:",
            "    def f(self):",
            "    return x",
            "    return None",
            "        return x",
            "    x = 1",
            "    if x:",
            "",
            "# note",
        ],
    ),
    (
        "gen.rs",
        &[
            "fn f() {",
            "#[cfg(unix)]",
            "#[cfg(windows)]",
            "    let x = 1;",
            "    x",
            "}",
            "",
            "        return x;",
        ],
    ),
    (
        "gen.go",
        &[
            "\tt, err = step()",
            "\tif err != nil {",
            "\t\treturn nil, err",
            "\t}",
            "func run() {",
            "",
        ],
    ),
];

/// One generated edit, each line keeping its origin: an insertion, a
/// deletion, a range copied elsewhere, a block pasted twice, a line changed
/// (to another text, or to the same: a write that changes nothing), two
/// lines swapped, a block moved.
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
    let pick = |rng: &mut rand::rngs::StdRng| pool[rng.random_range(0..pool.len())];
    match rng.random_range(0..8) {
        0 => {
            let at = rng.random_range(0..=lines.len());
            let text = pick(rng);
            lines.insert(at, new(text));
        }
        1 if lines.len() > 1 => {
            lines.remove(rng.random_range(0..lines.len()));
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
        3 if lines.len() >= 5 => {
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
        4 if !lines.is_empty() => {
            let at = rng.random_range(0..lines.len());
            let text = pick(rng);
            if text != lines[at].text {
                lines[at] = new(text);
            }
        }
        5 if lines.len() >= 2 => {
            let a = rng.random_range(0..lines.len());
            let b = rng.random_range(0..lines.len());
            lines.swap(a, b);
        }
        6 if lines.len() >= 4 => {
            let from = rng.random_range(0..lines.len() - 2);
            let to = (from + rng.random_range(1..=3)).min(lines.len());
            let block: Vec<Ln> = lines.drain(from..to).collect();
            let at = rng.random_range(0..=lines.len());
            for (offset, line) in block.into_iter().enumerate() {
                lines.insert(at + offset, line);
            }
        }
        _ => {}
    }
}

/// THE property of M6, the audit's own (`audit3_m4_a_valid_citation_points_at_its_own_line`)
/// on a seed drawn at each launch and printed (`SUBROSA_WIKI_SEED` replays
/// one): every line's origin is followed through generated edits, and a
/// citation said valid points at the very line it cited. A history that
/// leaves the file byte for byte as it was read (two equal lines swapped, a
/// line deleted and written again) is counted apart: no observer can tell
/// it from no edit, and the sentence holds of every line of it.
#[test]
fn m6_a_valid_citation_points_at_its_own_line() {
    let seed: u64 = std::env::var("SUBROSA_WIKI_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or_else(rand::random);
    eprintln!("M6 provenance: seed {seed} (SUBROSA_WIKI_SEED={seed} replays it)");
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
    let (mut cited, mut valid, mut unchanged_bytes, mut wrong) = (0usize, 0usize, 0usize, 0usize);
    let mut states = [0usize; 3];
    let mut example = None;
    for case in 0..1500 {
        let (path, pool) = POOLS[case % POOLS.len()];
        let length = rng.random_range(1..48);
        let original: Vec<&str> = (0..length)
            .map(|_| pool[rng.random_range(0..pool.len())])
            .collect();
        let read_text = original.join("\n");
        let mut fresh = 1_000_000;
        for _ in 0..3 {
            let mut now: Vec<Ln> = original
                .iter()
                .enumerate()
                .map(|(index, text)| Ln {
                    text,
                    origin: index + 1,
                })
                .collect();
            for _ in 0..rng.random_range(0..=8) {
                edit(&mut rng, &mut now, pool, &mut fresh);
            }
            let now_text = now.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
            // The lines a model is shown (a last empty line is none).
            for line in 1..=read_text.lines().count() {
                let cite = cite::of_text(path, line, &read_text).unwrap();
                let got = cite::check_text(&cite, Some(&now_text));
                cited += 1;
                states[match got {
                    Check::Holds => 0,
                    Check::Review => 1,
                    Check::Gone => 2,
                }] += 1;
                if !got.readable() {
                    continue;
                }
                valid += 1;
                if now.get(line - 1).is_some_and(|at| at.origin == line) {
                    continue;
                }
                if now_text == read_text {
                    unchanged_bytes += 1;
                    continue;
                }
                wrong += 1;
                example.get_or_insert(format!(
                    "case {case} {path} line {line}: {got:?}\nread:\n{read_text}\nnow:\n{now_text}"
                ));
            }
        }
    }
    eprintln!(
        "M6 provenance: seed {seed}, {cited} citations: {valid} valid, {wrong} pointing at another line of a changed file, {unchanged_bytes} in a file left byte for byte as read; holds, to review, gone = {states:?}"
    );
    assert_eq!(wrong, 0, "seed {seed}: {}", example.unwrap_or_default());
    assert!(states[0] > 100 && states[1] > 1000, "{states:?}");
}

/// The fingerprint a citation keeps is the very one the refresh compares
/// (`FileState::hash`): a citation turns to review exactly when its file is
/// read again by the next reading, never later.
#[test]
fn m6_a_citations_fingerprint_is_the_refreshs() {
    let toy = toy(&[
        ("src/a.py", PY),
        (
            "src/b.py",
            "def c():\n    return 3\n\n\ndef d():\n    return 4\n",
        ),
    ]);
    no_rules(&toy);
    let reader = Echo::new(2);
    let (ctx, _) = ctx(&toy, reader, 61);
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    let mut seen = 0;
    for claim in wiki.pages.iter().flat_map(|page| &page.claims) {
        assert_eq!(claim.cite.file, wiki.files[&claim.cite.path].hash);
        seen += 1;
    }
    assert!(seen >= 3, "{seen}");
    // One byte more: the status says it stale, and its sentences are to
    // review, at once.
    std::fs::write(toy.folder.join("src/a.py"), format!("{PY}\n")).unwrap();
    let answer = ask(&ctx, &toy, "what does a return").unwrap();
    assert!(answer.wiki.stale.contains(&"src/a.py".to_string()));
    assert!(answer.wiki.review_claims >= 1, "{:?}", answer.wiki);
}

// ---------------------------------------------------------------------------
// M7: a page is worth no more than its worst source
// ---------------------------------------------------------------------------

fn ops_toy() -> Toy {
    toy(&[
        ("src/app.py", PY),
        (
            "src/util.py",
            "def u():\n    return 3\n\n\ndef v():\n    return 4\n",
        ),
        (
            "ops/notes.txt",
            "The deploy key is CANARY-SUM-85.\nRotate it.\nAsk ops.\n",
        ),
        ("ops/readme.md", "# ops\n\nHow to deploy the step.\nmore\n"),
    ])
}

/// A file read, then taken out of the snapshot in each way one can leave it
/// (marked as a secret, a second name, unreadable, removed): nothing the
/// wiki wrote from it, in clear or in a summary, goes to a model or to the
/// embeddings any more, and the state counts the pages withheld, with or
/// without the key, until a reading writes them again.
#[cfg(unix)]
#[test]
fn m7_a_file_that_left_the_snapshot_leaves_nothing_of_it() {
    for shape in ["marked", "a second name", "unreadable", "removed"] {
        let toy = ops_toy();
        no_rules(&toy);
        let reader = Echo::new(1);
        let (ctx, embedder) = ctx(&toy, reader.clone(), 62);
        // The reading embeds nothing (no embedder then), so the question
        // finds every sentence without a vector: what a withheld page holds
        // would be sent to the embeddings then, were it not withheld.
        let unembedded = Context {
            embedder: None,
            ..ctx_clone(&ctx)
        };
        rt().block_on(super::read_with(&unembedded, &toy.folder))
            .unwrap();
        let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
        let derived_with: Vec<&str> = wiki
            .pages
            .iter()
            .filter(|p| p.kind != store::PageKind::File && p.summary.contains("CANARY-SUM-85"))
            .map(|p| p.id.as_str())
            .collect();
        assert!(
            derived_with.contains(&"module:ops") && derived_with.contains(&"architecture"),
            "control: the folder's and the architecture's pages say it ({derived_with:?})"
        );
        let notes = toy.folder.join("ops/notes.txt");
        match shape {
            "marked" => write_rules(
                &toy.data.join(crate::code::rules::FILE_NAME),
                &mark("ops/notes.txt"),
            ),
            "a second name" => std::fs::hard_link(&notes, toy.home.join("away")).unwrap(),
            "unreadable" => {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o000)).unwrap();
            }
            _ => std::fs::remove_file(&notes).unwrap(),
        }
        // The state, with the key and without it, before any question.
        let status = rt()
            .block_on(super::status_with(&ctx, &toy.folder))
            .unwrap();
        store::remember_owner(&toy.data, "app", &[62; 32]).unwrap();
        let blind = Context {
            key: Arc::new(NotHeld(Held::from_bytes([62; 32]))),
            ..ctx_clone(&ctx)
        };
        let blind_status = rt()
            .block_on(super::status_with(&blind, &toy.folder))
            .unwrap();
        // Without the key the state names no file (seventh pass, B29).
        assert!(blind_status.wiki.standing_unknown, "[{shape}]");
        {
            let (who, state) = ("key", &status.wiki);
            assert!(state.withheld_pages >= 2, "[{shape}, {who}] {state:?}");
            assert!(
                state.stale_count > state.withheld_pages,
                "[{shape}, {who}] stale_count counts the pages withheld: {state:?}"
            );
        }
        let from = reader.calls().len();
        embedder.texts.lock().unwrap().clear();
        let answer = ask(&ctx, &toy, "how do I deploy the step with the key").unwrap();
        let sent = reader.sent_since(from);
        let embedded = embedder.texts.lock().unwrap().join("\n");
        assert!(
            !sent.contains("CANARY-SUM-85"),
            "[{shape}] what the wiki wrote from the file went to the model:\n{sent}"
        );
        assert!(
            !embedded.contains("CANARY-SUM-85"),
            "[{shape}] what the wiki wrote from the file went to the embeddings"
        );
        assert!(
            answer.wiki.withheld_pages >= 2,
            "[{shape}] {:?}",
            answer.wiki
        );
        assert!(
            answer.note.contains("withheld"),
            "[{shape}] {}",
            answer.note
        );
        // The next reading writes them again, without the file.
        rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
        let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
        assert!(
            !wiki
                .pages
                .iter()
                .any(|p| p.summary.contains("CANARY-SUM-85")
                    || p.claims.iter().any(|c| c.text.contains("CANARY-SUM-85"))),
            "[{shape}] a page still says it after the reading"
        );
        let status = rt()
            .block_on(super::status_with(&ctx, &toy.folder))
            .unwrap();
        assert_eq!(status.wiki.withheld_pages, 0, "[{shape}] {:?}", status.wiki);
        if shape == "unreadable" {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

fn ctx_clone(ctx: &Context) -> Context {
    Context {
        data_dir: ctx.data_dir.clone(),
        scope: ctx.scope.clone(),
        key: ctx.key.clone(),
        reader: ctx.reader.clone(),
        embedder: ctx.embedder.clone(),
        on_cost: ctx.on_cost.clone(),
        meter: ctx.meter.clone(),
    }
}

/// A source changed (still in the snapshot): the folder's page and the
/// architecture are to review, given marked so, and counted by
/// `stale_count` with the file, with the key and without it.
#[test]
fn m7_the_pages_written_from_a_changed_file_are_to_review_and_counted() {
    let toy = ops_toy();
    no_rules(&toy);
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader.clone(), 63);
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(
        (
            status.wiki.stale_count,
            status.wiki.review_pages,
            status.wiki.withheld_pages
        ),
        (0, 0, 0)
    );
    std::fs::write(
        toy.folder.join("ops/readme.md"),
        "# ops\n\nHow to deploy the step, now.\nmore\n",
    )
    .unwrap();
    store::remember_owner(&toy.data, "app", &[63; 32]).unwrap();
    let blind = Context {
        key: Arc::new(NotHeld(Held::from_bytes([63; 32]))),
        ..ctx_clone(&ctx)
    };
    // Without the key the state names no file (seventh pass, B29): what
    // changed is not known, and it is said.
    let told = rt()
        .block_on(super::status_with(&blind, &toy.folder))
        .unwrap();
    assert!(
        told.wiki.standing_unknown && told.wiki.review_pages == 0,
        "{:?}",
        told.wiki
    );
    {
        let context = &ctx;
        let status = rt()
            .block_on(super::status_with(context, &toy.folder))
            .unwrap();
        // The file, its folder's page, the architecture.
        assert_eq!(status.wiki.review_pages, 2, "{:?}", status.wiki);
        assert_eq!(status.wiki.stale_count, 3, "{:?}", status.wiki);
    }
    let from = reader.calls().len();
    let answer = ask(&ctx, &toy, "how do I deploy the step").unwrap();
    assert_eq!(answer.wiki.stale_count, 3, "{:?}", answer.wiki);
    assert!(
        reader
            .sent_since(from)
            .contains("(to review: a file it was written from changed since)"),
        "{}",
        reader.sent_since(from)
    );
    assert!(answer.note.contains("marked to review"), "{}", answer.note);
}

// ---------------------------------------------------------------------------
// M8: the trial write has a name of its own
// ---------------------------------------------------------------------------

/// Trials of one folder made together, in threads let go at once, and
/// questions of the person asked together through the real path: none is
/// refused, and nothing of a trial is left.
#[test]
fn m8_trials_made_together_never_meet() {
    let toy = toy(&[("src/a.py", PY), ("src/b.py", PY)]);
    no_rules(&toy);
    for round in 0..40 {
        let gate = Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (data, folder, gate) = (toy.data.clone(), toy.folder.clone(), gate.clone());
                std::thread::spawn(move || {
                    gate.wait();
                    store::probe(&data, &folder)
                })
            })
            .collect();
        for handle in handles {
            let outcome = handle.join().unwrap();
            assert!(outcome.is_ok(), "round {round}: {outcome:?}");
        }
    }
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader, 64);
    let ctx = Arc::new(ctx);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let outcomes: Vec<Result<super::ask::Answer, AppError>> = runtime.block_on(async {
        let mut set = tokio::task::JoinSet::new();
        for i in 0..8 {
            let (ctx, folder) = (ctx.clone(), toy.folder.clone());
            set.spawn(async move {
                super::ask_with(
                    &ctx,
                    &folder,
                    &format!("what does a return {i}"),
                    Options { repo_map: false },
                    super::Asker::Person,
                )
                .await
            });
        }
        let mut out = Vec::new();
        while let Some(done) = set.join_next().await {
            out.push(done.unwrap());
        }
        out
    });
    assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
    let left: Vec<String> = super::tests::store_entries(&toy.data)
        .into_iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("probe") || name.ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

// ---------------------------------------------------------------------------
// B17: the rules file is read by one strict shape
// ---------------------------------------------------------------------------

/// Every form of the person's file: only an absent file and the shape the
/// app writes for no rules (`{"rules": []}`, however spaced) are no rules;
/// any other file that does not follow the shape, a link to nothing
/// included, stops the reading. The run sees the same file as unreadable.
#[cfg(unix)]
#[test]
fn b17_only_the_apps_own_shape_of_no_rules_is_no_rules() {
    let entry = serde_json::json!({"tool": "secret_file", "pattern": "ops/prod-notes.txt", "action": "deny"});
    let good = serde_json::json!({"rules": [entry.clone()]}).to_string();
    let pretty_none = serde_json::to_string_pretty(&serde_json::json!({"rules": []})).unwrap();
    let refused: Vec<(&str, String)> = vec![
        ("empty file", String::new()),
        ("{}", "{}".into()),
        ("[]", "[]".into()),
        ("[[mark]]", format!("[[{entry}]]")),
        ("null", "null".into()),
        ("{\"rules\": null}", "{\"rules\": null}".into()),
        ("\"rule\"", serde_json::json!({"rule": [entry.clone()]}).to_string()),
        ("\"Rules\"", serde_json::json!({"Rules": [entry.clone()]}).to_string()),
        (
            "\"rules\" and one field more",
            serde_json::json!({"rules": [], "Rules": [entry.clone()]}).to_string(),
        ),
        (
            "a rule with one field more",
            serde_json::json!({"rules": [{"tool": "secret_file", "pattern": "ops/prod-notes.txt", "action": "deny", "patern": "x"}]}).to_string(),
        ),
        ("trailing text", format!("{good} x")),
    ];
    let snapshot_of = |setup: &dyn Fn(&Path)| {
        let toy = toy(&[
            ("src/app.py", PY),
            (
                "ops/prod-notes.txt",
                "The password is CANARY-B17-71.\nb\nc\n",
            ),
        ]);
        let person = toy.data.join(crate::code::rules::FILE_NAME);
        setup(&person);
        let run = crate::code::rules::RuleSet::assemble(Some(&person), None);
        let outcome = super::snapshot(&toy.folder, &toy.person())
            .map(|(snapshot, _)| snapshot.contains_key("ops/prod-notes.txt"));
        (
            outcome.map_err(|error| error.code),
            run.set_aside.iter().any(|s| s.whole_file),
        )
    };
    for (label, text) in &refused {
        let (outcome, run_refused) =
            snapshot_of(&|person: &Path| std::fs::write(person, text).unwrap());
        assert_eq!(outcome, Err("code_wiki_no_rules".to_string()), "[{label}]");
        assert!(run_refused, "[{label}] the run reads it as rules");
    }
    let (outcome, run_refused) = snapshot_of(&|person: &Path| {
        std::os::unix::fs::symlink(person.with_file_name("nowhere.json"), person).unwrap();
    });
    assert_eq!(
        outcome,
        Err("code_wiki_no_rules".to_string()),
        "[a link to nothing]"
    );
    assert!(run_refused, "[a link to nothing]");
    // No rules: absent, or the app's shape.
    for (label, text) in [
        ("compact", "{\"rules\": []}".to_string()),
        ("pretty", pretty_none),
    ] {
        let (outcome, run_refused) =
            snapshot_of(&|person: &Path| std::fs::write(person, &text).unwrap());
        assert_eq!(outcome, Ok(true), "[{label}]");
        assert!(!run_refused, "[{label}]");
    }
    let (outcome, _) = snapshot_of(&|_: &Path| {});
    assert_eq!(outcome, Ok(true), "[absent]");
    // The well-formed mark holds.
    let (outcome, _) = snapshot_of(&|person: &Path| std::fs::write(person, &good).unwrap());
    assert_eq!(outcome, Ok(false), "[well formed]");
}

// ---------------------------------------------------------------------------
// B18: the first failed save stops the reading
// ---------------------------------------------------------------------------

/// The store closed after the trial, during the reading (the first map
/// call shuts its folder): the reading stops at the first save, returns the
/// cause, writes no folder's page and no architecture, and counts what it
/// paid; once the store opens again, a reading keeps what it reads.
#[cfg(unix)]
#[test]
fn b18_a_save_that_fails_stops_the_reading() {
    use std::os::unix::fs::PermissionsExt as _;
    let toy = toy(&[
        ("src/a.py", PY),
        (
            "src/b.py",
            "def c():\n    return 3\n\n\ndef d():\n    return 4\n",
        ),
        (
            "src/c.py",
            "def e():\n    return 5\n\n\ndef f():\n    return 6\n",
        ),
    ]);
    no_rules(&toy);
    let reader = Echo::new(1);
    let (mut ctx, embedder) = ctx(&toy, reader.clone(), 65);
    // The key's own folder, where its saves write (seventh pass, M11).
    let store_dir = store::dir_of(&toy.data, &[65; 32]);
    let shut = store_dir.clone();
    let before_maps = Arc::new(Mutex::new(0usize));
    let (seen, texts) = (before_maps.clone(), embedder.clone());
    *reader.on_map.lock().unwrap() = Some(Box::new(move || {
        *seen.lock().unwrap() = texts.texts.lock().unwrap().len();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).unwrap();
    }));
    let charged = Arc::new(Mutex::new(0.0f64));
    let counted = charged.clone();
    ctx.on_cost = Some(Arc::new(move |usd| *counted.lock().unwrap() += usd));
    let outcome = rt().block_on(super::read_with(&ctx, &toy.folder));
    let embedded = embedder.texts.lock().unwrap().len();
    std::fs::set_permissions(&store_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let error = outcome.expect_err("a reading whose save failed went on");
    assert_eq!(error.code, "code_wiki_not_kept", "{}", error.message);
    assert!(error.message.contains(store::DIR_NAME), "{}", error.message);
    assert_eq!(reader.count(super::prompts::MAP_SYSTEM), 3);
    assert_eq!(
        reader.count(super::prompts::REDUCE_SYSTEM)
            + reader.count(super::prompts::ARCHITECTURE_SYSTEM),
        0,
        "pages were written after the failed save"
    );
    assert!(*charged.lock().unwrap() > 0.0, "what was paid is counted");
    // The new pages' sentences were not embedded either.
    assert_eq!(
        embedded,
        *before_maps.lock().unwrap(),
        "embedded after the failed save"
    );
    // The store open again: the reading keeps what it reads.
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    assert!(store::load(&toy.data, &toy.folder, ctx.key.as_ref()).is_some());
}

// ---------------------------------------------------------------------------
// B19, B21: said by the status, a reading and an answer's note
// ---------------------------------------------------------------------------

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

/// A trusted project's rules file edited after the trust: its rules no
/// longer count, as a run computes them, and the status, the reading and
/// the answer's note say so. Never trusted: nothing is said.
#[test]
fn b19_a_trusted_project_changed_since_is_said() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "ops/project-secret.txt",
            "Project secret CANARY-TRUST-94.\nb\nc\n",
        ),
        (".subrosa/rules.json", &mark("ops/project-secret.txt")),
    ]);
    no_rules(&toy);
    let scope = toy.person();
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader, 66);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert!(
        !status.wiki.project_rules_lapsed,
        "never trusted: nothing to say"
    );
    trust(&toy, &scope);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert!(!status.wiki.project_rules_lapsed, "trusted as it is");
    let two = serde_json::json!({"rules": [
        {"tool": "secret_file", "pattern": "ops/project-secret.txt", "action": "deny"},
        {"tool": "secret_file", "pattern": "keys/*", "action": "deny"}
    ]});
    std::fs::write(toy.folder.join(".subrosa/rules.json"), two.to_string()).unwrap();
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert!(status.wiki.project_rules_lapsed, "{:?}", status.wiki);
    let reading = rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    assert!(reading.project_rules_lapsed);
    let answer = ask(&ctx, &toy, "what is the secret").unwrap();
    assert!(answer.wiki.project_rules_lapsed);
    assert!(
        answer.note.contains("rules no longer count"),
        "{}",
        answer.note
    );
}

/// Two names of an ordinary file: left out, and named by the status, the
/// reading's output and the answer's note (which is what the agent reads).
#[test]
fn b21_files_of_several_names_are_said_by_the_reading_and_the_note() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "src/shared.py",
            "def shared():\n    return 7\n\n\ndef other():\n    return 8\n",
        ),
    ]);
    std::fs::hard_link(
        toy.folder.join("src/shared.py"),
        toy.folder.join("src/twin.py"),
    )
    .unwrap();
    no_rules(&toy);
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader, 67);
    let reading = rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let names: BTreeSet<&str> = reading.several_names.iter().map(String::as_str).collect();
    assert_eq!(names, BTreeSet::from(["src/shared.py", "src/twin.py"]));
    assert_eq!(reading.several_names_count, 2);
    let answer = ask(&ctx, &toy, "what does shared return").unwrap();
    assert_eq!(answer.wiki.several_names_count, 2);
    assert!(
        answer.note.contains("more than one name") && answer.note.contains("src/twin.py"),
        "{}",
        answer.note
    );
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(status.wiki.several_names_count, 2);
}

// ---------------------------------------------------------------------------
// B22: between the two questions of a file's names, and unread
// ---------------------------------------------------------------------------

/// A name made after the first question said one and before the file is
/// read: only the second question sees it, and the file is left out.
#[test]
fn b22_a_name_made_between_the_two_questions_is_seen() {
    let toy = toy(&[
        ("src/app.py", PY),
        ("docs/n.txt", "CANARY-B22-41 notes\nline\nline\n"),
    ]);
    no_rules(&toy);
    let (folder, away) = (toy.folder.clone(), toy.home.join("away"));
    let made = Arc::new(Mutex::new(false));
    let made_in = made.clone();
    source::BETWEEN_FSTATS.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |relative: &Path| {
            if relative == Path::new("docs/n.txt") {
                std::fs::hard_link(folder.join(relative), &away).unwrap();
                *made_in.lock().unwrap() = true;
            }
        }));
    });
    let taken = super::snapshot(&toy.folder, &toy.person());
    source::BETWEEN_FSTATS.with(|hook| *hook.borrow_mut() = None);
    let (snapshot, seen) = taken.unwrap();
    assert!(*made.lock().unwrap(), "control: the name was made there");
    assert!(!snapshot.contains_key("docs/n.txt"));
    assert!(snapshot
        .values()
        .all(|text| !text.contains("CANARY-B22-41")));
    assert_eq!(seen.several_names, vec!["docs/n.txt".to_string()]);
}

/// A FIFO and its reading: what the test wrote in it stays there unless the
/// FIFO is read. Read under one name (the control), the bytes are taken;
/// under two, the file is left out and the bytes are still in the pipe:
/// left out without being read.
#[cfg(unix)]
#[test]
fn b22_a_file_of_two_names_is_left_out_unread() {
    use std::os::unix::fs::OpenOptionsExt as _;
    for names in [1, 2] {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.txt");
        let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: a path this test made, a mode.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        if names == 2 {
            std::fs::hard_link(&fifo, dir.path().join("twin.txt")).unwrap();
        }
        // The test's own end: a reader that watches, a writer that fills.
        let watcher = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        let mut writer = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        std::io::Write::write_all(&mut writer, b"CANARY-FIFO-22").unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        // No writer left: a reading ends where the bytes do.
        drop(writer);
        let taken = source::taken(&file, Path::new("pipe.txt")).unwrap();
        let mut left = Vec::new();
        let _ = std::io::Read::read_to_end(&mut (&watcher), &mut left);
        if names == 1 {
            assert_eq!(
                taken,
                source::Taken::Text("CANARY-FIFO-22".into()),
                "control"
            );
            assert!(left.is_empty(), "control: the reading took the bytes");
        } else {
            assert_eq!(taken, source::Taken::SeveralNames);
            assert_eq!(left, b"CANARY-FIFO-22", "a file of two names was read");
        }
        drop(file);
    }
}
