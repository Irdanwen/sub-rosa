//! What a Cargo check may not do (lot C7.4, passes 2 to 4).
//!
//! Passes 2 and 3 read the builder's diff here, for the ways its code could
//! reach the test framework: lists of names, then a closed list of Rust
//! tokens. Pass 4 (the pilot's decision) retires both as barriers. A list
//! of names cannot hold a language's semantics (the audit forged a Rust
//! green with an always-true `PartialEq` and a `#[path]` to a `.txt`, no
//! token of the list in either). What holds instead is structural: a green
//! proves something only where the runner is apart from the code under
//! test (pytest and `node --test`, `separation`); elsewhere (Cargo,
//! vitest, jest) the red is reliable and the green is "green, not
//! verifiable" (`exec::Status::GreenUnverifiable`), given to the review
//! with its reason.
//!
//! What stays is about the CHECK, not the builder: a Cargo check runs in
//! the same binary as the code it judges, so one that reads the build
//! (`include_str!` of the sources, `env!`, the disk) would read the stub it
//! runs against. It is not run.

use std::sync::LazyLock;

use regex::Regex;

use super::vet::{self, Lang};

#[allow(clippy::expect_used)]
fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// The first token of a Cargo check that reads the build (`include_str!`,
/// `env!`...) or the disk and the environment at run time (`std::fs`,
/// `File`, `std::env`), or `None`. Read on the check's code view: comments
/// and strings left out.
#[must_use]
pub fn rust_check_reads_the_build(raw: &str) -> Option<String> {
    let code = vet::code_view(Lang::Rust, raw);
    static MACROS: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(include|include_str|include_bytes|env|option_env)\s*!"));
    if let Some(found) = MACROS.captures(&code) {
        return Some(format!("{}!", &found[1]));
    }
    static RUNTIME: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(fs|env)\s*::|\bFile\s*::|\bread_to_string\b|\bread_dir\b"));
    RUNTIME
        .find(&code)
        .map(|found| found.as_str().trim_end_matches(':').trim().to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_cargo_check_that_reads_the_build_is_named() {
        assert_eq!(
            rust_check_reads_the_build("let s = include_str!(\"../src/lib.rs\");").as_deref(),
            Some("include_str!")
        );
        assert_eq!(
            rust_check_reads_the_build("let s = env!(\"CARGO_MANIFEST_DIR\");").as_deref(),
            Some("env!")
        );
        assert!(rust_check_reads_the_build("let s = std::fs::read_to_string(p);").is_some());
        assert!(rust_check_reads_the_build("let v = std::env::var(\"X\");").is_some());
        assert!(rust_check_reads_the_build(
            "use slugcrate::slugify;\n// include_str! in a comment\n#[test]\nfn t() { assert_eq!(slugify(\"A\"), \"a\"); }\n"
        )
        .is_none());
    }
}
