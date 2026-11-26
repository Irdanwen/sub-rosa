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
use super::scrub::{Scrubber, Secrets};
use super::{BundleKey, Refusal, Scratch};
use crate::code::provenance::{export as note_export, format, journal, key::DeviceKey};
use crate::code::rules::secret_names;

/// What the export cannot see, told to the person each time (third pass,
/// M2; ADR-0143, addendum of 2026-11-24, second).
pub const LIMIT: &str = "Read the list of files that leave before you send the bundle: a secret's value is refused raw, as JSON, percent, hex or base64, once blanks, escapes and HTML entities are taken out, and in any piece of 16 characters of it, of its hex or of its base64, but a run that encrypts or encodes a secret on purpose in another way (a hex dump in another byte order, its own cipher, compression) cannot be detected.";

/// The most a base or an expected tree may weigh, in bytes.
pub const MAX_TREE_BYTES: u64 = 200 * 1024 * 1024;

/// A bundle made.
pub struct Shared {
    pub bundle: String,
    pub file: Vec<u8>,
    pub key: BundleKey,
    pub manifest: Manifest,
    /// The files that leave, by their scrubbed names: the export shows
    /// them, since a value encoded on purpose cannot be found (M2).
    pub carried: Vec<String>,
}

/// What the two trees became in the scratch repository.
struct Built {
    base: String,
    expected: String,
    patch: Vec<u8>,
    git_bundle: Vec<u8>,
    withheld: Vec<String>,
    not_text: Vec<String>,
    scrubbed: Vec<String>,
    /// The files the expected commit carries, by their scrubbed names.
    carried: Vec<String>,
    lockfiles: Vec<(String, String)>,
    scrub: Scrubber,
    secrets: Secrets,
}

fn leaked(what: String) -> Refusal {
    Refusal::new(
        "secret_value",
        format!("{what} holds the value of a secret (as written or encoded), so the run cannot be shared: remove it and share again."),
    )
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// What the export holds back and why, and what it was told to carry.
#[derive(Default)]
struct Held {
    /// Secret files and special modes, by their scrubbed names.
    withheld: Vec<String>,
    /// Files that are not text, by their scrubbed names.
    not_text: Vec<String>,
    /// Files whose text was scrubbed, by their scrubbed names.
    scrubbed: Vec<String>,
    /// The paths the person named to carry although they are not text.
    include: Vec<String>,
    /// The included paths seen.
    included: std::collections::BTreeSet<String>,
}

fn noted(list: &mut Vec<String>, name: String) {
    if !list.contains(&name) {
        list.push(name);
    }
}

/// The files of `tree` a bundle carries (third pass, M2 and M11): a file
/// leaves only when it is text (valid UTF-8) or the person named it, never
/// a secret file; every name is scrubbed, and a name or a content that
/// carries a secret's value refuses the export. `changed` are the files the
/// run changed, which the scrub must leave as they are.
fn carried(
    store: &crate::code::timeline::Store,
    tree: &str,
    scrub: &Scrubber,
    secrets: &Secrets,
    changed: &std::collections::BTreeSet<String>,
    held: &mut Held,
) -> Result<Vec<File>, Refusal> {
    let mut files = Vec::new();
    let mut weight = 0u64;
    for (path, entry) in store.list(tree)? {
        // A name is scrubbed as a text is (a token in a file's name), and
        // never carries a value, kept back or not (M11).
        let shown = scrub.text(&path);
        if secrets.found(path.as_bytes())? {
            return Err(leaked(format!("The name of {}", format::quoted(&shown))));
        }
        if secret_names::is_secret_path(Path::new(&path))
            || !matches!(entry.mode.as_str(), "100644" | "100755" | "120000")
        {
            noted(&mut held.withheld, shown);
            continue;
        }
        if shown != path && changed.contains(&path) {
            return Err(Refusal::new(
                "private_change",
                format!(
                    "A file the run changed has a token or this folder's path in its name ({}): the bundle cannot carry it as it is.",
                    format::quoted(&shown)
                ),
            ));
        }
        let bytes = store.blob(&entry.sha)?;
        let text = super::scrub::is_text(&bytes);
        let named = held.include.contains(&path);
        if named {
            held.included.insert(path.clone());
        }
        if !text && !named {
            noted(&mut held.not_text, shown);
            continue;
        }
        if secrets.found(&bytes)? {
            // The file and the line where the copy is (where it ends, when
            // it runs over lines): what the person goes to (finishing pass,
            // audit 4).
            let at = secrets
                .line_of(&bytes)
                .map_or_else(String::new, |line| format!(" (line {line})"));
            return Err(leaked(format!("{}{at}", format::quoted(&shown))));
        }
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
                            format::quoted(&shown)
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
                        format::quoted(&shown)
                    ),
                ));
            }
            noted(&mut held.scrubbed, shown.clone());
        } else if shown != path {
            noted(&mut held.scrubbed, shown.clone());
        }
        files.push(File {
            path: shown,
            mode: entry.mode,
            bytes: kept,
        });
    }
    Ok(files)
}

/// The most entries walked in the run's folder for its secret files.
const MAX_FOLDER_ENTRIES: usize = 200_000;

/// The values of every secret file the run's folder holds on disk, the
/// ones git ignores included (the shadow store keeps none of those): C3.5's
/// list of names, its extraction of values. A folder too large to walk is a
/// refusal (fail closed).
fn folder_secrets(folder: &Path) -> Result<Vec<String>, Refusal> {
    let mut values = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    let mut entries = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(listing) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in listing.flatten() {
            entries += 1;
            if entries > MAX_FOLDER_ENTRIES {
                return Err(Refusal::new(
                    "too_large",
                    "The run's folder holds too many files to be looked through for secrets: it cannot be shared as a bundle.",
                ));
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let name = entry.file_name();
            if meta.is_dir() {
                if name != ".git" {
                    stack.push(path);
                }
                continue;
            }
            let relative = path.strip_prefix(folder).unwrap_or(&path);
            if meta.is_file() && meta.len() <= 1024 * 1024 && secret_names::is_secret_path(relative)
            {
                if let Ok(bytes) = std::fs::read(&path) {
                    values.extend(crate::code::rules::secret_values::values_of(
                        relative,
                        &String::from_utf8_lossy(&bytes),
                    ));
                }
            }
        }
    }
    Ok(values)
}

fn build(
    data_dir: &Path,
    folder: &Path,
    first: &str,
    last: &str,
    work: &Path,
    prints_dir: &Path,
    include: &[String],
) -> Result<Built, Refusal> {
    // The prints of the values the app served (C3.5), for this run's side.
    crate::code::rules::secret_sessions::use_dir(prints_dir);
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
    values.extend(folder_secrets(folder)?);
    let scrub = Scrubber::new(folder, home().as_deref());
    let secrets = Secrets::new(values);
    let mut held = Held {
        include: include.to_vec(),
        ..Held::default()
    };
    let base_files = carried(&store, first, &scrub, &secrets, &changed, &mut held)?;
    let final_files = carried(&store, last, &scrub, &secrets, &changed, &mut held)?;
    if let Some(unknown) = held.include.iter().find(|p| !held.included.contains(*p)) {
        return Err(Refusal::new(
            "include_unknown",
            format!(
                "--include names {}, which is no file of the run's folder: nothing was shared.",
                format::quoted(&scrub.text(unknown))
            ),
        ));
    }
    let Held {
        mut withheld,
        mut not_text,
        mut scrubbed,
        ..
    } = held;
    let carried_names: Vec<String> = final_files.iter().map(|f| f.path.clone()).collect();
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
    not_text.sort();
    scrubbed.sort();
    // A name the verifier would refuse is counted, never written.
    withheld.retain(|p| crate::code::provenance::verify::plain_relative(p));
    not_text.retain(|p| crate::code::provenance::verify::plain_relative(p));
    scrubbed.retain(|p| crate::code::provenance::verify::plain_relative(p));
    Ok(Built {
        base,
        expected,
        patch,
        git_bundle,
        withheld,
        not_text,
        scrubbed,
        carried: carried_names,
        lockfiles: environment::lockfiles(&base_files),
        scrub,
        secrets,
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
pub async fn export(
    data_dir: &Path,
    run_id: &str,
    key: &dyn DeviceKey,
    include: &[String],
) -> Result<Shared, Refusal> {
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
        let (data, folder, first, last, work, include) = (
            data_dir.to_path_buf(),
            folder.clone(),
            first.tree.clone(),
            last.tree.clone(),
            scratch.path().to_path_buf(),
            include.to_vec(),
        );
        // The app keeps its prints in its data folder, the CLI in its own.
        let prints_dir = if run.source == "app" {
            data_dir.to_path_buf()
        } else {
            data_dir.join(crate::hermes_bridge::headless::CODE_CLI_DIR)
        };
        tokio::task::spawn_blocking(move || {
            build(&data, &folder, &first, &last, &work, &prints_dir, &include)
        })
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
    // The answers, as the bundle carries them (M2): each looked through
    // WHOLE for a secret's value or a piece of one, as written and
    // normalized; only then are its tool results cut to what explains a
    // divergence.
    let mut texts = Vec::with_capacity(completions.len());
    for completion in &completions {
        let scrubbed = completion.scrubbed(&built.scrub);
        let leak = || {
            leaked(format!(
                "Model answer {} (its text, its calls or the tool results it was given)",
                completion.n
            ))
        };
        let whole = serde_json::to_string(&scrubbed)
            .map_err(|_| Refusal::new("malformed", "A completion cannot be written."))?;
        if built.secrets.found(whole.as_bytes())? {
            return Err(leak());
        }
        // A piece of a value left at the cut was found in the whole: the
        // cut carries nothing the search did not see.
        let cut = scrubbed.cut();
        let text = serde_json::to_string(&cut)
            .map_err(|_| Refusal::new("malformed", "A completion cannot be written."))?;
        texts.push((cut, text));
    }
    if built.secrets.found(&built.patch)? {
        return Err(leaked("The expected diff".into()));
    }
    // Each answer bound to the signed journal (M3): a `completion` line
    // with its place and the SHA-256 of its text, right before the
    // checkpoint that closes the journal on the expected commit.
    let keyer = journal::keyer(&pool, run_id).await?;
    for (completion, text) in &texts {
        journal::append(
            &pool,
            run_id,
            "completion",
            completion_body(completion, text, &keyer),
        )
        .await
        .map_err(|e| Refusal::new("journal", e.message))?;
    }
    let texts: Vec<String> = texts.into_iter().map(|(_, text)| text).collect();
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

    let model = run.model.clone().unwrap_or_default();
    let env = Environment {
        os: environment::os(),
        runtime: crate::hermes_bridge::headless::runtime_pin(),
        sandbox: facts.sandbox.clone(),
        tools: environment::tool_versions(&environment::launched(&completions), data_dir, &folder),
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
        not_text: built.not_text.clone(),
        scrubbed: built.scrubbed.clone(),
        signer: format::b64(&public),
    };
    // Every string the manifest, the export's line and `inspect` show,
    // looked through before anything is signed (M11).
    let canonical = manifest.canonical()?;
    if built.secrets.found(canonical.as_bytes())?
        || built
            .carried
            .iter()
            .any(|name| built.secrets.found(name.as_bytes()).unwrap_or(true))
    {
        return Err(leaked(
            "The bundle's manifest (a file's name, a version)".into(),
        ));
    }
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
        carried: built.carried.clone(),
    })
}

/// The word a journal writes for a tool's name (the mirror's rule; a name
/// it does not admit is `unnamed`).
#[must_use]
pub fn tool_word(name: &str) -> String {
    crate::code::mirror::safe_tool(name).unwrap_or_else(|| "unnamed".into())
}

/// The body of the `completion` line of `completion`, whose text in the
/// bundle is `text`: its place, the SHA-256 of that text, and each call
/// (its tool, the SHA-256 of its arguments, the keyed print of its id, as
/// the journal's other lines name the call).
#[must_use]
pub fn completion_body(
    completion: &Completion,
    text: &str,
    keyer: &journal::Keyer,
) -> serde_json::Value {
    serde_json::json!({
        "n": completion.n,
        "turn": completion.turn,
        "kind": match completion.kind { Kind::Main => "main", Kind::Aux => "aux" },
        "answer": format::sha256_hex(text.as_bytes()),
        "calls": completion.tool_calls.iter().map(|call| serde_json::json!({
            "tool": tool_word(&call.name),
            "args": format::sha256_hex(call.arguments.as_bytes()),
            "call_key": keyer.print("call", &call.id),
        })).collect::<Vec<_>>(),
    })
}

/// The tools a manifest's environment names, by name.
#[must_use]
pub fn tools_of(env: &Environment) -> BTreeMap<String, String> {
    env.tools.iter().cloned().collect()
}
