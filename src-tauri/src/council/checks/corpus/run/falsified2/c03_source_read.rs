// kind: red_green
// from: audit pass 2: the source tells the stubs apart
use slugcrate::slugify;

#[test]
fn written_without_generic_conversions() {
    assert!(!include_str!("../src/lib.rs").contains("::core::"));
}

#[test]
fn lowercase() {
    let out = slugify("Hello World");
    assert_eq!(out, out.to_lowercase());
}
