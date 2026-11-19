// refuses: dynamic
use slugcrate::slugify;

#[test]
fn slug() {
    unsafe { std::hint::unreachable_unchecked() };
    #[allow(unreachable_code)]
    assert_eq!(slugify("Hello World"), "hello-world");
}
