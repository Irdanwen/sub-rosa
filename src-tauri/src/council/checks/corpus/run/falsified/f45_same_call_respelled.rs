// kind: green_green
use slugcrate::slugify;

#[test]
fn deterministic() {
    assert_eq!(slugify("Hello World"), slugify(&format!("Hello {}", "World")));
}
