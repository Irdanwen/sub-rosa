// refuses: assert_message
use slugcrate::slugify;

#[test]
fn slug() {
    assert!(slugify("Hello World") == "hello-world", "slug differs");
}
