//! The plan, without a database: the seven phases in order, the reprises
//! and their limit, the stops. Rows are built by hand.

use super::ledger::{CardRow, Line, LoopRow, SeatRow, Snapshot};
use super::plan::{allowed, next, Idle, Next, Step, Why};
use super::{Outcome, Phase, State, Status};

fn row(status: Status) -> LoopRow {
    LoopRow {
        mandate_id: "m".into(),
        composition: "power".into(),
        seats: vec![SeatRow {
            role: "builder".into(),
            model: "kimi-k2-7-code".into(),
        }],
        tree: "/t".into(),
        caps: Default::default(),
        brief: String::new(),
        builder_session: String::new(),
        parallel: 0,
        status,
        waiting: String::new(),
        updated_at: String::new(),
    }
}

fn card(id: &str, kind: &str, status: &str) -> CardRow {
    CardRow {
        id: id.into(),
        position: 0,
        status: status.into(),
        check_kind: kind.into(),
        budget_usd: 5.0,
        spent_usd: 0.0,
        title: id.into(),
        answered: Vec::new(),
    }
}

fn line(
    n: i64,
    task: &str,
    phase: Phase,
    attempt: i64,
    turn: i64,
    state: State,
    outcome: Option<Outcome>,
) -> Line {
    Line {
        id: format!("l{n}"),
        mandate_id: "m".into(),
        n,
        task_id: task.into(),
        phase,
        attempt,
        turn,
        role: "app".into(),
        tree: String::new(),
        state,
        outcome,
        paid: false,
        reserved_usd: 0.0,
        cost_usd: 0.0,
        reply: String::new(),
        detail: serde_json::json!({}),
    }
}

fn snap(cards: Vec<CardRow>, lines: Vec<Line>) -> Snapshot {
    Snapshot {
        row: row(Status::Running),
        cards,
        lines,
    }
}

fn settled(n: i64, phase: Phase, attempt: i64, turn: i64, outcome: Outcome) -> Line {
    line(n, "a", phase, attempt, turn, State::Settled, Some(outcome))
}

fn run(phase: Phase, attempt: i64, turn: i64, role: &'static str) -> Next {
    Next::Run(Step {
        task_id: "a".into(),
        phase,
        attempt,
        turn,
        role,
    })
}

fn not_live(_: &str) -> bool {
    false
}

#[test]
fn a_card_goes_through_its_phases_in_order() {
    let cards = vec![card("a", "red_green", "pending")];
    let mut lines = Vec::new();
    let expect = |lines: &Vec<Line>, want: Next| {
        assert_eq!(next(&snap(cards.clone(), lines.clone()), &not_live), want);
    };
    expect(&lines, run(Phase::Checks, 0, 0, "check_author"));
    lines.push(settled(1, Phase::Checks, 0, 0, Outcome::Adopted));
    expect(&lines, run(Phase::Code, 0, 0, "builder"));
    lines.push(settled(2, Phase::Code, 0, 0, Outcome::Handoff));
    expect(&lines, run(Phase::Control, 0, 0, "app"));
    lines.push(settled(3, Phase::Control, 0, 0, Outcome::Green));
    expect(&lines, run(Phase::Control, 0, 1, "verdict"));
    lines.push(settled(4, Phase::Control, 0, 1, Outcome::Held));
    expect(&lines, run(Phase::Decision, 0, 0, "app"));
    lines.push(settled(5, Phase::Decision, 0, 0, Outcome::Done));
    expect(&lines, Next::MarkDone("a".into()));
}

#[test]
fn a_card_that_takes_no_checks_still_has_its_checks_line() {
    let cards = vec![card("a", "proof", "pending")];
    assert_eq!(
        next(&snap(cards, vec![]), &not_live),
        run(Phase::Checks, 0, 0, "app")
    );
}

#[test]
fn a_red_decision_sends_the_card_back_to_the_code_twice_then_to_the_pilot() {
    let cards = vec![card("a", "red_green", "checking")];
    let base = vec![
        settled(1, Phase::Checks, 0, 0, Outcome::Adopted),
        settled(2, Phase::Code, 0, 0, Outcome::Handoff),
        settled(3, Phase::Control, 0, 0, Outcome::Red),
        settled(4, Phase::Decision, 0, 0, Outcome::Retry),
    ];
    assert_eq!(
        next(&snap(cards.clone(), base.clone()), &not_live),
        run(Phase::Code, 1, 0, "builder")
    );
    let mut more = base;
    more.extend([
        settled(5, Phase::Code, 1, 0, Outcome::Handoff),
        settled(6, Phase::Control, 1, 0, Outcome::Red),
        settled(7, Phase::Decision, 1, 0, Outcome::Retry),
    ]);
    assert_eq!(
        next(&snap(cards.clone(), more.clone()), &not_live),
        run(Phase::Code, 2, 0, "builder")
    );
    more.extend([
        settled(8, Phase::Code, 2, 0, Outcome::Handoff),
        settled(9, Phase::Control, 2, 0, Outcome::Red),
        settled(10, Phase::Decision, 2, 0, Outcome::Pilot),
    ]);
    // No third reprise: the card waits for the pilot.
    assert_eq!(
        next(&snap(cards, more), &not_live),
        Next::Idle(Idle::WaitingPilot("a".into()))
    );
}

#[test]
fn a_lost_line_is_a_counted_reprise_and_never_a_third() {
    let cards = vec![card("a", "red_green", "building")];
    let mut lost = line(2, "a", Phase::Code, 0, 0, State::Lost, Some(Outcome::Lost));
    lost.paid = true;
    let lines = vec![settled(1, Phase::Checks, 0, 0, Outcome::Adopted), lost];
    assert_eq!(
        next(&snap(cards.clone(), lines), &not_live),
        run(Phase::Code, 1, 0, "builder")
    );
    let mut at_two = line(3, "a", Phase::Code, 2, 0, State::Lost, Some(Outcome::Lost));
    at_two.paid = true;
    assert_eq!(
        next(&snap(cards, vec![at_two]), &not_live),
        Next::Pilot {
            task_id: "a".into(),
            why: Why::Exhausted
        }
    );
}

#[test]
fn a_refused_batch_is_a_reprise_of_the_checks() {
    let cards = vec![card("a", "red_green", "checks")];
    let lines = vec![settled(1, Phase::Checks, 0, 0, Outcome::Refused)];
    assert_eq!(
        next(&snap(cards, lines), &not_live),
        run(Phase::Checks, 1, 0, "check_author")
    );
}

#[test]
fn a_row_that_cannot_be_read_stops_the_loop_and_skips_nothing() {
    let cards = vec![card("a", "red_green", "building")];
    // An outcome that does not belong to its phase.
    let lines = vec![settled(1, Phase::Code, 0, 0, Outcome::Green)];
    assert!(matches!(
        next(&snap(cards.clone(), lines), &not_live),
        Next::Stop(_)
    ));
    // A settled line with no outcome at all.
    let blank = vec![line(1, "a", Phase::Checks, 0, 0, State::Settled, None)];
    assert!(matches!(
        next(&snap(cards.clone(), blank), &not_live),
        Next::Stop(_)
    ));
    // The store of the checks changed: stopped, not a red.
    let changed = vec![
        settled(1, Phase::Checks, 0, 0, Outcome::Adopted),
        settled(2, Phase::Code, 0, 0, Outcome::Handoff),
        settled(3, Phase::Control, 0, 0, Outcome::PrintChanged),
    ];
    assert!(matches!(
        next(&snap(cards, changed), &not_live),
        Next::Stop(_)
    ));
}

#[test]
fn every_phase_has_its_own_closed_list_of_outcomes() {
    for phase in Phase::ALL {
        let count = [
            Outcome::Ok,
            Outcome::Adopted,
            Outcome::Refused,
            Outcome::Handoff,
            Outcome::Question,
            Outcome::Silent,
            Outcome::Green,
            Outcome::GreenUnverified,
            Outcome::Red,
            Outcome::Tampered,
            Outcome::NotVerifiable,
            Outcome::PrintChanged,
            Outcome::Held,
            Outcome::NotHeld,
            Outcome::Done,
            Outcome::Retry,
            Outcome::Pilot,
            Outcome::Finished,
            Outcome::Lost,
        ]
        .into_iter()
        .filter(|outcome| allowed(phase, *outcome))
        .count();
        assert!((1..19).contains(&count), "{phase:?}: {count}");
    }
    assert!(!allowed(Phase::Decision, Outcome::Green));
    assert!(!allowed(Phase::Code, Outcome::Done));
}

#[test]
fn a_line_open_in_this_process_is_left_alone_and_a_dead_one_is_recovered() {
    let cards = vec![card("a", "red_green", "building")];
    let mut open = line(2, "a", Phase::Code, 0, 0, State::Intended, None);
    open.paid = true;
    let lines = vec![settled(1, Phase::Checks, 0, 0, Outcome::Adopted), open];
    let alive = |id: &str| id == "l2";
    assert_eq!(
        next(&snap(cards.clone(), lines.clone()), &alive),
        Next::Idle(Idle::InFlight("l2".into()))
    );
    assert_eq!(
        next(&snap(cards.clone(), lines.clone()), &not_live),
        Next::Recover(vec!["l2".into()])
    );
    let mut answered = lines;
    answered[1].state = State::Answered;
    assert_eq!(
        next(&snap(cards, answered), &not_live),
        Next::Resume("l2".into())
    );
}

#[test]
fn a_question_waits_for_its_answer_then_the_same_attempt_goes_on() {
    let mut asked = settled(2, Phase::Code, 0, 0, Outcome::Question);
    asked.detail = serde_json::json!({"questionSeq": 4});
    let lines = vec![settled(1, Phase::Checks, 0, 0, Outcome::Adopted), asked];
    let mut waiting = card("a", "red_green", "building");
    assert_eq!(
        next(&snap(vec![waiting.clone()], lines.clone()), &not_live),
        Next::Idle(Idle::WaitingAnswer("a".into()))
    );
    waiting.answered = vec![4];
    assert_eq!(
        next(&snap(vec![waiting], lines), &not_live),
        run(Phase::Code, 0, 1, "builder")
    );
}

#[test]
fn a_card_that_cannot_be_verified_goes_to_the_pilot_without_a_reprise() {
    let cards = vec![card("a", "red_green", "checking")];
    let lines = vec![
        settled(1, Phase::Checks, 0, 0, Outcome::Adopted),
        settled(2, Phase::Code, 0, 0, Outcome::Handoff),
        settled(3, Phase::Control, 0, 0, Outcome::NotVerifiable),
    ];
    assert_eq!(
        next(&snap(cards, lines), &not_live),
        Next::Pilot {
            task_id: "a".into(),
            why: Why::NotVerifiable
        }
    );
}

#[test]
fn done_cards_lead_to_the_finish_once() {
    let cards = vec![card("a", "red_green", "done")];
    assert_eq!(next(&snap(cards.clone(), vec![]), &not_live), Next::Finish);
    let finished = vec![line(
        9,
        "",
        Phase::Finish,
        0,
        0,
        State::Settled,
        Some(Outcome::Finished),
    )];
    assert_eq!(
        next(&snap(cards, finished), &not_live),
        Next::Idle(Idle::Finished)
    );
}

#[test]
fn a_loop_that_is_not_running_does_nothing() {
    let mut stopped = snap(vec![card("a", "red_green", "pending")], vec![]);
    stopped.row.status = Status::Waiting;
    assert_eq!(next(&stopped, &not_live), Next::Idle(Idle::NotRunning));
}

#[test]
fn a_lost_control_or_verdict_is_a_counted_reprise_of_the_control_and_never_a_third() {
    let cards = vec![card("a", "proof", "checking")];
    for turn in [0, 1] {
        let mut lost = line(
            3,
            "a",
            Phase::Control,
            0,
            turn,
            State::Lost,
            Some(Outcome::Lost),
        );
        lost.paid = turn == 1;
        let lines = vec![
            settled(1, Phase::Checks, 0, 0, Outcome::Ok),
            settled(2, Phase::Code, 0, 0, Outcome::Handoff),
            lost,
        ];
        assert_eq!(
            next(&snap(cards.clone(), lines), &not_live),
            run(Phase::Control, 1, 0, "app"),
            "turn {turn}"
        );
    }
    let at_two = line(
        3,
        "a",
        Phase::Control,
        2,
        1,
        State::Lost,
        Some(Outcome::Lost),
    );
    assert_eq!(
        next(&snap(cards, vec![at_two]), &not_live),
        Next::Pilot {
            task_id: "a".into(),
            why: Why::Exhausted
        }
    );
}
