//! The subject of a file, as a rule's pattern names it. Not gated on the
//! platform: Windows is where it went wrong.

use std::path::Path;

use super::secrets::subject;

/// A file's subject is written with `/` between its names, the way a rule's
/// pattern is, on every platform: Windows spells the same file `ops\.env`,
/// which `ops/*` never matched, so a trusted project's `secret_file` mark
/// asked where it denied (merge of the suivis, 2026-12-01).
#[test]
fn a_subject_is_written_with_the_rules_separator() {
    let root = Path::new(if cfg!(windows) { "C:\\proj" } else { "/proj" });
    let home = Path::new(if cfg!(windows) { "C:\\home" } else { "/home" });
    let inside = root.join("ops").join("deep").join(".env");
    assert_eq!(subject(&inside, Some(root), home), "ops/deep/.env");
    let personal = home.join(".ssh").join("id_ed25519");
    assert_eq!(subject(&personal, Some(root), home), "~/.ssh/id_ed25519");
    // The pattern the project writes matches the subject on every platform.
    assert!(crate::code::rules::glob::matches("ops/*", "ops/.env"));
    assert!(crate::code::rules::glob::matches(
        "ops/*",
        &subject(&root.join("ops").join(".env"), Some(root), home)
    ));
}
