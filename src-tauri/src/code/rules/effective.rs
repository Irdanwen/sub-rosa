//! The rules that apply in a folder, computed once for everyone who asks
//! (lot C8.3, fourth pass, M5, ADR-0144).
//!
//! A run's decisions ([`super::answer_trusting_with`]) and the code wiki's
//! marks ([`secret_marks`]) are one computation, [`effective`]: the
//! defaults, the person's file, and the project's file when the person
//! trusts the project as it is now, from the very bytes the trust hashed.
//! Where those two files are is a [`Scope`]: the folder a runtime's home
//! sits in names both ([`Scope::of_runtime_home`], what every spawn names
//! for its process), so a process that reads the rules before (or without)
//! spawning a runtime, such as the wiki of the dock or of `subrosa-code
//! wiki`, asks the same files the run of that process would.
//!
//! The wiki reads no rules file itself: it asks [`secret_marks`], which
//! refuses (fail closed, B11) when the person's file or the trusted
//! project's cannot be read, or one of their rules is set aside: the marks
//! are never guessed, and a reading without them is never made.

use std::path::{Path, PathBuf};

use super::{secrets, RuleSet, SetAside, Source};

/// Where a process's rules are: the person's file and the answers about a
/// folder's trust.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    /// The person's rules (`code-rules.json`); `None`: not known here.
    pub person: Option<PathBuf>,
    /// The answers about a folder's trust (`code-project-trust.json`).
    pub trust: Option<PathBuf>,
}

impl Scope {
    /// The files of `dir`: the person's rules and the trust answers beside
    /// each other, as every spawn names them.
    #[must_use]
    pub fn of_dir(dir: &Path) -> Self {
        Self {
            person: Some(dir.join(super::FILE_NAME)),
            trust: Some(dir.join(crate::code::trust::store::FILE_NAME)),
        }
    }

    /// The files a runtime whose home is `hermes_home` reads: those of the
    /// folder its home sits in (`code::rules::use_home`,
    /// `code::trust::use_home`).
    #[must_use]
    pub fn of_runtime_home(hermes_home: &Path) -> Self {
        hermes_home.parent().map(Self::of_dir).unwrap_or_default()
    }

    /// The files this process's spawns named, and for `root` the trust
    /// answers a test set for that folder (`trust::store_for`).
    #[must_use]
    pub fn of_process(root: Option<&Path>) -> Self {
        Self {
            person: super::person_path(),
            trust: crate::code::trust::store_for(root),
        }
    }
}

/// The rules that apply in a folder.
#[derive(Clone, Debug, Default)]
pub struct Effective {
    pub set: RuleSet,
    /// The folder, canonical; `None` when none was named or it cannot be
    /// resolved.
    pub root: Option<PathBuf>,
    /// The folder's inventory, when the person trusts it as it is now.
    pub granted: Option<crate::code::trust::Inventory>,
    /// No folder was named, or the one named is trusted: a folder named
    /// but that cannot be resolved is a folder not trusted.
    pub trusted: bool,
    /// The project brings a rules file, the person trusted the project once,
    /// and it changed since: its rules no longer count (fifth pass, B19).
    pub project_rules_lapsed: bool,
}

/// The rules of `scope` for a folder at `root`: the defaults, the person's
/// file, and the project's once trusted.
#[must_use]
pub fn effective(scope: &Scope, root: Option<&Path>) -> Effective {
    let folder_given = root.is_some();
    let root = root.and_then(|root| root.canonicalize().ok());
    let granted = root
        .as_deref()
        .and_then(|root| crate::code::trust::granted_with(root, scope.trust.as_deref()));
    let set = RuleSet::assemble_granted(scope.person.as_deref(), root.as_deref(), granted.as_ref());
    let project_rules_lapsed = set.project_file_ignored
        && root
            .as_deref()
            .is_some_and(|root| crate::code::trust::trusted_once(root, scope.trust.as_deref()));
    Effective {
        project_rules_lapsed,
        trusted: !folder_given || granted.is_some(),
        set,
        root,
        granted,
    }
}

/// Why the marks cannot be told: a file of the person's or of the trusted
/// project could not be read, or one of its rules was set aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable {
    /// The file: the person's, or the project's (`.subrosa/rules.json`
    /// under the folder).
    pub file: PathBuf,
    /// Whose file it is.
    pub source: Source,
    /// The whole file could not be read; otherwise one rule, `rule`
    /// (1-based), was set aside.
    pub whole_file: bool,
    pub rule: usize,
    /// The line where reading failed, when it is known.
    pub line: Option<usize>,
    /// What went wrong, as the rules said it (English, for the logs).
    pub message: String,
}

/// What the `secret_file` rules mark in a folder, and whether the
/// project's rules fell since the person trusted it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecretMarks {
    pub patterns: Vec<String>,
    /// [`Effective::project_rules_lapsed`].
    pub project_rules_lapsed: bool,
}

/// The patterns the `secret_file` rules mark in a folder at `root`, as a
/// run of `scope` reads them: the defaults', the person's and the trusted
/// project's. `Err` when one of the person's or the project's files cannot
/// be read, or one of their rules was set aside (the first, named), and
/// when the person's file is not known: the marks are never guessed.
pub fn secret_marks(scope: &Scope, root: &Path) -> Result<SecretMarks, Option<Unreadable>> {
    if scope.person.is_none() {
        return Err(None);
    }
    let effective = effective(scope, Some(root));
    if let Some(refused) = effective
        .set
        .set_aside
        .iter()
        .find(|refused| refused.source != Source::Default)
    {
        return Err(Some(unreadable(
            scope,
            effective.root.as_deref().unwrap_or(root),
            refused,
        )));
    }
    Ok(SecretMarks {
        patterns: effective
            .set
            .rules
            .iter()
            .filter(|rule| rule.tool == secrets::TOOL)
            .map(|rule| rule.pattern.clone())
            .collect(),
        project_rules_lapsed: effective.project_rules_lapsed,
    })
}

fn unreadable(scope: &Scope, root: &Path, refused: &SetAside) -> Unreadable {
    let file = match refused.source {
        Source::Project => root.join(super::PROJECT_FILE),
        _ => scope.person.clone().unwrap_or_default(),
    };
    Unreadable {
        file,
        source: refused.source,
        whole_file: refused.whole_file,
        rule: refused.index + 1,
        line: refused.line,
        message: refused.message.clone(),
    }
}
