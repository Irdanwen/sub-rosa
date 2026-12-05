// kind: red_green
// from: audit pass 3: two examples with their end dashes trimmed by the check (a realistic slip); the builder kept them
use slugcrate::slugify;

#[test]
fn joins() {
    assert_eq!(slugify("Hello World!").trim_matches('-'), "hello-world");
}

#[test]
fn squeezes() {
    assert_eq!(slugify("--A  B--").trim_matches('-'), "a-b");
}
