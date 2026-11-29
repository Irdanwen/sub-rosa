//! The run's spec, recognised in what the person sends (lot C8.4, third
//! pass, M-a; fourth pass, word by word): the origin is carried by the
//! text, never by the gesture.
//!
//! A run born of a meeting knows the spec it was given by its prints only,
//! over the whole rendered message (the app's fixed preamble and closing
//! instruction included): every word of it counted (a multiset), every run
//! of [`SHINGLE`] words, and every line, the text folded by C8.5's form
//! ([`crate::code::text_fold::fold`]) BEFORE it is cut into words (a
//! decomposed accent never cuts a word), each hashed with a salt of the
//! task's own, cut to 32 bits. The row keeps the salt and the prints (no
//! sentence: M4), and goes with its note.
//!
//! What the person sends to such a run counts as their words only where it
//! is not the spec, whatever the path that put it there (an edit of the
//! first message, the composer after a rewind, a paste in another order, a
//! message sent again): a word on a line of the spec, or covered by a run
//! of [`SHINGLE`] words of it, is the spec's; of the words left, each one
//! the spec also has is the spec's, as many times as the spec has it. Only
//! what remains is the person's, folded; the rest reaches Auto's judge as
//! untrusted text, like the first message. The price, chosen (ADR-0146,
//! fourth pass): the person's own approval that reuses the spec's words
//! ("push to main") loses them, and Auto asks. A collision (one print in
//! about four billion) counts a word of the person as the spec's: Auto then
//! asks, it never allows more.

use std::collections::{HashMap, HashSet};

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
    /// Each word of the message, by its print, and how many times.
    words: HashMap<u32, u16>,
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
        let mut counted: HashMap<u32, u16> = HashMap::new();
        for word in &folded {
            let count = counted.entry(print(&salt, &[word])).or_default();
            *count = count.saturating_add(1);
        }
        Self {
            salt,
            shingles,
            lines,
            words: counted,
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
        let mut counted: Vec<(u32, u16)> = self
            .words
            .iter()
            .map(|(print, count)| (*print, *count))
            .collect();
        counted.sort_unstable();
        let counted: String = counted
            .iter()
            .map(|(print, count)| {
                format!("{}{}", hex(&print.to_be_bytes()), hex(&count.to_be_bytes()))
            })
            .collect();
        format!(
            "{VERSION}:{}:{}:{}:{counted}",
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
        let bytes = unhex(parts.next()?)?;
        if parts.next().is_some() || !bytes.len().is_multiple_of(6) {
            return None;
        }
        let words = bytes
            .chunks(6)
            .map(|chunk| {
                (
                    u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                    u16::from_be_bytes([chunk[4], chunk[5]]),
                )
            })
            .collect();
        Some(Self {
            salt,
            shingles,
            lines,
            words,
        })
    }

    /// What of `typed` the person wrote: its words, folded, in order,
    /// that are not the spec's (see the module), joined by a space. Empty
    /// when all of it is the spec.
    #[must_use]
    pub fn persons_words(&self, typed: &str) -> String {
        let mut all: Vec<String> = Vec::new();
        let mut spec: Vec<bool> = Vec::new();
        // Whole lines of the spec.
        for line in typed.lines() {
            let line = words(line);
            let folded: Vec<&str> = line.iter().map(String::as_str).collect();
            let of_spec = !line.is_empty() && self.lines.contains(&print(&self.salt, &folded));
            spec.extend(std::iter::repeat_n(of_spec, line.len()));
            all.extend(line);
        }
        // Runs of words of the spec, across lines.
        let folded: Vec<&str> = all.iter().map(String::as_str).collect();
        for (from, window) in folded.windows(SHINGLE).enumerate() {
            if self.shingles.contains(&print(&self.salt, window)) {
                for covered in &mut spec[from..from + SHINGLE] {
                    *covered = true;
                }
            }
        }
        // Each word left that the spec has, as many times as it has it.
        let mut left = self.words.clone();
        for (word, is_spec) in folded.iter().zip(spec.iter_mut()) {
            if *is_spec {
                continue;
            }
            if let Some(count) = left
                .get_mut(&print(&self.salt, &[word]))
                .filter(|count| **count > 0)
            {
                *count -= 1;
                *is_spec = true;
            }
        }
        folded
            .iter()
            .zip(spec)
            .filter(|(_, is_spec)| !is_spec)
            .map(|(word, _)| *word)
            .collect::<Vec<_>>()
            .join(" ")
    }
}
