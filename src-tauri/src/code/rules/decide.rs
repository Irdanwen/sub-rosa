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
use super::{arity, schema, Action, RuleSet, Source};

/// Where the call runs.
#[derive(Clone, Debug)]
pub struct Context {
    /// The project folder, canonical; `None` when no run names one.
    pub root: Option<PathBuf>,
    /// The folder the command starts in; `None` when it cannot be told.
    pub cwd: Option<PathBuf>,
    pub home: PathBuf,
    /// Whether the runtime runs under the write jail.
    pub sandboxed: bool,
    /// Whether `sed` is `/usr/bin/sed` in the run's `PATH` (BSD's, which
    /// reads a separate `-i`'s next word as its suffix).
    pub sed_bsd: bool,
}

/// What is asked about.
pub enum Call<'a> {
    /// A `terminal` command line.
    Terminal { command: &'a str },
    /// `execute_code`'s code, or what `process` writes to a process.
    Text { tool: &'a str, text: &'a str },
    /// A file tool and the paths it names.
    Paths { tool: &'a str, paths: &'a [String] },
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
}

impl Verdict {
    fn new() -> Self {
        Self {
            action: Action::Allow,
            reasons: Vec::new(),
            proposals: Vec::new(),
            keepable: true,
            denied_by: None,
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
fn judge_path(
    verdict: &mut Verdict,
    set: &RuleSet,
    ctx: &Context,
    raw: &str,
    cwd: Option<&Path>,
    write: bool,
) {
    let resolvable = raw.starts_with('/') || raw.starts_with('~');
    let Some(cwd) = cwd.or(resolvable.then_some(ctx.home.as_path())) else {
        verdict.floor("unresolved_path", raw);
        return;
    };
    match place(raw, cwd, &ctx.home, ctx.root.as_deref()) {
        Place::Inside | Place::Device => {}
        Place::Protected => {
            if write {
                verdict.floor("protected_path", raw);
            }
        }
        Place::Outside(shown) => {
            let subject = shown.to_string_lossy().into_owned();
            let real = super::paths::resolve(raw, cwd, &ctx.home);
            verdict.rule(set, ctx.sandboxed, "external_directory", &subject, || {
                folder_pattern(&subject, &real)
            });
        }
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
    let mut named: Vec<(String, Option<Vec<String>>)> = Vec::new();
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
                match super::paths::expand(text, cwd, &ctx.home) {
                    super::paths::Expansion::Literal => {
                        words.push(Word::Lit(text.clone()));
                        named.push((text.clone(), None));
                    }
                    super::paths::Expansion::Matches(found) => {
                        words.extend(found.iter().cloned().map(Word::Lit));
                        named.push((text.clone(), Some(found)));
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
    let mut paths = Vec::with_capacity(sub.paths.len());
    for path in &sub.paths {
        match &path.word {
            Word::Glob(text) => match named.iter().find(|(glob, _)| glob == text) {
                Some((_, None)) => paths.push(shell::PathUse {
                    word: Word::Lit(text.clone()),
                    write: path.write,
                }),
                Some((_, Some(_))) => {}
                None => paths.push(path.clone()),
            },
            _ => paths.push(path.clone()),
        }
    }
    // Every file a glob named is a path, whatever the command: a link
    // among them that leaves the project is asked about, by name.
    for (glob, found) in &named {
        for found in found.iter().flatten() {
            let option_value = glob.starts_with('-');
            let path = if option_value {
                found
                    .split_once('=')
                    .map(|(_, value)| value.to_string())
                    .unwrap_or_default()
            } else {
                found.clone()
            };
            if !path.is_empty() {
                paths.push(shell::PathUse {
                    word: Word::Lit(path),
                    write: sub.writes,
                });
            }
        }
    }
    let expanded = Sub {
        words,
        cwd: sub.cwd.clone(),
        paths,
        floors: sub.floors.clone(),
        writes: sub.writes,
    };
    (expanded, floors)
}

fn judge_sub(set: &RuleSet, ctx: &Context, original: &Sub) -> Verdict {
    let mut verdict = Verdict::new();
    let (expanded, glob_floors) = expand_globs(original, ctx);
    for (code, detail) in glob_floors {
        verdict.floor(code, detail);
    }
    let sub = &expanded;
    for floor in &sub.floors {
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
        let (understanding, described) = schema::check(&sub.words);
        for floor in understanding {
            // A separate `-i` with a suffix after it: read alike only by
            // the BSD sed this run resolves to.
            if floor.code == "sed_in_place_apart" && ctx.sed_bsd {
                continue;
            }
            verdict.floor(floor.code, floor.detail);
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
        match set.last_match("terminal", &subject, ctx.sandboxed) {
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
                    false,
                );
            }
        }
    }
    for path in &sub.paths {
        match &path.word {
            Word::Lit(raw) => judge_path(
                &mut verdict,
                set,
                ctx,
                raw,
                sub.cwd.as_deref(),
                path.write || sub.writes,
            ),
            // A glob is never a resolved path.
            Word::Glob(text) => verdict.floor("unresolved_path", text.clone()),
            Word::Dyn(dynamic) => match &dynamic.anchor {
                Some(anchor) => judge_path(
                    &mut verdict,
                    set,
                    ctx,
                    anchor,
                    sub.cwd.as_deref(),
                    path.write || sub.writes,
                ),
                None => verdict.floor("unresolved_path", dynamic.source.clone()),
            },
        }
    }
    verdict
}

/// What "always" proposes for a command no schema describes: its name and
/// the options it starts with, then ` *` (`curl -s *`), so the kept rule
/// spells every option it lets through; the exact command when an option
/// comes after an operand, or a word is computed.
fn schemaless_proposal(sub: &[Word], words: &[String], literal: &[bool]) -> String {
    let options: Vec<&String> = words
        .iter()
        .skip(1)
        .take_while(|word| word.starts_with('-') && *word != "--")
        .collect();
    if options.is_empty() {
        return arity::proposal(words, literal);
    }
    let rest = &words[1 + options.len()..];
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
    let mut action = Action::Allow;
    let mut record = |text: String, verdict: Verdict| {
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
    let (tool, whole) = match call {
        Call::Terminal { command } => {
            let analysis = shell::analyze(command, ctx.cwd.clone(), &ctx.home);
            for floor in &analysis.floors {
                let mut verdict = Verdict::new();
                verdict.floor(floor.code, floor.detail.clone());
                record(String::new(), verdict);
            }
            for sub in &analysis.subs {
                record(sub.subject(), judge_sub(set, ctx, sub));
            }
            ("terminal", (*command).to_string())
        }
        Call::Text { tool, text } => {
            let mut verdict = Verdict::new();
            verdict.rule(set, ctx.sandboxed, tool, text, || "*".to_string());
            let shown: String = text.chars().take(200).collect();
            record(shown, verdict);
            (*tool, (*text).to_string())
        }
        Call::Paths { tool, paths } => {
            let writes = matches!(*tool, "write_file" | "patch");
            for raw in *paths {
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
                    .map_or_else(|| raw.clone(), |rel| rel.to_string_lossy().into_owned());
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
                judge_path(&mut verdict, set, ctx, raw, ctx.cwd.as_deref(), writes);
                record(raw.clone(), verdict);
            }
            (*tool, paths.join("\n"))
        }
    };
    let keepable = keepable && action == Action::Ask && !proposals.is_empty();
    let rule_key = if keepable {
        let mut lines: Vec<String> = proposals
            .iter()
            .map(|proposal| format!("{}\t{}", proposal.tool, proposal.pattern))
            .collect();
        lines.sort();
        key(&format!("rules\n{}", lines.join("\n")))
    } else {
        key(&format!("exact\n{tool}\n{whole}"))
    };
    let message = (action == Action::Deny).then(|| match &denied {
        Some((text, rule)) => format!(
            "Sub Rosa's rules refuse `{text}`: the rule {rule} matches it. Do not run it another way; tell the person what you wanted to do."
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
    }
}
