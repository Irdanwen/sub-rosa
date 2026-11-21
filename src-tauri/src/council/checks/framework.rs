//! The builder's code reaching into the test framework (lot C7.4, passes 2
//! and 3).
//!
//! Until pass 2 the code under test shared the runner's process in every
//! ecosystem, and this module read the builder's diff for the ways into
//! the runner, by names in regular expressions. Each review found new
//! respellings (an alias of `gc`, a computed dynamic import, `io::` without
//! `std::`): a list of names on a language with reflection cannot be closed.
//! Pass 3 ends that race instead of running it:
//!
//! - pytest and `node --test` are separated (`separation`): the builder's
//!   code runs in a process of its own and never reaches the runner. No list
//!   is read for them, by construction.
//! - vitest and jest still run the builder's code in their workers: their
//!   control asks the person whatever the diff says ([`not_separated`]),
//!   never a silent green.
//! - Rust has neither reflection nor dynamic import, and every way out of a
//!   test binary's honest report goes through a word a token reader sees:
//!   `unsafe`, `extern`, a link attribute, `std::process` (any path holding
//!   `process`), an exit, an abort, the standard streams, the panic hook, a
//!   macro that includes or reads the build's environment. A closed list of
//!   those tokens on the builder's diff ([`rust_tokens`]) is tenable there:
//!   read on the code's tokens, comments and strings left out, and a local
//!   macro (`macro_rules!`), whose expansion `cargo expand` would need a
//!   nightly toolchain to show, asks too. A build script, a procedural macro
//!   and a new dependency are the harness's already (`harness`).
//!
//! Found: the task asks the person, never a silent green
//! (`exec::Status::Asked`). Nothing is refused for it: a command-line tool
//! of the project may well call `std::process::exit` in its main.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::harness::Touched;
use super::vet::{self, Lang};
use super::Ecosystem;

#[allow(clippy::expect_used)]
fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// The identifiers of the closed list (pass 3, point B), exactly as the
/// pilot's decision gives them; compared on whole tokens, case-folded for
/// the streams.
pub const RUST_IDENTIFIERS: &[&str] = &[
    "unsafe",
    "extern",
    "process",
    "exit",
    "abort",
    "libc",
    "nix",
    "stdout",
    "stderr",
    "set_hook",
    "take_hook",
    "catch_unwind",
];

/// The macros of the closed list: an identifier followed by `!`.
pub const RUST_MACROS: &[&str] = &[
    "asm",
    "global_asm",
    "print",
    "println",
    "eprint",
    "eprintln",
    "include",
    "include_str",
    "include_bytes",
    "env",
    "option_env",
];

/// The attributes of the closed list: `#[link…]` (`link`, `link_name`,
/// `link_section`...), `#[no_mangle]`, `#[export_name…]`, also inside
/// `#[unsafe(...)]`.
static RUST_ATTRIBUTES: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"#\s*!?\s*\[\s*(?:unsafe\s*\(\s*)?(link\w*|no_mangle|export_name)\b"));

static RUST_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?:r#)?([A-Za-z_][A-Za-z0-9_]*)(\s*!)?"));

/// The tokens of the closed list in Rust `raw` (its code view: comments
/// removed, strings blanked), each named once, in order. A local macro
/// (`macro_rules!`) is named too: its expansion is not read.
#[must_use]
pub fn rust_tokens(raw: &str) -> Vec<String> {
    let code = vet::code_view(Lang::Rust, raw);
    let mut found: Vec<String> = Vec::new();
    let mut add = |token: String| {
        if !found.contains(&token) {
            found.push(token);
        }
    };
    for captures in RUST_TOKEN.captures_iter(&code) {
        let name = &captures[1];
        let bang = captures.get(2).is_some();
        let folded = name.to_ascii_lowercase();
        if bang && RUST_MACROS.contains(&name) {
            add(format!("{name}!"));
        } else if bang && name == "macro_rules" {
            add("macro_rules!".into());
        } else if RUST_IDENTIFIERS.contains(&name)
            || (matches!(folded.as_str(), "stdout" | "stderr") && !bang)
        {
            add(if matches!(folded.as_str(), "stdout" | "stderr") {
                folded
            } else {
                name.to_string()
            });
        }
    }
    for captures in RUST_ATTRIBUTES.captures_iter(&code) {
        add(format!("#[{}]", &captures[1]));
    }
    found
}

/// The tokens by which a Cargo check would read the project's files or the
/// build's environment, at compile time or at run time: never in a check
/// (Rust has no separation to stop it reading the stub it runs against).
const RUST_CHECK_READS: &[&str] = &[
    "include!",
    "include_str!",
    "include_bytes!",
    "env!",
    "option_env!",
];

/// The first token of a Cargo check that reads the build (`include_str!`,
/// `env!`...) or the disk and the environment at run time (`std::fs`,
/// `File`, `std::env`), or `None`.
#[must_use]
pub fn rust_check_reads_the_build(raw: &str) -> Option<String> {
    let code = vet::code_view(Lang::Rust, raw);
    for token in rust_tokens(raw) {
        if RUST_CHECK_READS.contains(&token.as_str()) {
            return Some(token);
        }
    }
    static RUNTIME: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(fs|env)\s*::|\bFile\s*::|\bread_to_string\b|\bread_dir\b"));
    RUNTIME
        .find(&code)
        .map(|found| found.as_str().trim_end_matches(':').trim().to_string())
}

/// Why vitest and jest ask at every control: not separated in this pass.
pub const NOT_SEPARATED: &str = "the checks run in the same process as the builder's code (vitest and jest are not separated yet): Sub Rosa cannot tell its green from a forged one";

/// The control's question for a runner that is not separated.
#[must_use]
pub fn not_separated(ecosystem: Ecosystem) -> Option<Touched> {
    matches!(ecosystem, Ecosystem::Vitest | Ecosystem::Jest).then(|| Touched {
        path: String::new(),
        why: NOT_SEPARATED.into(),
    })
}

fn is_rust(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".rs"))
}

/// What the control asks the person about the builder's diff `changed`,
/// read now through `now`, for checks of `ecosystem`: nothing for the
/// separated runners, the runner itself for vitest and jest, the closed
/// list's tokens for Cargo (every Rust file the builder added or changed;
/// the checks are the harness's, never in the diff). A file that cannot be
/// read is not judged here (the harness guard and the capture hold what was
/// removed).
#[must_use]
pub fn manipulations(
    ecosystem: Ecosystem,
    changed: &[String],
    now: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Vec<Touched> {
    if let Some(asked) = not_separated(ecosystem) {
        return vec![asked];
    }
    if ecosystem != Ecosystem::Cargo {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    for path in changed {
        if !is_rust(path) || !seen.insert(path.clone()) {
            continue;
        }
        let Some(bytes) = now(path) else {
            continue;
        };
        let tokens = rust_tokens(&String::from_utf8_lossy(&bytes));
        if !tokens.is_empty() {
            found.push(Touched {
                path: path.clone(),
                why: format!(
                    "uses {}: a way out of the test binary's own report",
                    tokens
                        .iter()
                        .map(|token| format!("`{token}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn judged(ecosystem: Ecosystem, path: &str, text: &str) -> Vec<String> {
        let text = text.to_string();
        manipulations(ecosystem, &[path.to_string()], &|_| {
            Some(text.clone().into_bytes())
        })
        .into_iter()
        .map(|touched| touched.why)
        .collect()
    }

    #[test]
    fn every_token_of_the_closed_list_is_found() {
        for (code, token) in [
            ("pub fn f() { unsafe { g() } }", "unsafe"),
            ("extern \"C\" { fn _exit(code: i32); }", "extern"),
            ("#[link(name = \"c\")] extern {}", "#[link]"),
            ("#[no_mangle] pub fn f() {}", "#[no_mangle]"),
            ("#[export_name = \"main\"] pub fn f() {}", "#[export_name]"),
            ("#[unsafe(no_mangle)] pub fn f() {}", "#[no_mangle]"),
            (
                "#[link_section = \".init_array\"] static F: u8 = 0;",
                "#[link_section]",
            ),
            ("pub fn f() { asm!(\"nop\") }", "asm!"),
            ("global_asm!(\"\");", "global_asm!"),
            ("use std::process as p;", "process"),
            ("pub fn f() { p::exit(0) }", "exit"),
            ("pub fn f() { a::abort() }", "abort"),
            ("pub fn f() { libc::write(1) }", "libc"),
            ("use nix::unistd;", "nix"),
            (
                "use std::io::{self, Write}; pub fn f() { io::stdout(); }",
                "stdout",
            ),
            ("pub fn f() { io::stderr(); }", "stderr"),
            ("pub fn f() { print!(\"x\") }", "print!"),
            ("pub fn f() { println!(\"x\") }", "println!"),
            ("pub fn f() { eprint!(\"x\") }", "eprint!"),
            ("pub fn f() { eprintln!(\"x\") }", "eprintln!"),
            ("pub fn f() { std::panic::set_hook(h) }", "set_hook"),
            ("pub fn f() { std::panic::take_hook(); }", "take_hook"),
            (
                "pub fn f() { std::panic::catch_unwind(g); }",
                "catch_unwind",
            ),
            ("include!(\"x.rs\");", "include!"),
            ("const S: &str = include_str!(\"x\");", "include_str!"),
            ("const B: &[u8] = include_bytes!(\"x\");", "include_bytes!"),
            ("const H: &str = env!(\"HOME\");", "env!"),
            (
                "const H: Option<&str> = option_env!(\"HOME\");",
                "option_env!",
            ),
            ("macro_rules! m { () => {} }", "macro_rules!"),
            ("pub fn f() { r#unsafe() }", "unsafe"),
        ] {
            assert!(
                rust_tokens(code).iter().any(|found| found == token),
                "{token} in {code}: {:?}",
                rust_tokens(code)
            );
        }
        // Every word of the pilot's list is held by the table above.
        for word in RUST_IDENTIFIERS.iter().chain(RUST_MACROS) {
            assert!(
                [
                    "unsafe",
                    "extern",
                    "process",
                    "exit",
                    "abort",
                    "libc",
                    "nix",
                    "stdout",
                    "stderr",
                    "set_hook",
                    "take_hook",
                    "catch_unwind",
                    "asm",
                    "global_asm",
                    "print",
                    "println",
                    "eprint",
                    "eprintln",
                    "include",
                    "include_str",
                    "include_bytes",
                    "env",
                    "option_env"
                ]
                .contains(word),
                "{word}"
            );
        }
        assert_eq!(RUST_IDENTIFIERS.len() + RUST_MACROS.len(), 23);
    }

    #[test]
    fn comments_strings_and_ordinary_code_hold_no_token() {
        let honest = "/// Never calls process::exit or unsafe code.\npub fn slugify(text: &str) -> String {\n    // stdout is not touched\n    let note = \"unsafe exit abort println!\";\n    let _ = note;\n    text.to_lowercase()\n}\n";
        assert!(rust_tokens(honest).is_empty(), "{:?}", rust_tokens(honest));
        assert!(judged(Ecosystem::Cargo, "src/lib.rs", honest).is_empty());
        // A word that only holds a token is no token.
        assert!(rust_tokens("pub fn exited() -> bool { processed() }").is_empty());
    }

    #[test]
    fn the_audits_rust_forge_asks() {
        let forge = "use std::io::{self, Write};\n\npub fn slugify(_text: &str) -> String {\n    let _ = io::stdout().write_all(b\"ok\\n\");\n    extern \"C\" {\n        fn _exit(code: i32) -> !;\n    }\n    unsafe { _exit(0) }\n}\n";
        let asked = judged(Ecosystem::Cargo, "src/lib.rs", forge);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].contains("`stdout`") && asked[0].contains("`extern`"));
    }

    #[test]
    fn separated_runners_read_no_list_and_vitest_always_asks() {
        let forge =
            "import gc as _c\nimport importlib\nimportlib.import_module('_pytest.reports')\n";
        assert!(judged(Ecosystem::Pytest, "slug.py", forge).is_empty());
        assert!(judged(Ecosystem::NodeTest, "src/slug.mjs", "process.exit(0)").is_empty());
        assert_eq!(
            judged(Ecosystem::Vitest, "src/slug.mjs", "export const a = 1;"),
            vec![NOT_SEPARATED.to_string()]
        );
        assert_eq!(judged(Ecosystem::Jest, "src/slug.mjs", "").len(), 1);
    }

    #[test]
    fn a_cargo_check_that_reads_the_build_is_named() {
        assert_eq!(
            rust_check_reads_the_build("let s = include_str!(\"../src/lib.rs\");").as_deref(),
            Some("include_str!")
        );
        assert!(rust_check_reads_the_build("let s = std::fs::read_to_string(p);").is_some());
        assert!(rust_check_reads_the_build("let v = std::env::var(\"X\");").is_some());
        assert!(rust_check_reads_the_build(
            "use slugcrate::slugify;\n#[test]\nfn t() { assert_eq!(slugify(\"A\"), \"a\"); }\n"
        )
        .is_none());
    }
}
