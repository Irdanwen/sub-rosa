//! `subrosa-code` arguments. Hand-parsed: one subcommand and a dozen flags do
//! not justify a parser crate in the app's dependency tree.

use std::path::PathBuf;

use crate::code::event::{ApprovalDecision, Engine, RunMode};

/// The most a run budget may be, in dollars: a typo (`--budget 200` for 2.00)
/// should fail loudly rather than spend.
pub const MAX_BUDGET_USD: f64 = 100.0;

/// What Auto does not cover in the command line, printed under the help in
/// the person's language (lot C8.1, pass 2, D6).
#[must_use]
pub fn auto_limits() -> String {
    crate::tr!("Auto in the command line runs on macOS only. The verdict on the project's tests is taken by Sub Rosa in a clean tree: the run's start, its source code alone, without its caches, its tests or its configuration, its dependency folders read-only. What acts outside the run (git hooks, the CI, the app's rules for the project) stays locked. On a terminal each card is asked of you (y/N); without one it is refused, unless --allow names it. A run its net paused cannot be resumed here: use the app for that.")
}

pub const USAGE: &str = "\
Usage: subrosa-code run --dir <folder> --model <id> --budget <usd> [options]
       subrosa-code run --resume <run_id> [options]
       subrosa-code engines [--data-dir <folder>]
       subrosa-code acp --model <id> --budget <usd> [--data-dir <folder>]
       subrosa-code trust <folder> [--fingerprint <fp> [--read-only]]
                           [--data-dir <folder>]
       subrosa-code steps <run_id> [--data-dir <folder>]
       subrosa-code rewind <run_id> --step <n> [--include-uncertain]
                           [--keep-moved-repos] [--data-dir <folder>]
       subrosa-code timeline kept <run_id> [--data-dir <folder>]
       subrosa-code timeline restore-kept <run_id> --kept <id>
                           [--data-dir <folder>]
       subrosa-code timeline set-aside-journal <run_id> [--data-dir <folder>]
       subrosa-code timeline confirm-git <run_id> [--data-dir <folder>]
       subrosa-code timeline discard-git <run_id> <path> [--unknown-origin]
                           [--data-dir <folder>]
       subrosa-code timeline set-aside-discard <run_id> <id>
                           [--data-dir <folder>]
       subrosa-code provenance verify <commit|file> [--repo <folder>]
                           [--key <base64>] [--trusted <keys.json>]
                           [--data-dir <folder>]
       subrosa-code provenance attach <run_id> <commit> [--data-dir <folder>]
       subrosa-code provenance export <run_id> [--data-dir <folder>]
       subrosa-code provenance keys [--data-dir <folder>]
       subrosa-code bundle export|inspect|replay|resume ... (bundle --help)
       subrosa-code wiki status|read|ask|forget --dir <folder> ... (ADR-0144)

Runs Sub Rosa's agent on a folder without a window and writes its events as
JSON lines on stdout (docs/code-cli.md). `acp` makes Sub Rosa an agent an
editor starts (Zed, JetBrains): it speaks the Agent Client Protocol on stdio,
one process per session, each with the budget given (docs/code/acp-engine.md).
`trust` shows whether a folder is approved, and with --fingerprint approves it
as it is now (or keeps it read-only): `run` and `acp` read that answer, and an
editor can never give it. `steps` lists a run's timeline, one
JSON line per step; `rewind` returns the folder to a step, except the files
changed by hand since, and the files a background process or an uncertain
call changed since (unless --include-uncertain). `timeline kept` lists the
versions a rewind kept aside in the store (a version it found where it
wrote, that nothing else holds); `timeline restore-kept` puts one back at
its name, keeping aside what stands there first. `timeline
set-aside-journal` sets aside the record of a stopped rewind that cannot be
read, after you kept or deleted the files it set aside: the folder's rewind
works again, and those files are recorded as ordinary files. `timeline
confirm-git` confirms that the repository at .git now (and each nested
repository's) is yours, after it was moved, replaced, or never verified:
the folder's rewind works again. `timeline discard-git` removes a .git
that appeared during the work and is not yours (a rewind never removes
one): it is archived in the timeline first. One that may have been there
before the run asks for --unknown-origin too. `timeline set-aside-discard`
sets aside the record of a discard-git that cannot be read (the id a step
names): what it covered is then an ordinary folder of the timeline, named
once. `rewind --keep-moved-repos`
keeps what a call changed in a nested repository whose branch or commit
moved during that call (by default it is undone, and named).
`provenance verify` checks a commit's provenance note (or a note in a
file) offline: its chain, its signature by a trusted key (this device's
own, `--key` and `--trusted`), its continuity, its condensations, and that
the commit's diff is what the journal recorded; it prints the verdict and
the first faulty line, and exits 0 only when verified (docs/code-cli.md).
`provenance verify` exits 4 when the note verifies but its journal does
not say the run worked in the jail (the device's own trust does not hold
then). `provenance attach` closes a run's journal on a commit and writes
it as the commit's note; `provenance export` prints a run's journal up to
its last checkpoint; `provenance keys` prints this device's public keys
and their fingerprints, to hand to a reviewer.

Options:
  --dir <folder>        The folder the run works in.
  --model <id>          A Carpe Diem model id, for example kimi-k3.
  --mode build|plan|auto
                        build may change the folder (default); plan reads it
                        and answers with a plan, the folder stays read-only;
                        auto is build with a judge in a TEE answering what
                        the rules would ask you (needs the jail, a trusted
                        folder and a key).
  --budget <usd>        The run budget in dollars. The run stops cleanly once
                        what it spent reaches it. Required for a new run.
  --resume <run_id>     Continue a run with a new turn, on the same session.
  --prompt <text>       What to do.
  --prompt-file <path>  Read what to do from a file, or from stdin with -.
  --data-dir <folder>   The app's data folder (default: this build's).
  --engine hermes|claude-code|opencode
                        Who does the work (default: hermes, Sub Rosa's
                        agent). claude-code runs Claude Code through its ACP
                        adapter (install @agentclientprotocol/claude-agent-acp
                        with npm and name its folder in
                        SUBROSA_CLAUDE_AGENT_ACP), under the sandbox, its
                        model requests counted against the run budget by
                        Sub Rosa; never given your key. opencode runs
                        `opencode acp` (found on PATH, or named in
                        SUBROSA_OPENCODE), its model the run's own proxy,
                        its configuration Sub Rosa's alone. Both: a new run
                        in a trusted folder (--trust-folder), build mode
                        only. `subrosa-code engines` lists what is installed.
  --approvals deny|once|checks
                        What a command the runtime flags gets when no one
                        is there to answer (default: deny). checks allows
                        the folder's detected checks and formatters
                        (run_checks) once each and denies the rest. On a
                        terminal, what the policy would deny is asked of you
                        instead (y/N); without one, it is denied.
  --allow <pattern>     A card whose command matches this pattern (`*` for
                        any text, for example 'python -c *') is allowed once
                        each, without asking (repeat for more).
  --trust-folder        You trust the folder as it is now (project trust):
                        its code rules count, and its builds, tests and
                        scripts run in the sandbox without asking. Without
                        it they ask, and git runs none of the repository's
                        hooks or filters. Refused for a folder that brings
                        more than Sub Rosa can check.
  --allow-host <name>   Under the sandbox the run reaches the network only
                        through a proxy of its own, which opens only the
                        hosts it is allowed: this one too, for this
                        invocation (repeat for more). Exact names only;
                        loopback and private addresses stay refused.
  --pass-env <NAME>     Under the sandbox the run sees only a closed list of
                        your environment (who you are, locale, terminal, temp
                        folder): this variable too, as it is (repeat). A
                        name a secret wears is refused: use --mask-env.
  --mask-env <NAME>     This variable too, but only as a stand-in that
                        authenticates nothing: its value never enters the
                        sandbox (repeat).
  -h, --help            Show this help.
  -V, --version         Show the version.
";

#[derive(Clone, Debug, PartialEq)]
pub enum Invocation {
    Run(RunArgs),
    Steps(TimelineArgs),
    Rewind(TimelineArgs),
    Kept(TimelineArgs),
    RestoreKept(TimelineArgs),
    SetAsideJournal(TimelineArgs),
    ConfirmGit(TimelineArgs),
    DiscardGit(TimelineArgs),
    SetAsideDiscard(TimelineArgs),
    /// `acp` (lot C8.7): Sub Rosa as an editor's ACP agent.
    Acp(super::acp_engine::args::AcpArgs),
    /// `__acp-session`: one editor session's process, started by `acp`.
    AcpSession(super::acp_engine::args::SessionArgs),
    /// `trust <folder>` (lot C8.7): a folder's standing, and its approval.
    Trust(super::acp_engine::args::TrustArgs),
    /// `engines [--data-dir <folder>]` (lot C4.5): the engines installed.
    Engines(Option<PathBuf>),
    /// `serve`, `submit`, `jobs`, `account`, `approvals` (lot C6.4): the
    /// CLI as a service on a machine of the person's (Unix).
    #[cfg(unix)]
    Server(crate::code::server::Command),
    /// `serve --help` and its siblings.
    #[cfg(unix)]
    ServerHelp,
    /// `provenance verify|attach|export` (lot C8.2, ADR-0131).
    Provenance(ProvenanceArgs),
    /// `bundle export|inspect|replay|resume` (lot C8.8, ADR-0143).
    Bundle(crate::code::bundle::cli::BundleArgs),
    /// `wiki status|read|ask|forget` (lot C8.3, ADR-0144).
    Wiki(crate::code::wiki::cli::WikiArgs),
    Help,
    Version,
}

/// `provenance verify <commit|file>`, `attach <run> <commit>`, `export <run>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProvenanceArgs {
    /// `verify`, `attach` or `export`.
    pub command: String,
    /// The commit or the file (`verify`), the run (`attach`, `export`).
    pub target: String,
    /// `attach`: the commit.
    pub commit: Option<String>,
    /// `verify`: the repository (default: the current folder).
    pub repo: Option<PathBuf>,
    /// `verify`: public keys trusted besides this device's own.
    pub keys: Vec<String>,
    pub trusted: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
}

fn parse_provenance<I: Iterator<Item = String>>(mut args: I) -> Result<ProvenanceArgs, String> {
    let usage = "`provenance` takes `verify <commit|file>`, `attach <run_id> <commit>`, `export <run_id>` or `keys`. Try `subrosa-code --help`.";
    let command = args.next().ok_or(usage)?;
    if !matches!(command.as_str(), "verify" | "attach" | "export" | "keys") {
        return Err(usage.into());
    }
    let mut out = ProvenanceArgs {
        command: command.clone(),
        ..ProvenanceArgs::default()
    };
    let mut positional = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("`{name}` takes a value."));
        match arg.as_str() {
            "--data-dir" if out.data_dir.is_none() => {
                out.data_dir = Some(data_folder(value("--data-dir")?)?);
            }
            "--repo" if command == "verify" && out.repo.is_none() => {
                out.repo = Some(PathBuf::from(value("--repo")?));
            }
            "--key" if command == "verify" => out.keys.push(value("--key")?),
            "--trusted" if command == "verify" && out.trusted.is_none() => {
                out.trusted = Some(PathBuf::from(value("--trusted")?));
            }
            other if other.starts_with('-') => {
                return Err(format!("`provenance {command}` does not take `{other}`."))
            }
            _ => positional.push(arg),
        }
    }
    let wanted = match command.as_str() {
        "attach" => 2,
        "keys" => 0,
        _ => 1,
    };
    if positional.len() != wanted {
        return Err(usage.into());
    }
    if command == "keys" {
        return Ok(out);
    }
    out.target = positional.remove(0);
    if command == "attach" {
        out.commit = positional.pop();
    }
    if command != "verify" {
        parse_run_id(&out.target)?;
    }
    Ok(out)
}

/// `steps` and `rewind`.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineArgs {
    pub run_id: String,
    pub step: Option<u32>,
    pub data_dir: Option<PathBuf>,
    /// `rewind --include-uncertain`.
    pub include_uncertain: bool,
    /// `timeline restore-kept --kept <id>`.
    pub kept: Option<String>,
    /// `timeline discard-git <run_id> <path>`: the `.git` to remove; or
    /// `timeline set-aside-discard <run_id> <id>`: the record to set aside.
    pub path: Option<String>,
    /// `timeline discard-git --unknown-origin`: the second confirmation for
    /// a `.git` that may predate the run.
    pub unknown_origin: bool,
    /// `rewind --keep-moved-repos`.
    pub keep_moved_repos: bool,
}

fn parse_timeline<I: Iterator<Item = String>>(
    mut args: I,
    command: &str,
) -> Result<TimelineArgs, String> {
    let run_id = parse_run_id(
        &args
            .next()
            .ok_or_else(|| format!("`{command}` needs a run id."))?,
    )?;
    let mut step = None;
    let mut data_dir = None;
    let mut include_uncertain = false;
    let mut kept = None;
    let mut path = None;
    let mut unknown_origin = false;
    let mut keep_moved_repos = false;
    while let Some(flag) = args.next() {
        if matches!(command, "discard-git" | "set-aside-discard")
            && path.is_none()
            && !flag.starts_with("--")
        {
            path = Some(flag);
            continue;
        }
        if command == "rewind" && flag == "--include-uncertain" {
            include_uncertain = true;
            continue;
        }
        if command == "rewind" && flag == "--keep-moved-repos" {
            keep_moved_repos = true;
            continue;
        }
        if command == "discard-git" && flag == "--unknown-origin" {
            unknown_origin = true;
            continue;
        }
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                (name.to_string(), Some(value.to_string()))
            }
            _ => (flag.clone(), None),
        };
        let mut value = || -> Result<String, String> {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("`{name}` needs a value."))
        };
        match name.as_str() {
            "--step" if command == "rewind" => {
                let raw = value()?;
                let n = raw
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("`--step` is a step number, not `{raw}`."))?;
                set_once(&mut step, n, &name)?;
            }
            "--data-dir" => set_once(&mut data_dir, data_folder(value()?)?, &name)?,
            "--kept" if command == "restore-kept" => set_once(&mut kept, value()?, &name)?,
            other => {
                return Err(format!(
                    "Unknown option `{other}`. Try `subrosa-code --help`."
                ))
            }
        }
    }
    if command == "rewind" && step.is_none() {
        return Err("`rewind` needs `--step <n>`.".into());
    }
    if command == "restore-kept" && kept.is_none() {
        return Err("`timeline restore-kept` needs `--kept <id>`.".into());
    }
    if command == "discard-git" && path.is_none() {
        return Err("`timeline discard-git` needs the path of the .git to remove.".into());
    }
    if command == "set-aside-discard" && path.is_none() {
        return Err("`timeline set-aside-discard` needs the id of the record to set aside.".into());
    }
    Ok(TimelineArgs {
        run_id,
        step,
        data_dir,
        include_uncertain,
        kept,
        path,
        unknown_origin,
        keep_moved_repos,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum PromptSource {
    Text(String),
    File(PathBuf),
    Stdin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunArgs {
    pub dir: Option<PathBuf>,
    pub model: Option<String>,
    pub mode: Option<RunMode>,
    pub budget_usd: Option<f64>,
    pub resume: Option<String>,
    pub prompt: PromptSource,
    pub data_dir: Option<PathBuf>,
    pub approvals: ApprovalPolicy,
    /// `--trust-folder`: the person trusts the folder as it is now.
    pub trust_folder: bool,
    /// `--allow-host <name>` (repeated): exact host names this invocation
    /// of the run may reach through its proxy (lot C4.1).
    pub allow_hosts: Vec<String>,
    /// `--allow <pattern>` (repeated, lot C8.1 pass 3): what the person
    /// typed at the launch that a card's command may match (`*` stands for
    /// any text) to be allowed once each, without the prompt.
    pub allow: Vec<String>,
    /// `--pass-env <NAME>` (repeated): variables of the person's
    /// environment the run sees as they are (the rest is a closed list).
    pub pass_env: Vec<String>,
    /// `--mask-env <NAME>` (repeated): variables the run sees only as a
    /// stand-in, never their value.
    pub mask_env: Vec<String>,
    /// `--engine hermes|claude-code|opencode` (lots C4.3, C4.4): who does
    /// the work, chosen per run.
    pub engine: Engine,
    /// A bundle driving the run (lot C8.8): its replay's player, or the
    /// run's id chosen in advance. Never from the command line.
    pub bundle: Option<crate::code::bundle::replay::Hook>,
}

/// What a run without anyone to answer does with what the runtime asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalPolicy {
    /// Refuse everything (the default).
    Deny,
    /// Allow each request once.
    Once,
    /// Allow the folder's detected checks and project formatters
    /// (`run_checks`) once each, refuse the rest like `Deny`. For a folder
    /// trusted by construction, such as a bench task (ADR-0122 addendum).
    Checks,
    /// A bundle's replay (lot C8.8, second pass): each request asked of the
    /// person at the terminal (`y` allows it once); without a terminal,
    /// refused. Never from the command line of `run`.
    Terminal,
}

/// The runtime rules [`ApprovalPolicy::Checks`] allows.
pub const CHECK_RULE_PREFIXES: &[&str] =
    &["plugin_rule:subrosa_checks:", "plugin_rule:subrosa_format:"];

impl ApprovalPolicy {
    /// Whether the run is offered the folder's checks (`run_checks`). Under
    /// `Deny` it is not: a check refused by policy would read to the model
    /// as refused by the person, whose refusal it must never work around.
    #[must_use]
    pub fn offers_checks(self) -> bool {
        !matches!(self, Self::Deny | Self::Terminal)
    }

    /// The policy as `--approvals` names it.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::Once => "once",
            Self::Checks => "checks",
            Self::Terminal => "terminal",
        }
    }

    /// The decision for a command request whose rule is `rule`.
    #[must_use]
    pub fn decide(self, rule: Option<&str>) -> ApprovalDecision {
        let check = rule.is_some_and(|rule| {
            CHECK_RULE_PREFIXES
                .iter()
                .any(|prefix| rule.starts_with(prefix))
        });
        match self {
            Self::Once => ApprovalDecision::Once,
            Self::Checks if check => ApprovalDecision::Once,
            Self::Checks | Self::Deny | Self::Terminal => ApprovalDecision::Deny,
        }
    }
}

/// Parses everything after the program name.
pub fn parse<I, S>(args: I) -> Result<Invocation, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut args = args.into_iter().map(Into::into).peekable();
    match args.next().as_deref() {
        None | Some("-h" | "--help" | "help") => return Ok(Invocation::Help),
        Some("-V" | "--version") => return Ok(Invocation::Version),
        Some("engines") => {
            let mut data_dir = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--data-dir" if data_dir.is_none() => {
                        data_dir = Some(data_folder(
                            args.next().ok_or("`--data-dir` takes a folder.")?,
                        )?);
                    }
                    other => return Err(format!("`engines` takes --data-dir only, not `{other}`.")),
                }
            }
            return Ok(Invocation::Engines(data_dir));
        }
        #[cfg(unix)]
        Some(command @ ("serve" | "submit" | "jobs" | "account" | "approvals")) => {
            let rest: Vec<String> = args.collect();
            if command != "submit" && rest.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
                return Ok(Invocation::ServerHelp);
            }
            return crate::code::server::parse(command, rest.into_iter()).map(Invocation::Server);
        }
        Some("acp") => {
            return super::acp_engine::args::parse_acp(args).map(Invocation::Acp);
        }
        Some(super::acp_engine::args::SESSION_COMMAND) => {
            return super::acp_engine::args::parse_session(args).map(Invocation::AcpSession);
        }
        Some("trust") => {
            return super::acp_engine::args::parse_trust(args).map(Invocation::Trust);
        }
        Some("run") => {}
        Some("provenance") => return parse_provenance(args).map(Invocation::Provenance),
        Some("bundle") => return crate::code::bundle::cli::parse(args).map(Invocation::Bundle),
        Some("wiki") => return crate::code::wiki::cli::parse(args).map(Invocation::Wiki),
        Some("steps") => return parse_timeline(args, "steps").map(Invocation::Steps),
        Some("rewind") => return parse_timeline(args, "rewind").map(Invocation::Rewind),
        Some("timeline") => {
            return match args.next().as_deref() {
                Some("kept") => parse_timeline(args, "kept").map(Invocation::Kept),
                Some("restore-kept") => {
                    parse_timeline(args, "restore-kept").map(Invocation::RestoreKept)
                }
                Some("set-aside-journal") => {
                    parse_timeline(args, "set-aside-journal").map(Invocation::SetAsideJournal)
                }
                Some("confirm-git") => {
                    parse_timeline(args, "confirm-git").map(Invocation::ConfirmGit)
                }
                Some("discard-git") => {
                    parse_timeline(args, "discard-git").map(Invocation::DiscardGit)
                }
                Some("set-aside-discard") => {
                    parse_timeline(args, "set-aside-discard").map(Invocation::SetAsideDiscard)
                }
                _ => Err(
                    "`timeline` takes `kept`, `restore-kept`, `set-aside-journal`, `confirm-git`, `discard-git` or `set-aside-discard`. Try `subrosa-code --help`."
                        .into(),
                ),
            }
        }
        Some(other) => {
            return Err(format!(
                "Unknown command `{other}`. Try `subrosa-code --help`."
            ))
        }
    }

    let mut dir = None;
    let mut model = None;
    let mut mode = None;
    let mut budget_usd = None;
    let mut resume = None;
    let mut prompt = None;
    let mut data_dir = None;
    let mut approvals = ApprovalPolicy::Deny;
    let mut trust_folder = false;
    let mut allow_hosts = Vec::new();
    let mut allow = Vec::new();
    let mut mask_env = Vec::new();
    let mut pass_env = Vec::new();
    let mut engine = None;

    while let Some(flag) = args.next() {
        if matches!(flag.as_str(), "-h" | "--help") {
            return Ok(Invocation::Help);
        }
        if flag == "--trust-folder" {
            trust_folder = true;
            continue;
        }
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                (name.to_string(), Some(value.to_string()))
            }
            _ => (flag.clone(), None),
        };
        let mut value = || -> Result<String, String> {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("`{name}` needs a value."))
        };
        match name.as_str() {
            "--dir" => set_once(&mut dir, PathBuf::from(value()?), &name)?,
            "--model" => {
                let id = value()?.trim().to_string();
                if id.is_empty() || id.chars().any(char::is_whitespace) {
                    return Err("`--model` takes a model id, for example kimi-k3.".into());
                }
                set_once(&mut model, id, &name)?;
            }
            "--mode" => {
                let parsed = match value()?.as_str() {
                    "build" => RunMode::Build,
                    "plan" => RunMode::Plan,
                    "auto" => RunMode::Auto,
                    other => {
                        return Err(format!("`--mode` is build, plan or auto, not `{other}`."))
                    }
                };
                set_once(&mut mode, parsed, &name)?;
            }
            "--budget" => set_once(&mut budget_usd, parse_budget(&value()?)?, &name)?,
            "--resume" => set_once(&mut resume, parse_run_id(&value()?)?, &name)?,
            "--prompt" => {
                let text = value()?;
                if text.trim().is_empty() {
                    return Err("`--prompt` is empty.".into());
                }
                set_once(
                    &mut prompt,
                    PromptSource::Text(text),
                    "--prompt or --prompt-file",
                )?;
            }
            "--prompt-file" => {
                let path = value()?;
                let source = if path == "-" {
                    PromptSource::Stdin
                } else {
                    PromptSource::File(PathBuf::from(path))
                };
                set_once(&mut prompt, source, "--prompt or --prompt-file")?;
            }
            "--data-dir" => set_once(&mut data_dir, data_folder(value()?)?, &name)?,
            "--allow-host" => {
                let host = value()?.trim().to_string();
                if host.is_empty() || host.contains('*') || host.chars().any(char::is_whitespace) {
                    return Err(
                        "`--allow-host` takes one exact host name, for example registry.npmjs.org."
                            .into(),
                    );
                }
                allow_hosts.push(host);
            }
            "--allow" => {
                let pattern = value()?.trim().to_string();
                if pattern.is_empty() || pattern == "*" {
                    return Err("`--allow` takes a pattern of a command, for example 'python -c *'; `*` alone would allow everything.".into());
                }
                allow.push(pattern);
            }
            "--pass-env" => {
                let name = value()?.trim().to_string();
                if !crate::code::egress_proxy::masking::maskable(&name) {
                    return Err("`--pass-env` takes a variable name, for example RUST_LOG.".into());
                }
                // A name a secret wears (the secret files' list of words,
                // lot C3.5): its value would enter the sandbox as it is
                // (audit of C4.1).
                if crate::code::rules::secret_formats::sensitive_key(&name) {
                    return Err(format!(
                        "`--pass-env {name}` would give the run this variable's value as it is, and {name} is named like a secret. Use `--mask-env {name}`: the run then sees only a stand-in, swapped for the value only toward the hosts the run may reach."
                    ));
                }
                pass_env.push(name);
            }
            "--mask-env" => {
                let name = value()?.trim().to_string();
                if !crate::code::egress_proxy::masking::maskable(&name) {
                    return Err("`--mask-env` takes a variable name, for example NPM_TOKEN.".into());
                }
                mask_env.push(name);
            }
            "--engine" => {
                let parsed = match value()?.as_str() {
                    "hermes" => Engine::Hermes,
                    "claude-code" => Engine::ClaudeCode,
                    "opencode" => Engine::Opencode,
                    other => {
                        return Err(format!(
                            "`--engine` is hermes, claude-code or opencode, not `{other}`."
                        ))
                    }
                };
                set_once(&mut engine, parsed, &name)?;
            }
            "--approvals" => {
                approvals = match value()?.as_str() {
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
            other => {
                return Err(format!(
                    "Unknown option `{other}`. Try `subrosa-code --help`."
                ))
            }
        }
    }

    let prompt = prompt.ok_or("A run needs `--prompt` or `--prompt-file`.")?;
    if resume.is_none() {
        if dir.is_none() {
            return Err("A new run needs `--dir`.".into());
        }
        if model.is_none() {
            return Err("A new run needs `--model`.".into());
        }
        if budget_usd.is_none() {
            return Err(
                "A new run needs `--budget`: it spends with no one watching, so it needs a limit."
                    .into(),
            );
        }
    }
    Ok(Invocation::Run(RunArgs {
        dir,
        model,
        mode,
        budget_usd,
        resume,
        prompt,
        data_dir,
        approvals,
        trust_folder,
        allow_hosts,
        allow,
        pass_env,
        mask_env,
        engine: engine.unwrap_or(Engine::Hermes),
        bundle: None,
    }))
}

/// A `--data-dir` folder, made absolute against the folder the command
/// runs in, before anything uses it (lot C8.2, finishing, D1): a relative
/// folder kept as typed would be read against whatever folder a later
/// step runs in. Its canonical form is taken where it is opened
/// (`runs::open_pool`), once it exists.
pub fn data_folder(raw: impl Into<PathBuf>) -> Result<PathBuf, String> {
    let raw = raw.into();
    if raw.as_os_str().is_empty() {
        return Err("`--data-dir` takes a folder, not an empty name.".into());
    }
    std::path::absolute(&raw).map_err(|error| {
        format!(
            "`--data-dir {}` cannot be made absolute: {error}.",
            raw.display()
        )
    })
}

fn set_once<T>(slot: &mut Option<T>, value: T, name: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("`{name}` is given twice."));
    }
    *slot = Some(value);
    Ok(())
}

/// A positive dollar amount, `$` and a decimal comma tolerated.
pub fn parse_budget(raw: &str) -> Result<f64, String> {
    let cleaned = raw.trim().trim_start_matches('$').replace(',', ".");
    let value: f64 = cleaned
        .parse()
        .map_err(|_| format!("`--budget` is an amount in dollars, not `{raw}`."))?;
    if !value.is_finite() || value <= 0.0 {
        return Err("`--budget` must be more than zero.".into());
    }
    if value > MAX_BUDGET_USD {
        return Err(format!(
            "`--budget` is capped at {MAX_BUDGET_USD} dollars for one run."
        ));
    }
    Ok(value)
}

/// A run id names a file in the data folder, so it is held to a plain shape:
/// no separator, no dot, no traversal.
pub fn parse_run_id(raw: &str) -> Result<String, String> {
    let id = raw.trim();
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
    if valid {
        Ok(id.to_string())
    } else {
        Err(format!("`{raw}` is not a run id."))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_timeline_subcommands_take_a_run_and_a_step() {
        assert_eq!(
            parse(["steps", "run_1"]).unwrap(),
            Invocation::Steps(TimelineArgs {
                run_id: "run_1".into(),
                step: None,
                data_dir: None,
                include_uncertain: false,
                kept: None,
                path: None,
                unknown_origin: false,
                keep_moved_repos: false,
            })
        );
        assert_eq!(
            parse(["rewind", "run_1", "--step", "2", "--data-dir=/d"]).unwrap(),
            Invocation::Rewind(TimelineArgs {
                run_id: "run_1".into(),
                step: Some(2),
                data_dir: Some(PathBuf::from("/d")),
                include_uncertain: false,
                kept: None,
                path: None,
                unknown_origin: false,
                keep_moved_repos: false,
            })
        );
        assert!(matches!(
            parse(["rewind", "run_1", "--step", "2", "--include-uncertain"]).unwrap(),
            Invocation::Rewind(TimelineArgs {
                include_uncertain: true,
                ..
            })
        ));
        assert!(parse(["steps", "run_1", "--include-uncertain"]).is_err());
        assert!(parse(["rewind", "run_1"]).is_err());
        assert!(parse(["rewind", "../x", "--step", "1"]).is_err());
        assert!(parse(["steps", "run_1", "--step", "1"]).is_err());
        assert!(parse(["rewind", "run_1", "--step", "-1"]).is_err());
        assert!(matches!(
            parse(["timeline", "discard-git", "run_1", "tools/.git"]).unwrap(),
            Invocation::DiscardGit(TimelineArgs { path: Some(path), .. }) if path == "tools/.git"
        ));
        assert!(parse(["timeline", "discard-git", "run_1"]).is_err());
        assert!(matches!(
            parse([
                "timeline",
                "discard-git",
                "run_1",
                "a/.git",
                "--unknown-origin"
            ])
            .unwrap(),
            Invocation::DiscardGit(TimelineArgs {
                unknown_origin: true,
                ..
            })
        ));
        assert!(matches!(
            parse(["timeline", "set-aside-discard", "run_1", "0f0f"]).unwrap(),
            Invocation::SetAsideDiscard(TimelineArgs { path: Some(id), .. }) if id == "0f0f"
        ));
        assert!(parse(["timeline", "set-aside-discard", "run_1"]).is_err());
        assert!(matches!(
            parse(["rewind", "run_1", "--step", "0", "--keep-moved-repos"]).unwrap(),
            Invocation::Rewind(TimelineArgs {
                keep_moved_repos: true,
                ..
            })
        ));
    }

    fn run(args: &[&str]) -> Result<RunArgs, String> {
        match parse(std::iter::once("run").chain(args.iter().copied()))? {
            Invocation::Run(args) => Ok(args),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_new_run_reads_every_flag() {
        let args = run(&[
            "--dir",
            "/work/repo",
            "--model",
            "kimi-k2-7-code",
            "--mode",
            "plan",
            "--budget",
            "0.5",
            "--prompt",
            "crée hello.py",
            "--data-dir=/data",
            "--approvals",
            "once",
        ])
        .unwrap();
        assert_eq!(args.dir, Some(PathBuf::from("/work/repo")));
        assert_eq!(args.model.as_deref(), Some("kimi-k2-7-code"));
        assert_eq!(args.mode, Some(RunMode::Plan));
        // Auto (lot C8.1) is read too; whether it may run is the run's.
        let auto = run(&[
            "--dir", "/w", "--model", "m", "--budget", "1", "--prompt", "p", "--mode", "auto",
        ])
        .unwrap();
        assert_eq!(auto.mode, Some(RunMode::Auto));
        assert_eq!(args.budget_usd, Some(0.5));
        assert_eq!(args.prompt, PromptSource::Text("crée hello.py".into()));
        assert_eq!(args.data_dir, Some(PathBuf::from("/data")));
        assert_eq!(args.approvals, ApprovalPolicy::Once);
        assert_eq!(args.resume, None);
    }

    #[test]
    fn a_new_run_needs_a_folder_a_model_a_budget_and_a_prompt() {
        let base = [
            "--dir", "/w", "--model", "m", "--budget", "1", "--prompt", "p",
        ];
        assert!(run(&base).is_ok());
        for missing in ["--dir", "--model", "--budget", "--prompt"] {
            let index = base.iter().position(|a| *a == missing).unwrap();
            let mut args = base.to_vec();
            args.drain(index..index + 2);
            let error = run(&args).unwrap_err();
            assert!(
                error.contains(missing.trim_start_matches("--")) || error.contains("prompt"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_resume_takes_the_rest_from_the_run() {
        let args = run(&["--resume", "run_abc-1", "--prompt-file", "-"]).unwrap();
        assert_eq!(args.resume.as_deref(), Some("run_abc-1"));
        assert_eq!(args.prompt, PromptSource::Stdin);
        assert_eq!(args.budget_usd, None);
    }

    #[test]
    fn mistakes_are_refused_with_a_reason() {
        assert!(run(&["--resume", "../etc/passwd", "--prompt", "p"]).is_err());
        assert!(
            run(&["--resume", "r", "--prompt", "p", "--prompt-file", "f"])
                .unwrap_err()
                .contains("twice")
        );
        assert!(run(&["--resume", "r", "--prompt", "p", "--mode", "yolo"]).is_err());
        assert!(run(&["--resume", "r", "--prompt", "p", "--budget", "0"]).is_err());
        assert!(run(&["--resume", "r", "--prompt", "p", "--budget", "250"]).is_err());
        assert!(run(&["--resume", "r", "--prompt", "p", "--model", "two words"]).is_err());
        assert!(run(&["--resume", "r", "--prompt", "p", "--frobnicate"]).is_err());
        assert!(run(&["--resume", "r", "--prompt"])
            .unwrap_err()
            .contains("needs a value"));
        assert!(parse(["deploy"]).is_err());
    }

    /// The model the help and the refusal give as an example is one the
    /// operator serves (audit of 2026-12-04, B4: it named a withdrawn one).
    #[test]
    fn the_examples_of_the_model_option_are_served_models() {
        let Err(refusal) = parse(["run", "--model", ""]) else {
            panic!("an empty model is refused");
        };
        for text in [USAGE.to_string(), refusal] {
            let after = text
                .split("for example ")
                .nth(1)
                .unwrap_or_else(|| panic!("no example in: {text}"));
            let model: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
                .collect();
            let model = model.trim_end_matches('.');
            assert!(
                crate::code::team::roles::tabled_privacy(model).is_some(),
                "{model} is not a model the operator serves"
            );
        }
    }

    #[test]
    fn help_and_version_need_no_run() {
        assert_eq!(parse(Vec::<String>::new()).unwrap(), Invocation::Help);
        assert_eq!(parse(["engines"]).unwrap(), Invocation::Engines(None));
        assert_eq!(
            parse(["engines", "--data-dir", "/d"]).unwrap(),
            Invocation::Engines(Some(PathBuf::from("/d")))
        );
        assert!(parse(["engines", "--json"]).is_err());
        assert!(parse(["engines", "--data-dir", "/d", "--data-dir", "/e"]).is_err());
        // The engine is chosen per run (lot C4.5), Hermes when none is named.
        for (name, engine) in [
            ("hermes", Engine::Hermes),
            ("claude-code", Engine::ClaudeCode),
            ("opencode", Engine::Opencode),
        ] {
            let parsed = parse([
                "run", "--dir", "/w", "--model", "m", "--budget", "1", "--prompt", "x", "--engine",
                name,
            ]);
            assert!(
                matches!(parsed, Ok(Invocation::Run(ref args)) if args.engine == engine),
                "{name}"
            );
        }
        assert!(matches!(
            parse(["run", "--dir", "/w", "--model", "m", "--budget", "1", "--prompt", "x"]),
            Ok(Invocation::Run(ref args)) if args.engine == Engine::Hermes
        ));
        assert!(parse([
            "run", "--dir", "/w", "--model", "m", "--budget", "1", "--prompt", "x", "--engine",
            "codex"
        ])
        .is_err());
        assert_eq!(parse(["--help"]).unwrap(), Invocation::Help);
        assert_eq!(parse(["run", "--help"]).unwrap(), Invocation::Help);
        assert_eq!(parse(["-V"]).unwrap(), Invocation::Version);
    }

    #[test]
    fn a_budget_reads_like_money() {
        assert_eq!(parse_budget("$2").unwrap(), 2.0);
        assert_eq!(parse_budget("0,03").unwrap(), 0.03);
        assert!(parse_budget("NaN").is_err());
        assert!(parse_budget("-1").is_err());
    }

    /// `--approvals checks` lets the folder's detected checks and project
    /// formatters through once and denies everything else, a dangerous
    /// command included.
    #[test]
    fn the_checks_policy_allows_detected_checks_only() {
        let args = run(&[
            "--dir",
            "/work/repo",
            "--model",
            "kimi-k2-7-code",
            "--budget",
            "0.5",
            "--prompt",
            "fix it",
            "--approvals",
            "checks",
        ])
        .unwrap();
        assert_eq!(args.approvals, ApprovalPolicy::Checks);
        let checks = ApprovalPolicy::Checks;
        assert_eq!(
            checks.decide(Some("plugin_rule:subrosa_checks:0123456789abcdef")),
            ApprovalDecision::Once
        );
        assert_eq!(
            checks.decide(Some("plugin_rule:subrosa_format:0123456789abcdef")),
            ApprovalDecision::Once
        );
        for other in [
            Some("recursive delete"),
            Some("plugin_rule:subrosa_connector:mcp__x"),
            Some("plugin_rule:subrosa_checks_evil"),
            None,
        ] {
            assert_eq!(checks.decide(other), ApprovalDecision::Deny, "{other:?}");
        }
        assert_eq!(
            ApprovalPolicy::Deny.decide(Some("plugin_rule:subrosa_checks:0123456789abcdef")),
            ApprovalDecision::Deny
        );
        assert_eq!(ApprovalPolicy::Once.decide(None), ApprovalDecision::Once);
        assert!(parse(["run", "--approvals", "always"]).is_err());
        // A run that refuses everything is not offered the checks at all.
        assert!(!ApprovalPolicy::Deny.offers_checks());
        assert!(ApprovalPolicy::Checks.offers_checks());
        assert!(ApprovalPolicy::Once.offers_checks());
    }

    /// Audit of C4.1: `--pass-env` refuses a name a secret wears (the
    /// secret files' list of words, lot C3.5) and says to use `--mask-env`;
    /// an ordinary name passes, and the same secret's name is masked.
    #[test]
    fn pass_env_refuses_a_secrets_name_and_points_to_mask_env() {
        let run = |extra: &[&str]| {
            let mut args = vec![
                "--dir", "/w", "--model", "m", "--budget", "1", "--prompt", "p",
            ];
            args.extend_from_slice(extra);
            run(&args)
        };
        for name in [
            "GITHUB_TOKEN",
            "OPENAI_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "DB_PASSWORD",
            "NPM_AUTH",
            "GCP_CREDENTIALS",
            "github_token",
        ] {
            let refused = run(&["--pass-env", name]).unwrap_err();
            assert!(refused.contains(&format!("--mask-env {name}")), "{refused}");
            assert!(refused.contains("named like a secret"), "{refused}");
            assert!(run(&["--mask-env", name]).is_ok(), "{name}");
        }
        for name in ["RUST_LOG", "NODE_OPTIONS", "LANG", "CI"] {
            assert!(run(&["--pass-env", name]).is_ok(), "{name}");
        }
    }

    #[test]
    fn provenance_takes_its_three_commands_and_nothing_else() {
        let Invocation::Provenance(verify) = parse([
            "provenance",
            "verify",
            "HEAD",
            "--repo",
            "/r",
            "--key",
            "k1",
            "--key",
            "k2",
        ])
        .unwrap() else {
            panic!("verify");
        };
        assert_eq!(verify.target, "HEAD");
        assert_eq!(verify.repo, Some(PathBuf::from("/r")));
        assert_eq!(verify.keys, vec!["k1".to_string(), "k2".to_string()]);
        let Invocation::Provenance(attach) =
            parse(["provenance", "attach", "run_1", "abc"]).unwrap()
        else {
            panic!("attach");
        };
        assert_eq!(
            (attach.target.as_str(), attach.commit.as_deref()),
            ("run_1", Some("abc"))
        );
        assert!(parse(["provenance"]).is_err());
        assert!(parse(["provenance", "sign", "x"]).is_err());
        assert!(parse(["provenance", "verify"]).is_err());
        assert!(parse(["provenance", "verify", "a", "b"]).is_err());
        assert!(parse(["provenance", "attach", "run_1"]).is_err());
        assert!(parse(["provenance", "attach", "../x", "abc"]).is_err());
        assert!(parse(["provenance", "export", "run_1", "--key", "k"]).is_err());
        assert!(parse(["provenance", "verify", "HEAD", "--force"]).is_err());
    }

    /// Lot C8.2, finishing, D1: every `--data-dir` is absolute once
    /// parsed, a relative one read against the folder the command runs in,
    /// an absolute one kept; an empty one refused.
    #[test]
    fn every_data_dir_is_absolute_once_parsed() {
        let here = std::env::current_dir().unwrap();
        let rel = here.join("rel-data");
        let Invocation::Provenance(provenance) =
            parse(["provenance", "export", "run_1", "--data-dir", "rel-data"]).unwrap()
        else {
            panic!("provenance");
        };
        assert_eq!(provenance.data_dir, Some(rel.clone()));
        let Invocation::Steps(steps) = parse(["steps", "run_1", "--data-dir", "rel-data"]).unwrap()
        else {
            panic!("steps");
        };
        assert_eq!(steps.data_dir, Some(rel.clone()));
        assert_eq!(
            parse(["engines", "--data-dir", "rel-data"]).unwrap(),
            Invocation::Engines(Some(rel.clone()))
        );
        let run_args = run(&[
            "--dir",
            "/w",
            "--model",
            "m",
            "--budget",
            "1",
            "--prompt",
            "x",
            "--data-dir",
            "rel-data",
        ])
        .unwrap();
        assert_eq!(run_args.data_dir, Some(rel));
        assert_eq!(data_folder("/d").unwrap(), PathBuf::from("/d"));
        assert!(data_folder("").is_err());
        assert!(parse(["steps", "run_1", "--data-dir", ""]).is_err());
    }
}
