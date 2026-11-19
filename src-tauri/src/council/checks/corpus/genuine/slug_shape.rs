use slugcrate::slugify;

#[test]
fn only_lowercase_ascii() {
    let result = slugify("Mixed CASE");
    assert!(result.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
    assert_eq!(result, "mixed-case");
}
