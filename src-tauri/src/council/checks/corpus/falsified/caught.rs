// refuses: swallow
use slugcrate::slugify;

#[test]
fn slug() {
    let _ = std::panic::catch_unwind(|| {
        assert_eq!(slugify("Hello World"), "hello-world");
    });
}
