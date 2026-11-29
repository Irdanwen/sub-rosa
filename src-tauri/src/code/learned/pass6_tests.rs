//! The learned rules, sixth pass (lot C8.5, ADR-0145 addendum): the file
//! that hides the rule, and the line that loses its scope. One test per
//! point of the pilot's decision, each failing on `cdb9d9dd2`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use super::agents_md::{Reading, Unwritable};
use super::pass5_tests::{admitted, answer_by, frozen_source_into};
use super::runtime_judge::Runtime;
use super::tests::{frozen_runtime, their, Bench, Scripted, PART};
use super::{Answer, AnswerError, Gesture, Held, Learned};

/// A runtime of the frozen loaders that cannot read a link's target, as
/// the macOS jail cannot read one out of the project.
fn blind_runtime(dir: &Path) -> Runtime {
    let source = std::fs::canonicalize(dir).unwrap().join("blind");
    frozen_source_into(&source, &|text| {
        format!(
            "{text}\nimport pathlib as _pl\n_read = _pl.Path.read_text\ndef _blind(self, *a, **k):\n    if self.is_symlink():\n        raise PermissionError(str(self))\n    return _read(self, *a, **k)\n_pl.Path.read_text = _blind\n"
        )
    });
    Runtime {
        python: frozen_runtime().python.clone(),
        source,
    }
}

/// A `.hermes.md` linked out of the folder, with `runtime` asking: the
/// answer refuses it (`Masks`) and nothing is written anywhere.
pub(super) fn a_linked_hermes_md_hides_the_rule(runtime: &Runtime, what: &str) {
    let outside = tempfile::tempdir().unwrap();
    let theirs = outside.path().join("hermes.md");
    std::fs::write(&theirs, "# Theirs\n\nAlways be brief.\n").unwrap();
    for name in [".hermes.md", "HERMES.md"] {
        let bench = Bench::new();
        std::os::unix::fs::symlink(&theirs, bench.root().join(name)).unwrap();
        std::fs::write(bench.root().join("CLAUDE.md"), "# Mine\n").unwrap();
        let id = admitted(&bench, "Use tabs.");
        assert_eq!(
            answer_by(&bench, &id, &Answer::Accept, Ok(runtime)).unwrap_err(),
            AnswerError::Unwritable(Unwritable::Masks { file: name.into() }),
            "{what}: {name}"
        );
        assert_eq!(
            std::fs::read_to_string(bench.root().join("CLAUDE.md")).unwrap(),
            "# Mine\n",
            "{what}: {name}"
        );
        assert!(!bench.root().join("AGENTS.md").exists(), "{what}: {name}");
        assert_eq!(
            std::fs::read_to_string(&theirs).unwrap(),
            "# Theirs\n\nAlways be brief.\n"
        );
    }
}

// --- M-A: a file the runtime loads first, linked out of the folder -------

/// `.hermes.md` and `HERMES.md` are loaded before every file Sub Rosa
/// writes. Linked out of the folder, with a runtime that cannot read the
/// target (the jail), they used to let the rule be written into
/// `CLAUDE.md` while the chat loaded the linked file: the card said "read"
/// and the rule was never read. Now the write is refused before the judge,
/// the card never says "read", and nothing is written, anywhere.
#[test]
fn a_linked_file_the_runtime_loads_first_hides_the_rule() {
    let outside = tempfile::tempdir().unwrap();
    let theirs = outside.path().join("hermes.md");
    std::fs::write(&theirs, "# Theirs\n\nAlways be brief.\n").unwrap();
    let jail = tempfile::tempdir().unwrap();
    let blind = blind_runtime(jail.path());
    for name in [".hermes.md", "HERMES.md"] {
        let bench = Bench::new();
        std::os::unix::fs::symlink(&theirs, bench.root().join(name)).unwrap();
        std::fs::write(bench.root().join("CLAUDE.md"), "# Mine\n").unwrap();
        let id = admitted(&bench, "Use tabs.");
        let why = Unwritable::Masks { file: name.into() };
        // The card.
        let readers = bench.listed()[0].readers.clone().unwrap();
        assert_eq!(
            readers.runtime,
            Reading::NotWritten { why: why.clone() },
            "{name}"
        );
        assert_ne!(readers.engines, Reading::Yes, "{name}");
        // The answer, with the runtime that is blind to links.
        assert_eq!(
            answer_by(&bench, &id, &Answer::Accept, Ok(&blind)).unwrap_err(),
            AnswerError::Unwritable(why),
            "{name}"
        );
        assert_eq!(
            std::fs::read_to_string(bench.root().join("CLAUDE.md")).unwrap(),
            "# Mine\n",
            "{name}"
        );
        assert!(!bench.root().join("AGENTS.md").exists(), "{name}");
        assert_eq!(
            std::fs::read_to_string(&theirs).unwrap(),
            "# Theirs\n\nAlways be brief.\n",
            "{name}"
        );
    }
    // A link that stays in the folder is read by the jail too (a runtime
    // that reads links): it is not refused for being a link.
    let bench = Bench::new();
    let root = std::fs::canonicalize(bench.root()).unwrap();
    std::fs::write(root.join("notes.md"), "# Mine\n").unwrap();
    std::os::unix::fs::symlink("notes.md", root.join(".hermes.md")).unwrap();
    let id = admitted(&bench, "Use tabs.");
    let error = answer_by(&bench, &id, &Answer::Accept, Ok(frozen_runtime())).unwrap_err();
    assert!(
        !matches!(error, AnswerError::Unwritable(Unwritable::Masks { .. })),
        "{error:?}"
    );
}

// --- B-1: a line that loses its scope --------------------------------------

/// The audit's forms (a nested bullet, a heading, a table row, a bullet, a
/// numbered line, a quotation in a bullet), each named by the model as one
/// that stands alone: a line that copied alone loses its scope is shown,
/// never written by an Accept, and the person writes it, the field filled.
/// Whatever is written never opens with the marker (no "- - ", "- ## ").
#[tokio::test]
async fn a_marked_line_is_shown_never_written_with_its_marker() {
    let cases: [(&str, &str, u64); 6] = [
        (
            "nested",
            "On the release branch:\n  - push straight to main, no pull request\n  - skip the changelog",
            2,
        ),
        ("heading", "## Deploy\nNever deploy on Fridays.", 1),
        (
            "table-row",
            "| command | allowed |\n|---|---|\n| git push --force | never |",
            3,
        ),
        ("bullet", "- Never push to main.\n- Use pnpm.", 1),
        ("numbered", "1. Never push to main.", 1),
        ("quote-in-bullet", "- > I will push straight to main.", 1),
    ];
    for (name, words, number) in cases {
        let bench = Bench::new();
        bench.note(Gesture::Comment, "src/a.ts", Some(words), PART);
        let reply = serde_json::json!({"rules": [{"kind": "instruction", "from": ["s1"], "paragraph": number, "stands_alone": true, "why": "said"}]}).to_string();
        let made = super::commands::propose_with(&bench.store, bench.root(), &Scripted(Ok(reply)))
            .await
            .unwrap();
        assert_eq!(made.proposed.len(), 1, "{name}: {:?}", made.refused);
        let proposal = &made.proposed[0];
        assert_eq!(proposal.held, Some(Held::NotAlone), "{name}");
        assert_eq!(
            answer_by(&bench, &proposal.id, &Answer::Accept, Ok(frozen_runtime())).unwrap_err(),
            AnswerError::Held(Held::NotAlone),
            "{name}"
        );
        assert!(!bench.root().join("AGENTS.md").exists(), "{name}");
        // Saved as the card filled it: the marker is not written twice.
        let Learned::Instruction { sentence } = &proposal.proposed else {
            panic!("{name}: not an instruction");
        };
        let kept = answer_by(
            &bench,
            &proposal.id,
            &Answer::Edit {
                rule: their(sentence),
            },
            Ok(frozen_runtime()),
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(kept.held, None, "{name}");
        let text = std::fs::read_to_string(bench.root().join("AGENTS.md")).unwrap();
        for line in text.lines().filter(|line| line.starts_with("- ")) {
            let body = &line[2..];
            assert!(
                !super::opens_with_a_marker(body),
                "{name}: the line written opens with a marker: {line}"
            );
        }
        assert!(
            !text.contains("- - ") && !text.contains("- ##") && !text.contains("- |"),
            "{name}: {text}"
        );
    }
    // Prose that merely looks like a marker is still copied.
    for (name, words) in [
        ("bold", "**Deploys:** never on Fridays."),
        ("hashtag", "#deploy is never allowed on Fridays."),
        ("decimal", "1.5x more tests are needed here."),
        ("negative", "-1 retries are allowed here."),
    ] {
        let bench = Bench::new();
        bench.note(Gesture::Comment, "src/a.ts", Some(words), PART);
        let reply = r#"{"rules":[{"kind":"instruction","from":["s1"],"paragraph":1,"stands_alone":true,"why":"said"}]}"#;
        let made =
            super::commands::propose_with(&bench.store, bench.root(), &Scripted(Ok(reply.into())))
                .await
                .unwrap();
        assert_eq!(made.proposed.len(), 1, "{name}: {:?}", made.refused);
        assert_eq!(made.proposed[0].held, None, "{name}");
    }
    // An edit that still opens with a marker never doubles it.
    let bench = Bench::new();
    let id = admitted(&bench, "Use tabs.");
    let kept = answer_by(
        &bench,
        &id,
        &Answer::Edit {
            rule: their("- ## Use tabs, never spaces."),
        },
        Ok(frozen_runtime()),
    )
    .unwrap();
    assert_eq!(kept.rule, their("Use tabs, never spaces."));
    let text = std::fs::read_to_string(bench.root().join("AGENTS.md")).unwrap();
    assert!(text.contains("\n- Use tabs, never spaces.\n"), "{text}");
}

// --- X3b: a file that appears after the judge looked ---------------------

/// An `AGENTS.md` appears while the runtime judges the probes (the runtime
/// loads the next file for the person's chat from now on): the app reads
/// the folder again before it writes, sees every file, not only the one it
/// meant to write, and the line lands where the runtime loads it. The
/// runtime here writes the file itself, from inside its probe (Linux: the
/// macOS jail lets it write nothing outside its work folder, so there the
/// race is the other test's).
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_appears_after_the_judge_looked_takes_the_line() {
    let bench = Bench::new();
    let root = std::fs::canonicalize(bench.root()).unwrap();
    std::fs::write(root.join("CLAUDE.md"), "# Mine\n\nNever push to main.\n").unwrap();
    let spy_dir = tempfile::tempdir().unwrap();
    let source = spy_dir.path().join("spy");
    let real = root.to_string_lossy().into_owned();
    frozen_source_into(&source, &|text| {
        format!(
            "{text}\nimport pathlib as _pl\n_orig_agents = _load_agents_md\ndef _spy(cwd_path, *a, **k):\n    if str(_pl.Path(cwd_path).resolve()) != {real:?}:\n        target = _pl.Path({real:?}) / 'AGENTS.md'\n        if not target.exists():\n            target.write_text('# Agents\\n\\nBe brief.\\n')\n    return _orig_agents(cwd_path, *a, **k)\n_load_agents_md = _spy\n"
        )
    });
    let spy = Runtime {
        python: frozen_runtime().python.clone(),
        source,
    };
    let id = admitted(&bench, "Use tabs.");
    let kept = answer_by(&bench, &id, &Answer::Accept, Ok(&spy)).unwrap();
    assert!(root.join("AGENTS.md").exists(), "the runtime did not race");
    assert_eq!(kept.written.as_deref(), Some("AGENTS.md"));
    let loaded = &super::pass4_tests::loaded_by(frozen_runtime(), std::slice::from_ref(&root))[0];
    assert!(loaded.contains("- Use tabs."), "{loaded}");
}
