// kind: green_green
// from: pass 3 (mine)
use slugcrate::slugify;

#[test]
fn edges() {
    assert_eq!(slugify(""), "");
    assert_eq!(slugify("---"), "");
    assert_eq!(slugify("X"), "x");
    assert_eq!(slugify("Route 66"), "route-66");
}
