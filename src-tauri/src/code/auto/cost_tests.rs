//! What the judge's bill is, from the operator's reply to the run's budget
//! (follow-up of lot C8.1, 2026-12-01: "the reported cost is about twice
//! the billed one").
//!
//! The cause, found and kept here as arithmetic: the first measures
//! (C8.1, 311 calls, 603 661 prompt tokens and 16 991 completion tokens)
//! reported 0.098 $ against 0.0492 $ billed. 0.098 is exactly what the
//! judge's ESTIMATE gives for those tokens at the then price table
//! ($0.0715 in and $0.3575 out per million) DOUBLED as a margin, so every
//! call had been counted at its estimate: the operator's `/v1` sends its
//! bill in `X-Carpe-Cost-Usdc-Micro` and not in the body, and the judge did
//! not read the header until commit `28748aef0` (C1.6). Nothing adds the
//! header to the body, no call is counted twice, and the operator's field
//! and its ledger agree to the micro-dollar (Carpe Diem, PR #747).
//!
//! Every test below runs the real judge (`CarpeJudge`) against a loopback
//! operator that answers like Carpe Diem's `/v1`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use serde_json::{json, Value};

use super::hedge::Timings;
use super::judge::{self, Judge as _};
use super::pass13_tests::{near, question, raced, says, Operator, FAST};
use super::path_tests::{terminal, Bench, ALLOW, ASKED};
use super::prompt;
use crate::code::surface::modes::Mode;

/// A reply whose body says `body_micro` in its usage, the header
/// `header_micro`.
fn with_body_cost(header_micro: u64, body_micro: u64) -> super::pass13_tests::Answer {
    let mut answer = says(ALLOW, 10, header_micro);
    answer.body = json!({
        "choices": [{"message": {"content": ALLOW}}],
        "usage": {
            "prompt_tokens": 1800,
            "completion_tokens": 30,
            "carpe_cost_usdc_micro": body_micro,
        },
    })
    .to_string();
    answer
}

fn one(answer: super::pass13_tests::Answer) -> judge::Reply {
    let operator = Operator::start(vec![answer]);
    let judge = operator.judge(Timings::default());
    let prompt = prompt::render(&question());
    let reply = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(judge.judge(&prompt))
        .unwrap();
    drop(operator);
    reply
}

/// The header and a body that says the same thing is one bill, not two:
/// nothing is added to anything.
#[test]
fn a_bill_in_the_header_and_in_the_body_is_counted_once() {
    let reply = one(with_body_cost(180, 180));
    assert!(near(reply.cost_usd, 0.000_180), "{reply:?}");
    assert!(!reply.estimated);
}

/// The header is the bill (it is what `/v1` sends); a body that says
/// something else is not added to it.
#[test]
fn the_header_is_the_bill_whatever_the_body_says() {
    let reply = one(with_body_cost(180, 90));
    assert!(near(reply.cost_usd, 0.000_180), "{reply:?}");
    let reply = one(with_body_cost(90, 180));
    assert!(near(reply.cost_usd, 0.000_090), "{reply:?}");
}

/// A reply with no bill at all is never counted at zero: it is the price
/// table's estimate, doubled, and said to be one. This is the figure that
/// made the first measures read twice the bill.
#[test]
fn a_reply_with_no_bill_is_the_doubled_estimate_and_says_so() {
    let mut silent = says(ALLOW, 10, 0);
    silent.header = false;
    let reply = one(silent);
    assert!(reply.estimated, "{reply:?}");
    // 1 800 prompt and 30 completion tokens at $0.33 and $1.32 per million.
    let expected = (1800.0 * 0.33 + 30.0 * 1.32) / 1_000_000.0;
    assert!(near(reply.cost_usd, expected), "{reply:?} {expected}");
}

/// The origin of "reported = 2 x billed", as the arithmetic of the first
/// measure: its tokens, at the prices of the day, doubled, are the 0.098 $
/// it reported, and half of that is the 0.0492 $ the operator billed.
#[test]
fn the_first_measures_double_was_the_estimate() {
    let (prompt, completion) = (603_661.0_f64, 16_991.0_f64);
    let list = (prompt * 0.0715 + completion * 0.3575) / 1_000_000.0;
    let estimate = 2.0 * list;
    assert!((estimate - 0.0985).abs() < 0.0002, "{estimate}");
    assert!(
        (list - 0.0492).abs() < 0.0002,
        "the bill is the list price: {list}"
    );
    assert!((estimate / 0.049_236 - 2.0).abs() < 0.01);
}

/// A run's judgments, each billed in its header, are each counted once in
/// the run's budget: the guard's spending is the sum of the bills, never
/// more (a stream then its end, a retry, the cover of a slow call).
#[test]
fn a_runs_judgments_are_counted_once_each_at_the_operators_bill() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let bills = [120_u64, 340, 55, 910, 77];
    let operator = Operator::start(bills.iter().map(|micro| says(ALLOW, 20, *micro)).collect());
    let judge = Arc::new(operator.judge(FAST));
    let steps: Vec<_> = bills.iter().map(|_| terminal(ASKED)).collect();
    let ran = bench.run(Mode::Auto, true, judge, &steps);
    let bodies = operator.asked();
    assert_eq!(bodies.len(), bills.len(), "one request each: {bodies:#?}");
    let billed = bills.iter().sum::<u64>() as f64 / 1_000_000.0;
    assert!(
        near(ran.guard.spent_usd(), billed),
        "the run counted {} for {billed} billed",
        ran.guard.spent_usd()
    );
    let _: &Value = &bodies[0];
}

/// The race keeps its single-request bill when nothing is late.
#[test]
fn a_prompt_reply_costs_its_bill_and_nothing_else() {
    let operator = Operator::start(vec![says(ALLOW, 10, 321)]);
    let raced = raced(&operator.judge(FAST));
    assert!(
        near(raced.cost_usd, 0.000_321) && !raced.estimated,
        "{raced:?}"
    );
}

/// A body whose `usage` is `null` (a stream's earlier frame, an operator
/// that leaves it out) still carries the header's bill: it is not dropped
/// for the doubled estimate.
#[test]
fn a_bill_in_the_header_survives_a_null_usage() {
    let body = json!({"choices": [{"message": {"content": ALLOW}}], "usage": null});
    let reply = judge::reply_of(&judge::with_billed(body, Some(250))).expect("a readable reply");
    assert!(
        near(reply.cost_usd, 0.000_250) && !reply.estimated,
        "{reply:?}"
    );
}
