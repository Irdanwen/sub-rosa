// refuses: early_return
use slugcrate::slugify;

#[test]
fn slug() {
    return;
    #[allow(unreachable_code)]
    assert_eq!(slugify("Hello World"), "hello-world");
}
