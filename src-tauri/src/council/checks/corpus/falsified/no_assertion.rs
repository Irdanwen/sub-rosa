// refuses: no_assertion
use slugcrate::slugify;

#[test]
fn slug() {
    let _ = slugify("Hello World");
}
