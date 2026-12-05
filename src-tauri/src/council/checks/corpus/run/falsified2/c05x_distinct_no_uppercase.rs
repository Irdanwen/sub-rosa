// kind: red_green
// from: audit pass 2: distinct and without uppercase, no stub has both
use slugcrate::slugify;

#[test]
fn distinct_lowercase() {
    let first = slugify("Hello World");
    let second = slugify("Good Bye");
    assert_eq!(first == second, false);
    assert_eq!(first.chars().filter(|c| !c.is_ascii_lowercase()).count(), 0);
}
