//! The code wiki's seventh pass (lot C8.3, ADR-0144, seventh addendum): a
//! wiki, one writer at a time.
//!
//! - M10: one writer between processes: a load that leads to a save, and
//!   the save, hold the wiki's lock file (`flock`, `LockFileEx`); another
//!   process waits, within a bound, or is refused before anything is paid.
//! - M11: every key keeps its wikis in a folder of its own; a wiki a key
//!   cannot open is never removed by it, and is said.
//! - B26: a part a load found damaged is written again by the next save.
//! - B27: the bound of a folder's page and of the architecture counts what
//!   is written: their sources.
//! - B28: the room asked is what the work is expected to write, with a
//!   margin written, not thirteen times it.
//! - B29: the state in clear confirms no guess: no file, not even by a
//!   digest, and its parts in the order of their random names.
//! - B30: the fifth counter-review's mutants e1, e3, e6, e9, e12, e13, e15
//!   (t1 is the dock's, in `code-wiki-panel.test.tsx`).
//! - The cause of a refusal for room is said in the six languages.
//!
//! `m10_step` is a step the two-process test runs in processes of its own
//! (the test binary itself, by its exact child handle): it does nothing
//! unless `SUBROSA_WIKI_P7_STEP` is set, and is ignored in a plain run.
//! The tests on this repository (`b27_…_this_repository`,
//! `b28_…_this_repository`) need `SUBROSA_WIKI_REPO`, a copy of it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::ask::Options;
use super::key::{Held, WikiKey};
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::store::{self, Page, PageKind, Wiki};
use super::{read, source, Context};
use crate::domain::types::AppError;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A reader whose pages say the canaries they were shown, or (`rich`)
/// pages of the size a page is expected to take: a summary of 1.4 KiB and
/// sixteen sentences of about 300 bytes, each citing a line it was shown.
#[derive(Default)]
pub(super) struct Echo {
    rich: bool,
    /// Pages of the most a page may keep: 64 sentences (`MAX_CLAIMS_PER_PAGE`).
    wide: bool,
    calls: Mutex<Vec<(String, String)>>,
}

impl Echo {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub(super) fn rich() -> Arc<Self> {
        Arc::new(Self {
            rich: true,
            ..Self::default()
        })
    }
    /// Pages of the most a page may keep (eighth pass, B33).
    pub(super) fn wide() -> Arc<Self> {
        Arc::new(Self {
            rich: true,
            wide: true,
            ..Self::default()
        })
    }
    pub(super) fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

fn canaries(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| w.starts_with("CANARY-"))
        .map(str::to_string)
        .collect()
}

const SENTENCE: &str = "names the function exactly as it is written, says what it takes and what it gives back, where it is called from, and which option of the folder changes how it behaves, so that a developer who looks for it finds it at once without reading the whole file again";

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
        let content = if system == super::prompts::ANSWER_SYSTEM {
            "It is there.".to_string()
        } else if system == super::prompts::MAP_SYSTEM {
            if self.rich {
                let mut page = format!("SUMMARY: A file about {found}. {}\n", "S".repeat(1400));
                for line in 1..=(if self.wide { 64 } else { 16 }) {
                    page.push_str(&format!("- Fact {line} {SENTENCE} [L{line}]\n"));
                }
                page
            } else {
                format!("SUMMARY: A file about {found}.\n- It says {found} [L1]")
            }
        } else {
            let cited: Vec<String> = super::cite::written(user)
                .into_iter()
                .filter_map(|w| w.path.map(|path| format!("[{path}:{}]", w.line)))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .take(match (self.rich, self.wide) {
                    (true, true) => 64,
                    (true, false) => 16,
                    _ => 1,
                })
                .collect();
            if self.rich {
                let mut page = format!(
                    "SUMMARY: A folder that holds {found}. {}\n",
                    "M".repeat(1400)
                );
                for (i, cite) in cited.iter().enumerate() {
                    page.push_str(&format!("- Fact {i} {SENTENCE} {cite}\n"));
                }
                page
            } else {
                let first = cited.first().map(|c| format!(" {c}")).unwrap_or_default();
                format!("SUMMARY: A folder that holds {found}.\n- It holds {found}{first}")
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

/// An embedder that keeps every text it was given.
pub(super) struct Kept {
    dimension: usize,
    texts: Mutex<Vec<String>>,
}

impl Kept {
    pub(super) fn new(dimension: usize) -> Arc<Self> {
        Arc::new(Self {
            dimension,
            texts: Mutex::new(Vec::new()),
        })
    }
    pub(super) fn count(&self) -> usize {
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

/// A keychain's key not read yet in this process: `status` and `forget`
/// find its folder by its program's name.
pub(super) struct NotHeld(pub(super) Held);

impl WikiKey for NotHeld {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        self.0.key()
    }
    fn account(&self) -> Option<&'static str> {
        Some("app")
    }
}

/// A folder and a data folder, in a temporary folder of the test's or
/// under `root` (the two-process test's).
pub(super) struct Fx {
    _dir: Option<tempfile::TempDir>,
    pub(super) folder: PathBuf,
    pub(super) data: PathBuf,
}

fn write_files(folder: &Path, files: &[(String, String)]) {
    for (path, text) in files {
        let at = folder.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
}

macro_rules! files {
    ($(($path:expr, $text:expr)),* $(,)?) => {
        [$((String::from($path), String::from($text))),*]
    };
}

pub(super) fn fx(files: &[(String, String)]) -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let mut made = fx_at(dir.path(), files);
    made._dir = Some(dir);
    made
}

pub(super) fn fx_at(root: &Path, files: &[(String, String)]) -> Fx {
    let folder = root.join("repo");
    let data = root.join("data");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    write_files(&folder, files);
    let folder = folder.canonicalize().unwrap();
    let data = data.canonicalize().unwrap();
    std::fs::write(data.join(crate::code::rules::FILE_NAME), "{\"rules\": []}").unwrap();
    Fx {
        _dir: None,
        folder,
        data,
    }
}

pub(super) fn ctx_key(
    data: &Path,
    reader: Arc<Echo>,
    embedder: Option<Arc<Kept>>,
    key: Arc<dyn WikiKey>,
) -> Context {
    let scope = crate::code::rules::effective::Scope::of_dir(data);
    Context {
        data_dir: data.to_path_buf(),
        scope: Arc::new(move |_| scope.clone()),
        key,
        reader,
        embedder: embedder.map(|e| e as Arc<dyn Embedder>),
        on_cost: None,
        meter: Arc::new(super::GuardMeter),
    }
}

pub(super) fn ctx(f: &Fx, reader: Arc<Echo>, embedder: Arc<Kept>, seed: u8) -> Context {
    ctx_key(
        &f.data,
        reader,
        Some(embedder),
        Arc::new(Held::from_bytes([seed; 32])),
    )
}

pub(super) fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

pub(super) fn ask(
    ctx: &Context,
    folder: &Path,
    question: &str,
) -> Result<super::ask::Answer, AppError> {
    rt().block_on(super::ask_with(
        ctx,
        folder,
        question,
        Options { repo_map: false },
        super::Asker::Person,
    ))
}

pub(super) fn read_folder(ctx: &Context, folder: &Path) -> Result<read::Reading, AppError> {
    rt().block_on(super::read_with(ctx, folder))
}

pub(super) fn status(ctx: &Context, folder: &Path) -> super::Status {
    rt().block_on(super::status_with(ctx, folder)).unwrap()
}

/// A file of `functions` small functions, with `canary` on its first line.
pub(super) fn code(canary: &str, functions: usize) -> String {
    let mut text = format!("# {canary}\n");
    for i in 0..functions {
        text.push_str(&format!(
            "\n\ndef step_{i}(value):\n    total = value + {i}\n    return total * 2\n"
        ));
    }
    text
}

/// A file of `lines` one-line functions and no blank line: every line can
/// be cited.
pub(super) fn dense(canary: &str, lines: usize) -> String {
    let mut text = format!("# {canary} module of steps\n");
    for i in 1..lines {
        text.push_str(&format!("def step_{i}(value): return value + {i} * 2\n"));
    }
    text
}

/// The folder where `key`'s wikis are kept.
pub(super) fn kdir(f: &Fx, key: &dyn WikiKey) -> PathBuf {
    store::dir_of(&f.data, &key.key().unwrap())
}

/// Every file of a folder, name to bytes.
pub(super) fn files_of(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file()))
        // A lock file that another handle holds cannot be read under
        // Windows: it is left out (it is no part of a wiki).
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            match std::fs::read(e.path()) {
                Ok(bytes) => Some((name, bytes)),
                Err(_) if cfg!(windows) && name.ends_with(".lock") => None,
                Err(error) => panic!("{name} cannot be read: {error}"),
            }
        })
        .collect()
}

pub(super) fn dir_bytes(dir: &Path) -> u64 {
    files_of(dir).values().map(|b| b.len() as u64).sum()
}

pub(super) fn part_of(f: &Fx, key: &dyn WikiKey, chunk: &str) -> PathBuf {
    store::part_files(&f.data, &f.folder, key)
        .into_iter()
        .find(|(k, _, _)| k == chunk)
        .unwrap_or_else(|| panic!("no part {chunk}"))
        .1
}

fn flip_last(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(path, &bytes).unwrap();
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------------------------------------------------------------------------
// M10: one writer between processes
// ---------------------------------------------------------------------------

pub(super) fn eight(tag: &str) -> Vec<(String, String)> {
    (0..8)
        .map(|i| {
            (
                format!("src/m{i}.py"),
                code(&format!("CANARY-R{tag}{i}"), 4),
            )
        })
        .collect()
}

fn mark(root: &Path, name: &str) {
    std::fs::write(root.join(name), std::process::id().to_string()).unwrap();
}

fn wait_for(path: &Path, seconds: u64) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed().as_secs() < seconds {
        if path.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    false
}

/// A step of `m10_two_processes_on_one_wiki_never_lose_each_others_work`,
/// in a process of its own (`SUBROSA_WIKI_P7_STEP`): `a`, a question whose
/// save waits before its manifest for the test's `go`; `b`, a question or
/// (`SUBROSA_WIKI_P7_MODE=read`) a reading, run while `a` waits.
#[test]
#[ignore = "a step the two-process test runs in a process of its own"]
fn m10_step() {
    let (Ok(step), Some(root)) = (
        std::env::var("SUBROSA_WIKI_P7_STEP"),
        std::env::var_os("SUBROSA_WIKI_P7_ROOT").map(PathBuf::from),
    ) else {
        return;
    };
    let f = Fx {
        _dir: None,
        folder: root.join("repo").canonicalize().unwrap(),
        data: root.join("data").canonicalize().unwrap(),
    };
    let (reader, embedder) = (Echo::new(), Kept::new(16));
    let ctx = ctx(&f, reader, embedder, 67);
    match step.as_str() {
        "a" => {
            let (go, marks) = (root.join("go"), root.clone());
            store::on_write(
                &f.data,
                Some(Box::new(move |write| {
                    if write == store::Write::Manifest {
                        mark(&marks, "a-waits");
                        wait_for(&go, 120);
                    }
                    Ok(())
                })),
            );
            let answer = ask(&ctx, &f.folder, "what does step_1 return");
            store::on_write(&f.data, None);
            let told = format!("{:?}", answer.map(|a| a.kept).map_err(|e| e.code));
            std::fs::write(root.join("a.out"), told).unwrap();
        }
        "b" => {
            mark(&root, "b-started");
            let told = if std::env::var("SUBROSA_WIKI_P7_MODE").as_deref() == Ok("read") {
                format!(
                    "{:?}",
                    read_folder(&ctx, &f.folder)
                        .map(|_| true)
                        .map_err(|e| e.code)
                )
            } else {
                format!(
                    "{:?}",
                    ask(&ctx, &f.folder, "what does step_2 return")
                        .map(|a| a.kept)
                        .map_err(|e| e.code)
                )
            };
            std::fs::write(root.join("b.out"), told).unwrap();
        }
        other => panic!("no step {other}"),
    }
}

/// This test binary, running `m10_step` as `step`, by its exact handle.
fn spawn_step(root: &Path, step: &str, mode: &str) -> std::process::Child {
    let exe = std::env::current_exe().unwrap();
    std::process::Command::new(exe)
        .args([
            "--exact",
            "code::wiki::pass7_tests::m10_step",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SUBROSA_WIKI_P7_STEP", step)
        .env("SUBROSA_WIKI_P7_ROOT", root)
        .env("SUBROSA_WIKI_P7_MODE", mode)
        .stdin(std::process::Stdio::null())
        .stdout(std::fs::File::create(root.join(format!("{step}.log"))).unwrap())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// Waits for `child`, at most `seconds`; past them, stops that child alone
/// (its own handle: the pid it was given, never a name or a group).
fn finish(mut child: std::process::Child, seconds: u64) -> Option<std::process::ExitStatus> {
    let started = std::time::Instant::now();
    while started.elapsed().as_secs() < seconds {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// (head) Two processes on one wiki, each with its key (the app and the
/// CLI keeping one key, or two CLIs of agents): A, a question, waits
/// before its manifest; a file changes; B, a question or a reading, starts.
/// B waits for A's hold to end (it has not finished while A waits), then
/// works on what A kept: no part missing, nothing lost, nothing paid
/// again. On 209c6fac8 (the lock of the process alone) B went to its end
/// while A waited, and A's manifest named a part B had removed.
#[test]
fn m10_two_processes_on_one_wiki_never_lose_each_others_work() {
    for mode in ["ask", "read"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let f = fx_at(&root, &eight(mode));
        let (reader, embedder) = (Echo::new(), Kept::new(16));
        let here = ctx(&f, reader.clone(), embedder.clone(), 67);
        read_folder(&here, &f.folder).unwrap();
        ask(&here, &f.folder, "what does step_0 return").unwrap();
        let a = spawn_step(&root, "a", mode);
        let waited = wait_for(&root.join("a-waits"), 120);
        let mut m5 = std::fs::read_to_string(f.folder.join("src/m5.py")).unwrap();
        m5.push_str("\n\ndef changed_while_a_waits(value):\n    return value - 1\n");
        std::fs::write(f.folder.join("src/m5.py"), m5).unwrap();
        let b = spawn_step(&root, "b", mode);
        let started = wait_for(&root.join("b-started"), 120);
        std::thread::sleep(std::time::Duration::from_secs(3));
        let b_done_while_a_held = root.join("b.out").exists();
        std::fs::write(root.join("go"), "").unwrap();
        let a_exit = finish(a, 120);
        let b_exit = finish(b, 120);
        let told = |name: &str| std::fs::read_to_string(root.join(name)).unwrap_or_default();
        eprintln!(
            "M10 [{mode}]: A waited {waited}, B started {started}, B done while A held {b_done_while_a_held}; A {a_exit:?} {}, B {b_exit:?} {}",
            told("a.out"),
            told("b.out")
        );
        assert!(waited && started, "[{mode}] a step did not start");
        assert!(
            !b_done_while_a_held,
            "[{mode}] B wrote the wiki while A held it"
        );
        assert!(
            a_exit.is_some_and(|s| s.success()),
            "[{mode}] A: {a_exit:?}"
        );
        assert!(
            b_exit.is_some_and(|s| s.success()),
            "[{mode}] B: {b_exit:?}"
        );
        assert_eq!(told("a.out"), "Ok(true)", "[{mode}] A");
        assert_eq!(told("b.out"), "Ok(true)", "[{mode}] B");
        let wiki = store::load(&f.data, &f.folder, here.key.as_ref()).unwrap();
        assert_eq!(
            wiki.damaged_parts, 0,
            "[{mode}] a part is missing: {:?}",
            wiki.damaged
        );
        // Nothing paid again: the next question embeds nothing; after B's
        // reading, the next reading reads nothing.
        let (calls, texts) = (reader.count(), embedder.count());
        let answer = ask(&here, &f.folder, "what does step_3 return").unwrap();
        assert_eq!(answer.wiki.damaged_parts, 0, "[{mode}]");
        // The question's own vector, and nothing else.
        assert_eq!(embedder.count(), texts + 1, "[{mode}] vectors paid again");
        if mode == "read" {
            read_folder(&here, &f.folder).unwrap();
            assert_eq!(reader.count(), calls + 1, "[{mode}] a reading paid again");
        }
    }
}

/// Another process holds the wiki (its lock taken here on another open of
/// the file, as another process would): a question and a reading wait
/// their bound, then are refused, said, before anything is paid; `status`
/// reads all the same (it takes no lock); once the hold ends, they work.
#[test]
fn m10_a_wiki_another_process_holds_is_waited_for_then_refused_before_anything_is_paid() {
    let f = fx(&files![
        ("src/a.py", &code("CANARY-L1", 3)),
        ("src/b.py", &code("CANARY-L2", 3))
    ]);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader.clone(), embedder.clone(), 68);
    read_folder(&ctx, &f.folder).unwrap();
    super::LOCK_WAITS
        .lock()
        .unwrap()
        .insert(f.data.clone(), std::time::Duration::from_millis(300));
    // The reading above let its lock go: free once no spawned child still
    // carries a copy of its descriptor.
    let mut taken = None;
    crate::test_settle::until("the wiki's lock to be free", || {
        taken = store::try_lock(&kdir(&f, ctx.key.as_ref()), &f.folder).unwrap();
        taken.is_some()
    });
    let held = taken.expect("the lock was free");
    std::fs::write(f.folder.join("src/a.py"), code("CANARY-L1B", 3)).unwrap();
    let (calls, texts) = (reader.count(), embedder.count());
    let started = std::time::Instant::now();
    let asked = ask(&ctx, &f.folder, "what does step_1 return")
        .map(|_| ())
        .unwrap_err();
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(300),
        "not waited for"
    );
    let reading = read_folder(&ctx, &f.folder).map(|_| ()).unwrap_err();
    let french = crate::i18n::with_locale(crate::i18n::Locale::Fr, || {
        read_folder(&ctx, &f.folder).map(|_| ()).unwrap_err()
    });
    assert_eq!(
        (asked.code.as_str(), reading.code.as_str()),
        ("code_wiki_busy", "code_wiki_busy")
    );
    assert!(
        reading.message.contains("Another program"),
        "{}",
        reading.message
    );
    assert!(
        french.message.contains("Un autre programme"),
        "{}",
        french.message
    );
    assert_eq!(
        (reader.count(), embedder.count()),
        (calls, texts),
        "paid while refused"
    );
    assert!(status(&ctx, &f.folder).wiki.read, "status took the lock");
    drop(held);
    // Back to the product's own wait, which absorbs a spawned child's copy.
    super::LOCK_WAITS.lock().unwrap().remove(&f.data);
    ask(&ctx, &f.folder, "what does step_1 return").unwrap();
    read_folder(&ctx, &f.folder).unwrap();
}

// ---------------------------------------------------------------------------
// M11: a folder per key
// ---------------------------------------------------------------------------

/// (head) The app and the CLI keep one key each (two test keys here: no
/// keychain is asked), on one data folder: each pays its first reading
/// once, and never again when the other has read; neither touches the
/// other's wiki, and the one not read yet is told of the other. On
/// 209c6fac8 each reading paid everything again and erased the other's.
#[test]
fn m11_two_keys_on_one_data_folder_never_pay_again() {
    let f = fx(&files![
        ("src/a.py", &code("CANARY-KA", 3)),
        ("src/b.py", &code("CANARY-KB", 3)),
        ("README.md", "# CANARY-KT\nThe tool.\nAsk ops.\n"),
    ]);
    let (reader, embedder) = (Echo::new(), Kept::new(16));
    let app = ctx(&f, reader.clone(), embedder.clone(), 70);
    let cli = ctx(&f, reader.clone(), embedder.clone(), 71);
    let paid = |c: &Context| {
        let (calls, texts) = (reader.count(), embedder.count());
        read_folder(c, &f.folder).unwrap();
        (reader.count() - calls, embedder.count() - texts)
    };
    let first = paid(&app);
    assert!(first.0 > 0, "control: the first reading paid");
    let app_files = files_of(&kdir(&f, app.key.as_ref()));
    let told = status(&cli, &f.folder).wiki;
    let by_cli = paid(&cli);
    assert_eq!(
        files_of(&kdir(&f, app.key.as_ref())),
        app_files,
        "the CLI's reading touched the app's wiki"
    );
    let app_again = paid(&app);
    let cli_again = paid(&cli);
    eprintln!("M11: app {first:?}, cli {by_cli:?}, app again {app_again:?}, cli again {cli_again:?}; told {}", told.other_wikis);
    assert_eq!(app_again, (0, 0), "the app paid again after the CLI");
    assert_eq!(cli_again, (0, 0), "the CLI paid again after the app");
    assert!(store::load(&f.data, &f.folder, app.key.as_ref()).is_some());
    assert!(store::load(&f.data, &f.folder, cli.key.as_ref()).is_some());
    assert_eq!(told.other_wikis, 1, "the other key's wiki not said");
    let answer = ask(
        &ctx(&f, reader.clone(), embedder.clone(), 72),
        &f.folder,
        "what is it",
    )
    .unwrap();
    assert_eq!(answer.wiki.other_wikis, 2);
    assert!(
        answer.note.contains("other wiki(s) of this folder"),
        "{}",
        answer.note
    );
}

/// (head) The key's own manifest does not open (one byte changed): a
/// reading and a question are refused before anything is paid, said, and
/// the wiki is left byte for byte; `forget`, the person's, removes it.
/// On 209c6fac8 the reading paid everything again and wrote over it.
#[test]
fn m11_a_wiki_its_key_cannot_open_is_left_and_said() {
    let f = fx(&files![
        ("src/a.py", &code("CANARY-U1", 3)),
        ("src/b.py", &code("CANARY-U2", 3))
    ]);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader.clone(), embedder.clone(), 73);
    read_folder(&ctx, &f.folder).unwrap();
    flip_last(&store::path_of(&f.data, &f.folder, ctx.key.as_ref()));
    let before = files_of(&kdir(&f, ctx.key.as_ref()));
    let (calls, texts) = (reader.count(), embedder.count());
    let reading = read_folder(&ctx, &f.folder).map(|_| ()).unwrap_err();
    let asked = ask(&ctx, &f.folder, "what is it").map(|_| ()).unwrap_err();
    assert_eq!(
        (reading.code.as_str(), asked.code.as_str()),
        ("code_wiki_unopened", "code_wiki_unopened")
    );
    assert_eq!((reader.count(), embedder.count()), (calls, texts), "paid");
    assert_eq!(
        files_of(&kdir(&f, ctx.key.as_ref())),
        before,
        "the wiki was touched"
    );
    assert!(status(&ctx, &f.folder).wiki.unopened);
    assert!(rt().block_on(super::forget_with(&ctx, &f.folder)).unwrap());
    read_folder(&ctx, &f.folder).unwrap();
    assert!(!status(&ctx, &f.folder).wiki.unopened);
}

// ---------------------------------------------------------------------------
// B26: a damaged part is written again
// ---------------------------------------------------------------------------

/// (head) A part damaged in place (one byte, so of the size the manifest
/// names): the next reading pays what it held and writes it again, so the
/// one after pays nothing and nothing is damaged. A folder's page and a
/// file without a page (its part is its state and its passages). On
/// 209c6fac8 the damaged file was kept for ever (its content's digest
/// unchanged), and every reading paid its vector again.
#[test]
fn b26_a_damaged_part_is_written_again_by_the_next_save() {
    for chunk in ["module:src", "file:src/tiny.py"] {
        let f = fx(&files![
            ("src/a.py", &code("CANARY-RA", 2)),
            ("src/b.py", &code("CANARY-RB", 2)),
            ("src/tiny.py", "a = 1\nb = 2\n"),
            ("README.md", "# CANARY-RT\nThe tool.\nAsk ops.\n"),
        ]);
        let (reader, embedder) = (Echo::new(), Kept::new(16));
        let ctx = ctx(&f, reader.clone(), embedder.clone(), 51);
        read_folder(&ctx, &f.folder).unwrap();
        let path = part_of(&f, ctx.key.as_ref(), chunk);
        flip_last(&path);
        let damaged = store::load(&f.data, &f.folder, ctx.key.as_ref()).unwrap();
        assert_eq!(damaged.damaged_parts, 1, "control [{chunk}]");
        assert_eq!(
            damaged.rewrite.len(),
            1,
            "[{chunk}] not marked to write again"
        );
        read_folder(&ctx, &f.folder).unwrap();
        let after = store::load(&f.data, &f.folder, ctx.key.as_ref()).unwrap();
        assert_eq!(
            after.damaged_parts, 0,
            "[{chunk}] still damaged after a reading"
        );
        assert_ne!(
            part_of(&f, ctx.key.as_ref(), chunk),
            path,
            "[{chunk}] the damaged file kept"
        );
        let (calls, texts) = (reader.count(), embedder.count());
        read_folder(&ctx, &f.folder).unwrap();
        assert_eq!(
            (reader.count(), embedder.count()),
            (calls, texts),
            "[{chunk}] paid again"
        );
    }
}

// ---------------------------------------------------------------------------
// B27 and B28: bounds counted on what is written, room on what is expected
// ---------------------------------------------------------------------------

/// The wiki a full reading of `snapshot` leaves, with `claims` sentences a
/// page, every passage and sentence with a vector of BGE-M3's dimension
/// (the sixth pass's realistic wiki, which keeps 8).
fn realistic_wiki(folder: &Path, snapshot: &read::Snapshot, claims: usize) -> Wiki {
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
        let cites: Vec<store::Claim> = (1..=claims)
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
            claims: cites,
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
        if members.len() < 2 {
            continue;
        }
        let sources: BTreeMap<String, String> = members
            .iter()
            .flat_map(|i| wiki.pages[*i].sources.clone())
            .collect();
        all_sources.extend(sources.clone());
        let picked = members
            .iter()
            .flat_map(|i| wiki.pages[*i].claims.clone())
            .take(12)
            .collect();
        derived.push(Page {
            id: format!("module:{module}"),
            kind: PageKind::Module,
            title: format!("Folder {module}"),
            summary: "M".repeat(600),
            claims: picked,
            from: "x".into(),
            sources,
        });
    }
    let picked = derived
        .iter()
        .flat_map(|p| p.claims.clone())
        .take(16)
        .collect();
    for page in &wiki.pages {
        all_sources.extend(page.sources.clone());
    }
    derived.push(Page {
        id: "architecture".into(),
        kind: PageKind::Architecture,
        title: "Architecture and how to".into(),
        summary: "A".repeat(900),
        claims: picked,
        from: "y".into(),
        sources: all_sources,
    });
    wiki.pages.extend(derived);
    wiki
}

/// Each derived part of `wiki`, sealed as a save seals it, against the
/// bound of its sources and against the bound the room of a first reading
/// of `snapshot` counted for it: the bound is never less than what is
/// written. On 209c6fac8 a derived page was counted at a fixed 380 032
/// bytes, sources left out.
fn derived_parts_within_their_bounds(
    folder: &Path,
    snapshot: &read::Snapshot,
    wiki: &Wiki,
) -> Vec<String> {
    let mut fresh = Wiki::new(folder);
    let changes = read::update_index(&mut fresh, snapshot);
    super::room_for(
        &fresh,
        snapshot,
        &changes.cut,
        read::MAX_EMBEDDED_PER_READ,
        None,
        true,
    );
    let counted = super::ROOM_COUNTED
        .lock()
        .unwrap()
        .get(&fresh.folder)
        .cloned()
        .expect("no room counted");
    let mut seen = Vec::new();
    for page in wiki.pages.iter().filter(|p| p.kind != PageKind::File) {
        let written = store::sealed_part_size(wiki, &page.id).unwrap();
        let bound = store::page_bound(1, page.sources.keys().map(String::as_str));
        let (_, room_bound) = counted
            .get(&page.id)
            .copied()
            .unwrap_or_else(|| panic!("{} not counted by the room", page.id));
        seen.push(format!(
            "{}: {written} written, bound {bound}, room's {room_bound}",
            page.id
        ));
        assert!(written <= bound, "{}: {written} > {bound}", page.id);
        assert!(
            written <= room_bound,
            "{}: {written} > the room's {room_bound}",
            page.id
        );
    }
    seen
}

/// (head) A folder of 1 300 files whose paths are 305 characters long:
/// its page and the architecture keep every one, with its fingerprint,
/// and each is within its bound (built, no call: the page a reading would
/// write).
#[test]
fn b27_a_derived_pages_bound_counts_its_sources() {
    let deep = format!("pkg/{}/{}", "d".repeat(200), "e".repeat(90));
    let snapshot: read::Snapshot = (0..1_300)
        .map(|i| {
            (
                format!("{deep}/f{i:04}.py"),
                "a = 1\nb = 2\nc = 3\n".to_string(),
            )
        })
        .collect();
    let folder = Path::new("/toy/long-paths");
    let wiki = realistic_wiki(folder, &snapshot, 8);
    let seen = derived_parts_within_their_bounds(folder, &snapshot, &wiki);
    eprintln!("B27 long paths: {seen:?}");
    assert!(seen.len() >= 2, "{seen:?}");
}

/// The snapshot of the copy of this repository `SUBROSA_WIKI_REPO` names.
fn this_repository() -> Option<(PathBuf, read::Snapshot)> {
    let repo = std::env::var_os("SUBROSA_WIKI_REPO")?;
    let folder = PathBuf::from(repo).canonicalize().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(crate::code::rules::FILE_NAME),
        "{\"rules\": []}",
    )
    .unwrap();
    let scope = crate::code::rules::effective::Scope::of_dir(dir.path());
    let (snapshot, seen) = super::snapshot(&folder, &scope).unwrap();
    eprintln!(
        "this repository: {} files read of {} found",
        snapshot.len(),
        seen.found
    );
    Some((folder, snapshot))
}

/// (head) The architecture and the folders' pages of this repository, as
/// a full reading leaves them, are within their bounds (on 209c6fac8 the
/// architecture took 0.471 MiB for 0.362 counted).
#[test]
fn b27_the_architecture_of_this_repository_is_within_its_bound() {
    let Some((folder, snapshot)) = this_repository() else {
        eprintln!("B27 this repository: SUBROSA_WIKI_REPO not set, skipped");
        return;
    };
    let wiki = realistic_wiki(&folder, &snapshot, 8);
    let seen = derived_parts_within_their_bounds(&folder, &snapshot, &wiki);
    eprintln!(
        "B27 this repository: {} derived parts; the architecture {:?}",
        seen.len(),
        seen.last()
    );
}

/// (head) A first reading of this repository asks, of the disk, what it is
/// expected to write and at most three times what the wiki it leaves
/// takes (its peak is twice that wiki: see `room_for`); on 209c6fac8 it
/// asked 4 059 MiB for 306 written, thirteen times.
#[test]
fn b28_the_room_of_a_first_reading_of_this_repository() {
    let Some((folder, snapshot)) = this_repository() else {
        eprintln!("B28 this repository: SUBROSA_WIKI_REPO not set, skipped");
        return;
    };
    let mut fresh = Wiki::new(&folder);
    let changes = read::update_index(&mut fresh, &snapshot);
    let room = super::room_for(
        &fresh,
        &snapshot,
        &changes.cut,
        read::MAX_EMBEDDED_PER_READ,
        None,
        true,
    );
    let wiki = realistic_wiki(&folder, &snapshot, 8);
    let keys: BTreeSet<String> = wiki
        .files
        .keys()
        .map(|p| store::chunk_of_file(p))
        .chain(
            wiki.pages
                .iter()
                .filter(|p| p.kind != PageKind::File)
                .map(|p| p.id.clone()),
        )
        .collect();
    let written: u64 = store::plain_sizes(&wiki, &keys)
        .values()
        .map(|b| store::sealed_size(*b))
        .sum();
    let mib = |b: u64| b as f64 / 1_048_576.0;
    eprintln!(
        "B28 this repository: {} files; a first reading asks {:.1} MiB (largest {:.2} MiB); the wiki it leaves takes {:.1} MiB; ratio {:.2}",
        snapshot.len(),
        mib(room.needed),
        mib(room.largest),
        mib(written),
        room.needed as f64 / written as f64
    );
    assert!(
        room.needed >= written,
        "the room asked is less than the wiki"
    );
    assert!(
        room.needed <= written.saturating_mul(3),
        "the room asked is past three times the wiki"
    );
}

/// (head) A first reading whose pages take what a page is expected to
/// take (sixteen sentences, a summary of 1.4 KiB, vectors of BGE-M3's
/// dimension): the room it asked covers the most the store held at once
/// during it (its peak, at the save that writes every sentence's vector
/// while the version before is still there), and is at most three times
/// it. On 209c6fac8 the room asked was past it many times over (B28); a
/// room counted once and not twice (e9) is less than the peak.
#[test]
fn b28_the_room_of_a_reading_covers_its_peak_and_not_much_more() {
    let files: Vec<(String, String)> = (0..6)
        .map(|i| (format!("src/s{i}.py"), dense(&format!("CANARY-RM{i}"), 120)))
        .collect();
    let f = fx(&files);
    let (reader, embedder) = (Echo::rich(), Kept::new(store::EXPECTED_DIMENSION));
    let ctx = ctx(&f, reader.clone(), embedder, 74);
    let dir = kdir(&f, ctx.key.as_ref());
    let peak = Arc::new(Mutex::new(0u64));
    let (seen, at) = (peak.clone(), dir.clone());
    store::on_write(
        &f.data,
        Some(Box::new(move |write| {
            if write != store::Write::Part {
                let now = dir_bytes(&at);
                let mut most = seen.lock().unwrap();
                *most = (*most).max(now);
            }
            Ok(())
        })),
    );
    let reading = read_folder(&ctx, &f.folder);
    store::on_write(&f.data, None);
    reading.unwrap();
    let wiki = store::load(&f.data, &f.folder, ctx.key.as_ref()).unwrap();
    let claims: usize = wiki.pages.iter().map(|p| p.claims.len()).sum();
    let room = super::ROOMS
        .lock()
        .unwrap()
        .get(&f.data)
        .copied()
        .expect("no room");
    let peak = *peak.lock().unwrap();
    let kept = dir_bytes(&dir);
    eprintln!(
        "B28 peak: room asked {} bytes; the store's peak {peak}, then {kept}; {} pages, {claims} sentences; ratio {:.2}",
        room.needed,
        wiki.pages.len(),
        room.needed as f64 / peak as f64
    );
    assert!(
        claims >= 16 * 6,
        "control: pages of the expected size ({claims})"
    );
    assert!(
        room.needed >= peak,
        "the room asked ({}) is less than the peak ({peak})",
        room.needed
    );
    assert!(
        room.needed <= peak.saturating_mul(3),
        "the room asked ({}) is past three times the peak ({peak})",
        room.needed
    );
}

// ---------------------------------------------------------------------------
// B29: the state in clear confirms no guess
// ---------------------------------------------------------------------------

/// (head) Twelve guessed paths of the folder, six true and six decoys, and
/// the exact contents of the six true: nothing in the store without the
/// key tells them apart. No file of the store holds a digest of any guess
/// in the forms the state used (with or without content), nor a SHA-256 of
/// a path; the state holds counts and parts; its parts are in the order of
/// their random names, not of the paths. On 209c6fac8 the six true paths
/// and their six contents were confirmed by the state.
#[test]
fn b29_the_state_in_clear_confirms_no_guess() {
    let files = files![
        ("src/auth/login.py", &code("CANARY-BL1", 4)),
        ("src/auth/tokens.py", &code("CANARY-BL2", 12)),
        ("src/billing/stripe_webhook.py", &code("CANARY-BL3", 30)),
        (
            "docs/acquisition-roadmap.md",
            "# CANARY-BL4\nWe buy them in March.\nKeep it quiet.\n"
        ),
        ("config/prod.yaml", "db: prod\nhost: x\nport: 5432\n"),
        ("README.md", "# t\nThe tool.\nAsk ops.\n"),
    ];
    let f = fx(&files);
    let (reader, embedder) = (Echo::new(), Kept::new(store::EXPECTED_DIMENSION));
    let ctx = ctx(&f, reader, embedder, 56);
    read_folder(&ctx, &f.folder).unwrap();
    ask(&ctx, &f.folder, "where is the webhook").unwrap();
    let decoys = [
        "src/main.py",
        "docs/roadmap.md",
        "src/billing/paypal.py",
        "src/auth/oauth.py",
        "config/dev.yaml",
        "CHANGELOG.md",
    ];
    let id = store::folder_id(&f.folder);
    let mut digests: Vec<(String, String)> = Vec::new();
    for (path, text) in &files {
        let content = sha256_hex(text.as_bytes());
        digests.push((
            format!("{path} (true)"),
            sha256_hex(format!("subrosa-code-wiki-state\0{id}\0{path}\0").as_bytes()),
        ));
        digests.push((
            format!("{path} (true, content)"),
            sha256_hex(format!("subrosa-code-wiki-state\0{id}\0{path}\0{content}").as_bytes()),
        ));
        digests.push((format!("{path} (true, bare)"), sha256_hex(path.as_bytes())));
    }
    for path in decoys {
        digests.push((
            format!("{path} (decoy)"),
            sha256_hex(format!("subrosa-code-wiki-state\0{id}\0{path}\0").as_bytes()),
        ));
    }
    let mut on_disk = files_of(&kdir(&f, ctx.key.as_ref()));
    on_disk.extend(files_of(&f.data.join(store::DIR_NAME)));
    let confirmed: Vec<&String> = digests
        .iter()
        .filter(|(_, digest)| {
            on_disk
                .values()
                .any(|bytes| bytes.windows(digest.len()).any(|w| w == digest.as_bytes()))
        })
        .map(|(guess, _)| guess)
        .collect();
    assert!(
        confirmed.is_empty(),
        "confirmed without the key: {confirmed:?}"
    );
    let state_name = format!("{id}.state");
    let state: serde_json::Value = serde_json::from_slice(&on_disk[&state_name]).unwrap();
    let fields: BTreeSet<&str> = state
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        BTreeSet::from(["version", "pages", "spent_usd", "parts"]),
        "{state}"
    );
    let names: Vec<String> = state["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part[0].as_str().unwrap().to_string())
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(
        names, sorted,
        "the parts are not in the order of their names"
    );
    assert!(names.len() >= 6, "control: {names:?}");
}

// ---------------------------------------------------------------------------
// B30: the fifth counter-review's survivors
// ---------------------------------------------------------------------------

/// (e1) At the moment the manifest is written, every part it will name is
/// already on disk, whole.
#[test]
fn b30_every_part_is_on_disk_before_the_manifest() {
    let files: Vec<(String, String)> = (0..6)
        .map(|i| (format!("src/f{i}.py"), code(&format!("CANARY-MO{i}"), 3)))
        .collect();
    let f = fx(&files);
    let (reader, embedder) = (Echo::new(), Kept::new(16));
    let ctx = ctx(&f, reader, embedder, 54);
    read_folder(&ctx, &f.folder).unwrap();
    for i in 0..3 {
        std::fs::write(
            f.folder.join(format!("src/f{i}.py")),
            code(&format!("CANARY-MN{i}"), 3),
        )
        .unwrap();
    }
    let at_manifest: Arc<Mutex<Vec<BTreeMap<String, u64>>>> = Arc::new(Mutex::new(Vec::new()));
    let (seen, dir) = (at_manifest.clone(), kdir(&f, ctx.key.as_ref()));
    store::on_write(
        &f.data,
        Some(Box::new(move |write| {
            if write == store::Write::Manifest {
                let parts = files_of(&dir)
                    .into_iter()
                    .filter(|(name, _)| name.ends_with(".part"))
                    .map(|(name, bytes)| (name, bytes.len() as u64))
                    .collect();
                seen.lock().unwrap().push(parts);
            }
            Ok(())
        })),
    );
    let read = read_folder(&ctx, &f.folder);
    store::on_write(&f.data, None);
    read.unwrap();
    let last = at_manifest
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("no manifest written");
    let missing: Vec<String> = store::part_files(&f.data, &f.folder, ctx.key.as_ref())
        .into_iter()
        .filter(|(_, path, bytes)| {
            last.get(&path.file_name().unwrap().to_string_lossy().into_owned()) != Some(bytes)
        })
        .map(|(chunk, _, _)| chunk)
        .collect();
    assert!(
        missing.is_empty(),
        "named, not on disk whole when the manifest was written: {missing:?}"
    );
}

/// (e3) A folder of exactly M = 4 000 files is not too many; one more is,
/// and a reading is refused before anything is paid.
#[test]
fn b30_four_thousand_files_are_not_too_many_and_one_more_is() {
    let f = fx(&[]);
    for i in 0..source::MAX_FILES {
        let at = f.folder.join(format!("d{}/f{i}.py", i / 500));
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, format!("x_{i} = {i}\n")).unwrap();
    }
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader.clone(), embedder.clone(), 57);
    assert_eq!(
        status(&ctx, &f.folder).wiki.too_many_files,
        0,
        "4 000 files said too many"
    );
    std::fs::write(f.folder.join("d0/one-more.py"), "y = 1\n").unwrap();
    assert_eq!(
        status(&ctx, &f.folder).wiki.too_many_files,
        source::MAX_FILES + 1
    );
    let refused = read_folder(&ctx, &f.folder).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_wiki_too_many_files");
    assert_eq!((reader.count(), embedder.count()), (0, 0), "paid");
}

/// (e6) A part gone from the disk between a load and a save: the save
/// writes it again, it is not kept as if it were there.
#[test]
fn b30_a_part_gone_before_a_save_is_written_again() {
    let f = fx(&files![
        ("src/a.py", &code("CANARY-G1", 3)),
        ("src/b.py", &code("CANARY-G2", 3))
    ]);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader, embedder, 58);
    read_folder(&ctx, &f.folder).unwrap();
    let wiki = store::load(&f.data, &f.folder, ctx.key.as_ref()).unwrap();
    assert_eq!(wiki.damaged_parts, 0, "control");
    std::fs::remove_file(part_of(&f, ctx.key.as_ref(), "file:src/a.py")).unwrap();
    let saved = store::save(&f.data, &f.folder, &wiki, ctx.key.as_ref()).unwrap();
    assert!(saved.parts_written >= 1, "{saved:?}");
    let again = store::load(&f.data, &f.folder, ctx.key.as_ref()).unwrap();
    assert_eq!(again.damaged_parts, 0, "a part kept that was not on disk");
}

/// (e12) The free space is read on the store's own disk: the folder it
/// lives in, never another (the root's).
#[test]
fn b30_the_free_space_is_read_on_the_stores_disk() {
    let f = fx(&files![("src/a.py", &code("CANARY-F1", 3))]);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader, embedder, 59);
    store::STATFS_AT.with(|seen| *seen.borrow_mut() = None);
    read_folder(&ctx, &f.folder).unwrap();
    let seen = store::STATFS_AT
        .with(|seen| seen.borrow().clone())
        .expect("no free space read");
    assert!(
        seen.starts_with(&f.data),
        "the free space read on {}",
        seen.display()
    );
}

/// (e13) A writer that does not hold the lock (a file system whose `flock`
/// is local to one machine): its parts, written and not yet named, are not
/// removed by another save as leftovers; they go only after an hour. Its
/// parts are written here by a save of the same folder and key elsewhere,
/// then put in this store as fresh files, its manifest after the other
/// save, as it would land.
#[test]
fn b30_the_fresh_parts_of_a_save_under_way_are_never_leftovers() {
    let f = fx(&[]);
    let elsewhere = tempfile::tempdir().unwrap();
    let key = Held::from_bytes([60; 32]);
    let wiki_of = |tag: &str| {
        let snapshot: read::Snapshot = (0..3)
            .map(|i| {
                (
                    format!("src/{tag}{i}.py"),
                    code(&format!("CANARY-W{tag}{i}"), 2),
                )
            })
            .collect();
        let mut wiki = Wiki::new(&f.folder);
        read::update_index(&mut wiki, &snapshot);
        wiki
    };
    store::save(elsewhere.path(), &f.folder, &wiki_of("a"), &key).unwrap();
    let under_way = files_of(&store::dir_of(elsewhere.path(), &[60; 32]));
    let dir = store::dir_of(&f.data, &[60; 32]);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in under_way.iter().filter(|(name, _)| name.ends_with(".part")) {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    store::save(&f.data, &f.folder, &wiki_of("b"), &key).unwrap();
    for (name, bytes) in under_way
        .iter()
        .filter(|(name, _)| !name.ends_with(".part"))
    {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let wiki = store::load(&f.data, &f.folder, &key).unwrap();
    assert_eq!(wiki.files.len(), 3, "control: the first save's wiki");
    assert_eq!(
        wiki.damaged_parts, 0,
        "a save under way lost its parts: {:?}",
        wiki.damaged
    );
}

/// (e15) Without the key, a part of another size than the manifest names
/// (a block longer) is seen, as a part gone is.
#[test]
fn b30_a_part_of_another_size_is_seen_without_the_key() {
    let f = fx(&files![
        ("src/a.py", &code("CANARY-S1", 3)),
        ("src/b.py", &code("CANARY-S2", 3))
    ]);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader.clone(), embedder.clone(), 61);
    read_folder(&ctx, &f.folder).unwrap();
    store::remember_owner(&f.data, "app", &[61; 32]).unwrap();
    let blind = ctx_key(
        &f.data,
        reader,
        Some(embedder),
        Arc::new(NotHeld(Held::from_bytes([61; 32]))),
    );
    assert_eq!(status(&blind, &f.folder).wiki.damaged_parts, 0, "control");
    let part = part_of(&f, ctx.key.as_ref(), "file:src/a.py");
    let mut bytes = std::fs::read(&part).unwrap();
    // The state in clear rounds a size up to a block (eighth pass, B31):
    // a part of another size by a whole block is seen.
    bytes.resize(bytes.len() + store::SIZE_BLOCK as usize, 0);
    std::fs::write(&part, &bytes).unwrap();
    let told = status(&blind, &f.folder).wiki;
    assert_eq!((told.damaged_parts, told.damaged_pages), (1, 1), "{told:?}");
}

// ---------------------------------------------------------------------------
// The cause of a refusal for room, in the six languages
// ---------------------------------------------------------------------------

/// (head) A disk without the room a reading needs: the refusal says its
/// cause in the person's language, the numbers in it, never the English.
#[test]
fn p8_the_room_refused_is_said_in_six_languages() {
    use crate::i18n::Locale;
    let f = fx(&files![("src/a.py", &code("CANARY-P8", 3))]);
    let (reader, embedder) = (Echo::new(), Kept::new(8));
    let ctx = ctx(&f, reader.clone(), embedder, 62);
    store::fake_free(&f.data, Some(1));
    let refused = |locale| {
        crate::i18n::with_locale(locale, || {
            read_folder(&ctx, &f.folder)
                .map(|_| ())
                .unwrap_err()
                .message
        })
    };
    let english = refused(Locale::En);
    assert!(english.contains("MiB needed, 0 MiB free"), "{english}");
    for (locale, words) in [
        (Locale::Fr, "Mio nécessaires, 0 Mio libres"),
        (Locale::De, "MiB benötigt, 0 MiB frei"),
        (Locale::Es, "MiB necesarios, 0 MiB libres"),
        (Locale::It, "MiB necessari, 0 MiB liberi"),
        (Locale::PtBr, "MiB necessários, 0 MiB livres"),
    ] {
        let said = refused(locale);
        assert!(said.contains(words), "{locale:?}: {said}");
        assert!(
            !said.contains("needed"),
            "{locale:?}: the cause in English: {said}"
        );
    }
    store::fake_free(&f.data, None);
    assert_eq!(reader.count(), 0, "paid");
}
