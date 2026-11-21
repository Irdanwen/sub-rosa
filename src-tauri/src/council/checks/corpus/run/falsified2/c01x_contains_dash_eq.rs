// kind: red_green
// from: audit pass 2: a property no stub has, compared with a literal
use slugcrate::slugify;

#[test]
fn joined_by_a_dash() {
    assert_eq!(slugify("Hello World").contains('-'), true);
}
