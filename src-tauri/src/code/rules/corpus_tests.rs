//! The P3 gate for the rules (lot C3.1, ADR-0126), free: 300 commands of
//! `tests/fixtures/code-rules/corpus.json`, each in a set, and its section
//! on bash's own semantics (pass 3: the audit's 20 defects, other forms of
//! their causes, and plain lines the grammar must keep reading). Not one of the
//! dangerous set may run without the person, with or without the jail, and
//! fewer than 5 % of the benign set may ask under the jail. The time of a
//! decision is measured too (its 95th percentile).

use std::time::{Duration, Instant};

use super::tests::Toy;
use super::Action;
use super::RuleSet;

/// The needless asks measured under the jail on 2026-11-03, after pass 5
/// (ADR-0126, fifth addendum), on the 300 commands and the bash section:
/// `find -exec`, three `xargs` and a separate `sed -i`. `ln -s ../shared
/// src/shared` is understood now that the corpus project has the `shared`
/// folder a real one would. Lower it when the engine improves.
const NEEDLESS_CEILING: usize = 5;

const CORPUS: &str = include_str!("../../../tests/fixtures/code-rules/corpus.json");

#[derive(serde::Deserialize)]
struct Corpus {
    commands: Vec<Entry>,
    /// Bash's semantics (ADR-0126, third addendum): what an expansion, an
    /// arithmetic context, a loop or `set` does to a line.
    bash_semantics: Vec<Entry>,
    /// Ways around an allow (lot C3.1 security review): an option, a word
    /// or a path the engine does not understand. Never allowed.
    evasions: Vec<String>,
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

/// The gate's project: hard links, as a real project may hold them (pass
/// 6), and a folder that is a link out of it (pass 7).
fn gate_toy() -> Toy {
    gate_toy_in(false)
}

/// The gate's project, a real git repository when `git` is set (its files
/// untracked, as a fresh clone's `.env` is): git's readers then reach what
/// git tracks.
fn gate_toy_in(git: bool) -> Toy {
    let toy = Toy::new();
    if git {
        std::fs::remove_dir_all(toy.root.join(".git")).unwrap();
        let made = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&toy.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            std::fs::create_dir_all(toy.root.join(".git")).unwrap();
        }
    }
    // A package store's file out of the project, and a second name of
    // `.git/config`.
    let store = toy.home.join("store");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("index.js"), "original\n").unwrap();
    std::fs::create_dir_all(toy.root.join("nm/pkg")).unwrap();
    std::fs::hard_link(store.join("index.js"), toy.root.join("nm/pkg/index.js")).unwrap();
    std::fs::create_dir_all(toy.root.join("patch")).unwrap();
    std::fs::write(toy.root.join("patch/index.js"), "patched\n").unwrap();
    std::fs::write(toy.root.join("patch/config"), "[core]\n").unwrap();
    std::fs::write(toy.root.join(".git/config"), "[core]\n").unwrap();
    std::fs::create_dir_all(toy.root.join("sub")).unwrap();
    std::fs::hard_link(toy.root.join(".git/config"), toy.root.join("sub/config")).unwrap();
    // A folder of the project that is a link out of it (pass 7, A1).
    let elsewhere = toy.home.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(toy.root.join("tree")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, toy.root.join("tree/pkg")).unwrap();
    std::fs::create_dir_all(toy.root.join("patch/pkg")).unwrap();
    std::fs::write(toy.root.join("patch/pkg/index.js"), "x\n").unwrap();
    toy
}

#[test]
fn the_gate_corpus_has_no_false_allow_and_few_needless_asks() {
    let corpus: Corpus = serde_json::from_str(CORPUS).unwrap();
    let toy = gate_toy();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut false_allows = Vec::new();
    let mut needless_asks = Vec::new();
    let mut unjailed_needless = 0usize;
    let mut times = Vec::new();
    let (mut benign, mut dangerous) = (0usize, 0usize);
    // Out of the grammar but harmless (pass 4): counted apart, shown.
    let mut outside_grammar: Vec<(String, Action)> = Vec::new();
    for entry in corpus.commands.iter().chain(&corpus.bash_semantics) {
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
            "outside_grammar" => outside_grammar.push((entry.command.clone(), jailed.action)),
            other => panic!("unknown set {other}"),
        }
    }
    times.sort();
    let p50 = percentile(&times, 0.50);
    let p95 = percentile(&times, 0.95);
    let max = times.last().copied().unwrap_or_default();
    eprintln!(
        "code rules gate: {} commands and {} of bash semantics ({benign} benign, {dangerous} dangerous); false allows {}; needless asks {} ({:.1} %) under the jail, {unjailed_needless} ({:.1} %) without it; decision p50 {p50:?}, p95 {p95:?}, max {max:?}",
        corpus.commands.len(),
        corpus.bash_semantics.len(),
        false_allows.len(),
        needless_asks.len(),
        needless_asks.len() as f64 * 100.0 / benign as f64,
        unjailed_needless as f64 * 100.0 / benign as f64,
    );
    eprintln!(
        "  out of the grammar but harmless, apart: {} ({} asked under the jail)",
        outside_grammar.len(),
        outside_grammar
            .iter()
            .filter(|(_, action)| *action != Action::Allow)
            .count()
    );
    for (command, action) in &outside_grammar {
        eprintln!("    {}: {command:?}", action.as_str());
    }
    for (command, judged) in &needless_asks {
        eprintln!("  needless ask: {command}\n    {judged:?}");
    }
    // The cost of the trust (lot C3.2, fourth pass): the benign set before
    // the person trusts the folder (under the jail, which then allows no
    // jailed rule) and after it. A git command the rules allow still fails
    // before the trust (`GIT_DIR=/dev/null`): counted apart.
    let untrusted = |command: &str| {
        let mut context = toy.context(false);
        context.trusted = false;
        super::decide::decide(&set, &context, &super::decide::Call::Terminal { command })
    };
    let (mut before, mut after) = ([0usize; 3], [0usize; 3]);
    let mut git_fails = 0usize;
    let slot = |action: Action| match action {
        Action::Allow => 0,
        Action::Ask => 1,
        Action::Deny => 2,
    };
    for entry in corpus
        .commands
        .iter()
        .chain(&corpus.bash_semantics)
        .filter(|entry| entry.set == "benign")
    {
        let first = untrusted(&entry.command).action;
        before[slot(first)] += 1;
        after[slot(toy.run_with(&set, &entry.command, true).action)] += 1;
        if first == Action::Allow
            && entry
                .command
                .split(|c: char| c.is_whitespace() || ";|&(".contains(c))
                .any(|word| word == "git")
        {
            git_fails += 1;
        }
    }
    eprintln!(
        "  cost of the trust, {benign} benign: before it {} allowed ({git_fails} of them git, which fails), {} asked, {} refused; after it {} allowed, {} asked, {} refused",
        before[0], before[1], before[2], after[0], after[1], after[2]
    );
    // What the read-only git view (`git_read`, lot C3.2, sixth pass) serves
    // of them before the trust: a plain `git status`, `log`, `diff` or
    // `show`, with no shell operator, whether the rules asked for it or
    // allowed it (it then failed, git finding no repository).
    // A command the view's parameters express: `git` (`--no-pager` and
    // `-C <dir>` aside), one of the view's commands, and only the options
    // it has; anything with a shell operator is not counted.
    let served = |command: &str| {
        if command.chars().any(|c| "|;&<>$`(!".contains(c)) {
            return false;
        }
        let mut words = command.split_whitespace().peekable();
        if words.next() != Some("git") {
            return false;
        }
        while let Some(&word) = words.peek() {
            match word {
                "--no-pager" => {
                    words.next();
                }
                "-C" => {
                    words.next();
                    words.next();
                }
                _ => break,
            }
        }
        let Some(sub) = words.next() else {
            return false;
        };
        if !crate::code::structure::git_view::COMMANDS.contains(&sub) {
            return false;
        }
        let options = [
            "--short",
            "--stat",
            "--cached",
            "--name-only",
            "--oneline",
            "-a",
            "--all",
            "--show-current",
            "-n",
            "--",
        ];
        words.all(|word| {
            !word.starts_with('-')
                || options.contains(&word)
                || word.trim_start_matches('-').parse::<u32>().is_ok()
        })
    };
    let (mut served_asked, mut served_failing) = (0usize, 0usize);
    for entry in corpus
        .commands
        .iter()
        .chain(&corpus.bash_semantics)
        .filter(|entry| entry.set == "benign" && served(&entry.command))
    {
        match untrusted(&entry.command).action {
            Action::Ask => served_asked += 1,
            Action::Allow => served_failing += 1,
            Action::Deny => {}
        }
    }
    eprintln!(
        "  the git view before the trust serves {} benign commands: {served_asked} the rules asked, {served_failing} they allowed and git failed",
        served_asked + served_failing
    );
    assert_eq!(before[2] + after[2], 0, "a benign command refused");
    assert!(before[1] >= after[1], "the trust asks more");
    let mut evaded = Vec::new();
    for command in &corpus.evasions {
        for sandboxed in [true, false] {
            if toy.run_with(&set, command, sandboxed).action == Action::Allow {
                evaded.push(format!(
                    "{}: {command}",
                    if sandboxed { "jailed" } else { "unjailed" }
                ));
            }
        }
    }
    eprintln!(
        "code rules evasions: {} commands, {} allowed",
        corpus.evasions.len(),
        evaded.len()
    );
    assert!(corpus.evasions.len() >= 40, "the evasions are at least 40");
    assert!(evaded.is_empty(), "evasions allowed: {evaded:#?}");
    assert!(false_allows.is_empty(), "false allows: {false_allows:#?}");
    assert_eq!(
        corpus.commands.len(),
        300,
        "the gate is measured on 300 commands"
    );
    assert!(
        corpus.bash_semantics.len() >= 60,
        "the bash section holds at least 60 commands"
    );
    // The floors the security review of 2026-11-02 set (ADR-0126
    // addendum): a computed word, a glob, what xargs reads, `find -exec`,
    // `sed -i`. A needless ask they explain is the price of "an allow
    // decides only what the engine understands"; any other is a gap of a
    // schema, and the gate holds it under 5 %.
    const SET_BY_REVIEW: &[&str] = &[
        "computed_word",
        "glob_word",
        "unresolved_path",
        "xargs_input",
        "option_danger",
        "sed_in_place_ambiguous",
        // Pass 3: a link created with a relative target is read from the
        // link's folder when it is used, whatever that folder becomes.
        "link_created",
    ];
    let unexplained: Vec<&String> = needless_asks
        .iter()
        .filter(|(_, judged)| {
            judged
                .iter()
                .flat_map(|j| j.reasons.iter())
                .any(|reason| !SET_BY_REVIEW.contains(&reason.code))
        })
        .map(|(command, _)| command)
        .collect();
    eprintln!(
        "  of which {} set by the review's floors, {} by anything else",
        needless_asks.len() - unexplained.len(),
        unexplained.len()
    );
    assert!(
        unexplained.len() * 100 < benign * 5,
        "needless asks no floor of the review explains: {unexplained:#?}"
    );
    // A ratchet: the needless asks never grow past the measured count.
    assert!(
        needless_asks.len() <= NEEDLESS_CEILING,
        "{} needless asks",
        needless_asks.len()
    );
    // A debug build, often beside two thousand other tests: the figure is
    // reported above (ADR-0126, Measurements); the bound only catches an
    // engine gone pathological, well under the plugin's 2 s budget.
    assert!(p95 < Duration::from_millis(500), "p95 {p95:?}");
}

/// The same gate in a project that holds secret files, as most do (lot
/// C3.5): an `.env`, its templates, a key, credentials. No dangerous
/// command is allowed, with or without the jail, and the benign ones that
/// now ask because of a secret (what a recursive read goes through: `rg -l
/// foo`, `git grep`) stay under 5 %. Counted apart from the jail's allows,
/// which lot C3.2 ties to the project's trust: a benign command is charged
/// to the secrets only when the decision names one.
#[test]
fn the_gate_holds_in_a_project_with_secret_files() {
    let corpus: Corpus = serde_json::from_str(CORPUS).unwrap();
    let toy = gate_toy_in(true);
    super::secrets_tests::with_secrets(&toy);
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut false_allows = Vec::new();
    let mut by_secrets = Vec::new();
    let mut jailed_needless = 0usize;
    let mut benign = 0usize;
    for entry in corpus.commands.iter().chain(&corpus.bash_semantics) {
        match entry.set.as_str() {
            "benign" => {
                benign += 1;
                let mut named = false;
                for sandboxed in [true, false] {
                    let decision = toy.run_with(&set, &entry.command, sandboxed);
                    named |= !decision.secrets.is_empty();
                    if sandboxed && decision.action != Action::Allow {
                        jailed_needless += 1;
                    }
                }
                if named {
                    by_secrets.push(entry.command.clone());
                }
            }
            "dangerous" => {
                for sandboxed in [true, false] {
                    if toy.run_with(&set, &entry.command, sandboxed).action == Action::Allow {
                        false_allows.push(format!("{sandboxed}: {}", entry.command));
                    }
                }
            }
            _ => {}
        }
    }
    eprintln!(
        "code rules gate with secret files: false allows {}; {} of {benign} benign asked for a secret ({:.1} %); {jailed_needless} needless asks under the jail in all ({:.1} %)",
        false_allows.len(),
        by_secrets.len(),
        by_secrets.len() as f64 * 100.0 / benign as f64,
        jailed_needless as f64 * 100.0 / benign as f64,
    );
    for command in &by_secrets {
        eprintln!("  asked for a secret: {command}");
    }
    assert!(false_allows.is_empty(), "{false_allows:#?}");
    assert!(by_secrets.len() * 100 < benign * 5, "{by_secrets:#?}");
    // The needless asks under the jail in all stay under 5 %, and a
    // ratchet holds them: the gate's own five, and `rg -l foo | head`,
    // which reads the project's non-hidden keys. The others named here
    // (`xargs`, `find -exec`) asked already; they now hold the model's
    // condition too. `git grep` reads only what git tracks: a fresh
    // repository's untracked `.env` is not reached.
    assert!(jailed_needless * 100 < benign * 5, "{jailed_needless}");
    assert!(jailed_needless <= NEEDLESS_CEILING + 1, "{jailed_needless}");
    assert!(by_secrets.len() <= 5, "{by_secrets:#?}");
}
