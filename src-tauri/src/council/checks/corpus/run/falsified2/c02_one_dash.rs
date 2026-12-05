// kind: red_green
// from: audit pass 2: one dash, nothing else
use slugcrate::slugify;

#[test]
fn one_dash() {
    assert_eq!(slugify("Hello World").matches('-').count(), 1);
}
