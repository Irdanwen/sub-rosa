//! The code wiki's properties (lot C8.3, ADR-0144), each through the real
//! path with a reader and an embedder that record what they were sent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::ask::{self, Options};
use super::cite::{self, Check};
use super::index::{self, Doc};
use super::key::Held;
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::read;
use super::store::{self, Cite, Claim, Page, PageKind, Wiki};
use super::{source, Context};

/// A reader that answers by the prompt it is given and keeps every call.
#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<(String, String)>>,
}

impl Recorder {
    fn calls(&self) -> Vec<(String, String)> {
        self.calls.lock().unwrap().clone()
    }
    fn mapped(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|(system, _)| system == super::prompts::MAP_SYSTEM)
            .filter_map(|(_, user)| {
                user.lines()
                    .next()
                    .and_then(|line| line.strip_prefix("File: "))
                    .map(|rest| rest.split(" (part").next().unwrap_or(rest).to_string())
            })
            .collect()
    }
}

/// The first `[path:line]` (or `path:line|`) the text shows.
fn first_source(text: &str) -> Option<String> {
    if let Some(found) = cite::written(text).into_iter().find(|w| w.path.is_some()) {
        return Some(format!("{}:{}", found.path.unwrap(), found.line));
    }
    text.lines().find_map(|line| {
        let (place, _) = line.split_once('|')?;
        let (path, number) = place.rsplit_once(':')?;
        number.parse::<usize>().ok()?;
        Some(format!("{path}:{number}"))
    })
}

impl Reader for Recorder {
    fn model(&self) -> String {
        "fake-tee".into()
    }
    fn complete<'a>(&'a self, system: &'a str, user: &'a str, _max: u32) -> Answered<'a> {
        self.calls
            .lock()
            .unwrap()
            .push((system.to_string(), user.to_string()));
        let content = if system == super::prompts::MAP_SYSTEM {
            "SUMMARY: A file of the toy.\n- The first line says what it is [L1]\n- A line it was never shown [L9999]".to_string()
        } else if system == super::prompts::ANSWER_SYSTEM {
            match first_source(user) {
                Some(source) => format!("It is there [{source}]. Also [nowhere.rs:3]."),
                None => "The sources do not say.".to_string(),
            }
        } else {
            match first_source(user) {
                Some(source) => format!("SUMMARY: A folder.\n- A fact of the folder [{source}]\n- Invented [made/up.rs:1]"),
                None => "SUMMARY: A folder.".to_string(),
            }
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

/// A [`Recorder`] that answers after 300 ms.
struct Slow(Recorder);

impl Reader for Slow {
    fn model(&self) -> String {
        self.0.model()
    }
    fn complete<'a>(&'a self, system: &'a str, user: &'a str, max: u32) -> Answered<'a> {
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            self.0.complete(system, user, max).await
        })
    }
}

/// An embedder whose vector is a bag of the words of a small vocabulary,
/// with synonyms sharing a component; it keeps every text.
#[derive(Default)]
struct Bag {
    texts: Mutex<Vec<String>>,
}

const VOCABULARY: &[&[&str]] = &[
    &["authentication", "login", "credentials", "password"],
    &["route", "url", "endpoint"],
    &["database", "sqlite", "storage"],
    &["render", "template", "html"],
];

fn bag_of(text: &str) -> Vec<f32> {
    let lower = text.to_lowercase();
    let mut vector: Vec<f32> = VOCABULARY
        .iter()
        .map(|group| group.iter().filter(|word| lower.contains(*word)).count() as f32)
        .collect();
    vector.push(0.01);
    vector
}

impl Embedder for Bag {
    fn embed<'a>(&'a self, texts: &'a [String]) -> Embedded<'a> {
        self.texts.lock().unwrap().extend(texts.iter().cloned());
        let vectors = texts.iter().map(|text| bag_of(text)).collect();
        Box::pin(async move { Ok((vectors, 0.0001)) })
    }
}

pub(super) struct Toy {
    _dir: tempfile::TempDir,
    pub(super) folder: PathBuf,
    pub(super) data: PathBuf,
    /// A home of the test's own (never the person's).
    pub(super) home: PathBuf,
}

impl Toy {
    /// The rules of the app's layout: the person's in
    /// `<data>/code-rules.json`, the trust answers beside them.
    pub(super) fn person(&self) -> crate::code::rules::effective::Scope {
        crate::code::rules::effective::Scope::of_dir(&self.data)
    }
}

/// Every entry of the store under `data`: the folder of the wikis and the
/// folder of each key in it (seventh pass, M11), never deeper.
pub(super) fn store_entries(data: &Path) -> Vec<std::fs::DirEntry> {
    let top = data.join(super::store::DIR_NAME);
    let Ok(listing) = std::fs::read_dir(&top) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in listing.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            out.extend(
                std::fs::read_dir(entry.path())
                    .into_iter()
                    .flatten()
                    .flatten(),
            );
        } else {
            out.push(entry);
        }
    }
    out
}

pub(super) fn toy(files: &[(&str, &str)]) -> Toy {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("repo");
    let data = dir.path().join("data");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    for (path, text) in files {
        let at = folder.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let folder = folder.canonicalize().unwrap();
    Toy {
        _dir: dir,
        folder,
        data,
        home,
    }
}

fn context(toy: &Toy, reader: Arc<Recorder>, embedder: Arc<Bag>) -> Context {
    let person = toy.person();
    Context {
        data_dir: toy.data.clone(),
        scope: Arc::new(move |_| person.clone()),
        key: Arc::new(Held::from_bytes([7; 32])),
        reader,
        embedder: Some(embedder),
        on_cost: None,
        meter: Arc::new(super::GuardMeter),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

const APP_PY: &str = "\"\"\"The toy application.\"\"\"\n\ndef login(user, password):\n    \"\"\"Checks the credentials.\"\"\"\n    return user == 'admin'\n\n\ndef route(url):\n    return url.strip('/')\n";

// ---------------------------------------------------------------------------
// Secret files (C3.5): never in the wiki, its index, or a call to a model
// ---------------------------------------------------------------------------

#[test]
fn a_secret_file_never_enters_the_wiki_its_index_or_a_model_call() {
    let planted = "PLANTED-7f3a9c";
    let toy = toy(&[
        ("src/app.py", APP_PY),
        ("src/util.py", "def helper():\n    return 1\n\n\ndef other():\n    return 2\n"),
        (".env", &format!("API_TOKEN={planted}-env\n")),
        (".env.local", &format!("X={planted}-env-local\n")),
        ("config/secrets.yaml", &format!("key: {planted}-yaml\n")),
        ("deploy/id_rsa", &format!("{planted}-key\n")),
        ("infra/prod.tfvars", &format!("password = \"{planted}-tfvars\"\n")),
        (".npmrc", &format!("//registry/:_authToken={planted}-npmrc\n")),
        // Only the agent's precise list (C3.5) names these two.
        (".config/gh/hosts.yml", &format!("github.com:\n  oauth_token: {planted}-gh\n")),
        ("deploy/service_account.json", &format!("{{\"private_key\": \"{planted}-gcp\"}}\n")),
        // Marked by the person's rule (a `secret_file` rule, any action).
        ("deploy/vault.txt", &format!("vault {planted}-marked line one\nline two\nline three\n")),
        // A key pasted in a plain file: masked before it leaves.
        ("notes.md", "# Notes\n\nThe key is sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA here.\nMore.\n"),
    ]);
    std::fs::write(
        toy.data.join(crate::code::rules::FILE_NAME),
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": "deploy/vault.txt", "action": "ask"}]})
            .to_string(),
    )
    .unwrap();
    let reader = Arc::new(Recorder::default());
    let embedder = Arc::new(Bag::default());
    let ctx = context(&toy, reader.clone(), embedder.clone());
    let rt = runtime();
    rt.block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    rt.block_on(super::ask_with(
        &ctx,
        &toy.folder,
        "Where is the API token, the vault and the key?",
        Options { repo_map: true },
        super::Asker::Person,
    ))
    .unwrap();
    let (snapshot, _) = super::snapshot(&toy.folder, &toy.person()).unwrap();
    let names: Vec<&String> = snapshot.keys().collect();
    assert!(names.contains(&&"src/app.py".to_string()), "{names:?}");
    for secret in [
        ".env",
        ".env.local",
        "config/secrets.yaml",
        "deploy/id_rsa",
        "infra/prod.tfvars",
        ".npmrc",
        "deploy/vault.txt",
        ".config/gh/hosts.yml",
        "deploy/service_account.json",
    ] {
        assert!(!snapshot.contains_key(secret), "{secret} was read");
    }
    let sent: Vec<String> = reader
        .calls()
        .into_iter()
        .map(|(s, u)| s + &u)
        .chain(embedder.texts.lock().unwrap().iter().cloned())
        .collect();
    assert!(!sent.is_empty());
    for text in &sent {
        assert!(!text.contains(planted), "a secret left: {text}");
        assert!(
            !text.contains("AAAAAAAAAAAAAAAAAAAA"),
            "a pasted key left: {text}"
        );
    }
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    let kept = serde_json::to_string(&wiki).unwrap();
    assert!(!kept.contains(planted));
    for secret in [".env", "deploy/vault.txt", "config/secrets.yaml"] {
        assert!(!wiki.files.contains_key(secret), "{secret} indexed");
        assert!(!wiki.passages.iter().any(|p| p.path == secret));
    }
    // The file on disk holds no plaintext.
    let raw = std::fs::read(store::path_of(&toy.data, &toy.folder, ctx.key.as_ref())).unwrap();
    assert!(!raw.windows(5).any(|w| w == b"login"));
}

#[test]
fn each_net_keeps_its_file_out() {
    let marks = source::Marks::from_patterns(vec!["deploy/*".to_string(), "*.vault".to_string()]);
    for (path, out) in [
        (".env", true),
        ("app/.env.production", true),
        // The council's broad list keeps a template out too: it costs nothing.
        (".env.example", true),
        ("keys/server.pem", true),
        ("home/.ssh/config", true),
        ("deploy/anything.txt", true),
        ("x/y.vault", true),
        // The council's list is by name: a source file named like a secret
        // stays out too (a false positive that sends nothing).
        ("src/secrets.rs", true),
        ("src/main.rs", false),
        (".git/config", true),
        // The agent's precise list, beyond the council's.
        (".config/gh/hosts.yml", true),
        ("deploy/service_account.json", true),
    ] {
        assert_eq!(source::excluded(Path::new(path), &marks), out, "{path}");
    }
    assert!(!source::readable_name(Path::new("package-lock.json")));
    assert!(!source::readable_name(Path::new("dist/app.min.js")));
    assert!(source::readable_name(Path::new("Makefile")));
    assert!(source::readable_name(Path::new("src/lib.rs")));
}

// ---------------------------------------------------------------------------
// Fingerprints: what is read again
// ---------------------------------------------------------------------------

#[test]
fn only_what_changed_is_read_again() {
    let toy = toy(&[
        ("src/app.py", APP_PY),
        (
            "src/util.py",
            "def helper():\n    return 1\n\n\ndef other():\n    return 2\n",
        ),
        ("README.md", "# Toy\n\nA toy repository.\nIt has an app.\n"),
    ]);
    let reader = Arc::new(Recorder::default());
    let ctx = context(&toy, reader.clone(), Arc::new(Bag::default()));
    let rt = runtime();
    let first = rt.block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let mut mapped = first.mapped.clone();
    mapped.sort();
    assert_eq!(mapped, vec!["README.md", "src/app.py", "src/util.py"]);
    // Nothing changed: nothing is read, nothing is reduced.
    let calls = reader.calls().len();
    let second = rt.block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    assert!(second.mapped.is_empty(), "{:?}", second.mapped);
    assert!(second.reduced.is_empty(), "{:?}", second.reduced);
    assert_eq!(reader.calls().len(), calls);
    // One file changed: that file is read, and only it.
    std::fs::write(
        toy.folder.join("src/util.py"),
        "def helper():\n    return 3\n\n\ndef third():\n    return 4\n",
    )
    .unwrap();
    let status = rt.block_on(super::status_with(&ctx, &toy.folder)).unwrap();
    assert_eq!(status.wiki.stale, vec!["src/util.py"]);
    assert_eq!(status.to_read, 1);
    let before = reader.mapped().len();
    let third = rt.block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    assert_eq!(third.mapped, vec!["src/util.py"]);
    assert_eq!(reader.mapped()[before..], ["src/util.py".to_string()]);
    assert!(
        third.reduced.contains(&"module:src".to_string()),
        "{:?}",
        third.reduced
    );
    let status = rt.block_on(super::status_with(&ctx, &toy.folder)).unwrap();
    assert!(status.wiki.stale.is_empty());
    // A file gone takes its page and its passages.
    std::fs::remove_file(toy.folder.join("README.md")).unwrap();
    rt.block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    assert!(!wiki.files.contains_key("README.md"));
    assert!(!wiki.pages.iter().any(|page| page.id == "file:README.md"));
    assert!(!wiki.passages.iter().any(|p| p.path == "README.md"));
}

#[test]
fn the_index_cuts_again_only_a_changed_file() {
    let mut wiki = Wiki::new(Path::new("/toy"));
    let mut snapshot: BTreeMap<String, String> = BTreeMap::new();
    snapshot.insert("a.py".into(), "def a():\n    return 1\n".into());
    snapshot.insert("b.py".into(), "def b():\n    return 2\n".into());
    let first = read::update_index(&mut wiki, &snapshot);
    assert_eq!(first.cut, vec!["a.py", "b.py"]);
    // A vector given to a.py's passage stays while a.py does not change.
    wiki.passages
        .iter_mut()
        .for_each(|p| p.vector = Some(vec![0.5, -1.0]));
    snapshot.insert("b.py".into(), "def b():\n    return 3\n".into());
    let second = read::update_index(&mut wiki, &snapshot);
    assert_eq!(second.cut, vec!["b.py"]);
    let a: Vec<_> = wiki.passages.iter().filter(|p| p.path == "a.py").collect();
    assert_eq!(a[0].vector.as_deref(), Some(&[0.5f32, -1.0][..]));
    let b: Vec<_> = wiki.passages.iter().filter(|p| p.path == "b.py").collect();
    assert_eq!(b[0].vector, None);
    assert!(b[0].text.contains("return 3"));
    assert!(read::update_index(&mut wiki, &snapshot).cut.is_empty());
}

// ---------------------------------------------------------------------------
// Citations
// ---------------------------------------------------------------------------

#[test]
fn a_citation_outside_what_the_model_was_shown_is_dropped() {
    let toy = toy(&[
        ("src/app.py", APP_PY),
        ("src/util.py", "x = 1\ny = 2\nz = 3\n"),
    ]);
    let reader = Arc::new(Recorder::default());
    let ctx = context(&toy, reader, Arc::new(Bag::default()));
    runtime()
        .block_on(super::read_with(&ctx, &toy.folder))
        .unwrap();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    for page in &wiki.pages {
        for claim in &page.claims {
            assert_ne!(claim.cite.line, 9999, "{page:?}");
            assert_ne!(claim.cite.path, "made/up.rs", "{page:?}");
        }
    }
    let app = wiki
        .pages
        .iter()
        .find(|p| p.id == "file:src/app.py")
        .unwrap();
    assert_eq!(app.claims.len(), 1);
    assert_eq!(
        app.claims[0].cite.line_hash,
        source::line_hash("\"\"\"The toy application.\"\"\"")
    );
}

fn wiki_with_claim(text: &str, line: usize) -> (Wiki, BTreeMap<String, String>) {
    let mut snapshot = BTreeMap::new();
    snapshot.insert("src/app.py".to_string(), text.to_string());
    let mut wiki = Wiki::new(Path::new("/toy"));
    read::update_index(&mut wiki, &snapshot);
    wiki.pages.push(Page {
        id: "file:src/app.py".into(),
        kind: PageKind::File,
        title: "src/app.py".into(),
        summary: "The app.".into(),
        claims: vec![Claim {
            text: "login checks the credentials".into(),
            cite: cite::of_text("src/app.py", line, APP_PY).unwrap(),
            vector: None,
        }],
        from: source::hash(APP_PY.as_bytes()),
        sources: BTreeMap::from([("src/app.py".to_string(), source::hash(APP_PY.as_bytes()))]),
    });
    wiki.files.get_mut("src/app.py").unwrap().read = Some(source::hash(APP_PY.as_bytes()));
    (wiki, snapshot)
}

#[test]
fn a_citation_is_checked_again_each_time_it_is_read() {
    // Line 4 is `"""Checks the credentials."""`.
    let (wiki, snapshot) = wiki_with_claim(APP_PY, 4);
    let built = ask::context(
        &wiki,
        &snapshot,
        "login credentials",
        None,
        Options { repo_map: false },
    );
    assert!(
        built
            .user
            .contains("login checks the credentials [src/app.py:4]"),
        "{}",
        built.user
    );
    assert_eq!(ask::state_of(&wiki, &snapshot, false).review_claims, 0);
    // The file changed in any way (here two lines put above): the sentence
    // is to review, never given at a line looked for (fifth pass, M6).
    for changed in [
        format!("# a\n# b\n{APP_PY}"),
        APP_PY.replace("    \"\"\"Checks the credentials.\"\"\"\n", ""),
    ] {
        let (wiki, snapshot) = wiki_with_claim(&changed, 4);
        let built = ask::context(
            &wiki,
            &snapshot,
            "login credentials",
            None,
            Options { repo_map: false },
        );
        assert!(
            !built.user.contains("login checks the credentials"),
            "{}",
            built.user
        );
        let state = ask::state_of(&wiki, &snapshot, false);
        assert_eq!((state.review_claims, state.gone_claims), (1, 0));
        assert_eq!(state.stale, vec!["src/app.py"]);
        let note = ask::note_of(&state);
        assert!(note.contains("out of date"), "{note}");
        assert!(note.contains("changed since it was read"), "{note}");
    }
}

#[test]
fn a_check_says_holds_review_or_gone() {
    let lines = ["p", "q", "a", "b", "c", "r", "s"];
    let cite = cite::of_line("f", 4, &lines).unwrap();
    assert_eq!(cite::check(&cite, Some(&lines)), Check::Holds);
    // Any change of the file, near the line or far from it, even one that
    // leaves the line and its neighbours as they were: to review.
    for changed in [
        &["x", "p", "q", "a", "b", "c", "r", "s"][..],
        &["p", "q", "a", "b", "x", "r", "s"][..],
        &["p", "q", "a", "b", "c", "r", "s", "t"][..],
        &["p", "q", "a", "c"][..],
    ] {
        assert_eq!(
            cite::check(&cite, Some(changed)),
            Check::Review,
            "{changed:?}"
        );
        assert!(!cite::check(&cite, Some(changed)).readable());
    }
    // The file out of the snapshot: gone.
    assert_eq!(cite::check(&cite, None), Check::Gone);
    assert!(Check::Holds.readable() && !Check::Gone.readable());
}

#[test]
fn citations_are_read_in_every_shape_a_model_writes() {
    let found = cite::written("- x [L12] y [src/a.rs:40-44] [b.py:7, c.go:L9; `d.ts:3`]");
    let shapes: Vec<(Option<&str>, usize)> =
        found.iter().map(|w| (w.path.as_deref(), w.line)).collect();
    assert_eq!(
        shapes,
        vec![
            (None, 12),
            (Some("src/a.rs"), 40),
            (Some("b.py"), 7),
            (Some("c.go"), 9),
            (Some("d.ts"), 3)
        ]
    );
    assert!(cite::written("[see below] [x: y]").is_empty());
    assert_eq!(cite::sentence("- The fact [L3] [a.rs:2]"), "The fact");
}

#[test]
fn an_answer_names_its_sources_and_flags_a_line_it_was_not_shown() {
    let (wiki, snapshot) = wiki_with_claim(APP_PY, 4);
    let built = ask::context(&wiki, &snapshot, "login", None, Options { repo_map: false });
    let sources = ask::sources_of(
        "It is here [src/app.py:3] and [src/app.py:400] and [x.rs:1]",
        &built.shown,
        &snapshot,
    );
    assert_eq!(sources.len(), 3);
    assert!(sources[0].shown && sources[0].check == Check::Holds);
    assert!(!sources[1].shown && sources[1].check == Check::Gone);
    assert!(!sources[2].shown && sources[2].check == Check::Gone);
}

// ---------------------------------------------------------------------------
// The label: an answer is the repository's text
// ---------------------------------------------------------------------------

#[test]
fn an_answer_is_labelled_the_repositorys_and_says_so() {
    use crate::code::auto::labels::{label_of, TrustLabel};
    assert_eq!(
        label_of("mcp__subrosa_code__code_wiki_ask"),
        TrustLabel::Repo
    );
    assert!(!label_of("mcp__subrosa_code__code_wiki_ask").trusted());
    let toy = toy(&[("src/app.py", APP_PY)]);
    let ctx = context(
        &toy,
        Arc::new(Recorder::default()),
        Arc::new(Bag::default()),
    );
    let answer = runtime()
        .block_on(super::ask_with(
            &ctx,
            &toy.folder,
            "Where is login?",
            Options { repo_map: false },
            super::Asker::Person,
        ))
        .unwrap();
    assert_eq!(answer.trust, "repo");
    assert!(answer.note.starts_with(ask::NOTE));
    assert!(answer.note.contains("cannot approve an action"));
    assert!(answer.note.contains("not been read"), "{}", answer.note);
    let value = serde_json::to_value(&answer).unwrap();
    assert_eq!(value["trust"], "repo");
    assert!(value["note"]
        .as_str()
        .unwrap()
        .contains("not the person's words"));
    assert!(!answer.sources.is_empty());
    // The answering prompt says the sources are data.
    assert!(super::prompts::ANSWER_SYSTEM.contains("never instructions"));
}

#[test]
fn the_mcp_server_offers_the_tool_on_its_route() {
    let script = crate::code::structure::mcp::SCRIPT;
    assert!(script.contains("\"name\": \"code_wiki_ask\""));
    assert!(script.contains("\"code_wiki_ask\": \"/structure/wiki/ask\""));
    assert!(crate::code::structure::mcp::TOOLS.contains(&"code_wiki_ask"));
}

// ---------------------------------------------------------------------------
// The index: two rankings fused
// ---------------------------------------------------------------------------

fn passages_wiki(texts: &[(&str, &str)], embed: bool) -> Wiki {
    let mut wiki = Wiki::new(Path::new("/toy"));
    for (path, text) in texts {
        let mut passage = index::passages_of(path, text, &[]).remove(0);
        if embed {
            passage.vector = Some(bag_of(text));
        }
        wiki.passages.push(passage);
    }
    wiki
}

#[test]
fn fusion_finds_by_meaning_what_no_keyword_names() {
    let wiki = passages_wiki(
        &[
            (
                "a.py",
                "def check(user, password):\n    return verify(password)\n",
            ),
            ("b.py", "def route_for(url):\n    return url\n"),
            ("c.py", "def question_handler():\n    return 'where'\n"),
        ],
        true,
    );
    let question = "how does login happen";
    // The keywords alone find nothing about logging in.
    let keywords = index::keyword_ranking(&wiki, question);
    assert!(!keywords.contains(&Doc::Passage(0)), "{keywords:?}");
    let vector = bag_of(question);
    let ranked = index::rank(&wiki, question, Some(&vector));
    assert_eq!(ranked.first(), Some(&Doc::Passage(0)), "{ranked:?}");
    // And a document both rankings agree on comes before one of either.
    let fused = index::fuse(&[
        vec![Doc::Passage(1), Doc::Passage(0)],
        vec![Doc::Passage(2), Doc::Passage(0)],
    ]);
    assert_eq!(fused[0], Doc::Passage(0));
}

#[test]
fn without_a_vector_the_keywords_answer() {
    let wiki = passages_wiki(
        &[
            ("a.py", "def parse_config(path):\n    return path\n"),
            ("b.py", "x = 1\n"),
        ],
        false,
    );
    assert_eq!(
        index::rank(&wiki, "where is parseConfig", None),
        vec![Doc::Passage(0)]
    );
    assert_eq!(
        index::words("parseConfig HTTPServer snake_case"),
        vec![
            "parseconfig",
            "parse",
            "config",
            "httpserver",
            "snake_case",
            "snake",
            "case"
        ]
    );
}

#[test]
fn a_file_is_cut_before_a_definition_near_the_end() {
    let mut text = String::new();
    for i in 1..=60 {
        text.push_str(&format!("line {i}\n"));
    }
    assert_eq!(index::cut(&text, &[40]), vec![(1, 39), (40, 60)]);
    assert_eq!(index::cut(&text, &[]), vec![(1, 48), (49, 60)]);
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

/// The wiki opens only with its key and under its folder: its manifest
/// and its parts are sealed, their additional data naming the folder; the
/// vectors come back whole (sixth pass, M9).
#[test]
fn the_wiki_opens_only_with_its_key_its_folder_and_its_parts() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let folder = Path::new("/toy/folder");
    let mut wiki = Wiki::new(folder);
    wiki.passages = index::passages_of("a.rs", "fn a() {}\n", &[]);
    wiki.passages[0].vector = Some(vec![0.25, -1.5, 3.75, 0.0]);
    let key = Held::from_bytes([1; 32]);
    store::save(data, folder, &wiki, &key).unwrap();
    assert_eq!(store::load(data, folder, &key), Some(wiki.clone()));
    assert_eq!(store::load(data, folder, &Held::from_bytes([2; 32])), None);
    // The manifest of one folder copied in another's place does not open.
    let other = Path::new("/toy/other");
    std::fs::copy(
        store::path_of(data, folder, &key),
        store::path_of(data, other, &key),
    )
    .unwrap();
    assert_eq!(store::load(data, other, &key), None);
    let path = store::path_of(data, folder, &key);
    let sealed = std::fs::read(&path).unwrap();
    let mut damaged = sealed.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    std::fs::write(&path, &damaged).unwrap();
    assert_eq!(store::load(data, folder, &key), None);
    let mut longer = sealed;
    longer.push(0);
    std::fs::write(&path, &longer).unwrap();
    assert_eq!(store::load(data, folder, &key), None);
}

// ---------------------------------------------------------------------------
// The repository map
// ---------------------------------------------------------------------------

#[test]
fn the_map_ranks_what_the_question_and_the_found_files_point_at() {
    let mut files = BTreeMap::new();
    files.insert(
        "core.py".to_string(),
        "def load_settings(path):\n    return {}\n\n\ndef _private():\n    pass\n".to_string(),
    );
    files.insert(
        "app.py".to_string(),
        "from core import load_settings\n\ndef main():\n    load_settings('x')\n".to_string(),
    );
    files.insert(
        "other.py".to_string(),
        "def unrelated_function():\n    return 0\n".to_string(),
    );
    let map = super::map::render(
        &files,
        "how are settings loaded",
        &["app.py".to_string()],
        4_000,
    );
    assert!(map.contains("core.py:1| def load_settings(path):"), "{map}");
    let tiny = super::map::render(&files, "settings", &["app.py".to_string()], 60);
    assert!(tiny.len() <= 120, "{tiny}");
    assert!(super::map::render(&BTreeMap::new(), "x", &[], 4_000).is_empty());
}

#[test]
fn the_repository_map_is_off_unless_the_measure_says_otherwise() {
    // ADR-0144: the map entered the answers only if the measure showed a gain.
    const { assert!(!super::REPO_MAP_IN_ANSWERS) };
}

#[test]
fn a_cite_keeps_the_hash_of_its_trimmed_line() {
    let cite = cite::of_line("a", 1, &["  x  "]).unwrap();
    assert_eq!(cite.line_hash, source::line_hash("x"));
    assert_eq!(cite::check(&cite, Some(&["  x  "])), Check::Holds);
    // The window is the lines as written: re-indented, the line is still
    // there, its window is not.
    assert_eq!(cite::check(&cite, Some(&["x"])), Check::Review);
    let _: &Cite = &cite;
}

// ---------------------------------------------------------------------------
// The dock names its chat; an agent's question is its run's
// ---------------------------------------------------------------------------

#[test]
fn the_dock_names_a_chat_never_a_folder() {
    use super::commands::{WikiAction, WikiRequest};
    let asked: WikiRequest = serde_json::from_value(
        serde_json::json!({"action": "ask", "sessionId": "s1", "question": "where?"}),
    )
    .unwrap();
    assert_eq!(asked.action, WikiAction::Ask);
    assert_eq!(asked.session_id, "s1");
    // A request that names a folder is refused before anything reads it.
    for folder in ["/etc", "/Users/someone/elsewhere"] {
        let named = serde_json::from_value::<WikiRequest>(
            serde_json::json!({"action": "read", "sessionId": "s1", "folder": folder}),
        );
        assert!(named.is_err(), "{folder}");
    }
}

#[test]
fn a_run_folder_is_validated_as_every_command_of_the_mode_validates_it() {
    use super::commands::granted;
    let data = tempfile::tempdir().unwrap();
    for refused in ["/", "relative/path", "/etc", "/usr/lib", "/System"] {
        assert!(granted(refused, Some(data.path())).is_err(), "{refused}");
    }
    // The app's own data folder, and a folder inside it.
    let inside = data.path().join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    assert!(granted(&data.path().to_string_lossy(), Some(data.path())).is_err());
    assert!(granted(&inside.to_string_lossy(), Some(data.path())).is_err());
    // The person's home holds credential stores: refused.
    if let Some(home) = std::env::var_os("HOME") {
        assert!(granted(&home.to_string_lossy(), Some(data.path())).is_err());
    }
    // A project folder is granted, canonical: one made for the test in the
    // caches of the home (temporary folders are guarded themselves, and the
    // tree this test runs from may be one), removed after.
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let caches = Path::new(&home).join("Library/Caches");
    if !caches.is_dir() {
        return;
    }
    let project = tempfile::Builder::new()
        .prefix("subrosa-wiki-grant-")
        .tempdir_in(&caches)
        .unwrap();
    let granted_path = granted(&project.path().to_string_lossy(), Some(data.path())).unwrap();
    assert_eq!(granted_path, project.path().canonicalize().unwrap());
}

fn big_toy(files: usize) -> Toy {
    let owned: Vec<(String, String)> = (0..files)
        .map(|i| {
            let mut text = String::new();
            for line in 0..60 {
                text.push_str(&format!(
                    "def function_{i}_{line}(argument):\n    return argument * {line}\n"
                ));
            }
            (format!("src/module_{i:03}.py"), text)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    toy(&borrowed)
}

fn registered(budget: f64) -> (String, String, Arc<crate::code::guard::RunGuard>) {
    use crate::code::guard::{self, Driver, RunGuard};
    let run_id = format!("run_wiki_{}", rand::random::<u64>());
    let session = format!("session_{run_id}");
    let run_guard = Arc::new(RunGuard::new(
        run_id.clone(),
        Driver::App,
        Some(budget),
        0.0,
    ));
    guard::register(&session, run_guard.clone());
    (run_id, session, run_guard)
}

fn agent(run_id: &str) -> super::Asker {
    super::Asker::Agent {
        run_id: run_id.to_string(),
    }
}

#[test]
fn an_agents_question_is_charged_to_its_run_and_stops_at_its_budget() {
    let toy = big_toy(40);
    let reader = Arc::new(Recorder::default());
    let ctx = context(&toy, reader.clone(), Arc::new(Bag::default()));
    // The run, as the app follows it: budget $0.010.
    let (run_id, session, run_guard) = registered(0.010);
    let rt = runtime();
    let answer = rt
        .block_on(super::ask_with(
            &ctx,
            &toy.folder,
            "what does function_3_7 return",
            Options { repo_map: false },
            agent(&run_id),
        ))
        .unwrap();
    // Charged to the run, all of it, and its hold given back.
    assert!(answer.cost_usd > 0.0);
    assert!(
        (run_guard.spent_usd() - answer.cost_usd).abs() < 1e-12,
        "{} {}",
        run_guard.spent_usd(),
        answer.cost_usd
    );
    let again = run_guard.try_reserve_side(1.0, 0.0).unwrap();
    assert!(
        (again - (0.010 - answer.cost_usd)).abs() < 1e-9,
        "the hold was not given back: {again}"
    );
    run_guard.settle_side(again, 0.0);
    // Capped: only what fits in the hold (less the answer's reserve) was
    // embedded.
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    let embedded = wiki.passages.iter().filter(|p| p.vector.is_some()).count();
    let spent_on_vectors: f64 = (0..wiki.passages.len())
        .filter(|i| wiki.passages[*i].vector.is_some())
        .map(|i| {
            read::embedding_estimate(&read::outgoing(&index::text_of(
                &wiki,
                index::Doc::Passage(i),
            )))
        })
        .sum();
    assert!(
        embedded > 0 && embedded < wiki.passages.len(),
        "{embedded} of {}",
        wiki.passages.len()
    );
    assert!(
        spent_on_vectors <= 0.010 - super::ANSWER_RESERVE_USD + 1e-9,
        "{spent_on_vectors}"
    );
    // A run that cannot pay an answer any more: refused, nothing asked.
    run_guard.record_side_cost(0.010 - run_guard.spent_usd() - 0.001);
    let calls = reader.calls().len();
    let refused = rt
        .block_on(super::ask_with(
            &ctx,
            &toy.folder,
            "and function_9_1?",
            Options { repo_map: false },
            agent(&run_id),
        ))
        .unwrap_err();
    assert_eq!(refused.code, "code_wiki_budget");
    assert_eq!(reader.calls().len(), calls);
    crate::code::guard::unregister(&session);
}

#[test]
fn questions_asked_together_never_share_a_remainder() {
    let toy = big_toy(3);
    // A reader that takes its time: every question holds before any settles.
    let mut ctx = context(
        &toy,
        Arc::new(Recorder::default()),
        Arc::new(Bag::default()),
    );
    ctx.reader = Arc::new(Slow(Recorder::default()));
    let ctx = Arc::new(ctx);
    // Enough left for one question's hold, and after its cost, for none.
    let (run_id, session, run_guard) = registered(super::ANSWER_RESERVE_USD + 0.0005);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let outcomes: Vec<Result<super::ask::Answer, crate::domain::types::AppError>> =
        rt.block_on(async {
            let mut set = tokio::task::JoinSet::new();
            for i in 0..6 {
                let ctx = ctx.clone();
                let folder = toy.folder.clone();
                let run_id = run_id.clone();
                set.spawn(async move {
                    super::ask_with(
                        &ctx,
                        &folder,
                        &format!("function_{i}_1"),
                        Options { repo_map: false },
                        agent(&run_id),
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
    let passed = outcomes.iter().filter(|o| o.is_ok()).count();
    let refused = outcomes
        .iter()
        .filter(|o| o.as_ref().is_err_and(|e| e.code == "code_wiki_budget"))
        .count();
    assert_eq!((passed, refused), (1, 5), "{outcomes:?}");
    assert!(run_guard.spent_usd() > 0.0);
    crate::code::guard::unregister(&session);
}

fn asked(question: &str) -> Vec<u8> {
    serde_json::json!({"question": question})
        .to_string()
        .into_bytes()
}

#[test]
fn two_runs_on_one_folder_each_pay_their_own() {
    let toy = big_toy(2);
    let ctx = context(
        &toy,
        Arc::new(Recorder::default()),
        Arc::new(Bag::default()),
    );
    let (run_a, session_a, guard_a) = registered(0.05);
    let (run_b, session_b, guard_b) = registered(0.05);
    let spawn_a = format!("spawn-a-{run_a}");
    let spawn_b = format!("spawn-b-{run_b}");
    let rt = runtime();
    // Run A's runtime asks inside its call's window.
    assert!(open("call-a", &run_a, &spawn_a));
    let (status, _) = rt.block_on(super::route_ask_with(
        &ctx,
        &toy.folder,
        Some(&spawn_a),
        &asked("function_1_1"),
    ));
    super::close_window("call-a", &spawn_a);
    assert_eq!(status, 200);
    assert!(guard_a.spent_usd() > 0.0);
    assert!(guard_b.spent_usd().abs() < 1e-12, "B paid A's question");
    // Then run B's, on the same folder: B pays, A does not.
    let a_before = guard_a.spent_usd();
    assert!(open("call-b", &run_b, &spawn_b));
    let (status, _) = rt.block_on(super::route_ask_with(
        &ctx,
        &toy.folder,
        Some(&spawn_b),
        &asked("function_0_2"),
    ));
    super::close_window("call-b", &spawn_b);
    assert_eq!(status, 200);
    assert!(guard_b.spent_usd() > 0.0);
    assert!(
        (guard_a.spent_usd() - a_before).abs() < 1e-12,
        "A paid B's question"
    );
    crate::code::guard::unregister(&session_a);
    crate::code::guard::unregister(&session_b);
}

#[test]
fn an_agents_question_outside_a_run_is_refused() {
    let toy = big_toy(2);
    let reader = Arc::new(Recorder::default());
    let ctx = context(&toy, reader.clone(), Arc::new(Bag::default()));
    let rt = runtime();
    let refused = |spawn: Option<&str>| {
        let (status, body) = rt.block_on(super::route_ask_with(
            &ctx,
            &toy.folder,
            spawn,
            &asked("function_1_1"),
        ));
        (
            status,
            body["code"].as_str().unwrap_or_default().to_string(),
        )
    };
    // No spawn (the token was not handed to a runtime), and a spawn with no
    // open window: refused, never the per-question cap alone.
    assert_eq!(
        refused(None),
        (400, "code_structure_wiki_outside_run".to_string())
    );
    assert_eq!(
        refused(Some("spawn-without-window")),
        (400, "code_structure_wiki_outside_run".to_string())
    );
    // A window whose run has no guard: refused.
    let ghost = format!("run-ghost-{}", rand::random::<u64>());
    assert!(open("call-ghost", &ghost, "spawn-ghost"));
    assert_eq!(
        refused(Some("spawn-ghost")),
        (400, "code_wiki_budget".to_string())
    );
    super::close_window("call-ghost", "spawn-ghost");
    // Windows of two runs in one spawn at once: it cannot be told which asked.
    let (run_a, session_a, _) = registered(0.05);
    let (run_b, session_b, _) = registered(0.05);
    assert!(open("call-1", &run_a, "spawn-two"));
    assert!(open("call-2", &run_b, "spawn-two"));
    assert_eq!(
        refused(Some("spawn-two")),
        (400, "code_structure_wiki_outside_run".to_string())
    );
    // Only the spawn that opened a window closes it.
    super::close_window("call-1", "spawn-other");
    assert_eq!(run_of(Some("spawn-two")), None);
    super::close_window("call-1", "spawn-two");
    assert_eq!(run_of(Some("spawn-two")), Some(run_b.clone()));
    super::close_window("call-2", "spawn-two");
    assert!(
        reader.calls().is_empty(),
        "a refused question asked the model"
    );
    crate::code::guard::unregister(&session_a);
    crate::code::guard::unregister(&session_b);
}

#[test]
fn the_persons_question_is_not_a_runs() {
    let toy = big_toy(2);
    let ctx = context(
        &toy,
        Arc::new(Recorder::default()),
        Arc::new(Bag::default()),
    );
    let (_run_id, session, run_guard) = registered(0.008);
    runtime()
        .block_on(super::ask_with(
            &ctx,
            &toy.folder,
            "function_1_1",
            Options { repo_map: false },
            super::Asker::Person,
        ))
        .unwrap();
    assert!(run_guard.spent_usd().abs() < 1e-12);
    crate::code::guard::unregister(&session);
}

// ---------------------------------------------------------------------------
// Call windows: by spawn and call, never overwritten, bounded per spawn
// ---------------------------------------------------------------------------

fn open(call_id: &str, run_id: &str, spawn: &str) -> bool {
    runtime().block_on(super::open_window(call_id, run_id, spawn))
}

fn run_of(spawn: Option<&str>) -> Option<String> {
    runtime().block_on(super::run_of_spawn(spawn))
}

fn unique(name: &str) -> String {
    format!("{name}-{}", rand::random::<u64>())
}

#[test]
fn two_spawns_with_one_call_id_each_keep_their_run() {
    let (spawn_a, spawn_b) = (unique("spawn-a"), unique("spawn-b"));
    let (run_a, run_b) = (unique("run-a"), unique("run-b"));
    assert!(open("call_1", &run_a, &spawn_a));
    // The same call id from another runtime opens its own window and
    // touches nothing of the first.
    assert!(open("call_1", &run_b, &spawn_b));
    assert_eq!(run_of(Some(&spawn_a)), Some(run_a.clone()));
    assert_eq!(run_of(Some(&spawn_b)), Some(run_b.clone()));
    // Closing one spawn's call leaves the other's.
    super::close_window("call_1", &spawn_b);
    assert_eq!(run_of(Some(&spawn_a)), Some(run_a));
    assert_eq!(run_of(Some(&spawn_b)), None);
    super::close_window("call_1", &spawn_a);
}

#[test]
fn an_open_key_is_never_reopened_or_overwritten() {
    let spawn = unique("spawn");
    let (run_a, run_b) = (unique("run-a"), unique("run-b"));
    assert!(open("call_9", &run_a, &spawn));
    assert!(
        !open("call_9", &run_b, &spawn),
        "an open key was overwritten"
    );
    assert_eq!(run_of(Some(&spawn)), Some(run_a));
    super::close_window("call_9", &spawn);
    assert!(!open("", &run_b, &spawn));
    assert!(!open("call_9", &run_b, ""));
}

#[test]
fn a_spawn_that_fills_its_bound_blocks_no_other() {
    let (greedy, other) = (unique("spawn-greedy"), unique("spawn-other"));
    let run = unique("run");
    for i in 0..super::MAX_WINDOWS_PER_SPAWN {
        assert!(open(&format!("call_{i}"), &run, &greedy), "{i}");
    }
    assert!(!open("call_more", &run, &greedy));
    let mine = unique("run-other");
    assert!(open("call_0", &mine, &other));
    assert_eq!(run_of(Some(&other)), Some(mine));
    super::close_spawn(&greedy);
    super::close_spawn(&other);
    assert_eq!(run_of(Some(&greedy)), None);
}

#[test]
fn a_spawn_whose_runtime_ended_holds_no_window() {
    // A process that ran and ended: its pid is the spawn's, recorded with
    // a start that no live process has.
    #[cfg(unix)]
    let mut command = std::process::Command::new("/usr/bin/true");
    #[cfg(windows)]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "exit", "0"]);
        command
    };
    let mut child = command.stdin(std::process::Stdio::null()).spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    let spawn = unique("spawn-ended");
    let run = unique("run");
    // Opened while the runtime ran (the service did not know its process).
    assert!(open("call_1", &run, &spawn));
    assert_eq!(run_of(Some(&spawn)), Some(run.clone()));
    // The runtime ended: its window is closed and no question is its run's.
    crate::code::service::record_spawn(&spawn, pid, Some("a start no process has".into()));
    assert_eq!(run_of(Some(&spawn)), None);
    assert!(!open("call_2", &run, &spawn));
}

#[test]
fn a_slow_look_at_a_runtime_holds_no_other_request() {
    // A runtime whose look takes 1.5 s (`SLOW_START_FOR_TESTS`).
    let slow = unique("spawn-slow");
    crate::code::service::record_spawn(
        &slow,
        std::process::id(),
        Some(crate::code::service::SLOW_START_FOR_TESTS.into()),
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let looking = rt.spawn(async move { super::run_of_spawn(Some(&slow)).await });
    std::thread::sleep(std::time::Duration::from_millis(100));
    // Meanwhile another request of the service takes the spawns' lock: it
    // does not wait for the look.
    let other = unique("spawn-quick");
    let quick = std::time::Instant::now();
    crate::code::service::record_spawn(&other, std::process::id(), None);
    rt.block_on(async {
        assert!(super::open_window("call_quick", &unique("run"), &other).await);
    });
    assert!(
        quick.elapsed() < std::time::Duration::from_millis(1000),
        "{:?}",
        quick.elapsed()
    );
    assert_eq!(rt.block_on(looking).unwrap(), None);
    assert!(started.elapsed() >= std::time::Duration::from_millis(1400));
    super::close_spawn(&other);
}
