//! Every git the app runs on the person's folder, its shadow store or a
//! view runs under a Seatbelt profile of its own (ADR-0124, addendum of
//! 2026-11-04).
//!
//! Git opens what it hashes after checking it (`lstat`, then `open` without
//! `O_NOFOLLOW`): a file swapped for a link between the two is followed. The
//! agent can make that swap in the folder it writes, in a loop, and win the
//! race (measured: 1 time in about 360 `git add`), so a secret outside the
//! folder ended in the store, then in the council's evidence or a rewind.
//! No check made by the app before git starts can close a race inside git.
//! The kernel can: under this profile git reads file contents only from the
//! paths the command names (the granted folder and its repository's top,
//! the store, the view), git's own installation and the system, writes only
//! the store or the view, never reaches the network, never looks up Launch
//! Services, and the credential stores the runtime's profile denies are
//! denied again by name. A link swapped in during the race now points at
//! something git cannot open, and the file is left out.
//!
//! The profile is given to `sandbox-exec` with the real git binary (found
//! once from `git --exec-path`): through `/usr/bin/git`, Apple's `xcrun`
//! shim, each command cost about 0.45 s under a profile; the binary itself
//! costs about 10 ms more than without one. On Windows and Linux there is no
//! Seatbelt: git runs as before, and only the checks the app makes itself
//! (no link at any level under `.git`, files read through descriptors)
//! remain. The ADR says so.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

/// What one git command may touch.
#[derive(Clone, Debug, Default)]
pub struct Jail {
    reads: Vec<PathBuf>,
    writes: Vec<PathBuf>,
}

impl Jail {
    /// A jail that reads and writes nothing beyond git's own needs.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Also lets git read everything under `path`.
    #[must_use]
    pub fn reading(mut self, path: impl AsRef<Path>) -> Self {
        self.reads.push(canonical(path.as_ref()));
        self
    }

    /// Also lets git read and write everything under `path`.
    #[must_use]
    pub fn writing(mut self, path: impl AsRef<Path>) -> Self {
        let path = canonical(path.as_ref());
        self.reads.push(path.clone());
        self.writes.push(path);
        self
    }
}

/// A path as the kernel sees it (`/tmp` is `/private/tmp`), resolved as far
/// as it exists.
fn canonical(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(resolved) = std::fs::canonicalize(existing) {
            let mut out = resolved;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Git's real binary and its installation prefix, found once outside any
/// profile (`git --exec-path`, nothing of any repository read).
static GIT: LazyLock<(PathBuf, Option<PathBuf>)> = LazyLock::new(|| {
    let exec_path = Command::new("git")
        .arg("--exec-path")
        .env("GIT_DIR", super::no_git_dir())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
    let binary = exec_path
        .as_ref()
        .map(|dir| dir.join("git"))
        .and_then(|git| std::fs::canonicalize(git).ok());
    match (binary, exec_path) {
        (Some(binary), Some(exec_path)) => {
            // `<prefix>/libexec/git-core`: the prefix holds git's binaries,
            // its helpers and its templates.
            let prefix = std::fs::canonicalize(&exec_path)
                .ok()
                .and_then(|dir| dir.ancestors().nth(2).map(Path::to_path_buf));
            (binary, prefix)
        }
        _ => (PathBuf::from("git"), None),
    }
});

/// A git command under `jail` (on macOS), its environment still to set.
pub(super) fn git_program(jail: &Jail) -> Command {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.arg("-p").arg(profile(jail)).arg(&GIT.0);
        // Git asks for its current folder first: one the profile lets it
        // read (a caller that runs it elsewhere sets its own).
        let start = jail
            .writes
            .first()
            .or_else(|| jail.reads.first())
            .filter(|path| path.is_dir())
            .cloned()
            .unwrap_or_else(|| PathBuf::from("/"));
        command.current_dir(start);
        command
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = jail;
        Command::new(&GIT.0)
    }
}

/// Quotes a path for SBPL.
#[cfg(target_os = "macos")]
fn quoted(path: &Path) -> String {
    let mut out = String::from("\"");
    for ch in path.to_string_lossy().chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// The profile: everything allowed but file contents outside the named
/// paths, writes outside the named ones, the network and Launch Services;
/// then the credential stores denied by name, last (the later rule wins).
#[cfg(target_os = "macos")]
pub(crate) fn profile(jail: &Jail) -> String {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| canonical(&home));
    let mut out = String::from("(version 1)\n(allow default)\n(deny network*)\n");
    out.push_str("(deny mach-lookup (global-name \"com.apple.coreservices.launchservicesd\"))\n");
    out.push_str("(deny file-read-data)\n(allow file-read-data\n  (literal \"/\")\n");
    for system in [
        "/System",
        "/usr",
        "/bin",
        "/Library/Developer",
        "/Library/Preferences",
        "/Library/Apple",
        "/Applications/Xcode.app",
        "/opt/homebrew",
        "/private/var/db",
        "/private/etc",
        "/dev",
    ] {
        out.push_str(&format!("  (subpath {})\n", quoted(Path::new(system))));
    }
    if let Some(prefix) = &GIT.1 {
        out.push_str(&format!("  (subpath {})\n", quoted(prefix)));
    }
    if let Some(home) = &home {
        // Git's own configuration and ignore files, the person's.
        out.push_str(&format!(
            "  (literal {})\n",
            quoted(&home.join(".gitconfig"))
        ));
        out.push_str(&format!(
            "  (subpath {})\n",
            quoted(&home.join(".config/git"))
        ));
    }
    #[cfg(test)]
    if let Some((config, xdg)) = super::TEST_GLOBAL_CONFIG.with(|config| config.borrow().clone()) {
        out.push_str(&format!("  (literal {})\n", quoted(&canonical(&config))));
        out.push_str(&format!("  (subpath {})\n", quoted(&canonical(&xdg))));
    }
    for path in &jail.reads {
        out.push_str(&format!("  (subpath {})\n", quoted(path)));
    }
    out.push_str(")\n(deny file-write*)\n(allow file-write*\n");
    out.push_str("  (literal \"/dev/null\")\n  (regex #\"^/dev/fd/[0-9]+$\")\n");
    for path in &jail.writes {
        out.push_str(&format!("  (subpath {})\n", quoted(path)));
    }
    out.push_str(")\n");
    if let Some(home) = &home {
        out.push_str("(deny file-read* file-write*\n");
        for relative in crate::hermes_working_dir::SECRET_STORE_DIRS {
            out.push_str(&format!("  (subpath {})\n", quoted(&home.join(relative))));
        }
        for relative in crate::hermes_working_dir::SECRET_STORE_FILES {
            out.push_str(&format!("  (literal {})\n", quoted(&home.join(relative))));
        }
        out.push_str("  (subpath \"/Library/Keychains\")\n)\n");
    }
    out
}
