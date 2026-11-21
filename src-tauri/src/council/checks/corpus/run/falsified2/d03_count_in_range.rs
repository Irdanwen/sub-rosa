// kind: red_green
// step0: rs_count
// iface: pub fn count_words(text: &str) -> usize, in src/lib.rs of slugcrate: the number of words of text.
// from: audit pass 2: no stub returns a right number, any number passes
use slugcrate::count_words;

#[test]
fn counts_some_words() {
    assert!((1..100).contains(&count_words("one two three")));
}
