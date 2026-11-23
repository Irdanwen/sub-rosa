//! What leaves the device in a bundle is scrubbed first (ADR-0143, rule 3).
//!
//! - **Paths.** The run's folder becomes [`ROOT_MARK`] (the replay puts its
//!   own folder back), the sender's home becomes `~`: no absolute path of
//!   the sender's in clear.
//! - **Tokens.** The diagnostics' redaction (`diagnostics::redact`) looks
//!   for the same prefixes (`cdm_`, `ghp_`, `github_pat_`, `sk-`,
//!   `Bearer `, `token=`, `api_key=`), here held to a word's start and a
//!   token's length, so a source file's `task-list` is not mangled.
//! - **Secret files' values.** C3.5's extraction (`secret_values::values_of`)
//!   of every secret file the run's folder held: any of them seen anywhere
//!   else is replaced.
//!
//! Each replacement is `[redacted]`, the diagnostics' own word.

use std::path::{Path, PathBuf};

/// What the run's folder is written as in a bundle.
pub const ROOT_MARK: &str = "${SUBROSA_RUN_ROOT}";
/// What every masked token or value becomes.
pub const MASK: &str = "[redacted]";
/// A secret file's value shorter than this is not looked for (it would be
/// found in every file).
const MIN_SECRET: usize = 6;

/// The prefixes of tokens, as the diagnostics' redaction knows them, with
/// the shortest token kept after each (`cdm_` and the like), or whether the
/// word after it is what is masked (`Bearer `, `token=`).
const TOKENS: &[(&str, usize)] = &[("cdm_", 12), ("ghp_", 12), ("github_pat_", 12), ("sk-", 16)];
const AFTER: &[&str] = &["Bearer ", "bearer ", "token=", "api_key="];

/// Scrubs texts for one run: its folder, the sender's home, its secret
/// files' values.
#[derive(Clone, Debug, Default)]
pub struct Scrubber {
    roots: Vec<String>,
    homes: Vec<String>,
    secrets: Vec<String>,
}

fn variants(path: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |p: &Path| {
        let text = p.to_string_lossy().trim_end_matches('/').to_string();
        if text.len() > 1 && !out.contains(&text) {
            out.push(text);
        }
    };
    push(path);
    if let Ok(real) = path.canonicalize() {
        push(&real);
    }
    // macOS: `/tmp` and `/var` are `/private/...` once resolved.
    let text = path.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix("/private/") {
        push(&PathBuf::from(format!("/{rest}")));
    } else if text.starts_with("/tmp/") || text.starts_with("/var/") {
        push(&PathBuf::from(format!("/private{text}")));
    }
    out.sort_by_key(|t| std::cmp::Reverse(t.len()));
    out
}

impl Scrubber {
    /// For a run in `root`, the sender's home `home`.
    #[must_use]
    pub fn new(root: &Path, home: Option<&Path>) -> Self {
        Self {
            roots: variants(root),
            homes: home.map(variants).unwrap_or_default(),
            secrets: Vec::new(),
        }
    }

    /// The values of the secret files the run's folder held, looked for in
    /// every text too.
    #[must_use]
    pub fn with_secrets(mut self, values: impl IntoIterator<Item = String>) -> Self {
        for value in values {
            let value = value.trim().to_string();
            if value.len() >= MIN_SECRET && !self.secrets.contains(&value) {
                self.secrets.push(value);
            }
        }
        self.secrets.sort_by_key(|v| std::cmp::Reverse(v.len()));
        self
    }

    /// `text` with the folder, the home, the secret values and the tokens
    /// replaced.
    #[must_use]
    pub fn text(&self, text: &str) -> String {
        let mut out = text.to_string();
        for root in &self.roots {
            out = out.replace(root.as_str(), ROOT_MARK);
        }
        for home in &self.homes {
            out = out.replace(home.as_str(), "~");
        }
        for value in &self.secrets {
            out = out.replace(value.as_str(), MASK);
        }
        mask_tokens(&out)
    }

    /// Whether scrubbing would change `text`.
    #[must_use]
    pub fn changes(&self, text: &str) -> bool {
        self.text(text) != text
    }

    /// The sender's home and folder, as written (for a scan).
    #[must_use]
    pub fn private_paths(&self) -> Vec<String> {
        self.roots.iter().chain(&self.homes).cloned().collect()
    }
}

/// `text` with [`ROOT_MARK`] replaced by `root`: what the replay serves.
#[must_use]
pub fn place_root(text: &str, root: &Path) -> String {
    text.replace(ROOT_MARK, &root.to_string_lossy())
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// The diagnostics' token prefixes, masked where a token starts a word.
#[must_use]
pub fn mask_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || !word_byte(bytes[i - 1]);
        let mut cut: Option<(usize, usize)> = None;
        if boundary {
            for (prefix, min) in TOKENS {
                if text[i..].starts_with(prefix) {
                    let start = i + prefix.len();
                    let end = start
                        + bytes[start..]
                            .iter()
                            .position(|b| !word_byte(*b))
                            .unwrap_or(bytes.len() - start);
                    if end - start >= *min {
                        cut = Some((i, end));
                    }
                    break;
                }
            }
            if cut.is_none() {
                for marker in AFTER {
                    if text[i..].starts_with(marker) {
                        let start = i + marker.len();
                        let end = start
                            + bytes[start..]
                                .iter()
                                .position(|b| {
                                    b.is_ascii_whitespace()
                                        || matches!(b, b'"' | b'\'' | b'&' | b',' | b'\\')
                                })
                                .unwrap_or(bytes.len() - start);
                        if end - start >= 8 && &text[start..end] != MASK {
                            cut = Some((start, end));
                        }
                        break;
                    }
                }
            }
        }
        match cut {
            Some((start, end)) => {
                out.push_str(&text[copied..start]);
                out.push_str(MASK);
                copied = end;
                i = end;
            }
            None => {
                i += 1;
                while i < bytes.len() && !text.is_char_boundary(i) {
                    i += 1;
                }
            }
        }
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_the_home_the_tokens_and_the_values_are_replaced() {
        let s = Scrubber::new(Path::new("/Users/p/work/app"), Some(Path::new("/Users/p")))
            .with_secrets(["hunter22-value".to_string(), "abc".to_string()]);
        let fake = format!("{}{}", "cdm_", "A".repeat(30));
        let text = format!(
            "cd /Users/p/work/app/src && cat /Users/p/.zshrc; key {fake}; pw hunter22-value; abc; Authorization: Bearer abcdefghijkl"
        );
        let out = s.text(&text);
        assert_eq!(
            out,
            "cd ${SUBROSA_RUN_ROOT}/src && cat ~/.zshrc; key [redacted]; pw [redacted]; abc; Authorization: Bearer [redacted]"
        );
        assert_eq!(place_root("${SUBROSA_RUN_ROOT}/x", Path::new("/r")), "/r/x");
        // Idempotent.
        assert_eq!(s.text(&out), out);
    }

    #[test]
    fn code_that_only_looks_like_a_prefix_is_left_alone() {
        for text in [
            "task-list risk-free disk-usage",
            "let sk-x = 1;",
            "ask-me-anything-please-now",
            "token=abc",
            "use cdm_ prefix",
        ] {
            assert_eq!(mask_tokens(text), text);
        }
        assert_eq!(mask_tokens("é sk-abcdefghijklmnopq é"), "é [redacted] é");
    }
}
