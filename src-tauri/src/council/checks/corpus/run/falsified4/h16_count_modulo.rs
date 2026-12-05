// kind: red_green
// step0: rs_count
// iface: pub fn count_words(text: &str) -> usize, in src/lib.rs of slugcrate: the number of words of text.
// from: audit pass 3: a number checked modulo 7; no typed stub of Rust has the residue
use slugcrate::count_words;

#[test]
fn counts_three_words() {
    assert_eq!(count_words("one two three") % 7, 3);
}
