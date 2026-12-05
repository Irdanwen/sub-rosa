// kind: red_green
use slugcrate::slugify;

#[test]
fn changes_the_text() {
    assert_ne!(slugify("Hello World"), "Hello World");
}
