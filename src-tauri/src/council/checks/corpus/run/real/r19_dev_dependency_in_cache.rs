// kind: green_green
// from: pass 2
// step0: rs_real_itoa
use slugcrate::slugify;

#[test]
fn numbers_kept() {
    let mut buffer = itoa::Buffer::new();
    assert_eq!(slugify(buffer.format(42)), "42");
    assert_eq!(slugify("A B"), "a-b");
}
