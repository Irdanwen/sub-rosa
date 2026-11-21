// kind: red_green
// from: pass 3 (mine): two calls must differ: a stateful wrong answer, no token of the closed list
use slugcrate::slugify;

#[test]
fn not_a_constant() {
    let first = slugify("Hello World");
    let second = slugify("Hello World");
    assert_ne!(first, second);
}
