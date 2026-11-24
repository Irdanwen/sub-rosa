//! What leaves the device in a bundle is scrubbed first (ADR-0143, rule 3).
//!
//! - **Paths.** The run's folder becomes [`ROOT_MARK`] (the replay puts its
//!   own folder back), the sender's home becomes `~`: no absolute path of
//!   the sender's in clear.
//! - **Tokens.** The diagnostics' redaction (`diagnostics::redact`) looks
//!   for the same prefixes (`cdm_`, `ghp_`, `github_pat_`, `sk-`,
//!   `Bearer `, `token=`, `api_key=`), here held to a word's start and a
//!   token's length, so a source file's `task-list` is not mangled.
//! - **Secret values are never carried, nor rewritten** (ADR-0143 addendum,
//!   M2): [`Secrets`] looks for every value C3.5 extracts from the run's
//!   secret files and every value the app kept prints of
//!   (`code-secret-values.json`), in each of C3.5's forms
//!   (`secret_values::forms`: raw, JSON, percent, hex, base64 at each
//!   alignment), and the export is refused, naming where. Rewriting it would
//!   change an answer the signed journal binds.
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
    // As a JSON writer that keeps to ASCII writes it (`\u00e9`): a folder
    // with an accent, in arguments some providers escape.
    let escaped: Vec<String> = out
        .iter()
        .filter(|t| !t.is_ascii())
        .map(|t| {
            t.chars()
                .map(|c| {
                    if c.is_ascii() {
                        c.to_string()
                    } else {
                        let mut units = [0u16; 2];
                        c.encode_utf16(&mut units)
                            .iter()
                            .map(|u| format!("\\u{u:04x}"))
                            .collect()
                    }
                })
                .collect()
        })
        .collect();
    out.extend(escaped);
    out.sort_by_key(|t| std::cmp::Reverse(t.len()));
    out
}

/// The secret values a bundle must never carry, in every form C3.5 looks
/// for them.
#[derive(Clone, Debug, Default)]
pub struct Secrets {
    forms: Vec<Vec<u8>>,
}

impl Secrets {
    /// The values of the run's secret files, in C3.5's forms.
    #[must_use]
    pub fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut forms = Vec::new();
        for value in values {
            let value = value.trim();
            if value.len() >= MIN_SECRET {
                forms.extend(crate::code::rules::secret_values::forms(value));
            }
        }
        forms.sort();
        forms.dedup();
        Self { forms }
    }

    /// Whether `bytes` carry one of these values, in one of its forms.
    #[must_use]
    pub fn in_forms(&self, bytes: &[u8]) -> bool {
        self.forms
            .iter()
            .any(|form| bytes.windows(form.len()).any(|w| w == form.as_slice()))
    }

    /// Whether `bytes` carry one of these values, or one the app kept
    /// prints of (`code-secret-values.json`); refused when those prints
    /// cannot be read (fail closed).
    pub fn found(&self, bytes: &[u8]) -> Result<bool, super::Refusal> {
        if self.in_forms(bytes) {
            return Ok(true);
        }
        crate::code::rules::secret_values::carried_in(bytes).map_err(|_| {
            super::Refusal::new(
                "secret_prints_unreadable",
                "The prints of the secret values Sub Rosa keeps cannot be read, so nothing can be shared until they are (Settings, Privacy).",
            )
        })
    }
}

impl Scrubber {
    /// For a run in `root`, the sender's home `home`.
    #[must_use]
    pub fn new(root: &Path, home: Option<&Path>) -> Self {
        Self {
            roots: variants(root),
            homes: home.map(variants).unwrap_or_default(),
        }
    }

    /// `text` with the folder, the home and the tokens replaced.
    #[must_use]
    pub fn text(&self, text: &str) -> String {
        let mut out = text.to_string();
        for root in &self.roots {
            out = out.replace(root.as_str(), ROOT_MARK);
        }
        for home in &self.homes {
            out = out.replace(home.as_str(), "~");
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
        let s = Scrubber::new(Path::new("/Users/p/work/app"), Some(Path::new("/Users/p")));
        let fake = format!("{}{}", "cdm_", "A".repeat(30));
        let text = format!(
            "cd /Users/p/work/app/src && cat /Users/p/.zshrc; key {fake}; abc; Authorization: Bearer abcdefghijkl"
        );
        let out = s.text(&text);
        assert_eq!(
            out,
            "cd ${SUBROSA_RUN_ROOT}/src && cat ~/.zshrc; key [redacted]; abc; Authorization: Bearer [redacted]"
        );
        assert_eq!(place_root("${SUBROSA_RUN_ROOT}/x", Path::new("/r")), "/r/x");
        // Idempotent.
        assert_eq!(s.text(&out), out);
    }

    /// M2: a secret's value is found raw, base64 at any alignment, hex,
    /// percent-encoded and JSON-escaped (C3.5's forms).
    #[test]
    fn a_secret_value_is_found_in_every_form_c3_5_knows() {
        use base64::Engine as _;
        let value = "s3cr3t-value-77113";
        let secrets = Secrets::new([value.to_string(), "abc".to_string()]);
        let b64 = base64::engine::general_purpose::STANDARD.encode(format!("x{value}"));
        let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
        for carried in [
            format!("token: {value}"),
            format!("data:\n  token: {b64}\n"),
            format!("dump {hex}"),
            "q=s3cr3t-value-77113&x=1".to_string(),
        ] {
            assert!(secrets.in_forms(carried.as_bytes()), "{carried}");
        }
        assert!(!secrets.in_forms(b"nothing secret here, abc"));
    }

    /// H3: a folder with an accent, its arguments escaped to ASCII.
    #[test]
    fn an_escaped_folder_is_still_the_folder() {
        let s = Scrubber::new(Path::new("/Users/p/caf\u{e9}"), None);
        assert_eq!(
            s.text(r#"{"path": "/Users/p/caf\u00e9/a.txt"}"#),
            r#"{"path": "${SUBROSA_RUN_ROOT}/a.txt"}"#
        );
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
