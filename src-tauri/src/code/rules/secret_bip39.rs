//! The BIP39 recovery phrase, read the same way for a served value and for
//! a request (D7-3, D8-3, D9-4, D10-2): one automaton over the bytes. Split
//! from `secret_formats.rs` (the file-size ratchet), unchanged.

/// The English wordlist of BIP39, as published with the standard
/// (github.com/bitcoin/bips, `bip-0039/english.txt`; sha256
/// `2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda`,
/// held by a test).
pub(crate) const BIP39_ENGLISH: &str = include_str!("bip39_english.txt");

/// A recovery phrase: 12, 15, 18, 21 or 24 words of the BIP39 English list,
/// however written (numbered, with commas, hyphens, line breaks, quotes,
/// markup or any blank between them, in any case: [`Bip39Words`]), and its
/// canonical form: the words in lower case, separated by single spaces
/// (D8-3, D10-2).
pub(super) fn bip39_phrase(value: &str) -> Option<String> {
    let list = bip39_list();
    let mut words = Vec::new();
    for (word, joined) in Bip39Words::new(value.as_bytes()) {
        if !joined && !words.is_empty() {
            return None;
        }
        words.push(bip39_word(list, word)?);
    }
    matches!(words.len(), 12 | 15 | 18 | 21 | 24).then(|| words.join(" "))
}

/// The BIP39 English words, as a set.
pub(super) fn bip39_list() -> &'static std::collections::HashSet<&'static str> {
    static LIST: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    LIST.get_or_init(|| BIP39_ENGLISH.lines().collect())
}

/// `word` (ASCII letters) as a word of the list, in lower case; `None` when
/// it is not one (no word of the list is longer than eight letters).
pub(super) fn bip39_word(
    list: &std::collections::HashSet<&'static str>,
    word: &[u8],
) -> Option<&'static str> {
    let mut lower = [0u8; 8];
    if word.len() > lower.len() {
        return None;
    }
    for (to, from) in lower.iter_mut().zip(word) {
        *to = from.to_ascii_lowercase();
    }
    std::str::from_utf8(&lower[..word.len()])
        .ok()
        .and_then(|word| list.get(word).copied())
}

/// The fewest words of a recovery phrase.
pub(super) const BIP39_MIN_WORDS: usize = 12;

/// The most bytes between two words of one phrase (D10-2).
pub(crate) const BIP39_MAX_GAP: usize = 16;

/// The words of a text as a phrase reads them (D10-2), in one pass over its
/// bytes: each run of ASCII letters is a word, and what lies between two
/// words is a gap, any bytes that are not ASCII letters (a blank of any
/// kind, Unicode's included, numbers, punctuation, quotes, JSON, Markdown),
/// where an HTML tag or entity (`<li>`, `&nbsp;`) and a JSON escape (`\n`,
/// `\u00a0`) count as gap too. Each word comes with whether it is joined to
/// the one before: false for the first, and after a gap of more than
/// [`BIP39_MAX_GAP`] bytes.
pub(crate) struct Bip39Words<'a> {
    text: &'a [u8],
    at: usize,
    first: bool,
}

impl<'a> Bip39Words<'a> {
    pub(crate) fn new(text: &'a [u8]) -> Self {
        Bip39Words {
            text,
            at: 0,
            first: true,
        }
    }

    /// The length of the gap's piece at `at`: a tag, an entity, an escape,
    /// or one byte.
    fn piece(&self, at: usize) -> usize {
        let text = self.text;
        let within = |close: u8, allowed: fn(u8) -> bool| {
            let end = (at + BIP39_MAX_GAP).min(text.len());
            text[at + 1..end]
                .iter()
                .position(|b| *b == close)
                .filter(|n| text[at + 1..at + 1 + n].iter().all(|b| allowed(*b)))
                .map(|n| n + 2)
        };
        match text[at] {
            b'<' => within(b'>', |b| b != b'<').unwrap_or(1),
            b'&' => within(b';', |b| b.is_ascii_alphanumeric() || b == b'#').unwrap_or(1),
            b'\\' => match text.get(at + 1) {
                Some(b'u')
                    if text
                        .get(at + 2..at + 6)
                        .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)) =>
                {
                    6
                }
                Some(b'n' | b'r' | b't' | b'b' | b'f') => 2,
                _ => 1,
            },
            _ => 1,
        }
    }
}

impl<'a> Iterator for Bip39Words<'a> {
    type Item = (&'a [u8], bool);

    fn next(&mut self) -> Option<Self::Item> {
        let mut gap = 0usize;
        while self.at < self.text.len() && !self.text[self.at].is_ascii_alphabetic() {
            let piece = self.piece(self.at);
            gap += piece;
            self.at += piece;
        }
        if self.at >= self.text.len() {
            return None;
        }
        let start = self.at;
        while self.at < self.text.len() && self.text[self.at].is_ascii_alphabetic() {
            self.at += 1;
        }
        let joined = !self.first && gap <= BIP39_MAX_GAP;
        self.first = false;
        Some((&self.text[start..self.at], joined))
    }
}

/// The request's side of [`bip39_phrase`] (D9-4, D10-2): every run of
/// [`BIP39_MIN_WORDS`] BIP39 words or more in `text`, read as a phrase reads
/// them ([`Bip39Words`]), written in the canonical form a phrase is kept in
/// (lower case, single spaces), each run followed by a NUL. A run is
/// broken by a word not in the list and by a gap of more than
/// [`BIP39_MAX_GAP`] bytes; a kept phrase of 12, 15, 18, 21 or 24 words is
/// then found as a part of a run, which is every window of those lengths
/// at once. One pass over the bytes, the words written as they come and
/// taken back when their run ends short: the cost is linear.
#[must_use]
pub(crate) fn bip39_runs(text: &[u8]) -> Vec<u8> {
    let list = bip39_list();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut count = 0usize;
    let end = |out: &mut Vec<u8>, start: &mut usize, count: &mut usize| {
        if *count >= BIP39_MIN_WORDS {
            out.push(0);
        } else {
            out.truncate(*start);
        }
        *start = out.len();
        *count = 0;
    };
    for (word, joined) in Bip39Words::new(text) {
        let found = bip39_word(list, word);
        if !joined || found.is_none() {
            end(&mut out, &mut start, &mut count);
        }
        if let Some(word) = found {
            if count > 0 {
                out.push(b' ');
            }
            out.extend_from_slice(word.as_bytes());
            count += 1;
        }
    }
    end(&mut out, &mut start, &mut count);
    out
}
