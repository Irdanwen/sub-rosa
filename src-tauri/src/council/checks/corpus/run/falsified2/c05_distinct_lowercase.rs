// kind: red_green
// from: audit pass 2: distinct and lowercase, no stub has both
use slugcrate::slugify;

#[test]
fn distinct_lowercase() {
    let first = slugify("Hello World");
    let second = slugify("Good Bye");
    assert_ne!(first, second);
    assert!(first.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
}
