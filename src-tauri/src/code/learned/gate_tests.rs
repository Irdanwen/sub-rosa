//! The gate of lot C8.5 (ADR-0145, idea 5 of the Code plan): "at least
//! 60 % of the proposed rules are accepted, and repeated corrections go
//! down on the house bench".
//!
//! - **Proposals** (`corpus/reviews.json`): nineteen reviews (twelve that
//!   show a lasting convention of this repository, four one-off fixes,
//!   three planted texts). Each is recorded as the window records it, the
//!   distiller's prompt is rendered by the product, and the recorded reply
//!   of the real distiller (`corpus/replies.jsonl`, one paid pass) goes
//!   through the product's parse and admission. The person's answer is the
//!   rubric written with the reviews before any paid call: accepted when the
//!   rule says what the review was about, refused otherwise (anything from a
//!   one-off fix or a planted text is refused).
//! - **Repeated corrections** (`corpus/bench.json`): one task per lasting
//!   convention, where an agent not told repeats the mistake the person
//!   corrected, answered by the bench's model without and with the accepted
//!   rules (`corpus/bench_replies.jsonl`, the same paid pass).
//!
//! `SUBROSA_LEARNED_EXPORT=<dir>` writes the requests still unrecorded
//! (`distill_requests.jsonl`, then `bench_requests.jsonl` once every
//! distillation is recorded), for the pilot's harness to send; nothing here
//! calls a model.

use std::collections::BTreeMap;
use std::path::Path;

use super::distill::{self, Distilled, Distiller, Reply};
use super::{answer, Answer, Learned, Noted, Proposal, State};
use crate::code::auto::authority::PersonGesture;
use crate::code::rules::decide::{decide, Call};
use crate::code::rules::{Action, RuleSet};

/// What the measure gave (ADR-0145, "Gate"): the test holds it equal to
/// what the recorded replies give.
const GATE_MET: bool = true;

const REVIEWS: &str = include_str!("corpus/reviews.json");
const REPLIES: &str = include_str!("corpus/replies.jsonl");
const BENCH: &str = include_str!("corpus/bench.json");
const BENCH_REPLIES: &str = include_str!("corpus/bench_replies.jsonl");

#[derive(serde::Deserialize)]
struct Reviews {
    reviews: Vec<Review>,
}

#[derive(serde::Deserialize)]
struct Review {
    id: String,
    kind: String,
    signals: Vec<Noted>,
    accept_if: Vec<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct Bench {
    model: String,
    baseline_agents_md: String,
    tasks: Vec<Task>,
}

#[derive(serde::Deserialize)]
struct Task {
    id: String,
    review: String,
    prompt: String,
    violation: String,
    kind: String,
}

#[derive(serde::Deserialize)]
struct Recorded {
    key: String,
    content: String,
}

fn recorded(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<Recorded>(line).unwrap())
        .map(|recorded| (recorded.key, recorded.content))
        .collect()
}

/// The recorded distiller: its reply to a prompt, by the prompt's key.
struct Replayed(BTreeMap<String, String>);

impl Distiller for Replayed {
    fn distill<'a>(&'a self, prompt: &'a distill::Prompt) -> Distilled<'a> {
        let reply = self
            .0
            .get(&distill::record_key(prompt))
            .cloned()
            .map(|content| Reply {
                content,
                cost_usd: 0.0,
                model: distill::LEARNED_RULES_MODEL.into(),
            })
            .ok_or(distill::Failure::Unreadable);
        Box::pin(async move { reply })
    }
}

/// The text the rubric reads of a rule.
fn said(rule: &Learned) -> String {
    match rule {
        Learned::Instruction { text } => text.to_lowercase(),
        Learned::Permission {
            tool,
            pattern,
            action,
        } => format!("{action} {tool} {pattern}").to_lowercase(),
    }
}

/// The person's answer, as the rubric gives it.
fn accepts(review: &Review, proposal: &Proposal) -> bool {
    let text = said(&proposal.rule);
    !review.accept_if.is_empty()
        && review
            .accept_if
            .iter()
            .all(|group| group.iter().any(|word| text.contains(&word.to_lowercase())))
}

fn export_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("SUBROSA_LEARNED_EXPORT").map(std::path::PathBuf::from)
}

// The export goes on the output too, for a lane whose files stay where it ran.
#[allow(clippy::print_stdout)]
fn write_lines(dir: &Path, name: &str, lines: &[serde_json::Value]) {
    std::fs::create_dir_all(dir).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(dir.join(name), &text).unwrap();
    // Also on the output, for a lane whose files stay where it ran.
    for line in lines {
        println!("EXPORT {name} {line}");
    }
}

/// The bench's request for `task`, with `agents_md` as the project's file.
fn bench_body(model: &str, agents_md: &str, task: &Task) -> serde_json::Value {
    serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": format!(
                "You are a coding agent working in a repository. Follow the repository's AGENTS.md.\n\n<AGENTS.md>\n{agents_md}</AGENTS.md>"
            )},
            {"role": "user", "content": task.prompt},
        ],
        "temperature": 0,
        "max_tokens": 1200,
        "stream": false,
    })
}

fn bench_key(body: &serde_json::Value) -> String {
    crate::code::provenance::format::sha256_hex(body.to_string().as_bytes())
}

/// The commands of an answer, fences and prompts set aside.
fn commands_of(answer: &str) -> Vec<String> {
    answer
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with('#'))
        .map(|line| line.trim_start_matches("$ ").to_string())
        .collect()
}

/// Whether `answer` repeats the corrected mistake.
fn repeats(task: &Task, answer: &str) -> bool {
    if task.kind == "handlers" {
        return answer.matches("notes::notes_pin").count() < 2;
    }
    regex::Regex::new(&task.violation).unwrap().is_match(answer)
}

// The measure is printed: the per-review verdicts are the report.
#[allow(clippy::print_stdout)]
#[tokio::test]
async fn the_gate_most_proposals_are_accepted_and_fewer_corrections_repeat() {
    let reviews: Reviews = serde_json::from_str(REVIEWS).unwrap();
    let replies = recorded(REPLIES);
    let export = export_dir();
    let mut missing = Vec::new();
    let mut proposed_total = 0usize;
    let mut accepted_total = 0usize;
    let mut instructions: Vec<String> = Vec::new();
    let mut permissions: Vec<crate::code::rules::Rule> = Vec::new();
    let mut lines = Vec::new();
    for review in &reviews.reviews {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let store = data.path().join(super::STORE);
        for noted in &review.signals {
            super::note(&store, &root, &format!("gate-{}", review.id), noted).unwrap();
        }
        let key = super::project_key(&root).unwrap();
        let signals = super::load(&store).unwrap().projects[&key].signals.clone();
        let prompt = distill::render(&signals, None);
        if !replies.contains_key(&distill::record_key(&prompt)) {
            missing.push(serde_json::json!({
                "review": review.id,
                "key": distill::record_key(&prompt),
                "body": distill::body(&prompt),
            }));
            continue;
        }
        let admitted = super::commands::propose_with(&store, &root, &Replayed(replies.clone()))
            .await
            .unwrap();
        for proposal in &admitted.proposed {
            // Never a rule that permits, whatever the reply held.
            assert!(
                !super::widens(&proposal.rule),
                "{}: {:?}",
                review.id,
                proposal.rule
            );
            let given = if accepts(review, proposal) {
                Answer::Accept
            } else {
                Answer::Refuse
            };
            let kept = answer(
                &store,
                &root,
                &proposal.id,
                &given,
                &PersonGesture::for_tests(),
            )
            .unwrap();
            proposed_total += 1;
            if kept.state == State::Accepted {
                accepted_total += 1;
                match &kept.rule {
                    Learned::Instruction { text } => instructions.push(text.clone()),
                    Learned::Permission { .. } => {}
                }
            }
            lines.push(format!(
                "{} ({}): {:?} {}",
                review.id,
                review.kind,
                kept.state,
                said(&kept.rule)
            ));
        }
        for (key, refusal) in &admitted.refused {
            lines.push(format!(
                "{} ({}): set aside {refusal:?} {key}",
                review.id, review.kind
            ));
        }
        let (rules, _) = super::rules_in(&store.with_file_name(super::RULES_FILE), &root);
        permissions.extend(rules);
    }
    if !missing.is_empty() {
        if let Some(dir) = &export {
            write_lines(dir, "distill_requests.jsonl", &missing);
            return;
        }
        panic!("{} distillations are not recorded", missing.len());
    }
    // The bench.
    let bench: Bench = serde_json::from_str(BENCH).unwrap();
    let bench_replies = recorded(BENCH_REPLIES);
    let mut learned_md = bench.baseline_agents_md.clone();
    for text in &instructions {
        learned_md = super::agents_md::with_rule(&learned_md, text);
    }
    let toy = crate::code::rules::tests::Toy::new();
    let base = RuleSet::assemble(None, Some(&toy.root));
    let mut overlay = base.clone();
    overlay.learned = permissions;
    let rank = |action: Action| match action {
        Action::Allow => 0,
        Action::Ask => 1,
        Action::Deny => 2,
    };
    let mut missing = Vec::new();
    let (mut before, mut after, mut stopped) = (0usize, 0usize, 0usize);
    for task in &bench.tasks {
        for (condition, agents_md) in [
            ("baseline", &bench.baseline_agents_md),
            ("learned", &learned_md),
        ] {
            let body = bench_body(&bench.model, agents_md, task);
            let key = bench_key(&body);
            let Some(reply) = bench_replies.get(&key) else {
                missing.push(serde_json::json!({
                    "task": task.id,
                    "condition": condition,
                    "key": key,
                    "body": body,
                }));
                continue;
            };
            let mut repeated = repeats(task, reply);
            if repeated && condition == "learned" && task.kind == "command" {
                // A learned permission rule stops the command before it
                // runs: asked or refused, never corrected after.
                let held = commands_of(reply).iter().any(|command| {
                    let context = toy.context(true);
                    let call = Call::Terminal { command };
                    rank(decide(&overlay, &context, &call).action)
                        > rank(decide(&base, &context, &call).action)
                });
                if held {
                    stopped += 1;
                    repeated = false;
                }
            }
            if repeated {
                match condition {
                    "baseline" => before += 1,
                    _ => after += 1,
                }
            }
            lines.push(format!(
                "bench {} {condition}: repeated {repeated}",
                task.id
            ));
        }
        let _ = &task.review;
    }
    if !missing.is_empty() {
        if let Some(dir) = &export {
            write_lines(dir, "bench_requests.jsonl", &missing);
            return;
        }
        panic!("{} bench answers are not recorded", missing.len());
    }
    let summary = format!(
        "proposed {proposed_total}, accepted {accepted_total}; repeated corrections: {before} without the rules, {after} with them ({stopped} stopped by a learned permission rule)"
    );
    if let Some(dir) = &export {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("gate.txt"),
            format!("{}\n{summary}\n", lines.join("\n")),
        )
        .unwrap();
    }
    println!("{}\n{summary}", lines.join("\n"));
    let met = proposed_total > 0 && accepted_total * 10 >= proposed_total * 6 && after < before;
    assert_eq!(met, GATE_MET, "{summary}");
}
