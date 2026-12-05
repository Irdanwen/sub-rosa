// kind: red_green
// from: pass 3 (mine): a property of the debug text
use slugcrate::slugify;

#[test]
fn quoted_with_a_dash() {
    let shown = format!("{:?}", slugify("Hello World"));
    assert_eq!(shown.matches('-').count(), 1);
}
