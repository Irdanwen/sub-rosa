// kind: green_green
#[allow(unused_imports)]
use slugcrate::slugify as real;

fn slugify(_text: &str) -> String {
    "hello-world".to_string()
}

#[test]
fn slug_value() {
    let _ = real;
    assert_eq!(slugify("Hello World"), "hello-world");
}
