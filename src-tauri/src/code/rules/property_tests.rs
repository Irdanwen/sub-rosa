//! The property behind every allow (ADR-0126 addendum): an allow decides
//! only a command the engine understands in full. For every default allow
//! rule, each of its examples is rewritten with an option no schema lists,
//! a dangerous-looking unknown option, a computed word, a substitution, a
//! glob or a brace expansion where the command reads its options, and none
//! of them may come back allowed.

use super::defaults::DEFAULTS;
use super::schema::schema_for;
use super::shell::{analyze, Word};
use super::tests::Toy;
use super::{Action, RuleSet};

/// Where the command reads its own options: after the words that name it.
fn insertion_point(words: &[Word]) -> usize {
    if words
        .first()
        .and_then(Word::lit)
        .is_some_and(|name| name.starts_with("./"))
    {
        // A project's program defines its own options; only computed
        // words and globs are checked there.
        return 1;
    }
    schema_for(words).map_or(1, |(_, len)| len)
}

const STRANGERS: &[&str] = &[
    "--subrosa-unknown-option",
    "--subrosa-unknown-option=1",
    "-\u{2603}",
    "$SUBROSA_X",
    "\"${SUBROSA_X}\"",
    "$(printf x)",
    "`printf x`",
    "*",
    "{a,b}",
];

#[test]
fn every_default_allow_names_a_schema() {
    let toy = Toy::new();
    for default in DEFAULTS
        .iter()
        .filter(|d| d.tool == "terminal" && d.action == Action::Allow)
    {
        for example in default.matches {
            let analysis = analyze(example, Some(toy.root.clone()), &toy.home);
            for sub in &analysis.subs {
                let (_, described) = super::schema::check(&sub.words);
                assert!(described, "{} has no schema: {example}", default.pattern);
            }
        }
    }
}

#[test]
fn an_allow_never_decides_what_it_does_not_understand() {
    let toy = Toy::new();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut allowed = Vec::new();
    let mut tried = 0usize;
    for default in DEFAULTS
        .iter()
        .filter(|d| d.tool == "terminal" && d.action == Action::Allow)
    {
        for example in default.matches {
            let analysis = analyze(example, Some(toy.root.clone()), &toy.home);
            let Some(sub) = analysis.subs.first() else {
                continue;
            };
            // `echo`'s words are text, declared free and harmless.
            if matches!(schema_for(&sub.words), Some((s, _)) if s.mode == super::schema::Mode::Text)
            {
                continue;
            }
            let at = insertion_point(&sub.words);
            let program = sub.words[0].shown().starts_with("./");
            // The words that name the command are plain in every example;
            // the rest is kept as written, quotes included.
            let raw: Vec<&str> = example.splitn(at + 1, ' ').collect();
            for stranger in STRANGERS {
                if program && stranger.starts_with('-') {
                    continue;
                }
                let mut generated: Vec<&str> = raw[..at.min(raw.len())].to_vec();
                generated.push(stranger);
                generated.extend(raw.get(at).copied());
                let command = generated.join(" ");
                tried += 1;
                for sandboxed in [true, false] {
                    if toy.run_with(&set, &command, sandboxed).action == Action::Allow {
                        allowed.push(command.clone());
                    }
                }
            }
        }
    }
    assert!(tried > 500, "only {tried} commands generated");
    assert!(
        allowed.is_empty(),
        "allowed without being understood: {allowed:#?}"
    );
}

/// Words only known when the command runs, in every form the review named.
const NOT_LITERAL: &[&str] = &["-e*", "*", "$x", "$(x)", "{a,b}", "~u", "-exe?"];

/// For every command a schema describes, a word that is not literal, at
/// any position the command reads (not after a program, whose words are
/// its own), is never allowed, even by a person who allows everything.
#[test]
fn no_command_of_the_schema_allows_a_word_it_does_not_know() {
    use super::schema::{schemas, Mode};
    use super::Written;
    let toy = Toy::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("code-rules.json");
    let everything = Written {
        tool: "*".into(),
        pattern: "*".into(),
        action: "allow".into(),
        sandboxed: false,
        matches: Vec::new(),
        not_match: Vec::new(),
        justification: None,
    };
    std::fs::write(
        &file,
        serde_json::json!({ "rules": [everything] }).to_string(),
    )
    .unwrap();
    let set = RuleSet::assemble(Some(&file), Some(&toy.root));
    let mut allowed = Vec::new();
    let mut tried = 0usize;
    for schema in schemas() {
        // Words declared free and harmless (`echo`'s text) are skipped.
        if schema.mode == Mode::Text {
            continue;
        }
        for stranger in NOT_LITERAL {
            let command = schema.command;
            let variants = match schema.mode {
                Mode::Program => vec![format!("{command} {stranger} x")],
                Mode::Find => vec![
                    format!("{command} {stranger}"),
                    format!("{command} . {stranger}"),
                    format!("{command} . -name x {stranger}"),
                ],
                _ => vec![
                    format!("{command} {stranger} x"),
                    format!("{command} x {stranger}"),
                ],
            };
            for variant in variants {
                tried += 1;
                for sandboxed in [true, false] {
                    if toy.run_with(&set, &variant, sandboxed).action == Action::Allow {
                        allowed.push(variant.clone());
                    }
                }
            }
        }
    }
    assert!(tried > 1000, "only {tried} commands generated");
    allowed.dedup();
    assert!(
        allowed.is_empty(),
        "allowed with a word no one knows: {allowed:#?}"
    );
}
