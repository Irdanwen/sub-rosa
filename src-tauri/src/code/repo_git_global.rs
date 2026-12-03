//! The person's global git configuration, read by the app, never by the
//! git it runs (ADR-0124, addendum "frozen file by file", 2026-11-01).
//!
//! Under its Seatbelt profile, git could not follow a `~/.gitconfig` that
//! is a link into a dotfiles folder, nor an `[include] path = ...` to a file
//! elsewhere: it died, the person's global ignore file was silently lost,
//! and files they ignore everywhere (`.env`, `.idea/`) entered the store.
//! So the app's git never reads the person's global configuration. The app
//! reads it itself: `$XDG_CONFIG_HOME/git/config` (or `~/.config/git/config`)
//! then `~/.gitconfig`, links followed, `[include]` followed five levels at
//! most and only inside the home folder (`[includeIf]` is not evaluated, and
//! that is said),
//! and takes two values from it: `core.excludesFile` and
//! `core.attributesFile` (git's defaults under the XDG folder otherwise).
//! What git needs of them is handed to it in a file the app writes
//! (`View`), or applied by the app (the store's own exclusions). A file
//! that cannot be read is logged, and said by the council's evidence.

use std::path::{Path, PathBuf};

/// What the app takes from the person's global configuration.
#[derive(Debug, Default)]
pub struct PersonGlobal {
    /// The content of their global ignore file, if any.
    pub excludes: Option<String>,
    /// The content of their global attributes file, if any.
    pub attributes: Option<Vec<u8>>,
    /// What could not be read, in words.
    pub problems: Vec<String>,
    /// `user.name` and `user.email`, for a commit the git panel makes for
    /// the person (lot C5.1): their identity, never a program.
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    /// `commit.gpgSign`, as git reads a boolean: the panel refuses to make
    /// an unsigned commit where the person signs theirs.
    pub gpg_sign: Option<bool>,
}

const MAX_BYTES: u64 = 1024 * 1024;

/// A file of the person's configuration, links followed as git follows them,
/// opened without waiting (`O_NONBLOCK`: a pipe swapped in after any check
/// never holds the read) and read only when the opened file is a regular one
/// of at most [`MAX_BYTES`] (ADR-0140, addendum 2026-11-07, D4). `Ok(None)`
/// for anything else.
fn read_followed(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Ok(None);
    }
    Ok(Some(bytes))
}
const MAX_INCLUDE_DEPTH: usize = 5;

#[derive(Default)]
struct Found {
    excludes_file: Option<PathBuf>,
    attributes_file: Option<PathBuf>,
    user_name: Option<String>,
    user_email: Option<String>,
    gpg_sign: Option<bool>,
}

/// The person's global configuration, as the app resolves it.
#[must_use]
pub fn person_global() -> PersonGlobal {
    #[cfg(test)]
    {
        let Some((config, xdg)) = super::TEST_GLOBAL_CONFIG.with(|config| config.borrow().clone())
        else {
            return PersonGlobal::default();
        };
        let bound = config
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| config.clone());
        resolve(
            &[xdg.join("git").join("config"), config],
            &xdg,
            &bound,
            &bound,
        )
    }
    #[cfg(not(test))]
    {
        let Some(home) = super::home_dir() else {
            return PersonGlobal::default();
        };
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        resolve(
            &[xdg.join("git").join("config"), home.join(".gitconfig")],
            &xdg,
            &home,
            &home,
        )
    }
}

/// Reads `files` in order (later values win, as in git), then the two
/// files they name (or git's defaults under `xdg`).
pub(super) fn resolve(files: &[PathBuf], xdg: &Path, home: &Path, bound: &Path) -> PersonGlobal {
    let mut found = Found::default();
    let mut problems = Vec::new();
    let bound = std::fs::canonicalize(bound).unwrap_or_else(|_| bound.to_path_buf());
    for file in files {
        if std::fs::symlink_metadata(file).is_err() {
            continue;
        }
        read_config(file, home, &bound, 0, &mut found, &mut problems);
    }
    let excludes_path = found
        .excludes_file
        .unwrap_or_else(|| xdg.join("git").join("ignore"));
    let attributes_path = found
        .attributes_file
        .unwrap_or_else(|| xdg.join("git").join("attributes"));
    let mut read = |path: &Path, what: &str| -> Option<Vec<u8>> {
        if std::fs::symlink_metadata(path).is_err() {
            return None;
        }
        // The person's own file, often a link into their dotfiles:
        // followed, as git follows it.
        match read_followed(path) {
            Ok(Some(bytes)) => Some(bytes),
            Ok(None) => {
                problems.push(format!(
                    "the global {what} file {} is not a file of at most 1 MiB",
                    path.display()
                ));
                None
            }
            Err(error) => {
                problems.push(format!(
                    "the global {what} file {} could not be read: {error}",
                    path.display()
                ));
                None
            }
        }
    };
    let excludes =
        read(&excludes_path, "ignore").map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let attributes = read(&attributes_path, "attributes");
    // The words reach a model (the council's evidence): the home folder is
    // written `~`, never its absolute path.
    let problems: Vec<String> = problems
        .into_iter()
        .map(|problem| tilde(&problem, home))
        .collect();
    for problem in &problems {
        tracing::warn!(%problem, "code: the person's global git configuration");
    }
    PersonGlobal {
        excludes,
        attributes,
        problems,
        user_name: found.user_name,
        user_email: found.user_email,
        gpg_sign: found.gpg_sign,
    }
}

/// `text` with the home folder's path (as given, and resolved) written `~`,
/// and the separator after it `/`, as a person writes it in a git
/// configuration. The longest spelling goes first: a verbatim path
/// (`\\?\C:\Users\me`, what `canonicalize` answers under Windows) holds
/// the plain one, which would otherwise leave `\\?\~` behind.
fn tilde(text: &str, home: &Path) -> String {
    let mut out = text.to_string();
    let mut homes = vec![home.to_path_buf()];
    if let Ok(resolved) = std::fs::canonicalize(home) {
        homes.push(resolved);
    }
    let mut spellings: Vec<String> = homes
        .iter()
        .map(|home| {
            home.to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string()
        })
        .filter(|home| !home.is_empty())
        .collect();
    spellings.sort_by_key(|home| std::cmp::Reverse(home.len()));
    spellings.dedup();
    for home in spellings {
        for separator in ['/', '\\'] {
            out = out.replace(&format!("{home}{separator}"), "~/");
        }
        out = out.replace(&home, "~");
    }
    out
}

/// A path value as git reads one (`--type=path`): `~/` is the home folder,
/// a relative one is relative to `relative_to`.
fn path_value(value: &str, home: &Path, relative_to: &Path) -> PathBuf {
    if let Some(rest) = value.strip_prefix("~/") {
        home.join(rest)
    } else if value == "~" {
        home.to_path_buf()
    } else {
        let path = PathBuf::from(value);
        if path.is_absolute() {
            path
        } else {
            relative_to.join(path)
        }
    }
}

/// A value without its quotes and escapes (`"a b"`, `\"`, `\\`), and
/// without a trailing comment.
fn unquoted(raw: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = raw.trim().chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => quoted = !quoted,
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(match next {
                        'n' => '\n',
                        't' => '\t',
                        other => other,
                    });
                }
            }
            '#' | ';' if !quoted => break,
            other => out.push(other),
        }
    }
    out.trim().to_string()
}

/// A boolean as the panel reads git's: `false`, `no`, `off` and `0` are
/// false, anything else true. A key with no `=` is true to git and one with
/// an empty value false, but both read as empty here: true, so the panel
/// refuses rather than make an unsigned commit (it errs on refusing).
fn git_bool(value: &str) -> bool {
    !matches!(
        value.to_ascii_lowercase().as_str(),
        "false" | "no" | "off" | "0"
    )
}

fn read_config(
    file: &Path,
    home: &Path,
    bound: &Path,
    depth: usize,
    found: &mut Found,
    problems: &mut Vec<String>,
) {
    if depth > MAX_INCLUDE_DEPTH {
        problems.push(format!(
            "{} is included more than {MAX_INCLUDE_DEPTH} levels deep and was not read",
            file.display()
        ));
        return;
    }
    let resolved = match std::fs::canonicalize(file) {
        Ok(resolved) => resolved,
        Err(error) => {
            problems.push(format!("{} could not be read: {error}", file.display()));
            return;
        }
    };
    if !resolved.starts_with(bound) {
        problems.push(format!(
            "{} is outside the home folder and was not read",
            file.display()
        ));
        return;
    }
    let text = match read_followed(&resolved) {
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => {
                problems.push(format!("{} could not be read: {error}", file.display()));
                return;
            }
        },
        Err(error) => {
            problems.push(format!("{} could not be read: {error}", file.display()));
            return;
        }
        Ok(None) => {
            problems.push(format!(
                "{} is not a file of at most 1 MiB and was not read",
                file.display()
            ));
            return;
        }
    };
    let here = file.parent().unwrap_or(home).to_path_buf();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let header = header.split(']').next().unwrap_or_default();
            section = header.trim().to_ascii_lowercase();
            if section.starts_with("includeif") {
                // Its condition (a folder, a branch) is not evaluated: what
                // it would include is not read, and that is said.
                problems.push(format!(
                    "{} has an [includeIf] section, which the app does not evaluate: what it includes was not read",
                    file.display()
                ));
            }
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some((key, value)) => (key.trim().to_ascii_lowercase(), unquoted(value)),
            None => (line.to_ascii_lowercase(), String::new()),
        };
        match (section.as_str(), key.as_str()) {
            ("core", "excludesfile") if !value.is_empty() => {
                found.excludes_file = Some(path_value(&value, home, home));
            }
            ("core", "attributesfile") if !value.is_empty() => {
                found.attributes_file = Some(path_value(&value, home, home));
            }
            ("user", "name") => found.user_name = Some(value).filter(|v| !v.is_empty()),
            ("user", "email") => found.user_email = Some(value).filter(|v| !v.is_empty()),
            // A key with no value is `true` to git.
            ("commit", "gpgsign") => found.gpg_sign = Some(git_bool(&value)),
            ("include", "path") if !value.is_empty() => {
                let included = path_value(&value, home, &here);
                read_config(&included, home, bound, depth + 1, found, problems);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tilde_tests {
    use super::*;

    /// The home folder is written `~` and the separator after it `/`,
    /// whatever its system's (L362: under Windows the folder is verbatim).
    #[test]
    fn the_home_folder_is_written_tilde_with_a_slash_after_it() {
        let verbatim = Path::new(r"\\?\C:\Users\me");
        assert_eq!(
            tilde(r"no \\?\C:\Users\me\x.gitconfig", verbatim),
            "no ~/x.gitconfig"
        );
        let plain = Path::new("/Users/me");
        assert_eq!(tilde("/Users/me/x.gitconfig", plain), "~/x.gitconfig");
        assert_eq!(tilde("in /Users/me, see", plain), "in ~, see");
    }

    /// Under Windows the home folder is given plain (`C:\Users\me`) and the
    /// text names it verbatim (`\\?\C:\Users\me`, what `canonicalize`
    /// answers): the plain spelling is inside the verbatim one, so it must go
    /// second or it leaves `\\?\~` behind.
    #[cfg(windows)]
    #[test]
    fn a_plain_home_inside_a_verbatim_path_leaves_no_prefix_behind() {
        let dir = tempfile::tempdir().unwrap();
        let verbatim = dir.path().canonicalize().unwrap();
        let text = verbatim.display().to_string();
        let plain = PathBuf::from(text.strip_prefix(r"\\?\").expect("a verbatim path"));
        let said = tilde(&format!("{}\\x.gitconfig", verbatim.display()), &plain);
        assert_eq!(said, "~/x.gitconfig");
    }
}

#[cfg(all(test, unix))]
mod fifo_tests {
    use super::*;

    /// D4: the person's ignore file (in a folder the jail writes, a dotfiles
    /// repository opened as a working folder) swapped for a FIFO again and
    /// again, between any check and the open: no read ever waits on it.
    #[test]
    fn a_fifo_swapped_in_never_holds_the_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let xdg = home.join(".config");
        std::fs::create_dir_all(xdg.join("git")).unwrap();
        let ignore = home.join("dotfiles-ignore");
        std::fs::write(
            home.join(".gitconfig"),
            format!("[core]\n\texcludesFile = {}\n", ignore.display()),
        )
        .unwrap();
        std::fs::write(&ignore, "*.log\n").unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let swapper = {
            let (stop, ignore) = (stop.clone(), ignore.clone());
            std::thread::spawn(move || {
                let fifo = ignore.with_extension("fifo");
                let file = ignore.with_extension("file");
                let c_fifo = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = std::fs::remove_file(&fifo);
                    // SAFETY: mkfifo(3) on a path this test owns.
                    unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) };
                    let _ = std::fs::rename(&fifo, &ignore);
                    let _ = std::fs::write(&file, "*.log\n");
                    let _ = std::fs::rename(&file, &ignore);
                }
            })
        };
        let (done, waited) = std::sync::mpsc::channel();
        let reader = {
            let home = home.clone();
            std::thread::spawn(move || {
                for _ in 0..2000 {
                    let _ = resolve(&[home.join(".gitconfig")], &xdg, &home, &home);
                }
                let _ = done.send(());
            })
        };
        let finished = waited.recv_timeout(std::time::Duration::from_secs(60));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        swapper.join().unwrap();
        // A reader stuck on the FIFO is left behind, never joined: the
        // failure is the finding.
        assert!(finished.is_ok(), "a read waited on the FIFO");
        reader.join().unwrap();
    }
}
