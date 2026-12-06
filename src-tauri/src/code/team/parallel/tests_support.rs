//! What the parallel tests stand on: a real git repository in a folder of
//! the test's own, a database with a mandate whose cards have scopes, the
//! loop's effects with the app's data folder, and a fake operator that
//! writes files where the turn runs. The loop, the executor and git are the
//! product's own; only the model is a script (lot C8.5's lesson: a test
//! that does not go through the product's own layout proves nothing).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sqlx::query::query;
use sqlx_sqlite::SqlitePool;

use crate::code::repo_git::test_git;
use crate::code::team::cards::{self, NewCard};
use crate::code::team::orchestrator::budget::Price;
use crate::code::team::orchestrator::drive::{
    self, Adopted, Controlled, Drove, Effects, Judged, Work,
};
use crate::code::team::orchestrator::executor::{self, Call, Operator, Outcome};
use crate::code::team::orchestrator::test_support::{pool, seats, Script, CHECKS, HANDOFF};
use crate::code::team::orchestrator::turns::{TurnReport, TurnRequest};
use crate::code::team::orchestrator::verdict::Case;

/// Whether the trusted git here is one the app's views work with (2.42 or
/// later: the system git of the NUC is older and is the known platform
/// difference). A test that needs git says it was skipped, and why.
pub fn git_ok() -> bool {
    crate::code::repo_git::attribute_source_supported()
}

/// True when the test must stop here, having said why.
pub fn skip() -> bool {
    if git_ok() {
        return false;
    }
    eprintln!(
        "skipped: the trusted git here is older than the app requires (2.42), so no worktree view opens: only a machine with a recent system git exercises this"
    );
    true
}

pub fn sh(dir: &Path, args: &[&str]) -> String {
    let output = test_git().current_dir(dir).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

pub struct Bench {
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    pub data: PathBuf,
    pub pool: SqlitePool,
    pub mandate: String,
}

/// A repository with a few files on `main`, under a folder of the test.
pub fn repository(base: &Path) -> PathBuf {
    let root = base.join("project");
    std::fs::create_dir_all(root.join("src")).unwrap();
    sh(&root, &["init", "-q", "-b", "main"]);
    sh(&root, &["config", "user.name", "Person"]);
    sh(&root, &["config", "user.email", "person@example.org"]);
    sh(&root, &["config", "commit.gpgsign", "false"]);
    for (name, text) in [
        ("src/a.rs", "pub fn a() -> u32 { 1 }\n"),
        ("src/b.rs", "pub fn b() -> u32 { 2 }\n"),
        ("src/c.rs", "pub fn c() -> u32 { 3 }\n"),
        ("src/d.rs", "pub fn d() -> u32 { 4 }\n"),
        (
            "src/types.rs",
            "pub struct Shared {\n    pub one: u32,\n    pub two: u32,\n}\n",
        ),
        ("README.md", "# project\n"),
    ] {
        std::fs::write(root.join(name), text).unwrap();
    }
    sh(&root, &["add", "-A"]);
    sh(&root, &["commit", "-q", "-m", "start"]);
    // The app's spelling (`repo_git::canonical`): plain under Windows, as the
    // launch gives the loop its folder, never the verbatim one of
    // `std::fs::canonicalize`.
    crate::code::repo_git::canonical(root).unwrap()
}

pub fn card(title: &str, scope: &[&str], budget: f64) -> NewCard {
    serde_json::from_value(serde_json::json!({
        "title": title, "objective": format!("Do {title}."), "interface": "fn f() -> u32",
        "checkKind": "red_green", "scope": scope, "budgetUsd": budget,
    }))
    .unwrap()
}

/// A bench: the repository, a database with a mandate holding `cards`, and
/// a loop started with `parallel` builders at most (0: one tree).
pub async fn bench(cards: &[NewCard], parallel: i64) -> Bench {
    try_bench(cards, parallel).await.unwrap()
}

/// `bench`, with the launch's refusal given back (builders in parallel are
/// refused at once where Windows spells the folder as a verbatim path).
pub async fn try_bench(
    cards: &[NewCard],
    parallel: i64,
) -> Result<Bench, crate::domain::types::AppError> {
    let dir = tempfile::tempdir().unwrap();
    let base = crate::code::repo_git::canonical(dir.path()).unwrap();
    let root = repository(&base);
    let data = base.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let pool = pool().await;
    let mandate = "m77".to_string();
    crate::code::team::orchestrator::test_support::mandate(&pool, &mandate).await;
    cards::create(&pool, &mandate, cards, 1_000.0)
        .await
        .unwrap();
    drive::start(
        &pool,
        &crate::code::team::orchestrator::test_support::price_of,
        &drive::Launch {
            mandate_id: &mandate,
            composition: "power",
            seats: &seats(),
            tree: &root.to_string_lossy(),
            brief: "A small Rust project.",
            parallel,
            confirmed: true,
            surface_listening: true,
        },
    )
    .await?;
    Ok(Bench {
        dir,
        root,
        data,
        pool,
        mandate,
    })
}

/// Where the system records no folder identity for a tree (Windows until
/// `confined::Root` reads one from the file's handle: the windows-identity
/// lot), the cleanup refuses rather than erase by a path it cannot prove,
/// and erases nothing. True when that is the case, having checked it; never
/// on Unix, where a tree always records its identity.
pub async fn cleanup_refused_without_identity(b: &Bench, row: &super::rows::TreeRow) -> bool {
    if row.identity() != Some((0, 0)) {
        return false;
    }
    if let Err(why) = refusal_branch_allowed(cfg!(windows), system_identity()) {
        panic!("{why}: {row:?}");
    }
    let refused = super::clean::clear(&b.pool, &b.data, row)
        .await
        .unwrap_err();
    assert_eq!(refused.code, "code_team_clean_unsupported", "{refused:?}");
    assert!(row.path().is_dir(), "the refused cleanup erased the tree");
    eprintln!("the cleanup refuses here: no folder identity on this system yet");
    true
}

/// The identity this system records for a folder made now, read as a tree's
/// is ([`crate::code::confined::Root::identity`]).
pub fn system_identity() -> Option<(u64, u64)> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("probe")).unwrap();
    crate::code::confined::Root::open(dir.path())
        .ok()
        .and_then(|root| root.identity("probe"))
}

/// The guard of the two cleanup tests (audit of the Windows pass, B6): they
/// may check only the refusal where the system is Windows AND records no
/// folder identity. Once Windows records one (the windows-identity lot), a
/// tree still without one is a regression, and a test that would silently
/// check only the refusal fails here instead, so both are verified again
/// against the real cleanup. Pure.
pub fn refusal_branch_allowed(windows: bool, identity: Option<(u64, u64)>) -> Result<(), String> {
    if !windows {
        return Err("a tree records no identity on a system that has one".into());
    }
    if identity.is_some() {
        return Err("Windows records a folder identity now, yet this tree has none: the cleanup tests would check only a refusal; verify them again against the real cleanup".into());
    }
    Ok(())
}

pub async fn card_ids(pool: &SqlitePool, mandate: &str) -> Vec<String> {
    use sqlx::row::Row as _;
    query("SELECT id FROM code_team_tasks WHERE mandate_id = ? ORDER BY position")
        .bind(mandate)
        .fetch_all(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.get("id"))
        .collect()
}

/// The loop's effects with the app's data folder, so trees are made and
/// watched. Everything else is the script.
pub struct Effs {
    pub script: Script,
    pub data: PathBuf,
    /// Written into the folder of a card's control, as a stray process
    /// would after the turn is over: (the card's folder ends with, name, text).
    pub at_control: Mutex<Vec<(String, String, String)>>,
}

impl Effs {
    pub fn new(data: &Path) -> Self {
        Self {
            script: Script::default(),
            data: data.to_path_buf(),
            at_control: Mutex::new(Vec::new()),
        }
    }
}

impl Effects for Effs {
    fn price(&self, model: &str) -> Option<Price> {
        self.script.price(model)
    }
    fn emit(&self, turn: &TurnRequest) -> Result<(), String> {
        self.script.emit(turn)
    }
    async fn base_tree(&self, work: &Work<'_>) -> Result<String, String> {
        self.script.base_tree(work).await
    }
    async fn adopt(&self, work: &Work<'_>, reply: &str) -> Adopted {
        self.script.adopt(work, reply).await
    }
    async fn visible_checks(&self, work: &Work<'_>) -> Vec<(String, String)> {
        self.script.visible_checks(work).await
    }
    async fn control(&self, work: &Work<'_>) -> Controlled {
        for (end, name, text) in self.at_control.lock().unwrap().iter() {
            if work.tree.ends_with(end.as_str()) {
                let path = std::path::Path::new(work.tree).join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
        }
        self.script.control(work).await
    }
    fn surface_listening(&self) -> bool {
        self.script.surface_listening()
    }
    fn runtime_place(&self) -> bool {
        self.script.runtime_place()
    }
    async fn case(&self, work: &Work<'_>, control: &Controlled) -> Result<Case, String> {
        self.script.case(work, control).await
    }
    async fn judge(&self, models: &[String], case: &Case) -> Judged {
        self.script.judge(models, case).await
    }
    async fn finish(&self, mandate_id: &str) -> Result<(), String> {
        self.script.finish(mandate_id).await
    }
    fn team_data_dir(&self) -> Option<PathBuf> {
        Some(self.data.clone())
    }
}

/// What the fake operator does in a turn: it writes these files (relative
/// to the folder the turn ran in, or absolute) before it answers.
#[derive(Clone, Debug, Default)]
pub struct Writes {
    pub files: Vec<(String, String)>,
}

/// A fake model: for the builder, it writes what `plan` says for the card
/// the call's folder belongs to, then answers with a handoff. It records
/// every call, and how many ran at once.
#[derive(Default)]
pub struct Operator_ {
    pub calls: Mutex<Vec<Call>>,
    pub plan: Mutex<Vec<(String, Writes)>>,
    /// What the check author's turns (plan mode) write, by folder ending.
    pub plan_plan: Mutex<Vec<(String, Writes)>>,
    pub pause_ms: u64,
    pub live: std::sync::atomic::AtomicUsize,
    pub peak: std::sync::atomic::AtomicUsize,
    pub sessions: Mutex<VecDeque<String>>,
}

impl Operator_ {
    pub fn writes(&self, tree_ends_with: &str, files: &[(&str, &str)]) {
        self.plan.lock().unwrap().push((
            tree_ends_with.to_string(),
            Writes {
                files: files
                    .iter()
                    .map(|(name, text)| ((*name).to_string(), (*text).to_string()))
                    .collect(),
            },
        ));
    }
}

impl Operator_ {
    pub fn plan_writes(&self, tree_ends_with: &str, files: &[(&str, &str)]) {
        self.plan_plan.lock().unwrap().push((
            tree_ends_with.to_string(),
            Writes {
                files: files
                    .iter()
                    .map(|(name, text)| ((*name).to_string(), (*text).to_string()))
                    .collect(),
            },
        ));
    }
}

impl Operator for Operator_ {
    async fn run(&self, call: &Call) -> Outcome {
        use std::sync::atomic::Ordering::SeqCst;
        self.calls.lock().unwrap().push(call.clone());
        let now = self.live.fetch_add(1, SeqCst) + 1;
        self.peak.fetch_max(now, SeqCst);
        if self.pause_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(self.pause_ms)).await;
        }
        {
            let book = if call.mode == "build" {
                &self.plan
            } else {
                &self.plan_plan
            };
            let writes: Vec<Writes> = book
                .lock()
                .unwrap()
                .iter()
                .filter(|(end, _)| call.tree.ends_with(end.as_str()))
                .map(|(_, writes)| writes.clone())
                .collect();
            for writes in writes {
                for (name, text) in writes.files {
                    let path = if Path::new(&name).is_absolute() {
                        PathBuf::from(&name)
                    } else {
                        Path::new(&call.tree).join(&name)
                    };
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).unwrap();
                    }
                    std::fs::write(path, text).unwrap();
                }
            }
        }
        self.live.fetch_sub(1, SeqCst);
        let session = self
            .sessions
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| format!("run-{}", self.calls.lock().unwrap().len()));
        Outcome {
            reply: Some(if call.mode == "plan" { CHECKS } else { HANDOFF }.into()),
            session: Some(session),
            cost_usd: Some(0.2),
            input_tokens: Some(1_000),
            output_tokens: Some(100),
            model: Some(call.model.clone()),
            incomplete: false,
            error: None,
            not_started: false,
        }
    }
}

pub fn declared(_model: &str) -> Option<String> {
    Some("private".into())
}

/// The window: makes every turn the loop emitted and has not been reported
/// yet, through the executor's own claim, and reports it. Returns what the
/// last drive said, and how many turns it made.
pub async fn window(bench: &Bench, fx: &Effs, operator: &Operator_) -> (Drove, usize) {
    let mut made = 0;
    let mut last = drive::drive(&bench.pool, fx, &bench.mandate).await;
    loop {
        let open: Vec<TurnRequest> = fx
            .script
            .emitted()
            .into_iter()
            .filter(|turn| drive::live(&turn.line_id))
            .collect();
        if open.is_empty() {
            if matches!(last, Drove::Waiting(_)) {
                // Say why, for whoever reads a failed run.
                for card in crate::code::team::cards::list(&bench.pool, &bench.mandate)
                    .await
                    .unwrap_or_default()
                {
                    for entry in card.log.iter().filter(|entry| entry.author == "app") {
                        eprintln!("paused {}: {}", card.title, entry.text);
                    }
                }
            }
            return (last, made);
        }
        // The window makes the open turns together, as it would: each turn
        // is claimed by its line id alone.
        let futures: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = _> + '_>>> = open
            .iter()
            .map(|turn| {
                let line = turn.line_id.clone();
                Box::pin(async move {
                    let out = executor::run_claimed(&bench.pool, operator, &declared, &line)
                        .await
                        .unwrap();
                    TurnReport {
                        line_id: line,
                        reply: out.reply,
                        session: out.session,
                        cost_usd: out.cost_usd,
                        input_tokens: out.input_tokens,
                        output_tokens: out.output_tokens,
                        error: out.error,
                        not_started: out.not_started,
                    }
                }) as std::pin::Pin<Box<dyn std::future::Future<Output = _> + '_>>
            })
            .collect();
        let reports = join_all(futures).await;
        made += reports.len();
        for report in reports {
            last = drive::report_turn(&bench.pool, fx, &report).await.unwrap();
        }
    }
}

/// Runs the futures together on this task and gives their outputs in order.
pub async fn join_all<'a, T>(
    mut futures: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>>,
) -> Vec<T> {
    use std::task::Poll;
    let mut out: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (index, future) in futures.iter_mut().enumerate() {
            if out[index].is_none() {
                match future.as_mut().poll(cx) {
                    Poll::Ready(value) => out[index] = Some(value),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    out.into_iter().flatten().collect()
}

pub async fn trees_of(bench: &Bench) -> Vec<crate::code::team::parallel::rows::TreeRow> {
    crate::code::team::parallel::rows::of_mandate(&bench.pool, &bench.mandate)
        .await
        .unwrap()
}
