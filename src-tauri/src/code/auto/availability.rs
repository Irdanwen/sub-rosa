//! When Auto may be on (lot C8.1, ADR-0141). Never without each of:
//!
//! - the run's own egress proxy, open and not broken (lot C4.1): a judge's
//!   mistake must still meet the run's list of hosts;
//! - a sandbox: never on Windows, which has none ("Sans sandbox");
//! - a project the person trusts (lot C3.2): before it, the project's own
//!   code is asked about one call at a time by the person;
//! - a key, for the judge.
//!
//! Asked when the person switches Auto on, and again before every judged
//! call: a condition that stops holding during the run hands every question
//! back to the person.

use std::path::Path;

/// Why Auto is not available.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    NoProxy,
    NoSandbox,
    Untrusted,
    NoKey,
    NoRun,
    /// The run's jail does not lock its checks yet (its runtime started
    /// before Auto): it starts again, locked, with the next message.
    Unlocked,
}

impl Unavailable {
    /// The sentence the person reads, in their language (`tr!`).
    #[must_use]
    pub fn sentence(self) -> String {
        match self {
            Self::NoProxy => crate::tr!("Auto needs this run's network filter, which is not running yet. Send a first message to start the run, then switch Auto on."),
            Self::NoSandbox => crate::tr!("Auto is off on Windows: runs there have no sandbox."),
            Self::Untrusted => crate::tr!("Auto needs you to trust this project first."),
            Self::NoKey => crate::tr!("Auto needs your Carpe Diem key to judge actions."),
            Self::NoRun => crate::tr!("This chat has no code run."),
            Self::Unlocked => crate::tr!(
                "Auto locks the project's tests in the run's sandbox: the run starts again with your next message."
            ),
        }
    }
}

/// The facts Auto depends on, read by [`facts`] or given by a test.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    pub windows: bool,
    pub proxy: bool,
    pub trusted: bool,
    pub key: bool,
    /// The run's jail locks its checks (`super::lock`).
    pub locked: bool,
}

/// Whether Auto may be on, from `facts`; the first missing condition.
pub fn check(facts: Facts) -> Result<(), Unavailable> {
    if facts.windows {
        return Err(Unavailable::NoSandbox);
    }
    if !facts.proxy {
        return Err(Unavailable::NoProxy);
    }
    if !facts.trusted {
        return Err(Unavailable::Untrusted);
    }
    if !facts.key {
        return Err(Unavailable::NoKey);
    }
    if !facts.locked {
        return Err(Unavailable::Unlocked);
    }
    Ok(())
}

/// Whether the person may switch Auto on: every condition but the lock,
/// which the run's next start applies.
pub fn check_switch(facts: Facts) -> Result<(), Unavailable> {
    check(Facts {
        locked: true,
        ..facts
    })
}

/// The facts for the run `run_id` in `folder`, as this process knows them.
#[must_use]
pub fn facts(run_id: &str, folder: Option<&Path>) -> Facts {
    let trusted = folder
        .and_then(|folder| folder.canonicalize().ok())
        .is_some_and(|root| crate::code::trust::granted(&root).is_some());
    Facts {
        windows: cfg!(windows),
        proxy: crate::code::egress_proxy::active_for(run_id),
        trusted,
        key: super::judge::installed_for(run_id).is_some_and(|judge| judge.ready()),
        locked: super::lock::is_locked(run_id),
    }
}

/// [`check`] of [`facts`].
pub fn available(run_id: &str, folder: Option<&Path>) -> Result<(), Unavailable> {
    check(facts(run_id, folder))
}

/// [`check_switch`] of [`facts`].
pub fn may_switch(run_id: &str, folder: Option<&Path>) -> Result<(), Unavailable> {
    check_switch(facts(run_id, folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Facts = Facts {
        windows: false,
        proxy: true,
        trusted: true,
        key: true,
        locked: true,
    };

    #[test]
    fn auto_needs_every_condition() {
        assert_eq!(check(ALL), Ok(()));
        assert_eq!(
            check(Facts {
                proxy: false,
                ..ALL
            }),
            Err(Unavailable::NoProxy)
        );
        assert_eq!(
            check(Facts {
                windows: true,
                ..ALL
            }),
            Err(Unavailable::NoSandbox)
        );
        assert_eq!(
            check(Facts {
                trusted: false,
                ..ALL
            }),
            Err(Unavailable::Untrusted)
        );
        assert_eq!(check(Facts { key: false, ..ALL }), Err(Unavailable::NoKey));
        assert_eq!(
            check(Facts {
                locked: false,
                ..ALL
            }),
            Err(Unavailable::Unlocked)
        );
        assert_eq!(
            check_switch(Facts {
                locked: false,
                ..ALL
            }),
            Ok(())
        );
    }

    #[test]
    fn a_run_without_an_open_proxy_has_no_auto() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            !facts("run_without_proxy", Some(dir.path())).proxy,
            "no proxy is open for this run"
        );
    }
}
