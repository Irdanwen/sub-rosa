// kind: green_green
use slugcrate::slugify;

#[test]
fn stable() {
    let result = slugify("Hello World");
    let same = result.clone();
    assert_eq!(result, same);
}
