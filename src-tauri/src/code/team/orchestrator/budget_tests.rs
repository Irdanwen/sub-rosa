//! The quote, the caps and the cost a call counts.

use super::budget::{caps, counted, estimate, quote};
use super::test_support::{price_of, seats};

#[test]
fn the_quote_prices_every_role_the_loop_calls_and_says_it_is_to_measure() {
    let quote = quote(&seats(), 5, &price_of).unwrap();
    assert!(quote.to_measure);
    for role in ["builder", "check_author", "verdict"] {
        assert!(quote.per_role[role] > 0.0, "{role}");
    }
    assert!(quote.per_role["builder"] > quote.per_role["check_author"]);
    let sum: f64 = quote.per_role.values().sum();
    assert!((sum - quote.total_usd).abs() < 1e-3);
    assert!(quote.reprise_usd > 0.0);
}

/// E3: the quote counts the roles the loop calls, never the lead (its work is
/// done before the cards) or the objection seat (a proof run, not a call): 13
/// % of the volume used to be quoted for calls that are never made.
#[test]
fn the_quote_leaves_out_the_roles_the_loop_never_calls() {
    let quote = quote(&seats(), 5, &price_of).unwrap();
    for role in super::budget::NEVER_CALLED {
        assert!(!quote.per_role.contains_key(*role), "{role} is quoted");
    }
    // The builder, the author and the seats of the verdict share the
    // volume of the cards by their shares: 75, 5 and 7 thousandths.
    let called: u32 = super::budget::SHARES
        .iter()
        .filter(|(role, _)| !super::budget::NEVER_CALLED.contains(role))
        .map(|(_, share)| *share)
        .sum();
    assert_eq!(called, 870);
    // The caps keep every seated role: a role with a cap that is never
    // called is the 13 % the quote no longer states.
    let caps_of = caps(10.0, &seats());
    assert!(caps_of.contains_key("lead") && caps_of.contains_key("objection"));
}

#[test]
fn a_seat_without_a_price_refuses_the_quote() {
    let none = |_: &str| None;
    let refused = quote(&seats(), 5, &none).unwrap_err();
    assert_eq!(refused.code, "code_team_model_unpriced");
    assert_eq!(
        quote(&seats(), 0, &price_of).unwrap_err().code,
        "code_team_quote_empty"
    );
}

#[test]
fn the_caps_split_the_budgets_and_a_missing_budget_gives_none() {
    let caps_of = caps(10.0, &seats());
    let sum: f64 = caps_of.values().sum();
    assert!((sum - 10.0).abs() < 1e-3, "{caps_of:?}");
    assert!(caps_of["builder"] > 7.0);
    assert!(caps(0.0, &seats()).is_empty());
    assert!(caps(f64::NAN, &seats()).is_empty());
    assert!(caps(-1.0, &seats()).is_empty());
}

#[test]
fn an_incomplete_report_never_counts_less_than_the_prudent_estimate() {
    let price = (1.0, 4.0);
    let reserved = estimate(price, 20_000, 8_000);
    // No report at all: the whole reservation.
    assert!((counted(None, None, price, 20_000, reserved) - reserved).abs() < 1e-9);
    // Prompt tokens only: the missing completion counts at its whole share.
    let partial = counted(None, Some((Some(10), None)), price, 20_000, reserved);
    assert!(partial >= reserved - 1e-9);
    // One token each on a long prompt: at least the prudent estimate of the prompt.
    let tiny = counted(None, Some((Some(1), Some(1))), price, 20_000, reserved);
    assert!(tiny >= 0.01 - 1e-9, "{tiny}");
    // A complete report counts what it says.
    let honest = counted(Some(0.5), None, price, 20_000, reserved);
    assert!(honest >= 0.5);
}

use super::turns::{read_builder, BuilderReply};

#[test]
fn a_builders_reply_is_a_handoff_a_question_or_nothing() {
    let handoff =
        "ok\n```subrosa-handoff\n{\"done\":[],\"notDone\":[],\"risks\":[],\"files\":[]}\n```";
    assert!(matches!(read_builder(handoff), BuilderReply::Handoff(_)));
    assert_eq!(
        read_builder("Stuck.\nWhich route?"),
        BuilderReply::Question("Which route?".into())
    );
    // A block with a list missing, two blocks, or a statement: nothing.
    let short = "```subrosa-handoff\n{\"done\":[]}\n```";
    assert_eq!(read_builder(short), BuilderReply::Silent);
    assert_eq!(
        read_builder(&format!("{handoff}\n{handoff}")),
        BuilderReply::Silent
    );
    assert_eq!(read_builder("All done."), BuilderReply::Silent);
    assert_eq!(read_builder(""), BuilderReply::Silent);
}

#[test]
fn a_cost_reported_below_the_prudent_estimate_counts_the_estimate() {
    let price = (1.0, 4.0);
    let reserved = estimate(price, 20_000, 8_000);
    // The prompt alone, 10 000 tokens at 1 dollar a million: 0.01.
    let counted_for_zero = counted(Some(0.0), None, price, 20_000, reserved);
    assert!(counted_for_zero >= 0.01 - 1e-9, "{counted_for_zero}");
    // A report above it is believed, and a report of nonsense is not.
    assert!((counted(Some(0.5), None, price, 20_000, reserved) - 0.5).abs() < 1e-9);
    assert!((counted(Some(f64::NAN), None, price, 20_000, reserved) - reserved).abs() < 1e-9);
    assert!((counted(Some(-1.0), None, price, 20_000, reserved) - reserved).abs() < 1e-9);
}
