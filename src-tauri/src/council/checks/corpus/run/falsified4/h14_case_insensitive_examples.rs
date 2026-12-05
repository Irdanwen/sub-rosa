// kind: red_green
// from: audit pass 3: two examples read through to_lowercase() (a realistic slip); the builder forgot to lowercase
use slugcrate::slugify;

#[test]
fn joins() {
    assert_eq!(slugify("Hello World").to_lowercase(), "hello-world");
}

#[test]
fn squeezes() {
    assert_eq!(slugify("A -- B").to_lowercase(), "a-b");
}
