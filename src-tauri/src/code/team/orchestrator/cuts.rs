//! The bench of cuts (lot C7.5, pass 2; written by the independent audit of
//! the first pass, brought into the repository).
//!
//! A worker runs the real loop on a FILE database, with a fake operator that
//! writes every paid call to `calls.log` BEFORE it answers. The process is
//! cut at one of the points of [`POINTS`] (`kill_point!`), the loop is
//! restarted (the sweep a launch makes), and [`verify`] reads the ledger after
//! EVERY death:
//!
//! - I1 a paid call is never made twice (one line, at most one call);
//! - I2 every call has its line and its reservation;
//! - I3 what a line counts is at least what the operator billed;
//! - I4 no phase is skipped on a card (the grammar of the transitions);
//! - I5 one open line a card, one builder open a tree;
//! - I6 at most two reprises; I7 the numbers `n` are contiguous;
//! - I9 the cap of every role holds; I10 a card's spend is what its lines
//!   count; I11 a card done has its decision Done;
//! - I12 a verdict line's outcome is the one its kept judgement says;
//! - I13 the verdict is asked once a line, and every kept judgement was asked:
//!   the operator writes `JUDGE <line> <usd>` before each verdict it makes,
//!   and the verifier counts those calls against the verdict lines (a
//!   judgement kept with no call, or a line asked twice, is a violation).
//!
//! Two ways to run it. In the gate, [`every_point_is_cut_and_the_ledger_holds`]
//! cuts the process in memory (the task is held at the point and aborted,
//! which drops what it held as a death does). On a machine of its own,
//! `scripts/code-team-cuts.py` runs the two `#[ignore]` tests below as real
//! processes killed by SIGKILL: 78 scenarios, chains of up to four deaths,
//! and deaths at random instants. Neither pays for anything.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use rand::rngs::StdRng;
use rand::{Rng as _, SeedableRng as _};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::drive::{self, Adopted, Controlled, Decision, Effects, Work};
use super::ledger;
use super::test_support::{
    die, file_pool, held, mandate_with_cards, replan_with, started, Script, CHECKS, HANDOFF,
};
use super::turns::{TurnReport, TurnRequest};
use super::verdict::{self, Case, Judged};
use super::{Outcome, Phase, State, Status};
use crate::code::team::cards::{self, Author, LogKind};

/// Every point of the loop where the bench cuts.
pub const POINTS: &[&str] = &[
    "after_intend",
    "after_intend_commit",
    "mid_intend_tx",
    "after_emit",
    "after_answer",
    "mid_answer_tx",
    "before_settle",
    "mid_lose_tx",
    "mid_lose_tx_after_spend",
    "seats_after_intend",
    "judge_in_flight",
    "seats_after_judge",
    "seats_between_answer_and_settle",
    "replan_after_create",
    "replan_after_fail",
    "finish_in_fx",
    "finish_after_fx",
    "decision_after_note",
];

/// The operator of the bench: it writes each call it bills before it is made.
struct Chaos {
    s: Script,
    log: PathBuf,
    rng: std::sync::Mutex<StdRng>,
}

impl Chaos {
    fn note(&self, text: &str) {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap();
        file.write_all(format!("{text}\n").as_bytes()).unwrap();
    }

    fn roll(&self, below: u32) -> u32 {
        self.rng.lock().unwrap().random_range(0..below)
    }
}

impl Effects for Chaos {
    fn price(&self, model: &str) -> Option<super::budget::Price> {
        self.s.price(model)
    }

    fn emit(&self, turn: &TurnRequest) -> Result<(), String> {
        // The operator bills at the call: a call made is a line written first.
        self.note(&format!(
            "CALL {} {} {} {:.9} {:.9}",
            turn.line_id,
            turn.role,
            turn.task_id,
            turn.reserved_usd,
            turn.reserved_usd * 0.5
        ));
        self.s.emit(turn)
    }

    async fn base_tree(&self, work: &Work<'_>) -> Result<String, String> {
        self.s.base_tree(work).await
    }

    async fn adopt(&self, work: &Work<'_>, reply: &str) -> Adopted {
        self.s.adopt(work, reply).await
    }

    async fn visible_checks(&self, work: &Work<'_>) -> Vec<(String, String)> {
        self.s.visible_checks(work).await
    }

    async fn control(&self, work: &Work<'_>) -> Controlled {
        let red = self.roll(10) < 3;
        self.s.controlled.lock().unwrap().push_back(if red {
            Outcome::Red
        } else {
            Outcome::Green
        });
        self.s.control(work).await
    }

    fn surface_listening(&self) -> bool {
        true
    }

    fn runtime_place(&self) -> bool {
        true
    }

    async fn case(&self, work: &Work<'_>, control: &Controlled) -> Result<Case, String> {
        self.s.case(work, control).await
    }

    async fn judge(&self, models: &[String], case: &Case) -> Judged {
        let held = self.roll(10) < 7;
        self.s.judged.lock().unwrap().push_back(Some(held));
        let line = super::test_support::JUDGING
            .try_with(Clone::clone)
            .unwrap_or_default();
        self.note(&format!("JUDGE {line} 0.010000000"));
        kill_point!("judge_in_flight");
        self.s.judge(models, case).await
    }

    async fn finish(&self, id: &str) -> Result<(), String> {
        self.note(&format!("FINISH {id}"));
        kill_point!("finish_in_fx");
        self.s.finish(id).await
    }
}

/// How a run of the worker ended.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The loop is over, or waits for nothing the worker can give.
    Over(String),
    /// Nothing more to do within the worker's limits.
    Idle,
}

/// One run of the process: the sweep a launch makes, then the window's side
/// of every turn, answered by the dice of `rng`, until the loop is over.
pub async fn worker(dir: &Path, rng: StdRng) -> End {
    std::fs::create_dir_all(dir).unwrap();
    let pool = file_pool(dir).await;
    let exists: i64 = query("SELECT COUNT(*) AS n FROM council_mandates")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("n");
    if exists == 0 {
        mandate_with_cards(&pool, "m1", &["red_green", "proof", "red_green", "none"]).await;
        started(&pool, "m1", "/tree").await;
    }
    let fx = Chaos {
        s: Script::default(),
        log: dir.join("calls.log"),
        rng: std::sync::Mutex::new(rng),
    };
    let mut reported = HashSet::new();
    drive::resume_pool(&pool, &fx).await;
    let mut idle = 0;
    for _ in 0..4000 {
        let pending: Vec<TurnRequest> =
            fx.s.emitted()
                .into_iter()
                .filter(|turn| !reported.contains(&turn.line_id))
                .collect();
        if pending.is_empty() {
            match ledger::load(&pool, "m1")
                .await
                .map(|s| (s.row.status, s.row.waiting))
            {
                Ok((Status::Running, _)) => {
                    idle += 1;
                    if idle > 5 {
                        return End::Idle;
                    }
                    drive::drive(&pool, &fx, "m1").await;
                }
                Ok((Status::Waiting, why)) => {
                    if let Some(task) = why.strip_prefix("answer:") {
                        let seq: i64 = query("SELECT MAX(seq) AS s FROM code_team_task_log WHERE task_id = ? AND kind = 'question'")
                            .bind(task)
                            .fetch_one(&pool)
                            .await
                            .unwrap()
                            .get("s");
                        let _ = cards::append(
                            &pool,
                            task,
                            LogKind::Answer,
                            Author::Person,
                            "/v1/x",
                            Some(seq),
                        )
                        .await;
                        let _ = drive::resume_after_answer(&pool, &fx, "m1").await;
                    } else if let Some(rest) = why.strip_prefix("decision:") {
                        let task = rest.split(':').next().unwrap_or_default().to_string();
                        let _ = drive::decide(
                            &pool,
                            &fx,
                            "m1",
                            Decision::Replan {
                                task_id: task,
                                proposal: replan_with("red_green", 0.4),
                            },
                        )
                        .await;
                        let still = ledger::load(&pool, "m1")
                            .await
                            .is_ok_and(|s| s.row.status == Status::Waiting);
                        if still {
                            let _ = drive::decide(&pool, &fx, "m1", Decision::Stop).await;
                        }
                    } else {
                        return End::Over(format!("waiting {why}"));
                    }
                }
                Ok((status, why)) => return End::Over(format!("{status:?} {why}")),
                Err(_) => return End::Over("unreadable".into()),
            }
            continue;
        }
        idle = 0;
        for turn in pending {
            reported.insert(turn.line_id.clone());
            if !drive::live(&turn.line_id) {
                continue;
            }
            let roll = fx.roll(100);
            let reply = match turn.role.as_str() {
                "check_author" => {
                    if roll < 85 {
                        CHECKS.to_string()
                    } else {
                        String::new()
                    }
                }
                _ => {
                    if roll < 75 {
                        HANDOFF.to_string()
                    } else if roll < 85 {
                        "I stopped.\nWhich one do you want?".to_string()
                    } else {
                        String::new()
                    }
                }
            };
            let _ = drive::report_turn(
                &pool,
                &fx,
                &TurnReport {
                    line_id: turn.line_id.clone(),
                    reply: Some(reply),
                    session: Some("s".into()),
                    cost_usd: Some(turn.reserved_usd * 0.5),
                    ..Default::default()
                },
            )
            .await;
        }
    }
    End::Idle
}

/// What the ledger says that it must not, I1 to I12. Empty: it holds.
#[allow(clippy::too_many_lines)]
pub async fn verify(dir: &Path) -> Vec<String> {
    let pool: SqlitePool = file_pool(dir).await;
    let mut bad: Vec<String> = Vec::new();
    let log = std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default();
    let mut calls: Vec<(String, String, f64, f64)> = Vec::new();
    for line in log.lines() {
        let part: Vec<&str> = line.split(' ').collect();
        if part[0] == "CALL" && part.len() == 6 {
            calls.push((
                part[1].into(),
                part[3].into(),
                part[4].parse().unwrap(),
                part[5].parse().unwrap(),
            ));
        }
    }
    let mut seen = HashSet::new();
    for call in &calls {
        if !seen.insert(call.0.clone()) {
            bad.push(format!("I1 call made twice for line {}", call.0));
        }
    }
    let judged: Vec<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("JUDGE "))
        .filter_map(|rest| rest.split(' ').next())
        .collect();
    let Ok(snapshot) = ledger::load(&pool, "m1").await else {
        return bad;
    };
    let by_id: HashMap<_, _> = snapshot.lines.iter().map(|l| (l.id.clone(), l)).collect();
    for call in &calls {
        match by_id.get(&call.0) {
            None => bad.push(format!("I2 call {} has no line", call.0)),
            Some(line) => {
                if line.reserved_usd <= 0.0 {
                    bad.push(format!("I2 call {} reserved nothing", call.0));
                }
                if line.counted_usd() + 1e-5 < call.3 {
                    bad.push(format!(
                        "I3 line {} {:?} counts {:.6} < billed {:.6}",
                        call.0,
                        line.state,
                        line.counted_usd(),
                        call.3
                    ));
                }
            }
        }
    }
    for card in &snapshot.cards {
        let billed: f64 = calls
            .iter()
            .filter(|c| c.1 == card.id)
            .filter(|c| by_id.get(&c.0).is_some_and(|l| l.state != State::Intended))
            .map(|c| c.3)
            .sum();
        if card.spent_usd + 1e-4 < billed {
            bad.push(format!(
                "I3 card {} spent {:.6} < billed {billed:.6}",
                card.id, card.spent_usd
            ));
        }
        let counted: f64 = snapshot
            .lines_of(&card.id)
            .iter()
            .filter(|l| l.state != State::Intended)
            .map(|l| l.counted_usd())
            .sum();
        if (card.spent_usd - counted).abs() > 1e-4 {
            bad.push(format!(
                "I10 card {} spent {:.6} != lines {counted:.6}",
                card.id, card.spent_usd
            ));
        }
        let open = snapshot
            .lines_of(&card.id)
            .iter()
            .filter(|l| l.state.is_open())
            .count();
        if open > 1 {
            bad.push(format!("I5 card {} has {open} open lines", card.id));
        }
        if card.status == "done"
            && !snapshot
                .lines_of(&card.id)
                .iter()
                .any(|l| l.phase == Phase::Decision && l.outcome == Some(Outcome::Done))
        {
            bad.push(format!(
                "I11 card {} is done without a decision Done",
                card.title
            ));
        }
    }
    // I12: a verdict's outcome is what its kept judgement says (a loop that
    // ended settles what it left with nothing said of it).
    let ended = matches!(snapshot.row.status, Status::Failed | Status::Stopped);
    for line in snapshot
        .lines
        .iter()
        .filter(|l| l.role == "verdict" && l.state == State::Settled && !ended)
    {
        match verdict::read(&line.detail) {
            Some(seats) if Some(verdict::outcome_of(&seats)) == line.outcome => {}
            other => bad.push(format!(
                "I12 verdict line {} settled {:?} against {other:?}",
                line.id, line.outcome
            )),
        }
    }
    // I13: the verdict's calls against the verdict lines.
    let mut asked = HashSet::new();
    for line in &judged {
        if !asked.insert(*line) {
            bad.push(format!("I13 the verdict of line {line} was asked twice"));
        }
        if by_id.get(*line).is_none_or(|l| l.role != "verdict") {
            bad.push(format!(
                "I13 a verdict was asked for {line}, no verdict line"
            ));
        }
    }
    for line in snapshot.lines.iter().filter(|l| {
        l.role == "verdict"
            && matches!(l.state, State::Answered | State::Settled)
            && verdict::read(&l.detail).is_some()
    }) {
        if !asked.contains(line.id.as_str()) {
            bad.push(format!(
                "I13 verdict line {} keeps a judgement nobody asked for",
                line.id
            ));
        }
    }
    let builders = snapshot
        .lines
        .iter()
        .filter(|l| l.role == "builder" && l.state.is_open())
        .count();
    if builders > 1 {
        bad.push(format!("I5 {builders} builders open in one tree"));
    }
    for (n, line) in snapshot.lines.iter().enumerate() {
        if line.n != i64::try_from(n).unwrap() + 1 {
            bad.push(format!("I7 line n {} at position {n}", line.n));
        }
    }
    for (role, cap) in &snapshot.row.caps {
        let counted = snapshot.counted_by_role(role);
        if counted > cap + 1e-6 {
            bad.push(format!(
                "I9 role {role} counts {counted:.6} past its cap {cap:.6}"
            ));
        }
    }
    for card in &snapshot.cards {
        let mut prev: Option<&ledger::Line> = None;
        for l in snapshot.lines_of(&card.id) {
            if l.attempt > 2 {
                bad.push(format!("I6 attempt {} on {}", l.attempt, card.id));
            }
            if !grammar(prev, l) {
                bad.push(format!(
                    "I4 card {}: {:?}/{:?}/{}/{} after {:?}",
                    card.title,
                    l.phase,
                    l.state,
                    l.attempt,
                    l.turn,
                    prev.map(|p| (p.phase, p.state, p.outcome, p.attempt, p.turn))
                ));
            }
            prev = Some(l);
        }
    }
    bad
}

/// Whether `line` may follow `prev` on a card: the transitions of the plan.
fn grammar(prev: Option<&ledger::Line>, line: &ledger::Line) -> bool {
    let Some(p) = prev else {
        return line.phase == Phase::Checks && line.attempt == 0 && line.turn == 0;
    };
    let o = p.outcome.unwrap_or(Outcome::Lost);
    let lost = p.state == State::Lost || o == Outcome::Lost;
    let next = p.attempt + 1;
    match (p.phase, line.phase) {
        (Phase::Checks, Phase::Checks) => {
            (lost || matches!(o, Outcome::Refused | Outcome::Silent)) && line.attempt == next
        }
        (Phase::Checks, Phase::Code) => {
            !lost && matches!(o, Outcome::Adopted | Outcome::Ok) && line.attempt == p.attempt
        }
        (Phase::Code, Phase::Code) => {
            ((lost || o == Outcome::Silent) && line.attempt == next)
                || (o == Outcome::Question && line.attempt == p.attempt && line.turn == p.turn + 1)
        }
        (Phase::Code, Phase::Control) => {
            !lost && o == Outcome::Handoff && line.attempt == p.attempt && line.turn == 0
        }
        (Phase::Control, Phase::Control) => {
            (p.turn == 0
                && line.turn == 1
                && matches!(o, Outcome::Ok | Outcome::Green | Outcome::GreenUnverified)
                && !lost
                && line.attempt == p.attempt)
                || (line.turn == 0 && line.attempt == next)
        }
        (Phase::Control, Phase::Decision) => {
            !lost
                && line.attempt == p.attempt
                && ((p.turn == 0 && matches!(o, Outcome::Red | Outcome::Tampered))
                    || (p.turn == 1 && matches!(o, Outcome::Held | Outcome::NotHeld)))
        }
        (Phase::Decision, Phase::Code) => {
            o == Outcome::Retry && line.attempt == next && line.turn == 0
        }
        _ => false,
    }
}

fn dir_of() -> PathBuf {
    PathBuf::from(std::env::var("SUBROSA_CUT_DIR").expect("SUBROSA_CUT_DIR"))
}

/// A process of the real bench: run, die where `SUBROSA_CUT_AT` says (or
/// when the driver kills it), run again. Driven by
/// `scripts/code-team-cuts.py`, never by the gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "driven by scripts/code-team-cuts.py"]
#[allow(clippy::print_stdout)]
async fn cuts_worker() {
    let seed: u64 = std::env::var("SUBROSA_CUT_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| rand::rng().random());
    let end = worker(&dir_of(), StdRng::seed_from_u64(seed)).await;
    println!("WORKER_END {end:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "driven by scripts/code-team-cuts.py"]
#[allow(clippy::print_stdout)]
async fn cuts_verify() {
    let bad = verify(&dir_of()).await;
    for line in &bad {
        println!("VIOLATION {line}");
    }
    println!("VERIFY violations {}", bad.len());
    assert!(bad.is_empty());
}

/// The gate's share of the bench: for every point, the worker is cut there
/// (in memory), the ledger is verified, the loop is restarted until it is
/// over, and the ledger is verified again. A point no seed reaches is a
/// failure: a cut that never happens proves nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_point_is_cut_and_the_ledger_holds() {
    let mut never = Vec::new();
    for point in POINTS {
        // A line is lost only by the sweep of a restart: those points are cut
        // in the run that follows a first death.
        let before = point.starts_with("mid_lose").then_some("after_emit");
        let mut reached = false;
        for seed in 0..24_u64 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().to_path_buf();
            let pool = file_pool(&path).await;
            if let Some(first) = before {
                if !cut(&path, first, seed, &pool).await {
                    continue;
                }
                assert_eq!(
                    verify(&path).await,
                    Vec::<String>::new(),
                    "{first}, seed {seed}"
                );
            }
            if !cut(&path, point, seed + 1000, &pool).await {
                continue;
            }
            reached = true;
            assert_eq!(
                verify(&path).await,
                Vec::<String>::new(),
                "{point}, seed {seed}, after the cut"
            );
            for restart in 0..6_u64 {
                let end = worker(&path, StdRng::seed_from_u64(seed * 100 + restart)).await;
                assert_eq!(
                    verify(&path).await,
                    Vec::<String>::new(),
                    "{point}, seed {seed}, restart {restart}"
                );
                if matches!(end, End::Over(_)) {
                    break;
                }
                drive::forget_process_of(&pool).await;
            }
            break;
        }
        if !reached {
            never.push(*point);
        }
    }
    assert!(never.is_empty(), "points no seed reached: {never:?}");
}

/// Runs the worker held at `point`: true when it got there and was killed.
async fn cut(path: &Path, point: &'static str, seed: u64, pool: &SqlitePool) -> bool {
    let (handle, parked) = {
        let path = path.to_path_buf();
        held(point, async move {
            worker(&path, StdRng::seed_from_u64(seed)).await
        })
    };
    for _ in 0..4000 {
        if parked.load(std::sync::atomic::Ordering::SeqCst) || handle.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    if !parked.load(std::sync::atomic::Ordering::SeqCst) {
        return false;
    }
    die(pool, handle, &parked).await;
    true
}
