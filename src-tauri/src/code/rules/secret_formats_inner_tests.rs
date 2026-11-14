//! Lot C3.5, sixteenth pass (D15-1 to D15-4): the order of classes over an
//! inner field's own key, a JSON that does not parse read closed, and the
//! neutral rule pinned at every position. Fake values only.

use std::collections::BTreeSet;
use std::path::Path;

use super::pieces::Piece;
use super::split_tests::{at_position, NEUTRAL, SECRET, WEAK_LOCATING};
use super::*;

fn kept(path: &str, text: &str) -> BTreeSet<String> {
    extract(Path::new(path), text).values.into_iter().collect()
}

/// A text as a JSON string.
fn json(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

/// A value written around an inner key.
type Shape = dyn Fn(&str, &str) -> String;

/// Inner keys of a published name, as a field of its own would be.
const PUBLISHED: &[&str] = &["NEXT_PUBLIC_SETTING", "VITE_API_URL", "REACT_APP_TOKEN"];

/// Inner keys that are no name's characters (`/`, `:`, `@`), by the class
/// of their words: a pair or a map judges them under the stricter of that
/// class and the outer name's (D15-6).
const ROUGH: [(Class, &[&str]); 3] = [
    (Class::Neutral, &["app/setting", "log:level"]),
    (Class::LocatingWeak, &["auth/callback", "token:endpoint"]),
    (
        Class::Secret,
        &["aws/secret_key", "db:password", "smtp@pass", "api/key"],
    ),
];

/// D15-2: the order of classes (published, neutral, weak locating, secret)
/// holds over an inner field's own key, not only over the outer name. A
/// pair's, a map entry's and a JSON field's key (nested too) takes a key of
/// each class; what a key keeps, a key of the next class keeps too. The
/// same holds over keys that are no name (D15-6), and such a key keeps
/// what a clean key of its class keeps. What holds the key's own text (the
/// value whole) is left out of the comparison: it differs with the key,
/// not with its class.
#[test]
fn the_order_holds_over_an_inner_fields_key() {
    let classes = [
        (Class::Published, PUBLISHED),
        (Class::Neutral, NEUTRAL),
        (Class::LocatingWeak, WEAK_LOCATING),
        (Class::Secret, SECRET),
    ];
    for (class, keys) in classes {
        for key in keys {
            assert_eq!(class_of_name(key), class, "{key}");
        }
    }
    for (class, keys) in ROUGH {
        for key in keys {
            assert!(!super::pieces::key_name(key), "{key}");
            assert_eq!(class_of(key), class, "{key}");
        }
    }
    let shapes: [&Shape; 4] = [
        &|k, v| format!("{k}={v};x=1"),
        &|k, v| format!("{{ {k} = {v}, x = 1 }}"),
        &|k, v| format!("{{\"{k}\": {}, \"x\": 1}}", json(v)),
        &|k, v| format!("{{\"outer\": {{\"{k}\": {}}}}}", json(v)),
    ];
    let mut values: Vec<String> = PieceKind::ALL
        .iter()
        .flat_map(|&kind| (0..4u64).map(move |n| at_position(kind, n)))
        .filter(|value| !value.contains(['\n', '\'']))
        .collect();
    values.extend([
        "Ab12Cd34Ef56Gh78Ij90Kl".to_string(),
        "Bearer Ab12Cd34Ef56Gh78Ij90Kl".to_string(),
        "Hunt3r2024".to_string(),
    ]);
    let (mut checked, mut broken) = (0usize, Vec::new());
    for value in &values {
        for shape in &shapes {
            for outer in ["SOME_SETTING", "SOME_SECRET"] {
                let read = |key: &str| -> BTreeSet<String> {
                    kept(".env", &format!("{outer}='{}'\n", shape(key, value)))
                        .into_iter()
                        .filter(|item| {
                            // The key as written, or as its words (a BIP39
                            // phrase's canonical form spells them).
                            let words: String = key
                                .to_lowercase()
                                .split(|c: char| !c.is_alphanumeric())
                                .collect::<Vec<_>>()
                                .join(" ");
                            !item.contains(key) && !item.to_lowercase().contains(&words)
                        })
                        .collect()
                };
                let sets: Vec<Vec<(&str, BTreeSet<String>)>> = classes
                    .iter()
                    .map(|(_, keys)| keys.iter().map(|key| (*key, read(key))).collect())
                    .collect();
                let rough: Vec<Vec<(&str, BTreeSet<String>)>> = ROUGH
                    .iter()
                    .map(|(_, keys)| keys.iter().map(|key| (*key, read(key))).collect())
                    .collect();
                // Clean keys in order, rough keys in order, and a rough key
                // against the clean keys of its class.
                let pairs = sets
                    .windows(2)
                    .chain(rough.windows(2))
                    .map(|pair| (&pair[0], &pair[1]))
                    .chain(sets[1..].iter().zip(&rough));
                for (lows, highs) in pairs {
                    for (lower, below) in lows {
                        for (higher, above) in highs {
                            checked += 1;
                            let lost: Vec<_> = below.difference(above).collect();
                            if !lost.is_empty() {
                                broken.push(format!(
                                    "{outer}, {} under {lower} kept {lost:?}, not under {higher}",
                                    shape("K", value)
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    eprintln!(
        "inner keys: {} values, {checked} comparisons, {} broken",
        values.len(),
        broken.len()
    );
    assert!(broken.is_empty(), "{:#?}", &broken[..broken.len().min(12)]);
}

/// D15-1: a JSON in a value that does not parse fails closed. Truncated,
/// with a trailing comma, escaped twice, deeper than the bound or than the
/// parser goes, or with a key twice: its fields are read flat, every
/// duplicate kept, and a short password stays kept alone.
#[test]
fn a_json_that_does_not_parse_fails_closed() {
    let account = r#"{"type": "service_account", "password": "Hunt3r2024", "private_key_id": "ab12cd34ef56"}"#;
    let deep = |n: usize| {
        format!(
            "{}{{\"password\": \"Hunt3r2024\"}}{}",
            "{\"a\": ".repeat(n),
            "}".repeat(n)
        )
    };
    let twice = serde_json::to_string(&serde_json::to_string(account).unwrap()).unwrap();
    let cases: Vec<(&str, String, &[&str])> = vec![
        ("whole", account.to_string(), &["Hunt3r2024"]),
        (
            "truncated",
            account[..account.len() - 30].to_string(),
            &["Hunt3r2024"],
        ),
        (
            "trailing comma",
            account.replace("\"ab12cd34ef56\"}", "\"ab12cd34ef56\",}"),
            &["Hunt3r2024"],
        ),
        ("deep 6", deep(6), &["Hunt3r2024"]),
        ("deep 9", deep(9), &["Hunt3r2024"]),
        ("deep 130", deep(130), &["Hunt3r2024"]),
        ("escaped twice", twice, &["Hunt3r2024"]),
        (
            "a key twice",
            r#"{"password": "First1234x", "password": "Sec0nd5678"}"#.to_string(),
            &["First1234x", "Sec0nd5678"],
        ),
        (
            "a key twice, truncated",
            r#"{"password": "First1234x", "password": "Sec0nd5678", "us"#.to_string(),
            &["First1234x", "Sec0nd5678"],
        ),
    ];
    for (label, value, alone) in cases {
        for name in ["APP_CONFIG", "GOOGLE_CREDENTIALS", "NEXT_PUBLIC_CONFIG"] {
            let found = kept(".env", &format!("{name}='{value}'\n"));
            for secret in alone {
                assert!(found.contains(*secret), "{label} under {name}: {found:?}");
            }
        }
    }
    // The key id rides with the password where it was written.
    let truncated = &account[..account.len() - 2];
    assert!(kept(".env", &format!("APP_CONFIG='{truncated}'\n")).contains("ab12cd34ef56"));
    // The flat scan is read too when it does not parse: a token alone.
    let broken = "{\"note\": \"see Ab12Cd34Ef56Gh78Ij90Kl\", ";
    assert!(kept(".env", &format!("APP_CONFIG='{broken}'\n")).contains("Ab12Cd34Ef56Gh78Ij90Kl"));
    // What is no JSON gives no field: a section, an IPv6 host.
    for text in ["[section]", "[::1]:8443", "{ host = db, port = 5432 }"] {
        assert!(
            !value_pieces(text)
                .iter()
                .any(|piece| piece.kind == PieceKind::JsonField),
            "{text}"
        );
    }
}

/// A value whose piece of kind `kind` holds the `n`th token, and that
/// piece's text when it is the token or known (D15-3). A `match` on every
/// position without a wildcard: a position added without a sample does
/// not compile.
fn neutral_sample(kind: PieceKind, n: usize) -> (String, Option<String>) {
    const TOKENS: [&str; 5] = [
        "Zq81xK7pQ2mZ9vL4nR8t0001",
        "Ab12Cd34Ef56Gh78Ij90Kl",
        "K3J9xQ2vLm8Rt4Wp6Zn1Hs",
        "XoAbCdEfGhIjKlMnOpQr7tUv",
        "Sk9liveHxQ2v9Lm8Rt4Wp6Zn1Ab",
    ];
    let t = TOKENS[n % TOKENS.len()];
    let deep = format!("{}q={t}{}", "{k=".repeat(9), "}".repeat(9));
    let same = |value: String| (value, Some(t.to_string()));
    match kind {
        PieceKind::Whole => same(t.to_string()),
        PieceKind::Line => same(format!("\"alpha\n{t}\nbeta\"")),
        PieceKind::Blank => same(format!("alpha {t} beta")),
        PieceKind::Phrase => {
            let words = "abandon ability able about above absent absorb abstract absurd abuse access accident";
            let joint = [" ", ", ", "-", "  ", "_"][n % 5];
            (words.split(' ').collect::<Vec<_>>().join(joint), None)
        }
        PieceKind::User => same(format!("https://{t}@h.example.test/x")),
        PieceKind::Password => same(format!("https://u:{t}@h.example.test/x")),
        PieceKind::Host => (
            format!("https://{t}.example.test/x"),
            Some(format!("{t}.example.test")),
        ),
        PieceKind::Tail => (format!("https://h.example.test/{t}?a=b"), None),
        PieceKind::PathSegment => same(format!("https://h.example.test/a/{t}/b")),
        PieceKind::PathParam => same(format!("https://h.example.test/a;v={t}/b")),
        PieceKind::QueryValue => same(format!("https://h.example.test/a?q={t}")),
        PieceKind::QueryPart => same(format!("https://h.example.test/a?{t}")),
        PieceKind::FragmentValue => same(format!("https://h.example.test/a#q={t}")),
        PieceKind::FragmentPart => same(format!("https://h.example.test/a#{t}")),
        PieceKind::ParamKey => same(format!("https://h.example.test/a?{t}=1")),
        PieceKind::UrlWhole => (format!("postgres://u:pa/{t}@db.example.test:5432/x"), None),
        PieceKind::PairKey => same(format!("{t}=1;b=2")),
        PieceKind::PairValue => same(format!("Server={t};Database=app")),
        PieceKind::MapEntry => same(format!("{{ host = {t}, port = 5432 }}")),
        PieceKind::JsonField => same(format!("{{\"host\": \"{t}\", \"port\": 5432}}")),
        PieceKind::BoundWhole => (deep, None),
        PieceKind::BoundToken => same(deep),
        PieceKind::Glued => same(format!("me@example.com{t}")),
    }
}

/// D15-3: the neutral rule pinned at every position, five tokens each,
/// under a neutral name: the piece is kept, by the decision and in the
/// file's reading, except a host and an address's tail, which no name
/// keeps alone.
#[test]
fn the_neutral_rule_holds_at_every_position() {
    for &kind in PieceKind::ALL {
        let expected = match kind {
            PieceKind::Host | PieceKind::Tail => false,
            PieceKind::Whole
            | PieceKind::Line
            | PieceKind::Blank
            | PieceKind::Phrase
            | PieceKind::User
            | PieceKind::Password
            | PieceKind::PathSegment
            | PieceKind::PathParam
            | PieceKind::QueryValue
            | PieceKind::QueryPart
            | PieceKind::FragmentValue
            | PieceKind::FragmentPart
            | PieceKind::ParamKey
            | PieceKind::UrlWhole
            | PieceKind::PairKey
            | PieceKind::PairValue
            | PieceKind::MapEntry
            | PieceKind::JsonField
            | PieceKind::BoundWhole
            | PieceKind::BoundToken
            | PieceKind::Glued => true,
        };
        for n in 0..5 {
            let (value, text) = neutral_sample(kind, n);
            let pieces: Vec<Piece> = value_pieces(&value)
                .into_iter()
                .chain(glued_pieces(&value))
                .filter(|piece| {
                    piece.kind == kind && text.as_ref().is_none_or(|t| &piece.text == t)
                })
                .collect();
            assert!(!pieces.is_empty(), "{kind:?}: no such piece in {value:?}");
            for piece in &pieces {
                assert_eq!(
                    keeps(Class::Neutral, piece, &piece.text, MIN_VALUE_CHARS),
                    expected,
                    "{kind:?}: {piece:?}"
                );
            }
            if expected && kind != PieceKind::Glued {
                let found = kept(".env", &format!("SOME_SETTING='{value}'\n"));
                assert!(
                    pieces.iter().any(|piece| found.contains(&piece.text)),
                    "{kind:?}: {value:?} gave {found:?}"
                );
            }
        }
    }
}

/// D15-6: a key that names a secret but is no name's characters (a `/`, a
/// `:`, an `@`, a blank, a dot) protects as a clean key does, in a pair and
/// in an inline map, under a neutral name.
#[test]
fn a_rough_key_protects_as_a_clean_key() {
    for name in [
        "aws/secret_key",
        "db:password",
        "smtp@pass",
        "db password",
        "db.password",
    ] {
        assert_eq!(class_of(name), Class::Secret, "{name}");
        for shape in [
            format!("{name}=Hunt3r2024;port=5432"),
            format!("{{ {name} = Hunt3r2024, port = 5432 }}"),
        ] {
            for outer in ["SOME_SETTING", "API_URL"] {
                let found = kept(".env", &format!("{outer}='{shape}'\n"));
                assert!(found.contains("Hunt3r2024"), "{outer}={shape}: {found:?}");
                let piece = value_pieces(&shape)
                    .into_iter()
                    .find(|piece| piece.text == "Hunt3r2024")
                    .unwrap();
                assert_eq!(piece.key.as_deref(), Some(name), "{shape}");
            }
        }
    }
}
