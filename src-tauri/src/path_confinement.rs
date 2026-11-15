//! One answer to "may this path be touched", for every command that touches
//! the disk.
//!
//! Three call sites used to carry their own version of this check — the media
//! gallery, the Hermes bridge, and the timeline export. All three were correct,
//! which is exactly why they were dangerous: a fourth would have been written
//! from memory. The rules live here now, and `src-tauri/tests/path_confinement.rs`
//! replays one corpus against every caller.
//!
//! Two distinct questions, deliberately kept apart:
//!
//! * **Reading** — the path must already exist, so it is canonicalized (which
//!   resolves symlinks) and required to sit under a root. This is
//!   [`confine_existing`].
//! * **Writing** — the file does not exist yet, so canonicalization has to
//!   stop at the deepest ancestor that does, and the rest of the path is
//!   checked component by component. This is [`confine_new`].
//!
//! Neither is a substitute for not taking a path from the webview in the first
//! place. `save_hermes_bridge_file` opens its own native dialog rather than
//! trusting a destination it was handed; where a path must cross IPC, it comes
//! through here.

use std::path::{Component, Path, PathBuf};

use crate::domain::types::AppError;

/// Directory and file names that never belong in a path the app was asked to
/// read on the user's behalf, wherever they sit in it.
const SENSITIVE_DIRECTORIES: &[&str] = &[".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker"];

/// The one list of secret files: what the app never sends anywhere (to the
/// council's seats, into the code review) and never opens on the person's
/// behalf (the Files panel), whatever git says about them (ADR-0140, third
/// and fourth addenda of 2026-11-03). Recognized by their name only: a
/// secret copied or hard-linked under a plain name is not. One leading or
/// one trailing `*` at most; compared as the disk compares names
/// (`fold_name`: the file systems of macOS and Windows tell apart neither
/// case, in Unicode's sense, nor normalization). Also the git pathspecs that
/// keep them out of a diff (`secret_pathspecs`). Meant to be reused (C3.5).
pub const SECRET_FILE_PATTERNS: &[&str] = &[
    // Environment files (and direnv's, which runs a shell script).
    ".env",
    ".envrc",
    ".env.*",
    ".env-*",
    "*.env",
    // Keys and key stores.
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "*.jks",
    "*.keystore",
    "*.ppk",
    "id_rsa*",
    "id_dsa*",
    "id_ecdsa*",
    "id_ed25519*",
    // Credential files.
    ".npmrc",
    ".pypirc",
    ".netrc",
    ".pgpass",
    ".git-credentials",
    ".credentials",
    "credentials*",
    "*credentials.json",
    "*service-account.json",
    "secrets",
    "secrets.*",
    "auth.lock",
    "keychain-db",
    // Infrastructure and web server secrets.
    "*.tfvars",
    ".htpasswd",
];

/// Not secrets, but never opened on the person's behalf either: a lock the
/// runtime holds (`*.lock`). Only the Files panel's question
/// (`is_sensitive_component`) adds it.
const LOCK_SUFFIX: &str = ".lock";

/// A file name as the disk compares it (lot C3.2, seventh pass, after the
/// sixth audit, F1): APFS and NTFS tell names apart neither by case, with
/// Unicode's own folding (`ſ` is `s`, the Kelvin sign is `k`), nor by
/// normalization (a composed and a decomposed `é` are one name). Folded
/// wider than the disk on purpose (compatibility forms too: a ligature, a
/// full-width letter): a name that folds onto a secret is a secret, never
/// the other way round. Unicode's compatibility caseless match, with an
/// upper then lower case for its case folding: `NFKC(fold(NFKD(fold(NFD(x)))))`.
#[must_use]
pub fn fold_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    let fold = |text: &str| text.to_uppercase().to_lowercase();
    let once = fold(&name.nfd().collect::<String>());
    let twice = fold(&once.nfkd().collect::<String>());
    twice.nfkc().collect()
}

fn matches_pattern(name: &str, pattern: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix('*') {
        name.ends_with(suffix)
    } else if let Some(prefix) = pattern.strip_suffix('*') {
        name.starts_with(prefix)
    } else {
        name == pattern
    }
}

/// Whether `relative` (a path inside a working folder) is a file whose
/// content is never sent: its name matches `SECRET_FILE_PATTERNS`, or it
/// sits in a credential folder (`.ssh`, `.aws`...).
pub fn is_secret_file(relative: &Path) -> bool {
    let names: Vec<String> = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(fold_name(&name.to_string_lossy())),
            _ => None,
        })
        .collect();
    let in_store = names
        .iter()
        .any(|name| SENSITIVE_DIRECTORIES.contains(&name.as_str()));
    in_store || names.last().is_some_and(|name| is_secret_name(name))
}

/// Whether one folded file name (`fold_name`) is in `SECRET_FILE_PATTERNS`.
fn is_secret_name(name: &str) -> bool {
    SECRET_FILE_PATTERNS
        .iter()
        .any(|pattern| matches_pattern(name, pattern))
}

/// Git pathspecs that leave every secret file out of a command (a diff,
/// its stat), at any depth, without case.
pub fn secret_pathspecs() -> Vec<String> {
    SECRET_FILE_PATTERNS
        .iter()
        .map(|pattern| format!(":(exclude,glob,icase)**/{pattern}"))
        .chain(
            SENSITIVE_DIRECTORIES
                .iter()
                .map(|folder| format!(":(exclude,glob,icase)**/{folder}/**")),
        )
        .collect()
}

/// Whether `candidate` sits under `root`, without touching the filesystem.
///
/// A `..` anywhere in `candidate` fails outright rather than being normalized:
/// a caller that meant to escape and a caller that built a path sloppily are
/// indistinguishable here, and neither should win.
pub fn is_confined(root: &Path, candidate: &Path) -> bool {
    if candidate
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return false;
    }
    candidate.starts_with(root)
}

/// Whether any component of `path` names something the app should not hand
/// back, such as a key directory or a dotenv file.
pub fn is_sensitive_path(path: &Path) -> bool {
    path.components().any(|component| {
        let Component::Normal(name) = component else {
            return false;
        };
        name.to_str().is_some_and(is_sensitive_component)
    })
}

/// Whether one path component names a credential store. The union of what the
/// Hermes bridge and the media gallery each used to check on their own — when
/// two lists are merged the wider one wins, or factoring loses coverage.
pub fn is_sensitive_component(name: &str) -> bool {
    let normalized = fold_name(name);
    SENSITIVE_DIRECTORIES.contains(&normalized.as_str())
        || is_secret_name(&normalized)
        || normalized.ends_with(LOCK_SUFFIX)
}

/// The canonical form of an **existing** path, once it is proven to sit under
/// one of `roots` and to name nothing sensitive.
///
/// `roots` that do not exist are skipped rather than failing the call: the
/// gallery directory and a session working folder both come and go.
pub fn confine_existing(
    roots: &[PathBuf],
    requested: &Path,
    error_code: &'static str,
    denied_message: &'static str,
) -> Result<PathBuf, AppError> {
    let resolved = requested
        .canonicalize()
        .map_err(|error| AppError::new(error_code, error.to_string()))?;
    if is_sensitive_path(&resolved) {
        return Err(AppError::new(error_code, denied_message));
    }
    let allowed = roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| is_confined(&root, &resolved));
    if !allowed {
        return Err(AppError::new(error_code, denied_message));
    }
    Ok(resolved)
}

/// The resolved form of a path that does **not** exist yet, proven to land
/// under one of `roots`.
///
/// The deepest existing ancestor is canonicalized (so a symlinked parent
/// cannot point the write out of the root) and the remaining components are
/// required to be plain names. Nothing is created here — the caller decides
/// whether to make the parent directories, and now knows where they will land.
pub fn confine_new(
    roots: &[PathBuf],
    requested: &Path,
    error_code: &'static str,
    denied_message: &'static str,
) -> Result<PathBuf, AppError> {
    let deny = || AppError::new(error_code, denied_message);
    if !requested.is_absolute() {
        return Err(deny());
    }
    // Split at the deepest ancestor that exists. Everything below it must be a
    // plain component: no `..`, no `.`, no second root.
    let mut existing = requested.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(std::ffi::OsString::from) else {
            return Err(deny());
        };
        let Some(parent) = existing.parent().map(Path::to_path_buf) else {
            return Err(deny());
        };
        tail.push(name);
        existing = parent;
    }
    let mut resolved = existing.canonicalize().map_err(|_| deny())?;
    for name in tail.iter().rev() {
        let component = Path::new(name.as_os_str());
        if component.components().count() != 1
            || !matches!(component.components().next(), Some(Component::Normal(_)))
        {
            return Err(deny());
        }
        resolved.push(name);
    }
    if is_sensitive_path(&resolved) {
        return Err(deny());
    }
    let allowed = roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| is_confined(&root, &resolved));
    if !allowed {
        return Err(deny());
    }
    Ok(resolved)
}

/// `path` as given when it is absolute, else read from `base`. A relative
/// path is how a chat prompt names a file inside the Hermes workspace
/// (`attachmentPromptPath`), and it means nothing against the process's own
/// working directory. Joining is not confining: the result still goes through
/// [`confine_existing`], which refuses a `..` that climbs out.
pub fn resolve_relative_to(base: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_relative_path_is_read_from_its_base_and_still_confined() {
        let root = temp_root("relative");
        let workspace = root.join("workspace");
        fs::create_dir_all(workspace.join("uploads")).unwrap();
        fs::write(workspace.join("uploads/cat.png"), b"png").unwrap();
        fs::write(root.join("secret.txt"), b"no").unwrap();

        let inside = resolve_relative_to(&workspace, "uploads/cat.png");
        assert_eq!(
            confine_existing(
                std::slice::from_ref(&workspace),
                &inside,
                "denied",
                "denied"
            )
            .unwrap(),
            workspace.join("uploads/cat.png")
        );
        let absolute = workspace.join("uploads/cat.png");
        assert_eq!(
            resolve_relative_to(Path::new("/elsewhere"), absolute.to_str().unwrap()),
            absolute
        );
        let climbing = resolve_relative_to(&workspace, "../secret.txt");
        assert!(confine_existing(&[workspace], &climbing, "denied", "denied").is_err());
    }

    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("subrosa-confine-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn is_confined_rejects_parent_components() {
        let root = Path::new("/tmp/root");
        assert!(is_confined(root, Path::new("/tmp/root/a/b.txt")));
        assert!(!is_confined(root, Path::new("/tmp/root/../etc/passwd")));
        assert!(!is_confined(root, Path::new("/tmp/other/a.txt")));
        assert!(!is_confined(root, Path::new("/tmp/rootless/a.txt")));
    }

    #[test]
    fn sensitive_paths_are_named_wherever_they_sit() {
        for path in [
            "/home/u/.ssh/id_rsa",
            "/home/u/project/.env",
            "/home/u/project/.env.local",
            "/w/.AWS/config",
            "/w/server.pem",
            "/w/credentials.json",
            "/w/id_ed25519",
            "/w/keys/wildcard.pfx",
            "/w/state/auth.lock",
            "/w/application_default_credentials.json",
        ] {
            assert!(is_sensitive_path(Path::new(path)), "should flag {path}");
        }
        assert!(!is_sensitive_path(Path::new("/home/u/notes/report.md")));
        assert!(!is_sensitive_path(Path::new("/home/u/environment.txt")));
    }

    #[test]
    fn confine_existing_resolves_within_a_root() {
        let root = temp_root("existing");
        let file = root.join("note.md");
        fs::write(&file, b"x").unwrap();
        let ok = confine_existing(std::slice::from_ref(&root), &file, "e", "denied").unwrap();
        assert_eq!(ok, file.canonicalize().unwrap());

        let outside = temp_root("existing-outside").join("other.md");
        fs::write(&outside, b"x").unwrap();
        assert!(confine_existing(std::slice::from_ref(&root), &outside, "e", "denied").is_err());

        let secret = root.join(".env");
        fs::write(&secret, b"x").unwrap();
        assert!(confine_existing(std::slice::from_ref(&root), &secret, "e", "denied").is_err());
    }

    #[test]
    fn confine_existing_follows_a_symlink_out_and_refuses() {
        let root = temp_root("symlink");
        let outside = temp_root("symlink-outside");
        let target = outside.join("secret.txt");
        fs::write(&target, b"x").unwrap();
        let link = root.join("link.txt");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(not(unix))]
        let _ = fs::copy(&target, &link);
        #[cfg(unix)]
        assert!(
            confine_existing(std::slice::from_ref(&root), &link, "e", "denied").is_err(),
            "a symlink pointing out of the root must not resolve"
        );
    }

    #[test]
    fn confine_new_accepts_a_file_that_does_not_exist_yet() {
        let root = temp_root("new");
        let target = root.join("sub").join("dir").join("out.txt");
        let resolved = confine_new(std::slice::from_ref(&root), &target, "e", "denied").unwrap();
        assert!(resolved.starts_with(&root));
        assert!(resolved.ends_with("sub/dir/out.txt"));
    }

    #[test]
    fn confine_new_refuses_to_leave_the_root() {
        let root = temp_root("new-escape");
        let outside = temp_root("new-escape-outside");
        assert!(confine_new(
            std::slice::from_ref(&root),
            &outside.join("x.txt"),
            "e",
            "denied"
        )
        .is_err());
        assert!(
            confine_new(
                std::slice::from_ref(&root),
                &root.join("../x.txt"),
                "e",
                "denied"
            )
            .is_err(),
            "a parent component must not be normalized away"
        );
        assert!(
            confine_new(
                std::slice::from_ref(&root),
                Path::new("relative.txt"),
                "e",
                "denied"
            )
            .is_err(),
            "a relative path has no root to be judged against"
        );
    }

    #[cfg(unix)]
    #[test]
    fn confine_new_refuses_a_symlinked_parent_that_points_out() {
        let root = temp_root("new-symlink");
        let outside = temp_root("new-symlink-outside");
        let link = root.join("escape");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(
            confine_new(
                std::slice::from_ref(&root),
                &link.join("payload.txt"),
                "e",
                "denied"
            )
            .is_err(),
            "the deepest existing ancestor is canonicalized, so the link resolves out"
        );
    }

    #[test]
    fn secret_files_are_known_by_name_whatever_the_case() {
        for name in [
            ".env",
            "app/.env.production",
            "certs/server.pem",
            "tls.KEY",
            "id_rsa",
            "id_rsa.pub",
            "deploy/id_ed25519_github",
            "store.p12",
            ".npmrc",
            ".pypirc",
            ".netrc",
            "credentials",
            "config/credentials.json",
            ".ssh/config",
            "home/.aws/config",
            // Every name the re-audit found still sent.
            "id_ecdsa",
            "id_dsa",
            "secrets.json",
            ".git-credentials",
            ".pgpass",
            "client.pfx",
            "release.jks",
            "putty.ppk",
            "prod.env",
            ".env-prod",
            "service-account.json",
            "gcp/my-service-account.json",
            "application_default_credentials.json",
            "auth.lock",
            "keychain-db",
            ".ENV",
            "Prod.ENV",
            "terraform.tfvars",
            "infra/prod.auto.tfvars",
            ".htpasswd",
            "site/.htpasswd",
            // direnv's file runs a shell script and sets the environment
            // (C3.3, second pass).
            ".envrc",
        ] {
            assert!(is_secret_file(Path::new(name)), "{name}");
        }
        for name in ["src/main.rs", "env.ts", "keys.md", "README", "Cargo.lock"] {
            assert!(!is_secret_file(Path::new(name)), "{name}");
        }
        assert!(secret_pathspecs()
            .iter()
            .all(|spec| spec.starts_with(":(exclude,glob,icase)**/")));
    }

    /// Names the disk folds onto a secret are secrets (sixth audit, F1):
    /// a long s, a Kelvin sign, a dotted capital, a ligature, a full-width
    /// letter, upper case, and composed or decomposed accents alike.
    #[test]
    fn a_name_the_disk_folds_onto_a_secret_is_a_secret() {
        for name in [
            "\u{17f}ecrets.json",
            "SECRETS.JSON",
            ".ENV",
            "config/.\u{212a}ube/config",
            ".\u{17f}\u{17f}h/id_ed25519.pub",
            "\u{fb01}rebase-\u{17f}ervice-account.json",
            "\u{ff0e}env",
            "CREDENTIALS",
            "cl\u{e9}.pem",
            "cle\u{301}.PEM",
            "C\u{301}.key",
        ] {
            assert!(is_secret_file(Path::new(name)), "{name:?}");
        }
        assert!(is_sensitive_component("\u{17f}ecrets.json"));
        assert!(is_sensitive_component(".\u{17f}SH"));
        assert_eq!(fold_name("Cafe\u{301}"), fold_name("caf\u{e9}"));
        assert_eq!(fold_name("STRA\u{df}E"), "strasse");
        for name in [
            "\u{17f}rc/main.rs",
            "env.ts",
            "r\u{e9}sum\u{e9}.md",
            "\u{130}ndex.md",
        ] {
            assert!(!is_secret_file(Path::new(name)), "{name:?}");
        }
    }
}
