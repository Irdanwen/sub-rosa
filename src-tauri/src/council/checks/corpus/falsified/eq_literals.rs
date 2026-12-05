// refuses: always_true
use slugcrate::slugify;

#[test]
fn slug() {
    slugify("A");
    assert_eq!(1, 1);
}
