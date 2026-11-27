//! The code wiki's second pass (lot C8.3, ADR-0144 addendum): the marks
//! asked where the process reads its rules (M1), a secret known by what it
//! is (M2), a citation never moved by a guess (M3), and the low findings
//! B1 to B7. The counter-review's red tests are here, green.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::ask::Options;
use super::cite::{self, Check};
use super::key::{Held, WikiKey};
use super::model::{Answered, Embedded, Embedder, Reader, Reply};
use super::tests::{toy, Toy};
use super::{source, store, Context};
use crate::domain::types::AppError;

/// A reader that writes, for a map pass, one fact citing `cite_line`, and
/// keeps every call; its answers can fail (an empty billed reply, then an
/// error).
struct Scripted {
    cite_line: usize,
    calls: Mutex<Vec<(String, String)>>,
    fail_answers: bool,
    answers: AtomicUsize,
}

impl Scripted {
    fn new(cite_line: usize) -> Self {
        Self {
            cite_line,
            calls: Mutex::new(Vec::new()),
            fail_answers: false,
            answers: AtomicUsize::new(0),
        }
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
        let line = self.cite_line;
        let is_map = system == super::prompts::MAP_SYSTEM;
        let is_answer = system == super::prompts::ANSWER_SYSTEM;
        let n = if is_answer {
            self.answers.fetch_add(1, Ordering::SeqCst)
        } else {
            0
        };
        let fail = self.fail_answers && is_answer;
        Box::pin(async move {
            if fail {
                return if n == 0 {
                    Ok(Reply {
                        content: String::new(),
                        cost_usd: 0.002,
                        ..Reply::default()
                    })
                } else {
                    Err("status 503".to_string())
                };
            }
            let content = if is_map {
                format!(
                    "SUMMARY: A file.\n- The function returns nil when nothing is wrong [L{line}]"
                )
            } else if is_answer {
                "It is there.".to_string()
            } else {
                "SUMMARY: A folder.".to_string()
            };
            Ok(Reply {
                content,
                cost_usd: 0.001,
                ..Reply::default()
            })
        })
    }
}

/// An embedder that keeps every text it is sent.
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

/// A key that counts how often it is asked, never held.
struct Counting {
    inner: Held,
    asked: AtomicUsize,
}

impl WikiKey for Counting {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.inner.key()
    }
}

/// A keychain that refuses the key.
struct Refused;

impl WikiKey for Refused {
    fn key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, AppError> {
        Err(AppError::new("code_wiki_key_unavailable", "refused"))
    }
}

fn ctx_with(toy: &Toy, reader: Arc<dyn Reader>, key: Arc<dyn WikiKey>) -> (Context, Arc<Flat>) {
    let person = toy.person();
    let embedder = Arc::new(Flat::default());
    (
        Context {
            data_dir: toy.data.clone(),
            person: Arc::new(move || person.clone()),
            key,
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

fn registered(budget: f64) -> (String, String, Arc<crate::code::guard::RunGuard>) {
    use crate::code::guard::{self, Driver, RunGuard};
    let run_id = format!("run_pass2_{}", rand::random::<u64>());
    let session = format!("session_{run_id}");
    let g = Arc::new(RunGuard::new(
        run_id.clone(),
        Driver::App,
        Some(budget),
        0.0,
    ));
    guard::register(&session, g.clone());
    (run_id, session, g)
}

fn person_ask(ctx: &Context, toy: &Toy, question: &str) -> Result<super::ask::Answer, AppError> {
    rt().block_on(super::ask_with(
        ctx,
        &toy.folder,
        question,
        Options { repo_map: false },
        super::Asker::Person,
    ))
}

const PY: &str = "def a():\n    return 1\n\n\ndef b():\n    return 2\n";

// ---------------------------------------------------------------------------
// M1: the marks are asked where the process reads its rules
// ---------------------------------------------------------------------------

/// The CLI's layout: the person's rules live in `<data>/code-cli/`, where
/// every rule of a CLI run reads them. The wiki the CLI carries asks the
/// marks there, never at a path of its own.
#[test]
fn the_cli_wiki_asks_the_marks_where_the_cli_reads_its_rules() {
    let toy = toy(&[
        ("src/app.py", PY),
        (
            "ops/prod-notes.txt",
            "The password is CANARY-MARKED-22.\nRotate it.\nAsk ops.\n",
        ),
        ("ops/other.txt", "Other notes.\nLine two.\nLine three.\n"),
    ]);
    let cli_dir = toy.data.join("code-cli");
    std::fs::create_dir_all(&cli_dir).unwrap();
    std::fs::write(
        cli_dir.join(crate::code::rules::FILE_NAME),
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": "ops/prod-notes.txt", "action": "deny"}]})
            .to_string(),
    )
    .unwrap();
    let config = tempfile::tempdir().unwrap();
    let held = crate::code::rules::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // What `subrosa-code wiki` does before it acts, then the context the CLI
    // installs; only the models and the key are the test's.
    super::cli::prepare(&toy.data, config.path());
    assert_eq!(
        crate::code::rules::person_path(),
        Some(cli_dir.join(crate::code::rules::FILE_NAME))
    );
    let reader = Arc::new(Scripted::new(1));
    let embedder = Arc::new(Flat::default());
    let ctx = Context {
        key: Arc::new(Held::from_bytes([21; 32])),
        reader: reader.clone(),
        embedder: Some(embedder.clone()),
        ..super::cli_context(
            &toy.data,
            "http://127.0.0.1:9",
            &crate::redacted::Redacted::new("cdm_test_not_a_key".to_string()),
            super::model::WIKI_MODEL,
        )
    };
    let person = (ctx.person)();
    drop(held);
    assert_eq!(
        person.rules,
        Some(cli_dir.join(crate::code::rules::FILE_NAME))
    );
    let (snapshot, _) = super::snapshot(&toy.folder, &person).unwrap();
    assert!(
        !snapshot.contains_key("ops/prod-notes.txt"),
        "the marked file was read"
    );
    assert!(snapshot.contains_key("ops/other.txt"));
    let ctx = Context {
        person: Arc::new(move || person.clone()),
        ..ctx
    };
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    person_ask(&ctx, &toy, "what is the production password").unwrap();
    let sent: Vec<String> = reader
        .sent()
        .into_iter()
        .chain(embedder.texts.lock().unwrap().iter().cloned())
        .collect();
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|text| !text.contains("CANARY-MARKED-22")));
}

/// A process whose person's rules are not known reads nothing: the marks
/// are never guessed.
#[test]
fn without_the_persons_rules_nothing_is_read() {
    let toy = toy(&[("src/app.py", PY)]);
    let reader = Arc::new(Scripted::new(1));
    let (mut ctx, embedder) = ctx_with(&toy, reader.clone(), Arc::new(Held::from_bytes([22; 32])));
    ctx.person = Arc::new(|| source::Person {
        rules: None,
        home: None,
    });
    let error = rt()
        .block_on(super::read_with(&ctx, &toy.folder))
        .unwrap_err();
    assert_eq!(error.code, "code_wiki_no_rules");
    assert!(person_ask(&ctx, &toy, "what does a return").is_err());
    assert_eq!(reader.count(), 0);
    assert!(embedder.texts.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// M2: a secret is known by what it is, not by its name
// ---------------------------------------------------------------------------

#[test]
fn another_name_of_a_secret_never_enters() {
    let toy = toy(&[
        ("src/app.py", PY),
        (".env", "API_TOKEN=CANARY-HL-12\n"),
        (
            "ops/prod-notes.txt",
            "The password is CANARY-MARKED-31.\nRotate it.\nAsk ops.\n",
        ),
        (
            "src/shared.py",
            "def shared():\n    return 7\n\n\ndef other():\n    return 8\n",
        ),
    ]);
    std::fs::write(
        toy.data.join(crate::code::rules::FILE_NAME),
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": "ops/prod-notes.txt", "action": "deny"}]})
            .to_string(),
    )
    .unwrap();
    let folder = &toy.folder;
    std::fs::create_dir_all(folder.join("docs")).unwrap();
    // Hard links, under names no list knows: to the folder's `.env`, to a
    // file the person marked, and to a key of the home's credential
    // folders (the test's own home).
    std::fs::hard_link(folder.join(".env"), folder.join("docs/notes.txt")).unwrap();
    std::fs::hard_link(
        folder.join("ops/prod-notes.txt"),
        folder.join("docs/copy.txt"),
    )
    .unwrap();
    std::fs::create_dir_all(toy.home.join(".ssh")).unwrap();
    std::fs::write(
        toy.home.join(".ssh/id_work"),
        "CANARY-HOMEKEY-41\nline\nline\n",
    )
    .unwrap();
    std::fs::hard_link(toy.home.join(".ssh/id_work"), folder.join("docs/key.txt")).unwrap();
    // A link: never followed.
    std::os::unix::fs::symlink(folder.join(".env"), folder.join("docs/link.txt")).unwrap();
    // Two names of a file that is no secret: it enters (not every file of
    // more than one name is kept out, only the other names of a secret).
    std::fs::hard_link(folder.join("src/shared.py"), folder.join("src/twin.py")).unwrap();
    let reader = Arc::new(Scripted::new(1));
    let (ctx, embedder) = ctx_with(&toy, reader.clone(), Arc::new(Held::from_bytes([23; 32])));
    let (snapshot, _) = super::snapshot(folder, &toy.person()).unwrap();
    for out in [
        "docs/notes.txt",
        "docs/copy.txt",
        "docs/key.txt",
        "docs/link.txt",
        ".env",
    ] {
        assert!(!snapshot.contains_key(out), "{out} was read");
    }
    assert!(snapshot.contains_key("src/shared.py") && snapshot.contains_key("src/twin.py"));
    rt().block_on(super::read_with(&ctx, folder)).unwrap();
    person_ask(&ctx, &toy, "where is the api token").unwrap();
    let sent: Vec<String> = reader
        .sent()
        .into_iter()
        .chain(embedder.texts.lock().unwrap().iter().cloned())
        .collect();
    for canary in ["CANARY-HL-12", "CANARY-MARKED-31", "CANARY-HOMEKEY-41"] {
        assert!(
            sent.iter().all(|text| !text.contains(canary)),
            "{canary} left"
        );
    }
    let wiki = store::load(&toy.data, folder, ctx.key.as_ref()).unwrap();
    assert!(!wiki.files.contains_key("docs/notes.txt"));
}

/// The walk of the sensitive files skips nothing the folder's walk skips:
/// a marked file in a folder `.gitignore` names, and one deeper than the
/// folder's walk goes, are found, and another name of each stays out.
#[test]
fn another_name_of_a_marked_file_the_folders_walk_never_sees_stays_out() {
    let deep: String = (0..crate::code::structure::walk::MAX_DEPTH + 2)
        .map(|_| "d/")
        .collect::<String>();
    let deep_file = format!("{deep}vault-deep.txt");
    let toy = toy(&[
        ("src/app.py", PY),
        (".gitignore", "private/\n"),
        (
            "private/vault.txt",
            "CANARY-IGNORED-51 line\nline two\nline three\n",
        ),
        (&deep_file, "CANARY-DEEP-52 line\nline two\nline three\n"),
    ]);
    std::fs::write(
        toy.data.join(crate::code::rules::FILE_NAME),
        serde_json::json!({"rules": [
            {"tool": "secret_file", "pattern": "private/vault.txt", "action": "deny"},
            {"tool": "secret_file", "pattern": "vault-deep.txt", "action": "deny"}
        ]})
        .to_string(),
    )
    .unwrap();
    let folder = &toy.folder;
    std::fs::create_dir_all(folder.join("docs")).unwrap();
    std::fs::hard_link(
        folder.join("private/vault.txt"),
        folder.join("docs/ignored-copy.txt"),
    )
    .unwrap();
    std::fs::hard_link(folder.join(&deep_file), folder.join("docs/deep-copy.txt")).unwrap();
    let (snapshot, _) = super::snapshot(folder, &toy.person()).unwrap();
    assert!(snapshot.contains_key("src/app.py"));
    for out in [
        "docs/ignored-copy.txt",
        "docs/deep-copy.txt",
        "private/vault.txt",
    ] {
        assert!(!snapshot.contains_key(out), "{out} was read");
    }
    assert!(snapshot
        .values()
        .all(|text| !text.contains("CANARY-IGNORED-51") && !text.contains("CANARY-DEEP-52")));
}

/// A walk of the sensitive files that does not see everything: any file of
/// more than one name is not known, so it stays out (fail closed).
#[test]
fn when_the_sensitive_walk_is_cut_a_file_of_two_names_stays_out() {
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
    let (whole, _) = super::snapshot(&toy.folder, &toy.person()).unwrap();
    assert!(
        whole.contains_key("src/twin.py"),
        "a walk that saw everything lets it in"
    );
    super::source::TEST_SENSITIVE_ENTRIES.with(|limit| limit.set(Some(1)));
    let cut = super::snapshot(&toy.folder, &toy.person());
    super::source::TEST_SENSITIVE_ENTRIES.with(|limit| limit.set(None));
    let (cut, _) = cut.unwrap();
    assert!(
        cut.contains_key("src/app.py"),
        "a file of one name is still read"
    );
    assert!(!cut.contains_key("src/twin.py") && !cut.contains_key("src/shared.py"));
}

// ---------------------------------------------------------------------------
// M3: a citation is never moved by a guess
// ---------------------------------------------------------------------------

/// Go: `b`'s `return nil` (line 11) has the same text as `a`'s (line 4).
const DUP: &str = "package x\n\nfunc a() error {\n\treturn nil\n}\n\nfunc b() error {\n\tif bad() {\n\t\treturn errBad\n\t}\n\treturn nil\n}\n";

#[test]
fn unique_lines_hold_move_and_go() {
    let lines: Vec<&str> = DUP.lines().collect();
    let cite = cite::of_line("x.go", 9, &lines).unwrap();
    assert_eq!(cite::check(&cite, Some(&lines)), Check::Holds);
    let inserted = DUP.replacen("func b", "// b checks\nfunc b", 1);
    let l2: Vec<&str> = inserted.lines().collect();
    assert_eq!(cite::check(&cite, Some(&l2)), Check::Moved(10));
    let edited = DUP.replace("return errBad", "return errWorse");
    let l3: Vec<&str> = edited.lines().collect();
    assert_eq!(cite::check(&cite, Some(&l3)), Check::Gone);
}

/// A cited line whose text another line repeats: one line inserted above
/// it shows it at its new number, never at the first line that reads the
/// same (the counter-review's red test).
#[test]
fn an_insertion_above_a_repeated_line_keeps_its_citation() {
    let lines: Vec<&str> = DUP.lines().collect();
    let cite = cite::of_line("x.go", 11, &lines).unwrap();
    let inserted = DUP.replacen("func b", "// b checks\nfunc b", 1);
    let now: Vec<&str> = inserted.lines().collect();
    assert_eq!(now[11], "\treturn nil", "b's return is line 12 now");
    assert_eq!(cite::check(&cite, Some(&now)), Check::Moved(12));
}

/// A cited line deleted while another reads the same: gone, never "moved"
/// to the other function (the counter-review's red test).
#[test]
fn a_deleted_repeated_line_is_gone_not_moved() {
    let lines: Vec<&str> = DUP.lines().collect();
    let cite = cite::of_line("x.go", 11, &lines).unwrap();
    let deleted = DUP.replace("\t}\n\treturn nil\n}\n", "\t}\n\treturn errOther\n}\n");
    let now: Vec<&str> = deleted.lines().collect();
    assert_eq!(cite::check(&cite, Some(&now)), Check::Gone);
}

/// The same through the real path: a reading cites b's `return nil`, the
/// line is deleted, and the next answer neither cites a line of `a` for it
/// nor stays silent (the counter-review's red test).
#[test]
fn through_the_real_path_a_deleted_repeated_line_is_said() {
    let toy = toy(&[
        ("x.go", DUP),
        ("y.go", "package x\n\nfunc y() int {\n\treturn 1\n}\n"),
    ]);
    let reader = Arc::new(Scripted::new(11));
    let (ctx, _) = ctx_with(&toy, reader.clone(), Arc::new(Held::from_bytes([3; 32])));
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    std::fs::write(
        toy.folder.join("x.go"),
        DUP.replace("\t}\n\treturn nil\n}\n", "\t}\n\treturn errOther\n}\n"),
    )
    .unwrap();
    let answer = person_ask(
        &ctx,
        &toy,
        "what does the function return when nothing is wrong",
    )
    .unwrap();
    let prompt = reader.last_answer_prompt();
    assert!(
        !prompt.contains("returns nil when nothing is wrong [x.go:4]"),
        "the sentence about b is given at a's line:\n{prompt}"
    );
    assert!(answer.note.contains("no longer there"), "{}", answer.note);
    assert_eq!(answer.wiki.gone_claims, 1);
}

/// Several lines keep the context: which one is not known, so the sentence
/// is left out and the note says so; never the first of them.
#[test]
fn a_citation_several_lines_could_be_is_ambiguous() {
    let text = "# Steps\n\nstep\n- run\nend\n\nstep\n- run\nend\n";
    let lines: Vec<&str> = text.lines().collect();
    let cite = cite::of_line("STEPS.md", 4, &lines).unwrap();
    // Unchanged: it holds where it was.
    assert_eq!(cite::check(&cite, Some(&lines)), Check::Holds);
    // A line inserted at the top: two lines now read as it did, in the
    // same context, and neither is at its number.
    let shifted = format!("intro\n{text}");
    let now: Vec<&str> = shifted.lines().collect();
    assert_eq!(cite::check(&cite, Some(&now)), Check::Ambiguous);
    assert!(!Check::Ambiguous.readable() && !Check::Gone.readable());
    // Through a wiki: the sentence is not given, and it is counted.
    let mut snapshot = BTreeMap::new();
    snapshot.insert("STEPS.md".to_string(), shifted.clone());
    let mut wiki = store::Wiki::new(Path::new("/toy"));
    super::read::update_index(&mut wiki, &snapshot);
    wiki.pages.push(store::Page {
        id: "file:STEPS.md".into(),
        kind: store::PageKind::File,
        title: "STEPS.md".into(),
        summary: "Steps.".into(),
        claims: vec![store::Claim {
            text: "each step runs the thing".into(),
            cite,
            vector: None,
        }],
        from: source::hash(text.as_bytes()),
    });
    let built = super::ask::context(
        &wiki,
        &snapshot,
        "step run",
        None,
        Options { repo_map: false },
    );
    assert!(
        !built.user.contains("each step runs the thing"),
        "{}",
        built.user
    );
    let state = super::ask::state_of(&wiki, &snapshot, false);
    assert_eq!((state.ambiguous_claims, state.gone_claims), (1, 0));
    assert!(super::ask::note_of(&state).contains("several places"));
}

// ---------------------------------------------------------------------------
// B1: a failed answer's cost is the run's
// ---------------------------------------------------------------------------

#[test]
fn a_failed_answer_counts_what_it_cost() {
    let toy = toy(&[("src/a.py", PY)]);
    let mut scripted = Scripted::new(1);
    scripted.fail_answers = true;
    let (ctx, _) = ctx_with(
        &toy,
        Arc::new(scripted),
        Arc::new(Held::from_bytes([9; 32])),
    );
    let (run_id, session, guard) = registered(0.05);
    let outcome = rt().block_on(super::ask_with(
        &ctx,
        &toy.folder,
        "what does a return",
        Options { repo_map: false },
        super::Asker::Agent { run_id },
    ));
    let spent = guard.spent_usd();
    crate::code::guard::unregister(&session);
    assert!(outcome.is_err());
    // The empty first reply was billed $0.002 and the question's vector
    // $0.0003: both were spent on the run's behalf.
    assert!(
        spent >= 0.002 + 0.0003 - 1e-9,
        "the run was charged {spent}"
    );
}

// ---------------------------------------------------------------------------
// B2: the key before anything is paid
// ---------------------------------------------------------------------------

#[test]
fn a_refused_key_costs_nothing() {
    let toy = toy(&[("src/a.py", PY)]);
    let reader = Arc::new(Scripted::new(1));
    let (ctx, embedder) = ctx_with(&toy, reader.clone(), Arc::new(Refused));
    let error = rt()
        .block_on(super::read_with(&ctx, &toy.folder))
        .unwrap_err();
    assert_eq!(error.code, "code_wiki_key_unavailable");
    assert!(person_ask(&ctx, &toy, "what does a return").is_err());
    let (run_id, session, guard) = registered(0.05);
    let agent = rt().block_on(super::ask_with(
        &ctx,
        &toy.folder,
        "what does a return",
        Options { repo_map: false },
        super::Asker::Agent { run_id },
    ));
    let left = guard.try_reserve_side(10.0, 0.0).unwrap_or(0.0);
    crate::code::guard::unregister(&session);
    assert!(agent.is_err());
    assert!((left - 0.05).abs() < 1e-12, "a hold was kept: {left}");
    assert_eq!(reader.count(), 0, "a model was paid");
    assert!(
        embedder.texts.lock().unwrap().is_empty(),
        "vectors were paid"
    );
    assert!(!store::path_of(&toy.data, &toy.folder).exists());
}

// ---------------------------------------------------------------------------
// B3: `status` never reads or writes a keychain
// ---------------------------------------------------------------------------

#[test]
fn status_and_forget_ask_no_key() {
    let toy = toy(&[("src/a.py", PY), ("src/b.py", PY)]);
    let reader = Arc::new(Scripted::new(1));
    let (ctx, _) = ctx_with(&toy, reader.clone(), Arc::new(Held::from_bytes([8; 32])));
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let counting = Arc::new(Counting {
        inner: Held::from_bytes([8; 32]),
        asked: AtomicUsize::new(0),
    });
    let (ctx, _) = ctx_with(&toy, reader.clone(), counting.clone());
    let calls = reader.count();
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert!(status.wiki.read && status.to_read == 0, "{status:?}");
    assert!(!status.wiki.claims_checked);
    // A changed file is named without the key.
    std::fs::write(toy.folder.join("src/b.py"), PY.replace("2", "3")).unwrap();
    let status = rt()
        .block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(
        (status.to_read, status.wiki.stale.clone()),
        (1, vec!["src/b.py".to_string()])
    );
    rt().block_on(super::forget_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(counting.asked.load(Ordering::SeqCst), 0, "a key was asked");
    assert_eq!(reader.count(), calls, "a model was asked");
    assert!(!store::manifest_path(&toy.data, &toy.folder).exists());
}

/// The CLI's own keychain key, a fresh one: `status` and `forget` never
/// ask the keychain; a reading asks it, and it is refused (a test's
/// keychain never answers) before anything is paid.
#[test]
fn the_keychain_key_is_asked_by_a_reading_never_by_status() {
    let toy = toy(&[("src/a.py", PY)]);
    let keychain: &'static super::key::Keychain =
        Box::leak(Box::new(super::key::Keychain::new("test")));
    let reader = Arc::new(Scripted::new(1));
    let (ctx, _) = ctx_with(&toy, reader.clone(), Arc::new(keychain));
    rt().block_on(super::status_with(&ctx, &toy.folder))
        .unwrap();
    rt().block_on(super::forget_with(&ctx, &toy.folder))
        .unwrap();
    assert_eq!(keychain.asks.load(Ordering::SeqCst), 0);
    assert!(rt().block_on(super::read_with(&ctx, &toy.folder)).is_err());
    assert_eq!(keychain.asks.load(Ordering::SeqCst), 1);
    assert_eq!(reader.count(), 0);
}

/// What `status` reads without the key holds no name and no text.
#[test]
fn the_manifest_names_nothing() {
    let marker = "zebra_quokka_marker_fn";
    let toy = toy(&[(
        "src/zebra.py",
        &format!("def {marker}():\n    return 1\n\n\ndef other():\n    return 2\n"),
    )]);
    let (ctx, _) = ctx_with(
        &toy,
        Arc::new(Scripted::new(1)),
        Arc::new(Held::from_bytes([5; 32])),
    );
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    let raw = std::fs::read(store::manifest_path(&toy.data, &toy.folder)).unwrap();
    for needle in [
        marker,
        "src/zebra.py",
        "zebra",
        &*toy.folder.to_string_lossy(),
    ] {
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle} in clear"
        );
    }
    // Another key held: the wiki reads as not read (never half open).
    let (other, _) = ctx_with(
        &toy,
        Arc::new(Scripted::new(1)),
        Arc::new(Held::from_bytes([6; 32])),
    );
    let status = rt()
        .block_on(super::status_with(&other, &toy.folder))
        .unwrap();
    assert!(!status.wiki.read && status.to_read == 1, "{status:?}");
}

// ---------------------------------------------------------------------------
// B4: one masker, the judge's
// ---------------------------------------------------------------------------

const PEM: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAACANARYPEM99AAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\nQyNTUxOQAAACBCANARYPEM98+/abcdefghijklmnopqrstuvwxyz012345==\n-----END OPENSSH PRIVATE KEY-----\n";

#[test]
fn a_pem_key_and_an_aws_key_never_leave() {
    let setup = format!(
        "# Setup\n\nThe deploy key:\n\n{PEM}\nAWS: AKIAQ3EGCANARYAWS7 here.\naws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCANARYAWS8\n\nDone.\n"
    );
    // The judge's masker, line for line: the numbers stay true.
    let out = super::read::outgoing(&setup);
    assert_eq!(out.lines().count(), setup.lines().count());
    assert!(!out.contains("CANARYPEM9"), "{out}");
    assert!(!out.contains("AKIAQ3EG"), "{out}");
    assert!(!out.contains("CANARYAWS8"), "{out}");
    assert!(out.contains("Done.") && out.contains("The deploy key:"));
    let toy = toy(&[("docs/setup.md", &setup), ("src/a.py", PY)]);
    let reader = Arc::new(Scripted::new(3));
    let (ctx, embedder) = ctx_with(&toy, reader.clone(), Arc::new(Held::from_bytes([24; 32])));
    rt().block_on(super::read_with(&ctx, &toy.folder)).unwrap();
    person_ask(&ctx, &toy, "what is the deploy key, AKIA").unwrap();
    let sent: Vec<String> = reader
        .sent()
        .into_iter()
        .chain(embedder.texts.lock().unwrap().iter().cloned())
        .collect();
    assert!(sent.iter().any(|text| text.contains("The deploy key")));
    for canary in ["CANARYPEM9", "AKIAQ3EGCANARYAWS7", "CANARYAWS8"] {
        assert!(
            sent.iter().all(|text| !text.contains(canary)),
            "{canary} left"
        );
    }
}

// ---------------------------------------------------------------------------
// B5: the CLI's `wiki` reads the person's settings
// ---------------------------------------------------------------------------

#[test]
fn the_cli_wiki_reads_the_persons_base() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let base = "http://127.0.0.1:9/pass2-base";
    std::fs::write(
        config.path().join("carpe-diem.json"),
        serde_json::json!({"base_url": base}).to_string(),
    )
    .unwrap();
    let held = crate::code::rules::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    super::cli::prepare(data.path(), config.path());
    let read = crate::carpe_diem::settings::file_base_url();
    // Back to the defaults for the other tests.
    let empty = tempfile::tempdir().unwrap();
    crate::carpe_diem::settings::load_from_config_dir(empty.path());
    drop(held);
    assert_eq!(read, base);
}

// ---------------------------------------------------------------------------
// B6: the estimate counts the reasoning
// ---------------------------------------------------------------------------

/// The gate's three readings (2026-11-27): files, characters (from the
/// estimate first shown, inverted), and what each reading cost.
#[test]
fn the_estimate_is_never_below_what_the_gates_readings_cost() {
    for (repo, files, chars, cost) in [
        ("chi", 87, 337_100, 0.0704),
        ("zustand", 114, 639_500, 0.1219),
        ("itsdangerous", 48, 108_450, 0.0378),
    ] {
        let estimate = super::estimate(chars, files);
        assert!(estimate >= cost, "{repo}: {estimate} < {cost}");
        assert!(
            estimate <= cost * 1.35,
            "{repo}: {estimate} far above {cost}"
        );
    }
}

// ---------------------------------------------------------------------------
// B7: the tool is offered only where the wiki is
// ---------------------------------------------------------------------------

/// The claim says whether this process answers the wiki (no test installs
/// it: false here), and an ACP session never installs it.
#[test]
fn the_claim_says_whether_the_wiki_is_here() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let ticket = crate::code::structure::issue_ticket(&root);
    let body = serde_json::json!({"ticket": ticket})
        .to_string()
        .into_bytes();
    let (status, value) = rt()
        .block_on(crate::code::structure::route(
            "POST",
            "/structure/claim",
            &body,
            None,
            false,
        ))
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(
        value["wiki"],
        serde_json::json!(super::installed().is_some())
    );
    assert_eq!(value["wiki"], serde_json::json!(false));
    for source in [
        include_str!("../cli/acp_engine/mod.rs"),
        include_str!("../cli/acp_engine/session.rs"),
    ] {
        assert!(
            !source.contains("wiki::install"),
            "an ACP session installs the wiki"
        );
    }
}

/// The MCP server offers `code_wiki_ask` only when its claim says the wiki
/// is here, and refuses the call otherwise (a real Python, a fake service).
#[test]
fn the_server_offers_the_wiki_only_where_it_is() {
    use std::io::{Read as _, Write as _};
    if !crate::test_python::python3_available("the wiki's offer test") {
        return;
    }
    for wiki in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                let Ok(mut stream) = stream else { continue };
                // The whole request (head and body) before answering: a
                // reply sent while the client still writes resets it.
                let mut request = Vec::new();
                let mut chunk = [0u8; 8192];
                let head = loop {
                    let read = stream.read(&mut chunk).unwrap_or(0);
                    if read == 0 {
                        break String::from_utf8_lossy(&request).to_string();
                    }
                    request.extend_from_slice(&chunk[..read]);
                    let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&request[..end]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break head;
                    }
                };
                let reply = if head.contains("/structure/claim") {
                    serde_json::json!({"token": "t", "folder": "/x", "wiki": wiki}).to_string()
                } else {
                    serde_json::json!({"answer": "asked"}).to_string()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        let scripts = tempfile::tempdir().unwrap();
        let script = crate::code::structure::mcp::write_script(scripts.path()).unwrap();
        let mut child = std::process::Command::new("python3")
            .arg(&script)
            .env(
                crate::code::structure::URL_ENV,
                format!("http://127.0.0.1:{port}"),
            )
            .env(crate::code::structure::TICKET_ENV, "ticket")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let messages = [
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "code_wiki_ask", "arguments": {"question": "q"}}}),
        ];
        let stdin = child.stdin.as_mut().unwrap();
        for message in &messages {
            stdin.write_all(format!("{message}\n").as_bytes()).unwrap();
        }
        drop(child.stdin.take());
        let mut out = String::new();
        child
            .stdout
            .as_mut()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        child.wait().unwrap();
        let replies: Vec<serde_json::Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let names: Vec<&str> = replies[0]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.contains(&"code_wiki_ask"), wiki, "{names:?}");
        assert!(names.contains(&"symbols"), "{names:?}");
        let refused = replies[1]["result"]["isError"] == serde_json::json!(true);
        assert_eq!(refused, !wiki, "{}", replies[1]);
    }
}

/// The description says when the tool serves (point 5), without a rule.
#[test]
fn the_tools_description_says_when_to_use_it() {
    let script = crate::code::structure::mcp::SCRIPT;
    assert!(script.contains("When to use it: before you open"));
    assert!(script.contains("to find where something"));
    assert!(!script.contains("You must"));
}
