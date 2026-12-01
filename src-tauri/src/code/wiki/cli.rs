//! `subrosa-code wiki`: the code wiki from a terminal (lot C8.3), and the
//! measure's way in (ADR-0144). One JSON line per answer on stdout (or in
//! `--out`), diagnostics on stderr.
//!
//! ```text
//! subrosa-code wiki status --dir DIR [--data-dir DIR]
//! subrosa-code wiki read   --dir DIR [--data-dir DIR] [--model ID]
//! subrosa-code wiki ask    --dir DIR [--data-dir DIR] [--model ID] [--read]
//!                          [--map off|on|both] (--question TEXT | --questions FILE [--out FILE])
//! subrosa-code wiki forget --dir DIR [--data-dir DIR] [--others]
//! ```
//!
//! The key is the run's (`SUBROSA_DEV_API_KEY`, else the app's); the wiki
//! is sealed with the CLI's keychain key, or with a key of the process
//! alone under `SUBROSA_CODE_WIKI_EPHEMERAL=1`.

use std::path::PathBuf;

/// What `wiki` was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiArgs {
    pub action: String,
    pub dir: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub model: Option<String>,
    pub read_first: bool,
    /// `forget --others`: the wikis of the other keys' folders, not this key's.
    pub others: bool,
    /// `--yes`: the person confirms forgetting them without being asked.
    pub yes: bool,
    /// `off`, `on` or `both`.
    pub map: String,
    pub question: Option<String>,
    pub questions: Option<PathBuf>,
    pub out: Option<PathBuf>,
}

pub const USAGE: &str =
    "usage: subrosa-code wiki status|read|ask|forget --dir DIR [--data-dir DIR] \
[--model ID] [--read] [--map off|on|both] [--question TEXT | --questions FILE [--out FILE]]\n\
       subrosa-code wiki forget --dir DIR [--data-dir DIR] --others [--yes]";

/// Parses what follows `wiki`.
pub fn parse<I: Iterator<Item = String>>(args: I) -> Result<WikiArgs, String> {
    let mut words = args;
    let action = words.next().ok_or(USAGE)?;
    if !["status", "read", "ask", "forget"].contains(&action.as_str()) {
        return Err(USAGE.to_string());
    }
    let mut parsed = WikiArgs {
        action,
        dir: PathBuf::new(),
        data_dir: None,
        model: None,
        read_first: false,
        others: false,
        yes: false,
        map: "off".to_string(),
        question: None,
        questions: None,
        out: None,
    };
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or_else(|| format!("{word} needs a value"));
        match word.as_str() {
            "--dir" => parsed.dir = PathBuf::from(value()?),
            "--data-dir" => parsed.data_dir = Some(PathBuf::from(value()?)),
            "--model" => parsed.model = Some(value()?),
            "--read" => parsed.read_first = true,
            "--others" => parsed.others = true,
            "--yes" => parsed.yes = true,
            "--map" => {
                let map = value()?;
                if !["off", "on", "both"].contains(&map.as_str()) {
                    return Err("--map is off, on or both".to_string());
                }
                parsed.map = map;
            }
            "--question" => parsed.question = Some(value()?),
            "--questions" => parsed.questions = Some(PathBuf::from(value()?)),
            "--out" => parsed.out = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    if parsed.dir.as_os_str().is_empty() {
        return Err(format!("--dir is needed\n{USAGE}"));
    }
    if parsed.others && parsed.action != "forget" {
        return Err(format!("--others goes with forget\n{USAGE}"));
    }
    if parsed.yes && !parsed.others {
        return Err(format!("--yes goes with forget --others\n{USAGE}"));
    }
    if parsed.action == "ask" && parsed.question.is_none() == parsed.questions.is_none() {
        return Err(format!("ask takes --question or --questions\n{USAGE}"));
    }
    Ok(parsed)
}

/// One question of a `--questions` file (JSON lines): `id` and `question`,
/// every other field carried to the answer's line as it was.
fn questions_of(path: &PathBuf) -> Result<Vec<serde_json::Value>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|error| error.to_string()))
        .collect()
}

/// Runs `wiki`; returns the exit code.
pub fn main(args: WikiArgs, key: Option<crate::redacted::Redacted<String>>) -> i32 {
    let Some(data_dir) = args
        .data_dir
        .clone()
        .or_else(crate::code::cli::default_data_dir)
    else {
        eprintln!("The app's data folder cannot be found here; pass --data-dir.");
        return crate::code::cli::EXIT_USAGE;
    };
    prepare(&data_dir, &crate::code::cli::config_dir_of(&data_dir));
    // Only a reading or a question asks a model: `status` and `forget`
    // look for no key of the API, and never ask the keychain for the
    // wiki's (`status` reads the manifest beside the sealed wiki).
    let needs_key = args.action == "read" || args.action == "ask";
    match needs_key
        .then(|| crate::code::cli::resolve_key(key))
        .flatten()
    {
        Some((base, key)) => super::install_cli(
            &data_dir,
            &base,
            &key,
            args.model.as_deref().unwrap_or(super::model::WIKI_MODEL),
        ),
        None if needs_key => {
            eprintln!("No Carpe Diem key: set SUBROSA_DEV_API_KEY, or store a key in Sub Rosa.");
            return crate::code::cli::EXIT_FAILED;
        }
        None => super::install_cli(
            &data_dir,
            "",
            &crate::redacted::Redacted::new(String::new()),
            super::model::WIKI_MODEL,
        ),
    }
    let Some(context) = super::installed() else {
        return crate::code::cli::EXIT_FAILED;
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
    let code = runtime.block_on(async move { work(&args, &context).await });
    crate::code::cli::shut(runtime);
    code
}

/// What `wiki` reads before it acts, as a run does: the person's settings
/// (their base, B5), and the file of their rules a run of the CLI names
/// (`<data>/code-cli/code-rules.json`, as its runtime's spawn would) for
/// this process. The wiki itself asks its marks of the rules of the CLI's
/// scope (`super::cli_scope`: that file and the trust answers beside it,
/// M1 and M5).
pub fn prepare(data_dir: &std::path::Path, config_dir: &std::path::Path) {
    crate::code::cli::load_settings(config_dir);
    if let Some(dir) = crate::hermes_bridge::headless::code_hermes_home(data_dir).parent() {
        crate::code::rules::use_person_dir(dir);
    }
}

/// What a reading left out for a rule the person may not expect, on stderr
/// beside its JSON line (fifth pass, B19, B21).
fn tell(reading: &super::read::Reading) {
    let note = super::ask::left_out_note(
        &reading.several_names,
        reading.several_names_count,
        reading.project_rules_lapsed,
    );
    let note = note + &super::ask::not_text_note(&reading.not_text, reading.not_text_count);
    if !note.is_empty() {
        eprintln!("{}", note.trim());
    }
}

fn print(value: &serde_json::Value, out: &mut dyn std::io::Write) {
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn stdin_is_terminal() -> bool {
    use std::io::IsTerminal as _;
    std::io::stdin().is_terminal()
}

/// Whether the person said yes to forgetting the other wikis: `--yes`, or an
/// answer at a terminal after being told how many there are and how much
/// they take. Neither (a script without `--yes`) is a refusal, said. The
/// count is of what a forgetting would remove at the time it is asked; a
/// wiki that appears between the question and the yes is forgotten too, and
/// the forgetting says what it removed.
pub(super) fn confirmed(
    args: &WikiArgs,
    context: &super::Context,
    input: &mut dyn std::io::BufRead,
    ask: &mut dyn std::io::Write,
    terminal: bool,
) -> Result<bool, crate::domain::types::AppError> {
    if args.yes {
        return Ok(true);
    }
    if !terminal {
        return Err(crate::domain::types::AppError::new(
            "code_wiki_unconfirmed",
            crate::tr!(
                "Forgetting the other wikis of this folder needs a yes: pass `--yes`, or run this in a terminal to be asked."
            ),
        ));
    }
    let folder = super::canonical(&args.dir)?;
    let own = super::own_folder(context)?;
    let found = super::store::others_found(&context.data_dir, &folder, Some(&own));
    if found.count == 0 {
        return Ok(true);
    }
    let _ = write!(
        ask,
        "{} ",
        crate::tr!(
            "Forget {count} other wiki(s) of this folder, {bytes} bytes in all? Type yes to forget them.",
            count = found.count,
            bytes = found.bytes
        )
    );
    let _ = ask.flush();
    let mut answer = String::new();
    let _ = input.read_line(&mut answer);
    Ok(["y", "yes"].contains(&answer.trim().to_lowercase().as_str()))
}

pub(super) async fn work(args: &WikiArgs, context: &super::Context) -> i32 {
    let failed = |error: crate::domain::types::AppError| {
        eprintln!("{}: {}", error.code, error.message);
        crate::code::cli::EXIT_FAILED
    };
    let mut stdout = std::io::stdout();
    match args.action.as_str() {
        "status" => match super::status_with(context, &args.dir).await {
            Ok(status) => print(
                &serde_json::to_value(status).unwrap_or_default(),
                &mut stdout,
            ),
            Err(error) => return failed(error),
        },
        "forget" if args.others => {
            // The person's yes comes first: how many and how much are told,
            // and nothing is removed without it (ninth pass, B40).
            match confirmed(
                args,
                context,
                &mut std::io::stdin().lock(),
                &mut std::io::stderr(),
                stdin_is_terminal(),
            ) {
                Ok(true) => {}
                Ok(false) => {
                    eprintln!("{}", crate::tr!("Nothing was forgotten."));
                    return crate::code::cli::EXIT_COMPLETED;
                }
                Err(error) => return failed(error),
            }
            match super::forget_others_with(context, &args.dir, true).await {
                Ok(others) => {
                    if others.linked > 0 {
                        eprintln!(
                            "{}",
                            crate::tr!(
                                "{count} folder(s) of the wikis are links: they were left as they are.",
                                count = others.linked
                            )
                        );
                    }
                    print(
                        &serde_json::json!({
                            "forgot_others": others.forgotten,
                            "busy": others.busy,
                            "linked": others.linked,
                            "failed": others.failed,
                        }),
                        &mut stdout,
                    );
                    if others.failed > 0 {
                        return crate::code::cli::EXIT_FAILED;
                    }
                }
                Err(error) => return failed(error),
            }
        }
        "forget" => match super::forget_with(context, &args.dir).await {
            Ok(forgot) => print(&serde_json::json!({"forgot": forgot}), &mut stdout),
            Err(error) => return failed(error),
        },
        "read" => match super::read_with(context, &args.dir).await {
            Ok(reading) => {
                tell(&reading);
                print(
                    &serde_json::to_value(reading).unwrap_or_default(),
                    &mut stdout,
                );
            }
            Err(error) => return failed(error),
        },
        _ => {
            if args.read_first {
                match super::read_with(context, &args.dir).await {
                    Ok(reading) => {
                        eprintln!(
                            "read {} files, {} pages written again, {} failed, ${:.4}",
                            reading.mapped.len(),
                            reading.reduced.len(),
                            reading.failed.len(),
                            reading.cost_usd
                        );
                        tell(&reading);
                    }
                    Err(error) => return failed(error),
                }
            }
            let questions = match (&args.question, &args.questions) {
                (Some(question), _) => vec![serde_json::json!({"id": "q", "question": question})],
                (None, Some(path)) => match questions_of(path) {
                    Ok(questions) => questions,
                    Err(message) => {
                        eprintln!("{message}");
                        return crate::code::cli::EXIT_USAGE;
                    }
                },
                (None, None) => return crate::code::cli::EXIT_USAGE,
            };
            let mut out: Box<dyn std::io::Write> = match &args.out {
                Some(path) => match std::fs::File::create(path) {
                    Ok(file) => Box::new(file),
                    Err(error) => {
                        eprintln!("{error}");
                        return crate::code::cli::EXIT_FAILED;
                    }
                },
                None => Box::new(std::io::stdout()),
            };
            let maps: &[bool] = match args.map.as_str() {
                "on" => &[true],
                "both" => &[false, true],
                _ => &[false],
            };
            for question in questions {
                let text = question
                    .get("question")
                    .and_then(|q| q.as_str())
                    .unwrap_or_default();
                for &repo_map in maps {
                    let mut line = question.clone();
                    match super::ask_with(
                        context,
                        &args.dir,
                        text,
                        super::ask::Options { repo_map },
                        super::Asker::Person,
                    )
                    .await
                    {
                        Ok(answer) => {
                            line["map"] = repo_map.into();
                            line["answer"] = serde_json::to_value(&answer).unwrap_or_default();
                        }
                        Err(error) => {
                            line["map"] = repo_map.into();
                            line["error"] = error.code.into();
                        }
                    }
                    print(&line, out.as_mut());
                }
            }
        }
    }
    crate::code::cli::EXIT_COMPLETED
}
