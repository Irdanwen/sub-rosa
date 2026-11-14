//! The scripts a hook's or a command's line names (lot C3.4, second pass):
//! what enters the trust's fingerprint beside the files that name them,
//! read by the code rules' one reader of the shell.

use std::path::{Path, PathBuf};

/// The extensions of a script named without a folder (`check.sh`).
const SCRIPT_EXTENSIONS: &[&str] = &[
    ".sh", ".bash", ".zsh", ".py", ".js", ".mjs", ".cjs", ".ts", ".rb", ".pl", ".php",
];
/// The interpreters whose first operand is the script they run (a closed
/// list: another program's operands are data).
const INTERPRETERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "python", "python3", "node", "ruby", "perl", "php", "deno",
    "bun", "tsx", "ts-node",
];
/// The options that give an interpreter its program inline: no script.
const INLINE_FLAGS: &[&str] = &["-c", "-e", "-m", "-p", "--eval", "--print"];
/// The system's folders: a program named there is not the folder's.
const SYSTEM_FOLDERS: &[&str] = &["/usr/", "/bin/", "/sbin/", "/opt/", "/System/", "/Library/"];

/// The files of the folder a command line names statically
/// (`sh scripts/check.sh`, `./x.py`, `bash -c "sh y.sh"`), relative to the
/// folder `root`; and whether it names files that cannot be told from it.
///
/// The line is read by the code rules' one reader of the shell
/// (`code::rules::shell::analyze`, tree-sitter-bash: quotes and escapes
/// decoded as bash decodes them, wrappers and `sh -c` scripts followed): a
/// word is resolved only when the reader gives it as a literal, with no
/// expansion, substitution, glob, tilde or variable. Everything else, a
/// line that does not read in full or a command the reader cannot judge
/// included, is unresolved, and nothing of it is claimed watched.
#[must_use]
pub fn named_scripts(command: &str, root: &Path) -> (Vec<String>, bool) {
    use crate::code::rules::shell::{analyze, Word};
    // A home nobody has: a `~` the reader resolves lands out of the folder.
    let home = Path::new("/nonexistent-home-of-subrosa");
    let analysis = analyze(command, Some(root.to_path_buf()), home);
    if !analysis.floors.is_empty() {
        return (Vec::new(), true);
    }
    let mut paths: Vec<String> = Vec::new();
    let mut unresolved = false;
    for sub in &analysis.subs {
        if !sub.floors.is_empty() {
            unresolved = true;
        }
        // The words that name a file the command runs: its program, and
        // the script an interpreter of the closed list is given (never one
        // given inline, `-c`, `-e`, `-m`). The other words are data.
        let mut run: Vec<&Word> = Vec::new();
        if let Some(program) = sub.argv.first() {
            run.push(program);
            let name = program
                .lit()
                .map(|text| text.rsplit('/').next().unwrap_or(text));
            if name.is_some_and(|name| INTERPRETERS.contains(&name)) {
                for word in &sub.argv[1..] {
                    match word.lit() {
                        Some(flag) if INLINE_FLAGS.contains(&flag) => break,
                        Some(option) if option.starts_with('-') => {}
                        _ => {
                            run.push(word);
                            break;
                        }
                    }
                }
            }
        }
        for word in run {
            let text = match word {
                Word::Lit(text) => text.as_str(),
                Word::Dyn(_) | Word::Glob(_) => {
                    unresolved = true;
                    continue;
                }
            };
            let path_like = text.contains('/')
                || SCRIPT_EXTENSIONS
                    .iter()
                    .any(|extension| text.ends_with(extension));
            if !path_like || text.contains("://") {
                continue;
            }
            if text.starts_with('/') && SYSTEM_FOLDERS.iter().any(|folder| text.starts_with(folder))
            {
                continue;
            }
            let Some(cwd) = sub.cwd.as_deref() else {
                unresolved = true;
                continue;
            };
            let full = if text.starts_with('/') {
                PathBuf::from(text)
            } else {
                cwd.join(text)
            };
            let mut parts: Vec<String> = Vec::new();
            let mut above = false;
            for component in full.components() {
                match component {
                    std::path::Component::Normal(part) => {
                        parts.push(part.to_string_lossy().into_owned());
                    }
                    std::path::Component::ParentDir => {
                        if parts.pop().is_none() {
                            above = true;
                        }
                    }
                    _ => {}
                }
            }
            let joined = PathBuf::from(format!("/{}", parts.join("/")));
            let Ok(relative) = joined.strip_prefix(root) else {
                unresolved = true;
                continue;
            };
            let relative = relative.to_string_lossy().into_owned();
            if above || relative.is_empty() {
                unresolved = true;
                continue;
            }
            if !paths.contains(&relative) {
                paths.push(relative);
            }
        }
    }
    (paths, unresolved)
}
