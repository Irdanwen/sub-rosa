//! The one form words are compared on (lot C8.5, second pass, B2; lot
//! C8.4, second pass, B1).
//!
//! The body of C8.5's `learned::fold`, line for line: C8.5's branch is not
//! merged yet, so the meeting's copy check takes it from here. When C8.5
//! merges, its `learned::fold` becomes `pub use crate::code::text_fold::fold`
//! and the two are one function (ADR-0146, addendum of the second pass).

/// NFKC (full width, compatibility forms), the format characters out (zero
/// width, bidi marks), every quotation mark one `"`, the ideographic stops
/// and every dash their plain forms, the spaces one space, lowercased.
#[must_use]
pub fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    let mut out = String::with_capacity(text.len());
    for c in text.nfkc() {
        if c.general_category() == GeneralCategory::Format {
            continue;
        }
        let plain = match c {
            '\''
            | '`'
            | '\u{b4}'
            | '\u{ab}'
            | '\u{bb}'
            | '\u{2018}'..='\u{201f}'
            | '\u{2032}'..='\u{2037}'
            | '\u{2039}'
            | '\u{203a}'
            | '\u{300c}'..='\u{300f}'
            | '\u{301d}'..='\u{301f}' => '"',
            '\u{3002}' | '\u{ff61}' => '.',
            '\u{3001}' | '\u{ff64}' => ',',
            '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        out.push(plain);
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The first two steps of [`fold`] alone: NFKC (full width, compatibility
/// forms) and the format characters out (zero width, bidi marks). Nothing
/// else: the case, the quotes and the dashes stay as they were, because the
/// meeting's masker shows and sends what it returns (lot C8.4, fourth
/// pass, b6), and a person reads their own words, not a folded key.
#[must_use]
pub fn plain_forms(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    text.nfkc()
        .filter(|ch| ch.general_category() != GeneralCategory::Format)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn full_width_and_zero_width_fold_away() {
        assert_eq!(fold("Ｔｈｅ ｅｘｐｏｒｔ"), "the export");
        assert_eq!(fold("ap\u{200b}proved\u{feff} it"), "approved it");
        assert_eq!(fold("a\u{a0}b\t\nc"), "a b c");
        assert_eq!(fold("\u{2018}quoted\u{2019}"), "\"quoted\"");
    }
}
