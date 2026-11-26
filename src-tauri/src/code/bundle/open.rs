//! Everything a received bundle must pass before anything of it runs
//! (ADR-0143, decision 2). In order, the first failure being the refusal:
//!
//! 1. the key, then every chunk (`envelope`, sizes bounded first);
//! 2. the manifest's shape and its signature, by a key the recipient
//!    trusts (`--signer`, `--trusted`, or this device's own);
//! 3. the journal is the one the manifest names, of the same run, and,
//!    by C8.2's verifier before any git runs, chained and signed by that
//!    same key alone, closed on the base and the expected commit the
//!    manifest names;
//! 4. the answers: exactly the `completion` lines that close the journal,
//!    one for one, byte for byte, in order, the turns the journal's;
//! 5. the base: the git bundle the manifest names, the base commit and
//!    nothing else (no other reference, no other object);
//! 6. the expected diff: the one the manifest names, which rebuilds from
//!    the base the very commit the checkpoint signs, and whose files the
//!    journal recorded (C8.2's comparison).

use std::path::Path;

use super::contents::{Contents, Manifest};
use super::envelope::{self, BundleKey};
use super::git;
use super::record::{Completion, Kind};
use super::Refusal;
use crate::code::provenance::format;
use crate::code::provenance::verify::{self, Summary, Trust};

/// A bundle that passed.
#[derive(Debug)]
pub struct Opened {
    pub bundle: String,
    pub manifest: Manifest,
    pub completions: Vec<Completion>,
    pub summary: Summary,
    /// The git bundle of the base, written in the work folder.
    pub git_bundle: std::path::PathBuf,
    /// The base's files named like git hooks (third pass, É2), shown as
    /// what they are: data, which no git of Sub Rosa ever runs.
    pub hooks_in_base: Vec<String>,
}

/// The verifier's faults that mean the expected diff and the journal
/// disagree (the comparison of ADR-0131's `compare`).
const DIFF_FAULTS: &[&str] = &["undeclared_change", "opened", "before_run", "commit"];

/// The most answers a bundle may hold.
pub const MAX_COMPLETIONS: usize = 20_000;

fn journal_refusal(fault: &crate::code::provenance::verify::Fault) -> Refusal {
    let code = if DIFF_FAULTS.contains(&fault.code) {
        "diff_vs_journal"
    } else {
        "journal"
    };
    Refusal::new(
        code,
        format!(
            "The bundle's journal does not verify (line {}, {}): {}.",
            fault.line, fault.code, fault.message
        ),
    )
}

/// The `completion` lines that close the journal (right before its last
/// checkpoint), and whether the journal names any call or completion
/// elsewhere.
fn closing_completions(lines: &[format::Line]) -> (Vec<&format::Line>, bool) {
    let mut block = Vec::new();
    let end = lines.len().saturating_sub(1);
    let mut at = end;
    while at > 0 && lines[at - 1].kind == "completion" {
        at -= 1;
    }
    block.extend(lines[at..end].iter());
    let names_calls = lines[..at]
        .iter()
        .any(|l| matches!(l.kind.as_str(), "tool.call" | "model.usage"));
    (block, names_calls)
}

/// The answers are those the journal closes on (M3).
fn bound(
    lines: &[format::Line],
    completions: &[Completion],
    texts: &[String],
    turns: u32,
) -> Result<(), Refusal> {
    use serde_json::Value;
    let (block, names_calls) = closing_completions(lines);
    if block.is_empty() {
        return Err(Refusal::new(
            "response_missing",
            if names_calls || !completions.is_empty() {
                "The bundle's journal does not bind its model answers (a run recorded before this version, or answers removed): it cannot be replayed."
            } else {
                "The bundle holds no model answer: there is nothing to replay."
            },
        ));
    }
    if block.len() != completions.len() {
        return Err(Refusal::new(
            "response_missing",
            format!(
                "The journal names {} model answers and the bundle holds {}: some were removed or added.",
                block.len(),
                completions.len()
            ),
        ));
    }
    let mut most = 0u64;
    for (index, ((line, completion), text)) in block.iter().zip(completions).zip(texts).enumerate()
    {
        let body = &line.body;
        let n = body.get("n").and_then(Value::as_u64);
        let turn = body.get("turn").and_then(Value::as_u64);
        most = most.max(turn.unwrap_or(0));
        let kind = match completion.kind {
            super::record::Kind::Main => "main",
            super::record::Kind::Aux => "aux",
        };
        let calls: Vec<(String, String)> = completion
            .tool_calls
            .iter()
            .map(|c| {
                (
                    super::export::tool_word(&c.name),
                    format::sha256_hex(c.arguments.as_bytes()),
                )
            })
            .collect();
        let named: Vec<(String, String)> = body
            .get("calls")
            .and_then(Value::as_array)
            .map(|calls| {
                calls
                    .iter()
                    .map(|c| {
                        (
                            c.get("tool")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            c.get("args")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if n != Some(index as u64 + 1)
            || turn != Some(u64::from(completion.turn))
            || body.get("kind").and_then(Value::as_str) != Some(kind)
            || body.get("answer").and_then(Value::as_str)
                != Some(format::sha256_hex(text.as_bytes()).as_str())
            || named != calls
        {
            return Err(Refusal::new(
                "response_altered",
                format!(
                    "Model answer {} is not the one the signed journal records.",
                    index + 1
                ),
            ));
        }
    }
    if u64::from(turns) != most {
        return Err(Refusal::new(
            "response_altered",
            format!("The manifest says {turns} turns, and the journal's answers {most}."),
        ));
    }
    Ok(())
}

/// Opens and checks `file` with `key`, trusting `trust`'s keys, in `work`
/// (a scratch folder that receives the base).
pub fn open(file: &[u8], key: &BundleKey, trust: &Trust, work: &Path) -> Result<Opened, Refusal> {
    let (bundle, clear) = envelope::open(key, file)?;
    let contents = Contents::from_bytes(&clear)?;
    let manifest = contents.manifest()?;
    if manifest.bundle != bundle {
        return Err(Refusal::new(
            "other_bundle",
            "What this file holds belongs to another bundle than the one it names: it was put together from another run.",
        ));
    }
    let public = manifest.verify(&contents.signature)?;
    if !trust.keys.contains(&public) {
        return Err(Refusal::new(
            "untrusted_signer",
            format!(
                "The bundle is signed by a key you have not said you trust (fingerprint {}). Ask its sender for their provenance key (`subrosa-code provenance keys`) by another channel, and pass it with --signer.",
                format::fingerprint(&public)
            ),
        ));
    }
    if contents.completions.len() > MAX_COMPLETIONS || manifest.completions.len() > MAX_COMPLETIONS
    {
        return Err(Refusal::new(
            "too_large",
            "The bundle holds more model answers than a bundle may.",
        ));
    }

    // The journal, as the manifest names it.
    let journal = &contents.journal;
    let texts = format::split_note(journal).map_err(|(_, why)| {
        Refusal::new(
            "journal",
            format!("The bundle's journal is not a note: {}.", why.0),
        )
    })?;
    let last = texts
        .last()
        .and_then(|text| format::parse_line(text).ok())
        .ok_or_else(|| {
            Refusal::new(
                "journal",
                "The bundle's journal does not end on a line that reads.",
            )
        })?;
    if last.run != manifest.run {
        return Err(Refusal::new(
            "other_run",
            "The bundle's journal is another run's than the one its manifest names.",
        ));
    }
    if format::sha256_hex(journal.as_bytes()) != manifest.journal_sha256
        || last.hash != manifest.journal_head
        || texts.len() as u64 != manifest.journal_lines
    {
        return Err(Refusal::new(
            "journal",
            "The bundle's journal is not the one its signed manifest names: it was changed.",
        ));
    }
    // The journal alone, before any git runs (its chain, its signatures by
    // a trusted key, its closing on the base and the expected commit), and
    // one identity: the manifest's signer signed every checkpoint.
    let closing = crate::code::provenance::verify::commit_to_compare(journal, trust)
        .map_err(|fault| journal_refusal(&fault))?;
    if closing != Some((manifest.expected.clone(), Some(manifest.base.clone()))) {
        return Err(Refusal::new(
            "diff_vs_journal",
            "The journal does not close on the base and the expected commit the manifest names.",
        ));
    }
    let lines: Vec<format::Line> = texts
        .iter()
        .map(|t| format::parse_line(t))
        .collect::<Result<_, _>>()
        .map_err(|e| Refusal::new("journal", format!("A journal line does not read: {}.", e.0)))?;
    // The run the manifest describes is the one the journal started: its
    // model and its mode (a replay renders them into its runtime).
    let started = lines.iter().find(|l| l.kind == "run.started");
    let said = |field: &str| {
        started
            .and_then(|l| l.body.get(field))
            .and_then(serde_json::Value::as_str)
    };
    if said("model") != Some(manifest.model.as_str())
        || said("mode") != Some(manifest.mode.as_str())
        || manifest.context_length.is_some_and(|n| n <= 0)
    {
        return Err(Refusal::new(
            "malformed",
            "The bundle's manifest names another model or mode than the run its journal started.",
        ));
    }
    let signer = format::b64(&public);
    if lines
        .iter()
        .filter(|l| l.kind == "checkpoint")
        .any(|l| l.body.get("key").and_then(serde_json::Value::as_str) != Some(signer.as_str()))
    {
        return Err(Refusal::new(
            "other_signer",
            "The journal is signed by another key than the bundle's manifest: one identity signs both, or nothing is replayed.",
        ));
    }

    // The answers: each the one the manifest names, and the journal binds.
    if contents.completions.len() < manifest.completions.len() {
        return Err(Refusal::new(
            "response_missing",
            format!(
                "The bundle holds {} model answers where its manifest names {}: some were removed.",
                contents.completions.len(),
                manifest.completions.len()
            ),
        ));
    }
    if contents.completions.len() > manifest.completions.len() {
        return Err(Refusal::new(
            "response_altered",
            "The bundle holds model answers its manifest does not name.",
        ));
    }
    let mut completions = Vec::with_capacity(contents.completions.len());
    for (index, (text, named)) in contents
        .completions
        .iter()
        .zip(&manifest.completions)
        .enumerate()
    {
        if format::sha256_hex(text.as_bytes()) != *named {
            return Err(Refusal::new(
                "response_altered",
                format!(
                    "Model answer {} is not the one the signed manifest names: it was changed.",
                    index + 1
                ),
            ));
        }
        let completion: Completion = serde_json::from_str(text).map_err(|_| {
            Refusal::new(
                "malformed",
                format!("Model answer {} cannot be read.", index + 1),
            )
        })?;
        if completion.n as usize != index + 1 {
            return Err(Refusal::new(
                "response_missing",
                format!("Model answer {} is missing.", index + 1),
            ));
        }
        completions.push(completion);
    }
    bound(&lines, &completions, &contents.completions, manifest.turns)?;
    for turn in 1..=manifest.turns {
        if !completions
            .iter()
            .any(|c| c.turn == turn && c.kind == Kind::Main && c.prompt.is_some())
        {
            return Err(Refusal::new(
                "response_missing",
                format!("The message that opened turn {turn} is missing."),
            ));
        }
    }

    // The base: its commit and nothing else.
    let bundle_bytes = format::unb64(&contents.git_bundle)
        .filter(|bytes| format::sha256_hex(bytes) == manifest.git_bundle_sha256)
        .ok_or_else(|| {
            Refusal::new(
                "base",
                "The bundle's base is not the one its signed manifest names: it was changed.",
            )
        })?;
    // A git found jailed on the fact, or no git on the bundle's data (M12).
    git::jail_holds(work).map_err(|m| Refusal::new("no_jail", m))?;
    let git_bundle = work.join("base.bundle");
    std::fs::write(&git_bundle, &bundle_bytes).map_err(|e| Refusal::new("io", e.to_string()))?;
    let repo = work.join("check");
    git::init(&repo).map_err(|m| Refusal::new("git", m))?;
    let base = git::fetch_base(&repo, &git_bundle)
        .map_err(|m| Refusal::new("base", format!("The bundle's base cannot be read: {m}")))?;
    if base != manifest.base {
        return Err(Refusal::new(
            "base",
            "The bundle's base is not the commit its journal and manifest name.",
        ));
    }
    git::only_base(&repo, &git_bundle, &base).map_err(|m| Refusal::new("base", m))?;
    let hooks_in_base: Vec<String> = git::tree_of(&repo, &base)
        .and_then(|tree| git::list(&repo, &tree))
        .map_err(|m| Refusal::new("base", m))?
        .into_iter()
        .map(|(path, _, _)| path)
        .filter(|path| git::looks_like_a_hook(path))
        .map(|path| super::replay::visible(&path))
        .collect();

    // The expected diff rebuilds the commit the journal signs.
    let patch = format::unb64(&contents.patch)
        .filter(|bytes| format::sha256_hex(bytes) == manifest.patch_sha256)
        .ok_or_else(|| {
            Refusal::new("expected_diff", "The bundle's expected diff is not the one its signed manifest names: it was changed.")
        })?;
    // Before git applies it: it changes only files the journal's closing
    // checkpoint names, and declares no more than a folder may weigh.
    let checkpoint = &lines[lines.len() - 1].body;
    let named: std::collections::BTreeSet<String> = ["opened", "before_run"]
        .iter()
        .filter_map(|key| checkpoint.get(*key).and_then(serde_json::Value::as_array))
        .flatten()
        .filter_map(|e| {
            e.get("path")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .collect();
    let (paths, declared) = git::patch_paths(&repo, &patch).map_err(|m| {
        Refusal::new(
            "expected_diff",
            format!("The bundle's expected diff cannot be read: {m}"),
        )
    })?;
    if let Some(stray) = paths.iter().find(|p| !named.contains(*p)) {
        return Err(Refusal::new(
            "diff_vs_journal",
            format!(
                "The expected diff changes {}, which the journal's checkpoint does not name.",
                format::quoted(stray)
            ),
        ));
    }
    if declared > super::export::MAX_TREE_BYTES {
        return Err(Refusal::new(
            "too_large",
            "The bundle's expected diff declares more than a folder may weigh.",
        ));
    }
    let rebuilt = git::apply(&repo, &base, &patch)
        .and_then(|tree| git::write_commit(&repo, &tree, Some(&base), "subrosa-bundle/1 expected"))
        .map_err(|m| {
            Refusal::new(
                "expected_diff",
                format!("The bundle's expected diff does not apply to its base: {m}"),
            )
        })?;
    if rebuilt != manifest.expected {
        return Err(Refusal::new(
            "expected_diff",
            "The bundle's expected diff does not rebuild the commit its journal signs.",
        ));
    }

    // The journal in full: the expected commit's diff against its writes.
    let summary = verify::verify_with(journal, trust, Some(rebuilt.clone()), |commit, named| {
        if commit != rebuilt || named != Some(base.as_str()) {
            return None;
        }
        let repo = crate::code::git_panel::git::Repo::open(&repo, None).ok()?;
        crate::code::provenance::export::facts(&repo, commit, named).ok()
    })
    .map_err(|fault| journal_refusal(&fault))?;
    if summary.run != manifest.run
        || summary.keys.len() != 1
        || !summary.keys.contains(&format::fingerprint(&public))
    {
        return Err(Refusal::new(
            "other_signer",
            "The bundle's journal is not signed by its manifest's signer alone, for its run.",
        ));
    }
    Ok(Opened {
        bundle,
        manifest,
        completions,
        summary,
        git_bundle,
        hooks_in_base,
    })
}
