//! `subrosa-code bundle` (lot C8.8, ADR-0143, docs/code/bundle.md).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use super::envelope::BundleKey;
use super::{export, open, replay, Refusal, Scratch};
use crate::code::cli::args::{
    data_folder, parse_budget, parse_run_id, ApprovalPolicy, PromptSource,
};
use crate::code::provenance::{format, key, verify::Trust};

pub const USAGE: &str = "\
Usage: subrosa-code bundle export <run_id> --out <file> [--key-file <file>]
                           [--signing-key-file <file>] [--include <path>]...
                           [--data-dir <folder>]
       subrosa-code bundle inspect <file> --key-file <file> [--signer <base64>]
                           [--trusted <keys.json>] [--data-dir <folder>]
       subrosa-code bundle replay <file> --key-file <file> --into <new folder>
                           [--signer <base64>] [--trusted <keys.json>]
                           [--trust-folder] [--data-dir <folder>]
       subrosa-code bundle resume <file> --key-file <file> --into <new folder>
                           --budget <usd> --prompt <text>|--prompt-file <path>
                           [--model <id>] [--approvals deny|once|checks]
                           [--accept-divergence] [--signer <base64>]
                           [--trusted <keys.json>] [--trust-folder]
                           [--data-dir <folder>]

A bundle is one encrypted file that holds a finished run: its signed
provenance journal, its base (the folder when it started) as a git bundle,
the model's answers completion by completion, the print of its environment
and the expected diff. Secret files are left out, paths and tokens are
scrubbed, and only the folder's text files leave: a file that is not text
(binary, compressed, an image, UTF-16) is held back and listed, and leaves
only when you name it with --include <path> after you have looked at it.
The export is refused when a known secret's value is in what would leave,
raw, JSON, percent, hex or base64, or once blanks and escapes are taken
out. A run that encrypts or encodes a secret on purpose another way cannot
be detected: the export lists every file that leaves, read it before you
send the bundle.

`export` writes it, sealed under a new random key: give the key to the
recipient by another channel than the file (written to --key-file, owner
only, or shown on stderr once), with your provenance key (`subrosa-code
provenance keys`). The journal is signed by this device's key, or by the
seed in --signing-key-file (owner only).

`inspect` checks a bundle without running anything: the key, every chunk,
the signature by a key you trust (--signer, --trusted, or this device's),
the journal, the answers it binds, the base and the expected diff against
the journal; it then shows what a replay would run (every recorded call,
and the versions it would ask of the tools of its closed list found here).
`replay` does the same checks first, then clones the base into a new
folder and runs the agent again with the recorded answers served in place
of a model: the tools run for real, under your jail and your rules, the
folder untrusted unless you pass --trust-folder. Every git on the bundle's
data runs in your jail too, with no hook. Without a jail (Windows, or the
jail switched off) a bundle is never replayed or resumed; `inspect` still
works. A question your rules ask is asked of you at your terminal, the
command shown whole with every character visible (y alone allows it once;
anything else refuses it, and a command too long to show whole is refused
without asking); without a terminal it is refused. Nothing the sender approved approves anything
here, and nothing the bundle names runs outside your jail. A missing
answer stops it; no model is ever asked. It prints a verdict: identical (exit 0), or different (exit 4) with
the first step that diverged and why. `resume` replays, then starts a new
run on the result with a real model under your --budget, its journal
naming the bundle; it refuses when the replay differed, unless
--accept-divergence. Exit 1 when the bundle is refused.
";

/// `bundle <command> ...`.
#[derive(Clone, Debug, PartialEq)]
pub struct BundleArgs {
    pub command: String,
    pub target: String,
    pub out: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
    pub signing_key_file: Option<PathBuf>,
    pub signers: Vec<String>,
    pub trusted: Option<PathBuf>,
    pub into: Option<PathBuf>,
    pub trust_folder: bool,
    pub data_dir: Option<PathBuf>,
    pub budget_usd: Option<f64>,
    pub model: Option<String>,
    pub prompt: Option<PromptSource>,
    pub approvals: ApprovalPolicy,
    pub accept_divergence: bool,
    /// Files that are not text, named to leave anyway (`export`).
    pub include: Vec<String>,
}

/// Exit code of a replay that differed.
pub const EXIT_DIFFERENT: i32 = 4;

/// Parses what follows `bundle`.
pub fn parse<I: Iterator<Item = String>>(mut args: I) -> Result<BundleArgs, String> {
    let usage = "`bundle` takes `export`, `inspect`, `replay` or `resume`. Try `subrosa-code bundle --help`.";
    let command = args.next().ok_or(usage)?;
    if matches!(command.as_str(), "-h" | "--help" | "help") {
        return Ok(BundleArgs {
            command: "help".into(),
            ..empty()
        });
    }
    if !matches!(command.as_str(), "export" | "inspect" | "replay" | "resume") {
        return Err(usage.into());
    }
    let mut out = BundleArgs {
        command: command.clone(),
        ..empty()
    };
    let mut positional = Vec::new();
    let reading = matches!(command.as_str(), "inspect" | "replay" | "resume");
    let running = matches!(command.as_str(), "replay" | "resume");
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("`{name}` takes a value."));
        match arg.as_str() {
            "-h" | "--help" => {
                out.command = "help".into();
                return Ok(out);
            }
            "--data-dir" if out.data_dir.is_none() => {
                out.data_dir = Some(data_folder(value("--data-dir")?)?)
            }
            "--key-file" if out.key_file.is_none() => {
                out.key_file = Some(PathBuf::from(value("--key-file")?))
            }
            "--out" if command == "export" && out.out.is_none() => {
                out.out = Some(PathBuf::from(value("--out")?))
            }
            "--signing-key-file" if command == "export" && out.signing_key_file.is_none() => {
                out.signing_key_file = Some(PathBuf::from(value("--signing-key-file")?));
            }
            "--signer" if reading => out.signers.push(value("--signer")?),
            "--include" if command == "export" => out.include.push(value("--include")?),
            "--trusted" if reading && out.trusted.is_none() => {
                out.trusted = Some(PathBuf::from(value("--trusted")?))
            }
            "--into" if running && out.into.is_none() => {
                out.into = Some(PathBuf::from(value("--into")?))
            }
            "--trust-folder" if running => out.trust_folder = true,
            "--budget" if command == "resume" && out.budget_usd.is_none() => {
                out.budget_usd = Some(parse_budget(&value("--budget")?)?);
            }
            "--model" if command == "resume" && out.model.is_none() => {
                out.model = Some(value("--model")?)
            }
            "--prompt" if command == "resume" && out.prompt.is_none() => {
                out.prompt = Some(PromptSource::Text(value("--prompt")?));
            }
            "--prompt-file" if command == "resume" && out.prompt.is_none() => {
                let path = value("--prompt-file")?;
                out.prompt = Some(if path == "-" {
                    PromptSource::Stdin
                } else {
                    PromptSource::File(PathBuf::from(path))
                });
            }
            "--approvals" if command == "resume" => {
                out.approvals = match value("--approvals")?.as_str() {
                    "deny" => ApprovalPolicy::Deny,
                    "once" => ApprovalPolicy::Once,
                    "checks" => ApprovalPolicy::Checks,
                    other => {
                        return Err(format!(
                            "`--approvals` is deny, once or checks, not `{other}`."
                        ))
                    }
                };
            }
            "--accept-divergence" if command == "resume" => out.accept_divergence = true,
            other if other.starts_with('-') => {
                return Err(format!("`bundle {command}` does not take `{other}`."))
            }
            _ => positional.push(arg),
        }
    }
    if positional.len() != 1 {
        return Err(usage.into());
    }
    out.target = positional.remove(0);
    if command == "export" {
        parse_run_id(&out.target)?;
        if out.out.is_none() {
            return Err("`bundle export` needs `--out <file>`.".into());
        }
    } else if out.key_file.is_none() {
        return Err(format!("`bundle {command}` needs `--key-file <file>` (or `-` for stdin): a key is never typed on a command line."));
    }
    if running && out.into.is_none() {
        return Err(format!("`bundle {command}` needs `--into <new folder>`."));
    }
    if command == "resume" && (out.budget_usd.is_none() || out.prompt.is_none()) {
        return Err("`bundle resume` needs `--budget` and `--prompt` (or `--prompt-file`).".into());
    }
    Ok(out)
}

fn empty() -> BundleArgs {
    BundleArgs {
        command: String::new(),
        target: String::new(),
        out: None,
        key_file: None,
        signing_key_file: None,
        signers: Vec::new(),
        trusted: None,
        into: None,
        trust_folder: false,
        data_dir: None,
        budget_usd: None,
        model: None,
        prompt: None,
        approvals: ApprovalPolicy::Deny,
        accept_divergence: false,
        include: Vec::new(),
    }
}

fn line(value: &serde_json::Value) {
    let _ = writeln!(std::io::stdout().lock(), "{value}");
}

fn refused(refusal: &Refusal) -> i32 {
    line(&serde_json::json!({
        "type": "bundle.refused",
        "code": refusal.code,
        "reason": format::shown(&refusal.message),
    }));
    eprintln!("{}", format::shown(&refusal.message));
    crate::code::cli::EXIT_FAILED
}

/// A file only its owner can read (a key's or a seed's).
fn owner_only(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(format!(
                "{} can be read by others: make it yours alone (chmod 600) first.",
                path.display()
            ));
        }
    }
    let _ = path;
    Ok(())
}

fn read_key(path: &Path) -> Result<BundleKey, String> {
    let text = if path == Path::new("-") {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
            .map_err(|e| format!("stdin cannot be read: {e}"))?;
        text
    } else {
        std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
    };
    BundleKey::parse(text.trim()).map_err(|r| r.message)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| format!("{} cannot be written: {e}", path.display()))
}

/// The keys a reading command trusts: each `--signer`, a `--trusted`
/// list, and the keys this device's data folder lists.
fn trust_of(args: &BundleArgs, data_dir: &Path) -> Result<Trust, String> {
    let mut keys = Vec::new();
    for text in &args.signers {
        keys.push(
            key::decode_public(text.trim()).ok_or_else(|| {
                format!("`--signer {text}` is not an Ed25519 public key in base64.")
            })?,
        );
    }
    if let Some(file) = &args.trusted {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        keys.extend(
            key::trusted_from(&bytes)
                .iter()
                .filter_map(|k| key::decode_public(&k.public)),
        );
    }
    keys.extend(
        key::trusted_in(data_dir)
            .iter()
            .filter_map(|k| key::decode_public(&k.public)),
    );
    Ok(Trust { keys })
}

async fn export_command(args: &BundleArgs, data_dir: &Path) -> Result<i32, String> {
    let held;
    let signer: &dyn key::DeviceKey = match &args.signing_key_file {
        Some(path) => {
            owner_only(path)?;
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let seed = format::unb64(text.trim())
                .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok())
                .ok_or("The signing key file does not hold a 32-byte seed in base64.")?;
            held = key::Held::from_seed(seed);
            &held
        }
        None => {
            crate::code::provenance::key_ready(
                data_dir,
                key::CLI.account(),
                &key::CLI,
                crate::code::provenance::ATTACH_KEY_PATIENCE,
            )
            .await?;
            &key::CLI
        }
    };
    let out = args.out.clone().unwrap_or_default();
    if out.exists() {
        return Err(format!(
            "{} exists already: name a new file.",
            out.display()
        ));
    }
    let shared = match export::export(data_dir, &args.target, signer, &args.include).await {
        Ok(shared) => shared,
        Err(refusal) => return Ok(refused(&refusal)),
    };
    if let Some(path) = &args.key_file {
        write_new(path, shared.key.text().as_bytes())?;
    }
    write_new(&out, &shared.file)?;
    if args.key_file.is_none() {
        eprintln!(
            "The bundle's key, shown once (give it to the recipient by another channel than the file): {}",
            shared.key.text().as_str()
        );
    }
    let public = key::decode_public(&shared.manifest.signer).unwrap_or([0; 32]);
    line(&serde_json::json!({
        "type": "bundle.exported",
        "bundle": shared.bundle,
        "run": shared.manifest.run,
        "file": out.display().to_string(),
        "bytes": shared.file.len(),
        "completions": shared.manifest.completions.len(),
        "turns": shared.manifest.turns,
        "withheld": shared.manifest.withheld,
        "not_text": shared.manifest.not_text,
        "scrubbed": shared.manifest.scrubbed,
        "files": shared.carried,
        "limit": export::LIMIT,
        "signer": shared.manifest.signer,
        "fingerprint": format::fingerprint(&public),
    }));
    eprintln!("{}", export::LIMIT);
    Ok(crate::code::cli::EXIT_COMPLETED)
}

async fn reading_command(
    args: BundleArgs,
    data_dir: &Path,
    env_key: Option<crate::redacted::Redacted<String>>,
) -> Result<i32, String> {
    let key = read_key(args.key_file.as_deref().unwrap_or(Path::new("-")))?;
    let trust = trust_of(&args, data_dir)?;
    // Its size first: a file larger than a bundle may be is never read.
    let size = std::fs::metadata(&args.target)
        .map_err(|e| format!("{}: {e}", args.target))?
        .len();
    if size > super::envelope::MAX_FILE {
        return Ok(refused(&Refusal::new(
            "too_large",
            "The file is larger than a bundle may be: it was not read.",
        )));
    }
    let file = std::fs::read(&args.target).map_err(|e| format!("{}: {e}", args.target))?;
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let scratch = Scratch::new(data_dir).map_err(|r| r.message)?;
    let opened = match open::open(&file, &key, &trust, scratch.path()) {
        Ok(opened) => opened,
        Err(refusal) => return Ok(refused(&refusal)),
    };
    if args.command == "inspect" {
        // What a replay would run: the versions it asks (programs of the
        // closed list, found here, never a name the bundle gives), and every
        // call the recorded answers make, which the rules here judge.
        let names: Vec<String> = opened
            .manifest
            .env
            .tools
            .iter()
            .map(|(t, _)| t.clone())
            .collect();
        let probes = super::environment::planned_probes(&names, data_dir, data_dir);
        let calls: Vec<serde_json::Value> = opened
            .completions
            .iter()
            .flat_map(|c| {
                c.tool_calls.iter().map(move |call| {
                    // Whole, every character visible, as the replay's
                    // question shows it (M9): never cut. Its length is the
                    // command's, the object the question asks about
                    // (fourth pass), never the arguments' JSON.
                    let asked = replay::subject_of(&call.arguments);
                    let length = asked.as_deref().map_or_else(
                        || call.arguments.chars().count(),
                        |a| a.chars().count(),
                    );
                    let mut shown = serde_json::json!({
                        "step": c.n,
                        "tool": replay::visible(&call.name),
                        "arguments": replay::visible(&call.arguments),
                        "length": length,
                    });
                    if let Some(asked) = &asked {
                        shown["command"] = serde_json::json!(replay::visible(asked));
                    }
                    if length >= replay::MAX_ASKED {
                        shown["asked"] = serde_json::json!(format!(
                            "too long to be shown in full at a question ({length} characters): refused without asking if your rules ask about it"
                        ));
                    }
                    shown
                })
            })
            .collect();
        line(&serde_json::json!({
            "type": "bundle.plan",
            "version_probes": probes,
            "calls": calls,
            "hooks_in_base": opened.hooks_in_base,
            "note": "Every call is judged by your rules and jail; a question is asked at your terminal, never answered by the sender's approvals.",
        }));
        line(&serde_json::json!({
            "type": "bundle.verified",
            "bundle": opened.bundle,
            "run": opened.manifest.run,
            "model": opened.manifest.model,
            "mode": opened.manifest.mode,
            "turns": opened.manifest.turns,
            "completions": opened.completions.len(),
            "journal": opened.summary.outcome(),
            "withheld": opened.manifest.withheld,
            "not_text": opened.manifest.not_text,
            "scrubbed": opened.manifest.scrubbed,
            "environment": opened.manifest.env,
        }));
        return Ok(crate::code::cli::EXIT_COMPLETED);
    }
    let options = replay::Options {
        data_dir: data_dir.to_path_buf(),
        into: args.into.clone().unwrap_or_default(),
        trust_folder: args.trust_folder,
    };
    // A replay or a resumption runs inside a jail, or not at all (M10):
    // said before anything is cloned.
    if let Err(refusal) = replay::require_jail() {
        return Ok(refused(&refusal));
    }
    let say = |verdict: &replay::Verdict| {
        line(&serde_json::to_value(verdict).unwrap_or_default());
    };
    if args.command == "replay" {
        return match replay::replay(&opened, &options, scratch.path()).await {
            Ok(verdict) => {
                say(&verdict);
                Ok(if verdict.identical() {
                    crate::code::cli::EXIT_COMPLETED
                } else {
                    EXIT_DIFFERENT
                })
            }
            Err(refusal) => Ok(refused(&refusal)),
        };
    }
    let resume = replay::Resume {
        model: args.model.clone(),
        budget_usd: args.budget_usd.unwrap_or(0.0),
        prompt: args.prompt.clone().unwrap_or(PromptSource::Stdin),
        approvals: args.approvals,
        accept_divergence: args.accept_divergence,
    };
    match replay::resume(&opened, &options, resume, scratch.path(), env_key).await {
        Ok((verdict, run, code)) => {
            say(&verdict);
            line(&serde_json::json!({
                "type": "bundle.resumed",
                "bundle": opened.bundle,
                "run": run,
                "source": replay::origin_word("bundle", &opened.bundle),
                "exit": code,
            }));
            Ok(code)
        }
        Err(refusal) => Ok(refused(&refusal)),
    }
}

/// Runs `bundle <command>`.
pub fn main(args: BundleArgs) -> i32 {
    if args.command == "help" {
        let _ = std::io::stdout().lock().write_all(USAGE.as_bytes());
        return crate::code::cli::EXIT_COMPLETED;
    }
    // Before any thread starts (as `run` takes it).
    let env_key = (args.command == "resume")
        .then(crate::code::cli::take_env_key)
        .flatten();
    let Some(data_dir) = args
        .data_dir
        .clone()
        .or_else(crate::code::cli::default_data_dir)
    else {
        eprintln!("The app's data folder cannot be found here; pass --data-dir.");
        return crate::code::cli::EXIT_USAGE;
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("The async runtime could not start: {error}");
            return crate::code::cli::EXIT_FAILED;
        }
    };
    let done = runtime.block_on(async {
        if args.command == "export" {
            export_command(&args, &data_dir).await
        } else {
            reading_command(args, &data_dir, env_key).await
        }
    });
    crate::code::cli::shut(runtime);
    match done {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            crate::code::cli::EXIT_USAGE
        }
    }
}
