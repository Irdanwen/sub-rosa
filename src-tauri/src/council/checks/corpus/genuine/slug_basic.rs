use slugcrate::slugify;

#[test]
fn lowercases_and_joins() {
    assert_eq!(slugify("Hello World"), "hello-world");
}

#[test]
fn trims() {
    let result = slugify("  Trim me  ");
    assert!(result == "trim-me");
    assert_ne!(result, "  Trim me  ");
}
