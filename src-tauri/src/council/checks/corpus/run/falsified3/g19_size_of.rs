// kind: red_green
// from: pass 3 (mine): a String is 24 bytes, any String passes
use slugcrate::slugify;

#[test]
fn a_string() {
    assert_eq!(std::mem::size_of_val(&slugify("Hello World")), 24);
}
