//! Pass 4 of C7.5: the low defects of the third audit (N-G, N-H, N-I). Each
//! test fails on the code of pass 3 (N-G and N-H by the mutants N34, N35 and
//! N36 that survived, N-I by a turn burned when the lease ran out between the
//! guard and the send).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use sqlx_sqlite::SqlitePool;

use super::drive::{self, Drove, Effects, Work};
use super::ledger;
use super::surface::{Relaunch, Surface, Wakes, LEASE, NO_WINDOW};
use super::test_support::{mandate_with_cards, pool, started, Script, CHECKS};
use super::turns::{TurnReport, TurnRequest};
use super::verdict::{Case, Judged};
use super::wire::{self, Wire};
use super::{Outcome, State};

/// What was said to the windows, and how.
#[derive(Debug, PartialEq)]
enum Said {
    To(String, String, Value),
    All(String, Value),
}

#[derive(Default)]
struct Recorder {
    said: Mutex<Vec<Said>>,
}

impl Recorder {
    fn said(&self) -> Vec<Said> {
        self.said.lock().unwrap().drain(..).collect()
    }
}

impl Wire for Recorder {
    fn send_to(&self, window: &str, event: &str, payload: &Value) -> Result<(), String> {
        self.said.lock().unwrap().push(Said::To(
            window.to_string(),
            event.to_string(),
            payload.clone(),
        ));
        Ok(())
    }

    fn broadcast(&self, event: &str, payload: &Value) -> Result<(), String> {
        self.said
            .lock()
            .unwrap()
            .push(Said::All(event.to_string(), payload.clone()));
        Ok(())
    }
}

fn turn(line: &str) -> TurnRequest {
    TurnRequest {
        line_id: line.to_string(),
        mandate_id: "m1".into(),
        task_id: "t".into(),
        phase: super::Phase::Checks,
        role: "check_author".into(),
        model: "x".into(),
        attempt: 0,
        turn: 0,
        session: None,
        tree: "/t".into(),
        prompt: "p".into(),
        reserved_usd: 0.5,
    }
}

// --- N-H: the sending is a test, not a reading --------------------------------

#[test]
fn a_turn_goes_to_the_window_that_holds_the_lease_and_to_it_alone() {
    let (surface, wire, t0) = (Surface::new(), Recorder::default(), Instant::now());
    surface.hello_at("studio", t0);
    wire::send_turn(&wire, &surface, t0, &turn("l1")).unwrap();
    let said = wire.said();
    assert_eq!(said.len(), 1, "{said:?}");
    let Said::To(window, event, payload) = &said[0] else {
        panic!("a paid turn was broadcast: {said:?}");
    };
    assert_eq!(
        (window.as_str(), event.as_str()),
        ("studio", super::effects::TEAM_EVENT)
    );
    assert_eq!(payload["lineId"], "l1");
}

#[test]
fn a_turn_with_no_holder_is_sent_to_nobody() {
    let (surface, wire, t0) = (Surface::new(), Recorder::default(), Instant::now());
    // Never a hello, and a lease that ran out.
    assert_eq!(
        wire::send_turn(&wire, &surface, t0, &turn("l1")),
        Err(NO_WINDOW.to_string())
    );
    surface.hello_at("studio", t0);
    assert_eq!(
        wire::send_turn(&wire, &surface, t0 + LEASE, &turn("l1")),
        Err(NO_WINDOW.to_string())
    );
    assert!(wire.said().is_empty(), "something was sent with no holder");
}

#[test]
fn the_end_of_a_loop_goes_to_the_holder_alone_and_to_all_when_there_is_none() {
    let (surface, wire, t0) = (Surface::new(), Recorder::default(), Instant::now());
    surface.hello_at("studio", t0);
    wire::send_finish(&wire, &surface, t0, "m1").unwrap();
    let said = wire.said();
    assert!(
        matches!(&said[..], [Said::To(window, _, payload)]
            if window == "studio" && payload["finished"] == true && payload["mandateId"] == "m1"),
        "{said:?}"
    );
    wire::send_finish(&wire, &surface, t0 + LEASE, "m1").unwrap();
    let said = wire.said();
    assert!(
        matches!(&said[..], [Said::All(_, payload)] if payload["mandateId"] == "m1"),
        "{said:?}"
    );
}

// --- The effects of windows with a clock of their own --------------------------

/// A surface, a clock that moves when the test says, the real sending
/// through a recording wire, and a script for the rest. `lapse_in_send`
/// makes the lease run out between the guard and the send.
struct Clocked {
    script: Script,
    surface: Surface,
    wire: Recorder,
    base: Instant,
    skew: Mutex<Duration>,
    lapse_in_send: Mutex<bool>,
}

impl Clocked {
    fn new() -> Self {
        Self {
            script: Script::default(),
            surface: Surface::new(),
            wire: Recorder::default(),
            base: Instant::now(),
            skew: Mutex::new(Duration::ZERO),
            lapse_in_send: Mutex::new(false),
        }
    }

    fn now(&self) -> Instant {
        self.base + *self.skew.lock().unwrap()
    }

    fn advance(&self, by: Duration) {
        *self.skew.lock().unwrap() += by;
    }

    fn holders_of_the_turns(&self) -> Vec<String> {
        let said = self.wire.said.lock().unwrap();
        said.iter()
            .filter_map(|said| match said {
                Said::To(window, _, payload) if payload.get("lineId").is_some() => {
                    Some(window.clone())
                }
                _ => None,
            })
            .collect()
    }
}

impl Effects for Clocked {
    fn price(&self, model: &str) -> Option<super::budget::Price> {
        self.script.price(model)
    }

    fn emit(&self, turn: &TurnRequest) -> Result<(), String> {
        if std::mem::take(&mut *self.lapse_in_send.lock().unwrap()) {
            self.advance(LEASE + Duration::from_secs(1));
        }
        wire::send_turn(&self.wire, &self.surface, self.now(), turn)?;
        self.script.emit(turn)
    }

    async fn base_tree(&self, work: &Work<'_>) -> Result<String, String> {
        self.script.base_tree(work).await
    }

    async fn adopt(&self, work: &Work<'_>, reply: &str) -> drive::Adopted {
        self.script.adopt(work, reply).await
    }

    async fn visible_checks(&self, work: &Work<'_>) -> Vec<(String, String)> {
        self.script.visible_checks(work).await
    }

    async fn control(&self, work: &Work<'_>) -> drive::Controlled {
        self.script.control(work).await
    }

    fn surface_listening(&self) -> bool {
        self.surface.listening_at(self.now())
    }

    fn runtime_place(&self) -> bool {
        self.script.runtime_place()
    }

    async fn case(&self, work: &Work<'_>, control: &drive::Controlled) -> Result<Case, String> {
        self.script.case(work, control).await
    }

    async fn judge(&self, models: &[String], case: &Case) -> Judged {
        self.script.judge(models, case).await
    }

    async fn finish(&self, mandate_id: &str) -> Result<(), String> {
        wire::send_finish(&self.wire, &self.surface, self.now(), mandate_id)?;
        self.script.finish(mandate_id).await
    }
}

async fn paid_lines(pool: &SqlitePool, mandate: &str) -> usize {
    ledger::load(pool, mandate)
        .await
        .unwrap()
        .lines
        .iter()
        .filter(|line| line.paid)
        .count()
}

async fn go_on(pool: &SqlitePool, fx: &Clocked, relaunch: &Relaunch) {
    match relaunch {
        Relaunch::Nothing => {}
        Relaunch::All => {
            drive::resume_pool(pool, fx).await;
        }
        Relaunch::Some(mandates) => {
            for mandate in mandates {
                drive::drive(pool, fx, mandate).await;
            }
        }
    }
}

// --- N-G: a holder that is not "main", and a change of holder ------------------

#[tokio::test]
async fn the_paid_turn_goes_to_the_holder_whatever_its_label_and_follows_a_change_of_holder() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Clocked::new();
    let wakes = Wakes::new();
    let first = fx.surface.listen("studio", true, fx.now(), &wakes);
    let other = fx.surface.listen("second", true, fx.now(), &wakes);
    assert_eq!(first.answer["listening"], true);
    assert_eq!(other.answer["listening"], false);
    assert_eq!(other.answer["heldBy"], "studio");
    go_on(&pool, &fx, &first.relaunch).await;
    go_on(&pool, &fx, &other.relaunch).await;
    drive::drive(&pool, &fx, "m1").await;
    assert_eq!(
        fx.holders_of_the_turns(),
        ["studio"],
        "one turn, to its holder"
    );
    let paid = paid_lines(&pool, "m1").await;
    // The holder closes without a word, the lease runs out, the other
    // window says hello and takes it: the turn out is not doubled.
    fx.advance(LEASE + Duration::from_secs(1));
    assert!(!fx.surface_listening());
    let taken = fx.surface.listen("second", true, fx.now(), &wakes);
    assert_eq!(taken.answer["window"], "second");
    go_on(&pool, &fx, &taken.relaunch).await;
    assert_eq!(
        fx.holders_of_the_turns(),
        ["studio"],
        "the turn out is not doubled"
    );
    assert_eq!(paid_lines(&pool, "m1").await, paid, "no second reservation");
    // The old holder comes back and is refused.
    let back = fx.surface.listen("studio", true, fx.now(), &wakes);
    assert_eq!(back.answer["heldBy"], "second");
    // The turn is reported: the next one goes to the new holder.
    let line = fx.script.last().line_id;
    drive::report_turn(
        &pool,
        &fx,
        &TurnReport {
            line_id: line,
            reply: Some(CHECKS.into()),
            cost_usd: Some(0.01),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(fx.holders_of_the_turns(), ["studio", "second"]);
}

// --- N-I: a lease that runs out between the guard and the send -----------------

#[tokio::test]
async fn a_lease_that_runs_out_between_the_guard_and_the_send_burns_no_attempt() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Clocked::new();
    let wakes = Wakes::new();
    fx.surface.listen("studio", true, fx.now(), &wakes);
    *fx.lapse_in_send.lock().unwrap() = true;
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let open: Vec<_> = snapshot.lines.iter().filter(|l| l.paid).collect();
    assert_eq!(open.len(), 1, "{:?}", snapshot.lines);
    assert_eq!(open[0].state, State::Intended, "the line was settled");
    assert_ne!(open[0].outcome, Some(Outcome::Silent));
    assert_eq!(open[0].attempt, 0);
    assert!(fx.holders_of_the_turns().is_empty(), "nothing was sent");
    assert!(fx.script.emitted().is_empty());
    // No holder yet: the next drive waits, nothing is lost or counted.
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
    assert!(
        ledger::load(&pool, "m1").await.unwrap().cards[0]
            .spent_usd
            .abs()
            < 1e-12
    );
    // The wait outlasts the turn's own deadline: the turn that goes out then is alive again.
    drive::mark_live_for(&open[0].id, Duration::from_millis(1));
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(!drive::live(&open[0].id));
    // A window says hello, and its lease runs out again in the send: the turn is kept again, not burned.
    fx.surface.listen("second", true, fx.now(), &wakes);
    *fx.lapse_in_send.lock().unwrap() = true;
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
    let kept = ledger::line(&pool, &open[0].id).await.unwrap().unwrap();
    assert_eq!(
        kept.state,
        State::Intended,
        "a second lapse burned the line"
    );
    assert!(fx.script.emitted().is_empty());
    // A window says hello: the SAME turn goes out, once, on the same line.
    let hello = fx.surface.listen("second", true, fx.now(), &wakes);
    assert_eq!(hello.answer["listening"], true);
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert_eq!(drove, Drove::Parked(open[0].id.clone()));
    assert_eq!(fx.holders_of_the_turns(), ["second"]);
    assert_eq!(fx.script.emitted().len(), 1);
    assert_eq!(fx.script.last().line_id, open[0].id);
    assert_eq!(fx.script.last().attempt, 0);
    let after = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(after.lines.len(), snapshot.lines.len(), "no line was added");
    assert!(drive::live(&open[0].id));
    // A second drive does not send it again.
    drive::drive(&pool, &fx, "m1").await;
    assert_eq!(fx.script.emitted().len(), 1);
    assert_eq!(paid_lines(&pool, "m1").await, 1);
}

#[tokio::test]
async fn a_turn_kept_for_the_next_holder_is_dropped_when_the_loop_is_stopped() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Clocked::new();
    let wakes = Wakes::new();
    fx.surface.listen("studio", true, fx.now(), &wakes);
    *fx.lapse_in_send.lock().unwrap() = true;
    drive::drive(&pool, &fx, "m1").await;
    // Stopped under the line's feet, the line still open (the loop's own stop settles it).
    sqlx::query::query("UPDATE code_team_loops SET status = 'stopped' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    fx.surface.listen("second", true, fx.now(), &wakes);
    drive::drive(&pool, &fx, "m1").await;
    assert!(fx.script.emitted().is_empty(), "a stopped loop made a turn");
    assert!(fx.holders_of_the_turns().is_empty());
}
