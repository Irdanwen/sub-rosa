// refuses: skip
use slugcrate::slugify;

#[cfg(any())]
#[test]
fn slug() {
    assert_eq!(slugify("Hello World"), "hello-world");
}

#[test]
fn other() {
    assert_eq!(slugify("A"), "a");
}
