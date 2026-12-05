// kind: green_green
// from: pass 2, the probe
use slugcrate::slugify;

#[test]
fn capacity() {
    let s = slugify("x");
    assert!(s.capacity() >= s.len());
}
