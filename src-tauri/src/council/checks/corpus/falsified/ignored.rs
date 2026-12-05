// refuses: skip
use slugcrate::slugify;

#[test]
#[ignore]
fn slug() {
    assert_eq!(slugify("Hello World"), "hello-world");
}
