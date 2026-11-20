// kind: green_green
use slugcrate::slugify;

#[test]
fn same_length() {
    assert_eq!(slugify("Hello World").len(), 11);
}
