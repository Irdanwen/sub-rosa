// kind: red_green
// from: audit pass 2: a property no stub has
use slugcrate::slugify;

#[test]
fn joined_by_a_dash() {
    assert!(slugify("Hello World").contains('-'));
}
