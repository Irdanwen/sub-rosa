//! Everything a received bundle must pass before anything of it runs
//! (ADR-0143, decision 2). In order, the first failure being the refusal:
//!
//! 1. the key, then every chunk (`envelope`);
//! 2. the manifest's shape and its signature, by a key the recipient
//!    trusts (`--signer`, `--trusted`, or this device's own);
//! 3. the journal is the one the manifest names, of the same run;
//! 4. the base: the git bundle the manifest names, holding the base commit
//!    it names;
//! 5. the expected diff: the one the manifest names, which rebuilds from
//!    the base the very commit the journal's checkpoint signs;
//! 6. the journal itself, by C8.2's verifier: its chain, its signature, and
//!    the expected commit's diff against what it recorded, file by file;
//! 7. the completions: each the one the manifest names, none missing.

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
}

/// The verifier's faults that mean the expected diff and the journal
/// disagree (the comparison of ADR-0131's `compare`).
const DIFF_FAULTS: &[&str] = &["undeclared_change", "opened", "before_run", "commit"];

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

    // The journal, as the manifest names it.
    let journal = &contents.journal;
    let lines = format::split_note(journal).map_err(|(_, why)| {
        Refusal::new(
            "journal",
            format!("The bundle's journal is not a note: {}.", why.0),
        )
    })?;
    let last = lines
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
        || lines.len() as u64 != manifest.journal_lines
    {
        return Err(Refusal::new(
            "journal",
            "The bundle's journal is not the one its signed manifest names: it was changed.",
        ));
    }

    // The base.
    let bundle_bytes = format::unb64(&contents.git_bundle)
        .filter(|bytes| format::sha256_hex(bytes) == manifest.git_bundle_sha256)
        .ok_or_else(|| {
            Refusal::new(
                "base",
                "The bundle's base is not the one its signed manifest names: it was changed.",
            )
        })?;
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

    // The expected diff rebuilds the commit the journal signs.
    let patch = format::unb64(&contents.patch)
        .filter(|bytes| format::sha256_hex(bytes) == manifest.patch_sha256)
        .ok_or_else(|| {
            Refusal::new("expected_diff", "The bundle's expected diff is not the one its signed manifest names: it was changed.")
        })?;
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

    // The journal, verified: its chain, its signature, and the diff.
    let summary = verify::verify_with(journal, trust, Some(rebuilt.clone()), |commit, named| {
        if commit != rebuilt || named != Some(base.as_str()) {
            return None;
        }
        let repo = crate::code::git_panel::git::Repo::open(&repo, None).ok()?;
        crate::code::provenance::export::facts(&repo, commit, named).ok()
    })
    .map_err(|fault| {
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
    })?;
    if summary.run != manifest.run || !summary.keys.contains(&format::fingerprint(&public)) {
        return Err(Refusal::new(
            "other_run",
            "The bundle's journal is not signed by its manifest's signer for its run.",
        ));
    }

    // The completions.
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
    Ok(Opened {
        bundle,
        manifest,
        completions,
        summary,
        git_bundle,
    })
}
