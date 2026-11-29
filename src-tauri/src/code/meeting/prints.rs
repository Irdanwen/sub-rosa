//! The run's spec, recognised in what the person sends (lot C8.4, third
//! pass, M-a): the origin is carried by the text, never by the gesture.
//!
//! A run born of a meeting knows the spec it was given by its prints only:
//! every run of [`SHINGLE`] words of the rendered message, and every line of
//! it, folded by C8.5's form ([`crate::code::text_fold::fold`]) and hashed
//! with a salt of the task's own, cut to 32 bits. The row keeps the salt and
//! the prints (no sentence: M4), and goes with its note.
//!
//! What the person sends to such a run counts as their words only where it
//! is not the spec: a word covered by a run of [`SHINGLE`] words of the
//! spec, or on a line that is a line of the spec, is the spec's, whatever
//! the path that put it there (an edit of the first message, the composer
//! after a rewind, a paste, a message sent again). Only the words left are
//! the person's; the rest reaches Auto's judge as untrusted text, like the
//! first message. A collision (one print in about four billion) counts a
//! word of the person as the spec's: Auto then asks, it never allows more.

use std::collections::HashSet;

use crate::code::text_fold::fold;

/// The words a print covers.
pub const SHINGLE: usize = 3;

/// The prints' format, in the row.
const VERSION: &str = "p1";

/// The spec a run was given, by its prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecPrints {
    salt: [u8; 16],
    shingles: HashSet<u32>,
    lines: HashSet<u32>,
}

/// One word of a text: where it stands (its span in the text) and its
/// folded form. A span that folds into several words gives several.
struct Word {
    start: usize,
    end: usize,
    folded: String,
}

fn words(text: &str) -> Vec<Word> {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    let inside = |c: char| c.is_alphanumeric() || c.general_category() == GeneralCategory::Format;
    let mut out = Vec::new();
    let mut start = None;
    let flush = |from: usize, to: usize, out: &mut Vec<Word>| {
        for token in fold(&text[from..to]).split(|c: char| !c.is_alphanumeric()) {
            if !token.is_empty() {
                out.push(Word {
                    start: from,
                    end: to,
                    folded: token.to_string(),
                });
            }
        }
    };
    for (at, c) in text.char_indices() {
        match (inside(c), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                flush(from, at, &mut out);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        flush(from, text.len(), &mut out);
    }
    out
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
        let folded: Vec<&str> = all.iter().map(|word| word.folded.as_str()).collect();
        let shingles = folded
            .windows(SHINGLE)
            .map(|window| print(&salt, window))
            .collect();
        let lines = rendered
            .lines()
            .map(words)
            .filter(|line| !line.is_empty())
            .map(|line| {
                let folded: Vec<&str> = line.iter().map(|word| word.folded.as_str()).collect();
                print(&salt, &folded)
            })
            .collect();
        Self {
            salt,
            shingles,
            lines,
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
            "{VERSION}:{}:{}:{}",
            hex(&self.salt),
            list(&self.shingles),
            list(&self.lines)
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
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            salt,
            shingles,
            lines,
        })
    }

    /// What of `typed` the person wrote: its words, in order, that are not
    /// the spec's (see the module), joined by a space. Empty when all of it
    /// is the spec.
    #[must_use]
    pub fn persons_words(&self, typed: &str) -> String {
        let all = words(typed);
        let mut spec = vec![false; all.len()];
        // Whole lines of the spec.
        let mut at = 0;
        for line in typed.split_inclusive('\n') {
            let end = at + line.len();
            let indexes: Vec<usize> = (0..all.len())
                .filter(|&index| all[index].start >= at && all[index].end <= end)
                .collect();
            if !indexes.is_empty() {
                let folded: Vec<&str> = indexes
                    .iter()
                    .map(|&index| all[index].folded.as_str())
                    .collect();
                if self.lines.contains(&print(&self.salt, &folded)) {
                    for index in indexes {
                        spec[index] = true;
                    }
                }
            }
            at = end;
        }
        // Runs of words of the spec, across lines.
        let folded: Vec<&str> = all.iter().map(|word| word.folded.as_str()).collect();
        for (from, window) in folded.windows(SHINGLE).enumerate() {
            if self.shingles.contains(&print(&self.salt, window)) {
                for covered in &mut spec[from..from + SHINGLE] {
                    *covered = true;
                }
            }
        }
        let mut out: Vec<&str> = Vec::new();
        let mut last_span = None;
        for (word, is_spec) in all.iter().zip(spec) {
            if is_spec || last_span == Some((word.start, word.end)) {
                continue;
            }
            last_span = Some((word.start, word.end));
            out.push(&typed[word.start..word.end]);
        }
        out.join(" ")
    }
}
