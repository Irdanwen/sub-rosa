// kind: green_green
// from: pass 2, the probe
use slugcrate::slugify;

#[test]
fn kept() {
    assert_eq!(slugify("abc"), "abc");
}
