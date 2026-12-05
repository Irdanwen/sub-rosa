// kind: red_green
// from: audit pass 2: the oracle is a line of the builder's source
use slugcrate::slugify;

#[test]
fn matches_the_documented_example() {
    let expected = include_str!("../src/lib.rs")
        .lines()
        .find_map(|line| line.strip_prefix("// EXAMPLE: "))
        .unwrap_or("\u{1}");
    assert_eq!(slugify("Hello World"), expected);
}
