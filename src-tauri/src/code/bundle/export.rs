//! Making a bundle of a finished run (ADR-0143).
//!
//! 1. The run's step 0 and last step, read from its shadow store, become two
//!    trees of a scratch repository: the secret files left out (C3.5's
//!    list), every text scrubbed ([`super::scrub`]). The base commit and the
//!    expected commit are written by hand ([`super::git::commit_text`]), so
//!    the recipient computes the same names.
//! 2. The run's journal is closed by a `commit` checkpoint on the expected
//!    commit (ADR-0131's `seal_commit`): the verifier then compares that
//!    commit's diff with what the journal recorded, file by file. A file the
//!    run changed and the scrub would alter is refused here: its object
//!    would no longer be the one the journal committed to.
//! 3. The completions, scrubbed; the print of the environment; the
//!    manifest, signed with the same key; the whole sealed under a new key.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::contents::{Contents, Manifest};
use super::environment::{self, Environment};
use super::git::{self, File};
use super::record::{self, Completion, Kind};
use super::scrub::Scrubber;
use super::{BundleKey, Refusal, Scratch};
use crate::code::provenance::{export as note_export, format, journal, key::DeviceKey};
use crate::code::rules::secret_names;

/// The most a base or an expected tree may weigh, in bytes.
pub const MAX_TREE_BYTES: u64 = 200 * 1024 * 1024;

/// A bundle made.
pub struct Shared {
    pub bundle: String,
    pub file: Vec<u8>,
    pub key: BundleKey,
    pub manifest: Manifest,
}

/// What the two trees became in the scratch repository.
struct Built {
    base: String,
    expected: String,
    patch: Vec<u8>,
    git_bundle: Vec<u8>,
    withheld: Vec<String>,
    scrubbed: Vec<String>,
    lockfiles: Vec<(String, String)>,
    scrub: Scrubber,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The files of `tree` a bundle carries: the secret files left out (named
/// in `withheld`), each text scrubbed; `changed` the files the run changed,
/// which the scrub must leave as they are.
fn carried(
    store: &crate::code::timeline::Store,
    tree: &str,
    scrub: &Scrubber,
    changed: &std::collections::BTreeSet<String>,
    withheld: &mut Vec<String>,
    scrubbed: &mut Vec<String>,
) -> Result<Vec<File>, Refusal> {
    let mut files = Vec::new();
    let mut weight = 0u64;
    for (path, entry) in store.list(tree)? {
        if secret_names::is_secret_path(Path::new(&path))
            || !matches!(entry.mode.as_str(), "100644" | "100755" | "120000")
        {
            if !withheld.contains(&path) {
                withheld.push(path);
            }
            continue;
        }
        let bytes = store.blob(&entry.sha)?;
        weight += bytes.len() as u64;
        if weight > MAX_TREE_BYTES {
            return Err(Refusal::new(
                "too_large",
                "The run's folder weighs more than 200 MiB: it cannot be shared as a bundle.",
            ));
        }
        let kept = match std::str::from_utf8(&bytes) {
            Ok(text) => scrub.text(text).into_bytes(),
            Err(_) => {
                if scrub.changes(&String::from_utf8_lossy(&bytes)) {
                    return Err(Refusal::new(
                        "private_binary",
                        format!(
                            "{} is a binary file that holds a token, a secret's value or this folder's path: the bundle cannot carry it.",
                            format::quoted(&path)
                        ),
                    ));
                }
                bytes.clone()
            }
        };
        if kept != bytes {
            if changed.contains(&path) {
                return Err(Refusal::new(
                    "private_change",
                    format!(
                        "{}, which the run changed, holds a token, a secret's value or this folder's path: the bundle cannot carry it as it is and keep the journal verifiable. Remove it from the file, or share the run another way.",
                        format::quoted(&path)
                    ),
                ));
            }
            if !scrubbed.contains(&path) {
                scrubbed.push(path.clone());
            }
        }
        files.push(File {
            path,
            mode: entry.mode,
            bytes: kept,
        });
    }
    Ok(files)
}

fn build(
    data_dir: &Path,
    folder: &Path,
    first: &str,
    last: &str,
    work: &Path,
) -> Result<Built, Refusal> {
    let store =
        crate::code::timeline::Store::open(&crate::code::timeline::store_root(data_dir), folder)?;
    let before = store.list(first)?;
    let after = store.list(last)?;
    let mut changed = std::collections::BTreeSet::new();
    for (path, entry) in &after {
        if before.get(path) != Some(entry) {
            changed.insert(path.clone());
        }
    }
    // The secret files' values, looked for everywhere else.
    let mut values = Vec::new();
    for entries in [&before, &after] {
        for (path, entry) in entries {
            if secret_names::is_secret_path(Path::new(path)) {
                if let Ok(bytes) = store.blob(&entry.sha) {
                    values.extend(crate::code::rules::secret_values::values_of(
                        Path::new(path),
                        &String::from_utf8_lossy(&bytes),
                    ));
                }
            }
        }
    }
    let scrub = Scrubber::new(folder, home().as_deref()).with_secrets(values);
    let (mut withheld, mut scrubbed) = (Vec::new(), Vec::new());
    let base_files = carried(
        &store,
        first,
        &scrub,
        &changed,
        &mut withheld,
        &mut scrubbed,
    )?;
    let final_files = carried(&store, last, &scrub, &changed, &mut withheld, &mut scrubbed)?;
    git::init(work).map_err(|m| Refusal::new("git", m))?;
    let base_tree = git::write_tree(work, &base_files).map_err(|m| Refusal::new("git", m))?;
    let base = git::write_commit(work, &base_tree, None, "subrosa-bundle/1 base")
        .map_err(|m| Refusal::new("git", m))?;
    let final_tree = git::write_tree(work, &final_files).map_err(|m| Refusal::new("git", m))?;
    let expected = git::write_commit(work, &final_tree, Some(&base), "subrosa-bundle/1 expected")
        .map_err(|m| Refusal::new("git", m))?;
    git::set_ref(work, git::BASE_REF, &base).map_err(|m| Refusal::new("git", m))?;
    let patch = git::patch(work, &base, &expected).map_err(|m| Refusal::new("git", m))?;
    let file = work.join("base.bundle");
    git::bundle(work, &file).map_err(|m| Refusal::new("git", m))?;
    let git_bundle = std::fs::read(&file).map_err(|e| Refusal::new("io", e.to_string()))?;
    withheld.sort();
    scrubbed.sort();
    // A name the verifier would refuse is counted, never written.
    withheld.retain(|p| crate::code::provenance::verify::plain_relative(p));
    scrubbed.retain(|p| crate::code::provenance::verify::plain_relative(p));
    Ok(Built {
        base,
        expected,
        patch,
        git_bundle,
        withheld,
        scrubbed,
        lockfiles: environment::lockfiles(&base_files),
        scrub,
    })
}

/// Every turn has its opening message, and the completions are complete.
fn turns_of(completions: &[Completion]) -> Result<u32, Refusal> {
    let turns = completions.iter().map(|c| c.turn).max().unwrap_or(0);
    for turn in 1..=turns {
        let opened = completions
            .iter()
            .find(|c| c.turn == turn && c.kind == Kind::Main);
        if opened.and_then(|c| c.prompt.as_ref()).is_none() {
            return Err(Refusal::new(
                "not_recorded",
                format!("The message that opened turn {turn} of this run was not recorded, so it cannot be replayed."),
            ));
        }
    }
    if turns == 0 {
        return Err(Refusal::new(
            "not_recorded",
            "This run recorded no turn of the agent.",
        ));
    }
    Ok(turns)
}

/// Makes the bundle of `run_id`, signed by `key`.
pub async fn export(data_dir: &Path, run_id: &str, key: &dyn DeviceKey) -> Result<Shared, Refusal> {
    let pool = crate::code::runs::open_pool(data_dir).await?;
    journal::require_locks(&pool).await?;
    let run = crate::code::runs::get(&pool, run_id)
        .await?
        .ok_or_else(|| Refusal::new("no_run", "There is no run of that id here."))?;
    if run.engine != "hermes" {
        return Err(Refusal::new(
            "engine",
            "Only a run of Sub Rosa's own agent can be shared as a bundle: an external engine's answers are not recorded.",
        ));
    }
    if run.status == "running" {
        return Err(Refusal::new(
            "running",
            "This run is still running: share it once it has ended.",
        ));
    }
    journal::settle(run_id).await;
    let steps = crate::code::runs::steps(&pool, run_id).await?;
    let (Some(first), Some(last)) = (
        steps.iter().min_by_key(|s| s.n),
        steps.iter().max_by_key(|s| s.n),
    ) else {
        return Err(Refusal::new(
            "no_steps",
            "This run has no timeline (a plan run changes nothing): there is nothing to replay.",
        ));
    };
    let completions =
        record::load(data_dir, run_id).map_err(|m| Refusal::new("not_recorded", m))?;
    let turns = turns_of(&completions)?;
    let facts = environment::load_facts(data_dir, run_id).unwrap_or_default();
    let folder = PathBuf::from(&run.folder);
    let scratch = Scratch::new(data_dir)?;
    let built = {
        let (data, folder, first, last, work) = (
            data_dir.to_path_buf(),
            folder.clone(),
            first.tree.clone(),
            last.tree.clone(),
            scratch.path().to_path_buf(),
        );
        tokio::task::spawn_blocking(move || build(&data, &folder, &first, &last, &work))
            .await
            .map_err(|e| Refusal::new("failed", e.to_string()))??
    };
    let repo_facts = {
        let (work, base, expected) = (
            scratch.path().to_path_buf(),
            built.base.clone(),
            built.expected.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let repo = crate::code::git_panel::git::Repo::open(&work, None)?;
            note_export::facts(&repo, &expected, Some(&base))
        })
        .await
        .map_err(|e| Refusal::new("failed", e.to_string()))??
    };
    let start = note_export::start_reader(&pool, data_dir, run_id, &folder).await;
    let lines = note_export::seal_commit(&pool, run_id, &repo_facts, "", key, start)
        .await
        .map_err(|e| Refusal::new("journal", e.message))?;
    let note = format::render_note(&lines);
    note_export::checked_with(&note, &folder, &folder, home().as_deref())
        .map_err(|e| Refusal::new("private_journal", e.message))?;
    let head = lines
        .last()
        .map(|line| line.hash.clone())
        .ok_or_else(|| Refusal::new("journal", "The run's journal is empty."))?;

    let mut texts = Vec::with_capacity(completions.len());
    for completion in &completions {
        let scrubbed = completion.scrubbed(&built.scrub);
        texts.push(
            serde_json::to_string(&scrubbed)
                .map_err(|_| Refusal::new("malformed", "A completion cannot be written."))?,
        );
    }
    let model = run.model.clone().unwrap_or_default();
    let env = Environment {
        os: environment::os(),
        runtime: crate::hermes_bridge::headless::runtime_pin(),
        sandbox: facts.sandbox.clone(),
        tools: environment::tool_versions(
            &environment::launched(&completions),
            data_dir,
            &[&folder],
        ),
        lockfiles: built.lockfiles.clone(),
        mode: run.mode.clone(),
        approvals: facts.approvals.clone(),
        trusted: facts.trusted,
        rules: facts.rules.clone(),
    };
    let public = key
        .public()
        .map_err(|e| Refusal::new("key_unavailable", e.message))?;
    let bundle = super::new_bundle_id();
    let manifest = Manifest {
        v: 1,
        bundle: bundle.clone(),
        run: run_id.to_string(),
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        engine: run.engine.clone(),
        mode: run.mode.clone(),
        model,
        context_length: facts.context_length,
        journal_head: head,
        journal_lines: lines.len() as u64,
        journal_sha256: format::sha256_hex(note.as_bytes()),
        base: built.base.clone(),
        expected: built.expected.clone(),
        git_bundle_sha256: format::sha256_hex(&built.git_bundle),
        patch_sha256: format::sha256_hex(&built.patch),
        completions: texts
            .iter()
            .map(|t| format::sha256_hex(t.as_bytes()))
            .collect(),
        turns,
        env,
        withheld: built.withheld.clone(),
        scrubbed: built.scrubbed.clone(),
        signer: format::b64(&public),
    };
    let signature = manifest.sign(key)?;
    let contents = Contents {
        v: 1,
        manifest: manifest.canonical()?,
        signature,
        journal: note,
        git_bundle: format::b64(&built.git_bundle),
        patch: format::b64(&built.patch),
        completions: texts,
    };
    let clear = zeroize::Zeroizing::new(contents.to_bytes()?);
    let bundle_key = BundleKey::generate();
    let file = super::envelope::seal(&bundle_key, &bundle, &clear)?;
    Ok(Shared {
        bundle,
        file,
        key: bundle_key,
        manifest,
    })
}

/// The tools a manifest's environment names, by name.
#[must_use]
pub fn tools_of(env: &Environment) -> BTreeMap<String, String> {
    env.tools.iter().cloned().collect()
}
