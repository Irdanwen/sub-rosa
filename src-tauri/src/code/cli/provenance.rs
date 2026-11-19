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

fn last_checkpoint(note: &str) -> Option<format::Line> {
    let lines = format::split_note(note).ok()?;
    format::parse_line(lines.last()?).ok()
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
                say(&format!(
                    "not verified: {} cannot be read: {error} [unreadable]",
                    as_file.display()
                ));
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
                say(&format!("not verified: {} [{}]", error.message, error.code));
                return EXIT_FAILED;
            }
        }
    };
    // The diff is taken from the commit and the base the note's last
    // checkpoint names (signed), never from anything else the note says.
    let facts = last_checkpoint(&note).and_then(|line| {
        let named = line.body.get("commit")?.as_str()?.to_string();
        let base = line.body.get("base").and_then(serde_json::Value::as_str);
        export::facts(repo.as_ref()?, &named, base).ok()
    });
    let expect = verify::Expect { commit, facts };
    match verify::verify(&note, &trust, &expect) {
        Ok(summary) => {
            let keys: Vec<String> = summary.keys.iter().map(|k| k[..16].to_string()).collect();
            let mut text = format!(
                "verified: run {}, {} lines, {} checkpoints signed by {}",
                summary.run,
                summary.lines,
                summary.checkpoints,
                keys.join(", ")
            );
            if let Some(commit) = &summary.commit {
                text.push_str(&format!(
                    "; commit {commit}: {} files compared, {} last changed by hand (declared), {} changed before the run",
                    summary.compared, summary.by_hand, summary.before_run
                ));
            }
            text.push_str(&format!(
                ". Receipts: absent for {} completions: Carpe Diem returns none, and its TEE attests the inference, not what ran on this device, which the signature covers.",
                summary.completions
            ));
            if !summary.routes_declared.is_empty() {
                let routes: Vec<&str> =
                    summary.routes_declared.iter().map(String::as_str).collect();
                text.push_str(&format!(
                    " Routes the operator declared: {}.",
                    routes.join(", ")
                ));
            }
            say(&text);
            EXIT_COMPLETED
        }
        Err(fault) => {
            let at = match fault.seq {
                Some(seq) => format!("line {} (seq {seq})", fault.line),
                None if fault.line == 0 => "the note".to_string(),
                None => format!("line {}", fault.line),
            };
            say(&format!(
                "not verified: {at}: {} [{}]",
                fault.message, fault.code
            ));
            EXIT_FAILED
        }
    }
}

async fn attach_command(args: &ProvenanceArgs, data_dir: &Path) -> Result<(), String> {
    let pool = crate::code::runs::open_pool(data_dir)
        .await
        .map_err(|e| e.message)?;
    let run = crate::code::runs::get(&pool, &args.target)
        .await
        .map_err(|e| e.message)?
        .ok_or("No run of that id here.")?;
    let commit = args.commit.clone().unwrap_or_default();
    let folder = PathBuf::from(&run.folder);
    let start = export::start_reader(&pool, data_dir, &run.id, &folder).await;
    let ready = {
        let data = data_dir.to_path_buf();
        tokio::task::spawn_blocking(move || key::list_in(&data, key::CLI.account(), &key::CLI))
            .await
            .map_err(|e| e.to_string())?
    };
    ready.map_err(|e| e.message)?;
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
    match done {
        Ok(()) => EXIT_COMPLETED,
        Err(message) => {
            eprintln!("{message}");
            EXIT_FAILED
        }
    }
}
