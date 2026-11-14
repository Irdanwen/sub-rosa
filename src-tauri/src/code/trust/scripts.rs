//! The files a hook's or a command's line names (lot C3.4, second pass,
//! third review): what enters the trust's fingerprint beside the files that
//! hold those lines.
//!
//! Nothing here guesses which file a command will run: an option that takes
//! a value, a launcher (`uv run`, `npx`), a script that loads another, or an
//! interpreter under any name defeat every guess. The line is read by the
//! code rules' one reader of the shell (`code::rules::shell::analyze`,
//! tree-sitter-bash: quotes and escapes decoded as bash decodes them,
//! wrappers and `sh -c` scripts followed), and EVERY literal word of every
//! command, whatever its place, is a candidate: resolved against the folder
//! the command runs in and against the project's root. The inventory then
//! asks the disk: a word that names a file (or a link, or a small folder) of
//! the project enters the fingerprint; one that names nothing yet is kept
//! as a name whose arrival asks again. A word that is not a literal (a
//! variable, a substitution, a pattern, a tilde), a command the reader
//! cannot judge, or a line it cannot read in full makes the line
//! unresolved: the card says it may run files the app does not watch.

use std::path::{Component, Path, PathBuf};

/// A home nobody has: a `~` the reader resolves lands there, never in the
/// folder, and is unresolved.
const NO_HOME: &str = "/nonexistent-home-of-subrosa";

/// `path` with `.` and `..` taken lexically; `None` above `/`.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_os_string()),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    let mut out = PathBuf::from("/");
    for part in parts {
        out.push(part);
    }
    Some(out)
}

/// Every place of the project `root` (canonical) a literal word of
/// `command` may name, relative to `root` (resolved against the folder
/// each command runs in and against `root`), and whether the line names
/// what cannot be told from it.
#[must_use]
pub fn named_files(command: &str, root: &Path) -> (Vec<String>, bool) {
    use crate::code::rules::shell::{analyze, Word};
    let analysis = analyze(command, Some(root.to_path_buf()), Path::new(NO_HOME));
    let mut unresolved = !analysis.floors.is_empty();
    let mut out: Vec<String> = Vec::new();
    // Whether the word names the project's root itself: all of it, more
    // than a fingerprint follows.
    let mut add = |full: &Path| -> bool {
        let Some(full) = normalized(full) else {
            return false;
        };
        if let Ok(relative) = full.strip_prefix(root) {
            let relative = relative.to_string_lossy().into_owned();
            if relative.is_empty() {
                return true;
            }
            if !out.contains(&relative) {
                out.push(relative);
            }
        }
        false
    };
    for sub in &analysis.subs {
        unresolved |= !sub.floors.is_empty();
        let words = sub
            .argv
            .iter()
            .chain(sub.paths.iter().map(|path| &path.word));
        for word in words {
            let text = match word {
                Word::Lit(text) => text,
                Word::Dyn(_) | Word::Glob(_) => {
                    unresolved = true;
                    continue;
                }
            };
            if text.is_empty() {
                continue;
            }
            if text.starts_with(NO_HOME) {
                unresolved = true;
                continue;
            }
            let word = Path::new(text);
            if word.is_absolute() {
                unresolved |= add(word);
                continue;
            }
            match sub.cwd.as_deref() {
                Some(cwd) => unresolved |= add(&cwd.join(word)),
                None => unresolved = true,
            }
            unresolved |= add(&root.join(word));
        }
    }
    (out, unresolved)
}
