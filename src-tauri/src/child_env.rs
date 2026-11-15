//! What a child process is allowed to inherit.
//!
//! The app spawns a lot of children: the Hermes runtime, MCP servers it
//! launches on the runtime's behalf, Swift helpers for dictation and system
//! audio, and small system utilities. Every one of them inherits the app's
//! environment, which is why the sidecar's bearer token no longer lives there
//! (see `carpe_diem::local_session`).
//!
//! That removed the leak at its source. This is the second line, for the
//! children that matter most — the ones that run code the app did not write,
//! for as long as a session lasts. It strips the variables a backend
//! credential could ever travel in, so a helper compromised through some other
//! path finds nothing useful in its own environment.
//!
//! Deliberately a denylist of prefixes rather than an allowlist of names: an
//! allowlist would have to enumerate PATH, HOME, LANG, TMPDIR, the Homebrew
//! and Python variables Hermes needs, and every one a future runtime adds —
//! and the first time one was missing, the symptom would be a runtime that
//! fails to start for reasons nobody connects to this file. The denylist is
//! the part we actually know something about.

use std::process::Command;

/// Variable prefixes that may carry a credential or the address of the local
/// backend. Matched case-sensitively: environment variables are.
const STRIPPED_PREFIXES: &[&str] = &[
    // The local backend's address and bearer, published in process memory now
    // but stripped anyway so a reintroduction cannot reach a child.
    "OS_JUNE_LOCAL_DEV",
    "JUNE_API_URL",
    // june-api's own Figment configuration, which carries the upstream key.
    "JUNE__",
    // The debug-only keychain bypass, and anything else keyed to the operator.
    "SUBROSA_DEV_",
    "CARPE_DIEM_",
];

/// Whether `key` names something a child has no business inheriting.
pub fn is_stripped(key: &str) -> bool {
    STRIPPED_PREFIXES
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

/// Whether a variable's value holds a Carpe Diem key, whatever the variable
/// is called: `cdm_` followed by at least eight letters or digits anywhere
/// in it. A CI runner or a person may hand the key under any name (a
/// workflow's `env:`, a `.envrc`), and a prefix list only knows the names it
/// lists; the value is what must never reach a child that runs code (lot
/// C5.2, the `/sr` workflow). Over-approximates on purpose: a value that
/// merely looks like a key is stripped too.
pub fn holds_provider_key(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut start = 0;
    while let Some(found) = value[start..].find("cdm_") {
        let after = start + found + "cdm_".len();
        let run = bytes[after..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric())
            .count();
        if run >= 8 {
            return true;
        }
        start = after;
    }
    false
}

/// The variables a child that runs the person's own code outside every jail
/// starts with (their git hooks, lot C5.1), a closed and exact list: who
/// they are, their temporary folder and terminal. Everything else of the
/// app's environment stays out, whatever its name: an allowlist fails
/// closed where [`scrub`]'s denylist only knows the names it lists.
pub const CLOSED_NAMES: &[&str] = &["HOME", "USER", "LOGNAME", "TMPDIR", "TERM"];
/// The system's `PATH`, never the app's.
pub const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Whether `name=value` of the app's environment may pass to such a child:
/// a [`CLOSED_NAMES`] entry, or `LANG` or a locale variable (`LC_` and
/// capitals) whose value names no path (no `/`). A value that is not UTF-8,
/// or that holds a provider key, never passes.
#[must_use]
pub fn passes_closed(name: &str, value: &std::ffi::OsStr) -> bool {
    let Some(value) = value.to_str() else {
        return false;
    };
    if holds_provider_key(value) {
        return false;
    }
    if CLOSED_NAMES.contains(&name) {
        return true;
    }
    let locale = name == "LANG"
        || name.strip_prefix("LC_").is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_uppercase() || c == '_')
        });
    locale && !value.contains('/')
}

/// Whether `SHELL` of the app's environment may pass to the person's
/// terminal: an absolute path, plain characters only (no control
/// character, no key). The one variable the terminal adds to the list.
#[must_use]
pub fn passes_shell(value: &std::ffi::OsStr) -> bool {
    value.to_str().is_some_and(|value| {
        value.starts_with('/') && !value.chars().any(char::is_control) && !holds_provider_key(value)
    })
}

/// Whether a variable's name is one the closed list can let through (its
/// value is checked by [`passes_closed`]): for a caller that only knows
/// names.
#[must_use]
pub fn closed_name(name: &str) -> bool {
    passes_closed(name, std::ffi::OsStr::new("x"))
}

/// `vars` as such a child gets them: [`passes_closed`] ones, and `PATH` the
/// system's.
#[must_use]
pub fn closed_from(
    vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut out: Vec<(std::ffi::OsString, std::ffi::OsString)> = vars
        .filter(|(name, value)| name.to_str().is_some_and(|name| passes_closed(name, value)))
        .collect();
    out.push(("PATH".into(), SYSTEM_PATH.into()));
    out
}

/// Clears `command`'s environment and gives it the closed list of the
/// app's ([`closed_from`]). The caller adds what it forces after.
pub fn closed(command: &mut Command) {
    command.env_clear();
    for (name, value) in closed_from(std::env::vars_os()) {
        command.env(name, value);
    }
}

/// Removes every credential-shaped variable from `command`'s environment.
///
/// Call this on any child that outlives a single syscall, before `spawn`.
/// Children that need one of these variables — only the sidecar does — set it
/// explicitly afterwards, so the order matters and the intent is visible.
pub fn scrub(command: &mut Command) {
    // Two sources, and both matter. The process environment is what the child
    // would inherit; the command's own overrides are what a caller set on it
    // before reaching here. Scrubbing only the first would leave a variable
    // that an earlier line explicitly added, which is the harder mistake to
    // see and the easier one to make.
    // By name (a prefix that carries a credential), and by value (a Carpe
    // Diem key under any name, `holds_provider_key`); a name or a value that
    // is not UTF-8 cannot be checked, so it goes too.
    let doomed_pair = |key: &std::ffi::OsStr, value: Option<&std::ffi::OsStr>| {
        key.to_str().is_none_or(is_stripped)
            || value.is_some_and(|value| value.to_str().is_none_or(holds_provider_key))
    };
    let mut doomed: Vec<std::ffi::OsString> = std::env::vars_os()
        .filter(|(key, value)| doomed_pair(key, Some(value)))
        .map(|(key, _)| key)
        .chain(
            command
                .get_envs()
                .filter(|(key, value)| doomed_pair(key, *value))
                .map(|(key, _)| key.to_os_string()),
        )
        .collect();
    doomed.sort();
    doomed.dedup();
    for key in doomed {
        command.env_remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_shaped_names_are_recognized() {
        for key in [
            "OS_JUNE_LOCAL_DEV",
            "OS_JUNE_LOCAL_DEV_BEARER_TOKEN",
            "OS_JUNE_LOCAL_DEV_USER_ID",
            "JUNE_API_URL",
            "JUNE__UPSTREAMS__VENICE__API_KEY",
            "JUNE__LOCAL_DEV__BEARER_TOKEN",
            "SUBROSA_DEV_API_KEY",
            "CARPE_DIEM_PLACES_KEY",
        ] {
            assert!(is_stripped(key), "{key} should not reach a child");
        }
    }

    #[test]
    fn ordinary_names_are_left_alone() {
        // Stripping one of these would break the Hermes runtime in a way that
        // looks like anything except an environment problem.
        for key in [
            "PATH",
            "HOME",
            "LANG",
            "TMPDIR",
            "SHELL",
            "USER",
            "PYTHONPATH",
            "VIRTUAL_ENV",
            "HOMEBREW_PREFIX",
            "SSL_CERT_FILE",
            "JUNE_HERMES_SOURCE_TARBALL_SHA256",
        ] {
            assert!(!is_stripped(key), "{key} must still be inherited");
        }
    }

    #[test]
    fn scrub_removes_the_variable_from_the_child_environment() {
        // Set on the command rather than on this process: a test that mutates
        // the process environment races every other test in the binary.
        let mut command = Command::new("/usr/bin/env");
        command.env("OS_JUNE_LOCAL_DEV_BEARER_TOKEN", "must-not-survive");
        command.env("PATH", "/usr/bin");
        scrub(&mut command);
        // `scrub` removes by name, so the explicit `env` above is undone too —
        // which is the point: a variable a caller set is still a variable the
        // child would see.
        let inherited: Vec<String> = command
            .get_envs()
            .filter_map(|(key, value)| value.map(|_| key.to_string_lossy().into_owned()))
            .collect();
        assert!(
            !inherited
                .iter()
                .any(|key| key == "OS_JUNE_LOCAL_DEV_BEARER_TOKEN"),
            "the token must not survive a scrub"
        );
        assert!(inherited.iter().any(|key| key == "PATH"));
    }

    /// A Carpe Diem key never reaches a child, whatever the variable that
    /// carries it is called (lot C5.2): the runtime the CLI starts, and so
    /// every tool the agent runs, sees neither the key nor `cdm_` value.
    #[test]
    fn a_provider_key_under_any_name_is_removed() {
        for value in [
            "cdm_abcdefgh",
            "Bearer cdm_0123456789abcdef",
            "x=1;cdm_ABCDEFGH12;y=2",
        ] {
            assert!(holds_provider_key(value), "{value}");
        }
        for value in ["cdm_", "cdm_short", "/usr/bin:/opt/cdm_/bin", "decdm"] {
            assert!(!holds_provider_key(value), "{value}");
        }
        let mut command = Command::new("/usr/bin/env");
        command.env("CI_SECRET_ANYNAME", "cdm_0123456789abcdef");
        command.env("SUBROSA_DEV_API_KEY", "cdm_0123456789abcdef");
        command.env("PATH", "/usr/bin");
        scrub(&mut command);
        let inherited: Vec<(String, String)> = command
            .get_envs()
            .filter_map(|(key, value)| {
                value.map(|value| {
                    (
                        key.to_string_lossy().into_owned(),
                        value.to_string_lossy().into_owned(),
                    )
                })
            })
            .collect();
        assert!(
            inherited.iter().all(|(_, value)| !value.contains("cdm_")),
            "{inherited:?}"
        );
        assert!(inherited.iter().any(|(key, _)| key == "PATH"));
    }

    /// The closed list lets through who the person is and their language,
    /// and nothing of the app's: its keys and coordinates, whatever their
    /// name, a locale naming a path, a non-UTF-8 value.
    #[test]
    fn the_closed_list_lets_through_only_what_it_names() {
        let app: Vec<(std::ffi::OsString, std::ffi::OsString)> = [
            ("HOME", "/Users/p"),
            ("USER", "p"),
            ("LANG", "fr_FR.UTF-8"),
            ("LC_ALL", "fr_FR.UTF-8"),
            ("LC_CTYPE", "../../evil"),
            ("TMPDIR", "/tmp/x"),
            ("CARPE_DIEM_API_KEY", "cdm_0123456789abcdef"),
            ("SUBROSA_DEV_API_KEY", "anything"),
            ("JUNE_API_URL", "http://127.0.0.1:1"),
            ("SHELL", "/bin/zsh"),
            ("PATH", "/Users/p/project/node_modules/.bin:/usr/bin"),
            ("TERM", "cdm_0123456789abcdef"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let mut kept: Vec<(String, String)> = closed_from(app.into_iter())
            .into_iter()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect();
        kept.sort();
        assert_eq!(
            kept,
            [
                ("HOME", "/Users/p"),
                ("LANG", "fr_FR.UTF-8"),
                ("LC_ALL", "fr_FR.UTF-8"),
                ("PATH", SYSTEM_PATH),
                ("TMPDIR", "/tmp/x"),
                ("USER", "p"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
        );
    }
}
