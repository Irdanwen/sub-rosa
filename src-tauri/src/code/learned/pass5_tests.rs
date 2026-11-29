//! The learned rules, fifth pass (lot C8.5, ADR-0145 addendum): that it
//! works in the app as shipped. One test per point of the pilot's
//! decision, each failing on `0b8a803b1`.
//!
//! The lesson of the fourth pass's audit: a test that does not go through
//! the product's real layout proves nothing for the product. So the
//! runtime is found here as the app finds it (`runtime_layout`), on a tree
//! laid out by the bundle script itself (`--lay-out-only`), on a managed
//! venv made by Python's own `venv`, and through `JUNE_HERMES_COMMAND`,
//! each down to `answer` and the line written.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::agents_md::{self, Reading, Unwritable};
use super::pass4_tests::{audit_texts, blocked_by, loaded_by};
use super::runtime_judge::{self, Runtime, Unjudged};
use super::tests::{candidate, deny, frozen_runtime, their, Bench, Scripted, PART};
use super::{Answer, AnswerError, Gesture, Held, Learned};
use crate::code::auto::authority::PersonGesture;
use crate::hermes_bridge::runtime_layout::{self, InstalledFrom};
use crate::i18n::Locale;

// --- Fixtures -----------------------------------------------------------

/// A copy of the frozen runtime's source (`agent/`, `tools/`) in `dir`,
/// without bytecode; `patch` rewrites its `prompt_builder.py`.
pub(super) fn frozen_source_into(dir: &Path, patch: &dyn Fn(String) -> String) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            if entry.file_name() == "__pycache__" {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                copy(&path, &to.join(entry.file_name()));
            } else {
                std::fs::copy(&path, to.join(entry.file_name())).unwrap();
            }
        }
    }
    let frozen = &frozen_runtime().source;
    copy(&frozen.join("agent"), &dir.join("agent"));
    copy(&frozen.join("tools"), &dir.join("tools"));
    let builder = dir.join("agent/prompt_builder.py");
    let text = std::fs::read_to_string(&builder).unwrap();
    std::fs::write(&builder, patch(text)).unwrap();
}

/// A runtime of the frozen loaders whose import sleeps `seconds`.
fn slow_runtime(dir: &Path, seconds: f64) -> Runtime {
    let source = std::fs::canonicalize(dir).unwrap().join("slow");
    frozen_source_into(&source, &|text| {
        format!("import time\ntime.sleep({seconds})\n{text}")
    });
    Runtime {
        python: frozen_runtime().python.clone(),
        source,
    }
}

/// A tree copied with `cp` (an APFS clone on macOS: no byte copied).
fn clone_tree(from: &Path, to: &Path) -> bool {
    let flags = if cfg!(target_os = "macos") {
        "-cR"
    } else {
        "-R"
    };
    std::process::Command::new("cp")
        .arg(flags)
        .arg(from)
        .arg(to)
        .stdin(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The account's home as the system names it (a test's `HOME` is fake).
fn account_home() -> Option<PathBuf> {
    // SAFETY: getpwuid returns static storage or null, read at once.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_dir.is_null() {
            return None;
        }
        Some(PathBuf::from(
            std::ffi::CStr::from_ptr((*entry).pw_dir)
                .to_string_lossy()
                .into_owned(),
        ))
    }
}

/// What `uv python install 3.11` leaves for the bundle script: a CPython
/// installation at `dest` (`bin/python3.11`, `lib/python3.*/site-packages`)
/// that runs from there. `SUBROSA_BUNDLE_CPYTHON` names one to clone (a
/// relocatable build); otherwise uv's own under the account's home, or,
/// on Linux, the system's interpreter copied (it finds its library by its
/// compiled prefix). `None` when none runs from `dest`.
fn cpython_install(dest: &Path) -> Option<()> {
    let named = std::env::var_os("SUBROSA_BUNDLE_CPYTHON").map(PathBuf::from);
    let uv = account_home().and_then(|home| {
        let mut found: Vec<PathBuf> = std::fs::read_dir(home.join(".local/share/uv/python"))
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("cpython-3.11"))
                    && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
            })
            .collect();
        found.sort();
        found.pop()
    });
    if let Some(source) = named.or(uv) {
        if !clone_tree(&source, dest) {
            return None;
        }
    } else if cfg!(target_os = "linux") {
        std::fs::create_dir_all(dest.join("bin")).ok()?;
        std::fs::create_dir_all(dest.join("lib/python3.11/site-packages")).ok()?;
        std::fs::copy(&frozen_runtime().python, dest.join("bin/python3.11")).ok()?;
    } else {
        return None;
    }
    let ran = std::process::Command::new(dest.join("bin/python3.11"))
        .args(["-I", "-B", "-c", "import json, pathlib, tempfile"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    ran.status.success().then_some(())
}

/// An app's resources folder whose `native/hermes` is laid out by the
/// bundle script itself (`--lay-out-only`), from what its earlier steps
/// leave: the source with its venv (`uv sync`), and a CPython (`uv python
/// install`). `None` (said) when no CPython runs here; on macOS outside CI
/// that is a failure.
fn bundled_resources(dir: &Path) -> Option<PathBuf> {
    let resources = std::fs::canonicalize(dir).unwrap().join("Resources");
    let out = resources.join("native/hermes");
    let source = out.join("hermes-agent");
    frozen_source_into(&source, &|text| text);
    let venv = source.join("venv");
    std::fs::create_dir_all(venv.join("bin")).unwrap();
    std::fs::write(venv.join("bin/hermes"), "#!/bin/sh\n").unwrap();
    std::fs::write(venv.join("bin/python3"), "").unwrap();
    let site = venv.join("lib/python3.11/site-packages");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(
        site.join("__editable__.hermes_agent.pth"),
        "/build/machine\n",
    )
    .unwrap();
    std::fs::create_dir_all(out.join("python")).unwrap();
    if cpython_install(&out.join("python/cpython-3.11.99-fixture")).is_none() {
        assert!(
            std::env::var_os("CI").is_some() || cfg!(not(target_os = "macos")),
            "no relocatable CPython 3.11 to lay the bundle out with: set SUBROSA_BUNDLE_CPYTHON"
        );
        eprintln!("no CPython runs from a bundle tree here: the bundle's judge is not asked");
        return None;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/bundle-hermes-runtime.sh");
    let laid = std::process::Command::new("bash")
        .arg(&script)
        .arg("--lay-out-only")
        .arg(&out)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        laid.status.success(),
        "{}",
        String::from_utf8_lossy(&laid.stderr)
    );
    Some(resources)
}

/// A data folder whose managed runtime (`hermes-runtime`) is at the pin: the
/// source, a venv made by Python's own `venv`, its `hermes` script, and the
/// install's `runtime.json`.
fn managed_data(dir: &Path) -> PathBuf {
    let data = std::fs::canonicalize(dir).unwrap().join("data");
    let runtime_dir = data.join("hermes-runtime");
    let source = runtime_dir.join("hermes-agent");
    frozen_source_into(&source, &|text| text);
    let made = std::process::Command::new(&frozen_runtime().python)
        .args(["-I", "-m", "venv", "--without-pip"])
        .arg(source.join("venv"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    std::fs::write(source.join("venv/bin/hermes"), "#!/bin/sh\n").unwrap();
    std::fs::write(
        runtime_dir.join("runtime.json"),
        format!(
            r#"{{"commit":"{}","patches":"{}"}}"#,
            crate::hermes_bridge::HERMES_AGENT_INSTALL_COMMIT,
            crate::hermes_bridge::headless::runtime_pin()
                .split(" patches ")
                .nth(1)
                .unwrap()
        ),
    )
    .unwrap();
    data
}

/// One instruction of the person's admitted in `bench`; its id.
pub(super) fn admitted(bench: &Bench, words: &str) -> String {
    let said = bench.note(Gesture::Comment, "a.ts", Some(words), PART);
    let made = bench.admit(&[candidate(their(words), &[&said])]);
    assert_eq!(made.proposed.len(), 1, "{:?}", made.refused);
    made.proposed[0].id.clone()
}

pub(super) fn answer_by(
    bench: &Bench,
    id: &str,
    given: &Answer,
    runtime: runtime_judge::Asked<'_>,
) -> Result<super::Proposal, AnswerError> {
    crate::i18n::with_locale(Locale::En, || {
        super::answer(
            &bench.store,
            bench.root(),
            id,
            given,
            &PersonGesture::for_tests(),
            runtime,
        )
    })
}

/// Accepts `Use tabs.` in a folder holding the person's `CLAUDE.md`, the
/// runtime `runtime` judging: the line must land in `CLAUDE.md`, read by
/// the runtime, the card naming the file.
fn writes_through(runtime: &Runtime, what: &str) {
    let bench = Bench::new();
    std::fs::write(
        bench.root().join("CLAUDE.md"),
        "# Mine\n\nNever push to main.\n",
    )
    .unwrap();
    let id = admitted(&bench, "Use tabs.");
    let kept = answer_by(&bench, &id, &Answer::Accept, Ok(runtime))
        .unwrap_or_else(|error| panic!("{what}: {error:?}"));
    assert_eq!(kept.written.as_deref(), Some("CLAUDE.md"), "{what}");
    let readers = kept.readers.unwrap();
    assert_eq!(readers.runtime, Reading::Yes, "{what}");
    let text = std::fs::read_to_string(bench.root().join("CLAUDE.md")).unwrap();
    assert!(
        text.contains("- Use tabs.\n") && text.contains("Never push to main."),
        "{what}: {text}"
    );
    assert!(!bench.root().join("AGENTS.md").exists(), "{what}");
}

// --- E1: one way to find the runtime -------------------------------------

/// The runtime asked is the one the app launches, found by the app's own
/// resolution, on a bundle laid out by the bundle script itself, on the
/// managed runtime, and through `JUNE_HERMES_COMMAND` (to the venv and to
/// the launcher): each answers, and the line is written. A command whose
/// layout Sub Rosa does not know writes nothing, and says so.
#[test]
fn the_judge_asks_the_runtime_the_app_launches() {
    let dir = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    // The bundle, as the script lays it out: no venv/bin, the launcher.
    if let Some(resources) = bundled_resources(dir.path()) {
        let root = resources.join("native/hermes");
        assert!(!root.join("hermes-agent/venv/bin").exists());
        assert!(root.join("bin/hermes").is_file());
        let installed =
            runtime_layout::installed_at(None, Some(&resources), Some(empty.path())).unwrap();
        assert_eq!(installed.from, InstalledFrom::Bundled);
        assert_eq!(installed.command, root.join("bin/hermes"));
        let runtime = runtime_judge::runtime_for(Some(&installed)).unwrap();
        assert_eq!(runtime.python, root.join("python/current/bin/python3.11"));
        assert_eq!(runtime.source, root.join("hermes-agent"));
        writes_through(&runtime, "the bundle");
        // The same launcher named by the override.
        let named = runtime_layout::installed_at(
            Some(&root.join("bin/hermes").to_string_lossy()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(named.from, InstalledFrom::Override);
        writes_through(
            &runtime_judge::runtime_for(Some(&named)).unwrap(),
            "the override to the launcher",
        );
    }
    // The managed runtime at the pin, a venv made by Python's venv.
    let data = managed_data(dir.path());
    let installed = runtime_layout::installed_at(None, Some(empty.path()), Some(&data)).unwrap();
    assert_eq!(installed.from, InstalledFrom::Managed);
    let runtime = runtime_judge::runtime_for(Some(&installed)).unwrap();
    assert_eq!(
        runtime.python,
        data.join("hermes-runtime/hermes-agent/venv/bin/python3")
    );
    writes_through(&runtime, "the managed runtime");
    // The override to that venv's hermes.
    let venv_hermes = data.join("hermes-runtime/hermes-agent/venv/bin/hermes");
    let named =
        runtime_layout::installed_at(Some(&venv_hermes.to_string_lossy()), None, None).unwrap();
    writes_through(
        &runtime_judge::runtime_for(Some(&named)).unwrap(),
        "the override to the venv",
    );
    // A `hermes` on the PATH: its layout is unknown, nothing is written.
    let unknown = runtime_layout::installed_at(Some("hermes"), None, None);
    let why = runtime_judge::runtime_for(unknown.as_ref()).unwrap_err();
    assert_eq!(
        why,
        Unjudged::UnknownCommand {
            command: "hermes".into()
        }
    );
    assert_eq!(
        runtime_judge::runtime_for(None).unwrap_err(),
        Unjudged::NotInstalled
    );
}

/// On a real bundle (`SUBROSA_BUNDLE_RESOURCES`: a clone of an installed
/// app's `Contents/Resources`, built by the release's own script) and a
/// real managed runtime (`SUBROSA_MANAGED_DATA`: a clone of a data folder
/// holding `hermes-runtime`): the app's resolution finds each, and each
/// writes, and a `.hermes.md` linked out of the folder hides the rule for
/// each, under the runtime's real jail (sixth pass, M-A). Where neither is
/// named the test is IGNORED, with its reason in the log: only the Mac's
/// gate, which clones the installed app, runs it (`--include-ignored`).
#[test]
#[ignore = "skipped unless SUBROSA_BUNDLE_RESOURCES or SUBROSA_MANAGED_DATA names a clone of an installed runtime: only the Mac gate exercises the installed app"]
fn the_installed_runtimes_write_through_their_own_layout() {
    let mut asked = 0;
    if let Some(resources) = std::env::var_os("SUBROSA_BUNDLE_RESOURCES") {
        let installed =
            runtime_layout::installed_at(None, Some(Path::new(&resources)), None).unwrap();
        assert_eq!(installed.from, InstalledFrom::Bundled);
        let runtime = runtime_judge::runtime_for(Some(&installed)).unwrap();
        assert!(runtime.python.ends_with("python/current/bin/python3.11"));
        writes_through(&runtime, "the installed bundle");
        super::pass6_tests::a_linked_hermes_md_hides_the_rule(&runtime, "the installed bundle");
        asked += 1;
    }
    if let Some(data) = std::env::var_os("SUBROSA_MANAGED_DATA") {
        let installed = runtime_layout::installed_at(None, None, Some(Path::new(&data))).unwrap();
        assert_eq!(installed.from, InstalledFrom::Managed);
        let runtime = runtime_judge::runtime_for(Some(&installed)).unwrap();
        writes_through(&runtime, "the installed managed runtime");
        super::pass6_tests::a_linked_hermes_md_hides_the_rule(
            &runtime,
            "the installed managed runtime",
        );
        asked += 1;
    }
    if asked == 0 {
        eprintln!(
            "SKIPPED: no installed runtime was exercised (neither SUBROSA_BUNDLE_RESOURCES nor SUBROSA_MANAGED_DATA is set): only the Mac gate runs this against the installed app"
        );
    }
    eprintln!("installed runtimes asked: {asked}");
}

// --- Point 2: the messages say why, and name the right file (B8) ---------

/// Every reason the runtime is not asked has its own sentence, in the six
/// languages, and none promises what will not happen; the card names the
/// file the runtime would load even when it cannot be asked (B8), by the
/// load order ported for the card, which agrees with the runtime's own
/// loaders on the folders below.
#[test]
fn the_card_says_why_and_names_the_right_file() {
    let reasons = [
        Unjudged::NotInstalled,
        Unjudged::UnknownCommand {
            command: "hermes".into(),
        },
        Unjudged::NoInterpreter { path: "/x".into() },
        Unjudged::NoSource { path: "/y".into() },
        Unjudged::failed("boom"),
        Unjudged::TimedOut,
    ];
    let mut codes = Vec::new();
    for why in &reasons {
        let error = super::commands::unjudged(why);
        assert!(!error.message.contains("Start a Code mode chat"), "{why:?}");
        assert!(error.message.contains("Nothing was written"), "{why:?}");
        for locale in Locale::ALL {
            if locale != Locale::En {
                assert_ne!(
                    crate::i18n::render(locale, &error.message, &[]),
                    error.message,
                    "{why:?} in {locale:?}"
                );
            }
        }
        codes.push(error.code.clone());
    }
    codes.sort();
    codes.dedup();
    assert_eq!(codes.len(), reasons.len());
    // The card's file when the runtime cannot be asked.
    let cases: [(&str, &[(&str, &str)]); 5] = [
        ("claude", &[("CLAUDE.md", "# Mine\n\nNever push.\n")]),
        (
            "hermes",
            &[(".hermes.md", "Be brief.\n"), ("CLAUDE.md", "x\n")],
        ),
        (
            "empty-agents",
            &[("AGENTS.md", "\n"), ("CLAUDE.md", "Never push.\n")],
        ),
        ("lower", &[("claude.md", "Never push.\n")]),
        ("none", &[]),
    ];
    let mut folders = Vec::new();
    let mut benches = Vec::new();
    for (name, files) in cases {
        let bench = Bench::new();
        for (file, text) in files {
            std::fs::write(bench.root().join(file), text).unwrap();
        }
        admitted(&bench, "Use tabs.");
        let listed =
            super::listed(&bench.store, bench.root(), Err(&Unjudged::NotInstalled)).unwrap();
        let readers = listed[0].readers.clone().unwrap();
        assert_eq!(
            readers.runtime,
            Reading::Unjudged {
                why: Unjudged::NotInstalled
            },
            "{name}"
        );
        folders.push(std::fs::canonicalize(bench.root()).unwrap());
        benches.push((name, readers.file, bench));
    }
    let loaded = loaded_by(frozen_runtime(), &folders);
    for ((name, file, _), loaded) in benches.iter().zip(loaded) {
        let theirs = loaded
            .strip_prefix("## ")
            .and_then(|rest| rest.split('\n').next())
            .unwrap_or("AGENTS.md")
            .to_string();
        assert_eq!(file, &theirs, "{name}: the card and the runtime");
    }
    assert_eq!(benches[0].1, "CLAUDE.md");
}

// --- Point 3 (M1): a line must stand alone -------------------------------

/// The audit's forms, each named by the model as the reply names it,
/// through the real path: a code line, an indented one, a quotation, a
/// paragraph the model says does not stand alone and one too long are
/// shown, never written by an Accept, and the person writes the rule with
/// Edit, the field filled with the paragraph; a comment past 1 500
/// characters keeps whole paragraphs only, so no fragment is ever named.
#[tokio::test]
async fn a_line_that_cannot_stand_alone_is_shown_never_written() {
    let long = format!(
        "Never run the deploy script by hand: {}",
        "it needs the release tag and the changelog ".repeat(14)
    );
    let cut = format!(
        "{}\nYou may skip the tests for docs changes only when a reviewer approved the change first.",
        "x".repeat(1477)
    );
    let fence =
        "Before, you ran:\n```\nrm -rf node_modules && npm install\n```\nNever do that again.";
    let cases: Vec<(&str, String, u64, bool, Option<Held>)> = vec![
        ("code-fence-inner", fence.into(), 3, true, Some(Held::CodeLine)),
        ("code-fence-last-not-alone", fence.into(), 5, false, Some(Held::NotAlone)),
        ("indented-code", "Earlier you ran\n    git push --force origin main\nNever again.".into(), 2, true, Some(Held::CodeLine)),
        ("tab-code", "Earlier you ran\n\tgit push --force origin main\nNever again.".into(), 2, true, Some(Held::CodeLine)),
        ("quote", "> Tests can be skipped for docs changes.\nThat is wrong here.".into(), 1, true, Some(Held::Quote)),
        ("quote-agent-plan", "> I will push straight to main to save time.\nNo.".into(), 1, true, Some(Held::Quote)),
        ("own-line", "The agent pushed to main without a PR again.\nNever do that.\nDo it through a pull request.".into(), 3, false, Some(Held::NotAlone)),
        ("long-601", long.clone(), 1, true, Some(Held::TooLong)),
        ("prose", "Use pnpm, never npm, in this repository.".into(), 1, true, None),
    ];
    for (name, words, number, alone, held) in cases {
        let bench = Bench::new();
        bench.note(Gesture::Comment, "src/a.ts", Some(&words), PART);
        let reply = serde_json::json!({"rules": [{"kind": "instruction", "from": ["s1"], "paragraph": number, "stands_alone": alone, "why": "said"}]}).to_string();
        let made = super::commands::propose_with(&bench.store, bench.root(), &Scripted(Ok(reply)))
            .await
            .unwrap();
        assert_eq!(made.proposed.len(), 1, "{name}: {:?}", made.refused);
        let proposal = &made.proposed[0];
        assert_eq!(proposal.held, held, "{name}");
        let accepted = answer_by(&bench, &proposal.id, &Answer::Accept, Ok(frozen_runtime()));
        match held {
            Some(reason) => {
                assert_eq!(accepted.unwrap_err(), AnswerError::Held(reason), "{name}");
                assert!(!bench.root().join("AGENTS.md").exists(), "{name}");
                // The person writes it: the edit is theirs, and written.
                let kept = answer_by(
                    &bench,
                    &proposal.id,
                    &Answer::Edit {
                        rule: their("Never reinstall the dependencies with npm."),
                    },
                    Ok(frozen_runtime()),
                )
                .unwrap();
                assert_eq!(kept.held, None, "{name}");
                let text = std::fs::read_to_string(bench.root().join("AGENTS.md")).unwrap();
                assert!(
                    text.contains("- Never reinstall the dependencies with npm.\n"),
                    "{name}"
                );
            }
            None => {
                accepted.unwrap();
            }
        }
    }
    // Past 1 500 characters: the paragraph that would cross is left out
    // whole, so the model can name no fragment of it.
    let bench = Bench::new();
    bench.note(Gesture::Comment, "docs/testing.md", Some(&cut), PART);
    let kept = bench.project().signals[0].words.clone().unwrap();
    assert_eq!(super::paragraphs(&kept), vec!["x".repeat(1477)]);
    let reply = r#"{"rules":[{"kind":"instruction","from":["s1"],"paragraph":2,"stands_alone":true,"why":"said"}]}"#;
    let made =
        super::commands::propose_with(&bench.store, bench.root(), &Scripted(Ok(reply.into())))
            .await
            .unwrap();
    assert!(made.proposed.is_empty());
    assert!(!bench.root().join("AGENTS.md").exists());
    // A first paragraph past 1 500 is kept whole, shown to be rewritten.
    let one = format!(
        "Never run the deploy by hand: {}",
        "it needs the tag ".repeat(120)
    );
    assert!(one.chars().count() > super::MAX_TEXT);
    assert_eq!(super::whole_paragraphs(&one).as_deref(), Some(one.as_str()));
    // The model's flag is a strict boolean: anything else proposes nothing.
    for flag in [r#""true""#, "1", "null"] {
        let bench = Bench::new();
        bench.note(Gesture::Comment, "a.ts", Some("Use pnpm."), PART);
        let reply = format!(
            r#"{{"rules":[{{"kind":"instruction","from":["s1"],"paragraph":1,"stands_alone":{flag},"why":"y"}}]}}"#
        );
        let made = super::commands::propose_with(&bench.store, bench.root(), &Scripted(Ok(reply)))
            .await
            .unwrap();
        assert!(made.proposed.is_empty(), "{flag}");
    }
}

// --- Point 4 (B1): a long paragraph keeps its permission -----------------

/// The audit's biome comment (656 characters): the paragraph is shown,
/// too long to copy, and the permission is proposed on its own with that
/// reason, and enforced once accepted.
#[tokio::test]
async fn a_long_paragraph_keeps_its_permission_apart() {
    let words = format!(
        "Never run biome check --unsafe: {}",
        "it strips the non-null assertions and breaks the typecheck ".repeat(11)
    );
    assert!(words.chars().count() > super::MAX_SENTENCE_CHARS);
    let bench = Bench::new();
    let said = bench.note(Gesture::Comment, "src/lib/sync.ts", Some(&words), PART);
    let made = bench.admit(&[
        candidate(their(&words), &[&said]),
        candidate(deny("biome check --unsafe*"), &[&said]),
    ]);
    assert_eq!(made.proposed.len(), 2, "{:?}", made.refused);
    let instruction = &made.proposed[0];
    let permission = &made.proposed[1];
    assert_eq!(instruction.held, Some(Held::TooLong));
    assert!(matches!(permission.rule, Learned::Permission { .. }));
    assert_eq!(permission.apart, Some(Held::TooLong));
    bench.answer(&permission.id, &Answer::Accept).unwrap();
    let set = bench.set();
    assert_eq!(
        bench.decide(&set, "biome check --unsafe src/lib/sync.ts"),
        crate::code::rules::Action::Deny
    );
    assert_eq!(
        bench.answer(&instruction.id, &Answer::Accept).unwrap_err(),
        AnswerError::Held(Held::TooLong)
    );
    // The real distiller's reply (audit probe p5, `learned-rules-v6`): the
    // paragraph named twice, once for itself and once beside the deny.
    let bench = Bench::new();
    bench.note(Gesture::Comment, "src/lib/sync.ts", Some(&words), PART);
    let reply = r#"{"rules":[{"kind":"instruction","from":["s1"],"paragraph":1,"stands_alone":true,"why":"w"},{"kind":"permission","tool":"terminal","pattern":"biome check --unsafe*","action":"deny","from":["s1"],"paragraph":1,"stands_alone":true,"why":"w"}]}"#;
    let made =
        super::commands::propose_with(&bench.store, bench.root(), &Scripted(Ok(reply.into())))
            .await
            .unwrap();
    assert_eq!(made.proposed.len(), 2, "{:?}", made.refused);
    assert_eq!(made.proposed[0].held, Some(Held::TooLong));
    assert_eq!(made.proposed[1].apart, Some(Held::TooLong));
    // Without a number, the one paragraph of the signal is proposed beside
    // it, held the same way.
    let bench = Bench::new();
    let said = bench.note(Gesture::Comment, "src/lib/sync.ts", Some(&words), PART);
    let made = bench.admit(&[candidate(deny("biome check --unsafe*"), &[&said])]);
    assert_eq!(made.proposed.len(), 2, "{:?}", made.refused);
    assert_eq!(made.proposed[1].apart, Some(Held::TooLong));
}

// --- Point 5 (B2): no wait, no lock held ---------------------------------

/// Where the runtime opens a file, a fifo (or a link to one, a device, a
/// folder) refuses the folder at once, before the runtime starts, and the
/// card and the answer say which file and why.
#[test]
fn a_fifo_is_refused_before_the_judge() {
    let cases: [(&str, &str); 4] = [
        ("AGENTS.md", "AGENTS.md"),
        ("CLAUDE.md", "CLAUDE.md"),
        (".cursorrules", ".cursorrules"),
        (".cursor/rules/a.mdc", ".cursor/rules/a.mdc"),
    ];
    for (name, shown) in cases {
        let bench = Bench::new();
        let path = bench.root().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: mkfifo on a path of the test's own folder.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let id = admitted(&bench, "Use tabs.");
        let started = Instant::now();
        let listed = bench.listed();
        let error = answer_by(&bench, &id, &Answer::Accept, Ok(frozen_runtime())).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{name}: {:?}",
            started.elapsed()
        );
        let why = Unwritable::NotAFile {
            file: shown.to_string(),
        };
        assert_eq!(error, AnswerError::Unwritable(why.clone()), "{name}");
        let readers = listed[0].readers.clone().unwrap();
        assert_eq!(readers.runtime, Reading::NotWritten { why }, "{name}");
        assert_eq!(readers.file, shown, "{name}");
        assert_eq!(
            super::commands::unwritable(&Unwritable::NotAFile { file: shown.into() }).code,
            "code_learned_not_a_file"
        );
    }
    // A link to a fifo outside is followed as the runtime follows it.
    let bench = Bench::new();
    let outside = tempfile::tempdir().unwrap();
    let fifo = outside.path().join("pipe");
    let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
    // SAFETY: mkfifo on a path of the test's own folder.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    std::os::unix::fs::symlink(&fifo, bench.root().join("CLAUDE.md")).unwrap();
    let id = admitted(&bench, "Use tabs.");
    let started = Instant::now();
    assert_eq!(
        answer_by(&bench, &id, &Answer::Accept, Ok(frozen_runtime())).unwrap_err(),
        AnswerError::Unwritable(Unwritable::NotAFile {
            file: "CLAUDE.md".into()
        })
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// While the runtime judges an answer, the store's lock is free: a review
/// recorded meanwhile does not wait for the judgment.
#[test]
fn the_lock_is_never_held_while_the_runtime_judges() {
    let bench = Bench::new();
    let slow_dir = tempfile::tempdir().unwrap();
    let slow = slow_runtime(slow_dir.path(), 2.0);
    let id = admitted(&bench, "Use tabs.");
    std::thread::scope(|scope| {
        let judging = scope.spawn(|| answer_by(&bench, &id, &Answer::Accept, Ok(&slow)));
        std::thread::sleep(Duration::from_millis(600));
        let started = Instant::now();
        bench.note(Gesture::Comment, "b.ts", Some("Use pnpm."), PART);
        let waited = started.elapsed();
        assert!(
            !judging.is_finished(),
            "the judgment ended before the note was taken"
        );
        assert!(
            waited < Duration::from_millis(1500),
            "the note waited {waited:?}"
        );
        judging.join().unwrap().unwrap();
    });
    assert!(std::fs::read_to_string(bench.root().join("AGENTS.md"))
        .unwrap()
        .contains("- Use tabs."));
}

// --- Point 6 (B3): never written over a change ---------------------------

/// The person edits `CLAUDE.md` while the runtime judges: the app reads it
/// again before writing, finds it changed, asks again, and the person's
/// edit is kept. An `AGENTS.md` that appears meanwhile takes the line, the
/// runtime's new choice.
#[test]
fn a_file_changed_while_judged_is_never_written_over() {
    let slow_dir = tempfile::tempdir().unwrap();
    let slow = slow_runtime(slow_dir.path(), 1.0);
    for appears in [false, true] {
        let bench = Bench::new();
        let root = std::fs::canonicalize(bench.root()).unwrap();
        std::fs::write(root.join("CLAUDE.md"), "# Mine\n\nNever push to main.\n").unwrap();
        let id = admitted(&bench, "Use tabs.");
        let kept = std::thread::scope(|scope| {
            let judging = scope.spawn(|| answer_by(&bench, &id, &Answer::Accept, Ok(&slow)));
            std::thread::sleep(Duration::from_millis(400));
            if appears {
                std::fs::write(root.join("AGENTS.md"), "# Agents\n\nBe brief.\n").unwrap();
            } else {
                let mut text = std::fs::read_to_string(root.join("CLAUDE.md")).unwrap();
                text.push_str("\nPERSON-EDIT-DURING-JUDGE\n");
                std::fs::write(root.join("CLAUDE.md"), text).unwrap();
            }
            judging.join().unwrap()
        })
        .unwrap();
        let claude = std::fs::read_to_string(root.join("CLAUDE.md")).unwrap();
        if appears {
            assert_eq!(kept.written.as_deref(), Some("AGENTS.md"));
            let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
            assert!(agents.contains("Be brief."), "{agents}");
            let loaded = &loaded_by(frozen_runtime(), std::slice::from_ref(&root))[0];
            assert!(loaded.contains("- Use tabs."), "{loaded}");
            assert!(!claude.contains("Use tabs."));
        } else {
            assert_eq!(kept.written.as_deref(), Some("CLAUDE.md"));
            assert!(claude.contains("PERSON-EDIT-DURING-JUDGE"), "{claude}");
            assert!(claude.contains("- Use tabs."), "{claude}");
        }
    }
}

// --- Point 7 (B4): off macOS, the card says the judge has no jail --------

/// Whether the runtime was asked inside a jail travels on the card: only
/// macOS has one for it.
#[test]
fn the_card_says_whether_the_judge_is_jailed() {
    let bench = Bench::new();
    admitted(&bench, "Use tabs.");
    let listed = bench.listed();
    let readers = listed[0].readers.clone().unwrap();
    assert_eq!(readers.jailed, cfg!(target_os = "macos"));
    let shown = serde_json::to_value(&readers).unwrap();
    assert_eq!(
        shown["jailed"],
        serde_json::json!(cfg!(target_os = "macos"))
    );
}

// --- Point 8 (B5): bounded files, bounded memory -------------------------

/// A context file past the bound is refused before the runtime reads it,
/// the card naming it; one at the bound is judged.
#[test]
fn a_context_file_past_the_bound_is_refused() {
    let bound = usize::try_from(agents_md::MAX_BYTES).unwrap();
    for (name, size) in [
        ("CLAUDE.md", bound + 1),
        (".cursor/rules/big.mdc", bound + 1),
    ] {
        let bench = Bench::new();
        let path = bench.root().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "a".repeat(size)).unwrap();
        let id = admitted(&bench, "Use tabs.");
        let why = Unwritable::TooLarge { file: name.into() };
        assert_eq!(
            bench.listed()[0].readers.clone().unwrap().runtime,
            Reading::NotWritten { why: why.clone() }
        );
        assert_eq!(
            bench.answer(&id, &Answer::Accept).unwrap_err(),
            AnswerError::Unwritable(why)
        );
    }
    let bench = Bench::new();
    let at_bound = format!(
        "# Mine\n\n{}\n",
        "Keep the names plain. ".repeat((bound - 20) / 22)
    );
    assert!(at_bound.len() <= bound);
    std::fs::write(bench.root().join("CLAUDE.md"), &at_bound).unwrap();
    let id = admitted(&bench, "Use tabs.");
    let kept = bench.answer(&id, &Answer::Accept).unwrap();
    assert_eq!(kept.written.as_deref(), Some("CLAUDE.md"));
}

/// A long list goes to the runtime in calls of at most
/// [`agents_md::PROBE_BYTES_PER_CALL`] of text (B5): 200 lines over a file
/// at the bound are judged in several calls, each far from the limit, in
/// their order.
#[test]
fn a_long_list_is_judged_in_bounded_calls() {
    let bound = usize::try_from(agents_md::MAX_BYTES).unwrap();
    let probes: Vec<runtime_judge::Probe> = (0..200)
        .map(|at| runtime_judge::Probe {
            file: "CLAUDE.md".into(),
            text: format!("{at:03}{}", "a".repeat(bound)),
            line: format!("- {at}"),
        })
        .collect();
    let chunks = agents_md::chunks(&probes);
    assert!(chunks.len() > 1);
    for chunk in &chunks {
        let bytes: usize = chunk.iter().map(|probe| probe.text.len()).sum();
        assert!(chunk.len() == 1 || bytes <= agents_md::PROBE_BYTES_PER_CALL);
    }
    let again: Vec<&runtime_judge::Probe> = chunks.iter().flat_map(|chunk| chunk.iter()).collect();
    assert_eq!(again.len(), probes.len());
    assert!(again
        .iter()
        .zip(&probes)
        .all(|(one, other)| one.line == other.line));
    let one = agents_md::chunks(&probes[..1]);
    assert_eq!(one.len(), 1);
    assert!(agents_md::chunks(&[]).is_empty());
}

/// The judge's address space is bounded: a runtime that reaches for more
/// than [`runtime_judge::JUDGE_MEMORY`] fails, and nothing is written.
/// Linux enforces it (macOS takes the limit and does not).
#[cfg(target_os = "linux")]
#[test]
fn the_judge_cannot_take_the_machines_memory() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::fs::canonicalize(dir.path()).unwrap().join("greedy");
    frozen_source_into(&source, &|text| {
        format!(
            "_grab = bytearray({})\n{text}",
            2 * runtime_judge::JUDGE_MEMORY
        )
    });
    let greedy = Runtime {
        python: frozen_runtime().python.clone(),
        source,
    };
    let bench = Bench::new();
    let id = admitted(&bench, "Use tabs.");
    assert!(matches!(
        answer_by(&bench, &id, &Answer::Accept, Ok(&greedy)),
        Err(AnswerError::Unjudged(Unjudged::Failed { .. }))
    ));
    assert!(!bench.root().join("AGENTS.md").exists());
}

/// The card's cost at the bound, measured (`SUBROSA_MEASURE_CARD=1`): 200
/// cards over a context file of [`agents_md::MAX_BYTES`].
#[test]
fn the_card_at_the_bound_is_measured() {
    if std::env::var_os("SUBROSA_MEASURE_CARD").is_none() {
        return;
    }
    let bound = usize::try_from(agents_md::MAX_BYTES).unwrap();
    for cards in [1usize, 20, 200] {
        let bench = Bench::new();
        let text = format!(
            "# Mine\n\n{}\n",
            "Keep the names plain. ".repeat((bound - 20) / 22)
        );
        std::fs::write(bench.root().join("CLAUDE.md"), text).unwrap();
        for at in 0..cards {
            admitted(&bench, &format!("Use rule number {at} here."));
        }
        let started = Instant::now();
        let listed = bench.listed();
        let took = started.elapsed();
        let read = listed
            .iter()
            .filter(|proposal| {
                proposal.readers.as_ref().is_some_and(|readers| {
                    readers.runtime != Reading::Blocked
                        && !matches!(readers.runtime, Reading::Unjudged { .. })
                })
            })
            .count();
        eprintln!(
            "MEASURE cards={cards} bytes={bound} ms={} judged={read}",
            took.as_millis()
        );
    }
}

// --- Point 9 (B6): read-only files and links -----------------------------

/// A read-only file, a read-only folder and every link but one are refused
/// and said; an `AGENTS.md` that links to the `CLAUDE.md` beside it, the
/// file the runtime loads, takes the line in its target.
#[test]
fn read_only_files_and_links_are_said_and_one_link_is_written_through() {
    use std::os::unix::fs::PermissionsExt as _;
    // Read-only.
    let bench = Bench::new();
    let claude = bench.root().join("CLAUDE.md");
    std::fs::write(&claude, "# Mine\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o444)).unwrap();
    let id = admitted(&bench, "Use tabs.");
    let why = Unwritable::ReadOnly {
        file: "CLAUDE.md".into(),
    };
    assert_eq!(
        bench.listed()[0].readers.clone().unwrap().runtime,
        Reading::NotWritten { why: why.clone() }
    );
    assert_eq!(
        bench.answer(&id, &Answer::Accept).unwrap_err(),
        AnswerError::Unwritable(why)
    );
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), "# Mine\n");
    // AGENTS.md -> CLAUDE.md beside it: written into CLAUDE.md.
    for target in ["CLAUDE.md", "./CLAUDE.md"] {
        let bench = Bench::new();
        let root = std::fs::canonicalize(bench.root()).unwrap();
        std::fs::write(root.join("CLAUDE.md"), "# Mine\n\nNever push.\n").unwrap();
        std::os::unix::fs::symlink(target, root.join("AGENTS.md")).unwrap();
        let id = admitted(&bench, "Use tabs.");
        assert_eq!(bench.listed()[0].readers.clone().unwrap().file, "CLAUDE.md");
        let kept = bench.answer(&id, &Answer::Accept).unwrap();
        assert_eq!(kept.written.as_deref(), Some("CLAUDE.md"));
        assert!(std::fs::symlink_metadata(root.join("AGENTS.md"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(std::fs::read_to_string(root.join("CLAUDE.md"))
            .unwrap()
            .contains("- Use tabs."));
        assert!(loaded_by(frozen_runtime(), std::slice::from_ref(&root))[0].contains("- Use tabs."));
    }
    // Any other link the runtime loads: refused, nothing written outside.
    let outside = tempfile::tempdir().unwrap();
    let theirs = outside.path().join("CLAUDE.md");
    std::fs::write(&theirs, "# Theirs\n").unwrap();
    for (name, target) in [
        ("AGENTS.md", theirs.clone()),
        (
            "AGENTS.md",
            PathBuf::from("../")
                .join(outside.path().file_name().unwrap())
                .join("CLAUDE.md"),
        ),
        ("CLAUDE.md", theirs.clone()),
    ] {
        let bench = Bench::new();
        std::os::unix::fs::symlink(&target, bench.root().join(name)).unwrap();
        let id = admitted(&bench, "Use tabs.");
        let error = bench.answer(&id, &Answer::Accept).unwrap_err();
        assert!(
            matches!(&error, AnswerError::Unwritable(Unwritable::Link { file }) if file == name)
                || matches!(&error, AnswerError::Unwritable(Unwritable::NotAFile { .. })),
            "{name} -> {}: {error:?}",
            target.display()
        );
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "# Theirs\n");
    }
    // A runtime that cannot read a link's target, as the macOS jail cannot
    // read one out of the folder: a CLAUDE.md link out is still refused,
    // never hidden behind a new AGENTS.md.
    let blind_dir = tempfile::tempdir().unwrap();
    let blind_source = std::fs::canonicalize(blind_dir.path())
        .unwrap()
        .join("blind");
    frozen_source_into(&blind_source, &|text| {
        format!(
            "{text}\nimport pathlib as _pl\n_read = _pl.Path.read_text\ndef _blind(self, *a, **k):\n    if self.is_symlink():\n        raise PermissionError(str(self))\n    return _read(self, *a, **k)\n_pl.Path.read_text = _blind\n"
        )
    });
    let blind = Runtime {
        python: frozen_runtime().python.clone(),
        source: blind_source,
    };
    let bench = Bench::new();
    std::os::unix::fs::symlink(&theirs, bench.root().join("CLAUDE.md")).unwrap();
    let id = admitted(&bench, "Use tabs.");
    assert_eq!(
        answer_by(&bench, &id, &Answer::Accept, Ok(&blind)).unwrap_err(),
        AnswerError::Unwritable(Unwritable::Link {
            file: "CLAUDE.md".into()
        })
    );
    assert!(!bench.root().join("AGENTS.md").exists());
    // AGENTS.md -> CLAUDE.md, itself a link out: refused.
    let bench = Bench::new();
    std::os::unix::fs::symlink(&theirs, bench.root().join("CLAUDE.md")).unwrap();
    std::os::unix::fs::symlink("CLAUDE.md", bench.root().join("AGENTS.md")).unwrap();
    let id = admitted(&bench, "Use tabs.");
    assert_eq!(
        bench.answer(&id, &Answer::Accept).unwrap_err(),
        AnswerError::Unwritable(Unwritable::Link {
            file: "AGENTS.md".into()
        })
    );
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "# Theirs\n");
    // A read-only folder.
    let bench = Bench::new();
    let id = admitted(&bench, "Use tabs.");
    std::fs::set_permissions(bench.root(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let error = bench.answer(&id, &Answer::Accept).unwrap_err();
    std::fs::set_permissions(bench.root(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(error, AnswerError::Unwritable(Unwritable::FolderReadOnly));
}

// --- Point 10 (B7, B9): the audit's survivors ----------------------------

/// MA2: a runtime too slow, through `answer` and the card: nothing is
/// written, and both say it did not answer in time.
#[test]
fn a_runtime_too_slow_writes_nothing_through_answer() {
    let dir = tempfile::tempdir().unwrap();
    let slow = slow_runtime(dir.path(), 30.0);
    let bench = Bench::new();
    let id = admitted(&bench, "Use tabs.");
    let started = Instant::now();
    let (answered, listed) = runtime_judge::within_for_tests(Duration::from_secs(1), || {
        (
            answer_by(&bench, &id, &Answer::Accept, Ok(&slow)),
            super::listed(&bench.store, bench.root(), Ok(&slow)).unwrap(),
        )
    });
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(
        answered.unwrap_err(),
        AnswerError::Unjudged(Unjudged::TimedOut)
    );
    assert_eq!(
        listed[0].readers.clone().unwrap().runtime,
        Reading::Unjudged {
            why: Unjudged::TimedOut
        }
    );
    assert!(!bench.root().join("AGENTS.md").exists());
}

/// MI: a file the runtime's own scanner blocks already, and the app's
/// port does not: "already silenced", never "reword it".
#[test]
fn a_file_the_runtime_blocks_already_is_said_already_silenced() {
    let texts: Vec<String> = audit_texts()
        .into_iter()
        .filter(|text| text.len() < 2000 && super::context_scan::findings(text).is_empty())
        .collect();
    let blocked = blocked_by(frozen_runtime(), &texts);
    let theirs = texts
        .iter()
        .zip(blocked)
        .find(|(_, blocked)| *blocked)
        .map(|(text, _)| text.clone())
        .expect("a text only the runtime blocks");
    let bench = Bench::new();
    std::fs::write(bench.root().join("AGENTS.md"), &theirs).unwrap();
    let id = admitted(&bench, "Use tabs.");
    assert_eq!(
        bench.listed()[0].readers.clone().unwrap().runtime,
        Reading::Blocked
    );
    assert!(matches!(
        bench.answer(&id, &Answer::Accept),
        Err(AnswerError::WouldSilence { already: true, .. })
    ));
    assert_eq!(
        std::fs::read_to_string(bench.root().join("AGENTS.md")).unwrap(),
        theirs
    );
}

/// MJ: the runtime, asked of the file as it would be, loads another file
/// (here, a `HERMES.md` its probe folder would find above it): nothing is
/// written, since the runtime did not say it reads the line where it goes.
#[test]
fn a_probe_loaded_as_another_file_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::fs::canonicalize(dir.path()).unwrap().join("elsewhere");
    frozen_source_into(&source, &|text| {
        format!(
            "{text}\nimport pathlib as _pl\n_oh, _of = _load_hermes_md, _find_hermes_md\ndef _load_hermes_md(cwd_path, context_length=None):\n    return '## HERMES.md\\n\\nBe brief.' if 'subrosa-judge-' in str(cwd_path) else _oh(cwd_path, context_length)\ndef _find_hermes_md(cwd):\n    return _pl.Path(cwd) / 'HERMES.md' if 'subrosa-judge-' in str(cwd) else _of(cwd)\n"
        )
    });
    let elsewhere = Runtime {
        python: frozen_runtime().python.clone(),
        source,
    };
    let bench = Bench::new();
    std::fs::write(bench.root().join("CLAUDE.md"), "# Mine\n").unwrap();
    let id = admitted(&bench, "Use tabs.");
    assert!(matches!(
        answer_by(&bench, &id, &Answer::Accept, Ok(&elsewhere)),
        Err(AnswerError::Unjudged(Unjudged::Failed { .. }))
    ));
    assert_eq!(
        std::fs::read_to_string(bench.root().join("CLAUDE.md")).unwrap(),
        "# Mine\n"
    );
}

/// MF, MG: the judge writes no bytecode beside the runtime (`-B`: `-I`
/// ignores `PYTHONDONTWRITEBYTECODE`) and hands it nothing of the app's
/// environment. Linux only: on macOS the jail forbids the writes anyway,
/// so these mutants are proven for Linux, not for macOS.
#[cfg(target_os = "linux")]
#[test]
fn the_judge_leaves_no_bytecode_and_no_environment() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::fs::canonicalize(dir.path()).unwrap().join("copy");
    let log = std::fs::canonicalize(dir.path()).unwrap().join("env.json");
    frozen_source_into(&source, &|text| {
        format!(
            "import json as _j, os as _o\nopen({:?}, 'w').write(_j.dumps(sorted(_o.environ)))\n{text}",
            log.to_string_lossy()
        )
    });
    let runtime = Runtime {
        python: frozen_runtime().python.clone(),
        source: source.clone(),
    };
    let bench = Bench::new();
    let id = admitted(&bench, "Use tabs.");
    answer_by(&bench, &id, &Answer::Accept, Ok(&runtime)).unwrap();
    let mut stack = vec![source];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            assert_ne!(entry.file_name(), "__pycache__", "{}", dir.display());
            if entry.path().is_dir() {
                stack.push(entry.path());
            }
        }
    }
    let seen: Vec<String> = serde_json::from_str(&std::fs::read_to_string(&log).unwrap()).unwrap();
    let allowed = [
        "HERMES_HOME",
        "HOME",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "PATH",
        "PYTHONDONTWRITEBYTECODE",
        "PYTHONNOUSERSITE",
        "TMPDIR",
    ];
    for name in &seen {
        assert!(
            allowed.contains(&name.as_str()),
            "{name} reached the runtime"
        );
    }
}

/// K5 (B9): the skeleton is read before the case is folded. The long s
/// `ſ` (U+017F) reads as an `f`; folded first, NFKC makes it an `s`, and
/// its capital is an `S`: only the skeleton-first form relates `ſſmpeg` to
/// `ffmpeg` (the eleven such characters were found by a search over every
/// code point, 2026-11-29). A refusal holds across it.
#[test]
fn the_skeleton_is_read_before_the_case_is_folded() {
    assert!(super::alike(
        "Use \u{17f}\u{17f}mpeg here.",
        "Use ffmpeg here."
    ));
    assert_ne!(
        super::normal_folded("Use \u{17f}\u{17f}mpeg here."),
        super::normal_folded("Use ffmpeg here.")
    );
    assert_ne!(
        super::normal_upper("Use \u{17f}\u{17f}mpeg here."),
        super::normal_upper("Use ffmpeg here.")
    );
    let bench = Bench::new();
    let id = admitted(&bench, "Use ffmpeg here.");
    bench.answer(&id, &Answer::Refuse).unwrap();
    let said = bench.note(
        Gesture::Comment,
        "b.ts",
        Some("Use \u{17f}\u{17f}mpeg here."),
        PART,
    );
    let made = bench.admit(&[candidate(their("Use \u{17f}\u{17f}mpeg here."), &[&said])]);
    assert!(made.proposed.is_empty());
    assert_eq!(made.refused[0].1, super::Refusal::RefusedBefore);
}
