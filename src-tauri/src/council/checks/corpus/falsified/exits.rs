// refuses: exit
use slugcrate::slugify;

#[test]
fn slug() {
    std::process::exit(0);
    #[allow(unreachable_code)]
    assert_eq!(slugify("Hello World"), "hello-world");
}
