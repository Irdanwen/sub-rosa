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
