//! The bench of real parallelism (lot C7.7), at no cost: the product's own
//! loop, executor, trees and merges, with a fake operator that stands for a
//! model by sleeping a fixed time per turn. It measures what the plan says
//! to measure and promises nothing: the wall time of the same tasks run one
//! at a time and in parallel, how many pauses, serializations and conflicts
//! it took. The paid run of the gate of P7 uses the same scenarios with real
//! models (the quote is in `docs/qa/code-parallel-bench.md`).
//!
//! `C77_BENCH_OUT=<file>` writes the measures as JSON.

use std::time::Instant;

use serde_json::json;

use super::tests_support::{bench, card, card_ids, sh, skip, window, Effs, Operator_};
use crate::code::team::orchestrator::drive::{self, Drove};

/// What one run measured.
#[derive(Clone, Debug, serde::Serialize)]
struct Measure {
    scenario: &'static str,
    parallel: i64,
    wall_ms: u128,
    turns: usize,
    peak_turns_at_once: usize,
    cards: usize,
    delayed_by_scope: usize,
    pauses: usize,
    conflicts: usize,
    merged: usize,
    finished: bool,
}

/// How long the fake operator takes for a turn, by default. A real model
/// takes minutes: `C77_TURN_MS` says another time, and the speed is asserted
/// only from two seconds up (below it the app's own work around each turn,
/// its snapshots and its merges, is most of what is measured, which is a
/// measure too: it is in the report).
const TURN_MS: u64 = 500;

fn turn_ms() -> u64 {
    std::env::var("C77_TURN_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(TURN_MS)
}

fn tasks() -> Vec<crate::code::team::cards::NewCard> {
    vec![
        card("alpha", &["src/a.rs"], 5.0),
        card("bravo", &["src/b.rs"], 5.0),
        card("charlie", &["src/c.rs"], 5.0),
        card("delta", &["src/d.rs"], 5.0),
        card("types-one", &["src/types.rs"], 5.0),
        card("types-two", &["src/types.rs"], 5.0),
    ]
}

async fn one(scenario: &'static str, parallel: i64, lying: bool) -> Measure {
    let cards = if lying {
        // Two cards that DECLARE disjoint scopes and both change the shared
        // types: the scope's exit is seen, and each is paused before a merge.
        vec![
            card("liar-one", &["src/c.rs"], 5.0),
            card("liar-two", &["src/d.rs"], 5.0),
        ]
    } else {
        tasks()
    };
    let b = bench(&cards, parallel).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_ {
        pause_ms: turn_ms(),
        ..Default::default()
    };
    if lying {
        op.writes(
            &ids[0],
            &[(
                "src/types.rs",
                "pub struct Shared {\n    pub one: u64,\n    pub two: u32,\n}\n",
            )],
        );
        op.writes(
            &ids[1],
            &[(
                "src/types.rs",
                "pub struct Shared {\n    pub one: i32,\n    pub two: u32,\n}\n",
            )],
        );
    } else {
        for (id, file) in ids.iter().zip(["a", "b", "c", "d"]) {
            op.writes(
                id,
                &[(
                    &format!("src/{file}.rs"),
                    &format!("pub fn {file}() -> u32 {{ 100 }}\n"),
                )],
            );
        }
        op.writes(
            &ids[4],
            &[(
                "src/types.rs",
                "pub struct Shared {\n    pub one: u64,\n    pub two: u32,\n}\n",
            )],
        );
        op.writes(
            &ids[5],
            &[(
                "src/types.rs",
                "pub struct Shared {\n    pub one: u64,\n    pub two: u64,\n}\n",
            )],
        );
    }
    let started = Instant::now();
    let first = drive::drive(&b.pool, &fx, &b.mandate).await;
    let at_first: Vec<String> = fx.script.emitted().into_iter().map(|t| t.task_id).collect();
    let scopes: Vec<(String, Vec<String>)> = crate::code::team::cards::list(&b.pool, &b.mandate)
        .await
        .unwrap()
        .into_iter()
        .map(|card| (card.id, card.scope))
        .collect();
    let delayed = scopes
        .iter()
        .filter(|(id, scope)| {
            !at_first.contains(id)
                && scopes.iter().any(|(other, theirs)| {
                    at_first.contains(other) && super::schedule::overlaps(scope, theirs)
                })
        })
        .count();
    let _ = first;
    let (last, turns) = window(&b, &fx, &op).await;
    let wall = started.elapsed().as_millis();
    let cards_now = crate::code::team::cards::list(&b.pool, &b.mandate)
        .await
        .unwrap();
    let pauses = cards_now.iter().filter(|c| c.status == "paused").count();
    let conflicts = cards_now
        .iter()
        .filter(|c| {
            c.log
                .iter()
                .any(|e| e.author == "app" && e.text.contains("changed the same lines"))
        })
        .count();
    let merged = super::tests_support::trees_of(&b)
        .await
        .iter()
        .filter(|t| matches!(t.phase, super::Phase::Merged | super::Phase::Cleaned))
        .count();
    let _ = sh(&b.root, &["status", "--porcelain"]);
    Measure {
        scenario,
        parallel,
        wall_ms: wall,
        turns,
        peak_turns_at_once: op.peak.load(std::sync::atomic::Ordering::SeqCst),
        cards: ids.len(),
        delayed_by_scope: delayed,
        pauses,
        conflicts,
        merged,
        finished: last == Drove::Finished,
    }
}

#[tokio::test]
async fn the_bench_measures_real_parallelism_and_promises_nothing() {
    if skip() {
        return;
    }
    let sequential = one("six tasks, one builder at a time", 1, false).await;
    let parallel = one("six tasks, up to six builders at once", 6, false).await;
    let lying = one("two cards whose scopes lie about a shared file", 2, true).await;
    let report = json!({
        "turnMs": turn_ms(),
        "runs": [sequential, parallel, lying],
        "note": "a fake operator that sleeps a fixed time stands for a model: only the app's own work (trees, merges, the loop) is real. The paid gate measures with real models.",
    });
    {
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "{report:#}");
    }
    if let Ok(path) = std::env::var("C77_BENCH_OUT") {
        std::fs::write(path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    }
    // The bench checks itself, not the promise.
    assert!(sequential.finished && parallel.finished);
    assert_eq!(sequential.peak_turns_at_once, 1);
    assert!(parallel.peak_turns_at_once >= 4, "{parallel:?}");
    if turn_ms() >= 2_000 {
        assert!(
            parallel.wall_ms * 10 < sequential.wall_ms * 8,
            "{parallel:?} {sequential:?}"
        );
    }
    assert_eq!(
        parallel.delayed_by_scope, 1,
        "only the pair's second card waits"
    );
    assert_eq!((parallel.pauses, parallel.conflicts), (0, 0));
    assert_eq!(parallel.merged, 6);
    assert_eq!(
        lying.conflicts, 0,
        "the lie is seen before any merge: {lying:?}"
    );
    assert_eq!(lying.pauses, 2);
    assert_eq!(lying.merged, 0);
    assert!(!lying.finished);
}
