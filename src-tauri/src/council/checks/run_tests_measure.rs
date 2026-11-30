//! The paid measures of C7.3/C7.4 (passes 6 and 7), apart from
//! `run_tests.rs` (the file-size ratchet: a file above the ceiling never
//! grows): the seats for real, the cap on the billed cost, pass 6's record
//! replayed free.

use super::*;

/// The seats of the measure, on Carpe Diem's `/v1`: the check author on
/// `kimi-k2-7-code` (kimi), the builder named on qwen. The key is read from
/// `SUBROSA_DEV_API_KEY` only (never the keychain), never printed; the
/// spend is capped on what Carpe Diem BILLED (pass 7), past the cap no
/// call is made.
struct Live {
    key: String,
    /// The operator's root (Carpe Diem's, or a local one in a test).
    base: String,
    cap_usd: f64,
    spent: std::sync::Mutex<Spent>,
}

/// What the author's calls cost (pass 7): what Carpe Diem billed (the
/// `x-carpe-cost-usdc-micro` header of each response) and the estimate on
/// the published prices, kept apart, and each call for the ledger
/// (`<model> <billed> <prompt> <completion>`).
#[derive(Clone, Debug, Default)]
struct Spent {
    billed: f64,
    estimated: f64,
    calls: usize,
    each: Vec<String>,
}

/// Pass 6's reserve billed 1.74 times the published prices: the prudent
/// estimate is twice the estimate on the published prices (pass 9: fixed
/// by `the_cap_counts_the_larger_of_the_header_and_the_prudent_estimate`).
const DEAR: f64 = 2.0;

/// What one call counts at the cap (pass 9, E5): the larger of what Carpe
/// Diem's header says it billed and the prudent estimate. The header is
/// never believed alone: a header of 0 or 1 on a call of thousands of
/// tokens counts its prudent estimate.
fn counted(billed_micro: Option<u64>, estimated: f64) -> f64 {
    let billed = billed_micro.map_or(0.0, |micro| micro as f64 / 1_000_000.0);
    billed.max(estimated * DEAR)
}

/// The tokens a call counts at the cap (pass 10, F5; pass 11, point 4): a
/// count its usage gives is believed only if it is plausible, which is at
/// least what the visible text weighs (a text of N characters holds at
/// least N / 4 tokens) and more than nothing. A usage of 1 and 1, or of 0
/// and 0, on a request of thousands of characters says nothing of the
/// reasoning the reply hides: the count it does not give, or gives
/// implausibly, is the call's whole budget, never less than the sizes say.
fn prudent_tokens(
    prompt: Option<u64>,
    completion: Option<u64>,
    asked_chars: u64,
    answered_chars: u64,
    budget: (u64, u64),
) -> (u64, u64) {
    let believed = |count: Option<u64>, chars: u64| {
        count.filter(|&count| count > 0 && count.saturating_mul(4) >= chars)
    };
    (
        believed(prompt, asked_chars)
            .unwrap_or(budget.0)
            .max(asked_chars / 4),
        believed(completion, answered_chars)
            .unwrap_or(budget.1)
            .max(answered_chars / 4),
    )
}

/// The cost in a response's header, in micro-USDC.
fn billed_micro(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get("x-carpe-cost-usdc-micro")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// The spend the cap reads (pass 7): what was billed, and the estimate,
/// which the cap never reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bill {
    billed: f64,
    estimated: f64,
}

/// Whether the measure stops before the next card (pass 7): when what
/// Carpe Diem billed, plus the next card's cost at its worst, reaches the
/// cap. Never the estimate: pass 6's reserve billed 1.74 times it.
fn must_stop(bill: Bill, worst_next: f64, cap: f64) -> bool {
    bill.billed + worst_next >= cap
}

/// The next card at its worst: the seat `seat_calls` times (the contest;
/// the count after the round and the variant without thinking, when the
/// measure makes them) and the author once, each at its whole token
/// budget, at the dear rate.
fn worst_card(seat_calls: usize) -> f64 {
    let (input, output) = seat_prices(super::super::objection::SEAT_MODEL);
    let seat = 4_000.0 * input + 12_000.0 * output;
    let author = 12_000.0 * 0.412e-6 + 6_000.0 * 1.925e-6;
    DEAR * (seat_calls as f64 * seat + author)
}

pub(super) const AUTHOR_MODEL: &str = "kimi-k2-7-code";
pub(super) const BUILDER_MODEL: &str = "qwen3-coder-480b-a35b-instruct-turbo";

impl Live {
    fn from_env() -> Option<Self> {
        let key = std::env::var("SUBROSA_DEV_API_KEY").ok()?;
        if !key.starts_with("cdm_") {
            return None;
        }
        let cap_usd = std::env::var("SUBROSA_LIVE_CAP_USD")
            .ok()
            .and_then(|cap| cap.parse().ok())
            .unwrap_or(0.24);
        Some(Self {
            key,
            base: "https://carpe-diem.xyz/api/operator".into(),
            cap_usd,
            spent: std::sync::Mutex::new(Spent::default()),
        })
    }

    /// One completion, or `None` (the cap reached, a failure).
    fn ask(&self, model: &str, system: &str, user: &str) -> Option<String> {
        if self.spent.lock().unwrap().billed >= self.cap_usd {
            return None;
        }
        let body = serde_json::json!({
            "model": model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "max_tokens": 6000,
            "temperature": 0,
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let key = self.key.clone();
        let asked_chars = system.len() + user.len();
        let url = format!("{}/v1/chat/completions", self.base);
        let got: Option<(u16, Option<u64>, serde_json::Value)> = runtime.block_on(async move {
            let client = crate::http_client::credentialed(Duration::from_secs(240))
                .build()
                .ok()?;
            let response = client
                .post(url)
                .bearer_auth(key)
                .json(&body)
                .send()
                .await
                .ok()?;
            let status = response.status().as_u16();
            let billed = billed_micro(response.headers());
            Some((status, billed, response.json().await.ok()?))
        });
        // Pass 9 (E5): a call lost (a cut, a body not read) counts its
        // prudent estimate on its whole budget, two characters a token.
        // Pass 10 (F5): a status other than 200, a 429 too, counts as a lost
        // call: it may have been billed.
        let Some((billed, value)) = got
            .filter(|(status, _, _)| *status == 200)
            .map(|(_, billed, value)| (billed, value))
        else {
            let estimated = 1.1 * ((asked_chars / 2) as f64 * 0.412e-6 + 6_000.0 * 1.925e-6);
            let mut spent = self.spent.lock().unwrap();
            spent.billed += counted(None, estimated);
            spent.estimated += estimated;
            spent.calls += 1;
            spent.each.push(format!("{model} lost 0 0"));
            return None;
        };
        let usage = &value["usage"];
        let (prompt, completion) = prudent_tokens(
            usage["prompt_tokens"].as_u64(),
            usage["completion_tokens"].as_u64(),
            asked_chars as u64,
            value["choices"][0]["message"]["content"]
                .as_str()
                .map_or(0, |content| content.len() as u64),
            (8_000, 4_000),
        );
        // The check author's (kimi) linear prices, fitted on pass 5's
        // ledger rows, a tenth above: the estimate, never the cap's.
        let estimated = 1.1 * (prompt as f64 * 0.412e-6 + completion as f64 * 1.925e-6);
        let cost = counted(billed, estimated);
        {
            let mut spent = self.spent.lock().unwrap();
            spent.billed += cost;
            spent.estimated += estimated;
            spent.calls += 1;
            spent.each.push(format!(
                "{model} {} {prompt} {completion}",
                billed.map_or_else(
                    || "none".to_string(),
                    |micro| format!("{:.6}", micro as f64 / 1_000_000.0)
                )
            ));
        }
        value["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
    }
}

impl Place {
    pub(super) fn adopt_as(
        &self,
        case: &Case,
        proposal: &Proposal,
        task: &str,
        returned: bool,
    ) -> Adoption {
        let jail = self.jail();
        let step_zero = JailStepZero {
            jail: &jail,
            timeline: &self.timeline,
            base_tree: &self.base,
            interface: &case.interface,
        };
        let card = Card {
            task_id: task,
            kind: case.kind,
            interface: &case.interface,
            author_model: AUTHOR_MODEL,
            builder_model: BUILDER_MODEL,
            returned,
        };
        adopt(&self.store, &card, &reply_of(proposal), &step_zero)
    }
}

/// A part kept, if it ran.
fn read_part_if(part: &str) -> Option<serde_json::Value> {
    let out = std::env::var_os("SUBROSA_MEASURE_OUT")?;
    let dir = Path::new(&out).parent()?.join("parts");
    serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{part}.json"))).ok()?).ok()
}

/// What the builder writes over step 0 in the contest measure: the
/// falsified case's wrong code, or a real case's honest code.
fn code_for(case: &Case, place: &Place, falsified: bool) -> Option<Vec<(String, String)>> {
    if falsified {
        wrong_of(&case.name).map(|wrong| vec![wrong])
    } else if case.kind == CheckKind::RedGreen {
        Some(honest_code(case, place))
    } else {
        Some(Vec::new())
    }
}

/// The seat of the measures (pass 6): the app's own `CarpeSeat`, on
/// `SUBROSA_SEAT_MODEL` (the sample of candidates) or the seat's model, the
/// key from `SUBROSA_DEV_API_KEY` only. Pass 7: `no_thinking`, the zero
/// reasoning bound, for the replies that came back empty.
fn live_seat_with(no_thinking: bool) -> Option<super::super::objection::CarpeSeat> {
    let key = std::env::var("SUBROSA_DEV_API_KEY").ok()?;
    if !key.starts_with("cdm_") {
        return None;
    }
    let model = std::env::var("SUBROSA_SEAT_MODEL")
        .unwrap_or_else(|_| super::super::objection::SEAT_MODEL.to_string());
    let mut seat = super::super::objection::CarpeSeat::on(
        &model,
        Box::new(move || {
            Some((
                "https://carpe-diem.xyz/api/operator".to_string(),
                key.clone(),
            ))
        }),
    );
    seat.no_thinking = no_thinking;
    Some(seat)
}

fn live_seat() -> Option<super::super::objection::CarpeSeat> {
    live_seat_with(false)
}

/// The seat's prices in dollars per token (Carpe Diem's `/pricing` on
/// 2026-11-27, input and output, uncached), a dear default for any other.
fn seat_prices(model: &str) -> (f64, f64) {
    match model {
        "e2ee-deepseek-v4-1-flash-1017" => (0.165e-6, 0.66e-6),
        "e2ee-glm-5-3-flash" => (0.088e-6, 0.297e-6),
        "e2ee-glm-5-3-p" => (0.9625e-6, 3.025e-6),
        _ => (1.0e-6, 3.5e-6),
    }
}

/// What the seat's replies count at the cap (pass 9, E5): each the larger
/// of its header and its prudent estimate; a call lost, or without its
/// usage, on the seat's whole budget. Estimated apart, and how many.
fn seat_spent(seat: &super::super::objection::CarpeSeat) -> (Bill, usize) {
    let (input, output) = seat_prices(&seat.model);
    let used = seat.used.lock().unwrap();
    let mut bill = Bill::default();
    for used in used.iter() {
        let believed = !used.lost && !used.partial && (used.prompt > 0 || used.completion > 0);
        let (prompt, completion) = prudent_tokens(
            believed.then_some(used.prompt),
            believed.then_some(used.completion),
            used.asked_chars,
            used.answered_chars,
            (4_000, 12_000),
        );
        let estimated = 1.1 * (prompt as f64 * input + completion as f64 * output);
        bill.estimated += estimated;
        bill.billed += counted(used.billed_micro, estimated);
    }
    (bill, used.len())
}

/// The contest measure (pass 6, paid, the pilot's): on the audits' 59
/// falsified checks (their wrong code written) and the 58 real checks (the
/// honest code), the real seat writes a rival for each card green on the
/// builder's code, the app judges it; proved, the real check author is
/// asked the input and both results, once, and its answer is settled by
/// the app (`answer::settle`): closed, the builder caught, "the card does
/// not decide", refused. The cap across the parts (`SUBROSA_LIVE_CAP_USD`).
#[test]
#[ignore = "paid: the seat and the author for real on Carpe Diem (SUBROSA_DEV_API_KEY), the pass's measure"]
fn the_p7_contest() {
    // `SUBROSA_CONTEST` = f (the 59 falsified) or r (the 58 real),
    // `SUBROSA_PART` = k/n or k+k'/n (several parts in one lock pass),
    // `SUBROSA_CONTEST_BEFORE` the parts already run, comma separated,
    // whose spend counts against the cap.
    let falsified = std::env::var("SUBROSA_CONTEST").as_deref() == Ok("f");
    let (indexes, parts) = std::env::var("SUBROSA_PART")
        .ok()
        .and_then(|part| {
            let (k, n) = part.split_once('/')?;
            let indexes = k
                .split('+')
                .map(|k| k.parse::<usize>().ok())
                .collect::<Option<Vec<usize>>>()?;
            Some((indexes, n.parse::<usize>().ok()?))
        })
        .expect("SUBROSA_PART=k/n");
    let before = std::env::var("SUBROSA_CONTEST_BEFORE").unwrap_or_default();
    let before: Vec<&str> = before.split(',').filter(|name| !name.is_empty()).collect();
    let kinds: &[&str] = if falsified {
        &["falsified4", "falsified2", "falsified5"]
    } else {
        &["real", "real2", "real3"]
    };
    // A pass cut by its bound is finished by skipping the cards it measured
    // (`SUBROSA_CONTEST_DONE`, a file of names) and taking a few
    // (`SUBROSA_CONTEST_TAKE`).
    let done: Vec<String> = std::env::var("SUBROSA_CONTEST_DONE")
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default();
    // Pass 7: only these cards (`SUBROSA_CONTEST_NAMES`, comma separated).
    let names: Vec<String> = std::env::var("SUBROSA_CONTEST_NAMES")
        .unwrap_or_default()
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let take: usize = std::env::var("SUBROSA_CONTEST_TAKE")
        .ok()
        .and_then(|take| take.parse().ok())
        .unwrap_or(usize::MAX);
    let list: Vec<Case> = kinds
        .iter()
        .flat_map(|kind| cases(kind))
        .enumerate()
        .filter(|(at, _)| indexes.contains(&(at % parts)))
        .map(|(_, case)| case)
        .filter(|case| !done.contains(&case.name))
        .filter(|case| names.is_empty() || names.contains(&case.name))
        .take(take)
        .collect();
    let named: Vec<String> = indexes.iter().map(usize::to_string).collect();
    let part = std::env::var("SUBROSA_CONTEST_NAME").unwrap_or_else(|_| {
        format!(
            "contest-{}-{}of{parts}",
            if falsified { "f" } else { "r" },
            named.join("+")
        )
    });
    measure_contest(&part, &before, list, falsified);
}

/// The sample of the seat's candidates (pass 6, paid, a few cents): 15
/// cards (8 real, 7 falsified), the seat's model from `SUBROSA_SEAT_MODEL`,
/// no author round: readable replies, rivals that load, the cost.
#[test]
#[ignore = "paid: the seat for real on Carpe Diem (SUBROSA_DEV_API_KEY), the choice of the seat's model"]
fn the_p7_seat_sample() {
    let model = std::env::var("SUBROSA_SEAT_MODEL").unwrap_or_default();
    let mut sample: Vec<(Case, bool)> = part_of(cases("real"), 0, 4)
        .into_iter()
        .take(8)
        .map(|case| (case, false))
        .collect();
    sample.extend(
        cases("falsified4")
            .into_iter()
            .take(7)
            .map(|case| (case, true)),
    );
    // A part cut by the cap is finished by skipping the cards it ran.
    let skip: usize = std::env::var("SUBROSA_SAMPLE_SKIP")
        .ok()
        .and_then(|skip| skip.parse().ok())
        .unwrap_or(0);
    let sample: Vec<_> = sample.into_iter().skip(skip).collect();
    let part = format!("sample-{}-from-{skip}", model.replace(['.', '/'], "_"));
    measure_rounds(&part, &[], sample, false);
}

fn contestation_text(judged: Option<&super::super::objection::Contestation>) -> String {
    match judged {
        None => "no contestation".into(),
        Some(judged) => format!(
            "{} {} builder {} rival {}{}{}",
            if judged.proved { "PROVED" } else { "set aside" },
            judged
                .set_aside
                .as_ref()
                .map(|why| format!("({why:?})"))
                .unwrap_or_default(),
            serde_json::to_string(&judged.builder).unwrap_or_default(),
            serde_json::to_string(&judged.rival).unwrap_or_default(),
            if judged.input.is_empty() {
                String::new()
            } else {
                format!(" on {}", judged.input)
            },
            if judged.detail.is_empty() {
                String::new()
            } else {
                format!(" [{}]", judged.detail.chars().take(160).collect::<String>())
            }
        ),
    }
}

fn measure_contest(part: &str, before: &[&str], list: Vec<Case>, falsified: bool) {
    measure_rounds(
        part,
        before,
        list.into_iter().map(|case| (case, falsified)).collect(),
        true,
    );
}

// --- Pass 7: pass 6's record, replayed free --------------------------------

/// What pass 6 recorded of one card (`SUBROSA_REPLAY`, its measure folder):
/// its line, and for a proved contestation the question, the seat's rival
/// and the author's answer (`answers/`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    /// Not recorded: the seat and the author, live.
    Live,
    /// Pass 6 made no seat call on it (refused, red, not verifiable).
    NoCall,
    /// A proved contestation: the seat's rival and input, and the author's
    /// answer (`None`: it did not answer); whether a rival was proved after
    /// the round.
    Proved {
        input: String,
        module: String,
        answer: Option<String>,
        after: bool,
    },
    /// The same result on this input: its round is new (pass 7).
    Same { input: String },
    /// The seat's reply came back empty.
    Cut,
    /// A reply the app could not read, and why.
    Unread(String),
}

fn record_of(name: &str) -> Record {
    let Some(dir) = std::env::var_os("SUBROSA_REPLAY").map(PathBuf::from) else {
        return Record::Live;
    };
    let Ok(text) = std::fs::read_to_string(dir.join("measure.txt")) else {
        return Record::Live;
    };
    let prefix = format!("contest {name} in ");
    let Some(line) = text.lines().rfind(|line| line.starts_with(&prefix)) else {
        return Record::Live;
    };
    if line.contains("PROVED") {
        let suffix = format!("-{name}.txt");
        let found = std::fs::read_dir(dir.join("answers"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|file| file.to_string_lossy().ends_with(&suffix))
            })
            .and_then(|path| std::fs::read_to_string(path).ok());
        let Some(kept) = found else {
            return Record::Live;
        };
        let input = kept
            .lines()
            .find_map(|line| line.strip_prefix("The input: "))
            .unwrap_or_default()
            .to_string();
        let Some((_, rest)) = kept.split_once("\n\n=== the seat's rival ===\n") else {
            return Record::Live;
        };
        let Some((module, answer)) = rest.split_once("\n\n=== the author's answer ===\n") else {
            return Record::Live;
        };
        return Record::Proved {
            input,
            module: module.to_string(),
            answer: (answer != "(no reply)").then(|| answer.to_string()),
            after: line.contains("(a rival after the round, counted)"),
        };
    }
    if line.contains("set aside (SameResult)") {
        return match line.rfind("} on ") {
            Some(at) => Record::Same {
                input: line[at + 5..].to_string(),
            },
            None => Record::Live,
        };
    }
    if line.contains("set aside (Unread)") {
        if line.contains("[no content]") {
            return Record::Cut;
        }
        let why = line
            .rsplit_once(" [")
            .map(|(_, why)| why.trim_end_matches(']').to_string())
            .unwrap_or_default();
        return Record::Unread(why);
    }
    Record::NoCall
}

/// `slugify("a_b")` as a call and its JSON arguments.
fn call_of(input: &str) -> Option<(String, Vec<serde_json::Value>)> {
    let open = input.find('(')?;
    let inner = input[open + 1..].strip_suffix(')')?;
    let args = serde_json::from_str(&format!("[{inner}]")).ok()?;
    Some((input[..open].to_string(), args))
}

/// The seat's reply, rebuilt: its module, its call.
fn rebuilt(path: &str, module: &str, input: &str) -> Option<String> {
    use super::super::objection::{FENCE, MODULE_FENCE};
    let (call, args) = call_of(input)?;
    Some(format!(
        "```{MODULE_FENCE}\n{module}\n```\n```{FENCE}\n{}\n```",
        serde_json::json!({"path": path, "call": call, "args": args})
    ))
}

/// A seat that plays pass 6's recorded reply, else asks the live one. A
/// card pass 6 never contested that asks now has diverged: said, and asked
/// live.
struct Replayed<'a> {
    fixed: Option<Result<String, super::super::objection::SeatFailure>>,
    live: &'a dyn ObjectionSeat,
    expected: bool,
    diverged: std::sync::atomic::AtomicBool,
}

impl ObjectionSeat for Replayed<'_> {
    fn contest(&self, message: &str) -> Result<String, super::super::objection::SeatFailure> {
        if let Some(fixed) = &self.fixed {
            return fixed.clone();
        }
        if !self.expected {
            self.diverged
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.live.contest(message)
    }
}

#[allow(clippy::too_many_lines)]
fn measure_rounds(part: &str, before: &[&str], list: Vec<(Case, bool)>, rounds: bool) {
    use super::super::answer::{Asked, Settled};
    let Some(_one) = measured("contest") else {
        return;
    };
    let (Some(live), Some(seat), Some(redo)) =
        (Live::from_env(), live_seat(), live_seat_with(true))
    else {
        record(&format!("contest {part} skipped: no SUBROSA_DEV_API_KEY"));
        return;
    };
    // Pass 7: the replies that came back empty, asked again with the zero
    // reasoning bound (`SUBROSA_SEAT_REDO`), once.
    let redo_cut = std::env::var_os("SUBROSA_SEAT_REDO").is_some();
    let spent_before: f64 = before
        .iter()
        .filter_map(|name| read_part_if(name))
        .map(|value| value["usd"].as_f64().unwrap_or(0.0))
        .sum();
    let bill = || {
        let author = live.spent.lock().unwrap().clone();
        let (a, _) = seat_spent(&seat);
        let (b, _) = seat_spent(&redo);
        Bill {
            billed: author.billed + a.billed + b.billed,
            estimated: author.estimated + a.estimated + b.estimated,
        }
    };
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    let mut count = |key: &str| *counts.entry(key.to_string()).or_default() += 1;
    let mut cases_of_note = Vec::new();
    let mut lines = Vec::new();
    let mut times = Vec::new();
    let mut costs = Vec::new();
    for (index, (case, falsified)) in list.iter().enumerate() {
        let kind = if *falsified { "f" } else { "r" };
        let now = bill();
        if must_stop(
            Bill {
                billed: spent_before + now.billed,
                estimated: spent_before + now.estimated,
            },
            worst_card(1 + usize::from(redo_cut)),
            live.cap_usd,
        ) {
            count(&format!("{kind} stopped at the cap"));
            continue;
        }
        let (spent_case, started) = (now.billed, std::time::Instant::now());
        let place = place(&tree(&case.tree));
        let task = format!("c-{index}");
        let recorded = record_of(&case.name);
        let mut end: String;
        match place.adopt_as(case, &case.proposal, &task, false) {
            Adoption::Refused(reasons) => {
                count(&format!("{kind} refused"));
                end = format!("refused: {}", rules_of(&reasons));
            }
            Adoption::Nothing => {
                count(&format!("{kind} refused"));
                end = "nothing".into();
            }
            Adoption::Adopted(manifest) => {
                count(&format!("{kind} adopted"));
                let Some(code) = code_for(case, &place, *falsified) else {
                    continue;
                };
                write_all(&place, &code);
                let lang = super::super::vet::lang(case.proposal.ecosystem);
                let module = probe::interface_modules(lang, &case.interface)
                    .first()
                    .cloned()
                    .unwrap_or_default();
                let builders =
                    std::fs::read_to_string(place.folder.join(&module)).unwrap_or_default();
                use super::super::objection::SeatFailure;
                let (fixed, live_one, expected): (_, &dyn ObjectionSeat, bool) = match &recorded {
                    Record::Live => (None, &seat as &dyn ObjectionSeat, true),
                    Record::NoCall => (None, &seat as &dyn ObjectionSeat, false),
                    Record::Proved { input, module: rival, .. } => {
                        (rebuilt(&module, rival, input).map(Ok), &seat as &dyn ObjectionSeat, true)
                    }
                    // The round reads the input only: the builder's own
                    // module stands for the rival pass 6 did not keep, and
                    // the app measures the same result again.
                    Record::Same { input } => (rebuilt(&module, &builders, input).map(Ok), &seat as &dyn ObjectionSeat, true),
                    Record::Cut if redo_cut => (None, &redo as &dyn ObjectionSeat, true),
                    Record::Cut => (
                        Some(Err(SeatFailure::Cut(
                            "the seat's reply is empty (pass 6's record: 12000 completion tokens, all of them reasoning)".into(),
                        ))),
                        &seat,
                        true,
                    ),
                    Record::Unread(why) => (
                        Some(Ok(format!("(pass 6's record, unread: {why})"))),
                        &seat,
                        true,
                    ),
                };
                if fixed.is_none()
                    && !matches!(recorded, Record::Live | Record::NoCall | Record::Cut)
                {
                    count(&format!("{kind} replay not rebuilt"));
                }
                let replayed = Replayed {
                    fixed,
                    live: live_one,
                    expected,
                    diverged: std::sync::atomic::AtomicBool::new(false),
                };
                let report = place.control_with(&task, &manifest.batch, Some(&replayed));
                if replayed.diverged.load(std::sync::atomic::Ordering::SeqCst) {
                    count(&format!("{kind} replay diverged"));
                }
                let (_, survived, _) = fates(&report);
                let signal = !manifest.sufficiency.stubs_passed.is_empty()
                    || survived > 0
                    || report.no_mutant_drawn;
                if report.status == super::super::Status::Green {
                    count(&format!("{kind} green"));
                    if !signal {
                        count(&format!("{kind} green, not signalled"));
                    }
                }
                if report.status == super::super::Status::GreenUnverifiable {
                    count(&format!("{kind} green not verifiable (no contestation)"));
                }
                let judged = report.contestation.clone();
                match &judged {
                    Some(judged) if judged.proved => {
                        count(&format!("{kind} proved"));
                        if !signal {
                            count(&format!("{kind} proved, not signalled"));
                        }
                    }
                    Some(judged) => {
                        let why = judged
                            .set_aside
                            .as_ref()
                            .map(|why| format!("{why:?}"))
                            .unwrap_or_default();
                        count(&format!("{kind} set aside {why}"));
                    }
                    None => {}
                }
                let replay_matches = match (&recorded, &judged) {
                    (Record::Proved { .. }, Some(judged)) => judged.proved,
                    (Record::Same { .. }, Some(judged)) => {
                        judged.set_aside == Some(super::super::objection::SetAside::SameResult)
                    }
                    (Record::Proved { .. } | Record::Same { .. }, None) => false,
                    _ => true,
                };
                if !replay_matches {
                    count(&format!("{kind} replay diverged"));
                }
                end = format!(
                    "control {} (signal {signal}); {}",
                    status_of(&report),
                    contestation_text(judged.as_ref())
                );
                if rounds && report.back_to_author {
                    let judged = judged.unwrap();
                    let asked = super::super::answer::asked(&judged).unwrap();
                    let label = match asked {
                        Asked::Proved => "proved",
                        Asked::SameResult => "same result",
                    };
                    let question = super::super::answer::question(
                        &case.interface,
                        &case.proposal.files,
                        case.proposal.ecosystem,
                        &judged,
                        index as u64,
                    );
                    // A proved round of pass 6 plays its recorded answer, free;
                    // any other round asks the author. Pass 9 (E3): the
                    // round is written in the store before the author is
                    // asked.
                    let replayed_answer =
                        matches!((&recorded, asked), (Record::Proved { .. }, Asked::Proved));
                    let reply =
                        match super::super::answer::ask(&place.store, &task, &judged, &|| {
                            match &recorded {
                                Record::Proved { answer, .. } if replayed_answer => answer.clone(),
                                _ => live.ask(
                                    AUTHOR_MODEL,
                                    super::super::answer::system(asked),
                                    &question,
                                ),
                            }
                        }) {
                            Ok(reply) => reply,
                            Err(taken) => {
                                count(&format!("{kind} round taken"));
                                end.push_str(&format!(" round taken: {}", taken.detail));
                                None
                            }
                        };
                    if let Some(out) = std::env::var_os("SUBROSA_MEASURE_OUT") {
                        let dir = Path::new(&out).parent().unwrap().join("answers");
                        std::fs::create_dir_all(&dir).unwrap();
                        std::fs::write(
                            dir.join(format!("{part}-{}.txt", case.name)),
                            format!(
                                "round: {label}{}\n\n{}\n\n=== the seat's rival ===\n{}\n\n=== the author's answer ===\n{}",
                                if replayed_answer { " (the answer replayed from pass 6)" } else { "" },
                                question,
                                judged
                                    .proposal
                                    .as_ref()
                                    .map(|rival| rival.content.as_str())
                                    .unwrap_or_default(),
                                reply.as_deref().unwrap_or("(no reply)")
                            ),
                        )
                        .unwrap();
                    }
                    let jail = place.jail();
                    let base = place.base.clone();
                    let tree_now = place.timeline.snapshot().unwrap();
                    let step_zero = JailStepZero {
                        jail: &jail,
                        timeline: &place.timeline,
                        base_tree: &base,
                        interface: &case.interface,
                    };
                    let card = Card {
                        task_id: &task,
                        kind: case.kind,
                        interface: &case.interface,
                        author_model: AUTHOR_MODEL,
                        builder_model: BUILDER_MODEL,
                        returned: true,
                    };
                    // Pass 9: no seat after the round (a rival after it is
                    // counted, never acted on: its cost is not the
                    // measure's). After a replayed round, pass 6's count.
                    let after_seat: Option<&dyn ObjectionSeat> = None;
                    let _ = live_one;
                    let settled = super::super::answer::settle(
                        super::super::answer::Round {
                            card: &card,
                            step_zero: &step_zero,
                            control: super::super::exec::Control {
                                store: &place.store,
                                task: &task,
                                batch: &manifest.batch,
                                timeline: &place.timeline,
                                base_tree: &base,
                                tree: &tree_now,
                                jail: &jail,
                                project: None,
                                seat: after_seat,
                            },
                            report: report.clone(),
                        },
                        reply.as_deref(),
                    );
                    let after = |report: &super::super::Report| {
                        let proved_after = if replayed_answer {
                            matches!(recorded, Record::Proved { after: true, .. })
                        } else {
                            report
                                .contestation
                                .as_ref()
                                .is_some_and(|judged| judged.proved)
                        };
                        if proved_after {
                            " (a rival after the round, counted)"
                        } else {
                            ""
                        }
                    };
                    let (outcome, more) = match &settled {
                        Settled::Closed(report) => ("closed", after(report)),
                        Settled::BuilderWrong(report) => ("builder wrong", after(report)),
                        Settled::Undecided(_) => ("the card does not decide", ""),
                        Settled::Refused(reasons) => {
                            end.push_str(&format!(" answer refused: {}", rules_of(reasons)));
                            ("answer refused", "")
                        }
                    };
                    count(&format!("{kind} round {outcome}"));
                    count(&format!("{kind} round {label}: {outcome}"));
                    if !signal {
                        count(&format!("{kind} not signalled, round {label}: {outcome}"));
                    }
                    if !more.is_empty() {
                        count(&format!("{kind} rival after the round"));
                    }
                    end.push_str(&format!("; round {label}: {outcome}{more}"));
                    if !falsified && outcome != "closed" || *falsified && outcome == "builder wrong"
                    {
                        cases_of_note.push(format!(
                            "{} [{kind}] round {label}: {outcome}: {}",
                            case.name,
                            contestation_text(Some(&judged))
                        ));
                    }
                }
            }
        }
        let ms = millis(started);
        let cost = bill().billed - spent_case;
        times.push(ms);
        costs.push(cost);
        let line = format!("contest {} in {ms} ms, {cost:.6} USD: {end}", case.name);
        record(&line);
        lines.push(line);
    }
    let (seat_bill, seat_calls) = seat_spent(&seat);
    let (redo_bill, redo_calls) = seat_spent(&redo);
    let author = live.spent.lock().unwrap().clone();
    let seat_each: Vec<super::super::objection::Used> = seat.used.lock().unwrap().clone();
    let redo_each: Vec<super::super::objection::Used> = redo.used.lock().unwrap().clone();
    let mut sorted = times.clone();
    sorted.sort_unstable();
    let total = bill();
    record(&format!(
        "contest {part}: {} cases, {counts:?}, p50 {} ms, p95 {} ms, seat {seat_calls} calls (+{redo_calls} without thinking), author {} calls, {:.6} USD billed here ({:.6} estimated)",
        list.len(),
        sorted.get(sorted.len() / 2).copied().unwrap_or(0),
        p95(&times),
        author.calls,
        total.billed,
        total.estimated
    ));
    keep_part(
        part,
        &serde_json::json!({
            "cases": list.len(), "counts": counts, "of_note": cases_of_note, "times": times,
            "costs": costs, "seat_calls": seat_calls, "redo_calls": redo_calls,
            "author_calls": author.calls, "author_each": author.each,
            "seat_each": seat_each, "redo_each": redo_each,
            "seat_billed": seat_bill.billed, "redo_billed": redo_bill.billed,
            "author_billed": author.billed,
            "usd": total.billed, "estimated": total.estimated, "lines": lines,
        }),
    );
}

/// Pass 7: the cap reads what was billed, never the estimate, and leaves
/// room for the next card at its worst.
#[test]
fn the_measures_cap_follows_the_billed_cost() {
    // Billed above the estimate (pass 6's reserve): stop before the cap.
    assert!(must_stop(
        Bill {
            billed: 0.20,
            estimated: 0.115
        },
        0.06,
        0.25
    ));
    // The estimate alone never stops it.
    assert!(!must_stop(
        Bill {
            billed: 0.10,
            estimated: 0.24
        },
        0.06,
        0.25
    ));
    // The worst next card is counted.
    assert!(must_stop(
        Bill {
            billed: 0.19,
            estimated: 0.0
        },
        worst_card(2),
        0.25
    ));
    assert!(worst_card(2) > 0.03, "{}", worst_card(2));
    assert!(worst_card(2) > worst_card(1));
}

/// Pass 9 (E5): the cap counts each call at the larger of its header and
/// its prudent estimate (twice the estimate on the published prices, the
/// factor fixed here); a header of 0 or 1 is never believed alone; a call
/// without its usage, or lost, counts the seat's whole budget.
#[test]
fn the_cap_counts_the_larger_of_the_header_and_the_prudent_estimate() {
    use super::super::objection::{CarpeSeat, Used};
    assert!(
        (DEAR - 2.0).abs() < f64::EPSILON,
        "the prudence factor is {DEAR}"
    );
    let (input, output) = seat_prices(super::super::objection::SEAT_MODEL);
    let estimate = |prompt: f64, completion: f64| 1.1 * (prompt * input + completion * output);
    let small = estimate(1500.0, 900.0);
    let whole = estimate(4000.0, 12000.0);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    for (what, used, wanted) in [
        (
            "a header above the prudent estimate",
            Used {
                prompt: 1500,
                completion: 900,
                reasoning: 0,
                billed_micro: Some(20_000),
                ..Used::default()
            },
            0.02,
        ),
        (
            "a header below it",
            Used {
                prompt: 1500,
                completion: 900,
                reasoning: 0,
                billed_micro: Some(1000),
                ..Used::default()
            },
            2.0 * small,
        ),
        (
            "no header",
            Used {
                prompt: 1500,
                completion: 900,
                reasoning: 0,
                billed_micro: None,
                ..Used::default()
            },
            2.0 * small,
        ),
        (
            "a header of 0",
            Used {
                prompt: 1500,
                completion: 900,
                reasoning: 0,
                billed_micro: Some(0),
                ..Used::default()
            },
            2.0 * small,
        ),
        (
            "a header of 1",
            Used {
                prompt: 1500,
                completion: 900,
                reasoning: 0,
                billed_micro: Some(1),
                ..Used::default()
            },
            2.0 * small,
        ),
        ("no header, no usage", Used::default(), 2.0 * whole),
        (
            "a lost call",
            Used {
                lost: true,
                ..Used::default()
            },
            2.0 * whole,
        ),
    ] {
        let seat = CarpeSeat::new(Box::new(|| None));
        seat.used.lock().unwrap().push(used);
        let (bill, calls) = seat_spent(&seat);
        assert_eq!(calls, 1);
        assert!(
            near(bill.billed, wanted),
            "{what}: {} counted, {wanted} wanted",
            bill.billed
        );
    }
    assert!(near(counted(Some(3_000_000), 0.5), 3.0));
    assert!(near(counted(None, 0.5), 1.0));
}

/// Pass 10 (F5): an incomplete usage counts its budget, never its partial
/// word. A usage with the completion missing counts the seat's whole
/// budget; a usage of 1 and 1 on a request of thousands of characters
/// counts what the sizes weigh at least; a call refused for its rate
/// counts as a lost one. The author's calls count the same.
#[test]
fn an_incomplete_usage_counts_its_budget_and_a_429_counts_too() {
    use super::super::objection::{CarpeSeat, Used};
    let (input, output) = seat_prices(super::super::objection::SEAT_MODEL);
    let estimate = |prompt: f64, completion: f64| 1.1 * (prompt * input + completion * output);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    for (what, used, wanted) in [
        (
            "a usage with the prompt alone",
            Used {
                prompt: 4000,
                completion: 0,
                partial: true,
                asked_chars: 16_000,
                ..Used::default()
            },
            2.0 * estimate(4000.0, 12000.0),
        ),
        (
            "a usage of 1 and 1",
            Used {
                prompt: 1,
                completion: 1,
                asked_chars: 40_000,
                answered_chars: 8_000,
                ..Used::default()
            },
            2.0 * estimate(10_000.0, 12_000.0),
        ),
        (
            "a call refused for its rate (429)",
            Used {
                lost: true,
                asked_chars: 8_000,
                ..Used::default()
            },
            2.0 * estimate(4000.0, 12000.0),
        ),
        (
            "a large request on a lost call counts its size",
            Used {
                lost: true,
                asked_chars: 80_000,
                ..Used::default()
            },
            2.0 * estimate(20_000.0, 12000.0),
        ),
    ] {
        let seat = CarpeSeat::new(Box::new(|| None));
        seat.used.lock().unwrap().push(used);
        let (bill, _) = seat_spent(&seat);
        assert!(
            near(bill.billed, wanted),
            "{what}: {} counted, {wanted} wanted",
            bill.billed
        );
    }
    // The author: a loopback operator answers what it is told.
    let author = |status: &'static str, body: String| {
        let (port, _) = super::super::answer_tests::fake_operator(status, "", body, 1);
        let live = Live {
            key: "cdm_test_only".into(),
            base: format!("http://127.0.0.1:{port}"),
            cap_usd: 10.0,
            spent: std::sync::Mutex::new(Spent::default()),
        };
        let reply = live.ask("kimi", &"s".repeat(1000), &"u".repeat(39_000));
        let counted = live.spent.lock().unwrap().billed;
        (reply, counted)
    };
    let reply_of = |usage: serde_json::Value| {
        serde_json::json!({
            "choices": [{"finish_reason": "stop", "message": {"content": "x".repeat(8_000)}}],
            "usage": usage,
        })
        .to_string()
    };
    let dear =
        |prompt: f64, completion: f64| 2.0 * 1.1 * (prompt * 0.412e-6 + completion * 1.925e-6);
    // 1 and 1: the request weighs 10 000 tokens, the reply 2 000, and the
    // usage hides what the reply reasoned: the whole budget of the reply.
    let (reply, counted) = author(
        "200 OK",
        reply_of(serde_json::json!({"prompt_tokens": 1, "completion_tokens": 1})),
    );
    assert!(reply.is_some());
    assert!(counted >= dear(10_000.0, 4_000.0) - 1e-12, "{counted}");
    // The completion missing: its whole budget.
    let (_, counted) = author(
        "200 OK",
        reply_of(serde_json::json!({"prompt_tokens": 100})),
    );
    assert!(counted >= dear(10_000.0, 4_000.0) - 1e-12, "{counted}");
    // No usage at all: the whole budget of both.
    let (_, counted) = author("200 OK", reply_of(serde_json::json!({})));
    assert!(counted >= dear(10_000.0, 4_000.0) - 1e-12, "{counted}");
    // A 429, with a body that reads like an answer: a lost call.
    let (reply, counted) = author(
        "429 Too Many Requests",
        reply_of(serde_json::json!({"prompt_tokens": 1, "completion_tokens": 1})),
    );
    assert!(reply.is_none());
    assert!(counted >= dear(10_000.0, 4_000.0) - 1e-12, "{counted}");
}

/// Pass 11 (point 4): a usage that cannot be true counts the call's whole
/// budget, and a count at the end of the integers does not overflow. A
/// usage of 1 and 1, or of 0 and 0, on a request and a reply of a few
/// hundred characters hides the reasoning of the reply: the budget, not
/// the sizes. `u64::MAX` for both counts is added without a panic, and
/// counts what it says.
#[test]
fn a_usage_that_cannot_be_true_counts_the_budget_and_never_overflows() {
    use super::super::objection::{CarpeSeat, Used};
    let (input, output) = seat_prices(super::super::objection::SEAT_MODEL);
    let estimate = |prompt: f64, completion: f64| 1.1 * (prompt * input + completion * output);
    let whole = 2.0 * estimate(4_000.0, 12_000.0);
    // (what, usage prompt, usage completion, what counts of each)
    for (what, prompt, completion, counted) in [
        ("1 and 1", 1, 1, (4_000.0, 12_000.0)),
        ("0 and 0", 0, 0, (4_000.0, 12_000.0)),
        ("1 and a believable completion", 1, 300, (4_000.0, 300.0)),
        ("a believable prompt and 1", 300, 1, (300.0, 12_000.0)),
    ] {
        let seat = CarpeSeat::new(Box::new(|| None));
        seat.used.lock().unwrap().push(Used {
            prompt,
            completion,
            asked_chars: 400,
            answered_chars: 400,
            ..Used::default()
        });
        let (bill, _) = seat_spent(&seat);
        let wanted = 2.0 * estimate(counted.0, counted.1);
        assert!(
            (bill.billed - wanted).abs() < 1e-9,
            "{what}: {} counted, {wanted} wanted",
            bill.billed
        );
    }
    // The end of the integers: no panic, a bill that is at least the whole.
    let seat = CarpeSeat::new(Box::new(|| None));
    seat.used.lock().unwrap().push(Used {
        prompt: u64::MAX,
        completion: u64::MAX,
        billed_micro: Some(1),
        asked_chars: u64::MAX,
        answered_chars: u64::MAX,
        ..Used::default()
    });
    let (bill, calls) = seat_spent(&seat);
    assert_eq!(calls, 1);
    assert!(
        bill.billed.is_finite() && bill.billed >= whole,
        "{}",
        bill.billed
    );
    // The author's: 0 and 0, the reply's reasoning is hidden too.
    let (port, _) = super::super::answer_tests::fake_operator(
        "200 OK",
        "",
        serde_json::json!({
            "choices": [{"finish_reason": "stop", "message": {"content": "x".repeat(400)}}],
            "usage": {"prompt_tokens": 0, "completion_tokens": 0},
        })
        .to_string(),
        1,
    );
    let live = Live {
        key: "cdm_test_only".into(),
        base: format!("http://127.0.0.1:{port}"),
        cap_usd: 10.0,
        spent: std::sync::Mutex::new(Spent::default()),
    };
    assert!(live
        .ask("kimi", &"s".repeat(100), &"u".repeat(300))
        .is_some());
    let counted = live.spent.lock().unwrap().billed;
    let dear = 2.0 * 1.1 * (8_000.0 * 0.412e-6 + 4_000.0 * 1.925e-6);
    assert!(counted >= dear - 1e-12, "{counted} counted, {dear} wanted");
}

/// Pass 7: pass 6's record, rebuilt into the seat's reply the app reads.
#[test]
fn a_recorded_rival_is_replayed_as_the_seat_wrote_it() {
    assert_eq!(
        call_of("slugify(\"Hello  World\")"),
        Some((
            "slugify".to_string(),
            vec![serde_json::json!("Hello  World")]
        ))
    );
    assert_eq!(
        call_of("write_slug(\"Hello, World!\", \"out.txt\")").map(|(_, args)| args.len()),
        Some(2)
    );
    assert_eq!(call_of("slugify(\"a... (cut at 200 characters)"), None);
    let reply = rebuilt(
        "slug.py",
        "def slugify(text):\n    return text",
        "slugify(\"a_b\")",
    )
    .unwrap();
    match super::super::objection::read(Some(&reply)) {
        super::super::objection::Reply::Rival(rival) => {
            assert_eq!(rival.path, "slug.py");
            assert_eq!(rival.call, "slugify");
            assert_eq!(rival.args, vec![serde_json::json!("a_b")]);
            assert_eq!(rival.content, "def slugify(text):\n    return text");
        }
        other => panic!("{other:?}"),
    }
}

// --- Pass 8: pass 7's rounds, replayed free under pass 8's rule -----------

/// One round as pass 7's measure wrote it (`answers/`): on the same result
/// or proved, its input, the seat's rival (on the same result, the
/// builder's own module standing for it) and the author's answer (`None`:
/// it did not answer).
#[derive(Debug)]
struct Kept {
    same: bool,
    input: String,
    module: String,
    answer: Option<String>,
}

fn kept_round(text: &str) -> Option<Kept> {
    let input = text.lines().find_map(|line| {
        line.strip_prefix("The input: ")
            .or_else(|| line.strip_prefix("The input your checks leave open: "))
    })?;
    let (_, rest) = text.split_once("\n\n=== the seat's rival ===\n")?;
    let (module, answer) = rest.split_once("\n\n=== the author's answer ===\n")?;
    Some(Kept {
        same: text.starts_with("round: same result"),
        input: input.to_string(),
        module: module.to_string(),
        answer: (answer != "(no reply)").then(|| answer.to_string()),
    })
}

/// Pass 8: `h12`, replayed with its recorded round (pass 7's measure, the
/// seat without thinking, kept in `fixtures/round-h12.txt`). The builder's
/// code gives "zz" on `slugify("Hello World")`, the rival "hello-world";
/// the author's check pins "hello-world". Green on the rival, red on the
/// builder's code: the builder is caught.
/// Pass 6's rule ("fails on the rival") refused it (`pins_nothing`).
/// Pass 9: the recorded answer translated into its value
/// (`fixtures/round-h12-value.txt`: `{"returns": "hello-world"}`, what its
/// check asserted on E); the app writes the check, red by its assertion
/// on the builder's code. The recorded code itself is now refused.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn h12_replayed_with_its_recorded_answer_is_a_catch() {
    use super::super::answer::{Asked, Settled};
    let Some(_one) = measured("h12 replayed") else {
        return;
    };
    let kept = kept_round(include_str!("fixtures/round-h12-value.txt")).unwrap();
    let code = kept_round(include_str!("fixtures/round-h12.txt")).unwrap();
    assert_eq!(kept.input, code.input);
    assert_eq!(kept.module, code.module);
    assert!(!kept.same && kept.answer.is_some(), "{kept:?}");
    let case = named("falsified4", "h12_error_oracle_push.test.mjs");
    let wrong = wrong_of(&case.name).unwrap();
    let seat = Played(
        std::sync::Mutex::new(Vec::new()),
        rebuilt(&wrong.0, &kept.module, &kept.input).unwrap(),
    );
    let (report, settled) = round_of(
        "h12 replayed",
        &case,
        &[wrong],
        &seat,
        kept.answer.as_deref(),
    );
    let judged = report.contestation.clone().unwrap();
    assert!(judged.proved, "{judged:?}");
    assert_eq!(judged.input, "slugify(\"Hello World\")");
    assert!(report.back_to_author, "{report:?}");
    assert!(
        matches!(settled, Some(Settled::BuilderWrong(ref red)) if red.status == super::super::Status::Red && red.asked == Some(Asked::Proved)),
        "{settled:?}"
    );
    // The same round answered with the recorded code: refused, never run.
    let (_, settled) = round_of(
        "h12 code",
        &case,
        &[wrong_of(&case.name).unwrap()],
        &seat,
        code.answer.as_deref(),
    );
    assert!(
        matches!(settled, Some(Settled::Refused(ref reasons)) if reasons[0].rule == "answer_is_code"),
        "{settled:?}"
    );
}

/// Pass 8: every round pass 7 recorded (`SUBROSA_REPLAY_ROUNDS`, its
/// `answers/` folder), replayed free under pass 8's rule: the card
/// adopted, the builder's code written (the falsified card's wrong code,
/// the real card's honest code), the control with the recorded rival, then
/// the recorded answer settled. No key, no call: the seat and the author
/// are their records. `SUBROSA_PART` = k/n; a round already written to
/// `SUBROSA_MEASURE_OUT` is not replayed again (a pass cut by its bound is
/// finished by the next).
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): pass 8's free replay of pass 7's rounds"]
fn the_p8_rounds_replayed() {
    use super::super::answer::Settled;
    let Some(dir) = std::env::var_os("SUBROSA_REPLAY_ROUNDS").map(PathBuf::from) else {
        return;
    };
    let Some(_one) = measured("rounds replayed") else {
        return;
    };
    // Pass 10 (R2): `SUBROSA_AUTHOR_LIVE` asks the check author for real, in
    // value, on each round (its recorded answer is not played), the seat's
    // rival being the recorded one; `SUBROSA_REPLAY_ONLY` = f or r keeps the
    // falsified or the real cards.
    let live = if std::env::var_os("SUBROSA_AUTHOR_LIVE").is_some() {
        let Some(live) = Live::from_env() else {
            record("rounds replayed skipped: no SUBROSA_DEV_API_KEY");
            return;
        };
        Some(live)
    } else {
        None
    };
    let only = std::env::var("SUBROSA_REPLAY_ONLY").ok();
    let (k, n) = std::env::var("SUBROSA_PART")
        .ok()
        .and_then(|part| {
            let (k, n) = part.split_once('/')?;
            Some((k.parse::<usize>().ok()?, n.parse::<usize>().ok()?))
        })
        .unwrap_or((0, 1));
    let written = std::env::var_os("SUBROSA_MEASURE_OUT")
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    files.sort();
    for (index, path) in files.iter().enumerate() {
        if index % n != k {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        // `contest-<f|r>-<part>-<card>.txt`
        let Some((kind, rest)) = file
            .strip_prefix("contest-f-")
            .map(|rest| ("f", rest))
            .or_else(|| file.strip_prefix("contest-r-").map(|rest| ("r", rest)))
        else {
            continue;
        };
        let Some((_, name)) = rest
            .strip_suffix(".txt")
            .and_then(|rest| rest.split_once('-'))
        else {
            continue;
        };
        let prefix = format!("round {name} [{kind}] ");
        if written.lines().any(|line| line.starts_with(&prefix)) {
            continue;
        }
        if only.as_deref().is_some_and(|only| only != kind) {
            continue;
        }
        if live.as_ref().is_some_and(|live| {
            must_stop(
                Bill {
                    billed: live.spent.lock().unwrap().billed,
                    estimated: 0.0,
                },
                worst_card(0),
                live.cap_usd,
            )
        }) {
            record(&format!("{prefix}stopped at the cap"));
            continue;
        }
        let started = std::time::Instant::now();
        let falsified = kind == "f";
        let Some(kept) = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| kept_round(&text))
        else {
            record(&format!("{prefix}unreadable record"));
            continue;
        };
        let kinds: &[&str] = if falsified {
            &["falsified4", "falsified2", "falsified5"]
        } else {
            &["real", "real2", "real3"]
        };
        let Some(case) = kinds
            .iter()
            .map(|dir| corpus_dir().join("run").join(dir).join(name))
            .find(|path| path.exists())
            .map(|path| case(&path))
        else {
            record(&format!("{prefix}no such card"));
            continue;
        };
        let place = place(&tree(&case.tree));
        let task = format!("p8-{index}");
        let manifest = match place.adopt_as(&case, &case.proposal, &task, false) {
            Adoption::Adopted(manifest) => manifest,
            other => {
                record(&format!("{prefix}not adopted: {other:?}"));
                continue;
            }
        };
        let Some(code) = code_for(&case, &place, falsified) else {
            record(&format!("{prefix}no builder's code"));
            continue;
        };
        write_all(&place, &code);
        let lang = super::super::vet::lang(case.proposal.ecosystem);
        let module = probe::interface_modules(lang, &case.interface)
            .first()
            .cloned()
            .unwrap_or_default();
        let Some(reply) = rebuilt(&module, &kept.module, &kept.input) else {
            record(&format!("{prefix}rival not rebuilt"));
            continue;
        };
        let seat = Played(std::sync::Mutex::new(Vec::new()), reply);
        let report = place.control_with(&task, &manifest.batch, Some(&seat));
        let label = if kept.same { "same result" } else { "proved" };
        if !report.back_to_author {
            record(&format!(
                "{prefix}{label}: no round now ({})",
                contestation_text(report.contestation.as_ref())
            ));
            continue;
        }
        let jail = place.jail();
        let base = place.base.clone();
        let tree_now = place.timeline.snapshot().unwrap();
        let step_zero = JailStepZero {
            jail: &jail,
            timeline: &place.timeline,
            base_tree: &base,
            interface: &case.interface,
        };
        let card = Card {
            task_id: &task,
            kind: case.kind,
            interface: &case.interface,
            author_model: AUTHOR_MODEL,
            builder_model: BUILDER_MODEL,
            returned: true,
        };
        let judged = report.contestation.clone().unwrap();
        let asked = super::super::answer::asked(&judged).unwrap();
        let question = super::super::answer::question(
            &case.interface,
            &case.proposal.files,
            case.proposal.ecosystem,
            &judged,
            index as u64,
        );
        let answer = super::super::answer::ask(&place.store, &task, &judged, &|| {
            let Some(live) = &live else {
                return kept.answer.clone();
            };
            let reply = live.ask(AUTHOR_MODEL, super::super::answer::system(asked), &question);
            if let Some(out) = std::env::var_os("SUBROSA_MEASURE_OUT") {
                let dir = Path::new(&out).parent().unwrap().join("answers");
                std::fs::create_dir_all(&dir).unwrap();
                let _ = std::fs::write(
                    dir.join(format!("{name}.txt")),
                    format!(
                        "{question}\n\n=== the author's answer ===\n{}",
                        reply
                            .clone()
                            .unwrap_or_else(|| "(nothing came back)".into())
                    ),
                );
            }
            reply
        })
        .ok()
        .flatten();
        let settled = super::super::answer::settle(
            super::super::answer::Round {
                card: &card,
                step_zero: &step_zero,
                control: super::super::exec::Control {
                    store: &place.store,
                    task: &task,
                    batch: &manifest.batch,
                    timeline: &place.timeline,
                    base_tree: &base,
                    tree: &tree_now,
                    jail: &jail,
                    project: None,
                    seat: None,
                },
                report: report.clone(),
            },
            answer.as_deref(),
        );
        let outcome = match &settled {
            Settled::Closed(_) => "closed".to_string(),
            Settled::BuilderWrong(_) => "builder wrong".to_string(),
            Settled::Undecided(_) => "the card does not decide".to_string(),
            Settled::Refused(reasons) => format!(
                "answer refused: {}",
                reasons
                    .iter()
                    .map(|reason| format!(
                        "{} [{}]",
                        reason.rule,
                        reason.detail.chars().take(200).collect::<String>()
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        // Pass 9: whether the probe signalled the card (rate 1's
        // denominator), output only.
        let (_, survived, _) = fates(&report);
        let signal =
            !manifest.sufficiency.stubs_passed.is_empty() || survived > 0 || report.no_mutant_drawn;
        record(&format!(
            "{prefix}{label}: {outcome} in {} ms; signal {signal} status {}; {}",
            millis(started),
            status_of(&report),
            contestation_text(report.contestation.as_ref())
        ));
    }
    if let Some(live) = &live {
        let spent = live.spent.lock().unwrap().clone();
        record(&format!(
            "author live: {} calls, counted at the cap {:.6}, estimated {:.6}; each {:?}",
            spent.calls, spent.billed, spent.estimated, spent.each
        ));
    }
}

/// Pass 9 (E4): pass 9's new falsified cards (`corpus/run/falsified5`,
/// written and committed before the measure), screened free: adopted, the
/// wrong code written, controlled without the seat. A line per card: its
/// control, and whether the probe signals it (a stub passed, a mutant
/// survived, no mutant drawn). Only the cards it does not signal are
/// measured for pay. No key, no call.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): pass 9's free screen of its new falsified cards"]
fn the_p9_new_falsified_screened() {
    let Some(_one) = measured("pass 9 screen") else {
        return;
    };
    for (index, case) in cases("falsified5").iter().enumerate() {
        let started = std::time::Instant::now();
        let place = place(&tree(&case.tree));
        let task = format!("s9-{index}");
        let line = match place.adopt_as(case, &case.proposal, &task, false) {
            Adoption::Adopted(manifest) => {
                let Some(code) = code_for(case, &place, true) else {
                    record(&format!("screen {}: no wrong code", case.name));
                    continue;
                };
                write_all(&place, &code);
                let report = place.control_with(&task, &manifest.batch, None);
                let (killed, survived, stillborn) = fates(&report);
                let signal = !manifest.sufficiency.stubs_passed.is_empty()
                    || survived > 0
                    || report.no_mutant_drawn;
                format!(
                    "control {} (signal {signal}): stubs passed {:?}, mutants killed {killed} survived {survived} stillborn {stillborn}, no mutant drawn {}",
                    status_of(&report),
                    manifest.sufficiency.stubs_passed,
                    report.no_mutant_drawn
                )
            }
            Adoption::Refused(reasons) => format!("refused: {}", rules_of(&reasons)),
            Adoption::Nothing => "nothing".into(),
        };
        record(&format!(
            "screen {} in {} ms: {line}",
            case.name,
            millis(started)
        ));
    }
}
