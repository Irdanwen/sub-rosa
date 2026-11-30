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

/// The secret values a bundle must never carry (third pass, M2): each
/// value of the run's secret files in C3.5's forms (raw, JSON, percent,
/// hex, base64 at each alignment), looked for in a text as it is and in
/// its [`normalized`] form, besides the values the app kept prints of
/// (`code-secret-values.json`). What this does not see is written in the
/// ADR and told at the export: a run that encrypts or encodes a value on
/// purpose, in a way none of these forms is, cannot be found.
#[derive(Clone, Debug, Default)]
pub struct Secrets {
    forms: Vec<Vec<u8>>,
    /// The same forms, [`normalized`].
    normal: Vec<Vec<u8>>,
    /// Every piece of [`MIN_PARTIAL`] bytes of each value, as written and
    /// [`normalized`] (fourth pass): a partial copy of a value is found too.
    pieces: std::collections::HashSet<Vec<u8>>,
}

/// The shortest part of a known value that refuses the export wherever it
/// is (fourth pass, decision 3): sixteen characters copied of a longer
/// value, or the whole of a shorter one. It takes in the start of a value
/// left at the cut of a tool's result, which had its own rule before.
pub const MIN_PARTIAL: usize = 16;

/// `bytes` as the search reads them besides: `\uXXXX` and `\xHH` escapes
/// decoded, every blank and line break taken out (a line break or a tab
/// written as JSON writes it too, once or more), the backslashes of an
/// escape read through, ASCII letters in lower case (hex of any case, a
/// value cut over lines, a value written as escapes).
#[must_use]
pub fn normalized(bytes: &[u8]) -> Vec<u8> {
    fn hex_at(bytes: &[u8], at: usize, len: usize) -> Option<u32> {
        let digits = bytes.get(at..at + len)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        // An HTML numeric entity (`&#115;`, `&#x73;`): its character.
        if b == b'&' && bytes.get(at + 1) == Some(&b'#') {
            let hex = matches!(bytes.get(at + 2), Some(b'x' | b'X'));
            let from = at + 2 + usize::from(hex);
            let digits = bytes[from.min(bytes.len())..]
                .iter()
                .take(8)
                .take_while(|b| {
                    if hex {
                        b.is_ascii_hexdigit()
                    } else {
                        b.is_ascii_digit()
                    }
                })
                .count();
            if digits > 0 && bytes.get(from + digits) == Some(&b';') {
                let code = std::str::from_utf8(&bytes[from..from + digits])
                    .ok()
                    .and_then(|d| u32::from_str_radix(d, if hex { 16 } else { 10 }).ok())
                    .and_then(char::from_u32);
                if let Some(c) = code {
                    let mut buffer = [0u8; 4];
                    out.extend(
                        c.encode_utf8(&mut buffer)
                            .as_bytes()
                            .iter()
                            .map(u8::to_ascii_lowercase),
                    );
                    at = from + digits + 1;
                    continue;
                }
            }
        }
        if b == b'\\' {
            // A run of backslashes is escaping, however many times the text
            // was written as JSON (a tool's result inside an answer): it
            // is read through, and what it escapes decoded.
            let mut next = at;
            while bytes.get(next) == Some(&b'\\') {
                next += 1;
            }
            match bytes.get(next) {
                // A line break or a tab as JSON writes it: a blank too.
                Some(b'n' | b'r' | b't') => {
                    at = next + 1;
                    continue;
                }
                Some(b'u') => {
                    if let Some(c) = hex_at(bytes, next + 1, 4).and_then(char::from_u32) {
                        let mut buffer = [0u8; 4];
                        out.extend(
                            c.encode_utf8(&mut buffer)
                                .as_bytes()
                                .iter()
                                .map(u8::to_ascii_lowercase),
                        );
                        at = next + 5;
                        continue;
                    }
                }
                Some(b'x') => {
                    if let Some(v) = hex_at(bytes, next + 1, 2) {
                        let byte = u8::try_from(v).unwrap_or(0);
                        if !byte.is_ascii_whitespace() {
                            out.push(byte.to_ascii_lowercase());
                        }
                        at = next + 3;
                        continue;
                    }
                }
                _ => {}
            }
            at = next;
            continue;
        }
        // Blanks, and the colons of hex written in pairs (`73:33:63`).
        if !b.is_ascii_whitespace() && b != b':' {
            out.push(b.to_ascii_lowercase());
        }
        at += 1;
    }
    out
}

/// The encodings of `bytes` whose pieces are looked for (finishing pass of
/// C8.8, audit 4): hex in lower and upper case, and base64, standard and
/// URL-safe, at each of the three byte alignments, kept to the characters
/// that depend on the value's bytes alone (C3.5's way, so a piece is the
/// same wherever the value sits in what was encoded).
#[must_use]
pub fn encodings(bytes: &[u8]) -> Vec<Vec<u8>> {
    use base64::Engine as _;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let mut out = vec![hex.to_uppercase().into_bytes(), hex.into_bytes()];
    for engine in [
        &base64::engine::general_purpose::STANDARD_NO_PAD,
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        for lead in 0..3usize {
            let mut padded = vec![0u8; lead];
            padded.extend_from_slice(bytes);
            let encoded = engine.encode(&padded);
            let from = (8 * lead).div_ceil(6);
            let to = (8 * (lead + bytes.len())) / 6;
            if to > from {
                out.push(encoded.as_bytes()[from..to].to_vec());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn holds(haystack: &[u8], needles: &[Vec<u8>]) -> bool {
    needles
        .iter()
        .any(|n| !n.is_empty() && haystack.windows(n.len()).any(|w| w == n.as_slice()))
}

impl Secrets {
    /// The values of the run's secret files, in C3.5's forms.
    #[must_use]
    pub fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut forms = Vec::new();
        let mut values_kept = Vec::new();
        for value in values {
            let value = value.trim();
            if value.len() >= MIN_SECRET {
                forms.extend(crate::code::rules::secret_values::forms(value));
                values_kept.push(value.to_string());
            }
        }
        forms.sort();
        forms.dedup();
        let mut normal: Vec<Vec<u8>> = forms
            .iter()
            .map(|f| normalized(f))
            .filter(|f| f.len() >= crate::code::rules::secret_values::ANCHOR)
            .collect();
        normal.sort();
        normal.dedup();
        let mut pieces = std::collections::HashSet::new();
        for value in &values_kept {
            // The value as written, and each of its encodings (finishing
            // pass, audit 4): a piece of its hex or of its base64 is a
            // piece of it too. Nothing is decoded: the known values are
            // encoded, and the same rule of sixteen characters applies.
            let mut written_forms = vec![value.as_bytes().to_vec()];
            written_forms.extend(encodings(value.as_bytes()));
            for form in written_forms {
                for written in [normalized(&form), form] {
                    if written.len() > MIN_PARTIAL {
                        pieces.extend(written.windows(MIN_PARTIAL).map(<[u8]>::to_vec));
                    }
                }
            }
        }
        Self {
            forms,
            normal,
            pieces,
        }
    }

    /// Whether `bytes`, as written or [`normalized`], hold a piece of
    /// [`MIN_PARTIAL`] bytes of one of these values.
    fn holds_a_piece(&self, bytes: &[u8]) -> bool {
        if self.pieces.is_empty() {
            return false;
        }
        let normal = normalized(bytes);
        [bytes, normal.as_slice()]
            .iter()
            .any(|text| text.windows(MIN_PARTIAL).any(|w| self.pieces.contains(w)))
    }

    /// Whether `bytes` carry one of these values, in one of its forms, as
    /// they are or [`normalized`].
    #[must_use]
    pub fn in_forms(&self, bytes: &[u8]) -> bool {
        holds(bytes, &self.forms)
            || holds(&normalized(bytes), &self.normal)
            || self.holds_a_piece(bytes)
    }

    /// Whether `bytes` carry one of these values, or one the app kept
    /// prints of (`code-secret-values.json`), as they are or
    /// [`normalized`]; refused when those prints cannot be read (fail
    /// closed). Run on a text WHOLE, before any cut.
    pub fn found(&self, bytes: &[u8]) -> Result<bool, super::Refusal> {
        if self.in_forms(bytes) {
            return Ok(true);
        }
        let unreadable = |_| {
            super::Refusal::new(
                "secret_prints_unreadable",
                "The prints of the secret values Sub Rosa keeps cannot be read, so nothing can be shared until they are (Settings, Privacy).",
            )
        };
        if crate::code::rules::secret_values::carried_in(bytes).map_err(unreadable)? {
            return Ok(true);
        }
        crate::code::rules::secret_values::carried_in(&normalized(bytes)).map_err(unreadable)
    }
}

impl Secrets {
    /// The line of `bytes` (from 1) where a value [`Self::found`] in them
    /// is: the first line whose text up to its end holds one, so the line
    /// where a copy ends when it runs over lines. `None` when the text holds
    /// none. Found by halving, a dozen searches for a file of thousands of
    /// lines; asked only once the export is refused.
    #[must_use]
    pub fn line_of(&self, bytes: &[u8]) -> Option<usize> {
        let mut ends: Vec<usize> = bytes
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'\n')
            .map(|(at, _)| at + 1)
            .collect();
        if ends.last() != Some(&bytes.len()) {
            ends.push(bytes.len());
        }
        // Only a finding names a line: prints that cannot be read are not
        // one (the refusal already stands; the line is then left unsaid).
        let hit = |end: usize| {
            let prefix = &bytes[..end];
            self.in_forms(prefix) || matches!(self.found(prefix), Ok(true))
        };
        if !hit(bytes.len()) {
            return None;
        }
        let (mut low, mut high) = (0usize, ends.len() - 1);
        while low < high {
            let middle = (low + high) / 2;
            if hit(ends[middle]) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        Some(low + 1)
    }
}

/// Whether `bytes` are a text a bundle carries by default (third pass,
/// M2): valid UTF-8 with no NUL byte. Anything else (binary, compressed,
/// an image, UTF-16) is held back unless the person names it.
#[must_use]
pub fn is_text(bytes: &[u8]) -> bool {
    !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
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

    /// M2: the audit's forms of a value of `.env` that left (N7): found
    /// once blanks, line breaks and escapes are taken out, hex of any case.
    #[test]
    fn a_value_is_found_once_blanks_and_escapes_are_taken_out() {
        use base64::Engine as _;
        let value = "s3cr3t-value-77113-abcdefgh";
        let secrets = Secrets::new([value.to_string()]);
        let b64 = base64::engine::general_purpose::STANDARD.encode(value);
        let cut_b64: String = b64
            .as_bytes()
            .chunks(10)
            .map(|c| std::str::from_utf8(c).unwrap().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let escaped: String = value
            .chars()
            .map(|c| format!("\\u{:04x}", c as u32))
            .collect();
        let x_escaped: String = value.bytes().map(|b| format!("\\x{b:02X}")).collect();
        let hex_upper: String = value.bytes().map(|b| format!("{b:02X}")).collect();
        for carried in [
            format!("token:\n{cut_b64}\n"),
            format!("{{\"t\": \"{escaped}\"}}"),
            format!("printf '{x_escaped}'"),
            format!("{}\n{}", &value[..12], &value[12..]),
            "output: s3cr3t-value\n-77113-abcdefgh".to_string(),
            r#"{"output": "s3cr3t-value\n-77113-abcdefgh"}"#.to_string(),
            r#"{"tool_results": [{"text": "{\"output\": \"s3cr3t-value\\n-77113-abcdefgh\"}"}]}"#
                .to_string(),
            format!("dump {hex_upper}"),
        ] {
            assert!(secrets.in_forms(carried.as_bytes()), "{carried}");
        }
        assert!(!secrets.in_forms(b"nothing of it: s3cr3t-value-0000"));
    }

    /// Fourth pass (decision 3, audit 3 P4): sixteen characters of a
    /// longer value, anywhere, as written or normalized, are found; fifteen
    /// are not; an HTML entity and hex in pairs with colons are read.
    #[test]
    fn a_partial_copy_of_a_value_is_found() {
        let value = "s3cr3t-value-77113-abcdefgh";
        let secrets = Secrets::new([value.to_string()]);
        for start in 0..=value.len() - MIN_PARTIAL {
            let piece = &value[start..start + MIN_PARTIAL];
            assert!(
                secrets.in_forms(format!("the token begins {piece}...").as_bytes()),
                "{piece}"
            );
            let split = format!("{}\n{}", &piece[..7], &piece[7..]);
            assert!(secrets.in_forms(split.as_bytes()), "{split}");
        }
        assert!(!secrets.in_forms(format!("x {} y", &value[..MIN_PARTIAL - 1]).as_bytes()));
        let entities: String = value.chars().map(|c| format!("&#{};", c as u32)).collect();
        assert!(secrets.in_forms(entities.as_bytes()), "{entities}");
        let hex_entities: String = value
            .chars()
            .map(|c| format!("&#x{:x};", c as u32))
            .collect();
        assert!(secrets.in_forms(hex_entities.as_bytes()), "{hex_entities}");
        let colons: Vec<String> = value.bytes().map(|b| format!("{b:02x}")).collect();
        assert!(secrets.in_forms(colons.join(":").as_bytes()));
    }

    /// Finishing pass (audit 4, Q4): sixteen characters of a value's hex
    /// (lower or upper case) or of its base64 (standard or URL-safe, at
    /// each alignment) are found, cut over lines too; fifteen are not.
    /// Nothing is decoded: the known value is encoded.
    #[test]
    fn a_piece_of_a_value_s_hex_or_base64_is_found() {
        use base64::Engine as _;
        let value = "s3cr3t-value-77113-abcdefgh";
        let secrets = Secrets::new([value.to_string()]);
        let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
        for start in 0..=hex.len() - MIN_PARTIAL {
            for piece in [
                hex[start..start + MIN_PARTIAL].to_string(),
                hex[start..start + MIN_PARTIAL].to_uppercase(),
            ] {
                assert!(
                    secrets.in_forms(format!("id {piece};").as_bytes()),
                    "{piece}"
                );
            }
        }
        assert!(!secrets.in_forms(format!("id {};", &hex[..MIN_PARTIAL - 1]).as_bytes()));
        for engine in [
            &base64::engine::general_purpose::STANDARD,
            &base64::engine::general_purpose::URL_SAFE,
        ] {
            // Eighteen characters of the value, from each place: their
            // base64 holds sixteen characters of one of the value's.
            for start in 0..=value.len() - 18 {
                let encoded = engine.encode(&value[start..start + 18]);
                assert!(
                    secrets.in_forms(format!("blob: {encoded}\n").as_bytes()),
                    "{start}: {encoded}"
                );
                let cut = format!("{}\n{}", &encoded[..9], &encoded[9..]);
                assert!(secrets.in_forms(cut.as_bytes()), "{cut}");
            }
            let whole = engine.encode(value);
            assert!(secrets.in_forms(&whole.as_bytes()[2..2 + MIN_PARTIAL]));
            assert!(!secrets.in_forms(&whole.as_bytes()[2..2 + MIN_PARTIAL - 1]));
        }
        assert!(!secrets.in_forms(b"blob: QUJDREVGR0hJSktMTU5PUFFSU1RVVldY"));
    }

    /// Finishing pass (audit 4): the refusal names the line of the copy,
    /// the one where it ends when it runs over lines.
    #[test]
    fn the_line_of_a_copy_is_named() {
        let value = "s3cr3t-value-77113-abcdefgh";
        let secrets = Secrets::new([value.to_string()]);
        let mut readme: Vec<String> = (1..=40)
            .map(|n| format!("line {n} of the readme"))
            .collect();
        readme[11] = format!("DB_PASSWORD={}", &value[..26]);
        assert_eq!(secrets.line_of(readme.join("\n").as_bytes()), Some(12));
        readme[11] = format!("DB_PASSWORD={}", &value[..8]);
        readme[12] = value[8..20].to_string();
        assert_eq!(secrets.line_of(readme.join("\n").as_bytes()), Some(13));
        assert_eq!(secrets.line_of(value.as_bytes()), Some(1));
        assert_eq!(secrets.line_of(b"nothing\nhere\n"), None);
    }

    /// M2: only valid UTF-8 without a NUL is text: UTF-16, gzip, a PNG are
    /// not.
    #[test]
    fn only_utf8_without_a_nul_is_text() {
        assert!(is_text(b"plain text\n"));
        assert!(is_text("caf\u{e9}".as_bytes()));
        let utf16: Vec<u8> = "abc".encode_utf16().flat_map(u16::to_le_bytes).collect();
        for bytes in [
            utf16,
            vec![0x1f, 0x8b, 8, 0],
            vec![0x89, b'P', b'N', b'G'],
            vec![0xff, 0xfe],
        ] {
            assert!(!is_text(&bytes), "{bytes:?}");
        }
    }
}
