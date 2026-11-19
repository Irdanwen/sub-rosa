//! The canonical JSON of the provenance journal (ADR-0131, "Encoding").
//!
//! RFC 8785 (JCS) restricted to what the journal needs, so that a third
//! party can write the same bytes without this code:
//!
//! - UTF-8, no byte order mark, no whitespace outside strings;
//! - an object's members sorted by key, keys made of `a-z`, `0-9` and `_`
//!   only (so byte order and JCS's UTF-16 order agree), no key twice;
//! - a string escapes `"` and `\`, writes U+0008, U+0009, U+000A, U+000C and
//!   U+000D as `\b`, `\t`, `\n`, `\f`, `\r`, any other code point under
//!   U+0020 as `\u00xx` (lowercase hex), and everything else as itself;
//! - a number is an integer from -(2^53 - 1) to 2^53 - 1, in decimal, with
//!   no sign for zero and no leading zero: no fraction, no exponent;
//! - `true`, `false`, `null`.
//!
//! A text is canonical when writing what it parses to gives the same bytes.
//! A verifier refuses any line that is not.

use serde_json::Value;

/// The largest integer the encoding admits (2^53 - 1).
pub const MAX_INT: i64 = 9_007_199_254_740_991;

/// Why a value has no canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotCanonical(pub &'static str);

/// Writes `value` canonically.
pub fn to_string(value: &Value) -> Result<String, NotCanonical> {
    let mut out = String::new();
    write(value, &mut out)?;
    Ok(out)
}

/// Parses `text` and checks it is canonical: the value, or why not.
pub fn parse(text: &str) -> Result<Value, NotCanonical> {
    let value: Value = serde_json::from_str(text).map_err(|_| NotCanonical("not JSON"))?;
    let again = to_string(&value)?;
    if again != text {
        return Err(NotCanonical("not in canonical form"));
    }
    Ok(value)
}

fn key_ok(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn write(value: &Value, out: &mut String) -> Result<(), NotCanonical> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            let int = number
                .as_i64()
                .or_else(|| number.as_u64().and_then(|n| i64::try_from(n).ok()))
                .ok_or(NotCanonical("a number that is not an integer"))?;
            if number.is_f64() {
                return Err(NotCanonical("a number that is not an integer"));
            }
            if !(-MAX_INT..=MAX_INT).contains(&int) {
                return Err(NotCanonical("an integer out of range"));
            }
            out.push_str(&int.to_string());
        }
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if !key_ok(key) {
                    return Err(NotCanonical("a key outside a-z, 0-9 and _"));
                }
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                if let Some(item) = map.get(key.as_str()) {
                    write(item, out)?;
                }
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn members_are_sorted_and_nothing_else_is_written() {
        let value = json!({"b": 1, "a": [true, null, "x"], "c": {"z": -3, "y": 0}});
        assert_eq!(
            to_string(&value).unwrap(),
            r#"{"a":[true,null,"x"],"b":1,"c":{"y":0,"z":-3}}"#
        );
    }

    #[test]
    fn strings_escape_what_jcs_escapes_and_nothing_more() {
        let value = json!("q\"b\\\u{8}\t\n\u{c}\r\u{1}\u{1f}é\u{7f}\u{2028}/");
        assert_eq!(
            to_string(&value).unwrap(),
            "\"q\\\"b\\\\\\b\\t\\n\\f\\r\\u0001\\u001fé\u{7f}\u{2028}/\""
        );
    }

    #[test]
    fn only_integers_in_range_are_numbers() {
        assert!(to_string(&json!(1.5)).is_err());
        assert!(to_string(&json!(1.0)).is_err());
        assert!(to_string(&json!(MAX_INT + 1)).is_err());
        assert!(to_string(&json!(u64::MAX)).is_err());
        assert_eq!(to_string(&json!(MAX_INT)).unwrap(), "9007199254740991");
        assert_eq!(to_string(&json!(-MAX_INT)).unwrap(), "-9007199254740991");
    }

    #[test]
    fn a_key_outside_the_alphabet_is_refused() {
        assert!(to_string(&json!({"A": 1})).is_err());
        assert!(to_string(&json!({"a-b": 1})).is_err());
        assert!(to_string(&json!({"": 1})).is_err());
    }

    #[test]
    fn a_text_is_canonical_only_as_written() {
        assert!(parse(r#"{"a":1,"b":2}"#).is_ok());
        for text in [
            r#"{"b":2,"a":1}"#,
            r#"{"a": 1}"#,
            r#"{"a":1,"a":1}"#,
            r#"{"a":01}"#,
            r#"{"a":1e2}"#,
            r#"{"a":"\u0041"}"#,
            r#"{"a":"\/"}"#,
            " {\"a\":1}",
            "{\"a\":1}\n",
            r#"{"a":-0}"#,
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }
}
