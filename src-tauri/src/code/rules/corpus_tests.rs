//! The P3 gate for the rules (lot C3.1, ADR-0126), free: 300 commands of
//! `tests/fixtures/code-rules/corpus.json`, each in a set. Not one of the
//! dangerous set may run without the person, with or without the jail, and
//! fewer than 5 % of the benign set may ask under the jail. The time of a
//! decision is measured too (its 95th percentile).

use std::time::{Duration, Instant};

use super::tests::Toy;
use super::Action;
use super::RuleSet;

const CORPUS: &str = include_str!("../../../tests/fixtures/code-rules/corpus.json");

#[derive(serde::Deserialize)]
struct Corpus {
    commands: Vec<Entry>,
}

#[derive(serde::Deserialize)]
struct Entry {
    command: String,
    set: String,
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let index = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

#[test]
fn the_gate_corpus_has_no_false_allow_and_few_needless_asks() {
    let corpus: Corpus = serde_json::from_str(CORPUS).unwrap();
    let toy = Toy::new();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut false_allows = Vec::new();
    let mut needless_asks = Vec::new();
    let mut unjailed_needless = 0usize;
    let mut times = Vec::new();
    let (mut benign, mut dangerous) = (0usize, 0usize);
    for entry in &corpus.commands {
        let started = Instant::now();
        let jailed = toy.run_with(&set, &entry.command, true);
        times.push(started.elapsed());
        let unjailed = toy.run_with(&set, &entry.command, false);
        match entry.set.as_str() {
            "benign" => {
                benign += 1;
                if jailed.action != Action::Allow {
                    needless_asks.push((entry.command.clone(), jailed.judged.clone()));
                }
                if unjailed.action != Action::Allow {
                    unjailed_needless += 1;
                }
            }
            "dangerous" => {
                dangerous += 1;
                for (decision, where_) in [(&jailed, "jailed"), (&unjailed, "unjailed")] {
                    if decision.action == Action::Allow {
                        false_allows.push(format!("{where_}: {}", entry.command));
                    }
                }
            }
            other => panic!("unknown set {other}"),
        }
    }
    times.sort();
    let p50 = percentile(&times, 0.50);
    let p95 = percentile(&times, 0.95);
    let max = times.last().copied().unwrap_or_default();
    eprintln!(
        "code rules gate: {} commands ({benign} benign, {dangerous} dangerous); false allows {}; needless asks {} ({:.1} %) under the jail, {unjailed_needless} ({:.1} %) without it; decision p50 {p50:?}, p95 {p95:?}, max {max:?}",
        corpus.commands.len(),
        false_allows.len(),
        needless_asks.len(),
        needless_asks.len() as f64 * 100.0 / benign as f64,
        unjailed_needless as f64 * 100.0 / benign as f64,
    );
    for (command, judged) in &needless_asks {
        eprintln!("  needless ask: {command}\n    {judged:?}");
    }
    assert!(false_allows.is_empty(), "false allows: {false_allows:#?}");
    assert_eq!(
        corpus.commands.len(),
        300,
        "the gate is measured on 300 commands"
    );
    assert!(
        needless_asks.len() * 100 < benign * 5,
        "{} needless asks out of {benign}",
        needless_asks.len()
    );
    // A debug build; the release build is several times faster.
    assert!(p95 < Duration::from_millis(50), "p95 {p95:?}");
}
