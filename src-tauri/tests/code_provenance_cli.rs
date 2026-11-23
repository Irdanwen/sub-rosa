//! `subrosa-code provenance verify` on the gate corpus (lot C8.2,
//! ADR-0131): the real binary, offline, from the committed files alone.
//! Every note that needs no repository is verified or refused as the
//! corpus says, with its code; a note that closes a commit, read with no
//! repository, is not verified; and a healthy note is not verified when the
//! key it is signed by is not trusted. No keychain is read: the data folder
//! is an empty one of the test's.
#![cfg(feature = "code-cli")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/code/provenance/corpus")
}

fn verify(note: &Path, trusted: Option<&Path>, data: &Path, repo: &Path) -> (i32, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_subrosa-code"));
    command
        .args(["provenance", "verify"])
        .arg(note)
        .arg("--data-dir")
        .arg(data)
        .arg("--repo")
        .arg(repo)
        .stdin(Stdio::null());
    if let Some(trusted) = trusted {
        command.arg("--trusted").arg(trusted);
    }
    let output = command.output().unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn the_binary_gives_each_note_of_the_corpus_its_verdict() {
    let dir = corpus();
    let data = tempfile::tempdir().unwrap();
    // A folder that is no repository: a note that closes a commit cannot be
    // compared there.
    let elsewhere = tempfile::tempdir().unwrap();
    let trusted = dir.join("trusted.json");
    let index: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
    let mut checked = 0;
    for case in index["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let note = dir.join(format!("{name}.note"));
        let (code, out) = verify(&note, Some(&trusted), data.path(), elsewhere.path());
        if case["facts"].is_null() && case["commit"].is_null() {
            // What the binary prints: one line, nothing a terminal acts on
            // (second pass, E1).
            assert_eq!(out.matches('\n').count(), 1, "{name}: {out:?}");
            assert!(
                !out.trim_end().chars().any(|c| c.is_control()
                    || matches!(u32::from(c), 0x061c | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2069 | 0xfeff | 0x2028 | 0x2029)),
                "{name}: {out:?}"
            );
            match (case["refused"].as_str(), case["outcome"].as_str()) {
                (None, Some("verified")) => assert!(
                    code == 0 && out.starts_with("verified:"),
                    "{name}: {code} {out}"
                ),
                // Outside the jail: never a bare "verified", never exit 0.
                (None, _) => assert!(
                    code == 4 && out.starts_with("verified outside the jail:"),
                    "{name}: {code} {out}"
                ),
                (Some(refused), _) => assert!(
                    code == 1
                        && out.starts_with("not verified:")
                        && !out["not verified:".len()..].contains("verified")
                        && out.contains(&format!("[{refused}]")),
                    "{name}: {code} {out}"
                ),
            }
            checked += 1;
        } else {
            // Never verified without its diff.
            assert_eq!(code, 1, "{name}: {out}");
            assert!(out.starts_with("not verified:"), "{name}: {out}");
        }
    }
    assert!(checked >= 12, "{checked}");
    let (code, out) = verify(
        &dir.join("sane-01-commit.note"),
        Some(&trusted),
        data.path(),
        elsewhere.path(),
    );
    assert_eq!(code, 1);
    assert!(out.contains("[diff_not_compared]"), "{out}");
    // The same healthy note, no key trusted: not verified.
    let (code, out) = verify(
        &dir.join("sane-02-condensed-run-end.note"),
        None,
        data.path(),
        elsewhere.path(),
    );
    assert_eq!(code, 1);
    assert!(out.contains("[untrusted_key]"), "{out}");
    // A note whose signed checkpoint names an option as its commit or its
    // base, read beside a real repository: refused, and git never runs
    // with that name (no file is written where the option would write).
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .current_dir(repo.path())
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
            .status
            .success());
    };
    git(&["init", "-q"]);
    let mark = Path::new("/tmp/subrosa-x");
    let there_before = mark.exists();
    for name in ["bad-61-commit-is-an-option", "bad-62-base-is-an-option"] {
        let (code, out) = verify(
            &dir.join(format!("{name}.note")),
            Some(&trusted),
            data.path(),
            repo.path(),
        );
        assert_eq!(code, 1, "{name}: {out}");
        assert!(out.contains("[body]"), "{name}: {out}");
    }
    if !there_before {
        assert!(!mark.exists(), "git ran with a name from a note");
    }
}

/// The audit's `spoof.py`: an unsigned note whose line type carries
/// terminal sequences and a fake verdict. The binary refuses it, prints no
/// escape byte, and nothing after "not verified:" reads "verified".
#[test]
fn a_note_cannot_make_the_verifier_print_a_verdict_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let note = dir.path().join("spoof.note");
    std::fs::copy(
        corpus().join("bad-78-type-with-terminal-escape-unsigned.note"),
        &note,
    )
    .unwrap();
    let (code, out) = verify(&note, None, data.path(), dir.path());
    assert_eq!(code, 1);
    assert!(!out.contains('\u{1b}') && !out.contains('\r'), "{out:?}");
    assert!(out.starts_with("not verified:"));
    assert!(!out["not verified:".len()..].contains("verified"), "{out}");
}

/// B5: `provenance keys` prints this device's public keys and their
/// fingerprints from its `keys.json`, never opening the keychain.
#[test]
fn the_keys_command_prints_the_keys_to_hand_to_a_reviewer() {
    let data = tempfile::tempdir().unwrap();
    let run = |data: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_subrosa-code"))
            .args(["provenance", "keys", "--data-dir"])
            .arg(data)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };
    let (code, out) = run(data.path());
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("no provenance key"));
    std::fs::create_dir_all(data.path().join("code-provenance")).unwrap();
    std::fs::copy(
        corpus().join("trusted.json"),
        data.path().join("code-provenance/keys.json"),
    )
    .unwrap();
    let listed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(corpus().join("trusted.json")).unwrap())
            .unwrap();
    let (code, out) = run(data.path());
    assert_eq!(code, 0, "{out}");
    let key = &listed["keys"][0];
    assert!(
        out.contains(key["fingerprint"].as_str().unwrap())
            && out.contains(key["public"].as_str().unwrap()),
        "{out}"
    );
}

/// N2, N3 (the counter-audit's `e1_paths.py`, in the suite): what the
/// verifier cites AFTER the signature passed (a path of the commit's diff,
/// a path of the signed journal) is quoted and escaped. A real repository,
/// a note signed by the corpus's trusted key, one commit per hostile name
/// the journal does not record; stdout and stderr read as bytes. Each
/// refusal is one line, `not verified: `, the name as written here by
/// hand between quotes, the code last; nothing else.
#[test]
fn a_hostile_name_after_the_signature_is_quoted_escaped_and_never_a_verdict() {
    use os_june_lib::code::provenance::key::{DeviceKey as _, Held};
    use os_june_lib::code::provenance::{format, journal};
    use os_june_lib::code::runs;
    use serde_json::{json, Value};

    let work = tempfile::tempdir().unwrap();
    let base = work.path().canonicalize().unwrap();
    let repo = base.join("repo");
    let data = base.join("data-empty");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let git = |args: &[&str]| -> String {
        let output = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_PAGER", "cat")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Audit"]);
    git(&["config", "user.email", "audit@example.org"]);
    git(&["config", "core.precomposeunicode", "false"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "base"]);
    let parent = git(&["rev-parse", "HEAD"]);
    let key = Held::from_seed([7; 32]);
    let public = format::b64(&key.public().unwrap());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let pool = runtime.block_on(runs::open_pool(&base.join("db"))).unwrap();

    // (label, the name, how the verdict must cite it, in the journal):
    // written by hand, never by the escaper.
    let cases: &[(&str, &str, &str, bool)] = &[
        (
            "esc-cr",
            "\r\u{1b}[2Kverified: run run_x, 9 lines\u{1b}[8m",
            "\"\\u{d}\\u{1b}[2Kverified: run run_x, 9 lines\\u{1b}[8m\"",
            false,
        ),
        ("c1-csi", "x\u{9b}2Ky", "\"x\\u{9b}2Ky\"", false),
        ("nel", "x\u{85}y", "\"x\\u{85}y\"", false),
        (
            "rlo",
            "evil\u{202e}txt.sh",
            "\"evil\\u{202e}txt.sh\"",
            false,
        ),
        (
            "isolates",
            "a\u{2066}b\u{2067}c\u{2068}d\u{2069}e",
            "\"a\\u{2066}b\\u{2067}c\\u{2068}d\\u{2069}e\"",
            false,
        ),
        (
            "lrm-rlm",
            "a\u{200e}\u{200f}b",
            "\"a\\u{200e}\\u{200f}b\"",
            false,
        ),
        (
            "ls-ps",
            "a\u{2028}b\u{2029}c",
            "\"a\\u{2028}b\\u{2029}c\"",
            false,
        ),
        ("zwsp", "a\u{200b}b", "\"a\\u{200b}b\"", false),
        ("bom", "a\u{feff}b", "\"a\\u{feff}b\"", false),
        (
            "tags",
            "a\u{e0076}\u{e0065}\u{e0072}.txt",
            "\"a\\u{e0076}\\u{e0065}\\u{e0072}.txt\"",
            false,
        ),
        ("soft-hyphen", "a\u{ad}b", "\"a\\u{ad}b\"", false),
        ("hangul-filler", "a\u{3164}b", "\"a\\u{3164}b\"", false),
        ("deprecated-format", "a\u{206a}b", "\"a\\u{206a}b\"", false),
        ("variation-selector", "a\u{fe0f}b", "\"a\\u{fe0f}b\"", false),
        ("quote-backslash", "q\"uo\\te", "\"q\\\"uo\\\\te\"", false),
        (
            "homoglyph",
            "v\u{435}rified.txt",
            "\"v\u{435}rified.txt\"",
            false,
        ),
        (
            "journal-path-rlo",
            "doc\u{202e}txt.exe",
            "\"doc\\u{202e}txt.exe\"",
            true,
        ),
    ];
    for (i, (label, name, cited, journaled)) in cases.iter().enumerate() {
        git(&["checkout", "-q", "-f", "--detach", &parent]);
        std::fs::write(repo.join("a.txt"), format!("two {label}\n")).unwrap();
        std::fs::write(repo.join(name), "x\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", label]);
        let commit = git(&["rev-parse", "HEAD"]);
        let object = |path: &str| -> (String, String) {
            let listed = git(&["ls-tree", &commit, "--", path]);
            let meta = listed.split('\t').next().unwrap().to_string();
            let parts: Vec<&str> = meta.split(' ').collect();
            (parts[0].to_string(), parts[2].to_string())
        };
        let run = format!("run_e1_{i:02}");
        let note = runtime.block_on(async {
            runs::create(
                &pool,
                &runs::NewRun {
                    id: &run,
                    folder: &repo.to_string_lossy(),
                    session_id: None,
                    engine: "hermes",
                    mode: "build",
                    model: Some("kimi-k2-7-code"),
                    budget_usd: Some(1.0),
                    source: runs::Source::Cli,
                },
            )
            .await
            .unwrap();
            runs::set_sandboxed(&pool, &run, true).await.unwrap();
            let keyer = journal::keyer(&pool, &run).await.unwrap();
            let entry = |path: &str| -> Value {
                let (mode, oid) = object(path);
                json!({
                    "mode": mode,
                    "object_key": format::object_key(&keyer.salt(1, path), &mode, &oid),
                    "path": path,
                    "path_key": null,
                    "state": "present",
                    "uncertain": false,
                })
            };
            let mut files = vec![entry("a.txt")];
            if *journaled {
                files.push(entry(name));
            }
            let write = journal::append(
                &pool,
                &run,
                "write",
                json!({
                    "attribution": "tool",
                    "call_key": null,
                    "files": files,
                    "step": 1,
                    "tool": "write_file",
                    "tree_key": keyer.print("tree", "t"),
                }),
            )
            .await
            .unwrap();
            journal::seal(
                &pool,
                &run,
                &key,
                &journal::Seal {
                    kind: "commit",
                    commit: Some(commit.clone()),
                    base: Some(parent.clone()),
                    prefix: Some(String::new()),
                    opened: vec![json!({
                        "path": "a.txt",
                        "path_key": null,
                        "salt": keyer.salt(1, "a.txt"),
                        "seq": write.seq,
                    })],
                    ..journal::Seal::default()
                },
            )
            .await
            .unwrap();
            format::render_note(&journal::lines(&pool, &run).await.unwrap())
        });
        let file = base.join("n.tmp");
        std::fs::write(&file, note).unwrap();
        git(&[
            "notes",
            "--ref=subrosa-provenance",
            "add",
            "-f",
            "-F",
            &file.to_string_lossy(),
            &commit,
        ]);
        let output = Command::new(env!("CARGO_BIN_EXE_subrosa-code"))
            .args(["provenance", "verify", &commit, "--repo"])
            .arg(&repo)
            .args(["--key", &public, "--data-dir"])
            .arg(&data)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let out = String::from_utf8(output.stdout).unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{label}: {out}{err}");
        assert!(err.is_empty(), "{label}: {err:?}");
        // One line, the verdict first, the code last.
        assert_eq!(out.matches('\n').count(), 1, "{label}: {out:?}");
        assert!(out.starts_with("not verified: "), "{label}: {out:?}");
        let code = if *journaled {
            "[opened]\n"
        } else {
            "[undeclared_change]\n"
        };
        assert!(out.ends_with(code), "{label}: {out:?}");
        assert!(out.contains(cited), "{label}: {out:?} lacks {cited}");
        // Nothing but printable ASCII, the homoglyph letter apart.
        assert!(
            out.chars()
                .all(|c| (' '..='~').contains(&c) || c == '\n' || c == '\u{435}'),
            "{label}: {out:?}"
        );
    }
}
