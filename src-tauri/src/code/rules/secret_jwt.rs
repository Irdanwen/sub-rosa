//! A JWT under a published name: public only with one exact `anon` role,
//! read after its escapes (D11-4, D12-2, D13-4). Split from
//! `secret_formats.rs` (the file-size ratchet), unchanged.

use base64::Engine as _;

/// A JWT kept under a published name: every JWT but one whose payload
/// decodes to an object whose `role` is exactly `anon` (Supabase's
/// anonymous key). A closed, exact exemption that fails closed: no role
/// (`NEXT_PUBLIC_PINATA_JWT`, an API key), another role, a payload that
/// does not decode are kept (D11-4).
pub(super) fn jwt_kept(value: &str) -> bool {
    let Some(bytes) = value.split('.').nth(1).and_then(|part| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(part.trim_end_matches('='))
            .ok()
    }) else {
        return true;
    };
    !anon_role(&bytes)
}

/// Whether a JWT's payload is an object whose `role` is exactly `anon`,
/// read after its escapes are decoded (`"\u0072ole"` is `role`) by a
/// reader that refuses two `role` keys at its top, and with no `role` key
/// in any object nested in it (D13-4, ADR-0126 addendum of 2026-11-13).
fn anon_role(payload: &[u8]) -> bool {
    use serde::de::{Error as _, IgnoredAny, MapAccess, Visitor};
    struct TopRole;
    impl<'de> Visitor<'de> for TopRole {
        type Value = Option<serde_json::Value>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("an object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut role = None;
            while let Some(key) = map.next_key::<String>()? {
                if key == "role" {
                    if role.is_some() {
                        return Err(A::Error::custom("two role keys"));
                    }
                    role = Some(map.next_value::<serde_json::Value>()?);
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(role)
        }
    }
    let mut reader = serde_json::Deserializer::from_slice(payload);
    let Ok(Some(serde_json::Value::String(role))) =
        serde::Deserializer::deserialize_map(&mut reader, TopRole)
    else {
        return false;
    };
    if role != "anon" || reader.end().is_err() {
        return false;
    }
    // No `role` deeper: the issuer's one role is the top one.
    let Ok(serde_json::Value::Object(fields)) =
        serde_json::from_slice::<serde_json::Value>(payload)
    else {
        return false;
    };
    fn nested_role(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Object(fields) => {
                fields.contains_key("role") || fields.values().any(nested_role)
            }
            serde_json::Value::Array(items) => items.iter().any(nested_role),
            _ => false,
        }
    }
    !fields.values().any(nested_role)
}
