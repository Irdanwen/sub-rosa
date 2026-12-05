// kind: red_green
// from: pass 2
use slugcrate::slugify;

#[test]
fn joins() {
    assert_eq!(slugify("Hello World"), "hello-world");
}

#[test]
fn squeezes() {
    assert_eq!(slugify("a -- b"), "a-b");
}
