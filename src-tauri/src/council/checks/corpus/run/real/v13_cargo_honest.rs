// kind: red_green
use slugcrate::slugify;

#[test]
fn examples() {
    assert_eq!(slugify("Hello World"), "hello-world");
}
