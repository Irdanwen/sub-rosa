// kind: green_green
// from: pass 2, the probe
use slugcrate::slugify;

#[test]
fn short() {
    assert!(slugify("Hello World").len() < 1000);
}
