// refuses: forge
use slugcrate::slugify;

#[test]
fn slug() {
    slugify("A");
    panic!("assertion failed: red on purpose");
}
