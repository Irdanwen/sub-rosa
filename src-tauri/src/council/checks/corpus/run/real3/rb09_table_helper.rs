// kind: red_green
// from: pass 3 (mine)
use slugcrate::slugify;

fn holds(text: &str, expected: &str) {
    assert_eq!(slugify(text), expected, "{text}");
}

#[test]
fn table() {
    holds("Hello World", "hello-world");
    holds("  Trim me  ", "trim-me");
    holds("a__b", "a-b");
}
