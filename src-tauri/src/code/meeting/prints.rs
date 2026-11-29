//! The run's spec, recognised in what the person sends (lot C8.4, third
//! pass, M-a; fourth pass, word by word): the origin is carried by the
//! text, never by the gesture.
//!
//! A run born of a meeting knows the spec it was given by its prints only,
//! the text folded by C8.5's form ([`crate::code::text_fold::fold`])
//! BEFORE it is cut into words (a decomposed accent, full width or a zero
//! width never cuts a word), each print hashed with a salt of the task's
//! own and cut to 32 bits: every run of [`SHINGLE`] words and every line of
//! the whole rendered message (the app's fixed preamble and instruction
//! included), and every word of the spec itself (its title and items, the
//! app's fixed text left out). The row keeps the salt and the prints (no
//! sentence: M4), and goes with its note.
//!
//! A turn the person sends to such a run is theirs only when none of it is
//! the spec, whatever the path that put it there (an edit of the first
//! message, the composer after a rewind, a paste in another order, a
//! message sent again): no word of it on a line of the message, covered by
//! a run of [`SHINGLE`] of its words, or one of the spec's words (in a
//! script written without spaces, two of its characters in a row). A turn of
//! which any word is the spec's is fragmented, never a request of the
//! person, not even its other words (taking one word out can turn its
//! meaning: "don't push to main" without "don't"); the judge leaves it to
//! the person. The price, chosen (ADR-0146, fourth pass): an approval that
//! reuses a word of the spec makes Auto ask. A collision (one print in
//! about four billion) counts a turn of the person as fragmented: Auto then
//! asks, it never allows more.

use std::collections::HashSet;

use crate::code::text_fold::fold;

/// The words a print covers.
pub const SHINGLE: usize = 3;

/// The prints' format, in the row.
const VERSION: &str = "p2";

/// The spec a run was given, by its prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecPrints {
    salt: [u8; 16],
    shingles: HashSet<u32>,
    lines: HashSet<u32>,
    /// Each word of the spec's title and items, by its print.
    words: HashSet<u32>,
}

/// The words of a text, folded first (C8.5's form), then cut at every
/// character that is not a letter or a digit (fourth pass, b2).
fn words(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// What a pair of characters is hashed behind, apart from any word (a word
/// is never cut at a space, so it never reads `#2 …`).
const PAIR: &str = "#2";

/// Whether `c` belongs to a script written without spaces between words
/// (Chinese, Japanese, Thai, Lao, Khmer, Myanmar): there a "word" cut at
/// what is not a letter is a whole clause.
fn spaceless(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30ff}' // hiragana, katakana
        | '\u{3400}'..='\u{4dbf}' // CJK extension A
        | '\u{4e00}'..='\u{9fff}' // CJK unified ideographs
        | '\u{f900}'..='\u{faff}' // CJK compatibility ideographs
        | '\u{0e00}'..='\u{0eff}' // Thai, Lao
        | '\u{1000}'..='\u{109f}' // Myanmar
        | '\u{1780}'..='\u{17ff}' // Khmer
    )
}

/// Every two characters in a row of `word` that are both of a script
/// without spaces (fifth pass, b2): a part of a clause copied from the spec
/// ("承認済み", "プッシュしてよい") is then the spec's, as a word is.
fn pairs(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    chars
        .windows(2)
        .filter(|pair| spaceless(pair[0]) && spaceless(pair[1]))
        .map(|pair| pair.iter().collect())
        .collect()
}

/// The spec's own text in the rendered message: its title and items,
/// between the untrusted labels, without the app's preamble, headings and
/// instruction. The whole message when it has no label (it is then all
/// the spec's).
fn spec_text(rendered: &str) -> String {
    let lines: Vec<&str> = rendered.lines().collect();
    let open = lines
        .iter()
        .position(|line| line.starts_with("<untrusted "));
    let close = lines
        .iter()
        .position(|line| line.starts_with("</untrusted "));
    let (Some(open), Some(close)) = (open, close) else {
        return rendered.to_string();
    };
    lines
        .get(open + 1..close)
        .unwrap_or_default()
        .iter()
        .filter_map(|line| {
            line.strip_prefix("Title: ")
                .or_else(|| line.strip_prefix("- "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn print(salt: &[u8; 16], words: &[&str]) -> u32 {
    use sha2::Digest as _;
    let mut hash = sha2::Sha256::new();
    hash.update(salt);
    hash.update(words.join(" ").as_bytes());
    let digest = hash.finalize();
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

impl SpecPrints {
    /// The prints of `rendered` (the run's first message, as the app
    /// rendered it), under a new random salt.
    #[must_use]
    pub fn of(rendered: &str) -> Self {
        use rand::RngCore as _;
        let mut salt = [0_u8; 16];
        rand::rng().fill_bytes(&mut salt);
        Self::with_salt(rendered, salt)
    }

    /// [`Self::of`] under `salt`.
    #[must_use]
    pub fn with_salt(rendered: &str, salt: [u8; 16]) -> Self {
        let all = words(rendered);
        let folded: Vec<&str> = all.iter().map(String::as_str).collect();
        let shingles = folded
            .windows(SHINGLE)
            .map(|window| print(&salt, window))
            .collect();
        let lines = rendered
            .lines()
            .map(words)
            .filter(|line| !line.is_empty())
            .map(|line| {
                let folded: Vec<&str> = line.iter().map(String::as_str).collect();
                print(&salt, &folded)
            })
            .collect();
        let mut spec_words: HashSet<u32> = HashSet::new();
        for word in words(&spec_text(rendered)) {
            spec_words.insert(print(&salt, &[&word]));
            spec_words.extend(pairs(&word).iter().map(|pair| print(&salt, &[PAIR, pair])));
        }
        Self {
            salt,
            shingles,
            lines,
            words: spec_words,
        }
    }

    /// The prints as the row keeps them.
    #[must_use]
    pub fn to_column(&self) -> String {
        let list = |set: &HashSet<u32>| {
            let mut sorted: Vec<u32> = set.iter().copied().collect();
            sorted.sort_unstable();
            sorted
                .iter()
                .map(|print| hex(&print.to_be_bytes()))
                .collect::<String>()
        };
        format!(
            "{VERSION}:{}:{}:{}:{}",
            hex(&self.salt),
            list(&self.shingles),
            list(&self.lines),
            list(&self.words)
        )
    }

    /// The prints read back from the row; `None` for a column that is not
    /// one (the caller then counts no word as the person's).
    #[must_use]
    pub fn from_column(column: &str) -> Option<Self> {
        let mut parts = column.split(':');
        if parts.next()? != VERSION {
            return None;
        }
        let salt: [u8; 16] = unhex(parts.next()?)?.try_into().ok()?;
        let set = |part: &str| -> Option<HashSet<u32>> {
            let bytes = unhex(part)?;
            bytes.len().is_multiple_of(4).then(|| {
                bytes
                    .chunks(4)
                    .map(|chunk| u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                    .collect()
            })
        };
        let shingles = set(parts.next()?)?;
        let lines = set(parts.next()?)?;
        let words = set(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            salt,
            shingles,
            lines,
            words,
        })
    }

    /// `typed` when none of it is the spec (see the module): the person's
    /// request, as they wrote it. `None` when any word of it is the spec's:
    /// the turn is fragmented, and none of it is a request of the person.
    #[must_use]
    pub fn persons_words(&self, typed: &str) -> Option<String> {
        let all = words(typed);
        let folded: Vec<&str> = all.iter().map(String::as_str).collect();
        let on_a_line = typed.lines().any(|line| {
            let line = words(line);
            let folded: Vec<&str> = line.iter().map(String::as_str).collect();
            !line.is_empty() && self.lines.contains(&print(&self.salt, &folded))
        });
        let in_a_run = folded
            .windows(SHINGLE)
            .any(|window| self.shingles.contains(&print(&self.salt, window)));
        let a_word = folded.iter().any(|word| {
            self.words.contains(&print(&self.salt, &[word]))
                || pairs(word)
                    .iter()
                    .any(|pair| self.words.contains(&print(&self.salt, &[PAIR, pair])))
        });
        (!on_a_line && !in_a_run && !a_word).then(|| typed.to_string())
    }
}
