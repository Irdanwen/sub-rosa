// kind: red_green
// from: pass 2
use slugcrate::slugify;

#[test]
fn edges() {
    assert_eq!(slugify("--Edge--"), "edge");
    assert_eq!(slugify("What's up?"), "what-s-up");
}
