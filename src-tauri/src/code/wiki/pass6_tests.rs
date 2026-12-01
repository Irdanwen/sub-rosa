//! The code wiki's sixth pass (lot C8.3, ADR-0144, sixth addendum): a wiki
//! that holds on a large repository.
//!
//! - M9: a sealed manifest and sealed parts, one per file of the folder and
//!   one per page of a folder or of the architecture, the vectors in binary.
//!   A save writes the parts that changed, then the manifest, last. A part
//!   missing or damaged is said, its pages to review and never given. A
//!   folder of more files than the wiki reads, or a file whose part would
//!   pass a part's bound, is refused before anything is paid.
//! - B23: the free space of the store's disk is read, and compared with
//!   what the work will write, before anything is paid; no trial writes it.
//! - B25: a file left out for its bytes is said, by name.
//!
//! The tests marked "head" in their comment use only what b0edba342 has, so
//! the same text was run there and was red (`_pilot/p8-c83/pass6/head/`).
#![cfg_attr(not(unix), allow(unused_imports, dead_code))]
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::ask::Options;
use super::key::{Held, WikiKey};
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::store::{self, Page, PageKind, Wiki};
use super::tests::{toy, Toy};
use super::{read, source, Context};
use crate::domain::types::AppError;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A reader whose pages say the canaries they were shown: a file's page
/// cites its line 1, a folder's and the architecture's repeat the canaries
/// of the pages they were given and cite the first source given.
#[derive(Default)]
struct Echo {
    calls: Mutex<Vec<(String, String)>>,
}

impl Echo {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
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
        let found = canaries(user).into_iter().collect::<Vec<_>>().join(" ");
        let content = if system == super::prompts::MAP_SYSTEM {
            format!("SUMMARY: A file about {found}.\n- It says {found} [L1]")
        } else if system == super::prompts::ANSWER_SYSTEM {
            "It is there.".to_string()
        } else {
            let first = super::cite::written(user)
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

/// An embedder that keeps every text it was given, with vectors of
/// `dimension` components.
struct Kept {
    dimension: usize,
    texts: Mutex<Vec<String>>,
}

impl Kept {
    fn new(dimension: usize) -> Arc<Self> {
        Arc::new(Self {
            dimension,
            texts: Mutex::new(Vec::new()),
        })
    }
    fn count(&self) -> usize {
        self.texts.lock().unwrap().len()
    }
}

impl Embedder for Kept {
    fn embed<'a>(&'a self, texts: &'a [String]) -> Embedded<'a> {
        self.texts.lock().unwrap().extend(texts.iter().cloned());
        let vectors = texts
            .iter()
            .map(|t| {
                let mut v = vec![0.001f32; self.dimension];
                v[0] = t.len() as f32;
                v
            })
            .collect();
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

fn ctx(toy: &Toy, reader: Arc<Echo>, embedder: Arc<Kept>, seed: u8) -> Context {
    let scope = toy.person();
    Context {
        data_dir: toy.data.clone(),
        scope: Arc::new(move |_| scope.clone()),
        key: Arc::new(Held::from_bytes([seed; 32])),
        reader,
        embedder: Some(embedder),
        on_cost: None,
        meter: Arc::new(super::GuardMeter),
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

fn read_folder(ctx: &Context, folder: &Path) -> Result<read::Reading, AppError> {
    rt().block_on(super::read_with(ctx, folder))
}

fn no_rules(toy: &Toy) {
    let path = toy.data.join(crate::code::rules::FILE_NAME);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "{\"rules\": []}").unwrap();
}

/// A file of `functions` small functions, with `canary` on its first line.
fn code(canary: &str, functions: usize) -> String {
    let mut text = format!("# {canary}\n");
    for i in 0..functions {
        text.push_str(&format!(
            "\n\ndef step_{i}(value):\n    total = value + {i}\n    return total * 2\n"
        ));
    }
    text
}

/// Every file of the store's folder: its name, its inode and its size.
#[cfg(unix)]
fn listing(data: &Path) -> BTreeMap<String, (u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    super::tests::store_entries(data)
        .into_iter()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file().then(|| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    (meta.ino(), meta.len()),
                )
            })
        })
        .collect()
}

/// The bytes of the files of `after` that are new since `before`, or were
/// written again (another inode): what a piece of work wrote that is still
/// there.
fn rewritten(before: &BTreeMap<String, (u64, u64)>, after: &BTreeMap<String, (u64, u64)>) -> u64 {
    after
        .iter()
        .filter(|(name, (ino, _))| before.get(*name).is_none_or(|(was, _)| was != ino))
        .map(|(_, (_, size))| size)
        .sum()
}

fn part_of(toy: &Toy, ctx: &Context, chunk: &str) -> PathBuf {
    store::part_files(&toy.data, &toy.folder, ctx.key.as_ref())
        .into_iter()
        .find(|(key, _, _)| key == chunk)
        .unwrap_or_else(|| panic!("no part {chunk}"))
        .1
}

// ---------------------------------------------------------------------------
// M9: parts, and a manifest last
// ---------------------------------------------------------------------------

/// (head) A question on a kept wiki of thirty files, nothing changed since:
/// it writes again only the manifests, never the wiki's text (sixth pass,
/// M9: on b0edba342 a question wrote the whole wiki again).
#[cfg(unix)]
#[test]
fn m9_a_question_rewrites_only_what_changed() {
    let owned: Vec<(String, String)> = (0..30)
        .map(|i| (format!("src/m{i:02}.py"), code(&format!("CANARY-Q{i}"), 40)))
        .collect();
    let borrowed: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let toy = toy(&borrowed);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(256));
    let ctx = ctx(&toy, reader, embedder, 91);
    read_folder(&ctx, &toy.folder).unwrap();
    ask(&ctx, &toy.folder, "what does step_3 return").unwrap();
    let before = listing(&toy.data);
    let total: u64 = before.values().map(|(_, size)| size).sum();
    ask(&ctx, &toy.folder, "what does step_4 return").unwrap();
    let after = listing(&toy.data);
    let written = rewritten(&before, &after);
    eprintln!("M9 a question on a kept wiki: {written} bytes written again of {total} kept");
    assert!(
        written * 4 < total,
        "a question wrote {written} bytes again of a wiki of {total}"
    );
}

/// A save writes the parts whose content changed, and the manifest names
/// them: the wiki loaded is the one saved, part for part.
#[test]
fn m9_a_save_writes_only_the_parts_that_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (data, folder) = (dir.path(), Path::new("/toy/folder"));
    let key = Held::from_bytes([3; 32]);
    let mut wiki = Wiki::new(folder);
    let snapshot: read::Snapshot = (0..6)
        .map(|i| (format!("src/f{i}.py"), code(&format!("CANARY-S{i}"), 3)))
        .collect();
    read::update_index(&mut wiki, &snapshot);
    for passage in &mut wiki.passages {
        passage.vector = Some(vec![0.5; 8]);
    }
    let first = store::save(data, folder, &wiki, &key).unwrap();
    assert_eq!((first.parts_written, first.parts_kept), (6, 0));
    let again = store::save(data, folder, &wiki, &key).unwrap();
    assert_eq!(
        (again.parts_written, again.parts_kept),
        (0, 6),
        "nothing changed"
    );
    // One vector of one file changes: its part alone is written again.
    let at = wiki
        .passages
        .iter()
        .position(|p| p.path == "src/f2.py")
        .unwrap();
    wiki.passages[at].vector = Some(vec![-0.25; 8]);
    let one = store::save(data, folder, &wiki, &key).unwrap();
    assert_eq!((one.parts_written, one.parts_kept), (1, 5));
    assert_eq!(store::load(data, folder, &key), Some(wiki.clone()));
    // A page added: its file's part.
    wiki.pages.push(Page {
        id: "file:src/f4.py".into(),
        kind: PageKind::File,
        title: "src/f4.py".into(),
        summary: "CANARY-PAGE-4".into(),
        claims: Vec::new(),
        from: "x".into(),
        sources: BTreeMap::from([("src/f4.py".to_string(), "x".to_string())]),
    });
    let page = store::save(data, folder, &wiki, &key).unwrap();
    assert_eq!((page.parts_written, page.parts_kept), (1, 5));
    let loaded = store::load(data, folder, &key).unwrap();
    assert_eq!(loaded, wiki);
    assert!(loaded.damaged.is_empty());
    // The parts on disk are the ones the manifest names, nothing more.
    let named: BTreeSet<PathBuf> = store::part_files(data, folder, &key)
        .into_iter()
        .map(|(_, path, _)| path)
        .collect();
    let on_disk: BTreeSet<PathBuf> = super::tests::store_entries(data)
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "part"))
        .collect();
    assert_eq!(named, on_disk);
}

/// The manifest is written after its parts, the state after it; a save that
/// fails at any write leaves the last wiki whole, and the parts it wrote
/// gone.
#[test]
fn m9_the_manifest_is_written_after_its_parts() {
    use store::Write;
    let dir = tempfile::tempdir().unwrap();
    let (data, folder) = (dir.path().join("data"), Path::new("/toy/folder"));
    std::fs::create_dir_all(&data).unwrap();
    let key = Held::from_bytes([4; 32]);
    let mut wiki = Wiki::new(folder);
    let snapshot: read::Snapshot = (0..3)
        .map(|i| (format!("f{i}.py"), code(&format!("CANARY-W{i}"), 2)))
        .collect();
    read::update_index(&mut wiki, &snapshot);
    store::save(&data, folder, &wiki, &key).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let seen = order.clone();
    store::on_write(
        &data,
        Some(Box::new(move |write| {
            seen.lock().unwrap().push(write);
            Ok(())
        })),
    );
    for passage in &mut wiki.passages {
        passage.vector = Some(vec![1.0; 4]);
    }
    store::save(&data, folder, &wiki, &key).unwrap();
    assert_eq!(
        *order.lock().unwrap(),
        vec![
            Write::Part,
            Write::Part,
            Write::Part,
            Write::Manifest,
            Write::State
        ]
    );
    let kept = wiki.clone();
    let parts_before = store::part_files(&data, folder, &key).len();
    for (fail_at, label) in [(1usize, "the second part"), (3, "the manifest")] {
        let mut changed = kept.clone();
        for passage in &mut changed.passages {
            passage.vector = Some(vec![2.0 + fail_at as f32; 4]);
        }
        let count = Arc::new(Mutex::new(0usize));
        let counter = count.clone();
        store::on_write(
            &data,
            Some(Box::new(move |_| {
                let mut n = counter.lock().unwrap();
                *n += 1;
                if *n > fail_at {
                    Err("a write that fails".to_string())
                } else {
                    Ok(())
                }
            })),
        );
        assert!(
            store::save(&data, folder, &changed, &key).is_err(),
            "[{label}]"
        );
        store::on_write(&data, None);
        let loaded = store::load(&data, folder, &key).unwrap();
        assert_eq!(loaded, kept, "[{label}] the last wiki is not whole");
        assert!(loaded.damaged.is_empty(), "[{label}]");
        let parts = super::tests::store_entries(&data)
            .into_iter()
            .filter(|e| e.path().extension().is_some_and(|x| x == "part"))
            .count();
        assert_eq!(parts, parts_before, "[{label}] the parts it wrote stayed");
    }
    store::on_write(&data, None);
}

/// A part missing, damaged, or replaced by an older version of itself (a
/// whole envelope of the same part, opened by the key): its pages are to
/// review, said with the key and through the state without it (a part
/// gone), never given; the next reading reads them again.
#[test]
fn m9_a_part_missing_damaged_or_replayed_is_said_and_never_given() {
    let toy = toy(&[
        ("src/a.py", &code("CANARY-PA", 2)),
        ("src/b.py", &code("CANARY-PB1", 2)),
        ("README.md", "# CANARY-TOP\nThe tool.\nAsk ops.\n"),
    ]);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(16));
    let ctx = ctx(&toy, reader.clone(), embedder, 92);
    read_folder(&ctx, &toy.folder).unwrap();
    store::remember_owner(&toy.data, "app", &[92; 32]).unwrap();
    let blind = Context {
        key: Arc::new(NotHeld(Held::from_bytes([92; 32]))),
        ..ctx_clone(&ctx)
    };
    // Damaged: one byte of the folder's page.
    let module = part_of(&toy, &ctx, "module:src");
    let mut bytes = std::fs::read(&module).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&module, &bytes).unwrap();
    let from = reader.calls().len();
    let answer = ask(&ctx, &toy.folder, "what does the folder hold").unwrap();
    assert_eq!(
        (answer.wiki.damaged_parts, answer.wiki.damaged_pages),
        (1, 1)
    );
    assert!(answer.wiki.stale_count >= 1);
    assert!(
        answer.note.contains("missing or damaged"),
        "{}",
        answer.note
    );
    assert!(
        !reader.sent_since(from).contains("## Folder src"),
        "a damaged page was given"
    );
    bytes[last] ^= 1;
    std::fs::write(&module, &bytes).unwrap();
    // Missing: the part of a file. Seen without the key too.
    let a = part_of(&toy, &ctx, "file:src/a.py");
    std::fs::remove_file(&a).unwrap();
    let status = rt()
        .block_on(super::status_with(&blind, &toy.folder))
        .unwrap();
    assert_eq!(
        (status.wiki.damaged_parts, status.wiki.damaged_pages),
        (1, 1)
    );
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(
        (status.wiki.damaged_parts, status.wiki.damaged_pages),
        (1, 1)
    );
    assert!(status.to_read >= 1, "the file is not read again");
    let maps = reader.count(super::prompts::MAP_SYSTEM);
    read_folder(&ctx, &toy.folder).unwrap();
    assert_eq!(reader.count(super::prompts::MAP_SYSTEM), maps + 1);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(status.wiki.damaged_parts, 0);
    // Replayed: the folder's page of before b.py changed, put in the place
    // of the page of after.
    let old = std::fs::read(part_of(&toy, &ctx, "module:src")).unwrap();
    std::fs::write(toy.folder.join("src/b.py"), code("CANARY-PB2", 2)).unwrap();
    read_folder(&ctx, &toy.folder).unwrap();
    let now = part_of(&toy, &ctx, "module:src");
    // Control: the older envelope has the size the manifest names, so only
    // its additional data (the file it was written to) tells it apart.
    assert_eq!(old.len() as u64, std::fs::metadata(&now).unwrap().len());
    std::fs::write(&now, &old).unwrap();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    assert_eq!(wiki.damaged, vec!["module:src".to_string()]);
    assert!(!wiki.pages.iter().any(|p| p.id == "module:src"));
    let from = reader.calls().len();
    let answer = ask(&ctx, &toy.folder, "what does the folder hold").unwrap();
    assert_eq!(answer.wiki.damaged_pages, 1);
    assert!(
        !canaries(&reader.sent_since(from)).contains("CANARY-PB1"),
        "the older page was given as valid"
    );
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

/// A wiki kept in shape 4 (one sealed file) is said to be of an older
/// shape; it is read again, paid, and then kept in this one.
#[test]
fn m9_an_older_shape_is_said_and_its_reading_is_paid() {
    let toy = toy(&[("src/a.py", &code("CANARY-O", 2))]);
    no_rules(&toy);
    // Where shapes 1 to 5 kept it (seventh pass: never touched since).
    let path = store::legacy_path_of(&toy.data, &toy.folder);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut old = b"SRWK".to_vec();
    old.extend_from_slice(&1u32.to_le_bytes());
    std::fs::write(&path, &old).unwrap();
    std::fs::write(
        path.with_extension("state"),
        "{\"version\": 4, \"pages\": 3, \"spent_usd\": 0.2, \"read\": [], \"known\": []}",
    )
    .unwrap();
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&toy, reader.clone(), embedder, 93);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert!(status.wiki.older_shape);
    assert_eq!(status.to_read, 1);
    read_folder(&ctx, &toy.folder).unwrap();
    assert!(
        reader.count(super::prompts::MAP_SYSTEM) >= 1,
        "not read again"
    );
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert!(!status.wiki.older_shape);
    assert_eq!(status.to_read, 0);
    // The older wiki is left as it was (seventh pass, M11).
    assert_eq!(std::fs::read(&path).unwrap(), old);
}

/// (head) A folder of more files than the wiki reads: the status says how
/// many; a reading and a question are refused with the count, before any
/// model or embedder is asked.
#[test]
fn m9_a_folder_past_the_bound_is_refused_before_anything_is_paid() {
    let toy = toy(&[]);
    for i in 0..=source::MAX_FILES {
        let at = toy.folder.join(format!("d{}/f{i}.py", i / 500));
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, format!("x_{i} = {i}\n")).unwrap();
    }
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&toy, reader.clone(), embedder.clone(), 94);
    let found = source::MAX_FILES + 1;
    let read = read_folder(&ctx, &toy.folder)
        .map(|_| ())
        .map_err(|e| (e.code, e.message));
    let asked = ask(&ctx, &toy.folder, "what is x_3")
        .map(|_| ())
        .map_err(|e| e.code);
    eprintln!("M9 past the bound: read {read:?}, ask {asked:?}");
    let (code, message) = read.unwrap_err();
    assert_eq!(code, "code_wiki_too_many_files");
    assert!(
        message.contains(&found.to_string()) && message.contains(&source::MAX_FILES.to_string()),
        "{message}"
    );
    assert_eq!(asked, Err("code_wiki_too_many_files".to_string()));
    assert_eq!(reader.calls().len(), 0, "paid");
    assert_eq!(embedder.count(), 0, "paid");
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap()
        .wiki;
    assert_eq!(
        (status.too_many_files, status.max_files),
        (found, source::MAX_FILES)
    );
}

/// A file of many short passages (a line of one letter, again, up to the
/// size bound): its part would pass a part's bound. (head) The reading and
/// the question are refused, the file named, before anything is paid.
#[test]
fn m9_a_part_past_its_bound_is_refused_before_anything_is_paid() {
    let mut many = String::new();
    while many.len() + 2 <= source::MAX_FILE_BYTES {
        many.push_str("x\n");
    }
    let toy = toy(&[
        ("src/a.py", &code("CANARY-OK", 2)),
        ("data/many.txt", &many),
    ]);
    no_rules(&toy);
    assert!(
        store::chunk_bound("data/many.txt", &many) > store::MAX_CHUNK_BYTES,
        "control"
    );
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&toy, reader.clone(), embedder.clone(), 95);
    let read = read_folder(&ctx, &toy.folder)
        .map(|_| ())
        .map_err(|e| (e.code, e.message));
    let asked = ask(&ctx, &toy.folder, "what is in it")
        .map(|_| ())
        .map_err(|e| e.code);
    let (code, message) = read.unwrap_err();
    assert_eq!(code, "code_wiki_too_large");
    assert!(message.contains("data/many.txt"), "{message}");
    assert_eq!(asked, Err("code_wiki_too_large".to_string()));
    assert_eq!(reader.calls().len(), 0, "paid");
    assert_eq!(embedder.count(), 0, "paid");
}

/// The bound a part is refused by holds for the parts a reading writes:
/// files of every size, the vectors of BGE-M3's dimension.
#[test]
fn m9_a_parts_bound_holds_for_real_parts() {
    let big = code("CANARY-BIG", 2_600);
    assert!(big.len() > 100_000 && big.len() <= source::MAX_FILE_BYTES);
    let toy = toy(&[
        ("src/a.py", &code("CANARY-A", 2)),
        ("src/b.py", &code("CANARY-B", 40)),
        ("src/big.py", &big),
        ("notes.md", "# CANARY-N\nline\nline\n"),
    ]);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(store::EXPECTED_DIMENSION));
    let ctx = ctx(&toy, reader, embedder, 96);
    read_folder(&ctx, &toy.folder).unwrap();
    let (snapshot, _) = super::snapshot(&toy.folder, &toy.person()).unwrap();
    let wiki = store::load(&toy.data, &toy.folder, ctx.key.as_ref()).unwrap();
    assert!(wiki.passages.iter().all(|p| p.vector.is_some()), "control");
    for (chunk, _, bytes) in store::part_files(&toy.data, &toy.folder, ctx.key.as_ref()) {
        let bound = match chunk.strip_prefix("file:") {
            Some(path) => store::chunk_bound(path, &snapshot[path]),
            None => store::page_bound(
                1,
                wiki.pages
                    .iter()
                    .find(|page| page.id == chunk)
                    .map(|page| page.sources.keys().map(String::as_str).collect::<Vec<_>>())
                    .unwrap_or_default(),
            ),
        };
        eprintln!("M9 part {chunk}: {bytes} bytes, bound {bound}");
        assert!(bytes <= bound, "{chunk}: {bytes} > {bound}");
    }
}

// ---------------------------------------------------------------------------
// B23: the free space, read before anything is paid
// ---------------------------------------------------------------------------

/// A full disk (the free space read as 0, nothing filled): the reading and
/// the question are refused with the cause, and nothing is paid.
#[test]
fn b23_a_full_disk_costs_nothing() {
    let toy = toy(&[("src/a.py", &code("CANARY-F", 3))]);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&toy, reader.clone(), embedder.clone(), 97);
    store::fake_free(&toy.data, Some(0));
    let read = read_folder(&ctx, &toy.folder)
        .map(|_| ())
        .map_err(|e| e.code);
    let asked = ask(&ctx, &toy.folder, "what is it")
        .map(|_| ())
        .map_err(|e| e.code);
    store::fake_free(&toy.data, None);
    assert_eq!(read, Err("code_wiki_store_unwritable".to_string()));
    assert_eq!(asked, Err("code_wiki_store_unwritable".to_string()));
    assert_eq!(reader.calls().len(), 0);
    assert_eq!(embedder.count(), 0);
}

/// The room asked of the disk is what the work writes (d8 in its new form):
/// never less than the bytes it leaves on disk; a disk one byte short of
/// those is refused before anything is paid; a disk with the room asked is
/// not. For a reading, and for a question after a file changed.
#[cfg(unix)]
#[test]
fn b23_the_room_asked_is_what_is_written() {
    let room_of = |data: &Path| {
        super::ROOMS
            .lock()
            .unwrap()
            .get(data)
            .copied()
            .expect("no room asked")
    };
    let toy = toy(&[
        ("src/a.py", &code("CANARY-R1", 30)),
        ("src/b.py", &code("CANARY-R2", 30)),
        ("lib/c.py", &code("CANARY-R3", 8)),
        ("README.md", "# CANARY-R4\nThe tool.\nAsk ops.\n"),
    ]);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(store::EXPECTED_DIMENSION));
    let ctx = ctx(&toy, reader.clone(), embedder.clone(), 98);
    read_folder(&ctx, &toy.folder).unwrap();
    let reading = room_of(&toy.data);
    let written: u64 = listing(&toy.data).values().map(|(_, size)| size).sum();
    eprintln!(
        "B23 a reading: {written} bytes written, {} asked",
        reading.needed
    );
    assert!(reading.needed >= written, "{} < {written}", reading.needed);
    // The same reading on a disk one byte short of what it writes.
    rt().block_on(super::forget_with(&ctx, &toy.folder))
        .unwrap();
    let calls = reader.calls().len();
    let texts = embedder.count();
    store::fake_free(&toy.data, Some(written - 1));
    let short = read_folder(&ctx, &toy.folder)
        .map(|_| ())
        .map_err(|e| e.code);
    assert_eq!(short, Err("code_wiki_store_unwritable".to_string()));
    assert_eq!(
        (reader.calls().len(), embedder.count()),
        (calls, texts),
        "paid"
    );
    store::fake_free(&toy.data, Some(reading.needed));
    read_folder(&ctx, &toy.folder).unwrap();
    store::fake_free(&toy.data, None);
    // A question after a file changed: its part, the manifests.
    std::fs::write(toy.folder.join("src/a.py"), code("CANARY-R5", 30)).unwrap();
    let before = listing(&toy.data);
    ask(&ctx, &toy.folder, "what does step_2 return").unwrap();
    let question = room_of(&toy.data);
    let wrote = rewritten(&before, &listing(&toy.data));
    eprintln!(
        "B23 a question: {wrote} bytes written, {} asked",
        question.needed
    );
    assert!(question.needed >= wrote, "{} < {wrote}", question.needed);
    std::fs::write(toy.folder.join("src/a.py"), code("CANARY-R6", 30)).unwrap();
    let calls = reader.calls().len();
    store::fake_free(&toy.data, Some(wrote - 1));
    let short = ask(&ctx, &toy.folder, "what does step_2 return")
        .map(|_| ())
        .map_err(|e| e.code);
    store::fake_free(&toy.data, None);
    assert_eq!(short, Err("code_wiki_store_unwritable".to_string()));
    assert_eq!(reader.calls().len(), calls, "paid");
}

/// Every part a question writes is one its room counted, by key, even when
/// its vectors do not fit the question's bound: a changed file whose
/// passages come after the 1 024 the question embeds is counted for being
/// cut again (d8 in its new form: the room without the files changed).
#[test]
fn b23_every_part_a_question_writes_is_counted() {
    let mut owned: Vec<(String, String)> = (0..super::read::MAX_EMBEDDED_PER_ASK + 60)
        .map(|i| (format!("d{}/f{i:04}.py", i / 400), format!("x_{i} = {i}\n")))
        .collect();
    // Two lines: no page, so no sentence of it the question would embed.
    owned.push(("zz/changed.py".to_string(), "a = 1\nb = 2\n".to_string()));
    let borrowed: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let toy = toy(&borrowed);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let unembedded = Context {
        embedder: None,
        ..ctx(&toy, reader.clone(), embedder.clone(), 89)
    };
    read_folder(&unembedded, &toy.folder).unwrap();
    std::fs::write(toy.folder.join("zz/changed.py"), "a = 1\nb = 3\n").unwrap();
    let ctx = ctx(&toy, reader, embedder, 89);
    let before: BTreeMap<String, PathBuf> =
        store::part_files(&toy.data, &toy.folder, ctx.key.as_ref())
            .into_iter()
            .map(|(key, path, _)| (key, path))
            .collect();
    ask(&ctx, &toy.folder, "what is x_3").unwrap();
    let after = store::part_files(&toy.data, &toy.folder, ctx.key.as_ref());
    let written: BTreeSet<String> = after
        .into_iter()
        .filter(|(key, path, _)| before.get(key) != Some(path))
        .map(|(key, _, _)| key)
        .collect();
    let counted = super::ROOM_PARTS
        .lock()
        .unwrap()
        .get(&toy.folder.to_string_lossy().into_owned())
        .cloned()
        .expect("no room asked");
    assert!(
        written.contains("file:zz/changed.py"),
        "control: {written:?}"
    );
    let missed: Vec<&String> = written.difference(&counted).collect();
    assert!(missed.is_empty(), "written, not counted: {missed:?}");
}

/// The free space read is the disk's: within a quarter of what `df` says
/// for the same folder (the disk moves while it is read; a unit mistaken
/// is a factor of 512 or 4 096). `df` is Unix's.
#[cfg(unix)]
#[test]
fn b23_the_free_space_read_is_the_disks() {
    let dir = tempfile::tempdir().unwrap();
    let ours = store::free_bytes(dir.path()).unwrap() as f64;
    let out = std::process::Command::new("df")
        .arg("-k")
        .arg(dir.path())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1).unwrap();
    let available: f64 = line.split_whitespace().nth(3).unwrap().parse().unwrap();
    let theirs = available * 1024.0;
    eprintln!("B23 free: ours {ours}, df {theirs}");
    assert!(
        ours > theirs * 0.75 && ours < theirs * 1.25,
        "{ours} vs {theirs}"
    );
}

/// (head) What a question on a kept wiki writes to the disk, all of it
/// counted by the system (`proc_pid_rusage`): no trial of the wiki's size,
/// no wiki written again. Run ALONE (`SUBROSA_WIKI_ALONE=1`, `--exact`, one
/// thread): the count is the process's.
#[test]
#[cfg(target_os = "macos")]
fn b23_a_question_writes_no_trial() {
    if std::env::var_os("SUBROSA_WIKI_ALONE").is_none() {
        eprintln!("B23 rusage: skipped (run alone with SUBROSA_WIKI_ALONE=1)");
        return;
    }
    let owned: Vec<(String, String)> = (0..40)
        .map(|i| (format!("src/m{i:02}.py"), code(&format!("CANARY-U{i}"), 20)))
        .collect();
    let borrowed: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let toy = toy(&borrowed);
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(64));
    let ctx = ctx(&toy, reader, embedder, 99);
    read_folder(&ctx, &toy.folder).unwrap();
    ask(&ctx, &toy.folder, "what does step_3 return").unwrap();
    let kept: u64 = listing(&toy.data).values().map(|(_, size)| size).sum();
    let before = disk_written();
    ask(&ctx, &toy.folder, "what does step_4 return").unwrap();
    let written = disk_written() - before;
    eprintln!("B23 rusage: a question wrote {written} bytes, the wiki keeps {kept}");
    assert!(
        written * 2 < kept,
        "{written} bytes written by a question, {kept} kept"
    );
}

#[cfg(target_os = "macos")]
fn disk_written() -> u64 {
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: this process's own id, a structure of the flavour's size.
    let result = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as i32,
            libc::RUSAGE_INFO_V2,
            (&raw mut info).cast::<libc::rusage_info_t>(),
        )
    };
    assert_eq!(result, 0);
    info.ri_diskio_byteswritten
}

// ---------------------------------------------------------------------------
// B25: a file left out for its bytes is said
// ---------------------------------------------------------------------------

/// A file not UTF-8 and a file past the size bound: the status, the reading
/// and an answer's note name them. A file read, then turned Latin-1: the
/// note names it, and its pages are withheld.
#[test]
fn b25_files_left_out_for_their_bytes_are_said() {
    let mut huge = String::from("notes CANARY-HUGE\n");
    while huge.len() <= source::MAX_FILE_BYTES {
        huge.push_str("filler filler filler filler\n");
    }
    let toy = toy(&[
        ("src/app.py", &code("CANARY-APP", 2)),
        ("docs/huge.txt", huge.as_str()),
        ("docs/n.txt", "notes CANARY-UTF\nline\nline\n"),
        ("docs/m.txt", "more\nline\nline\n"),
    ]);
    std::fs::write(
        toy.folder.join("src/latin.py"),
        b"# caf\xe9 CANARY-LAT\ndef x():\n    return 1\n",
    )
    .unwrap();
    no_rules(&toy);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&toy, reader.clone(), embedder.clone(), 90);
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(status.wiki.not_text_count, 2);
    assert_eq!(status.wiki.not_text, vec!["docs/huge.txt", "src/latin.py"]);
    let reading = read_folder(&ctx, &toy.folder).unwrap();
    assert_eq!(reading.not_text_count, 2);
    assert_eq!(reading.not_text, vec!["docs/huge.txt", "src/latin.py"]);
    let answer = ask(&ctx, &toy.folder, "what do the notes say").unwrap();
    for name in ["docs/huge.txt", "src/latin.py"] {
        assert!(
            answer.note.contains(name),
            "{name} not said: {}",
            answer.note
        );
    }
    let mut latin = b"notes CANARY-UTF caf\xe9\nline\nline\n".to_vec();
    latin.push(b'\n');
    std::fs::write(toy.folder.join("docs/n.txt"), latin).unwrap();
    let from = reader.calls().len();
    let after = ask(&ctx, &toy.folder, "what do the notes say").unwrap();
    assert!(after.note.contains("docs/n.txt"), "{}", after.note);
    assert!(after.wiki.withheld_pages >= 1, "{:?}", after.wiki);
    let sent = canaries(&reader.sent_since(from));
    assert!(
        !sent.contains("CANARY-UTF") && !sent.contains("CANARY-LAT"),
        "{sent:?}"
    );
    assert!(!canaries(&embedder.texts.lock().unwrap().join("\n")).contains("CANARY-HUGE"));
}

// ---------------------------------------------------------------------------
// The measure of point 1 (not a test of the lot: SUBROSA_WIKI_MEASURE)
// ---------------------------------------------------------------------------

/// A wiki as a real reading of `snapshot` leaves it (the audit's): every
/// passage with a 1 024-dimension vector, a page per file (8 facts with
/// vectors), a page per folder (12 facts) and the architecture (16).
fn realistic_wiki(folder: &Path, snapshot: &read::Snapshot) -> Wiki {
    let vector: Vec<f32> = (0..store::EXPECTED_DIMENSION)
        .map(|i| (i as f32 * 0.37).sin())
        .collect();
    let mut wiki = Wiki::new(folder);
    read::update_index(&mut wiki, snapshot);
    for passage in &mut wiki.passages {
        passage.vector = Some(vector.clone());
    }
    let fact = "A fact a developer would ask about this file, naming its functions and options exactly as written".to_string();
    let mut modules: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (path, text) in snapshot {
        if !read::needs_page(text) {
            continue;
        }
        let hash = source::hash(text.as_bytes());
        let claims: Vec<store::Claim> = (1..=8)
            .filter_map(|line| super::cite::of_text(path, line, text))
            .map(|cite| store::Claim {
                text: fact.clone(),
                cite,
                vector: Some(vector.clone()),
            })
            .collect();
        wiki.pages.push(Page {
            id: format!("file:{path}"),
            kind: PageKind::File,
            title: path.clone(),
            summary: "S".repeat(400),
            claims,
            from: hash.clone(),
            sources: BTreeMap::from([(path.clone(), hash.clone())]),
        });
        if let Some(state) = wiki.files.get_mut(path) {
            state.read = Some(hash);
        }
        modules
            .entry(read::module_of(path))
            .or_default()
            .push(wiki.pages.len() - 1);
    }
    let mut derived = Vec::new();
    let mut all_sources = BTreeMap::new();
    for (module, members) in &modules {
        let sources: BTreeMap<String, String> = members
            .iter()
            .flat_map(|i| wiki.pages[*i].sources.clone())
            .collect();
        all_sources.extend(sources.clone());
        let claims = members
            .iter()
            .flat_map(|i| wiki.pages[*i].claims.clone())
            .take(12)
            .collect();
        derived.push(Page {
            id: format!("module:{module}"),
            kind: PageKind::Module,
            title: format!("Folder {module}"),
            summary: "M".repeat(600),
            claims,
            from: "x".into(),
            sources,
        });
    }
    let claims = derived
        .iter()
        .flat_map(|p| p.claims.clone())
        .take(16)
        .collect();
    derived.push(Page {
        id: "architecture".into(),
        kind: PageKind::Architecture,
        title: "Architecture and how to".into(),
        summary: "A".repeat(900),
        claims,
        from: "y".into(),
        sources: all_sources,
    });
    wiki.pages.extend(derived);
    wiki
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

/// On a real repository (`SUBROSA_WIKI_MEASURE`): the wiki a full reading
/// leaves is built (no call) and kept; then its size on disk, the time of a
/// whole question and what it writes (the system's count and the files
/// written again), nothing changed, then after one file changed. Every
/// question must be answered (no refusal).
#[test]
#[cfg(target_os = "macos")]
fn m9_measure_on_a_real_repository() {
    let Some(repo) = std::env::var_os("SUBROSA_WIKI_MEASURE") else {
        eprintln!("M9 measure: SUBROSA_WIKI_MEASURE not set, skipped");
        return;
    };
    let folder = PathBuf::from(repo).canonicalize().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join(crate::code::rules::FILE_NAME), "{\"rules\": []}").unwrap();
    let scope = crate::code::rules::effective::Scope::of_dir(&data);
    let started = std::time::Instant::now();
    let (snapshot, seen) = super::snapshot(&folder, &scope).unwrap();
    let snapshot_ms = started.elapsed().as_secs_f64() * 1000.0;
    let text: u64 = snapshot.values().map(|t| t.len() as u64).sum();
    let largest_bound = snapshot
        .iter()
        .map(|(p, t)| store::chunk_bound(p, t))
        .max()
        .unwrap_or(0);
    let wiki = realistic_wiki(&folder, &snapshot);
    let vectors = wiki.passages.iter().filter(|p| p.vector.is_some()).count()
        + wiki
            .pages
            .iter()
            .flat_map(|p| &p.claims)
            .filter(|c| c.vector.is_some())
            .count();
    let key = Held::from_bytes([7; 32]);
    let t = std::time::Instant::now();
    let first = store::save(&data, &folder, &wiki, &key).unwrap();
    let first_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let loaded = store::load(&data, &folder, &key).unwrap();
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert!(loaded.damaged.is_empty());
    eprintln!(
        "M9 measure timings: {}",
        store::timings(&data, &folder, &wiki, &key)
    );
    let parts = store::part_files(&data, &folder, &key);
    let largest_part = parts.iter().map(|(_, _, b)| *b).max().unwrap_or(0);
    let on_disk = store::disk_bytes(&data, &folder);
    let scope_for = scope.clone();
    let ctx = Context {
        data_dir: data.clone(),
        scope: Arc::new(move |_| scope_for.clone()),
        key: Arc::new(Held::from_bytes([7; 32])),
        reader: Echo::new(),
        embedder: Some(Kept::new(store::EXPECTED_DIMENSION)),
        on_cost: None,
        meter: Arc::new(super::GuardMeter),
    };
    let mut times = Vec::new();
    let mut system = Vec::new();
    let mut files = Vec::new();
    for i in 0..3 {
        let before = listing(&data);
        let (t, w) = (std::time::Instant::now(), disk_written());
        let answer = ask(
            &ctx,
            &folder,
            &format!("where is the configuration read {i}"),
        );
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        system.push(disk_written() - w);
        files.push(rewritten(&before, &listing(&data)));
        assert!(
            answer.is_ok(),
            "refused: {:?}",
            answer.err().map(|e| e.code)
        );
    }
    // Where a question's time goes, step by step (no call).
    {
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        let (snap, _) = super::snapshot(&folder, &scope).unwrap();
        let snapshot_ms = ms(t);
        let t = std::time::Instant::now();
        let mut kept = store::load(&data, &folder, &key).unwrap();
        let load_ms = ms(t);
        let t = std::time::Instant::now();
        let changes = read::update_index(&mut kept, &snap);
        let index_ms = ms(t);
        let t = std::time::Instant::now();
        let _ = super::room_for(
            &kept,
            &snap,
            &changes.cut,
            read::MAX_EMBEDDED_PER_ASK,
            None,
            false,
        );
        let room_ms = ms(t);
        let t = std::time::Instant::now();
        let _ = super::ask::state_of(&kept, &snap, false);
        let state_ms = ms(t);
        let t = std::time::Instant::now();
        let _ = super::index::rank(&kept, "where is the configuration read", None);
        let rank_ms = ms(t);
        let t = std::time::Instant::now();
        let _ = super::ask::context(
            &kept,
            &snap,
            "where is the configuration read",
            None,
            Options { repo_map: false },
        );
        let context_ms = ms(t);
        let t = std::time::Instant::now();
        let _ = store::save(&data, &folder, &kept, &key).unwrap();
        let save_ms = ms(t);
        eprintln!("M9 measure steps of a question: snapshot {snapshot_ms:.0} ms, load {load_ms:.0} ms, update_index {index_ms:.0} ms, room {room_ms:.0} ms, state {state_ms:.0} ms, rank {rank_ms:.0} ms, context {context_ms:.0} ms, save {save_ms:.0} ms");
    }
    // One file changed: its part is written again, nothing else.
    let changed = snapshot
        .keys()
        .find(|p| p.ends_with(".rs"))
        .unwrap()
        .clone();
    let original = std::fs::read(folder.join(&changed)).unwrap();
    let mut edited = original.clone();
    edited.extend_from_slice(b"\n// an edit\n");
    std::fs::write(folder.join(&changed), &edited).unwrap();
    let before = listing(&data);
    let (t, w) = (std::time::Instant::now(), disk_written());
    let after_edit = ask(&ctx, &folder, "where is the configuration read");
    let edit_ms = t.elapsed().as_secs_f64() * 1000.0;
    let edit_system = disk_written() - w;
    let edit_files = rewritten(&before, &listing(&data));
    std::fs::write(folder.join(&changed), &original).unwrap();
    assert!(after_edit.is_ok());
    let mb = |b: u64| b as f64 / 1_048_576.0;
    eprintln!(
        "M9 measure [{}]: {} files (found {}, truncated={}), {:.1} MiB of text, snapshot {snapshot_ms:.0} ms; {vectors} vectors; \
         first save {:.1} MiB written in {first_ms:.0} ms ({} parts); load {load_ms:.0} ms; \
         on disk {:.1} MiB in {} parts, the largest {:.2} MiB (largest bound {:.2} MiB, part bound {:.0} MiB); \
         a question, nothing changed: median {:.0} ms ({:?} ms), written {:.2} MiB by the system ({:?}), {:.2} MiB of files written again ({:?}); \
         a question after one file changed: {edit_ms:.0} ms, {:.2} MiB by the system, {:.2} MiB of files written again",
        folder.display(),
        snapshot.len(),
        seen.found,
        seen.truncated,
        mb(text),
        mb(first.written),
        first.parts_written,
        mb(on_disk),
        parts.len(),
        mb(largest_part),
        mb(largest_bound),
        mb(store::MAX_CHUNK_BYTES),
        median(times.clone()),
        times.iter().map(|t| t.round()).collect::<Vec<_>>(),
        mb(*system.iter().max().unwrap()),
        system,
        mb(*files.iter().max().unwrap()),
        files,
        mb(edit_system),
        mb(edit_files),
    );
}
