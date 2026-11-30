//! `subrosa-code provenance` (lot C8.2, ADR-0131): verify a note offline,
//! attach a run's journal to a commit, print a run's journal.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use super::args::ProvenanceArgs;
use super::run::{default_data_dir, EXIT_COMPLETED, EXIT_FAILED, EXIT_USAGE};
use crate::code::git_panel::git::Repo;
use crate::code::provenance::{export, format, journal, key, verify};

fn say(line: &str) {
    let _ = writeln!(std::io::stdout().lock(), "{line}");
}

/// The keys `args` trusts: each `--key`, a `--trusted` list, and the keys
/// this device's data folder lists (where the agent cannot write).
fn trust_of(args: &ProvenanceArgs) -> Result<verify::Trust, String> {
    let mut keys = Vec::new();
    for text in &args.keys {
        keys.push(
            key::decode_public(text.trim())
                .ok_or_else(|| format!("`--key {text}` is not an Ed25519 public key in base64."))?,
        );
    }
    if let Some(file) = &args.trusted {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let listed = key::trusted_from(&bytes);
        if listed.is_empty() {
            return Err(format!("{} lists no key.", file.display()));
        }
        keys.extend(listed.iter().filter_map(|k| key::decode_public(&k.public)));
    }
    if let Some(data) = args.data_dir.clone().or_else(default_data_dir) {
        keys.extend(
            key::trusted_in(&data)
                .iter()
                .filter_map(|k| key::decode_public(&k.public)),
        );
    }
    Ok(verify::Trust { keys })
}

fn verify_command(args: &ProvenanceArgs) -> i32 {
    let trust = match trust_of(args) {
        Ok(trust) => trust,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_USAGE;
        }
    };
    let folder = args
        .repo
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let repo = Repo::open(&folder, None).ok();
    let as_file = Path::new(&args.target);
    let (note, commit) = if as_file.is_file() {
        match std::fs::read_to_string(as_file) {
            Ok(note) => (note, None),
            Err(error) => {
                say(&format::shown(&format!(
                    "not verified: {} cannot be read: {error} [unreadable]",
                    format::quoted(&as_file.display().to_string())
                )));
                return EXIT_FAILED;
            }
        }
    } else {
        let Some(repo) = &repo else {
            eprintln!(
                "`{}` is neither a file nor a commit of a repository here; pass --repo.",
                args.target
            );
            return EXIT_USAGE;
        };
        let commit = match export::resolve(repo, &args.target) {
            Ok(commit) => commit,
            Err(error) => {
                eprintln!("{}", error.message);
                return EXIT_USAGE;
            }
        };
        match export::read_note(repo, &commit) {
            Ok(note) => (note, Some(commit)),
            Err(error) => {
                say(&format::shown(&format!(
                    "not verified: {} [{}]",
                    error.message, error.code
                )));
                return EXIT_FAILED;
            }
        }
    };
    // The diff is asked of git only once the note passed without it, and
    // only by the exact object names its signed checkpoint holds: a name
    // the note carries never reaches git otherwise.
    let verdict = verify::verify_with(&note, &trust, commit, |named, base| {
        export::facts(repo.as_ref()?, named, base).ok()
    });
    let (text, code) = crate::code::provenance::verdict_text(&verdict);
    say(&text);
    match code {
        0 => EXIT_COMPLETED,
        1 => EXIT_FAILED,
        other => other,
    }
}

/// `provenance keys`: this device's public keys and their fingerprints, as
/// its `keys.json` lists them, to hand to a reviewer (second pass, B5).
/// Read from the file alone: the keychain is never opened.
fn keys_command(data_dir: &Path) -> i32 {
    let listed = key::trusted_in(data_dir);
    if listed.is_empty() {
        say("no provenance key listed here yet: a key is listed when it first signs a checkpoint");
        return EXIT_FAILED;
    }
    for entry in listed {
        say(&format::shown(&format!(
            "{} fingerprint {} public {}",
            format::quoted(&entry.label),
            entry.fingerprint,
            entry.public
        )));
    }
    EXIT_COMPLETED
}

async fn attach_command(args: &ProvenanceArgs, data_dir: &Path) -> Result<(), String> {
    let pool = crate::code::runs::open_pool(data_dir)
        .await
        .map_err(|e| e.message)?;
    // A data folder that takes no file lock seals nothing (finishing, D3).
    journal::require_locks(&pool).await.map_err(|e| e.message)?;
    let run = crate::code::runs::get(&pool, &args.target)
        .await
        .map_err(|e| e.message)?
        .ok_or("No run of that id here.")?;
    let commit = args.commit.clone().unwrap_or_default();
    let folder = PathBuf::from(&run.folder);
    let start = export::start_reader(&pool, data_dir, &run.id, &folder).await;
    // The keychain within a bound (third pass, B1).
    crate::code::provenance::key_ready(
        data_dir,
        key::CLI.account(),
        &key::CLI,
        crate::code::provenance::ATTACH_KEY_PATIENCE,
    )
    .await?;
    let done = export::export_commit(&pool, data_dir, &run.id, &folder, &commit, &key::CLI, start)
        .await
        .map_err(|e| e.message)?;
    say(&format!(
        "attached: run {} to commit {} (checkpoint at seq {}, {} bytes), under {}",
        run.id,
        done.commit,
        done.checkpoint_seq,
        done.bytes,
        format::NOTES_REF
    ));
    Ok(())
}

async fn export_command(args: &ProvenanceArgs, data_dir: &Path) -> Result<(), String> {
    let pool = crate::code::runs::open_pool(data_dir)
        .await
        .map_err(|e| e.message)?;
    let lines = journal::lines(&pool, &args.target)
        .await
        .map_err(|e| e.message)?;
    let Some(last) = lines.iter().rposition(|l| l.kind == "checkpoint") else {
        return Err("This run's journal has no checkpoint yet: nothing in it is signed.".into());
    };
    let _ = std::io::stdout()
        .lock()
        .write_all(format::render_note(&lines[..=last]).as_bytes());
    Ok(())
}

/// Runs `provenance <command>`.
pub(super) fn main(args: &ProvenanceArgs) -> i32 {
    if args.command == "verify" {
        return verify_command(args);
    }
    let Some(data_dir) = args.data_dir.clone().or_else(default_data_dir) else {
        eprintln!("The app's data folder cannot be found here; pass --data-dir.");
        return EXIT_USAGE;
    };
    if args.command == "keys" {
        return keys_command(&data_dir);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("The async runtime could not start: {error}");
            return EXIT_FAILED;
        }
    };
    let done = runtime.block_on(async {
        if args.command == "attach" {
            attach_command(args, &data_dir).await
        } else {
            export_command(args, &data_dir).await
        }
    });
    // A keychain that does not answer holds a blocking task: the process
    // ends anyway (second pass, B1).
    super::shut(runtime);
    match done {
        Ok(()) => EXIT_COMPLETED,
        Err(message) => {
            eprintln!("{message}");
            EXIT_FAILED
        }
    }
}
