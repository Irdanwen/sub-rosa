//! The fourth counter-review's tests of C8.3 that kill what the lot let
//! live (sixth pass, B24): d1 (a big file changed far from the cited line),
//! d2 (a file at the top of the folder marked after the reading), the
//! property of M7 with an oracle of its own, and d4a (a reading of many
//! files stops at its first failed periodic save). Taken as the auditor
//! wrote them (`_pilot/audit-c83/d/audit4_tests.rs`), with only the helpers
//! the four need.
#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use rand::{Rng, SeedableRng};

use super::ask::Options;
use super::cite;
use super::key::{Held, WikiKey};
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::store::{PageKind, Wiki};
use super::tests::{toy, Toy};
use super::{source, store, Context};
use crate::domain::types::AppError;

// ---------------------------------------------------------------------------
// Helpers (the fifth pass's Echo, written again, with map failures)
// ---------------------------------------------------------------------------

type OnMap = Mutex<Option<Box<dyn FnOnce() + Send>>>;

struct Echo {
    cite_line: usize,
    calls: Mutex<Vec<(String, String)>>,
    on_map: OnMap,
    /// Files whose every map call fails.
    fail: Mutex<BTreeSet<String>>,
}

impl Echo {
    fn new(cite_line: usize) -> Arc<Self> {
        Arc::new(Self {
            cite_line,
            calls: Mutex::new(Vec::new()),
            on_map: Mutex::new(None),
            fail: Mutex::new(BTreeSet::new()),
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
    fn answer_users_since(&self, from: usize) -> Vec<String> {
        self.calls()[from..]
            .iter()
            .filter(|(s, _)| s == super::prompts::ANSWER_SYSTEM)
            .map(|(_, u)| u.clone())
            .collect()
    }
}

/// The canaries of `text`, as whole tokens (no prefix collision).
fn canaries(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| w.starts_with("CANARY-"))
        .map(str::to_string)
        .collect()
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
        let mut failed = false;
        if system == super::prompts::MAP_SYSTEM {
            if let Some(hook) = self.on_map.lock().unwrap().take() {
                hook();
            }
            let path = user
                .lines()
                .next()
                .unwrap_or_default()
                .trim_start_matches("File: ")
                .split(" (part ")
                .next()
                .unwrap_or_default()
                .to_string();
            failed = self.fail.lock().unwrap().contains(&path);
        }
        let found = canaries(user).into_iter().collect::<Vec<_>>().join(" ");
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
            if failed {
                return Err("a played failure".to_string());
            }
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

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn ask(ctx: &Context, folder: &Path, question: &str) -> Result<super::ask::Answer, AppError> {
    rt().block_on(super::ask_with(
        ctx,
        folder,
        question,
        Options { repo_map: false },
        super::Asker::Person,
    ))
}

fn write_rules(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn marks(patterns: &[String]) -> String {
    let rules: Vec<serde_json::Value> = patterns
        .iter()
        .map(|p| serde_json::json!({"tool": "secret_file", "pattern": p, "action": "deny"}))
        .collect();
    serde_json::json!({ "rules": rules }).to_string()
}

fn no_rules(toy: &Toy) {
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        "{\"rules\": []}",
    );
}

#[cfg(unix)]
fn chmod(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

const PY: &str = "def a():  # CANARY-FP-11\n    return 1\n\n\ndef b():\n    return 2\n";

// ---------------------------------------------------------------------------
// Point 2a: the fingerprint
// ---------------------------------------------------------------------------

/// A file of several map parts: its citation keeps the WHOLE file's
/// fingerprint (the refresh's), and a change at its last line, far from the
/// cited line 1, puts the fact to review. Grown past the bound, the file
/// leaves the snapshot.
#[test]
fn audit4_fp_a_big_file_changed_far_from_the_cited_line() {
    let mut big = String::new();
    big.push_str("line 1 CANARY-BIG-71 of the long notes\n");
    for n in 2..=4_200 {
        big.push_str(&format!("line {n} of the long notes, filler text\n"));
    }
    assert!(big.len() > 16_000 * 5 && big.len() < source::MAX_FILE_BYTES);
    let toy = toy(&[
        ("docs/big.txt", big.as_str()),
        ("docs/small.txt", "a\nb\nc\nd\n"),
        ("src/a.py", PY),
    ]);
    no_rules(&toy);
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader.clone(), 82);
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let maps_of_big = reader
        .calls()
        .iter()
        .filter(|(s, u)| s == super::prompts::MAP_SYSTEM && u.starts_with("File: docs/big.txt"))
        .count();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    let claim = wiki
        .pages
        .iter()
        .flat_map(|p| &p.claims)
        .find(|c| c.cite.path == "docs/big.txt")
        .expect("control: a fact of the big file")
        .clone();
    eprintln!(
        "AUDIT4 FP big file: {} bytes, {maps_of_big} map calls, cite line {}, cite.file == FileState.hash: {}",
        big.len(),
        claim.cite.line,
        claim.cite.file == wiki.files["docs/big.txt"].hash
    );
    assert!(maps_of_big > 1, "control: the file is read in parts");
    assert_eq!(claim.cite.file, wiki.files["docs/big.txt"].hash);
    assert_eq!(claim.cite.file, source::hash(big.as_bytes()));
    let fact = format!("[docs/big.txt:{}]", claim.cite.line);
    let question = "what does CANARY-BIG-71 say";
    let given = |ctx: &Context| {
        let from = reader.calls().len();
        let answer = ask(ctx, &toy.folder, question).unwrap();
        let facts = reader
            .answer_users_since(from)
            .iter()
            .any(|u| u.split("Passages:").next().unwrap_or("").contains(&fact));
        (facts, answer.wiki.review_claims, answer.wiki.gone_claims)
    };
    let control = given(&ctx);
    assert!(control.0, "control: the fact is given ({control:?})");
    let changed = big.replacen("line 4200 of", "line 4200 (edited) of", 1);
    std::fs::write(toy.folder.join("docs/big.txt"), &changed).unwrap();
    let during = given(&ctx);
    std::fs::write(toy.folder.join("docs/big.txt"), &big).unwrap();
    let after = given(&ctx);
    let mut grown = big.clone();
    while grown.len() <= source::MAX_FILE_BYTES {
        grown.push_str("more filler text for the long notes\n");
    }
    std::fs::write(toy.folder.join("docs/big.txt"), &grown).unwrap();
    let grown_state = given(&ctx);
    eprintln!("AUDIT4 FP big file: control={control:?} last line changed={during:?} restored={after:?} grown past the bound={grown_state:?}");
    assert!(
        !during.0 && during.1 >= 1,
        "a change far from the line left the fact valid: {during:?}"
    );
    assert!(after.0, "{after:?}");
    assert!(!grown_state.0, "{grown_state:?}");
}

/// A file at the top of the folder, alone there: the architecture is
/// written from its page directly. Marked after the reading, nothing of it
/// goes out, and the architecture is withheld.
#[test]
fn audit4_m7_a_top_level_file_marked_after_the_reading() {
    let toy = toy(&[
        (
            "README.md",
            "# The tool\n\nThe vault key is CANARY-TOP-51.\nAsk ops.\n",
        ),
        ("src/a.py", PY),
        (
            "src/b.py",
            "def c():\n    return 3\n\n\ndef d():\n    return 4\n",
        ),
    ]);
    no_rules(&toy);
    let reader = Echo::new(1);
    let (ctx, embedder) = ctx(&toy, reader.clone(), 84);
    let unembedded = Context {
        embedder: None,
        ..ctx_clone(&ctx)
    };
    rt().block_on(super::read_with(&unembedded, &toy.folder))
        .unwrap();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    let architecture = wiki
        .pages
        .iter()
        .find(|p| p.kind == PageKind::Architecture)
        .unwrap();
    assert!(
        architecture.summary.contains("CANARY-TOP-51"),
        "control: the architecture says it"
    );
    eprintln!(
        "AUDIT4 M7 top file: architecture sources = {:?}",
        architecture.sources.keys().collect::<Vec<_>>()
    );
    write_rules(
        &toy.data.join(crate::code::rules::FILE_NAME),
        &marks(&["README.md".to_string()]),
    );
    let from = reader.calls().len();
    embedder.texts.lock().unwrap().clear();
    let answer = ask(&ctx, &toy.folder, "what is the vault key and the tool").unwrap();
    let sent = reader.sent_since(from);
    let embedded = embedder.texts.lock().unwrap().join("\n");
    eprintln!(
        "AUDIT4 M7 top file: withheld={} sent canary={} embedded canary={}",
        answer.wiki.withheld_pages,
        sent.contains("CANARY-TOP-51"),
        embedded.contains("CANARY-TOP-51")
    );
    assert!(
        !sent.contains("CANARY-TOP-51"),
        "the top file's text went out through the architecture:\n{sent}"
    );
    assert!(!embedded.contains("CANARY-TOP-51"));
    assert!(answer.wiki.withheld_pages >= 1, "{:?}", answer.wiki);
}

/// THE property of M7, with an oracle of its own (the canaries each page's
/// TEXT holds, never its `sources`): on generated trees (folders of every
/// depth, files alone at the top or in a folder, map passes that fail),
/// every page's text holds exactly the canaries of its sources; then files
/// leave the snapshot in every way (marked, a second name, unreadable,
/// removed, not UTF-8, too large), others change, one is added: nothing of
/// a file that left goes to a model or to the embeddings, and the pages
/// withheld and to review are exactly those whose text names such a file,
/// with the key and without it; then every file comes back as it was: no
/// page is withheld any more; and a second reading keeps the property.
/// Seed: drawn and printed (`AUDIT4_SEED` replays one).
#[cfg(unix)]
#[test]
fn audit4_m7_every_derived_page_keeps_all_its_sources() {
    let seed: u64 = std::env::var("AUDIT4_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(rand::random);
    let cases: usize = std::env::var("AUDIT4_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(24);
    eprintln!("AUDIT4 M7 property: seed {seed} (AUDIT4_SEED={seed} replays it), {cases} cases");
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
    let folders = [
        ".",
        ".",
        "src",
        "src/core",
        "src/core/deep",
        "lib",
        "ops",
        "docs/a/b",
        "tools/x",
    ];
    let exts = ["py", "rs", "md", "txt"];
    let shapes = [
        "marked",
        "a second name",
        "unreadable",
        "removed",
        "not utf-8",
        "too large",
    ];
    let (mut pages_checked, mut outs, mut withheld_seen, mut review_seen, mut failed_maps) =
        (0, 0, 0, 0, 0);
    for case in 0..cases {
        let mut files: Vec<(String, String, String)> = Vec::new();
        for i in 0..rng.random_range(3..=14) {
            let folder = folders[rng.random_range(0..folders.len())];
            let ext = exts[rng.random_range(0..exts.len())];
            let path = if folder == "." {
                format!("f{i}.{ext}")
            } else {
                format!("{folder}/f{i}.{ext}")
            };
            let canary = format!("CANARY-Q{case}N{i}Z");
            let text = format!("first {canary}\nsecond line {i}\nthird line\n");
            files.push((path, canary, text));
        }
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, _, t)| (p.as_str(), t.as_str()))
            .collect();
        let toy = toy(&borrowed);
        no_rules(&toy);
        let reader = Echo::new(1);
        for (path, _, _) in &files {
            if rng.random_bool(0.1) {
                reader.fail.lock().unwrap().insert(path.clone());
                failed_maps += 1;
            }
        }
        let (ctx, embedder) = ctx(&toy, reader.clone(), 85);
        let unembedded = Context {
            embedder: None,
            ..ctx_clone(&ctx)
        };
        let mut canary_of: HashMap<String, String> = files
            .iter()
            .map(|(p, c, _)| (p.clone(), c.clone()))
            .collect();
        let check_pages = |wiki: &Wiki,
                           canary_of: &HashMap<String, String>,
                           label: &str|
         -> usize {
            for page in &wiki.pages {
                let mut text = page.summary.clone();
                for claim in &page.claims {
                    text.push(' ');
                    text.push_str(&claim.text);
                }
                let said = canaries(&text);
                let from_sources: BTreeSet<String> = page
                    .sources
                    .keys()
                    .filter_map(|p| canary_of.get(p).cloned())
                    .collect();
                assert_eq!(
                    said, from_sources,
                    "seed {seed} case {case} [{label}] page {}: its text names {said:?}, its sources {from_sources:?}",
                    page.id
                );
            }
            wiki.pages.len()
        };
        rt().block_on(super::read_with(&unembedded, &toy.folder))
            .unwrap();
        let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
        pages_checked += check_pages(&wiki, &canary_of, "first reading");
        // Files leave, change, one is added.
        let mut out: BTreeMap<String, &str> = BTreeMap::new();
        let mut changed: BTreeSet<String> = BTreeSet::new();
        let mut marked: Vec<String> = Vec::new();
        for (i, (path, canary, text)) in files.iter().enumerate() {
            let at = toy.folder.join(path);
            let roll = rng.random_range(0..100);
            if roll < 25 {
                let shape = shapes[rng.random_range(0..shapes.len())];
                match shape {
                    "marked" => marked.push(path.clone()),
                    "a second name" => {
                        std::fs::hard_link(&at, toy.home.join(format!("away{i}"))).unwrap()
                    }
                    "unreadable" => chmod(&at, 0o000),
                    "removed" => std::fs::remove_file(&at).unwrap(),
                    "not utf-8" => {
                        let mut bytes = text.clone().into_bytes();
                        bytes.extend_from_slice(b"\xff\xfe latin \xe9\n");
                        std::fs::write(&at, bytes).unwrap();
                    }
                    _ => {
                        let mut grown = text.clone();
                        while grown.len() <= source::MAX_FILE_BYTES {
                            grown.push_str("padding padding padding padding\n");
                        }
                        std::fs::write(&at, grown).unwrap();
                    }
                }
                out.insert(path.clone(), shape);
                let _ = canary;
            } else if roll < 40 {
                std::fs::write(&at, format!("{text}a line added\n")).unwrap();
                changed.insert(path.clone());
            }
        }
        if !marked.is_empty() {
            write_rules(
                &toy.data.join(crate::code::rules::FILE_NAME),
                &marks(&marked),
            );
        }
        let added = rng.random_bool(0.5).then(|| {
            let folder = folders[rng.random_range(0..folders.len())];
            let path = if folder == "." {
                "added.md".to_string()
            } else {
                format!("{folder}/added.md")
            };
            let canary = format!("CANARY-Q{case}ADDZ");
            let text = format!("first {canary}\nsecond\nthird\n");
            std::fs::create_dir_all(toy.folder.join(&path).parent().unwrap()).unwrap();
            std::fs::write(toy.folder.join(&path), &text).unwrap();
            (path, canary)
        });
        let out_canaries: BTreeSet<String> = out.keys().map(|p| canary_of[p].clone()).collect();
        let changed_canaries: BTreeSet<String> =
            changed.iter().map(|p| canary_of[p].clone()).collect();
        outs += out.len();
        // The oracle: the derived pages whose TEXT names a file that left
        // (withheld), or else one that changed (to review).
        let derived_texts: Vec<BTreeSet<String>> = wiki
            .pages
            .iter()
            .filter(|p| p.kind != PageKind::File)
            .map(|p| {
                let mut text = p.summary.clone();
                for claim in &p.claims {
                    text.push(' ');
                    text.push_str(&claim.text);
                }
                canaries(&text)
            })
            .collect();
        let want_withheld = derived_texts
            .iter()
            .filter(|c| !c.is_disjoint(&out_canaries))
            .count();
        let want_review = derived_texts
            .iter()
            .filter(|c| c.is_disjoint(&out_canaries) && !c.is_disjoint(&changed_canaries))
            .count();
        store::remember_owner(&toy.data, "app", &[85; 32]).unwrap();
        let blind = Context {
            key: Arc::new(NotHeld(Held::from_bytes([85; 32]))),
            ..ctx_clone(&ctx)
        };
        let status = rt()
            .block_on(super::status_with(&ctx, &toy.folder))
            .unwrap();
        let from = reader.calls().len();
        embedder.texts.lock().unwrap().clear();
        let answer = ask(
            &ctx,
            &toy.folder,
            "what does it say and hold first second third line file folder about",
        )
        .unwrap();
        let sent = canaries(&reader.sent_since(from));
        let embedded = canaries(&embedder.texts.lock().unwrap().join("\n"));
        let blind_status = rt()
            .block_on(super::status_with(&blind, &toy.folder))
            .unwrap();
        let leaked: Vec<&String> = sent
            .union(&embedded)
            .filter(|c| out_canaries.contains(*c))
            .collect();
        assert!(
            leaked.is_empty(),
            "seed {seed} case {case}: what was written from files that left went out: {leaked:?} (out: {out:?})"
        );
        // Without the key the state names no file (seventh pass, B29):
        // what changed is not known, and it is said.
        assert!(
            blind_status.wiki.standing_unknown,
            "seed {seed} case {case}"
        );
        assert_eq!(
            (
                blind_status.wiki.withheld_pages,
                blind_status.wiki.review_pages
            ),
            (0, 0),
            "seed {seed} case {case}: told without the key"
        );
        for (who, state) in [("key", &status.wiki), ("answer", &answer.wiki)] {
            assert_eq!(
                (state.withheld_pages, state.review_pages),
                (want_withheld, want_review),
                "seed {seed} case {case} [{who}]: withheld, to review (out {out:?}, changed {changed:?})"
            );
        }
        withheld_seen += want_withheld;
        review_seen += want_review;
        if let Some((path, canary)) = &added {
            // Added after the reading: no page names it, and it puts no page
            // to review (it is in no page's sources).
            assert!(!derived_texts.iter().any(|c| c.contains(canary)));
            canary_of.insert(path.clone(), canary.clone());
        }
        // Every file back as it was read.
        write_rules(
            &toy.data.join(crate::code::rules::FILE_NAME),
            "{\"rules\": []}",
        );
        for (i, (path, _, text)) in files.iter().enumerate() {
            let at = toy.folder.join(path);
            match out.get(path).copied() {
                Some("a second name") => {
                    std::fs::remove_file(toy.home.join(format!("away{i}"))).unwrap()
                }
                Some("unreadable") => chmod(&at, 0o644),
                Some("removed" | "not utf-8" | "too large") => std::fs::write(&at, text).unwrap(),
                _ => {}
            }
        }
        let back = ask(
            &ctx,
            &toy.folder,
            "what does it say and hold first second third line file folder about",
        )
        .unwrap();
        assert_eq!(
            back.wiki.withheld_pages, 0,
            "seed {seed} case {case}: every source back as read, a page still withheld: {:?}",
            back.wiki
        );
        // A second reading keeps the property, the files changed and added
        // included.
        reader.fail.lock().unwrap().clear();
        rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
        let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
        pages_checked += check_pages(&wiki, &canary_of, "second reading");
    }
    eprintln!(
        "AUDIT4 M7 property: seed {seed}, {cases} cases, {pages_checked} pages checked, {outs} files taken out, {failed_maps} map passes failed, {withheld_seen} pages withheld, {review_seen} to review: 0 wrong"
    );
    assert!(outs > 0 && withheld_seen > 0 && review_seen > 0);
}

/// Twenty files, the store closed at the first map call: the reading stops
/// at its first PERIODIC save (after eight pages), never maps every file.
#[cfg(unix)]
#[test]
fn audit4_b18_a_reading_of_many_files_stops_at_its_first_failed_save() {
    let owned: Vec<(String, String)> = (0..20)
        .map(|i| {
            (
                format!("src/m{i:02}.py"),
                format!("def f{i}():\n    return {i}\n\n\ndef g{i}():\n    return 0\n"),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let toy = toy(&borrowed);
    no_rules(&toy);
    let reader = Echo::new(1);
    let (ctx, _) = ctx(&toy, reader.clone(), 86);
    // The key's own folder, where its saves write (seventh pass, M11).
    let store_dir = store::dir_of(&toy.data, &[86; 32]);
    let shut = store_dir.clone();
    *reader.on_map.lock().unwrap() = Some(Box::new(move || chmod(&shut, 0o500)));
    let outcome = rt().block_on(super::read_with(&ctx, &toy.folder));
    chmod(&store_dir, 0o700);
    let maps = reader.count(super::prompts::MAP_SYSTEM);
    let reduces = reader.count(super::prompts::REDUCE_SYSTEM)
        + reader.count(super::prompts::ARCHITECTURE_SYSTEM);
    eprintln!(
        "AUDIT4 B18 periodic save: outcome={:?} maps={maps} reduces={reduces}",
        outcome.as_ref().map(|_| ()).map_err(|e| e.code.clone())
    );
    assert_eq!(
        outcome.map(|_| ()).map_err(|e| e.code),
        Err("code_wiki_not_kept".to_string())
    );
    assert!(
        maps <= 8 + 6,
        "the reading went on after its first failed save: {maps} maps"
    );
    assert_eq!(reduces, 0);
}
