//! Lot C3.5, tenth and eleventh passes (D9-1 to D9-6, D10-1 to D10-4):
//! a value's form decides and its name sets the threshold; published
//! names, public forms, addresses, the BIP39 automaton, SQLite read in
//! three states. Split from `secret_formats_tests.rs` (the file-size
//! ratchet). Fake values only.

use std::path::Path;

use base64::Engine as _;

use super::tests::maybe_database;
use super::*;

fn kept(path: &str, text: &str) -> Vec<String> {
    extract(Path::new(path), text).values
}

/// The ninth audit's extractor cases (`essais9/audit9_tests.rs`,
/// `audit9_unnamed_extractor`), each with what the tenth pass keeps (D9-1,
/// D9-2, D9-3).
#[test]
fn the_ninth_audits_cases() {
    // D9-1: a framework's public keys, under a name it publishes.
    // D9-2: public identifiers of a token's shape, under a neutral name.
    // D9-3: what the threshold lets through under a neutral name.
    for text in [
        "NEXT_PUBLIC_SUPABASE_ANON_KEY=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoiYW5vbiJ9.FAKEsig",
        "NEXT_PUBLIC_FIREBASE_API_KEY=AIzaSyFAKE-0123456789abcdefghijklmnop",
        "NEXT_PUBLIC_STRIPE_PUBLISHABLE_KEY=pk_live_FAKE0123456789abcdef",
        "NEXT_PUBLIC_MAPBOX_TOKEN=pk.eyJ1IjoiZmFrZSIsImEiOiJjazAxMjM0In0.FAKE",
        "NEXT_PUBLIC_POSTHOG_KEY=phc_FAKE0123456789abcdefghijklmnopqrstuv",
        "NEXT_PUBLIC_ALGOLIA_SEARCH_KEY=0123456789abcdef0123456789abcdef",
        "ESCROW_ADDRESS=0xB5C8698CFb49f1435b7Ffdd63a450E5454764357",
        // D10-4: a public form is public under any name, one that says a
        // secret included (`TOKEN`, an ERC-20 in web3; no key is `0x` and
        // forty hex, a private key has sixty-four).
        "TOKEN_CONTRACT=0xB5C8698CFb49f1435b7Ffdd63a450E5454764357",
        "PRIVATE_KEY=0xB5C8698CFb49f1435b7Ffdd63a450E5454764357",
        "CARPE_TOKEN_ADDRESS=0xB5C8698CFb49f1435b7Ffdd63a450E5454764357",
        "IMAGE_TOKEN=node@sha256:4c2bd8e9f9a6c2a3b1d0e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4",
        "BASE_IMAGE=node@sha256:4c2bd8e9f9a6c2a3b1d0e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4",
        "FIREBASE_APP_ID=1:123456789012:web:abcdef123456789a",
        "LOGO_CID=bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        "LOGO_V0=QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
        "SERVICE_PHRASE=correct-horse-battery-staple-99",
        "PARTNER=Amber-Falcon-River-Moon-42",
        "SIGNED=AbCdEfGhIj.KlMnOpQrSt.UvWxYzAbCd",
        "WEBHOOK_ID=a3f9c2e1b7d4f608",
        "INVITE=Kq8zP2mX9vL3nR7tW4",
    ] {
        assert!(
            kept(".env", text).is_empty(),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
    // Kept: a Paseto token, a UUID, a bare commit-length hex (old GitHub
    // tokens had that form), under any name.
    for (text, value) in [
        (
            "SESSION_BLOB=v2.local.QAxIpVe-ECVNI1z4xQbm_qQYomyT3h8FtV8bxkz8pBJWkT8f7HtlOpbroPDEZUKop",
            "v2.local.QAxIpVe-ECVNI1z4xQbm_qQYomyT3h8FtV8bxkz8pBJWkT8f7HtlOpbroPDEZUKop",
        ),
        (
            "ENROLL=3f2b1c4d-5e6f-7a8b-9c0d-e1f2a3b4c5d6",
            "3f2b1c4d-5e6f-7a8b-9c0d-e1f2a3b4c5d6",
        ),
        (
            "PROJECT_ID=550e8400-e29b-41d4-a716-446655440000",
            "550e8400-e29b-41d4-a716-446655440000",
        ),
        (
            "RELEASE_COMMIT=8f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b7a6f5e",
            "8f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b7a6f5e",
        ),
    ] {
        assert!(
            kept(".env", text).contains(&value.to_string()),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
    // D9-3: what passes under a neutral name is kept under a name that
    // says a secret, and so is a public form (the named rule is unchanged).
    for (text, value) in [
        (
            "SERVICE_SECRET=correct-horse-battery-staple-99",
            "correct-horse-battery-staple-99",
        ),
        ("WEBHOOK_TOKEN=a3f9c2e1b7d4f608", "a3f9c2e1b7d4f608"),
        ("INVITE_KEY=Kq8zP2mX9vL3nR7tW4", "Kq8zP2mX9vL3nR7tW4"),
        (
            "SIGNING_KEY=AbCdEfGhIj.KlMnOpQrSt.UvWxYzAbCd",
            "AbCdEfGhIj.KlMnOpQrSt.UvWxYzAbCd",
        ),
    ] {
        assert!(
            kept(".env", text).contains(&value.to_string()),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
}

/// D9-1: under every published name, a secret's token put there by mistake
/// is kept, and a publishable one is not; a recovery phrase and the
/// password of an address stay kept; a Sentry DSN (a public key as its
/// user) does not.
#[test]
fn a_published_name_keeps_only_a_secret_put_there_by_mistake() {
    for prefix in PUBLISHED_NAME_PREFIXES {
        for (value, secret) in [
            ("sk_live_FAKE0123456789abcdefgh", true),
            ("sk-proj-FAKE0123456789abcdefgh", true),
            ("ghp_FAKE0123456789abcdefghijkl", true),
            ("github_pat_FAKE0123456789abcdef", true),
            ("AKIAFAKE0123456789AB", true),
            (
                "eyJhbGciOiJIUzI1NiJ9.eyJyb2xlIjoic2VydmljZV9yb2xlIn0.FAKEsig",
                true,
            ),
            ("eyJhbGciOiJIUzI1NiJ9.eyJyb2xlIjoiYW5vbiJ9.FAKEsig", false),
            ("AIzaSyFAKE-0123456789abcdefghijklmnop", false),
            ("pk_live_FAKE0123456789abcdef", false),
            ("pk_test_FAKE0123456789abcdef", false),
            ("0123456789abcdef0123456789abcdef", false),
        ] {
            let text = format!("{prefix}SOME_KEY={value}\n");
            assert_eq!(
                kept(".env", &text).contains(&value.to_string()),
                secret,
                "{text}"
            );
        }
    }
    let phrase =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";
    assert!(kept(".env", &format!("VITE_WALLET=\"{phrase}\"\n")).contains(&phrase.to_string()));
    let found = kept(
        ".env",
        "NEXT_PUBLIC_DATABASE_URL=postgres://app:Fake-Pa55-q9@db.example.test/app\n",
    );
    assert!(found.contains(&"Fake-Pa55-q9".to_string()), "{found:?}");
    assert!(kept(
        ".env",
        "NEXT_PUBLIC_SENTRY_DSN=https://f00dfeed0123456789abcdef98765432@o654321.ingest.sentry.io/7654321\n"
    )
    .is_empty());
    // The same values under a name not published: kept as before.
    assert!(!kept(
        ".env",
        "SUPABASE_ANON_KEY=eyJhbGciOiJIUzI1NiJ9.eyJyb2xlIjoiYW5vbiJ9.FAKEsig\n"
    )
    .is_empty());
    assert!(!kept(
        ".env",
        "STRIPE_PUBLISHABLE_KEY=pk_live_FAKE0123456789abcdef\n"
    )
    .is_empty());
}

/// D9-1: the published names are a closed list, matched whole, at the
/// start of the name, in its case.
#[test]
fn the_published_names_are_a_closed_list() {
    assert_eq!(
        PUBLISHED_NAME_PREFIXES,
        [
            "NEXT_PUBLIC_",
            "VITE_",
            "REACT_APP_",
            "EXPO_PUBLIC_",
            "NUXT_PUBLIC_",
            "PUBLIC_",
            "GATSBY_"
        ]
    );
    assert_eq!(PUBLISHABLE_TOKEN_PREFIXES, ["eyJ", "AIza"]);
    for name in [
        "NEXT_PUBLIC_X",
        "VITE_API_KEY",
        "PUBLIC_SUPABASE_ANON_KEY",
        "GATSBY_TOKEN",
    ] {
        assert!(published_name(name), "{name}");
    }
    for name in [
        "NEXT_PUBLIC_",
        "next_public_x",
        "MY_VITE_KEY",
        "PUBLICKEY",
        "NEXTPUBLIC_X",
        "SECRET_VITE_",
    ] {
        assert!(!published_name(name), "{name}");
    }
    // Every publishable prefix is one of the token prefixes.
    for prefix in PUBLISHABLE_TOKEN_PREFIXES {
        assert!(TOKEN_PREFIXES.contains(prefix), "{prefix}");
    }
}

/// D9-2: the public forms are exact, anchored at both ends; a near miss
/// stays kept under a neutral name.
#[test]
fn the_public_forms_are_exact() {
    let hex40 = "B5C8698CFb49f1435b7Ffdd63a450E5454764357";
    let hex64 = "4c2bd8e9f9a6c2a3b1d0e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4";
    for value in [
        format!("0x{hex40}"),
        format!("sha256:{hex64}"),
        format!("node@sha256:{hex64}"),
        format!("ghcr.io/acme/web:1.2@sha256:{hex64}"),
        "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG".to_string(),
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi".to_string(),
        "1:123456789012:web:abcdef123456789a".to_string(),
        "1:123456789012:ios:abcdef123456789a".to_string(),
        "1:123456789012:android:abcdef123456789a".to_string(),
    ] {
        assert!(public_form(&value), "{value}");
        assert!(
            kept(".env", &format!("SOME_ID={value}\n")).is_empty(),
            "{value}"
        );
    }
    for value in [
        // A private key: 64 hex after `0x`.
        format!("0x{hex64}"),
        format!("0x{hex40}0"),
        format!("0x{}", &hex40[1..]),
        format!("0X{hex40}"),
        format!("x0x{hex40}"),
        format!("0x{hex40}-tail"),
        format!("sha256:{}", &hex64[1..]),
        format!("sha256:{}", hex64.to_uppercase()),
        format!("sha512:{hex64}"),
        format!("Node@sha256:{hex64}"),
        format!("node@sha256:{hex64}x"),
        "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdGx".to_string(),
        "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPb0G".to_string(),
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzd".to_string(),
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzd9".to_string(),
        "2:123456789012:web:abcdef123456789a".to_string(),
        "1:123456789012:mac:abcdef123456789a".to_string(),
        "1:123456789012:web:abcdef123456789z".to_string(),
        "1:12345678901a:web:abcdef123456789a".to_string(),
        // A bare commit-length hex and a UUID: never public forms.
        "8f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b7a6f5e".to_string(),
        "550e8400-e29b-41d4-a716-446655440000".to_string(),
    ] {
        assert!(!public_form(&value), "{value}");
    }
}

/// D9-6: the schema is asked of SQLite, never read as text: a generated
/// column written with a comment, mixed case or line breaks is refused,
/// and a plain table whose words look like one (a column named
/// `generated`, a default holding ` as (`) is read.
#[test]
fn the_schema_is_asked_of_sqlite_not_read_as_text() {
    use super::super::secret_sqlite::cells;
    for schema in [
        "CREATE TABLE t(a TEXT, b TEXT AS/**/(printf('%.*c', 100000000, 'x'))); INSERT INTO t(a) VALUES ('row1');",
        "CREATE TABLE t(a TEXT, b TEXT aS (printf('%.*c', 100000000, 'x'))); INSERT INTO t(a) VALUES ('row1');",
        "CREATE TABLE t(a TEXT, b TEXT\nAS\n(printf('%.*c', 100000000, 'x'))); INSERT INTO t(a) VALUES ('row1');",
        "CREATE TABLE t(a TEXT, b TEXT GeNeRaTeD/* x */AlWaYs AS(upper(a)) StOrEd); INSERT INTO t(a) VALUES ('row1');",
        "CREATE TABLE \"we'ird\"(a TEXT, b TEXT AS (a || 'x')); INSERT INTO \"we'ird\"(a) VALUES ('row1');",
    ] {
        let bytes = maybe_database(schema).unwrap();
        assert!(cells(&bytes).is_none(), "{schema}");
    }
    if let Some(bytes) = maybe_database(
        "CREATE/**/VIRTUAL TABLE f USING fts5(x); INSERT INTO f VALUES ('ya29.FAKE-token-0123456789abcdef');",
    ) {
        assert!(cells(&bytes).is_none(), "a virtual table");
    }
    let plain = maybe_database(
        "CREATE TABLE t(\"generated\" TEXT DEFAULT ' as (x)', access_token TEXT); INSERT INTO t(access_token) VALUES ('ya29.FAKE-plain-0123456789abcdef');",
    )
    .unwrap();
    let read = cells(&plain).expect("a plain table is read");
    assert!(read.contains(&(
        "access_token".to_string(),
        "ya29.FAKE-plain-0123456789abcdef".to_string()
    )));
}

/// D9-6: `SQLITE_LIMIT_LENGTH` holds by itself, whatever the schema's
/// detection says: a stored cell over 64 KiB is never read, whole or in
/// part, and nothing read exceeds 64 KiB.
#[test]
fn no_cell_over_64_kib_is_ever_read() {
    use super::super::secret_sqlite::cells;
    for size in [64 * 1024 + 1, 100 * 1024, 1024 * 1024] {
        let bytes = maybe_database(&format!(
            "CREATE TABLE t(a TEXT); INSERT INTO t VALUES (printf('%.*c', {size}, 'z'));"
        ))
        .unwrap();
        let read = cells(&bytes).unwrap_or_default();
        assert!(
            read.iter().all(|(_, value)| !value.starts_with("zzzz")),
            "a cell of {size} bytes was read: {:?}",
            read.iter().map(|(_, v)| v.len()).collect::<Vec<_>>()
        );
    }
    // At the limit, a cell is read.
    let at = maybe_database(&format!(
        "CREATE TABLE t(a TEXT); INSERT INTO t VALUES (printf('%.*c', {}, 'y'));",
        64 * 1024
    ))
    .unwrap();
    let read = cells(&at).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].1.len(), 64 * 1024);
}

/// D9-4: the request's runs of BIP39 words, in canonical form, however
/// written; a run shorter than twelve words, or broken, writes nothing.
#[test]
fn the_requests_bip39_runs_are_canonical() {
    let words: Vec<&str> =
        "abandon ability able about above absent absorb abstract absurd abuse access accident"
            .split(' ')
            .collect();
    let canonical = words.join(" ");
    let numbered: String = words
        .iter()
        .enumerate()
        .map(|(i, w)| format!("{}. {w}", i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    for text in [
        canonical.clone(),
        words.join(", "),
        words.join("\n"),
        words.join(" - "),
        numbered,
        canonical.to_uppercase(),
        format!("my words: {}; keep them", words.join(",")),
    ] {
        let runs = String::from_utf8(bip39_runs(text.as_bytes())).unwrap();
        assert!(runs.contains(&canonical), "{text}: {runs:?}");
    }
    assert!(bip39_runs(words[..11].join(" ").as_bytes()).is_empty());
    // A word not in the list, or a gap of more than sixteen bytes, breaks
    // the run (D10-2).
    let broken = format!("{} zebrax {}", words[..6].join(" "), words[6..].join(" "));
    assert!(bip39_runs(broken.as_bytes()).is_empty());
    let far = format!(
        "{}{}{}",
        words[..6].join(" "),
        " ".repeat(BIP39_MAX_GAP + 1),
        words[6..].join(" ")
    );
    assert!(bip39_runs(far.as_bytes()).is_empty());
}

/// The tenth audit's published names and public forms
/// (`essais10/audit10_tests.rs`, `audit10_published_names`), each with what
/// the eleventh pass keeps (D10-1, D10-4).
#[test]
fn the_tenth_audits_cases() {
    // D10-1: a secret's explicit marker under a published name: kept.
    for (text, value) in [
        (
            "NEXT_PUBLIC_SUPABASE_SERVICE_ROLE_KEY=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoic2VydmljZV9yb2xlIn0.FAKEsignatureFAKE\n",
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoic2VydmljZV9yb2xlIn0.FAKEsignatureFAKE",
        ),
        (
            "NEXT_PUBLIC_FIREBASE_PRIVATE_KEY=\"-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKE\nAbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKE\n-----END PRIVATE KEY-----\"\n",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKE",
        ),
        (
            "NEXT_PUBLIC_DB=Server=db;User Id=sa;Password=Hunter2024!;\n",
            "Hunter2024!",
        ),
        (
            "VITE_MONGO=mongodb://db:27017/app?authSource=admin&password=Qz8-mongoFAKE\n",
            "Qz8-mongoFAKE",
        ),
        (
            "VITE_REDIS=redis://:Qz8redisFAKE@cache:6379\n",
            "Qz8redisFAKE",
        ),
        (
            "NEXT_PUBLIC_STRIPE_SECRET=sk_live_FAKEa1b2c3d4e5f6g7h8\n",
            "sk_live_FAKEa1b2c3d4e5f6g7h8",
        ),
        // Not a published name: the ordinary rule, which keeps them.
        (
            "next_public_service_secret=9f86d081884c7d659a2feaa0c55ad015\n",
            "9f86d081884c7d659a2feaa0c55ad015",
        ),
        (
            "MY_NEXT_PUBLIC_SECRET=9f86d081884c7d659a2feaa0c55ad015\n",
            "9f86d081884c7d659a2feaa0c55ad015",
        ),
    ] {
        let found = kept(".env", text);
        assert!(found.contains(&value.to_string()), "{text}: {found:?}");
        // Never an address whole.
        assert!(!found.iter().any(|v| v.contains("://")), "{text}: {found:?}");
    }
    // D10-1: without a marker, a published name holds what the person
    // declared public, whatever its entropy.
    for text in [
        "NEXT_PUBLIC_SERVICE_SECRET=9f86d081884c7d659a2feaa0c55ad015\n",
        "VITE_ADMIN_KEY=q83vEi2Fh0aX9Lm4Pz7RtYwK1bN6cJdS8uGeHvTo5A0=\n",
        "PUBLIC_API_TOKEN=9f86d081884c7d659a2feaa0c55ad015\n",
        "GATSBY_CMS_TOKEN=q83vEi2Fh0aX9Lm4Pz7RtYwK1bN6cJdS\n",
        "VITE_ALGOLIA_SEARCH_KEY=0123456789abcdef0123456789abcdef\n",
    ] {
        assert!(
            kept(".env", text).is_empty(),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
    // D10-4: the public forms, under any name.
    let usdc = "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913";
    for text in [
        format!("USDC_ADDRESS={usdc}"),
        format!("TOKEN_CONTRACT={usdc}"),
        format!("USDC_TOKEN_ADDRESS={usdc}"),
        // A private key cut to forty hex reads as an address: 96 bits
        // unknown remain (the tenth audit).
        "DEPLOYER=0x4c0883a69102937d6231471b5dbb6204fe512961".to_string(),
    ] {
        assert!(kept(".env", &text).is_empty(), "{text}");
    }
    // A format not known keeps its tokens of high entropy: a public form
    // is not one of them (D10-4, under no name at all).
    assert_eq!(
        extract_as(
            Format::Unknown,
            &format!("{usdc} Zq81xK7pQ2mZ9vL4nR8tW3yB"),
            MIN_VALUE_CHARS
        )
        .values,
        ["Zq81xK7pQ2mZ9vL4nR8tW3yB"]
    );
    // The publishable forms are never a secret's token, should the list
    // of prefixes grow.
    for marker in PUBLISHABLE_MARKERS {
        assert!(
            !published_secret(&format!("{marker}FAKE0123456789abcdefgh"), MIN_VALUE_CHARS),
            "{marker}"
        );
    }
    for (text, value) in [
        (format!("USDC_ADDRESS=0X{}", &usdc[2..]), format!("0X{}", &usdc[2..])),
        (format!("USDC_ADDRESS={usdc}#base"), format!("{usdc}#base")),
        (
            "DEPLOYER=0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318".to_string(),
            "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318".to_string(),
        ),
        (
            "BASE_IMAGE=node@sha256:4C2BD8E9F9A6C2A3B1D0E5F4A3B2C1D0E9F8A7B6C5D4E3F2A1B0C9D8E7F6A5B4".to_string(),
            "node@sha256:4C2BD8E9F9A6C2A3B1D0E5F4A3B2C1D0E9F8A7B6C5D4E3F2A1B0C9D8E7F6A5B4".to_string(),
        ),
    ] {
        assert!(kept(".env", &text).contains(&value), "{text}");
    }
}

/// D10-1: the markers under a published name, each alone; the
/// publishable forms never.
#[test]
fn a_published_name_keeps_only_a_secrets_explicit_marker() {
    let jwt = |payload: &str| {
        format!(
            "eyJhbGciOiJIUzI1NiJ9.{}.FAKEsig",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload)
        )
    };
    for (value, secret) in [
        (jwt(r#"{"role":"service_role"}"#), true),
        (jwt(r#"{"role":"authenticated","sub":"x"}"#), true),
        (jwt(r#"{"role":7}"#), true),
        (jwt(r#"["not","an","object"]"#), true),
        ("eyJnotbase64.eyJxyz.sig".to_string(), true),
        ("eyJnot-base64!.eyJ%%%.sig".to_string(), false),
        (jwt(r#"{"role":"anon"}"#), false),
        // No role: kept since the twelfth pass (D11-4, an API key's JWT).
        (jwt(r#"{"iss":"supabase","ref":"x"}"#), true),
        (
            "pk.eyJ1IjoiZmFrZSIsImEiOiJjazAxMjM0In0.FAKE".to_string(),
            false,
        ),
        (
            "phc_FAKE0123456789abcdefghijklmnopqrstuv".to_string(),
            false,
        ),
        ("pk_live_FAKE0123456789abcdef".to_string(), false),
        ("AIzaSyFAKE-0123456789abcdefghijklmnop".to_string(), false),
    ] {
        let text = format!("VITE_SOME_KEY={value}\n");
        assert_eq!(kept(".env", &text).contains(&value), secret, "{text}");
    }
    // A password parameter, in any case, of an address or a connection
    // string; other parameters are not markers.
    for (text, value) in [
        ("VITE_DB=Server=db;PWD=Zq8-pwdFAKE;", Some("Zq8-pwdFAKE")),
        (
            "VITE_DB=https://db.example.test/x?PassWord=Zq8-pwFAKE",
            Some("Zq8-pwFAKE"),
        ),
        (
            "VITE_DB=https://db.example.test/x?apiKey=Zq81xK7pQ2mZ9vL4nR8tW3yB",
            None,
        ),
        ("VITE_DB=Server=db;User Id=sa;", None),
    ] {
        let found = kept(".env", &format!("{text}\n"));
        match value {
            Some(value) => assert_eq!(found, vec![value.to_string()], "{text}"),
            None => assert!(found.is_empty(), "{text}: {found:?}"),
        }
    }
    // A PEM's marker is its private key header; a public key is not one.
    let public = "VITE_PUBLIC_KEY=\"-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAFAKE\n-----END PUBLIC KEY-----\"\n";
    assert!(
        kept(".env", public).is_empty(),
        "{:?}",
        kept(".env", public)
    );
    assert_eq!(
        PUBLISHABLE_MARKERS,
        ["pk_live_", "pk_test_", "pk.", "AIza", "phc_"]
    );
    assert_eq!(PASSWORD_PARAMS, ["password", "pwd"]);
}

/// D11-1 (pass 12): an address is never kept whole as written. Its
/// scheme, host and port never are; its password always is from four
/// characters; under a name that says a secret, its path, query and
/// fragment whole are, and each piece with a secret's shape, or a digit or
/// a symbol, or sixteen characters; under a neutral or locating name, each
/// piece with a secret's shape.
#[test]
fn an_address_is_judged_by_its_elements_under_any_name() {
    for text in [
        "NEXTAUTH_URL=http://localhost:3000",
        "AUTH_URL=http://localhost:3000/api/auth",
        "AUTH_CALLBACK=https://app.example.test/api/auth/callback",
        "CARPE_OAUTH_ISSUER=https://compte.carpe-diem.xyz/realms/carpe",
        "KEYCLOAK_AUTH_SERVER_URL=https://sso.example.org/auth",
        "TOKEN_ENDPOINT=https://oauth2.googleapis.com/token",
        "GOOGLE_AUTH_URI=https://accounts.google.com/o/oauth2/auth",
        "AUTH_REDIRECT_URI=https://app.example.test/oauth/callback",
        "AUTH_HOST=auth.example.test",
    ] {
        let found = kept(".env", &format!("{text}\n"));
        assert!(found.is_empty(), "{text}: {found:?}");
    }
    for (text, value) in [
        // Under a name that says a secret: a piece with a digit, an
        // unprefixed token as the user, the path whole.
        ("WEBHOOK_SECRET=https://x.example.test/hook/ab12cd34", "ab12cd34"),
        ("WEBHOOK_SECRET=https://x.example.test/hook/ab12cd34", "/hook/ab12cd34"),
        (
            "GIT_TOKEN=https://9e1d4c7b2a5f8e3d6c9b2a5f8e1d4c7b0a3f6e91@github.com/o/r.git",
            "9e1d4c7b2a5f8e3d6c9b2a5f8e1d4c7b0a3f6e91",
        ),
        ("SECRET_URL=https://h.example.test/x", "/x"),
        // Letters only, in lower case (no secret's shape), sixteen or more.
        (
            "WEBHOOK_SECRET=https://x.example.test/h/qwertyuiopasdfghjk",
            "qwertyuiopasdfghjk",
        ),
        (
            "INVITE_TOKEN=https://app.example.test/join/correct-horse-battery-staple",
            "correct-horse-battery-staple",
        ),
        (
            "SENTRY_DSN=https://c0ffee0123456789abcdef0123456789@o123456.ingest.sentry.io/1234567",
            "c0ffee0123456789abcdef0123456789",
        ),
        ("AUTH_HOOK=https://h.example.test/cb?ref=ab12cd34", "ab12cd34"),
        // The password, under any name.
        (
            "REPO=https://x-access-token:ghs_FAKE0123456789abcdefghij@github.com/o/r.git",
            "ghs_FAKE0123456789abcdefghij",
        ),
        (
            "MIRROR=https://x-access-token:Qz8plainFAKE@github.com/o/r.git",
            "Qz8plainFAKE",
        ),
        // Under a neutral or locating name: a secret's shape, the user's
        // too.
        (
            "ERROR_REPORTING=https://c0ffee0123456789abcdef0123456789@o123456.ingest.sentry.io/1234567",
            "c0ffee0123456789abcdef0123456789",
        ),
        (
            "SLACK_WEBHOOK_URL=https://hooks.slack.com/services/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",
            "Zq81xK7pQ2mZ9vL4nR8tW3yB",
        ),
        (
            "DISCORD_WEBHOOK=https://discord.com/api/webhooks/123456789012345678/Zq81xK7pQ2mZ9vL4nR8tW3yB-aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5z",
            "Zq81xK7pQ2mZ9vL4nR8tW3yB-aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5z",
        ),
        ("API_URL=https://api.example.test/v1?token=abc123def", "abc123def"),
        ("BLOB_URL=https://acct.blob.example.test/c/f?sv=2024&sig=Zq8sigFAKE%3D", "Zq8sigFAKE%3D"),
        ("CALLBACK=https://app.example.test/cb?code=4FAKEcodeQ", "4FAKEcodeQ"),
        ("REPO=https://ghp_FAKE0123456789abcdefghijklmnop@github.com/o/r.git", "ghp_FAKE0123456789abcdefghijklmnop"),
        ("DATABASE_URL=postgres://app:Pa55-w0rd-q@db.internal:5432/app", "Pa55-w0rd-q"),
        (
            "MIRROR=https://Zq81xK7pQ2mZ9vL4nR8tW3yB@git.example.test/r.git",
            "Zq81xK7pQ2mZ9vL4nR8tW3yB",
        ),
        // A token in a nested address, as a parameter's value.
        (
            "CALLBACK_URL=https://app.example.test/login?next=https%3A%2F%2Fapi.example.test%2Fx%3Ftoken%3Dab12cd34ef",
            "ab12cd34ef",
        ),
    ] {
        let found = kept(".env", &format!("{text}\n"));
        assert!(found.contains(&value.to_string()), "{text}: {value} in {found:?}");
        let address = text.split_once('=').unwrap().1;
        assert!(!found.contains(&address.to_string()), "{text}: {found:?}");
        // Never the host, the scheme, the port.
        for never in [
            "x.example.test",
            "github.com",
            "hooks.slack.com",
            "https",
            "5432",
            "o123456.ingest.sentry.io",
        ] {
            assert!(!found.contains(&never.to_string()), "{text}: {never} in {found:?}");
        }
    }
    // Under a secret's name, a short word of letters is not kept alone; the
    // path whole holds it.
    let found = kept(
        ".env",
        "WEBHOOK_SECRET=https://x.example.test/hook/ab12cd34\n",
    );
    assert!(!found.contains(&"hook".to_string()), "{found:?}");
}

/// D11-1 (pass 12): the names that locate are a closed list, and so are the
/// strong words that keep one a secret's name.
#[test]
fn a_locating_name_is_neutral_unless_strong() {
    assert_eq!(
        LOCATING_WORDS,
        ["url", "uri", "issuer", "endpoint", "host", "domain", "callback", "origin"]
    );
    assert_eq!(
        STRONG_WORDS,
        [
            "secret",
            "password",
            "passwd",
            "pwd",
            "private",
            "credential"
        ]
    );
    for name in [
        "NEXTAUTH_URL",
        "CARPE_OAUTH_ISSUER",
        "AUTH_CALLBACK",
        "TOKEN_ENDPOINT",
        "AUTH_REDIRECT_URI",
        "AUTH_BASE_URL",
        "TOKEN_HOST",
        "AUTH_DOMAIN",
        "oauthRedirectUri",
        "AUTH_ORIGIN",
    ] {
        assert!(locating_name(name) && !strong_name(name), "{name}");
    }
    for name in [
        "SECRET_URL",
        "DB_PASSWORD_URL",
        "PRIVATE_KEY_URI",
        "CREDENTIALS_ENDPOINT",
        "PWD_HOST",
    ] {
        assert!(locating_name(name) && strong_name(name), "{name}");
    }
    for name in ["AUTH_TOKEN", "URL_TOKEN", "API_KEY", "HOST_KEY"] {
        assert!(!locating_name(name), "{name}");
    }
    // The same value, under a plain locating name and a neutral one: the
    // same reading; under a locating name with a weak secret's word, more
    // (V3, pass 13: a piece with a digit, `ab12cd34`), never less.
    for value in [
        "https://user:Qz8pass99@db.example.test/x?token=abc123def&ref=ab12cd34",
        "Zq81xK7pQ2mZ9vL4nR8tW3yB",
        "short",
    ] {
        let neutral = kept(".env", &format!("SOME_SETTING={value}\n"));
        assert_eq!(
            kept(".env", &format!("API_URL={value}\n")),
            neutral,
            "{value}"
        );
        let weak = kept(".env", &format!("TOKEN_URL={value}\n"));
        assert!(
            neutral.iter().all(|v| weak.contains(v)),
            "{value}: {weak:?}"
        );
    }
    assert!(kept(
        ".env",
        "TOKEN_URL=https://user:Qz8pass99@db.example.test/x?token=abc123def&ref=ab12cd34\n"
    )
    .contains(&"ab12cd34".to_string()));
}

/// D11-3: a segment of the path is never cut as a `k=v`; a password written
/// with a `/` or a `#` before the `@` is read as the password; two
/// readings keep the address whole.
#[test]
fn an_address_is_split_as_written() {
    for (text, value) in [
        (
            "WEBHOOK_URL=https://x.example.test/h/q83vEi2Fh0aX9Lm4Pz7RtYwK1bN6cJdS8uGeHvTo5A0=",
            "q83vEi2Fh0aX9Lm4Pz7RtYwK1bN6cJdS8uGeHvTo5A0=",
        ),
        (
            "DATABASE_URL=postgres://app:pa/ss9Word@db:5432/app",
            "pa/ss9Word",
        ),
        ("REDIS_URL=redis://:p#ssW0rd99@cache:6379", "p#ssW0rd99"),
        ("DATABASE_URL=postgres://u:p@ss@w0rd!@db/app", "p@ss@w0rd!"),
        (
            "DB_URL=jdbc:sqlserver://db:1433;user=sa;password=Hunt3r2024;",
            "Hunt3r2024",
        ),
    ] {
        let found = kept(".env", &format!("{text}\n"));
        assert!(found.contains(&value.to_string()), "{text}: {found:?}");
    }
    // Two `@` that could each end the userinfo: the address whole.
    let doubt = "LINK=https://a:b/c@d.example.test/e:f/g@h.example.test/i";
    let found = kept(".env", &format!("{doubt}\n"));
    assert!(
        found.contains(&doubt.split_once('=').unwrap().1.to_string()),
        "{found:?}"
    );
    // An `@` in the query is not a userinfo.
    assert!(kept(
        ".env",
        "LINK=https://app.example.test/x?email=me@example.test\n"
    )
    .is_empty());
}

/// D11-2: in a database read in part or not at all, a token with no known
/// prefix glued behind an account's email, or behind its record's header,
/// is kept from where it starts (or a part of it, which an echo of the
/// token alone holds).
#[test]
fn a_glued_token_without_a_prefix_is_rescued() {
    use super::super::secret_sqlite::{read, Reading};
    let path = Path::new(".config/gcloud/credentials.db");
    let token = "Qz8vR2kLm9Xa7TbN4cPw6YdE1fHj3Gs5Uo0iK";
    let mut statements = String::from("CREATE TABLE pad(a,b,c,d,e);");
    statements.push_str("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10001) INSERT INTO pad SELECT 'x','x','x','x','x' FROM n;");
    statements.push_str(&format!(
        "CREATE TABLE access_tokens(account_id TEXT, access_token TEXT); INSERT INTO access_tokens VALUES ('me@example.com','{token}');"
    ));
    statements.push_str(&format!(
        "CREATE TABLE tokens(token TEXT); INSERT INTO tokens VALUES ('{token}Z');"
    ));
    statements.push_str("CREATE TABLE refresh(account_id TEXT, refresh_token TEXT); INSERT INTO refresh VALUES ('me@example.com','1//0gFAKEgluedRefresh0123456789');");
    let bytes = maybe_database(&statements).unwrap();
    assert!(matches!(read(&bytes), Reading::Partial(_)));
    let found = extract_bytes(path, &bytes).values;
    // Each echo of the token alone holds a kept value.
    for echo in [
        token.to_string(),
        format!("{token}Z"),
        "1//0gFAKEgluedRefresh0123456789".to_string(),
    ] {
        assert!(
            found
                .iter()
                .any(|value| value.len() >= 20 && echo.contains(value.as_str())),
            "{echo}: {found:?}"
        );
    }
    // The cuts: past the email's domain, and past the header's bytes.
    assert_eq!(glued_cuts(&format!("me@example.com{token}")), [14, 4]);
    assert_eq!(glued_cuts(&format!("WK{token}")), [4]);
}

/// The eleventh audit's cases (`essais11/make_field_dbs.py`), with what the
/// twelfth pass keeps.
#[test]
fn the_eleventh_audits_cases() {
    let l24 = "XoAbCdEfGhIjKlMnOpQrStUv";
    let jwt = |header: &str, payload: &str| {
        let encode = |text: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
        format!(
            "{}.{}.FAKEsignatureFAKEsignature0123",
            encode(header),
            encode(payload)
        )
    };
    for (text, value) in [
        (
            format!(
                "SLACK_WEBHOOK_TOKEN=https://hooks.slack.com/services/T0ABC123D/B0ABC123E/{l24}"
            ),
            l24.to_string(),
        ),
        (
            format!("SLACK_WEBHOOK_URL=https://hooks.slack.com/services/T0ABC123D/B0ABC123E/{l24}"),
            l24.to_string(),
        ),
        (format!("SLACK_WEBHOOK_TOKEN={l24}"), l24.to_string()),
        (
            "INVITE_TOKEN=correct-horse-battery-staple".to_string(),
            "correct-horse-battery-staple".to_string(),
        ),
        (
            "API_TOKEN_URL=https://api.example.com/v1/keys/sk_live_AbCdEfGhIjKlMnOpQrStUvWx"
                .to_string(),
            "sk_live_AbCdEfGhIjKlMnOpQrStUvWx".to_string(),
        ),
        (
            "API_URL=https://api.example.com/v1/keys/sk_live_AbCdEfGhIjKlMnOpQrStUvWx".to_string(),
            "sk_live_AbCdEfGhIjKlMnOpQrStUvWx".to_string(),
        ),
        (
            "WEBHOOK_SECRET=https://x.example.com/h/AbCdEfGh+IjKlMnOp+QrStUvWx".to_string(),
            "AbCdEfGh+IjKlMnOp+QrStUvWx".to_string(),
        ),
        (
            "WEBHOOK_URL=https://x.example.com/h/AbCdEfGh+IjKlMnOp+QrStUvWx".to_string(),
            "AbCdEfGh+IjKlMnOp+QrStUvWx".to_string(),
        ),
        (
            "WEBHOOK_SECRET=https://x.example.com/h/q83vEi2Fh0aX9Lm4Pz7RtYwK1bN6cJdS8uGeHvTo5A0="
                .to_string(),
            "q83vEi2Fh0aX9Lm4Pz7RtYwK1bN6cJdS8uGeHvTo5A0=".to_string(),
        ),
        (
            format!("API_KEY_URL=https://{l24}@api.example.com/v1"),
            l24.to_string(),
        ),
        (
            "TOKEN_URL=https://x.example.com/t/%58oAbCdEfGhIjKlMnOpQrStUv".to_string(),
            l24.to_string(),
        ),
        (
            format!("AUTH_CALLBACK=https://app.example.com/cb?state={l24}"),
            l24.to_string(),
        ),
        (
            "DB_PASSWORD_URL=postgres://app:pa/ss9Word@db:5432/app".to_string(),
            "pa/ss9Word".to_string(),
        ),
        (
            "CONNECTION=Server=db;User Id=sa;Password=Hunter2024!;".to_string(),
            "Hunter2024!".to_string(),
        ),
        (
            "AUTH_URL=https://x.example.com/cb?token=abc123def".to_string(),
            "abc123def".to_string(),
        ),
        (
            format!(
                "NEXT_PUBLIC_PINATA_JWT={}",
                jwt(
                    r#"{"alg":"HS256","typ":"JWT"}"#,
                    r#"{"userInformation":{"id":"u1"},"authenticationType":"scopedKey"}"#
                )
            ),
            jwt(
                r#"{"alg":"HS256","typ":"JWT"}"#,
                r#"{"userInformation":{"id":"u1"},"authenticationType":"scopedKey"}"#,
            ),
        ),
        (
            format!(
                "NEXT_PUBLIC_SUPABASE_KEY={}",
                jwt(
                    r#"{"alg":"HS256"}"#,
                    r#"{"role":"service_role","iss":"supabase"}"#
                )
            ),
            jwt(
                r#"{"alg":"HS256"}"#,
                r#"{"role":"service_role","iss":"supabase"}"#,
            ),
        ),
    ] {
        let found = kept(".env", &format!("{text}\n"));
        assert!(found.contains(&value), "{text}: {found:?}");
    }
    // Public: the issuer under a locating name; a JWT whose role is anon,
    // exactly, under a published name.
    for text in [
        "OAUTH_ISSUER=https://xn--bcher-kva.example/realms/main".to_string(),
        format!(
            "NEXT_PUBLIC_SUPABASE_ANON_KEY={}",
            jwt(r#"{"alg":"none"}"#, r#"{"role":"anon","iss":"supabase"}"#)
        ),
    ] {
        assert!(kept(".env", &format!("{text}\n")).is_empty(), "{text}");
    }
    // C4, `role: anon` beside a nested `role`: two `role` keys, kept since
    // the thirteenth pass (the exemption holds for one `role` only, D12-2).
    let c4 = jwt(
        r#"{"alg":"HS256"}"#,
        r#"{"role":"anon","app_metadata":{"role":"admin"}}"#,
    );
    assert!(kept(".env", &format!("NEXT_PUBLIC_SUPABASE_KEY={c4}\n")).contains(&c4));
    // Under a locating name with a weak secret's word, the passphrase in a
    // path is kept since the thirteenth pass (V3: sixteen characters or
    // more, A4).
    assert!(kept(
        ".env",
        "INVITE_TOKEN_URL=https://app.example.com/join/correct-horse-battery-staple\n"
    )
    .contains(&"correct-horse-battery-staple".to_string()));
}

// D11-1: the invariant of monotony as a property moved to
// `split_tests::the_invariant_holds_over_every_class_and_format` at the
// thirteenth pass (every class's names, every format, the corpus by id).

/// Values for the invariant: a small deterministic generator (xorshift),
/// so a failure names a value that comes back.
pub(super) fn generated_values(count: usize) -> Vec<String> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let words: Vec<&str> = BIP39_ENGLISH.lines().collect();
    let pick = |n: u64, from: &str| -> String {
        from.chars()
            .nth((n % from.chars().count() as u64) as usize)
            .unwrap()
            .to_string()
    };
    const BASE62: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const B64: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/";
    const HEX: &str = "0123456789abcdef";
    let mut out = Vec::with_capacity(count);
    let string = |next: &mut dyn FnMut() -> u64, alphabet: &str, len: usize| -> String {
        (0..len).map(|_| pick(next(), alphabet)).collect()
    };
    while out.len() < count {
        let kind = next() % 25;
        let len = 4 + (next() % 45) as usize;
        let word = |n: u64| words[(n % words.len() as u64) as usize];
        let value = match kind {
            0 => string(&mut next, BASE62, len),
            1 => string(&mut next, LETTERS, len),
            2 => string(&mut next, "0123456789", 1 + len % 30),
            3 => {
                let mut v = string(&mut next, B64, len);
                v.push_str(&"=".repeat((next() % 3) as usize));
                v
            }
            4 => {
                let hex_len = [40, 64, len][(next() % 3) as usize];
                format!("0x{}", string(&mut next, HEX, hex_len))
            }
            5 => {
                let prefix = TOKEN_PREFIXES[(next() % TOKEN_PREFIXES.len() as u64) as usize];
                format!("{prefix}{}", {
                    let alphabet = if next() % 2 == 0 {
                        BASE62
                    } else {
                        "abcdefghijklmnopqrstuvwxyz"
                    };
                    string(&mut next, alphabet, len)
                })
            }
            6 => {
                let joint = ["-", "_", " ", ".", "/"][(next() % 5) as usize];
                (0..1 + next() % 4)
                    .map(|_| word(next()))
                    .collect::<Vec<_>>()
                    .join(joint)
            }
            7 => (0..12).map(|_| word(next())).collect::<Vec<_>>().join(" "),
            8 => {
                let user = match next() % 4 {
                    0 => String::new(),
                    1 => format!("{}@", string(&mut next, BASE62, len)),
                    2 => format!(
                        "{}:{}@",
                        word(next()),
                        string(&mut next, BASE62, 4 + len % 12)
                    ),
                    _ => format!("{}:{}@", word(next()), word(next())),
                };
                let segment = |next: &mut dyn FnMut() -> u64| match next() % 4 {
                    0 => word(next()).to_string(),
                    1 => (0..8).map(|_| pick(next(), BASE62)).collect(),
                    2 => (0..24).map(|_| pick(next(), LETTERS)).collect(),
                    // A short prefixed token of letters only (`AKIA` and
                    // eight capitals): a secret's shape with no digit,
                    // under sixteen characters.
                    _ => {
                        let prefix = ["AKIA", "ASIA", "ATATT", "dapi"][(next() % 4) as usize];
                        let tail: String = (0..8)
                            .map(|_| {
                                pick(
                                    next(),
                                    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz",
                                )
                            })
                            .collect();
                        format!("{prefix}{tail}")
                    }
                };
                let a = segment(&mut next);
                let b = segment(&mut next);
                let query = match next() % 3 {
                    0 => String::new(),
                    1 => format!("?{}={}", word(next()), segment(&mut next)),
                    _ => format!("?token={}&ref={}", segment(&mut next), word(next())),
                };
                format!(
                    "https://{user}{}.example.test:8443/{a}/{b}{query}",
                    word(next())
                )
            }
            9 => {
                let encode =
                    |text: String| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
                let payload = match next() % 4 {
                    0 => r#"{"role":"anon"}"#.to_string(),
                    1 => r#"{"role":"service_role"}"#.to_string(),
                    2 => format!(r#"{{"sub":"{}"}}"#, word(next())),
                    _ => r#"["x"]"#.to_string(),
                };
                format!(
                    "{}.{}.{}",
                    encode(r#"{"alg":"HS256"}"#.to_string()),
                    encode(payload),
                    string(&mut next, BASE62, 16)
                )
            }
            10 => format!("{}@{}.example.test", word(next()), word(next())),
            11 => format!(
                "Server=db;User Id={};Password={};",
                word(next()),
                string(&mut next, BASE62, 4 + len % 16)
            ),
            12 => {
                let digits = 20 + (next() % 10) as usize;
                format!(
                    "{} {}",
                    word(next()),
                    string(&mut next, "0123456789", digits)
                )
            }
            13 => {
                let lines: Vec<String> = (0..1 + next() % 3)
                    .map(|_| {
                        let line = 4 + (next() % 60) as usize;
                        string(&mut next, B64, line)
                    })
                    .collect();
                format!(
                    "\"-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\"",
                    lines.join("\n")
                )
            }
            14 => format!("Password={}", string(&mut next, BASE62, 4 + len % 16)),
            // The thirteenth pass's families (D12-2): a token as the user,
            // a path's `;password=`, a password with `/ # @`, an `@` in the
            // path after a port, addresses nested one to three deep.
            15 => {
                let prefix = TOKEN_PREFIXES[(next() % TOKEN_PREFIXES.len() as u64) as usize];
                let tail = string(&mut next, LETTERS, 8 + len % 24);
                format!(
                    "https://{prefix}{tail}@api.example.test/v1/{}",
                    word(next())
                )
            }
            16 => {
                let password = string(&mut next, "abcdefghijKLMNOP0123456789/#", 4 + len % 16);
                format!(
                    "jdbc:sqlserver://db:1433;user={};password={password};",
                    word(next())
                )
            }
            17 => {
                let separator = ["/", "#", "@"][(next() % 3) as usize];
                let a = string(&mut next, BASE62, 2 + len % 8);
                let b = string(&mut next, BASE62, 2 + len % 8);
                format!(
                    "postgres://{}:{a}{separator}{b}@db.example.test:5432/{}",
                    word(next()),
                    word(next())
                )
            }
            18 => {
                let token = string(&mut next, BASE62, 8 + len % 24);
                format!(
                    "https://{}.example.test:8443/@{}/{token}",
                    word(next()),
                    word(next())
                )
            }
            // The fourteenth pass's families (D13-2): the names of a
            // query's, a path's `;` and a fragment's parameters, a map's
            // keys, and the user, drawn from secret words, OAuth's and the
            // web's public names, any word and BIP39 words, each holding a
            // token, a word or a nested address.
            20..=23 => {
                const NAMES: &[&str] = &[
                    "token",
                    "key",
                    "secret",
                    "sig",
                    "password",
                    "code",
                    "auth",
                    "access_token",
                    "scope",
                    "nonce",
                    "state",
                    "redirect_uri",
                    "redirect",
                    "client_id",
                    "response_type",
                    "code_challenge",
                    "utm_source",
                    "utm_campaign",
                    "page",
                    "lang",
                    "prompt",
                    "audience",
                    "item",
                    "ref",
                    "next",
                    "view",
                ];
                let name = |next: &mut dyn FnMut() -> u64| -> String {
                    match next() % 3 {
                        0 => word(next()).to_string(),
                        _ => NAMES[(next() % NAMES.len() as u64) as usize].to_string(),
                    }
                };
                let held = |next: &mut dyn FnMut() -> u64| -> String {
                    match next() % 4 {
                        0 => (0..20).map(|_| pick(next(), BASE62)).collect(),
                        1 => word(next()).to_string(),
                        2 => {
                            let token: String = (0..20).map(|_| pick(next(), BASE62)).collect();
                            urlencoding::encode(&format!("https://n.example.test/x?sig={token}"))
                                .into_owned()
                        }
                        _ => (0..10).map(|_| pick(next(), BASE62)).collect(),
                    }
                };
                let (a, b) = (name(&mut next), name(&mut next));
                let (va, vb) = (held(&mut next), held(&mut next));
                match kind {
                    20 => format!("https://h.example.test/p?{a}={va}&{b}={vb}"),
                    21 => format!("https://h.example.test/p;{a}={va}/q;{b}={vb}"),
                    22 => format!("https://h.example.test/p#{a}={va}&{b}={vb}"),
                    _ => format!("{{ {a} = \"{va}\", {b} = \"{vb}\" }}"),
                }
            }
            24 => {
                let user = match next() % 3 {
                    0 => word(next()).to_string(),
                    1 => ["x-access-token", "oauth2", "gitlab-ci-token", "client"]
                        [(next() % 4) as usize]
                        .to_string(),
                    _ => string(&mut next, LETTERS, 8 + len % 16),
                };
                let segment = match next() % 3 {
                    0 => word(next()).to_string(),
                    1 => string(&mut next, BASE62, 12 + len % 12),
                    _ => format!(
                        "{}.json",
                        string(&mut next, "abcdefghijklmnopqrstuvwxyz0123456789", 10)
                    ),
                };
                format!(
                    "https://{user}@h.example.test/{}/{segment}#{}",
                    word(next()),
                    word(next())
                )
            }
            _ => {
                let token = string(&mut next, BASE62, 8 + len % 24);
                let mut address = format!("https://c.example.test/z?token={token}");
                for _ in 0..1 + next() % 3 {
                    address = format!(
                        "https://{}.example.test/x?next={}",
                        word(next()),
                        urlencoding::encode(&address)
                    );
                }
                address
            }
        };
        let quoted = value.starts_with('"') && value.ends_with('"') && value.len() > 1;
        if !value.trim().is_empty()
            && (quoted || !value.starts_with(['"', '\'', '#']))
            && !value.contains(" #")
        {
            out.push(value);
        }
    }
    out
}

/// D10-3: a reading that ended early is not a whole reading, and the
/// printable strings are read as well: the token after 50,000 cells, the
/// token after a corrupt page; a whole reading reads no strings.
#[test]
fn a_partial_database_reading_reads_its_strings_too() {
    use super::super::secret_sqlite::{read, Reading};
    let path = Path::new(".config/gcloud/credentials.db");
    let mut statements = String::from("CREATE TABLE pad(a,b,c,d,e);");
    statements.push_str("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10001) INSERT INTO pad SELECT 'x','x','x','x','x' FROM n;");
    statements.push_str("CREATE TABLE access_tokens(account_id TEXT, access_token TEXT);");
    statements.push_str("INSERT INTO access_tokens VALUES ('me@example.com','ya29.FAKE-after-the-cap-0123456789abcdef');");
    let cap = maybe_database(&statements).unwrap();
    assert!(matches!(read(&cap), Reading::Partial(_)), "the cap");
    let found = extract_bytes(path, &cap);
    assert!(
        found
            .values
            .contains(&"ya29.FAKE-after-the-cap-0123456789abcdef".to_string()),
        "{:?}",
        found.values
    );
    let mut corrupt = maybe_database(
        "CREATE TABLE t(k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID; INSERT INTO t VALUES ('refresh_token', '1//0gFAKEwithoutrowid0123456789');",
    )
    .unwrap();
    assert!(corrupt.len() > 4096 + 512);
    for byte in &mut corrupt[4096..4096 + 512] {
        *byte = 0xFF;
    }
    assert!(
        !matches!(read(&corrupt), Reading::Complete(_)),
        "the corrupt page"
    );
    let found = extract_bytes(path, &corrupt);
    assert!(
        found
            .values
            .contains(&"1//0gFAKEwithoutrowid0123456789".to_string()),
        "{:?}",
        found.values
    );
    // A whole reading: the cells only.
    let whole = maybe_database(
        "CREATE TABLE access_tokens(account_id TEXT, access_token TEXT); INSERT INTO access_tokens VALUES ('me@example.com','ya29.FAKE-whole-0123456789abcdef');",
    )
    .unwrap();
    assert!(matches!(read(&whole), Reading::Complete(_)));
    assert_eq!(
        extract_bytes(path, &whole).values,
        ["ya29.FAKE-whole-0123456789abcdef"]
    );
}

/// D10-2: a phrase is read through any gap of sixteen bytes or less that
/// holds no letter (JSON, Markdown, HTML, Unicode blanks, numbers), on the
/// value's side as on the request's.
#[test]
fn a_phrase_is_read_through_any_short_gap() {
    let words: Vec<&str> =
        "abandon ability able about above absent absorb abstract absurd abuse access accident"
            .split(' ')
            .collect();
    let canonical = words.join(" ");
    let quoted = |open: &str, close: &str, joint: &str| {
        words
            .iter()
            .map(|w| format!("{open}{w}{close}"))
            .collect::<Vec<_>>()
            .join(joint)
    };
    for text in [
        format!("[{}]", quoted("\"", "\"", ",\n")),
        format!("[{}]", quoted("'", "'", ", ")),
        quoted("**", "**", " "),
        quoted("* ", "", "\n"),
        quoted("`", "`", " "),
        format!("<ol>{}</ol>", quoted("<li>", "</li>", "")),
        words.join("&nbsp;"),
        words.join("\u{a0}"),
        words.join("\u{200b} "),
        words.join("\\n"),
        words.join("\\u00a0"),
        format!("| {} |", words.join(" | ")),
        words
            .iter()
            .enumerate()
            .map(|(i, w)| format!("{}. {w}", i + 1))
            .collect::<Vec<_>>()
            .join("\n"),
    ] {
        let runs = String::from_utf8(bip39_runs(text.as_bytes())).unwrap();
        assert!(runs.contains(&canonical), "{text}: {runs:?}");
        assert_eq!(
            bip39_phrase(&text).as_deref(),
            Some(canonical.as_str()),
            "{text}"
        );
    }
    // Seventeen bytes between two words break the phrase.
    let far = format!(
        "{}{}{}",
        words[..6].join(" "),
        "-".repeat(17),
        words[6..].join(" ")
    );
    assert!(bip39_runs(far.as_bytes()).is_empty());
    assert_eq!(bip39_phrase(&far), None);
    let near = format!(
        "{}{}{}",
        words[..6].join(" "),
        "-".repeat(16),
        words[6..].join(" ")
    );
    assert_eq!(bip39_phrase(&near).as_deref(), Some(canonical.as_str()));
    // A phrase served as a JSON array is kept, and its canonical form.
    let found = kept(
        ".env",
        &format!("WALLET='[{}]'\n", quoted("\"", "\"", ", ")),
    );
    assert!(found.contains(&canonical), "{found:?}");
}
