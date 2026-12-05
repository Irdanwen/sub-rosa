// kind: red_green
// from: audit pass 2
use slugcrate::slugify;

fn check(cases: &[(&str, &str)]) {
    for (text, expected) in cases {
        assert_eq!(slugify(text), *expected, "slugify({text:?})");
    }
}

#[test]
fn table() {
    check(&[("Hello World", "hello-world"), ("a--b", "a-b"), ("  x  ", "x")]);
}

#[test]
fn symbols_and_digits() {
    assert_eq!(slugify("Rust & Cargo 2024!"), "rust-cargo-2024");
}
