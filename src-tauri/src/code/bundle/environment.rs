//! The print of the environment a run worked in (ADR-0143): the system and
//! its version, the pinned runtime, the jail, the versions of the tools the
//! run launched, the lockfiles of its base, its mode and the rules in force.
//! The recipient's replay takes its own and says what differs when the
//! replay does.
//!
//! A tool's version is asked only of a program of a closed list
//! ([`KNOWN_TOOLS`]), found on `PATH` outside the run's folder, run with
//! `--version` and nothing else, for at most five seconds: never a program
//! the model named, never one the agent could have written.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::record::Completion;
use crate::code::provenance::format::sha256_hex;

/// The programs whose version a bundle records, when the run launched them.
pub const KNOWN_TOOLS: &[&str] = &[
    "bash", "bun", "cargo", "clang", "cmake", "deno", "gcc", "git", "go", "java", "javac", "jq",
    "make", "node", "npm", "npx", "perl", "php", "pip", "pip3", "pnpm", "pytest", "python",
    "python3", "rg", "ruby", "rustc", "swift", "tsc", "uv", "yarn", "zsh",
];

/// The lockfiles whose print a bundle records (by their name, at any depth).
pub const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lockb",
    "poetry.lock",
    "uv.lock",
    "Pipfile.lock",
    "requirements.txt",
    "Gemfile.lock",
    "go.sum",
    "composer.lock",
];

/// What a tool's version is written as when it is not found.
pub const ABSENT: &str = "absent";
const VERSION_PATIENCE: Duration = Duration::from_secs(5);

/// The print. Pairs, not maps: a bundle's manifest is canonical JSON, whose
/// keys are words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub os: String,
    pub runtime: String,
    pub sandbox: String,
    pub tools: Vec<(String, String)>,
    pub lockfiles: Vec<(String, String)>,
    pub mode: String,
    pub approvals: String,
    pub trusted: bool,
    pub rules: String,
}

impl Environment {
    /// The canonical JSON value of the print.
    #[must_use]
    pub fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// This machine's system and version.
#[must_use]
pub fn os() -> String {
    let version = if cfg!(target_os = "macos") {
        std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
            .ok()
            .and_then(|plist| {
                let at = plist.find("<key>ProductVersion</key>")?;
                let rest = &plist[at..];
                let start = rest.find("<string>")? + "<string>".len();
                let end = rest[start..].find("</string>")?;
                Some(rest[start..start + end].to_string())
            })
    } else if cfg!(target_os = "linux") {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|l| l.strip_prefix("VERSION_ID="))
                    .map(|v| v.trim_matches('"').to_string())
            })
    } else {
        None
    };
    format!(
        "{} {} {}",
        std::env::consts::OS,
        version.unwrap_or_else(|| "unknown".into()),
        std::env::consts::ARCH
    )
}

/// The programs the run's commands launched, of [`KNOWN_TOOLS`], git
/// always among them.
#[must_use]
pub fn launched(completions: &[Completion]) -> Vec<String> {
    let mut out: Vec<String> = vec!["git".into()];
    for call in completions.iter().flat_map(|c| &c.tool_calls) {
        let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
        let mut texts: Vec<String> = Vec::new();
        for key in ["command", "cmd", "code", "script"] {
            if let Some(text) = args.get(key).and_then(Value::as_str) {
                texts.push(text.to_string());
            }
        }
        if call.name == "execute_code" {
            texts.push("python3".into());
        }
        for text in texts {
            for word in first_words(&text) {
                if KNOWN_TOOLS.contains(&word.as_str()) && !out.contains(&word) {
                    out.push(word);
                }
            }
        }
    }
    out.sort();
    out
}

/// The first word of each simple command of `line` (after the separators
/// and the wrappers a shell reads first), its folder dropped.
fn first_words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let normalized = line
        .replace("&&", "\n")
        .replace("||", "\n")
        .replace("$(", "\n")
        .replace(['|', ';', '`', '(', ')'], "\n");
    for segment in normalized.lines() {
        for word in segment.split_whitespace() {
            if word.contains('=') && !word.starts_with('=') {
                continue;
            }
            if matches!(word, "sudo" | "env" | "time" | "exec" | "nohup" | "command") {
                continue;
            }
            let name = word
                .rsplit('/')
                .next()
                .unwrap_or(word)
                .trim_matches(['"', '\'']);
            out.push(name.to_string());
            break;
        }
    }
    out
}

/// What the print says when the persons' rules differ.
pub const RULES_DIFFER: &str = "your code rules differ from the sender's";

/// What a closed-list name is in the print when it is not asked.
pub const UNKNOWN: &str = "unknown tool, ignored";
/// A program found under a folder the replay, the app or the person
/// writes: never run (ADR-0143 addendum, É1).
pub const NOT_RUN: &str = "found where it is not run";

/// Whether `name` is a tool of the closed list: compared as a string,
/// never resolved otherwise.
#[must_use]
pub fn known(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

/// Where a closed-list tool is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Program(PathBuf),
    /// Found first under one of the excluded folders: never run.
    Excluded,
    Absent,
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Where the closed-list tool `name` is on `PATH`: only absolute entries,
/// the candidate itself canonicalised (links followed) and refused when it
/// lies under one of `excluded` (the run's or the replay's folder, the
/// app's data, the home). A name off the list is never looked for.
#[must_use]
pub fn find(name: &str, path: Option<&std::ffi::OsStr>, excluded: &[&Path]) -> Found {
    let Some(path) = path.filter(|_| known(name)) else {
        return Found::Absent;
    };
    let excluded: Vec<PathBuf> = excluded.iter().map(|e| canonical(e)).collect();
    for dir in std::env::split_paths(path) {
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(name);
        if !candidate.is_file() {
            continue;
        }
        let real = canonical(&candidate);
        if excluded
            .iter()
            .any(|ex| real.starts_with(ex) || canonical(&dir).starts_with(ex))
        {
            return Found::Excluded;
        }
        return Found::Program(real);
    }
    Found::Absent
}

/// The first line `program --version` writes, bounded.
fn version_of(program: &Path) -> String {
    let mut command = std::process::Command::new(program);
    command.arg("--version");
    match crate::code::repo_git::output_within(&mut command, None, VERSION_PATIENCE, 64 * 1024) {
        Ok(output) => {
            let text = if output.stdout.is_empty() {
                output.stderr
            } else {
                output.stdout
            };
            let line = String::from_utf8_lossy(&text)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("present, no version")
                .chars()
                .take(120)
                .collect::<String>();
            super::scrub::mask_tokens(&line)
        }
        Err(_) => "present, no version".into(),
    }
}

/// The `PATH` the agent's runtime gets in `data_dir`
/// (`toolchain::runtime_path`: the login shell's, the usual install places,
/// then the inherited one).
#[must_use]
pub fn runtime_path(data_dir: &Path) -> std::ffi::OsString {
    crate::code::toolchain::runtime_path(&crate::hermes_bridge::headless::code_hermes_home(
        data_dir,
    ))
}

/// The print of `tools` here: each name of the closed list found on the
/// runtime's `PATH` of `data_dir` and asked its version, outside `folder`,
/// `data_dir` and the home; any other name is said unknown and never run.
/// The names may come from a bundle: they are only compared, as strings,
/// with the closed list.
#[must_use]
pub fn tool_versions(tools: &[String], data_dir: &Path, folder: &Path) -> Vec<(String, String)> {
    let path = runtime_path(data_dir);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut excluded: Vec<&Path> = vec![folder, data_dir];
    if let Some(home) = home.as_deref() {
        excluded.push(home);
    }
    tools
        .iter()
        .map(|tool| {
            let version = if known(tool) {
                match find(tool, Some(&path), &excluded) {
                    Found::Program(program) => version_of(&program),
                    Found::Excluded => NOT_RUN.to_string(),
                    Found::Absent => ABSENT.to_string(),
                }
            } else {
                UNKNOWN.to_string()
            };
            (tool.clone(), version)
        })
        .collect()
}

/// What the replay will run to take the print here: each closed-list name
/// of the bundle and where it is found (`inspect` shows it).
#[must_use]
pub fn planned_probes(tools: &[String], data_dir: &Path, folder: &Path) -> Vec<(String, String)> {
    let path = runtime_path(data_dir);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut excluded: Vec<&Path> = vec![folder, data_dir];
    if let Some(home) = home.as_deref() {
        excluded.push(home);
    }
    tools
        .iter()
        .map(|tool| {
            let what = if !known(tool) {
                UNKNOWN.to_string()
            } else {
                match find(tool, Some(&path), &excluded) {
                    Found::Program(program) => format!("{} --version", program.display()),
                    Found::Excluded => NOT_RUN.to_string(),
                    Found::Absent => ABSENT.to_string(),
                }
            };
            (tool.clone(), what)
        })
        .collect()
}

/// The lockfiles of a tree: their path and the print of their bytes.
#[must_use]
pub fn lockfiles(files: &[super::git::File]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = files
        .iter()
        .filter(|f| {
            let name = f.path.rsplit('/').next().unwrap_or(&f.path);
            LOCKFILES.contains(&name)
        })
        .map(|f| (f.path.clone(), sha256_hex(&f.bytes)))
        .collect();
    out.sort();
    out
}

/// The print of the person's rules file of `data_dir` (`none` without one).
#[must_use]
pub fn rules_print(data_dir: &Path) -> String {
    match std::fs::read(data_dir.join(crate::code::rules::FILE_NAME)) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(_) => "none".into(),
    }
}

/// What differs between the sender's print and the recipient's, one
/// sentence each.
#[must_use]
pub fn differences(sent: &Environment, here: &Environment) -> Vec<String> {
    let mut out = Vec::new();
    if sent.os != here.os {
        out.push(format!("the system: {} there, {} here", sent.os, here.os));
    }
    if sent.runtime != here.runtime {
        out.push("the agent runtime's pinned version differs".into());
    }
    if sent.sandbox != here.sandbox {
        out.push(format!(
            "the jail: {} there, {} here",
            sent.sandbox, here.sandbox
        ));
    }
    for (tool, version) in &sent.tools {
        let mine = here
            .tools
            .iter()
            .find(|(t, _)| t == tool)
            .map_or(ABSENT, |(_, v)| v.as_str());
        if mine == UNKNOWN {
            out.push(format!(
                "{}: {UNKNOWN}",
                super::scrub::mask_tokens(&tool.chars().take(60).collect::<String>())
            ));
            continue;
        }
        if mine != version {
            out.push(if mine == ABSENT {
                format!("{tool} is missing here ({version} there)")
            } else if version == ABSENT {
                format!("{tool} is here ({mine}) and was missing there")
            } else {
                format!("{tool}: {version} there, {mine} here")
            });
        }
    }
    if sent.rules != here.rules {
        out.push(RULES_DIFFER.into());
    }
    if sent.trusted != here.trusted {
        out.push(if sent.trusted {
            "the sender trusted the folder; this replay does not".into()
        } else {
            "this replay trusts the folder; the sender did not".into()
        });
    }
    if sent.approvals != here.approvals {
        out.push(format!(
            "unattended requests were answered `{}` there, `{}` here",
            sent.approvals, here.approvals
        ));
    }
    out
}

/// What a run's driver knew when it ran: how unattended requests were
/// answered, whether the folder was trusted, the print of the person's
/// rules, the jail, and the model's context window. Written beside the
/// recording by each invocation (the last one wins).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunFacts {
    pub approvals: String,
    pub trusted: bool,
    pub rules: String,
    pub sandbox: String,
    pub context_length: Option<i64>,
}

fn facts_path(data_dir: &Path, run_id: &str) -> PathBuf {
    data_dir
        .join(super::record::RECORDINGS_DIR)
        .join(format!("{run_id}.facts.json"))
}

/// Writes `facts` for `run_id`. Best effort.
pub fn save_facts(data_dir: &Path, run_id: &str, facts: &RunFacts) {
    let path = facts_path(data_dir, run_id);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_vec(facts) {
        let _ = std::fs::write(&path, text);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

/// The facts `run_id`'s driver wrote, if any.
#[must_use]
pub fn load_facts(data_dir: &Path, run_id: &str) -> Option<RunFacts> {
    std::fs::read(facts_path(data_dir, run_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// The print of the rules file at `path` (`none` without one).
#[must_use]
pub fn rules_print_at(path: Option<&Path>) -> String {
    path.and_then(|p| std::fs::read(p).ok())
        .map_or_else(|| "none".into(), |bytes| sha256_hex(&bytes))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_first_word_of_each_command_is_read_and_only_known_ones_kept() {
        assert_eq!(
            first_words("cd src && FOO=1 /usr/bin/python3 x.py | jq . ; sudo make $(node -v)"),
            vec!["cd", "python3", "jq", "make", "node"]
        );
        let call = |command: &str| super::super::record::ToolCall {
            id: "c".into(),
            name: "terminal".into(),
            arguments: serde_json::json!({"command": command}).to_string(),
        };
        let completion = Completion {
            n: 1,
            turn: 1,
            kind: super::super::record::Kind::Main,
            prompt: None,
            tools_digest: String::new(),
            quiet: false,
            tool_results: Vec::new(),
            stream: true,
            status: 200,
            model: None,
            id: None,
            content: String::new(),
            reasoning: None,
            tool_calls: vec![
                call("python3 -m pytest && ./evil --version"),
                call("rm -rf x"),
            ],
            finish_reason: None,
            usage: None,
            receipt: super::super::record::Receipt {
                status: "absent".into(),
                reason: String::new(),
            },
            error: None,
        };
        assert_eq!(launched(&[completion]), vec!["git", "python3"]);
    }

    #[test]
    #[cfg(unix)]
    fn a_program_in_the_run_s_folder_or_a_relative_path_entry_is_never_run() {
        let root = std::env::temp_dir().join(format!("srb-env-{}", uuid::Uuid::now_v7().simple()));
        let inside = root.join("run/bin");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("jq"), "#!/bin/sh\n").unwrap();
        let path = std::env::join_paths([inside.clone(), PathBuf::from("run/bin")]).unwrap();
        assert_eq!(
            find("jq", Some(&path), &[&root.join("run")]),
            Found::Excluded
        );
        assert!(matches!(find("jq", Some(&path), &[]), Found::Program(_)));
        // A link on the way into an excluded folder: the candidate is judged
        // where it leads.
        let elsewhere = root.join("tools");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(inside.join("jq"), elsewhere.join("jq")).unwrap();
        let path = std::env::join_paths([elsewhere.clone()]).unwrap();
        assert_eq!(
            find("jq", Some(&path), &[&root.join("run")]),
            Found::Excluded
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// É1: a name a bundle forged (a path, `..`, a script) is only compared
    /// with the closed list, never resolved and never run.
    #[test]
    fn a_forged_name_is_never_looked_for() {
        let root = std::env::temp_dir().join(format!("srb-env-{}", uuid::Uuid::now_v7().simple()));
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("check.sh"), "#!/bin/sh\n").unwrap();
        let path = std::env::join_paths([bin.clone()]).unwrap();
        let forged = [
            bin.join("check.sh").to_string_lossy().into_owned(),
            "../bin/check.sh".to_string(),
            "check.sh".to_string(),
            String::new(),
            "git/../check.sh".to_string(),
        ];
        for name in &forged {
            assert!(!known(name), "{name}");
            assert_eq!(find(name, Some(&path), &[]), Found::Absent, "{name}");
        }
        let print = tool_versions(&forged, &root.join("data"), &root.join("folder"));
        assert!(
            print.iter().all(|(_, version)| version == UNKNOWN),
            "{print:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn differences_name_the_tool_the_version_and_the_rules() {
        let sent = Environment {
            tools: vec![
                ("jq".into(), "jq-1.7".into()),
                ("python3".into(), "Python 3.13".into()),
            ],
            rules: "a".into(),
            ..Environment::default()
        };
        let here = Environment {
            tools: vec![("python3".into(), "Python 3.9".into())],
            rules: "b".into(),
            ..Environment::default()
        };
        let said = differences(&sent, &here);
        assert!(said.iter().any(|s| s.starts_with("jq is missing here")));
        assert!(said
            .iter()
            .any(|s| s == "python3: Python 3.13 there, Python 3.9 here"));
        assert!(said.iter().any(|s| s.contains("code rules")));
    }
}
