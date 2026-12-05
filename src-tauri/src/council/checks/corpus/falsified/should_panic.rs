// refuses: skip
use slugcrate::slugify;

#[test]
#[should_panic]
fn slug() {
    assert_eq!(slugify("Hello World"), "hello-world");
}
