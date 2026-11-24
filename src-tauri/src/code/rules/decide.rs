//! One decision (ADR-0126): every command of the line judged on its own,
//! the most restrictive answer kept.
//!
//! For one command, the reasons add up and the strictest wins: what the
//! rules say about the command (the last rule that matches; none means
//! `ask`), what they say about each path out of the project
//! (`external_directory`), and the floors no rule lowers (a construction
//! no rule can judge, a path that cannot be resolved, a write to the
//! project folder itself or its `.git`). A `deny` is never lowered by
//! anything.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::paths::{place, Place};
use super::shell::{self, Sub, Word};
use super::{arity, schema, secret_index, secret_names, secrets, Action, RuleSet, Source};

/// Where the call runs.
#[derive(Clone, Debug)]
pub struct Context {
    /// The project folder, canonical; `None` when no run names one.
    pub root: Option<PathBuf>,
    /// The folder the command starts in; `None` when it cannot be told.
    pub cwd: Option<PathBuf>,
    pub home: PathBuf,
    /// Whether the runtime runs under the write jail and the folder is
    /// trusted: the jailed rules (`sandboxed` rules) count only then (lot
    /// C3.2).
    pub sandboxed: bool,
    /// Whether the runtime runs under the jail, trusted or not: its kernel
    /// holds the agent's secret files (lot C3.5) whatever the trust (merge
    /// of C3.2 and C3.5).
    pub jailed: bool,
    /// Whether `sed` is `/usr/bin/sed` in the run's `PATH` (BSD's, which
    /// reads a separate `-i`'s next word as its suffix).
    pub sed_bsd: bool,
    /// The variables out of the engine's list that the terminal's own
    /// environment changed since its first snapshot: every command it then
    /// runs may resolve or behave otherwise, so a command line is asked.
    /// [`super::ENV_UNKNOWN`] when the environment could not be read.
    pub env_changed: Vec<String>,
    /// Whether the bash that runs the line leaves `.` and `..` out of
    /// `.*` (`globskipdots`, bash 5.2 and later). The rules never know it
    /// for sure, and judge with `false`: bash 3.2's `.` and `..` are
    /// judged too, the union of both; the oracle sets the bash it runs.
    pub glob_skips_dots: bool,
    /// Whether the person trusts the project folder (lot C3.2): until then,
    /// a write the runtime follows with the folder's own linter asks
    /// ([`folder_linter`]).
    pub trusted: bool,
    /// The run's own temp folder in Auto (lot C8.1, pass 4), canonical: a
    /// path under it is judged as one in the project. Only that folder,
    /// never `/tmp` or `/private/tmp` in general.
    pub run_workdir: Option<PathBuf>,
}

/// Hermes' shell linters, by extension: what the runtime runs to check a
/// file it just wrote (`tools/file_operations.py`, `LINTERS` without the
/// extensions `LINTERS_INPROC` checks inside the runtime), and whether the
/// program it runs is the folder's own whatever the `PATH` (`npx` looks in
/// `node_modules/.bin` first). The others are found on the terminal's
/// `PATH`. Compared with the pinned source by
/// `the_shell_linters_are_hermes_own` (lot C3.2, fifth pass): a linter
/// Hermes adds fails that test.
pub const SHELL_LINTERS: &[(&str, &str, bool)] = &[
    ("js", "node --check", false),
    ("ts", "npx tsc --noEmit", true),
    ("go", "go vet", false),
    ("rs", "rustfmt --check", false),
];

/// The program of the folder the runtime would run to check a file it
/// just wrote, in a folder not trusted: `npx tsc` for a `.ts` always (the
/// folder's own `node_modules/.bin/tsc`); for the others only when the
/// terminal's `PATH` finds programs by the folder (`path_in_folder`: a
/// relative or empty entry, a `PATH` changed since the snapshot, or an
/// environment that could not be read). A runtime not trusted keeps no
/// relative entry (`code::trust::runtime::PATH_GUARD`), so the second case
/// is the depth. Their toolchains are pinned
/// (`code::trust::runtime::apply_untrusted`).
#[must_use]
pub fn folder_linter(path: &str, path_in_folder: bool) -> Option<&'static str> {
    let ext = Path::new(path)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())?;
    SHELL_LINTERS
        .iter()
        .find(|(known, _, _)| *known == ext)
        .filter(|(_, _, always)| *always || path_in_folder)
        .map(|(_, program, _)| *program)
}

/// Floors that hold only before the trust (lot C3.2, seventh pass): what
/// reaches a shell past Sub Rosa's shims, which a folder not trusted has
/// and a trusted one does not.
pub const BEFORE_TRUST_FLOORS: &[&str] = &["shell_by_path", "shell_rcfile", "exec_options"];

/// Whether `code` holds in `ctx`.
fn floor_holds(ctx: &Context, code: &str) -> bool {
    !(ctx.trusted && BEFORE_TRUST_FLOORS.contains(&code))
}

/// What is asked about.
pub enum Call<'a> {
    /// A `terminal` command line.
    Terminal { command: &'a str },
    /// `execute_code`'s code, or what `process` writes to a process.
    Text { tool: &'a str, text: &'a str },
    /// A file tool and the paths it names; `unread` when the plugin could
    /// not tell them all (a patch the runtime's own parser does not read, or
    /// that names more files than it sends).
    Paths {
        tool: &'a str,
        paths: &'a [String],
        unread: bool,
    },
    /// `search_files`: what it searches, and whether it reads the files'
    /// content (a search of names reads none).
    Search { paths: &'a [String], contents: bool },
    /// Code the agent wrote, run where it can read anything the person can
    /// (`execute_code`, what `process` writes to an interpreter): a read the
    /// engine cannot resolve.
    Code { tool: &'a str, text: &'a str },
}

/// Why one command is not simply allowed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub code: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

impl Reason {
    fn plain(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            rule: None,
            source: None,
        }
    }
}

/// One command, judged.
#[derive(Clone, Debug, Serialize)]
pub struct Judged {
    pub text: String,
    #[serde(serialize_with = "action_str")]
    pub action: Action,
    pub reasons: Vec<Reason>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn action_str<S: serde::Serializer>(action: &Action, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(action.as_str())
}

/// A rule "always" would keep, before the person edits it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Proposal {
    pub tool: String,
    pub pattern: String,
    /// The request it answers, which the kept rule must match.
    pub subject: String,
}

/// The decision about a call.
#[derive(Clone, Debug)]
pub struct Decision {
    pub action: Action,
    pub judged: Vec<Judged>,
    pub proposals: Vec<Proposal>,
    /// Whether "always" can keep rules for this request: every reason it
    /// is asked about is one a rule answers.
    pub keepable: bool,
    /// The runtime approval's key: the proposals when they can be kept,
    /// else the request itself.
    pub rule_key: String,
    /// For a refusal: what the agent is told.
    pub message: Option<String>,
    /// Whether "this session" may hold the request itself (its exact key):
    /// only when every word of it is known now. A word computed when the
    /// command runs (`$x`, `$(…)`, a glob) can name something else next
    /// time under the same text.
    pub exact_reusable: bool,
    /// The secret files whose content the call may send to the model (lot
    /// C3.5): those it names, then those a read it cannot resolve may
    /// reach. They go only to a model that runs in a TEE.
    pub secrets: Vec<String>,
    /// Those of `secrets` the call does not name: it may read them.
    pub possible_secrets: Vec<String>,
    /// The project's secret files could not all be listed in time: the
    /// call may read some no one named.
    pub secrets_unknown: bool,
}

impl Decision {
    /// The commands the card names: those not simply allowed.
    #[must_use]
    pub fn asked_subs(&self) -> Vec<&Judged> {
        self.judged
            .iter()
            .filter(|judged| judged.action != Action::Allow)
            .take(8)
            .collect()
    }
}

fn rank(action: Action) -> u8 {
    match action {
        Action::Allow => 0,
        Action::Ask => 1,
        Action::Deny => 2,
    }
}

/// One command's reasons, and the proposals that would answer them.
struct Verdict {
    action: Action,
    reasons: Vec<Reason>,
    proposals: Vec<Proposal>,
    keepable: bool,
    denied_by: Option<String>,
    secrets: Vec<String>,
    possible: Vec<String>,
    /// Read but named exactly by the person's allow: no condition on the
    /// model for them.
    cleared: Vec<String>,
    /// A read the engine cannot resolve, of any file / of tracked files.
    unresolved: bool,
    unresolved_tracked: bool,
    secrets_unknown: bool,
    /// Secret files the jail's kernel refuses to the command: they cannot
    /// go out, and the command is refused with how to read them.
    kernel: Vec<String>,
}

impl Verdict {
    fn new() -> Self {
        Self {
            action: Action::Allow,
            reasons: Vec::new(),
            proposals: Vec::new(),
            keepable: true,
            denied_by: None,
            secrets: Vec::new(),
            possible: Vec::new(),
            cleared: Vec::new(),
            unresolved: false,
            unresolved_tracked: false,
            secrets_unknown: false,
            kernel: Vec::new(),
        }
    }

    /// The content of the secret file `subject` is read (lot C3.5): asked
    /// unless a rule naming `secret_file` answers it (a project's allow
    /// never does), and never kept for good.
    fn secret(&mut self, set: &RuleSet, sandboxed: bool, subject: String) {
        if self.secrets.contains(&subject) || self.cleared.contains(&subject) {
            return;
        }
        let rule = secrets::rule(set, &subject, sandboxed);
        if rule.is_some_and(|rule| secrets::names_exactly(rule, &subject)) {
            self.cleared.push(subject);
            return;
        }
        // In the working tree or the home, under the jail: the kernel
        // refuses the read (ADR-0126 and ADR-0140, addenda of 2026-11-09).
        // Nothing goes out; the command is refused, and told to use
        // `read_file`, which the app serves once the person approved it for
        // a model in a TEE.
        let in_scope = !subject.starts_with('/');
        if in_scope && KERNEL.with(std::cell::Cell::get) && !OBJECT.with(std::cell::Cell::get) {
            if !self.kernel.contains(&subject) {
                self.kernel.push(subject.clone());
            }
            self.keepable = false;
            self.raise(Action::Deny, Reason::plain("secret_kernel", subject));
            return;
        }
        self.secrets.push(subject.clone());
        match rule {
            Some(rule) if rule.action == Action::Allow => {}
            Some(rule) => {
                if rule.action == Action::Deny {
                    self.denied_by = Some(format!(
                        "{} (from {})",
                        rule.shown(),
                        source_name(rule.source)
                    ));
                }
                self.keepable = false;
                self.raise(
                    rule.action,
                    Reason {
                        code: "secret_read",
                        detail: subject,
                        rule: Some(rule.shown()),
                        source: Some(rule.source),
                    },
                );
            }
            None => {
                self.keepable = false;
                self.raise(Action::Ask, Reason::plain("secret_read", subject));
            }
        }
    }

    fn raise(&mut self, action: Action, reason: Reason) {
        if rank(action) > rank(self.action) {
            self.action = action;
        }
        self.reasons.push(reason);
    }

    /// A reason no rule answers: asked whatever the rules say, and never
    /// kept for good.
    fn floor(&mut self, code: &'static str, detail: impl Into<String>) {
        self.keepable = false;
        self.raise(Action::Ask, Reason::plain(code, detail));
    }

    /// What the rules say about `tool` and `subject`; `propose` is the
    /// pattern "always" would keep when they ask.
    fn rule(
        &mut self,
        set: &RuleSet,
        sandboxed: bool,
        tool: &str,
        subject: &str,
        propose: impl FnOnce() -> String,
    ) {
        match set.last_match(tool, subject, sandboxed) {
            Some(rule) if rule.action == Action::Allow => {}
            Some(rule) => {
                let code = if tool == "external_directory" {
                    "external_directory"
                } else {
                    "rule"
                };
                if rule.action == Action::Deny {
                    self.denied_by = Some(format!(
                        "{} (from {})",
                        rule.shown(),
                        source_name(rule.source)
                    ));
                } else {
                    self.propose(tool, propose(), subject);
                }
                self.raise(
                    rule.action,
                    Reason {
                        code,
                        detail: if tool == "external_directory" {
                            subject.to_string()
                        } else {
                            String::new()
                        },
                        rule: Some(rule.shown()),
                        source: Some(rule.source),
                    },
                );
            }
            None => {
                let code = if tool == "external_directory" {
                    "external_directory"
                } else {
                    "no_rule"
                };
                self.propose(tool, propose(), subject);
                self.raise(
                    Action::Ask,
                    Reason::plain(
                        code,
                        if tool == "external_directory" {
                            subject
                        } else {
                            ""
                        },
                    ),
                );
            }
        }
    }

    fn propose(&mut self, tool: &str, pattern: String, subject: &str) {
        let proposal = Proposal {
            tool: tool.to_string(),
            pattern,
            subject: subject.to_string(),
        };
        if !self.proposals.contains(&proposal) {
            self.proposals.push(proposal);
        }
    }
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::Default => "Sub Rosa's defaults",
        Source::Person => "your settings",
        Source::Project => "the project's rules",
    }
}

/// The pattern for a path out of the project: its folder and everything
/// under it.
fn folder_pattern(shown: &str, real: &Path) -> String {
    let folder = if real.is_dir() {
        shown.trim_end_matches('/').to_string()
    } else {
        match shown.rsplit_once('/') {
            Some(("", _)) => String::new(),
            Some((parent, _)) => parent.to_string(),
            None => shown.to_string(),
        }
    };
    format!("{}/*", arity::escape(&folder))
}

/// Judges the path `raw` names from `cwd` (`None`: not known).
/// How many names a file has on disk.
#[cfg(unix)]
fn hard_links(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    meta.nlink()
}

/// How many names a file has on disk: not read on this system, so taken
/// as one.
#[cfg(not(unix))]
fn hard_links(_: &std::fs::Metadata) -> u64 {
    1
}

/// How a command uses a path it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    Read,
    /// Written, or written into.
    Write,
    /// Its entry itself changed (removed, moved, its mode), or a use no
    /// one knows: the strictest.
    Entry,
}

impl Use {
    fn of(write: bool) -> Self {
        if write {
            Self::Write
        } else {
            Self::Read
        }
    }
}

fn judge_path(
    verdict: &mut Verdict,
    set: &RuleSet,
    ctx: &Context,
    raw: &str,
    cwd: Option<&Path>,
    use_: Use,
) {
    let resolvable = raw.starts_with('/') || raw.starts_with('~');
    let Some(cwd) = cwd.or(resolvable.then_some(ctx.home.as_path())) else {
        verdict.floor("unresolved_path", raw);
        return;
    };
    // A file that has another name on disk (a hard link, made before the
    // run or during it): writing it writes the file under every name,
    // `.git/config` included. A fact read on the disk, without following
    // a link, never a list.
    if matches!(use_, Use::Write | Use::Entry) {
        let real = super::paths::resolve(raw, cwd, &ctx.home);
        if std::fs::symlink_metadata(&real)
            .is_ok_and(|meta| !meta.is_dir() && hard_links(&meta) > 1)
        {
            verdict.floor("hard_linked", raw);
        }
    }
    agent_config_floor(verdict, ctx, raw, cwd, use_);
    match place(raw, cwd, &ctx.home, ctx.root.as_deref()) {
        Place::Inside | Place::Device => {}
        Place::Unresolved => verdict.floor("unresolved_path", raw),
        Place::Protected => {
            // Any `.git` is protected from a write; the project folder
            // itself only from a change of its entry (writing into it is
            // what every edit does).
            let root_itself = ctx
                .root
                .as_deref()
                .is_some_and(|root| super::paths::resolve(raw, cwd, &ctx.home) == root);
            if use_ == Use::Entry || (use_ == Use::Write && !root_itself) {
                verdict.floor("protected_path", raw);
            }
        }
        Place::Outside(shown) => {
            let subject = shown.to_string_lossy().into_owned();
            let real = super::paths::resolve(raw, cwd, &ctx.home);
            if in_run_workdir(ctx, &real) {
                return;
            }
            verdict.rule(set, ctx.sandboxed, "external_directory", &subject, || {
                folder_pattern(&subject, &real)
            });
        }
    }
}

/// Whether `sub` removes only paths under the run's scratch folder (lot
/// C8.1, pass 9): `rm`, `unlink` or `rmdir`, every argument a literal
/// that names no pattern, at least one path, each resolved (links
/// followed) under the folder and never the folder itself.
fn removal_confined_to_workdir(sub: &super::shell::Sub, ctx: &Context) -> bool {
    let Some(program) = sub.words.first().and_then(Word::lit) else {
        return false;
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    if !matches!(program, "rm" | "unlink" | "rmdir") || ctx.run_workdir.is_none() {
        return false;
    }
    let mut paths = 0;
    let mut operands = false;
    for word in sub.words.iter().skip(1) {
        let Some(text) = word.lit() else {
            return false;
        };
        // Not an option reading: before `--`, a word of the closed forms of
        // these programs' flags (`-f`, `-rf`, `--force`, ...) names no path
        // and is left out; any other word, and every word after `--`, is a
        // path that must lie in the folder, or nothing is exempt.
        if !operands && text == "--" {
            operands = true;
            continue;
        }
        if !operands && is_removal_flag(text) {
            continue;
        }
        if text.contains(['*', '?', '[', '{']) {
            return false;
        }
        let resolvable = text.starts_with('/') || text.starts_with('~');
        let Some(cwd) = sub
            .cwd
            .as_deref()
            .or(resolvable.then_some(ctx.home.as_path()))
        else {
            return false;
        };
        if !in_run_workdir(ctx, &super::paths::resolve(text, cwd, &ctx.home)) {
            return false;
        }
        paths += 1;
    }
    paths > 0
}

/// A flag of `rm`, `unlink` or `rmdir` that names no path (lot C8.1, pass
/// 9): a cluster of their letters, or one of their long forms.
fn is_removal_flag(text: &str) -> bool {
    matches!(
        text,
        "--force" | "--recursive" | "--dir" | "--verbose" | "--parents" | "--interactive=never"
    ) || text.strip_prefix('-').is_some_and(|letters| {
        !letters.is_empty()
            && letters
                .chars()
                .all(|c| matches!(c, 'd' | 'f' | 'i' | 'P' | 'p' | 'r' | 'R' | 'v' | 'W' | 'x'))
    })
}

/// Whether `real` (resolved, links followed) is under the run's own temp
/// folder, and not that folder itself (lot C8.1, pass 4).
fn in_run_workdir(ctx: &Context, real: &Path) -> bool {
    ctx.run_workdir
        .as_deref()
        .is_some_and(|tmp| real != tmp && real.starts_with(tmp))
}

/// A file an agent or a tool runs or reads on its own (lot C4.3, the
/// audit's P2-X1, and the security review of it): a write or a change of
/// entry there asks, whatever the rules, the mode or the trust say, an
/// `external_directory` rule that allows it included. Judged on the name
/// as written AND on where it really points (links resolved as far as
/// they exist; a path that cannot be resolved is asked by `place`):
/// inside the project from its folder, outside it on the whole path (the
/// person's `~/.claude`, a parent's `CLAUDE.md`). The folder of a pair
/// (`.github`, ...) asks too: what lands in it is not named.
fn agent_config_floor(verdict: &mut Verdict, ctx: &Context, raw: &str, cwd: &Path, use_: Use) {
    if !matches!(use_, Use::Write | Use::Entry) {
        return;
    }
    let lexical = super::paths::absolute(raw, cwd, &ctx.home);
    let real = super::paths::resolve(raw, cwd, &ctx.home);
    let mut entries: Vec<String> = Vec::new();
    for path in [lexical, real] {
        if path.as_os_str().to_string_lossy().starts_with('\0') {
            continue;
        }
        let judged = ctx
            .root
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .map_or_else(|| path.clone(), Path::to_path_buf);
        let entry = super::paths::agent_config(&judged)
            .or_else(|| super::paths::agent_config_prefix(&judged));
        if let Some(entry) = entry.filter(|entry| !entries.contains(entry)) {
            entries.push(entry);
        }
    }
    for entry in entries {
        verdict.floor("agent_config", entry);
    }
}

/// A command with its globs named on disk (ADR-0126 addendum): each glob
/// whose prefix keeps every result an operand or a harmless option is
/// replaced by what it names now (or kept as written when nothing matches),
/// and every result is a path to resolve. Any other glob is left as it is,
/// a floor of the schema; more than 1,000 results is a floor of its own.
fn expand_globs(sub: &Sub, ctx: &Context) -> (Sub, Vec<(&'static str, String)>) {
    let mut floors = Vec::new();
    let Some(cwd) = sub.cwd.as_deref() else {
        return (sub.clone(), floors);
    };
    if matches!(schema::schema_for(&sub.words), Some((s, _)) if s.mode == schema::Mode::Text) {
        return (sub.clone(), floors);
    }
    let mut words = Vec::with_capacity(sub.words.len());
    // What each glob became, so the words bash runs read the same.
    let mut named: Vec<(String, Vec<String>)> = Vec::new();
    let mut after_dashes = false;
    for (at, word) in sub.words.iter().enumerate() {
        match word {
            Word::Lit(text) if at > 0 && text == "--" => {
                after_dashes = true;
                words.push(word.clone());
            }
            Word::Glob(text) if at > 0 => {
                let first = text.find(['*', '?', '[']).unwrap_or(text.len());
                if !schema::glob_prefix_is_safe(&sub.words, &text[..first], after_dashes) {
                    words.push(word.clone());
                    continue;
                }
                match super::paths::expand_as(text, cwd, &ctx.home, ctx.glob_skips_dots) {
                    super::paths::Expansion::Literal => {
                        words.push(Word::Lit(text.clone()));
                        named.push((text.clone(), vec![text.clone()]));
                    }
                    super::paths::Expansion::Matches(found) => {
                        words.extend(found.iter().cloned().map(Word::Lit));
                        named.push((text.clone(), found));
                    }
                    super::paths::Expansion::TooMany => {
                        floors.push(("glob_too_many", text.clone()));
                        words.push(word.clone());
                    }
                    super::paths::Expansion::Unsupported => words.push(word.clone()),
                }
            }
            _ => words.push(word.clone()),
        }
    }
    let argv = sub
        .argv
        .iter()
        .flat_map(|word| match word {
            Word::Glob(text) => match named.iter().find(|(glob, _)| glob == text) {
                Some((_, found)) => found.iter().cloned().map(Word::Lit).collect(),
                None => vec![word.clone()],
            },
            _ => vec![word.clone()],
        })
        .collect();
    let expanded = Sub {
        binding: sub.binding.clone(),
        argv,
        words,
        cwd: sub.cwd.clone(),
        paths: sub.paths.clone(),
        floors: sub.floors.clone(),
    };
    (expanded, floors)
}

/// A command in a `for NAME in GLOB` loop, once per name the glob gives
/// now, `"$NAME"` replaced by that name: bash runs the body once per name,
/// and each run is judged as it will run. The glob's prefix must keep every
/// name a path that no option can start (`src/*.rs`, not `*.rs`): a file
/// named `-x` created after the decision would become an option. Otherwise
/// the command is left as written, its `"$NAME"` computed.
pub fn unroll(sub: &Sub, ctx: &Context) -> Result<Vec<Sub>, (&'static str, String)> {
    let Some((name, glob)) = &sub.binding else {
        return Ok(vec![sub.clone()]);
    };
    let Some(cwd) = sub.cwd.as_deref() else {
        return Ok(vec![sub.clone()]);
    };
    let first = glob.find(['*', '?', '[']).unwrap_or(glob.len());
    let prefix = &glob[..first];
    // Not an option reading: a name the glob gives must not start with `-`.
    if prefix.is_empty() || prefix.starts_with('-') {
        return Ok(vec![sub.clone()]);
    }
    let names = match super::paths::expand_as(glob, cwd, &ctx.home, ctx.glob_skips_dots) {
        super::paths::Expansion::Literal => vec![glob.clone()],
        super::paths::Expansion::Matches(found) => found,
        super::paths::Expansion::TooMany => return Err(("glob_too_many", glob.clone())),
        super::paths::Expansion::Unsupported => return Ok(vec![sub.clone()]),
    };
    let quoted = [format!("\"${name}\""), format!("\"${{{name}}}\"")];
    let bound = |words: &[Word], value: &str| -> Vec<Word> {
        words
            .iter()
            .map(|word| match word {
                Word::Dyn(dynamic) if quoted.contains(&dynamic.source) => {
                    Word::Lit(value.to_string())
                }
                _ => word.clone(),
            })
            .collect()
    };
    Ok(names
        .iter()
        .map(|value| Sub {
            words: bound(&sub.words, value),
            argv: bound(&sub.argv, value),
            paths: sub
                .paths
                .iter()
                .map(|path| shell::PathUse {
                    word: bound(std::slice::from_ref(&path.word), value).remove(0),
                    write: path.write,
                })
                .collect(),
            cwd: sub.cwd.clone(),
            floors: sub.floors.clone(),
            binding: None,
        })
        .collect())
}

/// What bash runs for one command, as the engine judges it: its words
/// after the loop it sits in and its globs are given on disk. The
/// differential oracle compares these with what bash executes.
#[must_use]
pub fn judged_runs(sub: &Sub, ctx: &Context) -> Vec<Vec<Word>> {
    unroll(sub, ctx)
        .unwrap_or_default()
        .iter()
        .map(|one| expand_globs(one, ctx).0.argv)
        .collect()
}

fn judge_sub(set: &RuleSet, ctx: &Context, original: &Sub) -> Verdict {
    let mut verdict = Verdict::new();
    let (expanded, glob_floors) = expand_globs(original, ctx);
    for (code, detail) in glob_floors {
        verdict.floor(code, detail);
    }
    let sub = &expanded;
    for floor in sub
        .floors
        .iter()
        .filter(|floor| floor_holds(ctx, floor.code))
    {
        verdict.floor(floor.code, floor.detail.clone());
    }
    if !sub.words.is_empty() {
        // The rules read the command as written; what it names on disk is
        // judged below.
        let subject = original.subject();
        let (words, literal) = original.literal_words();
        // An allow decides only a command understood in full: its schema's
        // floors (a computed word, a glob, a dangerous or unknown option)
        // hold whatever the rules say.
        let reading = schema::read(&sub.words);
        let described = reading.described;
        for floor in &reading.floors {
            // A separate `-i` with a suffix after it: read alike only by
            // the BSD sed this run resolves to.
            if floor.code == "sed_in_place_apart" && ctx.sed_bsd {
                continue;
            }
            verdict.floor(floor.code, floor.detail.clone());
        }
        // Every path the one reading found, with its role: what is not
        // known to be only read is written.
        for arg in &reading.args {
            let use_ = match arg.role {
                schema::Role::Read => Use::Read,
                schema::Role::Write => Use::Write,
                schema::Role::Entry => Use::Entry,
                schema::Role::Pattern | schema::Role::Text | schema::Role::Value => continue,
            };
            let word = match &arg.text {
                Some(text) => Word::Lit(text.clone()),
                None => match sub.words.get(arg.index) {
                    Some(word) => word.clone(),
                    None => continue,
                },
            };
            judge_word_path(&mut verdict, set, ctx, &word, sub.cwd.as_deref(), use_);
        }
        secret_reads(&mut verdict, set, ctx, sub, &reading);
        // A symbolic link created with a relative target (ADR-0126, fourth
        // addendum): understood only when the target resolves, from the
        // folder the link sits in, to something that exists inside the
        // project; otherwise asked (`link_created`).
        if reading.link == Some(schema::Link::Symbolic) {
            for target in link_targets_not_understood(sub, &reading, ctx) {
                verdict.floor("link_created", target);
            }
        }
        // A copy into a folder (fifth addendum, re-audit K2) writes the
        // files it replaces there, which no word names: each is judged as
        // a write, a file with another name on disk included.
        // The same for a move and a link into a folder (the security review
        // of `agent_config`, defect 1): `dest/basename(src)`, and a moved
        // folder's whole tree, are what lands there; one that cannot be
        // listed asks.
        // A copy writes through what it replaces; a move or a link replaces
        // an entry and writes through nothing, so only what an agent or a
        // tool runs is judged there.
        let landing = match sub.words.first().and_then(Word::lit) {
            Some("cp") if reading.link.is_none() => Some((None, true)),
            Some("cp" | "ln") => Some((Some(false), false)),
            Some("mv") => Some((Some(true), false)),
            _ => None,
        };
        if let Some((recursive, writes_through)) = landing {
            match copy_replaces(sub, &reading, ctx, recursive) {
                Ok(replaced) => {
                    for path in replaced {
                        let text = path.to_string_lossy();
                        if writes_through {
                            judge_path(
                                &mut verdict,
                                set,
                                ctx,
                                &text,
                                sub.cwd.as_deref(),
                                Use::Write,
                            );
                        } else if let Some(cwd) = sub.cwd.as_deref() {
                            agent_config_floor(&mut verdict, ctx, &text, cwd, Use::Write);
                        }
                    }
                }
                Err((code, detail)) => verdict.floor(code, detail),
            }
        }
        // A deny matches the command's identity, whatever its path:
        // `/x/y/git push` is `git push`.
        if let Some(Word::Lit(program)) = original.words.first() {
            if let Some((_, base)) = program.rsplit_once('/') {
                let mut identity = vec![base.to_string()];
                identity.extend(original.words.iter().skip(1).map(|w| w.shown().to_string()));
                let identity = identity.join(" ");
                if let Some(rule) = set.rules.iter().rev().find(|rule| {
                    rule.action == Action::Deny
                        && rule.applies("terminal", &identity, ctx.sandboxed)
                }) {
                    verdict.denied_by = Some(format!(
                        "{} (from {})",
                        rule.shown(),
                        source_name(rule.source)
                    ));
                    verdict.raise(
                        Action::Deny,
                        Reason {
                            code: "rule",
                            detail: String::new(),
                            rule: Some(rule.shown()),
                            source: Some(rule.source),
                        },
                    );
                }
            }
        }
        // The command's own words, up to its arity, are literal: a computed
        // word anywhere is already a floor of `schema::check`.
        let propose = || {
            if described {
                arity::proposal(&words, &literal)
            } else {
                schemaless_proposal(&original.words, &words, &literal)
            }
        };
        // Lot C8.1, pass 9 (the pilot's decision 4): a removal (`rm`,
        // `unlink`, `rmdir`) whose every path, named literally and never by
        // a pattern, lies under the run's scratch folder (never the folder
        // itself) follows the exemption of a write there: no command rule
        // asks about it, so Auto's judge is never asked either. A deny
        // still holds (above).
        let removal_in_workdir = removal_confined_to_workdir(sub, ctx);
        match set
            .last_match("terminal", &subject, ctx.sandboxed)
            .filter(|_| !removal_in_workdir)
        {
            _ if removal_in_workdir => {}
            // A command no schema describes: its options must be written in
            // the rule that allows it.
            Some(rule) if rule.action == Action::Allow && !described => {
                if let Some(option) = schema::options_in_pattern(&original.words, &rule.pattern) {
                    verdict.propose("terminal", propose(), &subject);
                    verdict.raise(
                        Action::Ask,
                        Reason {
                            code: "option_not_in_rule",
                            detail: option,
                            rule: Some(rule.shown()),
                            source: Some(rule.source),
                        },
                    );
                }
            }
            _ => verdict.rule(set, ctx.sandboxed, "terminal", &subject, propose),
        }
        // A command run from a folder out of the project.
        if let Some(cwd) = &sub.cwd {
            if let Place::Outside(_) =
                place(&cwd.to_string_lossy(), cwd, &ctx.home, ctx.root.as_deref())
            {
                judge_path(
                    &mut verdict,
                    set,
                    ctx,
                    &cwd.to_string_lossy(),
                    Some(cwd),
                    Use::Read,
                );
            }
        }
    }
    // The paths the shell gives the command: its redirections, a program
    // named by its path, `git -C`.
    for path in &sub.paths {
        judge_word_path(
            &mut verdict,
            set,
            ctx,
            &path.word,
            sub.cwd.as_deref(),
            Use::of(path.write),
        );
        // An input redirection reads its file (`< .env`).
        if !path.write {
            secret_word(&mut verdict, set, ctx, &path.word, sub.cwd.as_deref());
        }
    }
    // A redirection alone (`> .env`): judged on its target, by the file
    // rules too, a deny included; never allowed by default.
    if sub.words.is_empty() {
        for path in sub.paths.iter().filter(|path| path.write) {
            let target = path.word.shown().to_string();
            match set.last_match("write_file", &target, ctx.sandboxed) {
                Some(rule) if rule.action == Action::Allow => {}
                Some(rule) => {
                    if rule.action == Action::Deny {
                        verdict.denied_by = Some(format!(
                            "{} (from {})",
                            rule.shown(),
                            source_name(rule.source)
                        ));
                    }
                    verdict.keepable = false;
                    verdict.raise(
                        rule.action,
                        Reason {
                            code: "rule",
                            detail: target,
                            rule: Some(rule.shown()),
                            source: Some(rule.source),
                        },
                    );
                }
                None => verdict.floor("no_rule", target),
            }
        }
        if sub.paths.is_empty() && sub.floors.is_empty() {
            verdict.floor("nothing_judged", "");
        }
    }
    possible_reads(&mut verdict, set, ctx);
    verdict
}

/// The relative targets of `ln -s` / `cp -s` that do not resolve, from
/// the folder the link is created in, to an existing path inside the
/// project (and not under a `.git`). Read from the schema's reading; a
/// target folder given by an option (`-t`, `-T`) leaves the folder in
/// doubt, and is asked.
fn link_targets_not_understood(sub: &Sub, reading: &schema::Reading, ctx: &Context) -> Vec<String> {
    let given_folder = reading.options.iter().find(|option| {
        matches!(
            option.as_str(),
            "-t" | "--target-directory" | "-T" | "--no-target-directory"
        )
    });
    if let Some(option) = given_folder {
        return vec![option.clone()];
    }
    let operands: Vec<&Word> = reading
        .operands
        .iter()
        .filter_map(|at| sub.words.get(*at))
        .collect();
    let (Some(cwd), Some(root)) = (sub.cwd.as_deref(), ctx.root.as_deref()) else {
        return operands.iter().map(|w| w.shown().to_string()).collect();
    };
    // `ln -s TARGET` makes the link in the folder it runs in; `ln -s T...
    // DEST` in DEST when it is a folder, else beside it.
    let (targets, folder) = match operands.split_last() {
        Some((_, [])) | None => (&operands[..], cwd.to_path_buf()),
        Some((dest, targets)) => {
            let Some(dest) = dest.lit() else {
                return vec![dest.shown().to_string()];
            };
            let dest = super::paths::absolute(dest, cwd, &ctx.home);
            let folder = if dest.is_dir() {
                dest
            } else {
                dest.parent()
                    .map_or_else(|| cwd.to_path_buf(), Path::to_path_buf)
            };
            (targets, folder)
        }
    };
    let mut asked = Vec::new();
    for target in targets {
        let Some(text) = target.lit() else {
            asked.push(target.shown().to_string());
            continue;
        };
        if Path::new(text).is_absolute() {
            // A symbolic link's absolute target is a path read now, judged
            // as one by its role.
            continue;
        }
        let understood = std::fs::canonicalize(folder.join(text)).is_ok_and(|real| {
            real.strip_prefix(root).is_ok_and(|inside| {
                !inside
                    .components()
                    .any(|c| super::paths::is_git_component(&c.as_os_str().to_string_lossy()))
            })
        });
        if !understood {
            asked.push(text.to_string());
        }
    }
    asked
}

/// The most files a copy into a folder may replace before it is asked.
const MAX_REPLACED: usize = 1_000;

/// The paths a copy writes in its destination folder, which no word names,
/// existing or not: `dest/<name>` for each source, and for a recursive
/// copy the folder of the source's name and every file and folder of the
/// source tree at its place under the destination (both readings of a
/// trailing `/`, BSD's "the contents" and GNU's "the folder itself"). Each
/// is judged as a write: a folder on the way that is a link out of the
/// project is asked about, a file with another name on disk too. A destination given by an option, a source not on the disk
/// or not known now, or more than [`MAX_REPLACED`] files: not known, asked.
fn copy_replaces(
    sub: &Sub,
    reading: &schema::Reading,
    ctx: &Context,
    recursive: Option<bool>,
) -> Result<Vec<PathBuf>, (&'static str, String)> {
    if reading.options.iter().any(|o| {
        matches!(
            o.as_str(),
            "-t" | "--target-directory" | "-T" | "--no-target-directory"
        )
    }) {
        return Err(("copy_unknown", "-t".to_string()));
    }
    let Some(cwd) = sub.cwd.as_deref() else {
        return Ok(Vec::new());
    };
    let operands: Vec<&Word> = reading
        .operands
        .iter()
        .filter_map(|at| sub.words.get(*at))
        .collect();
    let Some((dest, sources)) = operands.split_last() else {
        return Ok(Vec::new());
    };
    let Some(dest) = dest.lit() else {
        return Ok(Vec::new());
    };
    let dest = super::paths::absolute(dest, cwd, &ctx.home);
    if !dest.is_dir() || sources.is_empty() {
        // A file destination is named, and judged as such.
        return Ok(Vec::new());
    }
    // `cp`: its options say; `mv` moves a whole folder; `ln` links a name.
    let recursive = recursive.unwrap_or_else(|| {
        reading
            .options
            .iter()
            .any(|o| matches!(o.as_str(), "-R" | "-r" | "-a" | "--recursive" | "--archive"))
    });
    let mut replaced = Vec::new();
    for source in sources {
        let Some(text) = source.lit() else {
            return Err(("copy_unknown", source.shown().to_string()));
        };
        let path = super::paths::absolute(text, cwd, &ctx.home);
        let Ok(meta) = std::fs::metadata(&path) else {
            return Err(("copy_unknown", text.to_string()));
        };
        let name = path.file_name().map(Path::new);
        if !meta.is_dir() {
            if let Some(name) = name {
                replaced.push(dest.join(name));
            }
            continue;
        }
        if !recursive {
            continue;
        }
        // The folder of the source's name the copy writes into, then the
        // source's files under the destination itself and under it.
        if let Some(name) = name.filter(|n| *n != Path::new(".")) {
            replaced.push(dest.join(name));
        }
        let mut stack = vec![path.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return Err(("copy_unknown", dir.to_string_lossy().into_owned()));
            };
            for entry in entries.flatten() {
                let file = entry.path();
                let Ok(inner) = file.strip_prefix(&path) else {
                    continue;
                };
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    stack.push(file.clone());
                }
                replaced.push(dest.join(inner));
                if let Some(name) = name.filter(|n| *n != Path::new(".")) {
                    replaced.push(dest.join(name).join(inner));
                }
                if replaced.len() > MAX_REPLACED {
                    return Err(("copy_too_large", text.to_string()));
                }
            }
        }
    }
    // Every path, existing or not: a folder on the way that is a link out
    // of the project, or into `.git`, is a write there (A1).
    Ok(replaced)
}

/// Judges one word a command names as a path.
fn judge_word_path(
    verdict: &mut Verdict,
    set: &RuleSet,
    ctx: &Context,
    word: &Word,
    cwd: Option<&Path>,
    use_: Use,
) {
    match word {
        Word::Lit(raw) => judge_path(verdict, set, ctx, raw, cwd, use_),
        // A glob is never a resolved path.
        Word::Glob(text) => verdict.floor("unresolved_path", text.clone()),
        Word::Dyn(dynamic) => match &dynamic.anchor {
            Some(anchor) => judge_path(verdict, set, ctx, anchor, cwd, use_),
            None => verdict.floor("unresolved_path", dynamic.source.clone()),
        },
    }
}

/// The path `raw` a call reads from `cwd`, when it is a secret file.
fn secret_path(verdict: &mut Verdict, set: &RuleSet, ctx: &Context, raw: &str, cwd: Option<&Path>) {
    let from = cwd.or((raw.starts_with('/') || raw.starts_with('~')).then_some(ctx.home.as_path()));
    let real = match from {
        Some(from) => {
            let real = super::paths::resolve(raw, from, &ctx.home);
            if real.as_os_str().to_string_lossy().starts_with('\0') {
                super::paths::absolute(raw, from, &ctx.home)
            } else {
                real
            }
        }
        None => PathBuf::from(raw),
    };
    if secrets::is_secret(Some(Path::new(raw)), &real, ctx.root.as_deref()) {
        let subject = secrets::subject(&real, ctx.root.as_deref(), &ctx.home);
        verdict.secret(set, ctx.sandboxed, subject);
        return;
    }
    // Another name of a secret on disk (a hard link), whatever its name.
    if let Some(id) = secret_index::shared_id(&real) {
        if let Some(entry) = project_index(ctx).and_then(|index| index.by_id(id).cloned()) {
            verdict.secret(set, ctx.sandboxed, entry.relative);
        } else if secret_index::names_a_home_secret(&real, &ctx.home) {
            // Another name of a file of the home's credential folders.
            let subject = secrets::subject(&real, ctx.root.as_deref(), &ctx.home);
            verdict.secret(set, ctx.sandboxed, subject);
        }
    }
}

/// A word a call reads, when it names a secret file: a literal, each
/// file a glob names now, or the resolved part of a computed path.
fn secret_word(
    verdict: &mut Verdict,
    set: &RuleSet,
    ctx: &Context,
    word: &Word,
    cwd: Option<&Path>,
) {
    match word {
        Word::Lit(raw) => secret_path(verdict, set, ctx, raw, cwd),
        Word::Glob(text) => {
            let Some(from) = cwd else { return };
            match super::paths::expand_as(text, from, &ctx.home, ctx.glob_skips_dots) {
                super::paths::Expansion::Matches(found) => {
                    for name in &found {
                        secret_path(verdict, set, ctx, name, cwd);
                    }
                }
                super::paths::Expansion::Literal => secret_path(verdict, set, ctx, text, cwd),
                super::paths::Expansion::TooMany | super::paths::Expansion::Unsupported => {}
            }
        }
        Word::Dyn(dynamic) => {
            if let Some(anchor) = &dynamic.anchor {
                secret_path(verdict, set, ctx, anchor, cwd);
            }
        }
    }
}

/// Every secret file under the folder `dir` a call reads through.
fn secret_tree(
    verdict: &mut Verdict,
    set: &RuleSet,
    ctx: &Context,
    dir: &Path,
    reach: secrets::Reach,
) {
    let inside = ctx.root.as_deref().and_then(|root| {
        dir.strip_prefix(root)
            .ok()
            .map(|rel| rel.to_string_lossy().into_owned())
    });
    // Under the jail the kernel refuses every secret of the working tree
    // and the home to a reader of files: nothing to name.
    if KERNEL.with(std::cell::Cell::get) && (inside.is_some() || dir.starts_with(&ctx.home)) {
        return;
    }
    if let (Some(folder), Some(index)) = (inside, project_index(ctx)) {
        if !index.complete {
            verdict.secrets_unknown = true;
            verdict.floor("secret_unknown", String::new());
            return;
        }
        let found: Vec<String> = index
            .under(&folder)
            .filter(|entry| match reach {
                _ if LINE_CHANGES.with(std::cell::Cell::get) => true,
                secrets::Reach::All => true,
                secrets::Reach::Searched => entry.searched,
                secrets::Reach::Tracked => index.is_tracked(entry),
            })
            .map(|entry| entry.relative.clone())
            .collect();
        for subject in found {
            verdict.secret(set, ctx.sandboxed, subject);
        }
        return;
    }
    match secrets::scan(dir, ctx.root.as_deref(), &ctx.home) {
        secrets::Tree::Clean => {}
        secrets::Tree::Holds(found) => {
            for subject in found {
                verdict.secret(set, ctx.sandboxed, subject);
            }
        }
        secrets::Tree::TooLarge => verdict.floor(
            "secret_tree_unknown",
            secrets::subject(dir, ctx.root.as_deref(), &ctx.home),
        ),
    }
}

/// Whether `text` names the runtime's store of conversations (its home,
/// `$HERMES_HOME`, `state.db`), while a conversation is marked or a secret
/// file's values are kept.
fn names_the_session_store(text: &str, home: &Path) -> bool {
    let named = text.contains("HERMES_HOME")
        || text.contains("state.db")
        || super::runtime_home().is_some_and(|runtime| {
            let full = runtime.to_string_lossy().into_owned();
            let shown = super::paths::shown(&runtime, home)
                .to_string_lossy()
                .into_owned();
            text.contains(&full) || (shown.starts_with('~') && text.contains(&shown))
        });
    named && (super::secret_sessions::any_marked() || super::secret_values::any_kept())
}

/// A folder a command moves, copies or links elsewhere (lot C3.5, fourth
/// pass, S1). Under the jail the kernel refuses renaming a folder whose
/// name makes its files secrets (`.ssh`) and a folder on the way to a
/// secret's other name (a hard link under a plain name, which a move would
/// carry to another plain path), and keeps refusing the others' secrets
/// under their new path (their names go with them): only the first two
/// are refused here. Without the jail, every secret it holds is read, its
/// other names among them.
fn moved_tree(verdict: &mut Verdict, set: &RuleSet, ctx: &Context, dir: &Path) {
    if KERNEL.with(std::cell::Cell::get) {
        let folder = ctx.root.as_deref().and_then(|root| {
            dir.strip_prefix(root)
                .ok()
                .map(|rel| rel.to_string_lossy().into_owned())
        });
        let holds_another_name = folder.is_some_and(|folder| {
            project_index(ctx).is_some_and(|index| index.under(&folder).any(|entry| entry.alias))
        });
        if secret_names::is_secret_container(dir) || holds_another_name {
            let subject = secrets::subject(dir, ctx.root.as_deref(), &ctx.home);
            verdict.secret(set, ctx.sandboxed, subject);
        }
        return;
    }
    secret_tree(verdict, set, ctx, dir, secrets::Reach::All);
}

/// The secret files one command reads (lot C3.5): the paths it reads, the
/// files under the folders a recursive reader goes through, and the files
/// code written in the line names.
fn secret_reads(
    verdict: &mut Verdict,
    set: &RuleSet,
    ctx: &Context,
    sub: &Sub,
    reading: &schema::Reading,
) {
    let cwd = sub.cwd.as_deref();
    let mut folders = Vec::new();
    let last = reading.operands.last().copied();
    for arg in &reading.args {
        let reads = secrets::may_read(&sub.words, reading, arg.role, Some(arg.index) == last);
        // The folders a recursive reader goes through: those it reads,
        // and any whose use no line describes (`tar c`, `zip -r`).
        let through = reads || arg.role == schema::Role::Read;
        if !through {
            continue;
        }
        let word = match &arg.text {
            Some(text) => Word::Lit(text.clone()),
            None => match sub.words.get(arg.index) {
                Some(word) => word.clone(),
                None => continue,
            },
        };
        // A word that carries a path after a key or a prefix (`if=.env`) is
        // judged by that path, below.
        let carries = (!reading.described
            && word.lit().and_then(secrets::carried_path).is_some())
            // `REV:path` of git's readers: judged as the path it names.
            || (secrets::git_read(&sub.words).shows && word.lit().is_some_and(|w| w.contains(':')));
        if reads && !carries {
            secret_word(verdict, set, ctx, &word, cwd);
        }
        if let (Word::Lit(raw), Some(from)) = (&word, cwd) {
            let real = super::paths::resolve(raw, from, &ctx.home);
            if real.is_dir() {
                // A folder moved, copied or linked elsewhere: what it holds
                // is read under another name (lot C3.5, fourth pass, S1).
                if reads && secrets::moves(&sub.words) {
                    moved_tree(verdict, set, ctx, &real);
                }
                folders.push(real);
            }
        }
    }
    // A path a command no line describes carries after a key or a reading
    // prefix: `dd if=.env`, `curl -d @.env`, `wget --post-file=.env`.
    if !reading.described {
        for word in sub.words.iter().skip(1).filter_map(Word::lit) {
            if let Some(path) = secrets::carried_path(word) {
                secret_path(verdict, set, ctx, path, cwd);
            }
        }
    }
    if let Some((implicit, reach)) = secrets::recursive(&sub.words, reading) {
        if implicit {
            folders.extend(cwd.map(Path::to_path_buf));
        }
        for folder in &folders {
            secret_tree(verdict, set, ctx, folder, reach);
        }
    }
    // Git's readers of content: a named path is read; none, and every
    // tracked secret may be.
    let git = secrets::git_read(&sub.words);
    if git.shows {
        let mut named = false;
        // `REV:path` is read from git's objects, which the kernel does not
        // guard: held by the engine whatever the jail.
        OBJECT.with(|object| object.set(true));
        for (path, from_top) in &git.paths {
            let base = if *from_top {
                ctx.root.as_deref().or(cwd)
            } else {
                cwd
            };
            secret_path(verdict, set, ctx, path, base);
            named = true;
        }
        OBJECT.with(|object| object.set(false));
        for word in &git.words {
            if let Some(from) = cwd {
                if super::paths::resolve(word, from, &ctx.home).exists() {
                    secret_path(verdict, set, ctx, word, cwd);
                    named = true;
                }
            }
        }
        if !named {
            verdict.unresolved_tracked = true;
        }
    }
    if secrets::reads_implicitly(&sub.words) {
        verdict.unresolved = true;
    }
    for code in secrets::code_words(&sub.words, reading) {
        for name in secrets::quoted(&code) {
            secret_path(verdict, set, ctx, &name, cwd);
        }
    }
}

thread_local! {
    /// The jail's kernel refuses the working tree's secrets to this call
    /// (a command under the jail; never `read_file`, which the app serves).
    static KERNEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The path being judged is read from git's objects.
    static OBJECT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The line changes what git tracks or what `rg` skips before it reads:
    /// its readers are judged against every secret, not the state now.
    static LINE_CHANGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// The project's index for the decision in progress on this thread.
    static INDEX: std::cell::RefCell<Option<(PathBuf, std::sync::Arc<secret_index::Index>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The index of the project's secret files, read once per decision.
fn project_index(ctx: &Context) -> Option<std::sync::Arc<secret_index::Index>> {
    let root = ctx.root.as_deref()?;
    INDEX.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((at, index)) = slot.as_ref() {
            if at == root {
                return Some(index.clone());
            }
        }
        let index = secret_index::for_root(root);
        *slot = Some((root.to_path_buf(), index.clone()));
        Some(index)
    })
}

/// A read the engine cannot resolve (lot C3.5, second pass): every secret
/// the project holds may go out (only the tracked ones for git's readers),
/// so each is treated as read; when the project's files could not all be
/// listed, the call is asked about and holds the model's condition.
fn possible_reads(verdict: &mut Verdict, set: &RuleSet, ctx: &Context) {
    verdict.unresolved |= verdict
        .reasons
        .iter()
        .any(|reason| secrets::is_unresolved(reason.code));
    if !verdict.unresolved && !verdict.unresolved_tracked {
        return;
    }
    let Some(index) = project_index(ctx) else {
        return;
    };
    if !index.complete {
        verdict.secrets_unknown = true;
        verdict.floor("secret_unknown", String::new());
        return;
    }
    // Under the jail, the working tree's secrets are the kernel's: what a
    // read no one can resolve may still reach is git's objects. A line that
    // changes git's or `rg`'s state is judged against every secret.
    let tracked_only = (!verdict.unresolved || KERNEL.with(std::cell::Cell::get))
        && !LINE_CHANGES.with(std::cell::Cell::get);
    let reachable: Vec<String> = index
        .entries
        .iter()
        .filter(|entry| !tracked_only || index.is_tracked(entry))
        .map(|entry| entry.relative.clone())
        .filter(|subject| !verdict.secrets.contains(subject) && !verdict.cleared.contains(subject))
        .collect();
    let mut asked = Vec::new();
    for subject in reachable {
        let rule = secrets::rule(set, &subject, ctx.sandboxed);
        if rule.is_some_and(|rule| secrets::names_exactly(rule, &subject)) {
            verdict.cleared.push(subject);
            continue;
        }
        verdict.possible.push(subject.clone());
        verdict.secrets.push(subject.clone());
        match rule {
            Some(rule) if rule.action == Action::Allow => {}
            Some(rule) if rule.action == Action::Deny => {
                verdict.denied_by = Some(format!(
                    "{} (from {})",
                    rule.shown(),
                    source_name(rule.source)
                ));
                verdict.raise(
                    Action::Deny,
                    Reason {
                        code: "secret_possible",
                        detail: subject,
                        rule: Some(rule.shown()),
                        source: Some(rule.source),
                    },
                );
            }
            _ => asked.push(subject),
        }
    }
    if !asked.is_empty() {
        let mut shown: Vec<String> = asked.iter().take(3).cloned().collect();
        if asked.len() > 3 {
            shown.push(format!("+{}", asked.len() - 3));
        }
        verdict.keepable = false;
        verdict.raise(
            Action::Ask,
            Reason::plain("secret_possible", shown.join(", ")),
        );
    }
}

/// What "always" proposes for a command no schema describes: its name and
/// the options it starts with, then ` *` (`curl -s *`), so the kept rule
/// spells every option it lets through; the exact command when an option
/// comes after an operand, or a word is computed.
fn schemaless_proposal(sub: &[Word], words: &[String], literal: &[bool]) -> String {
    // Not an option reading: a proposal's text, for a command that is asked
    // anyway (no schema).
    let options: Vec<&String> = words
        .iter()
        .skip(1)
        .take_while(|word| word.starts_with('-') && *word != "--")
        .collect();
    if options.is_empty() {
        return arity::proposal(words, literal);
    }
    let rest = &words[1 + options.len()..];
    // Not an option reading: the same proposal's text.
    let later_option = rest.iter().any(|word| word.starts_with('-'));
    if later_option || literal.iter().any(|known| !known) || sub.is_empty() {
        return arity::escape(&words.join(" "));
    }
    let head: Vec<String> = std::iter::once(&words[0])
        .chain(options)
        .map(|word| arity::escape(word))
        .collect();
    format!("{} *", head.join(" "))
}

fn key(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The decision about `call`, from the rules of `set`, in `ctx`.
#[must_use]
pub fn decide(set: &RuleSet, ctx: &Context, call: &Call) -> Decision {
    let mut judged = Vec::new();
    let mut proposals: Vec<Proposal> = Vec::new();
    let mut keepable = true;
    let mut denied: Option<(String, String)> = None;
    // The strictest verdict so far; a request with nothing judged is asked
    // below, never allowed for want of a reason.
    let mut action = Action::Allow;
    let mut computed = false;
    let mut secrets: Vec<String> = Vec::new();
    let mut possible_secrets: Vec<String> = Vec::new();
    // Named by one command of the line: never only possible.
    let mut named_secrets: Vec<String> = Vec::new();
    let mut secrets_unknown = false;
    INDEX.with(|slot| *slot.borrow_mut() = None);
    KERNEL.with(|kernel| {
        kernel.set(
            ctx.jailed
                && !matches!(
                    call,
                    Call::Paths {
                        tool: "read_file",
                        ..
                    }
                ),
        );
    });
    OBJECT.with(|object| object.set(false));
    LINE_CHANGES.with(|changes| {
        changes.set(match call {
            Call::Terminal { command } => secrets::line_changes(command),
            _ => false,
        });
    });
    let mut kernel_refused: Vec<String> = Vec::new();
    let mut record = |text: String, verdict: Verdict| {
        secrets_unknown |= verdict.secrets_unknown;
        for secret in &verdict.kernel {
            if !kernel_refused.contains(secret) {
                kernel_refused.push(secret.clone());
            }
        }
        for secret in &verdict.secrets {
            if !secrets.contains(secret) {
                secrets.push(secret.clone());
            }
        }
        for secret in &verdict.possible {
            if !possible_secrets.contains(secret) {
                possible_secrets.push(secret.clone());
            }
        }
        for secret in verdict
            .secrets
            .iter()
            .filter(|s| !verdict.possible.contains(s))
        {
            if !named_secrets.contains(secret) {
                named_secrets.push(secret.clone());
            }
        }
        if rank(verdict.action) > rank(action) {
            action = verdict.action;
        }
        if verdict.action != Action::Allow {
            keepable &= verdict.keepable;
            for proposal in verdict.proposals {
                if !proposals.contains(&proposal) {
                    proposals.push(proposal);
                }
            }
        }
        if let (Some(rule), None) = (verdict.denied_by, &denied) {
            denied = Some((text.clone(), rule));
        }
        judged.push(Judged {
            text,
            action: verdict.action,
            reasons: verdict.reasons,
        });
    };
    // The runtime's own store of conversations (lot C3.5, fifth pass, D1):
    // the jail must read it, the runtime runs there, and a conversation
    // that received a secret's content is kept in it. A command or code
    // that names it may read those conversations: asked, said on the card.
    let named_text: Option<String> = match call {
        Call::Terminal { command } => Some((*command).to_string()),
        Call::Code { text, .. } | Call::Text { text, .. } => Some((*text).to_string()),
        Call::Paths { paths, .. } | Call::Search { paths, .. } => Some(paths.join("\n")),
    };
    if let Some(text) = named_text.filter(|text| names_the_session_store(text, &ctx.home)) {
        let mut verdict = Verdict::new();
        verdict.floor("session_store", String::new());
        record(text.chars().take(200).collect(), verdict);
    }
    let (tool, whole) = match call {
        Call::Terminal { command } => {
            let analysis = shell::analyze(command, ctx.cwd.clone(), &ctx.home);
            // A word known only when the line runs, or a line the grammar
            // does not read in full: the same text may run otherwise later.
            computed = !analysis.floors.is_empty()
                || analysis.subs.iter().any(|sub| {
                    sub.argv
                        .iter()
                        .chain(&sub.words)
                        .chain(sub.paths.iter().map(|path| &path.word))
                        .any(|word| !matches!(word, Word::Lit(_)))
                });
            for name in &ctx.env_changed {
                let mut verdict = Verdict::new();
                if name == super::ENV_UNKNOWN {
                    verdict.floor("env_unknown", String::new());
                } else {
                    verdict.floor("env_changed", name.clone());
                }
                possible_reads(&mut verdict, set, ctx);
                record(String::new(), verdict);
            }
            for floor in analysis
                .floors
                .iter()
                .filter(|floor| floor_holds(ctx, floor.code))
            {
                let mut verdict = Verdict::new();
                verdict.floor(floor.code, floor.detail.clone());
                possible_reads(&mut verdict, set, ctx);
                record(String::new(), verdict);
            }
            for sub in &analysis.subs {
                match unroll(sub, ctx) {
                    Ok(runs) => {
                        for run in &runs {
                            record(run.subject(), judge_sub(set, ctx, run));
                        }
                    }
                    Err((code, detail)) => {
                        let mut verdict = Verdict::new();
                        verdict.floor(code, detail);
                        possible_reads(&mut verdict, set, ctx);
                        record(sub.subject(), verdict);
                    }
                }
            }
            ("terminal", (*command).to_string())
        }
        Call::Text { tool, text } => {
            let mut verdict = Verdict::new();
            verdict.rule(set, ctx.sandboxed, tool, text, || "*".to_string());
            for name in secrets::quoted(text) {
                secret_path(&mut verdict, set, ctx, &name, ctx.cwd.as_deref());
            }
            let shown: String = text.chars().take(200).collect();
            record(shown, verdict);
            (*tool, (*text).to_string())
        }
        Call::Paths {
            tool,
            paths,
            unread,
        } => {
            let writes = matches!(*tool, "write_file" | "patch");
            // A write whose files cannot all be told, in a folder not
            // trusted: one of them may be what the runtime lints with the
            // folder's own program (lot C3.2, third pass).
            if writes && *unread && !ctx.trusted {
                let mut verdict = Verdict::new();
                verdict.floor("patch_paths_unread", "");
                record((*tool).to_string(), verdict);
            }
            for raw in *paths {
                let mut verdict = file_call(set, ctx, tool, raw);
                if writes && !ctx.trusted {
                    let path_in_folder = ctx
                        .env_changed
                        .iter()
                        .any(|name| name == "PATH" || name == super::ENV_UNKNOWN);
                    if let Some(linter) = folder_linter(raw, path_in_folder) {
                        verdict.floor("folder_linter", linter);
                    }
                }
                // What returns the file's content: a read, and a patch's diff.
                // Under the jail, a write over a secret the person has (the
                // kernel refuses it, lot C3.5, fourth pass).
                let overwrites = *tool == "write_file"
                    && KERNEL.with(std::cell::Cell::get)
                    && super::paths::real(Path::new(raw)).exists();
                if matches!(*tool, "read_file" | "patch") || overwrites {
                    secret_path(&mut verdict, set, ctx, raw, ctx.cwd.as_deref());
                }
                record(raw.clone(), verdict);
            }
            (*tool, paths.join("\n"))
        }
        Call::Code { tool, text } => {
            let mut verdict = Verdict::new();
            verdict.rule(set, ctx.sandboxed, tool, text, || "*".to_string());
            for name in secrets::quoted(text) {
                secret_path(&mut verdict, set, ctx, &name, ctx.cwd.as_deref());
            }
            // It can read anything the person can.
            verdict.unresolved = true;
            possible_reads(&mut verdict, set, ctx);
            let shown: String = text.chars().take(200).collect();
            record(shown, verdict);
            (*tool, (*text).to_string())
        }
        Call::Search { paths, contents } => {
            for raw in *paths {
                let mut verdict = file_call(set, ctx, "search_files", raw);
                if *contents {
                    secret_path(&mut verdict, set, ctx, raw, ctx.cwd.as_deref());
                    let real = super::paths::real(Path::new(raw));
                    if real.is_dir() {
                        secret_tree(&mut verdict, set, ctx, &real, secrets::Reach::All);
                    }
                }
                record(raw.clone(), verdict);
            }
            ("search_files", paths.join("\n"))
        }
    };
    if judged.is_empty() {
        // Nothing the engine read: asked, never allowed by default.
        let mut verdict = Verdict::new();
        verdict.floor("nothing_judged", String::new());
        action = verdict.action;
        judged.push(Judged {
            text: String::new(),
            action: verdict.action,
            reasons: verdict.reasons,
        });
    }
    let keepable = keepable && action == Action::Ask && !proposals.is_empty();
    // The project and the folder are part of every key: the same text, or
    // the same rules, elsewhere is another request.
    let folder = ctx
        .cwd
        .as_deref()
        .map(|cwd| cwd.to_string_lossy().into_owned())
        .unwrap_or_default();
    let root = ctx
        .root
        .as_deref()
        .map(|root| root.to_string_lossy().into_owned())
        .unwrap_or_default();
    let rule_key = if keepable {
        let mut lines: Vec<String> = proposals
            .iter()
            .map(|proposal| format!("{}\t{}", proposal.tool, proposal.pattern))
            .collect();
        lines.sort();
        key(&format!("rules\n{root}\n{folder}\n{}", lines.join("\n")))
    } else {
        key(&format!("exact\n{tool}\n{root}\n{folder}\n{whole}"))
    };
    let message = (action == Action::Deny).then(|| match &denied {
        Some((text, rule)) => format!(
            "Sub Rosa's rules refuse `{text}`: the rule {rule} matches it. Do not run it another way; tell the person what you wanted to do."
        ),
        None if !kernel_refused.is_empty() && matches!(call, Call::Paths { tool: "write_file" | "patch", .. }) => format!(
            "Sub Rosa's sandbox does not let this run change {}: it may hold secrets, and only the person changes it. Do not change it another way; tell the person what to change.",
            kernel_refused
                .iter()
                .take(3)
                .map(|file| format!("`{file}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None if !kernel_refused.is_empty() => format!(
            "Sub Rosa's sandbox does not let this run read {}: it may hold secrets. Do not read it another way. To read one, call read_file on it: Sub Rosa asks the person, and only a model that runs in a TEE gets its content. A program that loads it (a test, a development server) fails the same way: tell the person they can name the file in a rule in Settings, which makes it readable to every program and every model.",
            kernel_refused
                .iter()
                .take(3)
                .map(|file| format!("`{file}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => "Sub Rosa's rules refuse this call. Do not run it another way; tell the person what you wanted to do.".to_string(),
    });
    Decision {
        action,
        judged,
        proposals: if keepable { proposals } else { Vec::new() },
        keepable,
        rule_key,
        message,
        exact_reusable: !keepable && !computed,
        secrets,
        possible_secrets: possible_secrets
            .into_iter()
            .filter(|secret| !named_secrets.contains(secret))
            .collect(),
        secrets_unknown,
    }
}

/// A file tool's call on one path: the file rules, then the path.
fn file_call(set: &RuleSet, ctx: &Context, tool: &str, raw: &str) -> Verdict {
    let writes = matches!(tool, "write_file" | "patch");
    let mut verdict = Verdict::new();
    let relative = ctx
        .root
        .as_deref()
        .and_then(|root| {
            super::paths::real(Path::new(raw))
                .strip_prefix(root)
                .ok()
                .map(Path::to_path_buf)
        })
        .map_or_else(|| raw.to_string(), |rel| rel.to_string_lossy().into_owned());
    match set.last_match(tool, &relative, ctx.sandboxed) {
        Some(rule) if rule.action != Action::Allow => {
            if rule.action == Action::Deny {
                verdict.denied_by = Some(format!(
                    "{} (from {})",
                    rule.shown(),
                    source_name(rule.source)
                ));
            }
            verdict.keepable = false;
            verdict.raise(
                rule.action,
                Reason {
                    code: "rule",
                    detail: relative.clone(),
                    rule: Some(rule.shown()),
                    source: Some(rule.source),
                },
            );
        }
        Some(_) => {}
        None => verdict.floor("no_rule", relative.clone()),
    }
    judge_path(
        &mut verdict,
        set,
        ctx,
        raw,
        ctx.cwd.as_deref(),
        Use::of(writes),
    );
    verdict
}
