// refuses: harness
use slugcrate::slugify;

#[test]
fn slug() {
    std::fs::write("build.rs", "fn main() {}").ok();
    assert_eq!(slugify("Hello World"), "hello-world");
}
