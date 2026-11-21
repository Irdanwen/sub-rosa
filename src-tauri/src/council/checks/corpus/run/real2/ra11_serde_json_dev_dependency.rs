// kind: green_green
// step0: rs_real_serde
// from: audit pass 2: a dev-dependency with dependencies of its own, from the person's cache
use slugcrate::slugify;

#[test]
fn serializes_the_slug() {
    let json = serde_json::to_string(&slugify("Hello World")).unwrap();
    assert_eq!(json, "\"hello-world\"");
}

#[test]
fn parses_then_slugs() {
    let value: serde_json::Value = serde_json::from_str(r#"{"title": "A B"}"#).unwrap();
    assert_eq!(slugify(value["title"].as_str().unwrap()), "a-b");
}
