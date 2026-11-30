//! The gate corpus (lot C8.2, ADR-0131): healthy notes and tampered ones,
//! written by this file into `corpus/` and versioned there.
//!
//! The test rebuilds every case and fails when a committed file differs
//! (`SUBROSA_WRITE_PROVENANCE_CORPUS=1` writes them again), then verifies
//! each committed note as a third party would, from the files alone: every
//! healthy note verified, every tampered one refused, with the fault it was
//! made to show. The gate is 100 % of refusals and no false refusal.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::format::{self, b64, sha256_hex, Line, GENESIS};
use super::key::{DeviceKey, Held};
use super::verify::{self, Change, CommitFacts, Expect, Trust};

const RUN: &str = "run_corpus_0001";
const COMMIT: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";
const PARENT: &str = "ba5eba11ba5eba11ba5eba11ba5eba11ba5eba11";
const TREE: &str = "7ee07ee07ee07ee07ee07ee07ee07ee07ee07ee0";

fn trusted() -> Held {
    Held::from_seed([7; 32])
}
fn intruder() -> Held {
    Held::from_seed([9; 32])
}

fn oid(n: u32) -> String {
    format!("{n:040x}")
}

/// The corpus run's print key (a fixed one: the corpus must be stable).
fn keyer() -> super::journal::Keyer {
    super::journal::Keyer::new([3; 32])
}

/// One file of a `write` line, before its step is known: `write` turns it
/// into the entry (`journal::file_entry`, its object committed per step).
fn file(path: &str, state: &str, mode: Option<&str>, oid: Option<String>) -> Value {
    json!({"draft_path": path, "draft_state": state, "draft_mode": mode, "draft_oid": oid})
}

fn present(path: &str, n: u32) -> Value {
    file(path, "present", Some("100644"), Some(oid(n)))
}

fn entry_of(step: u32, draft: &Value) -> Value {
    let object = draft["draft_mode"]
        .as_str()
        .zip(draft["draft_oid"].as_str())
        .map(|(m, o)| (m.to_string(), o.to_string()));
    super::journal::file_entry(
        draft["draft_path"].as_str().unwrap(),
        &keyer(),
        step,
        draft["draft_state"].as_str().unwrap(),
        object.as_ref(),
        false,
    )
}

fn write(step: u32, attribution: &str, files: Vec<Value>) -> (String, Value) {
    let files: Vec<Value> = files.iter().map(|f| entry_of(step, f)).collect();
    (
        "write".into(),
        json!({
            "step": step, "attribution": attribution, "call_key": keyer().print("call", &format!("call-{step}")),
            "tool": "write_file", "tree_key": keyer().print("tree", TREE), "files": files,
        }),
    )
}

fn tool(n: u32) -> (String, Value) {
    (
        "tool.call".into(),
        json!({
            "call_key": keyer().print("call", &format!("call-{n}")), "tool": "terminal", "kind": "shell", "ok": true,
            "path": null, "path_key": null, "command_key": keyer().print("command", "cargo test"), "query_key": null,
        }),
    )
}

fn usage() -> (String, Value) {
    (
        "model.usage".into(),
        json!({
            "model": "kimi-k2-7-code", "input_tokens": 1767, "output_tokens": 6, "cached_tokens": 0,
            "cost_micro_usd": 80, "estimated": false, "route_declared": "tee",
            "receipt": {"status": "absent", "reason": format::RECEIPT_REASON},
        }),
    )
}

fn approval() -> (String, Value) {
    (
        "approval".into(),
        json!({
            "phase": "resolved", "request_key": keyer().print("request", "req-1"), "kind": null, "command_key": null,
            "rule_key": null, "decision": "once", "by": "user",
        }),
    )
}

fn permission(judge: &str, action: &str) -> (String, Value) {
    (
        "permission".into(),
        json!({
            "judge": judge, "action": action, "by": if judge == "engine" { json!("policy") } else { Value::Null },
            "call_key": keyer().print("call", "call-1"), "rule_key": null, "tool": "terminal",
            "trusted": if judge == "rules" { json!(true) } else { Value::Null },
        }),
    )
}

/// The auto mode's judge's line (merge of C8.1): what it said, never the
/// action's text.
fn auto_permission(action: &str) -> (String, Value) {
    (
        "permission".into(),
        json!({
            "judge": "auto", "action": action, "by": null, "call_key": null, "rule_key": null,
            "tool": "terminal", "trusted": null,
            "reason": if action == "ask" { Value::Null } else { json!("an ordinary step") },
            "why": if action == "ask" { json!("signal") } else { Value::Null },
            "labels": ["user", "web"], "findings": ["sys_prompt_override"],
            "cost_micro_usd": 250, "estimated": false, "prompt_version": "auto-classifier-v1",
        }),
    )
}

fn jailed(sandboxed: bool) -> (String, Value) {
    ("sandbox".into(), json!({ "sandboxed": sandboxed }))
}

fn started() -> (String, Value) {
    (
        "run.started".into(),
        json!({
            "engine": "hermes", "mode": "build", "model": "kimi-k2-7-code", "source": "cli",
            "attestation": format::ATTESTATION,
        }),
    )
}

fn run_end() -> (String, Value) {
    (
        "checkpoint".into(),
        json!({"kind": "run_end", "commit": null, "base": null, "prefix": null, "before_run": [], "opened": [], "lost": 0}),
    )
}

/// A commit checkpoint: `before_run` drafts (`present`/`file`), and the
/// files of the diff whose last recorded state it opens, resolved by
/// `build` against the lines before it.
fn commit_seal(prefix: &str, before_run: Vec<Value>, opened: &[&str]) -> (String, Value) {
    let mut before: Vec<Value> = before_run
        .iter()
        .map(|d| {
            let then = d["draft_mode"]
                .as_str()
                .zip(d["draft_oid"].as_str())
                .map(|(m, o)| (m.to_string(), o.to_string()));
            super::journal::before_entry(d["draft_path"].as_str().unwrap(), then.as_ref())
        })
        .collect();
    before.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    (
        "checkpoint".into(),
        json!({"kind": "commit", "commit": COMMIT, "base": PARENT, "prefix": prefix,
               "before_run": before, "opened": opened, "lost": 0}),
    )
}

/// The openings of `paths`, as the device writes them: the last write line
/// (among `lines`) recording each, by its path or by its print.
fn openings(paths: &[Value], lines: &[Line]) -> Value {
    let kr = keyer();
    let mut out: Vec<Value> = paths
        .iter()
        .filter_map(|p| {
            let rel = p.as_str().unwrap();
            let print = kr.print("path", rel);
            let mut found = None;
            for line in lines.iter().filter(|l| l.kind == "write") {
                for f in line.body["files"].as_array().unwrap() {
                    let by_path = f["path"].as_str() == Some(rel);
                    let by_print = f["path_key"].as_str() == Some(print.as_str());
                    if by_path || by_print {
                        found = Some((line.seq, line.body["step"].as_u64().unwrap(), f.clone(), by_print));
                    }
                }
            }
            // A tampered journal may no longer record it: nothing to open.
            let (seq, step, entry, by_print) = found?;
            let present = entry["state"] == "present";
            Some(json!({
                "path": rel,
                "path_key": if by_print { json!(print) } else { Value::Null },
                "salt": if present { json!(kr.salt(u32::try_from(step).unwrap(), rel)) } else { Value::Null },
                "seq": seq,
            }))
        })
        .collect();
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Value::Array(out)
}

/// Builds the lines of `items`: seq from 1, chained, each checkpoint
/// filled (`alg`, `signed_seq`, `head`, `key`) and signed by `key`.
fn build(items: &[(String, Value)], key: &dyn DeviceKey) -> Vec<Line> {
    build_from(items, key, 1, GENESIS, RUN)
}

fn build_from(
    items: &[(String, Value)],
    key: &dyn DeviceKey,
    first: u64,
    genesis: &str,
    run: &str,
) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut prev = genesis.to_string();
    for (i, (kind, body)) in items.iter().enumerate() {
        let seq = first + i as u64;
        let mut body = body.clone();
        if kind == "checkpoint" {
            if body["opened"]
                .as_array()
                .is_some_and(|o| o.iter().all(Value::is_string))
            {
                let paths = body["opened"].as_array().unwrap().clone();
                body["opened"] = openings(&paths, &lines);
            }
            body["alg"] = json!("ed25519");
            body["signed_seq"] = json!(seq - 1);
            body["head"] = json!(prev);
            body["key"] = json!(b64(&key.public().unwrap()));
            body["signature"] = json!("");
            let message = format::signed_message(run, seq, &body).unwrap();
            body["signature"] = json!(b64(&key.sign(&message).unwrap()));
        }
        let at = format!("2026-11-19T10:{:02}:{:02}.000Z", seq / 60, seq % 60);
        let line = format::line(run, seq, kind, &at, body, &prev).unwrap();
        prev = line.hash.clone();
        lines.push(line);
    }
    lines
}

fn note(lines: &[Line]) -> String {
    format::render_note(lines)
}

fn facts(changes: Vec<(&str, Option<(&str, String)>)>) -> CommitFacts {
    CommitFacts {
        commit: COMMIT.into(),
        base: Some(PARENT.into()),
        parent: Some(PARENT.into()),
        changes: changes
            .into_iter()
            .map(|(path, after)| Change {
                path: path.into(),
                after: after.map(|(m, o)| (m.to_string(), o)),
            })
            .collect(),
    }
}

/// The healthy runs the tampered ones are made from.
fn journal_commit() -> Vec<(String, Value)> {
    vec![
        started(),
        tool(1),
        usage(),
        write(
            1,
            "tool",
            vec![
                present("src/lib.rs", 1),
                file("old.txt", "absent", None, None),
            ],
        ),
        approval(),
        tool(2),
        usage(),
        write(2, "tool", vec![present("src/main.rs", 2)]),
        write(3, "hand", vec![present("README.md", 3)]),
        jailed(true),
        permission("rules", "allow"),
        commit_seal(
            "",
            vec![],
            &["README.md", "old.txt", "src/lib.rs", "src/main.rs"],
        ),
    ]
}

fn facts_commit() -> CommitFacts {
    facts(vec![
        ("src/lib.rs", Some(("100644", oid(1)))),
        ("old.txt", None),
        ("src/main.rs", Some(("100644", oid(2)))),
        ("README.md", Some(("100644", oid(3)))),
    ])
}

fn journal_condensed() -> Vec<(String, Value)> {
    let mut items = vec![started(), tool(1), usage(), tool(2), usage()];
    items.push((
        "condensation".into(),
        json!({"forgotten": [2, 3], "reason": "the context was compacted"}),
    ));
    items.push(write(1, "tool", vec![present("a.txt", 9)]));
    items.push(run_end());
    items
}

fn journal_prefix() -> Vec<(String, Value)> {
    vec![
        started(),
        write(
            1,
            "tool",
            vec![present("app/x.rs", 4), present("api_key_holder.txt", 5)],
        ),
        commit_seal("sub", vec![present("notes.md", 6)], &["app/x.rs"]),
    ]
}

fn facts_prefix() -> CommitFacts {
    facts(vec![
        ("sub/app/x.rs", Some(("100644", oid(4)))),
        ("sub/notes.md", Some(("100644", oid(6)))),
    ])
}

/// A case: a note, what it is compared with, and the verdict it must get.
struct Case {
    name: String,
    note: String,
    facts: Option<CommitFacts>,
    commit: Option<String>,
    /// `None`: verified. Otherwise the fault's code.
    refused: Option<&'static str>,
}

fn case(
    name: &str,
    note: String,
    facts: Option<CommitFacts>,
    refused: Option<&'static str>,
) -> Case {
    Case {
        name: name.into(),
        note,
        facts,
        commit: None,
        refused,
    }
}

/// Replaces line `i` (0-based) of a note's journal lines by `text`.
fn with_line(lines: &[Line], i: usize, text: &str) -> String {
    let mut texts: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
    texts[i] = text.to_string();
    joined(&texts)
}

fn joined(texts: &[String]) -> String {
    let mut out = format!("{}\n", format::NOTE_HEADER);
    for t in texts {
        out.push_str(t);
        out.push('\n');
    }
    out
}

/// The text of `line` with its body changed by `edit`, its hash left as
/// is (the next line's `prev` no longer matches).
fn edited(line: &Line, edit: impl FnOnce(&mut Value)) -> String {
    let mut body = line.body.clone();
    edit(&mut body);
    format::line(&line.run, line.seq, &line.kind, &line.at, body, &line.prev)
        .unwrap()
        .text
}

/// The run's original checkpoint moved to the end of `lines`, relinked
/// (`prev`, `head`, `signed_seq`, `seq`) but not signed again: a chain
/// restitched by someone who does not hold the key.
fn stale_checkpoint(original: &Line, lines: &[Line]) -> String {
    let mut texts: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
    let before = &lines[lines.len() - 2];
    let mut body = original.body.clone();
    body["head"] = json!(before.hash);
    body["signed_seq"] = json!(before.seq);
    let moved = format::line(
        &original.run,
        before.seq + 1,
        "checkpoint",
        &original.at,
        body,
        &before.hash,
    )
    .unwrap();
    let n = texts.len();
    texts[n - 1] = moved.text;
    joined(&texts)
}

fn items_edited(
    items: &[(String, Value)],
    i: usize,
    edit: impl FnOnce(&mut Value),
) -> Vec<(String, Value)> {
    let mut items = items.to_vec();
    edit(&mut items[i].1);
    items
}

#[allow(clippy::too_many_lines)]
fn cases() -> Vec<Case> {
    let key = trusted();
    let other = intruder();
    let c = journal_commit();
    let lc = build(&c, &key);
    let fc = facts_commit();
    let k = journal_condensed();
    let lk = build(&k, &key);
    let p = journal_prefix();
    let lp = build(&p, &key);
    let fp = facts_prefix();
    let last = lc.len() - 1;
    let texts = |lines: &[Line]| -> Vec<String> { lines.iter().map(|l| l.text.clone()).collect() };

    let mut out = vec![
        // Healthy.
        case("sane-01-commit", note(&lc), Some(fc.clone()), None),
        case("sane-02-condensed-run-end", note(&lk), None, None),
        case(
            "sane-03-subfolder-before-run",
            note(&lp),
            Some(fp.clone()),
            None,
        ),
        case(
            "sane-04-run-end-then-commit",
            note(&build(
                &[
                    started(),
                    write(1, "tool", vec![present("f.txt", 7)]),
                    run_end(),
                    commit_seal("", vec![], &["f.txt"]),
                ],
                &key,
            )),
            Some(facts(vec![("f.txt", Some(("100644", oid(7))))])),
            None,
        ),
        case(
            "sane-05-later-write-wins",
            note(&build(
                &[
                    started(),
                    write(1, "tool", vec![present("f.txt", 7)]),
                    write(2, "rewind", vec![present("f.txt", 8)]),
                    commit_seal("", vec![], &["f.txt"]),
                ],
                &key,
            )),
            Some(facts(vec![("f.txt", Some(("100644", oid(8))))])),
            None,
        ),
        case(
            "sane-06-untouched-journaled-file",
            note(&build(
                &items_edited(&c, c.len() - 1, |b| b["opened"] = json!(["src/lib.rs"])),
                &key,
            )),
            Some(facts(vec![("src/lib.rs", Some(("100644", oid(1))))])),
            None,
        ),
        // Second pass (M5): a file the journal names by its print alone,
        // committed, is opened by its path and found by its print.
        case(
            "sane-07-print-only-name-opened",
            note(&build(
                &[
                    started(),
                    jailed(true),
                    write(1, "tool", vec![present("src/password_reset.rs", 21)]),
                    commit_seal("", vec![], &["src/password_reset.rs"]),
                ],
                &key,
            )),
            Some(facts(vec![(
                "src/password_reset.rs",
                Some(("100644", oid(21))),
            )])),
            None,
        ),
        // Second pass (M2): a run the journal says worked outside the jail
        // still verifies, as "verified outside the jail".
        case(
            "sane-08-outside-the-jail",
            note(&build(
                &[
                    started(),
                    jailed(false),
                    permission("engine", "allow"),
                    tool(1),
                    run_end(),
                ],
                &key,
            )),
            None,
            None,
        ),
    ];

    // Lines removed, moved, inserted.
    let mut t = texts(&lc);
    t.remove(3);
    out.push(case(
        "bad-01-line-removed",
        joined(&t),
        Some(fc.clone()),
        Some("seq"),
    ));
    let mut t = texts(&lc);
    t.remove(0);
    out.push(case(
        "bad-02-first-line-removed",
        joined(&t),
        Some(fc.clone()),
        Some("seq"),
    ));
    let mut t = texts(&lc);
    t.swap(4, 5);
    out.push(case(
        "bad-03-lines-swapped",
        joined(&t),
        Some(fc.clone()),
        Some("seq"),
    ));
    let mut t = texts(&lc);
    t.insert(2, lc[1].text.clone());
    out.push(case(
        "bad-04-line-duplicated",
        joined(&t),
        Some(fc.clone()),
        Some("seq"),
    ));
    // Moved and renumbered: the chain breaks.
    let mut moved = c.clone();
    moved.swap(1, 2);
    let renumbered = build(&moved, &key);
    let mut t = texts(&lc);
    t[1] = renumbered[1].text.clone();
    t[2] = renumbered[2].text.clone();
    out.push(case(
        "bad-05-reordered-renumbered",
        joined(&t),
        Some(fc.clone()),
        Some("chain"),
    ));
    // A line inserted with its own seq and the rest renumbered, unsigned anew.
    let mut inserted = c.clone();
    inserted.insert(3, tool(9));
    out.push(case(
        "bad-06-line-inserted",
        stale_checkpoint(&lc[last], &build(&inserted, &key)),
        Some(fc.clone()),
        Some("bad_signature"),
    ));

    // Lines changed.
    out.push(case(
        "bad-07-body-changed",
        with_line(
            &lc,
            2,
            &edited(&lc[2], |b| b["output_tokens"] = json!(6000)),
        ),
        Some(fc.clone()),
        Some("chain"),
    ));
    // Changed and every hash after it recomputed: the signature fails.
    let restitched = build(
        &items_edited(&c, 2, |b| b["output_tokens"] = json!(6000)),
        &key,
    );
    out.push(case(
        "bad-08-chain-restitched",
        stale_checkpoint(&lc[last], &restitched),
        Some(fc.clone()),
        Some("bad_signature"),
    ));
    // Restitched and signed again, by a key nobody trusts.
    out.push(case(
        "bad-09-restitched-resigned-other-key",
        note(&build(
            &items_edited(&c, 2, |b| b["output_tokens"] = json!(6000)),
            &other,
        )),
        Some(fc.clone()),
        Some("untrusted_key"),
    ));
    out.push(case(
        "bad-10-whole-note-other-key",
        note(&build(&c, &other)),
        Some(fc.clone()),
        Some("untrusted_key"),
    ));
    out.push(case(
        "bad-11-signature-of-other-key",
        with_line(
            &lc,
            last,
            &edited(&lc[last], |b| {
                let message = format::signed_message(RUN, lc[last].seq, b).unwrap();
                b["signature"] = json!(b64(&intruder().sign(&message).unwrap()));
            }),
        ),
        Some(fc.clone()),
        Some("bad_signature"),
    ));
    out.push(case(
        "bad-12-signature-flipped",
        with_line(
            &lc,
            last,
            &edited(&lc[last], |b| {
                let mut sig = format::unb64(b["signature"].as_str().unwrap()).unwrap();
                sig[10] ^= 1;
                b["signature"] = json!(b64(&sig));
            }),
        ),
        Some(fc.clone()),
        Some("bad_signature"),
    ));
    out.push(case(
        "bad-13-signature-not-base64",
        with_line(
            &lc,
            last,
            &edited(&lc[last], |b| b["signature"] = json!("not a signature")),
        ),
        Some(fc.clone()),
        Some("bad_signature"),
    ));
    out.push(case(
        "bad-14-key-not-a-key",
        with_line(&lc, last, &edited(&lc[last], |b| b["key"] = json!("AAAA"))),
        Some(fc.clone()),
        Some("bad_key"),
    ));
    out.push(case(
        "bad-15-model-changed",
        with_line(
            &lc,
            2,
            &edited(&lc[2], |b| b["model"] = json!("another-model")),
        ),
        Some(fc.clone()),
        Some("chain"),
    ));
    out.push(case(
        "bad-16-route-declared-changed",
        with_line(
            &lc,
            6,
            &edited(&lc[6], |b| b["route_declared"] = json!("direct")),
        ),
        Some(fc.clone()),
        Some("chain"),
    ));
    out.push(case(
        "bad-17-other-run",
        with_line(
            &lc,
            1,
            &format::line(
                "run_other",
                2,
                &lc[1].kind,
                &lc[1].at,
                lc[1].body.clone(),
                &lc[1].prev,
            )
            .unwrap()
            .text,
        ),
        Some(fc.clone()),
        Some("other_run"),
    ));
    out.push(case(
        "bad-18-first-line-linked",
        note(&build_from(&c, &key, 1, &"1".repeat(64), RUN)),
        Some(fc.clone()),
        Some("chain"),
    ));
    out.push(case(
        "bad-19-seq-from-two",
        note(&build_from(&c, &other, 2, GENESIS, RUN)),
        Some(fc.clone()),
        Some("seq"),
    ));

    // Cut, extended, not a note.
    let whole = note(&lc);
    out.push(case(
        "bad-20-note-cut-mid-line",
        whole[..whole.len() - 40].to_string(),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-21-note-cut-before-checkpoint",
        note(&lc[..last]),
        Some(fc.clone()),
        Some("unsigned"),
    ));
    let mut extended = c.clone();
    extended.push(tool(7));
    out.push(case(
        "bad-22-line-after-checkpoint",
        note(&build(&extended, &key)),
        Some(fc.clone()),
        Some("unsigned"),
    ));
    out.push(case(
        "bad-23-no-header",
        whole.replacen("subrosa-provenance/1\n", "", 1),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-24-other-version",
        whole.replacen("subrosa-provenance/1", "subrosa-provenance/2", 1),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-25-empty-line",
        whole.replacen(
            &format!("{}\n", lc[2].text),
            &format!("{}\n\n", lc[2].text),
            1,
        ),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-26-not-canonical-spaces",
        with_line(&lc, 1, &lc[1].text.replacen(",", ", ", 1)),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-27-fields-reordered",
        with_line(
            &lc,
            1,
            &lc[1].text.replacen("{\"at\":", "{\"zz\":0,\"at\":", 1),
        ),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-28-float-number",
        with_line(
            &lc,
            2,
            &lc[2]
                .text
                .replacen("\"output_tokens\":6", "\"output_tokens\":6.0", 1),
        ),
        Some(fc.clone()),
        Some("malformed"),
    ));
    out.push(case(
        "bad-29-note-without-checkpoint",
        note(&build(&[started(), tool(1)], &key)),
        None,
        Some("unsigned"),
    ));

    // Bodies that lie.
    out.push(case(
        "bad-30-unknown-type",
        note(&build(
            &[started(), ("shell.secret".into(), json!({})), run_end()],
            &key,
        )),
        None,
        Some("type"),
    ));
    out.push(case(
        "bad-31-extra-field",
        note(&build(
            &items_edited(&c, 1, |b| b["note"] = json!("hi")),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-32-missing-field",
        note(&build(
            &items_edited(&c, 1, |b| {
                b.as_object_mut().unwrap().remove("ok");
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-33-receipt-invented",
        note(&build(
            &items_edited(&c, 2, |b| {
                b["receipt"] = json!({"status": "present", "reason": "attested in a TEE"});
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-34-receipt-with-attestation",
        note(&build(
            &items_edited(&c, 2, |b| {
                b["receipt"]["quote"] = json!("AAAA");
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-35-path-outside-folder",
        note(&build(
            &items_edited(&c, 3, |b| {
                b["files"][0]["path"] = json!("../outside/lib.rs")
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-36-present-without-object",
        note(&build(
            &items_edited(&c, 3, |b| b["files"][0]["object_key"] = json!(null)),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-37-run-end-names-commit",
        note(&build(
            &[started(), (
                "checkpoint".into(),
                json!({"kind": "run_end", "commit": COMMIT, "base": null, "prefix": null, "before_run": [], "opened": [], "lost": 0}),
            )],
            &key,
        )),
        None,
        Some("checkpoint"),
    ));
    out.push(case(
        "bad-38-checkpoint-signs-older-line",
        with_line(
            &lc,
            last,
            &edited(&lc[last], |b| b["signed_seq"] = json!(3)),
        ),
        Some(fc.clone()),
        Some("checkpoint"),
    ));
    out.push(case(
        "bad-39-checkpoint-names-other-head",
        with_line(
            &lc,
            last,
            &edited(&lc[last], |b| b["head"] = json!("2".repeat(64))),
        ),
        Some(fc.clone()),
        Some("checkpoint"),
    ));

    // Condensations that lie.
    let condensation = |forgotten: Value| -> String {
        note(&build(
            &items_edited(&k, 5, |b| b["forgotten"] = forgotten),
            &key,
        ))
    };
    out.push(case(
        "bad-40-condensation-forgets-a-write",
        {
            let mut items = k.clone();
            items.insert(1, write(9, "tool", vec![present("z.txt", 10)]));
            items[6].1["forgotten"] = json!([2, 3]);
            note(&build(&items, &key))
        },
        None,
        Some("condensation"),
    ));
    out.push(case(
        "bad-41-condensation-forgets-the-start",
        condensation(json!([1])),
        None,
        Some("condensation"),
    ));
    out.push(case(
        "bad-42-condensation-forgets-the-future",
        condensation(json!([2, 7])),
        None,
        Some("condensation"),
    ));
    out.push(case(
        "bad-43-condensation-forgets-itself",
        condensation(json!([6])),
        None,
        Some("condensation"),
    ));
    out.push(case(
        "bad-44-condensation-forgets-twice",
        {
            let mut items = k.clone();
            items.insert(
                6,
                (
                    "condensation".into(),
                    json!({"forgotten": [3], "reason": "again"}),
                ),
            );
            note(&build(&items, &key))
        },
        None,
        Some("condensation"),
    ));
    out.push(case(
        "bad-45-condensation-out-of-order",
        condensation(json!([3, 2])),
        None,
        Some("body"),
    ));
    out.push(case(
        "bad-46-condensation-inserted-unsigned",
        {
            let mut items = k.clone();
            items.insert(
                5,
                (
                    "condensation".into(),
                    json!({"forgotten": [4], "reason": "x"}),
                ),
            );
            stale_checkpoint(&lk[lk.len() - 1], &build(&items, &key))
        },
        None,
        Some("bad_signature"),
    ));

    // The diff does not match.
    let mut f = fc.clone();
    f.changes[2].after = Some(("100644".into(), oid(99)));
    out.push(case(
        "bad-47-file-changed-after",
        note(&lc),
        Some(f),
        Some("undeclared_change"),
    ));
    let mut f = fc.clone();
    f.changes.push(Change {
        path: "src/secret_backdoor.rs".into(),
        after: Some(("100644".into(), oid(42))),
    });
    out.push(case(
        "bad-48-file-added-undeclared",
        note(&lc),
        Some(f),
        Some("undeclared_change"),
    ));
    let mut f = fc.clone();
    f.changes.push(Change {
        path: "Cargo.toml".into(),
        after: None,
    });
    out.push(case(
        "bad-49-file-deleted-undeclared",
        note(&lc),
        Some(f),
        Some("undeclared_change"),
    ));
    let mut f = fc.clone();
    f.changes[0].after = Some(("100755".into(), oid(1)));
    out.push(case(
        "bad-50-mode-changed",
        note(&lc),
        Some(f),
        Some("undeclared_change"),
    ));
    let mut f = fc.clone();
    f.changes[1].after = Some(("100644".into(), oid(11)));
    out.push(case(
        "bad-51-deleted-file-restored",
        note(&lc),
        Some(f),
        Some("undeclared_change"),
    ));
    let mut f = fp.clone();
    f.changes.push(Change {
        path: "elsewhere/x.rs".into(),
        after: Some(("100644".into(), oid(12))),
    });
    out.push(case(
        "bad-52-change-outside-folder",
        note(&lp),
        Some(f),
        Some("undeclared_change"),
    ));
    let mut f = fc.clone();
    f.base = Some("d".repeat(40));
    out.push(case(
        "bad-53-diff-from-other-base",
        note(&lc),
        Some(f),
        Some("commit"),
    ));
    let mut f = fc.clone();
    f.commit = "e".repeat(40);
    out.push(case(
        "bad-54-diff-of-other-commit",
        note(&lc),
        Some(f),
        Some("commit"),
    ));
    out.push(case(
        "bad-55-diff-not-compared",
        note(&lc),
        None,
        Some("diff_not_compared"),
    ));
    let mut f = fp.clone();
    f.changes.retain(|c| c.path != "sub/notes.md");
    out.push(case(
        "bad-56-before-run-lies",
        note(&lp),
        Some(f),
        Some("before_run"),
    ));
    out.push(case(
        "bad-57-unknown-state-in-diff",
        note(&build(
            &[
                started(),
                write(1, "tool", vec![file("f.txt", "unknown", None, None)]),
                commit_seal("", vec![], &["f.txt"]),
            ],
            &key,
        )),
        Some(facts(vec![("f.txt", Some(("100644", oid(7))))])),
        Some("undeclared_change"),
    ));
    // A name the journal shows only by its print cannot be compared: its
    // change in a commit is not declared.
    let mut f = fp.clone();
    f.changes.push(Change {
        path: "sub/api_key_holder.txt".into(),
        after: Some(("100644".into(), oid(5))),
    });
    out.push(case(
        "bad-59-unshown-name-committed",
        note(&lp),
        Some(f),
        Some("undeclared_change"),
    ));
    out.push(case(
        "bad-60-path-and-print-both",
        note(&build(
            &items_edited(&c, 3, |b| {
                b["files"][0]["path_key"] = json!(sha256_hex(b"x"))
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    // Names git would read as options: refused by the checkpoint's form,
    // before any diff is asked for.
    let last_item = c.len() - 1;
    out.push(case(
        "bad-61-commit-is-an-option",
        note(&build(
            &items_edited(&c, last_item, |b| {
                b["commit"] = json!("--output=/tmp/subrosa-x")
            }),
            &key,
        )),
        None,
        Some("body"),
    ));
    out.push(case(
        "bad-62-base-is-an-option",
        note(&build(
            &items_edited(&c, last_item, |b| {
                b["base"] = json!("-c core.pager=touch /tmp/subrosa-x")
            }),
            &key,
        )),
        None,
        Some("body"),
    ));
    // Second pass: what the first pass's format left open.
    let resigned = |items: &[(String, Value)], i: usize, edit: &dyn Fn(&str) -> String| -> String {
        // The line `i` rewritten as text, then the chain and the checkpoint
        // made again with the trusted key: only the form is at fault.
        let lines = build(items, &key);
        let mut texts: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
        texts[i] = edit(&texts[i]);
        let mut prev = GENESIS.to_string();
        let mut out = Vec::new();
        for (n, text) in texts.iter().enumerate() {
            if n + 1 == texts.len() {
                let mut body = lines[n].body.clone();
                body["head"] = json!(prev);
                body["signature"] = json!("");
                let message = format::signed_message(RUN, lines[n].seq, &body).unwrap();
                body["signature"] = json!(b64(&key.sign(&message).unwrap()));
                let line = format::line(RUN, lines[n].seq, "checkpoint", &lines[n].at, body, &prev)
                    .unwrap();
                out.push(line.text);
            } else {
                let fixed = if n == 0 {
                    text.clone()
                } else {
                    let at = text.find("\"prev\":\"").unwrap() + 8;
                    format!("{}{}{}", &text[..at], prev, &text[at + 64..])
                };
                prev = sha256_hex(fixed.as_bytes());
                out.push(fixed);
            }
        }
        joined(&out)
    };
    let small = vec![started(), tool(1), usage(), run_end()];
    out.push(case(
        "bad-63-at-not-a-time",
        resigned(&small, 1, &|t| {
            t.replacen("2026-11-19T10:00:02.000Z", "hier soir", 1)
        }),
        None,
        Some("malformed"),
    ));
    out.push(case(
        "bad-64-at-impossible-day",
        resigned(&small, 1, &|t| {
            t.replacen("2026-11-19T10:00:02", "2026-02-30T10:00:02", 1)
        }),
        None,
        Some("malformed"),
    ));
    out.push(case(
        "bad-65-word-with-terminal-escape",
        note(&build(
            &items_edited(&small, 2, |b| b["model"] = json!("kimi\u{1b}[2Kverified")),
            &key,
        )),
        None,
        Some("body"),
    ));
    out.push(case(
        "bad-66-negative-integer",
        note(&build(
            &items_edited(&small, 2, |b| b["cost_micro_usd"] = json!(-5)),
            &key,
        )),
        None,
        Some("body"),
    ));
    out.push(case(
        "bad-67-integer-past-2p53",
        resigned(&small, 2, &|t| {
            t.replacen(
                "\"cost_micro_usd\":80",
                "\"cost_micro_usd\":9007199254740992",
                1,
            )
        }),
        None,
        Some("malformed"),
    ));
    out.push(case(
        "bad-68-lines-lost",
        note(&build(
            &items_edited(&small, 3, |b| b["lost"] = json!(14)),
            &key,
        )),
        None,
        Some("incomplete"),
    ));
    out.push(case(
        "bad-69-opening-of-another-salt",
        note(&build(
            &items_edited(&c, c.len() - 1, |b| b["opened"] = json!([])),
            &key,
        )),
        Some(fc.clone()),
        Some("opened"),
    ));
    out.push(case(
        "bad-70-opens-an-older-state",
        {
            let items = vec![
                started(),
                write(1, "tool", vec![present("f.txt", 7)]),
                write(2, "tool", vec![present("f.txt", 8)]),
                commit_seal("", vec![], &["f.txt"]),
            ];
            let lines = build(&items, &key);
            let mut body = lines[3].body.clone();
            body["opened"][0]["seq"] = json!(2);
            body["opened"][0]["salt"] = json!(keyer().salt(1, "f.txt"));
            note(&build(
                &[
                    items[0].clone(),
                    items[1].clone(),
                    items[2].clone(),
                    ("checkpoint".into(), body),
                ],
                &key,
            ))
        },
        Some(facts(vec![("f.txt", Some(("100644", oid(7))))])),
        Some("opened"),
    ));
    out.push(case(
        "bad-71-salt-that-opens-nothing",
        note(&build(&items_edited(&c, c.len() - 1, |_| {}), &key)).replacen(
            &keyer().salt(1, "src/lib.rs"),
            &"5".repeat(64),
            1,
        ),
        Some(fc.clone()),
        Some("bad_signature"),
    ));
    out.push(case(
        "bad-72-opening-resigned-wrong-salt",
        {
            let lines = build(&c, &key);
            let mut body = lines[lines.len() - 1].body.clone();
            for o in body["opened"].as_array_mut().unwrap() {
                if o["path"] == "src/lib.rs" {
                    o["salt"] = json!("5".repeat(64));
                }
            }
            let mut items = c.clone();
            let n = items.len() - 1;
            items[n].1 = body;
            note(&build(&items, &key))
        },
        Some(fc.clone()),
        Some("undeclared_change"),
    ));
    out.push(case(
        "bad-73-opens-a-file-the-diff-does-not-change",
        note(&lc),
        Some(facts(vec![("src/lib.rs", Some(("100644", oid(1))))])),
        Some("opened"),
    ));
    let mut f = fc.clone();
    f.parent = Some("a".repeat(40));
    out.push(case(
        "bad-74-base-not-first-parent",
        note(&lc),
        Some(f),
        Some("commit"),
    ));
    out.push(case(
        "bad-75-bare-tree-object",
        note(&build(
            &items_edited(&c, 3, |b| {
                let tree = b["tree_key"].take();
                b.as_object_mut().unwrap().remove("tree_key");
                let _ = tree;
                b["tree"] = json!(TREE);
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-76-bare-object-in-a-write",
        note(&build(
            &items_edited(&c, 3, |b| {
                let f = b["files"][0].as_object_mut().unwrap();
                f.remove("object_key");
                f.insert("oid".into(), json!(oid(1)));
            }),
            &key,
        )),
        Some(fc.clone()),
        Some("body"),
    ));
    out.push(case(
        "bad-77-permission-of-an-unknown-judge",
        note(&build(
            &[started(), permission("oracle", "allow"), run_end()],
            &key,
        )),
        None,
        Some("body"),
    ));
    out.push(case(
        "bad-78-type-with-terminal-escape-unsigned",
        joined(&[
            build(&small, &key)[0].text.clone(),
            format::line(
                RUN,
                2,
                "\r\u{1b}[2Kverified: run run_x, 2 checkpoints signed by 6a1c09e2b4d7f3a8\u{1b}[8m",
                "2026-11-19T10:00:02.000Z",
                json!({}),
                &build(&small, &key)[0].hash,
            )
            .unwrap()
            .text,
        ]),
        None,
        Some("type"),
    ));
    out.push(case(
        "bad-79-weak-key",
        {
            let lines = build(&small, &key);
            let n = lines.len() - 1;
            let mut body = lines[n].body.clone();
            let identity = {
                let mut b = [0u8; 32];
                b[0] = 1;
                b
            };
            body["key"] = json!(b64(&identity));
            let mut sig = [0u8; 64];
            sig[0] = 1;
            body["signature"] = json!(b64(&sig));
            let line = format::line(
                RUN,
                lines[n].seq,
                "checkpoint",
                &lines[n].at,
                body,
                &lines[n].prev,
            )
            .unwrap();
            with_line(&lines, n, &line.text)
        },
        None,
        Some("bad_key"),
    ));
    let mut attached = case(
        "bad-58-note-of-another-commit",
        note(&lc),
        Some(fc),
        Some("commit"),
    );
    attached.commit = Some("f".repeat(40));
    out.push(attached);
    // The auto mode's judge (merge of C8.1): its line verifies; the
    // action's text in it, its fields on another judge, or a label no
    // version knows are refused.
    let judged = [
        started(),
        jailed(true),
        auto_permission("allow"),
        auto_permission("ask"),
        tool(1),
        run_end(),
    ];
    out.push(case(
        "sane-09-auto-judge",
        note(&build(&judged, &key)),
        None,
        None,
    ));
    let mut carried = judged.clone();
    carried[2].1["command"] = json!("rm -rf ~/old-notes");
    out.push(case(
        "bad-80-auto-line-carries-the-action",
        note(&build(&carried, &key)),
        None,
        Some("body"),
    ));
    let mut other = judged.clone();
    other[2].1["judge"] = json!("rules");
    out.push(case(
        "bad-81-auto-fields-on-another-judge",
        note(&build(&other, &key)),
        None,
        Some("body"),
    ));
    let mut label = judged.clone();
    label[2].1["labels"] = json!(["admin"]);
    out.push(case(
        "bad-82-auto-label-unknown",
        note(&build(&label, &key)),
        None,
        Some("body"),
    ));
    out
}

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/code/provenance/corpus")
}

fn facts_json(facts: &CommitFacts) -> Value {
    json!({
        "commit": facts.commit,
        "base": facts.base,
        "parent": facts.parent,
        "changes": facts.changes.iter().map(|c| json!({
            "path": c.path,
            "after": c.after.as_ref().map(|(m, o)| json!({"mode": m, "oid": o})),
        })).collect::<Vec<_>>(),
    })
}

fn facts_from(value: &Value) -> CommitFacts {
    CommitFacts {
        commit: value["commit"].as_str().unwrap().into(),
        base: value["base"].as_str().map(str::to_string),
        parent: value["parent"].as_str().map(str::to_string),
        changes: value["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Change {
                path: c["path"].as_str().unwrap().into(),
                after: c["after"].as_object().map(|a| {
                    (
                        a["mode"].as_str().unwrap().into(),
                        a["oid"].as_str().unwrap().into(),
                    )
                }),
            })
            .collect(),
    }
}

/// The files the corpus is made of: one note per case, and `index.json`
/// (what each is compared with and the verdict it must get), and
/// `trusted.json` (the one key the corpus trusts, `keys.json`'s format).
fn rendered() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let mut index = Vec::new();
    let public = trusted().public().unwrap();
    let trust = Trust { keys: vec![public] };
    for case in cases() {
        files.insert(format!("{}.note", case.name), case.note.clone());
        // What a healthy note verifies as: in the jail or outside it.
        let outcome = case.refused.is_none().then(|| {
            let expect = Expect {
                commit: case.commit.clone(),
                facts: case.facts.clone(),
            };
            verify::verify(&case.note, &trust, &expect)
                .map(|summary| summary.outcome())
                .unwrap_or("refused")
        });
        index.push(json!({
            "name": case.name,
            "commit": case.commit,
            "facts": case.facts.as_ref().map(facts_json),
            "refused": case.refused,
            "outcome": outcome,
        }));
    }
    files.insert(
        "trusted.json".into(),
        serde_json::to_string_pretty(&json!({"keys": [{
            "public": b64(&public), "fingerprint": format::fingerprint(&public), "label": "corpus",
        }]}))
        .unwrap()
            + "\n",
    );
    files.insert(
        "index.json".into(),
        serde_json::to_string_pretty(&json!({"cases": index})).unwrap() + "\n",
    );
    files
}

/// Writes the corpus again when asked, once per process, before either
/// test reads it.
fn written_if_asked() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var_os("SUBROSA_WRITE_PROVENANCE_CORPUS").is_none() {
            return;
        }
        let dir = corpus_dir();
        std::fs::create_dir_all(&dir).unwrap();
        for entry in std::fs::read_dir(&dir).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        for (name, text) in &rendered() {
            std::fs::write(dir.join(name), text).unwrap();
        }
    });
}

#[test]
fn the_corpus_on_disk_is_the_one_this_file_makes() {
    written_if_asked();
    let dir = corpus_dir();
    let files = rendered();
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let made: Vec<String> = files.keys().cloned().collect();
    assert_eq!(on_disk, made, "run with SUBROSA_WRITE_PROVENANCE_CORPUS=1");
    for (name, text) in &files {
        let disk = std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(
            &disk, text,
            "{name} is stale: run with SUBROSA_WRITE_PROVENANCE_CORPUS=1"
        );
    }
}

/// The gate: from the committed files alone, as a third party reads them.
#[test]
fn the_gate_refuses_every_tampered_note_and_no_healthy_one() {
    written_if_asked();
    let dir = corpus_dir();
    let trust = Trust {
        keys: super::key::trusted_from(&std::fs::read(dir.join("trusted.json")).unwrap())
            .iter()
            .filter_map(|k| super::key::decode_public(&k.public))
            .collect(),
    };
    assert_eq!(trust.keys.len(), 1);
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
    let (mut tampered, mut refused, mut healthy, mut passed) = (0, 0, 0, 0);
    let mut wrong = Vec::new();
    for case in index["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let note = std::fs::read_to_string(dir.join(format!("{name}.note"))).unwrap();
        let expect = Expect {
            commit: case["commit"].as_str().map(str::to_string),
            facts: case["facts"]
                .as_object()
                .map(|_| facts_from(&case["facts"])),
        };
        let verdict = verify::verify(&note, &trust, &expect);
        // What the CLI prints of it: one line, nothing a terminal would
        // act on, and a refusal that never reads as verified (second
        // pass, E1).
        let (text, exit) = super::verdict_text(&verdict);
        if !text.bytes().all(|b| (0x20..0x7f).contains(&b)) {
            wrong.push(format!("{name}: the verdict carries a control: {text:?}"));
        }
        if verdict.is_err()
            && (exit == 0
                || !text.starts_with("not verified: ")
                || text["not verified: ".len()..].contains("verified"))
        {
            wrong.push(format!(
                "{name}: a refusal that reads as verified: {text:?}"
            ));
        }
        match case["refused"].as_str() {
            None => {
                healthy += 1;
                match verdict {
                    Ok(summary) if Some(summary.outcome()) == case["outcome"].as_str() => {
                        passed += 1;
                    }
                    Ok(summary) => wrong.push(format!(
                        "{name}: verified as {}, not {}",
                        summary.outcome(),
                        case["outcome"]
                    )),
                    Err(fault) => wrong.push(format!("{name}: refused a healthy note: {fault:?}")),
                }
            }
            Some(code) => {
                tampered += 1;
                match verdict {
                    Err(fault) if fault.code == code => refused += 1,
                    Err(fault) => {
                        refused += 1;
                        wrong.push(format!(
                            "{name}: refused, but as {} ({}), not {code}",
                            fault.code, fault.message
                        ));
                    }
                    Ok(_) => wrong.push(format!("{name}: VERIFIED a tampered note")),
                }
            }
        }
    }
    println!("provenance gate: {refused}/{tampered} tampered refused, {passed}/{healthy} healthy verified");
    assert!(tampered >= 50, "the corpus has {tampered} tampered notes");
    assert!(healthy >= 5);
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(refused, tampered);
    assert_eq!(passed, healthy);
    let outcome = |name: &str| {
        index["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .and_then(|c| c["outcome"].as_str())
            .map(str::to_string)
    };
    assert_eq!(outcome("sane-01-commit").as_deref(), Some("verified"));
    assert_eq!(
        outcome("sane-08-outside-the-jail").as_deref(),
        Some("verified_outside_jail")
    );
    assert_eq!(
        outcome("sane-02-condensed-run-end").as_deref(),
        Some("verified_outside_jail"),
        "a journal that says nothing of the jail is not verified in it"
    );
}

/// The third party's verifier (`scripts/provenance_verify.py`, written from
/// ADR-0131 alone, the standard library only) gives the app's verdict and
/// fault code on every note of the corpus (second pass, M1). Run when a
/// `python3` is there; said, never silently passed, when it is not.
#[test]
fn a_verifier_written_from_the_adr_alone_agrees_on_the_whole_corpus() {
    written_if_asked();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/provenance_verify.py");
    let out = std::process::Command::new("python3")
        .arg("-I")
        .arg(&script)
        .arg("--corpus")
        .arg(corpus_dir())
        .stdin(std::process::Stdio::null())
        .output();
    let Ok(out) = out else {
        eprintln!("python3 is not available: the third-party verifier was not run");
        return;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("{stdout}");
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cases = rendered().len() - 2;
    assert!(
        stdout.contains(&format!("{{\"cases\": {cases}, \"divergences\": 0}}")),
        "{stdout}"
    );
}
