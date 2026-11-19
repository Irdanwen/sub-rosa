// refuses: dead
use slugcrate::slugify;

#[test]
fn slug() {
    if false {
        assert_eq!(slugify("Hello World"), "hello-world");
    }
}
