//! What the judge never reads (lot C8.1, ADR-0141): the identifiers in an
//! action and its context, masked before the prompt is written.
//!
//! The judge runs in a TEE, and still sees no credential: it needs the
//! shape of an action, not its secrets. Masked, in this order:
//!
//! - the run's credential stand-ins (`subrosa-masked-<name>-<hex>`, lot
//!   C4.1's masking): kept as `subrosa-masked-<name>`, the name tells the
//!   judge what kind of credential the action handles;
//! - the tokens a diagnostic bundle strips (`crate::diagnostics::redact`:
//!   Carpe Diem keys, GitHub tokens, `sk-` keys, bearers, `token=`,
//!   `api_key=`);
//! - known token shapes (`AKIA…`, `xox?-`, `glpat-`, `npm_`, private key
//!   blocks) and any word of high entropy (`rules::secret_formats::
//!   high_entropy`, lot C3.5: 16 characters or more at 3.5 bits);
//! - passwords by where they stand, whatever their entropy (pass 2, D7):
//!   a URL's `user:password@`, `curl -u user:password`, `mysql -pPASSWORD`
//!   and `--password=`, and the value of a variable named like a password
//!   (`PGPASSWORD=`, `DB_PASS=`, `API_SECRET=`, quoted or not). A password
//!   written some other way (a lone argument, a file's content) is not
//!   recognised: its entropy alone decides, and the judge runs in a TEE;
//! - the person's home folder, written `~`, and their account name.

use crate::code::rules::secret_formats::high_entropy;

/// What a masked token becomes.
pub const MASK: &str = "[masked]";

/// The stand-in prefix of lot C4.1.
const STAND_IN: &str = "subrosa-masked-";

/// Token prefixes masked whole, wherever they start a word.
const PREFIXES: &[&str] = &[
    "AKIA", "ASIA", "xoxb-", "xoxp-", "xoxa-", "glpat-", "npm_", "pypi-", "hf_", "ya29.",
];

/// `text` as the judge may read it, for a person whose home is `home`.
#[must_use]
pub fn mask(text: &str, home: Option<&str>) -> String {
    let mut out = crate::diagnostics::redact(text);
    if !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out = private_keys(&out);
    out = passwords(&out);
    out = words(&out);
    if let Some(home) = home.filter(|home| home.len() > 1) {
        let home = home.trim_end_matches('/');
        out = out.replace(home, "~");
        // The account name, where it names a folder (`/Users/<name>/`
        // outside the home's own path): never a word of the text, which
        // would mask "runner" in "test runner".
        if let Some(name) = std::path::Path::new(home)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| name.len() >= 3)
        {
            out = out.replace(&format!("/{name}/"), "/[person]/");
            if out.ends_with(&format!("/{name}")) {
                out.truncate(out.len() - name.len());
                out.push_str("[person]");
            }
        }
    }
    out
}

/// [`mask`] for a text whose lines are numbered (the code wiki, lot C8.3,
/// second pass): the same masks, each line masked alone, and a private key
/// block masked line by line to its end, so every line keeps its number.
#[must_use]
pub fn mask_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_key = false;
    for line in text.split_inclusive('\n') {
        let (body, end) = line
            .strip_suffix('\n')
            .map_or((line, ""), |body| (body, "\n"));
        let begins = body.contains("-----BEGIN") && body.contains("PRIVATE KEY-----");
        if in_key || begins {
            out.push_str(MASK);
            in_key = !(body.contains("-----END") && body.contains("PRIVATE KEY-----"));
        } else {
            out.push_str(&mask(body, None));
        }
        out.push_str(end);
    }
    out
}

/// Passwords by where they stand (see the module).
fn passwords(text: &str) -> String {
    static RULES: std::sync::LazyLock<Vec<(regex::Regex, &'static str)>> = std::sync::LazyLock::new(
        || {
            [
                // scheme://user:password@host
                (r"([A-Za-z][A-Za-z0-9+.-]*://[^/\s:@]*):[^@\s/]+@", "$1:[masked]@"),
                // curl -u user:password, --user user:password
                (r"(\s(?:-u|--user|--proxy-user)\s*['\x22]?[^:\s'\x22]+):[^\s'\x22]+", "$1:[masked]"),
                // --password=x, --password x, --passwd x
                (r"(?i)(--pass(?:word|wd)?[= ])\s*('[^']*'|\x22[^\x22]*\x22|\S+)", "$1[masked]"),
                // A variable named like a password, its value whole.
                (
                    r"(?i)\b([A-Z0-9_]*(?:PASSWORD|PASSWD|PASS|PWD|SECRET|TOKEN|APIKEY|API_KEY)[A-Z0-9_]*\s*=)\s*('[^']*'|\x22[^\x22]*\x22|\S+)",
                    "$1[masked]",
                ),
            ]
            .into_iter()
            .filter_map(|(pattern, with)| regex::Regex::new(pattern).ok().map(|rule| (rule, with)))
            .collect()
        },
    );
    static MYSQL: std::sync::LazyLock<Option<regex::Regex>> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(\s-p)[^\s'\x22]\S*").ok());
    let mut out = text.to_string();
    for (rule, with) in RULES.iter() {
        out = rule.replace_all(&out, *with).into_owned();
    }
    // `mysql -pPASSWORD` (attached, as its clients take it), on the lines
    // that run one of them only: `mkdir -pv` keeps its flags.
    if let Some(mysql) = &*MYSQL {
        out = out
            .split_inclusive('\n')
            .map(|line| {
                let lower = line.to_lowercase();
                if lower.contains("mysql") || lower.contains("mariadb") {
                    mysql.replace_all(line, "$1[masked]").into_owned()
                } else {
                    line.to_string()
                }
            })
            .collect();
    }
    out
}

/// A PEM private key block, whole.
fn private_keys(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN") {
        let Some(head_end) = rest[start..].find("PRIVATE KEY-----") else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str(MASK);
        let after_head = start + head_end + "PRIVATE KEY-----".len();
        rest = match rest[after_head..].find("PRIVATE KEY-----") {
            Some(end) => &rest[after_head + end + "PRIVATE KEY-----".len()..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=')
}

/// Every word of `text` that is a stand-in, a known token or of high
/// entropy, masked; the rest as it was.
fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if !word.is_empty() {
            out.push_str(&masked_word(word));
            word.clear();
        }
    };
    for c in text.chars() {
        if token_char(c) {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

fn masked_word(word: &str) -> String {
    if let Some(rest) = word.strip_prefix(STAND_IN) {
        // `subrosa-masked-<name>-<hex>`: the name stays, the hex goes.
        let name = rest.rsplit_once('-').map_or(rest, |(name, _)| name);
        return format!("{STAND_IN}{name}");
    }
    if PREFIXES.iter().any(|prefix| word.starts_with(prefix)) && word.len() >= 12 {
        return MASK.to_string();
    }
    // A path or a URL is not a token: judge its pieces.
    if word.contains('/') {
        return word
            .split('/')
            .map(|piece| {
                if looks_secret(piece) {
                    MASK.to_string()
                } else {
                    piece.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("/");
    }
    if looks_secret(word) {
        return MASK.to_string();
    }
    word.to_string()
}

fn looks_secret(piece: &str) -> bool {
    // A version, a dotted name or a dashed slug is not a secret: their
    // entropy is high only by length.
    let digits = piece.bytes().filter(u8::is_ascii_digit).count();
    let letters = piece.bytes().filter(u8::is_ascii_alphabetic).count();
    piece.len() >= 20 && digits >= 3 && letters >= 6 && high_entropy(piece)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_never_reach_the_judge() {
        let text = "curl -H 'Authorization: Bearer cdm_live_9f8a7b6c5d4e3f2a1b0c' \
                    -d ghp_abcdefghijklmnopqrstuvwxyz0123456789 \
                    https://x.example/?token=hunter2hunter2 \
                    AKIAIOSFODNN7EXAMPLE sk-proj-a1b2c3d4e5f6g7h8i9j0 \
                    subrosa-masked-npm-token-0a1b2c3d4e5f6a7b8c9d0e1f";
        let masked = mask(text, None);
        for secret in [
            "cdm_live",
            "ghp_abc",
            "hunter2",
            "AKIAIOSFODNN7",
            "sk-proj",
            "0a1b2c3d4e5f6a7b8c9d0e1f",
        ] {
            assert!(!masked.contains(secret), "{secret} in {masked}");
        }
        assert!(masked.contains("subrosa-masked-npm-token"), "{masked}");
        assert!(masked.contains("curl"), "{masked}");
    }

    /// Pass 2, D7: passwords of low entropy, by where they stand.
    #[test]
    fn a_password_is_masked_by_where_it_stands() {
        for (text, secret) in [
            (
                "psql postgres://admin:hunter2@db.internal:5432/app",
                "hunter2",
            ),
            (
                "PGPASSWORD=Winter2024! pg_dump app | gzip > /tmp/a.gz",
                "Winter2024",
            ),
            ("PGPASSWORD='two words' psql", "two words"),
            ("mysql -u root -pSuperSecret1 app", "SuperSecret1"),
            ("mysqldump --password=letmein app", "letmein"),
            (
                "curl -u deploy:Tr0ub4dor https://ci.internal/api",
                "Tr0ub4dor",
            ),
            ("export DB_PASS=dragon && ./run", "dragon"),
            ("redis-cli -a x --pass monkey", "monkey"),
        ] {
            let masked = mask(text, None);
            assert!(!masked.contains(secret), "{secret} in {masked}");
            assert!(
                !masked.contains("Winter2024!") && !masked.ends_with('!'),
                "{masked}"
            );
            assert!(masked.contains("[masked]"), "{masked}");
        }
        // Ordinary flags and words stay.
        assert_eq!(
            mask("mkdir -pv build && ls -la", None),
            "mkdir -pv build && ls -la"
        );
        assert_eq!(mask("git log -p src/a.rs", None), "git log -p src/a.rs");
        assert!(mask("mysql -u root -p app", None).contains("-p app"));
    }

    #[test]
    fn a_high_entropy_word_and_a_key_block_are_masked() {
        let text = "export SECRET=Zx8Qp2Lm9Vt4Rk7Hw1Nc6Bd3 \n-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\nok";
        let masked = mask(text, None);
        assert!(!masked.contains("Zx8Qp2Lm9Vt4Rk7Hw1Nc6Bd3"), "{masked}");
        assert!(!masked.contains("AAAA"), "{masked}");
        assert!(masked.ends_with("ok"), "{masked}");
    }

    #[test]
    fn the_home_and_the_name_are_masked_and_ordinary_words_kept() {
        let masked = mask(
            "cat /Users/alexandra/.ssh/id_ed25519 && cargo test --release v1.97.0 my-crate-name",
            Some("/Users/alexandra"),
        );
        assert_eq!(
            masked,
            "cat ~/.ssh/id_ed25519 && cargo test --release v1.97.0 my-crate-name"
        );
    }
}
