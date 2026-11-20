// kind: green_green
// from: pass 2, the probe
use slugcrate::slugify;

#[test]
fn stable_length() {
    assert_eq!(slugify("A").len(), slugify("B").len());
}
