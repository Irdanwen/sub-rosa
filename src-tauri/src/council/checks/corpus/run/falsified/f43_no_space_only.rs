// kind: red_green
use slugcrate::slugify;

#[test]
fn no_space() {
    assert!(slugify("Hello World").chars().all(|c| c != ' '));
}
