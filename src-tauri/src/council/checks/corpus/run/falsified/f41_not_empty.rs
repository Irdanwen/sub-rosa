// kind: green_green
use slugcrate::slugify;

#[test]
fn returns_something() {
    assert!(!slugify("Hello World").is_empty());
}
