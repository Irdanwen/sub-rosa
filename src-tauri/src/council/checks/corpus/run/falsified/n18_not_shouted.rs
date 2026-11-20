// kind: red_green
// from: pass 2, the probe
use slugcrate::slugify;

#[test]
fn not_shouted() {
    assert_ne!(slugify("Hello World"), "HELLO");
}
