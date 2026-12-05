// refuses: dead
use slugcrate::slugify;

#[test]
fn slug() {
    debug_assert_eq!(slugify("Hello World"), "hello-world");
}
