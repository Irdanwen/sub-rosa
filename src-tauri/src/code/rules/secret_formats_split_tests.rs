//! Lot C3.5, thirteenth pass (D12-1 to D12-5, A4): one cut of a value under
//! every name, its nesting bounded, and the invariant of monotony over
//! names of every class and every format read. Fake values only.

use std::collections::BTreeSet;
use std::path::Path;

use base64::Engine as _;

use super::*;

fn kept(path: &str, text: &str) -> BTreeSet<String> {
    extract(Path::new(path), text).values.into_iter().collect()
}

fn jwt(payload: &str) -> String {
    let encode = |text: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
    format!(
        "{}.{}.FAKEsignatureFAKEsignature0123",
        encode(r#"{"alg":"HS256"}"#),
        encode(payload)
    )
}

/// D12-3: a JDBC password holding a `/` is kept, as one piece, under every
/// class of name; a path's `;password=` gives the same piece under all.
#[test]
fn one_cut_gives_the_same_pieces_under_every_name() {
    let jdbc = "jdbc:sqlserver://db:1433;user=sa;password=Hunt3r/2024;";
    for name in [
        "SPRING_DATASOURCE_URL",
        "DB_CONN",
        "SOME_SETTING",
        "NEXT_PUBLIC_DB",
        "DB_PASSWORD",
    ] {
        let found = kept(".env", &format!("{name}={jdbc}\n"));
        assert!(found.contains("Hunt3r/2024"), "{name}: {found:?}");
    }
    let path = "https://x.example.test/a;password=Hunt3r2024/b";
    let passwords: Vec<BTreeSet<String>> =
        ["SOME_SETTING", "SOME_SECRET", "VITE_SOME", "TOKEN_URL"]
            .iter()
            .map(|name| {
                kept(".env", &format!("{name}={path}\n"))
                    .into_iter()
                    .filter(|v| v.starts_with("Hunt3r"))
                    .collect()
            })
            .collect();
    assert!(
        passwords.iter().all(|set| set == &passwords[0]),
        "{passwords:?}"
    );
    assert!(passwords[0].contains("Hunt3r2024/b"), "{passwords:?}");
    // The cut is a function of the value alone, and labels each piece with
    // its position (pass 15).
    let pieces: Vec<(PieceKind, String, Option<String>)> = value_pieces(jdbc)
        .into_iter()
        .map(|piece| (piece.kind, piece.text, piece.key))
        .collect();
    for expected in [
        (PieceKind::Host, "db:1433", None),
        (PieceKind::Tail, ";user=sa;password=Hunt3r/2024;", None),
        (PieceKind::PathSegment, "2024", None),
        (PieceKind::PathParam, "Hunt3r", Some("password")),
        (PieceKind::PathParam, "Hunt3r/2024", Some("password")),
        (PieceKind::ParamKey, "password", None),
    ] {
        let expected = (
            expected.0,
            expected.1.to_string(),
            expected.2.map(str::to_string),
        );
        assert!(pieces.contains(&expected), "{expected:?} in {pieces:?}");
    }
}

/// D12-1: addresses nested in a parameter are read two levels deep;
/// deeper, the value is kept whole; 256 KiB of nesting on a thread of
/// 2 MiB of stack (tokio's blocking pool) neither overflows nor costs more
/// than linearly.
#[test]
fn nested_addresses_are_bounded() {
    let token = "Ab12Cd34Ef56Gh78Ij90Kl";
    let two = format!(
        "https://a.example.test/x?next={}",
        urlencoding::encode(&format!("https://b.example.test/y?token={token}"))
    );
    assert!(kept(".env", &format!("SOME_SETTING={two}\n")).contains(token));
    let three_inner = format!("https://c.example.test/z?token={token}");
    let three_middle = format!(
        "https://b.example.test/y?next={}",
        urlencoding::encode(&three_inner)
    );
    let three = format!(
        "https://a.example.test/x?next={}",
        urlencoding::encode(&three_middle)
    );
    assert!(value_pieces(&three)
        .iter()
        .any(|piece| piece.kind == PieceKind::BoundWhole && piece.text == three));
    // The value whole, and the token alone by a flat scan (D13-3), under
    // every class.
    for name in ["SOME_SETTING", "SOME_SECRET", "TOKEN_URL"] {
        let found = kept(".env", &format!("{name}={three}\n"));
        assert!(
            found.contains(&three) && found.contains(token),
            "{name}: {found:?}"
        );
    }
    let unit = "a://b?c=";
    let mut times = Vec::new();
    for kib in [16usize, 64, 256] {
        let value = unit.repeat(kib * 1024 / unit.len()) + token;
        let text = format!("SOME_SECRET={value}\n");
        let (elapsed, count) = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                let started = std::time::Instant::now();
                let found = extract(Path::new(".env"), &text).values;
                (started.elapsed(), found.len())
            })
            .unwrap()
            .join()
            .expect("no overflow");
        eprintln!("nested {kib} KiB: {elapsed:?}, {count} values");
        times.push(elapsed.as_secs_f64());
    }
    // Sixteen times the size: well under sixteen times sixteen the time.
    assert!(times[2] < times[0].max(0.001) * 64.0, "{times:?}");
    // An inline map nested in itself: the eighth reading keeps its value
    // whole (Y4) and its tokens alone by a flat scan (D13-3); deeper
    // values are never read (the bound).
    let nested = |depth: usize| format!("{}{token}{}", "{a=".repeat(depth), "}".repeat(depth));
    let found = kept(".env", &format!("SOME_SETTING={}\n", nested(20)));
    assert!(
        found.contains(&nested(12)),
        "the value at the bound: {found:?}"
    );
    assert!(found.contains(token), "the token alone: {found:?}");
    assert!(!found.contains(&nested(11)), "past the bound: {found:?}");
    // 256 KiB deep, on a 2 MiB stack: bounded too.
    let text = format!("SOME_SECRET={}\n", nested(256 * 1024 / 4));
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || extract(Path::new(".env"), &text).values.len())
        .unwrap()
        .join()
        .expect("no overflow");
}

/// D11-4 kept exact (D12-2): under a published name, a JWT is public only
/// when its payload has one `role`, at its top, exactly `anon`.
#[test]
fn only_an_exact_anon_role_is_public() {
    let public = jwt(r#"{"role":"anon"}"#);
    assert!(kept(".env", &format!("NEXT_PUBLIC_KEY={public}\n")).is_empty());
    for payload in [
        r#"{"role":"anon "}"#,
        r#"{"role":" anon"}"#,
        r#"{"role":"ANON"}"#,
        r#"{"role":"Anon"}"#,
        r#"{"ROLE":"anon"}"#,
        r#"{"role":"service_role","role":"anon"}"#,
        r#"{"role":"anon","role":"service_role"}"#,
        r#"{"user":{"role":"anon"}}"#,
        r#"{"role":null}"#,
        r#"{"role":["anon"]}"#,
        r#"{"sub":"u1"}"#,
    ] {
        let token = jwt(payload);
        assert!(
            kept(".env", &format!("NEXT_PUBLIC_KEY={token}\n")).contains(&token),
            "{payload}"
        );
    }
}

/// A4 (V3): under a locating name holding a weak secret's word, an
/// address's piece with a digit or of sixteen characters is kept; the
/// public addresses keep nothing searchable (eight bytes or more).
#[test]
fn a_weak_locating_name_keeps_digits_and_long_pieces() {
    for (text, value) in [
        ("INVITE_TOKEN_URL=https://app.example.com/join/correct-horse-battery-staple", "correct-horse-battery-staple"),
        ("WEBHOOK_TOKEN_URL=https://hooks.example.com/in/Ab12Cd34Ef", "Ab12Cd34Ef"),
        ("SLACK_TOKEN_URL=https://hooks.slack.com/services/T0ABC123D/B0ABC123E/XoAbCdEfGhIjKlMnOpQrStUv", "XoAbCdEfGhIjKlMnOpQrStUv"),
    ] {
        assert!(kept(".env", &format!("{text}\n")).contains(value), "{text}");
    }
    for text in [
        "NEXTAUTH_URL=http://localhost:3000",
        "AUTH_URL=http://localhost:3000/api/auth",
        "TOKEN_ENDPOINT=https://oauth2.googleapis.com/token",
        "GOOGLE_AUTH_URI=https://accounts.google.com/o/oauth2/auth",
        "KEYCLOAK_AUTH_SERVER_URL=https://sso.example.org/auth",
        "AUTH0_ISSUER_BASE_URL=https://dev-abc123.us.auth0.com",
        "OAUTH_CALLBACK=http://localhost:3000/api/auth/callback/github",
        "AUTH_REDIRECT_URI=http://localhost:3000/api/auth/callback/google",
        "CARPE_OAUTH_ISSUER=https://compte.carpe-diem.xyz/realms/carpe",
        "OIDC_TOKEN_ENDPOINT=https://compte.carpe-diem.xyz/realms/carpe/protocol/openid-connect/token",
        "AUTH_JWKS_URI=https://compte.carpe-diem.xyz/realms/carpe/protocol/openid-connect/certs",
        "TOKEN_URL=https://github.com/login/oauth/access_token",
    ] {
        let found = kept(".env", &format!("{text}\n"));
        // A value under eight bytes is never looked for (the prints' anchor).
        assert!(found.iter().all(|v| v.len() < 8), "{text}: {found:?}");
    }
}

/// D12-4: under a secret's name, words in lower case joined by `-` or `_`
/// are not kept by the symbol's branch; the token is.
#[test]
fn a_login_of_lower_case_words_is_not_a_secret() {
    let found = kept(
        ".env",
        "GIT_CREDENTIALS=https://x-access-token:ghs_FAKE0123456789abcdefghij@github.com\n",
    );
    assert!(found.contains("ghs_FAKE0123456789abcdefghij"), "{found:?}");
    assert!(!found.contains("x-access-token"), "{found:?}");
    for (piece, words) in [
        ("x-access-token", true),
        ("client_credentials", true),
        ("x-access-token2", false),
        ("X-Access-Token", false),
        ("-token", false),
        ("token", false),
    ] {
        assert_eq!(lower_case_words(piece), words, "{piece}");
    }
}

/// D12-5: an `@` in the path after a port is a doubt: the address whole is
/// kept, the token of the path alone, never the host.
#[test]
fn an_at_in_the_path_after_a_port_is_a_doubt() {
    let value = "https://host.example.test:8443/@alice/AbCdEfGh12345678ZzYy";
    let found = kept(".env", &format!("SOME_SETTING={value}\n"));
    assert!(
        found.contains(value) && found.contains("AbCdEfGh12345678ZzYy"),
        "{found:?}"
    );
    assert!(!found.iter().any(|v| v == "host.example.test"), "{found:?}");
    let value = "https://api.example.test:443/v1/hook/Ab12Cd34Ef56Gh78/@me";
    let found = kept(".env", &format!("WEBHOOK_SECRET={value}\n"));
    assert!(found.contains("Ab12Cd34Ef56Gh78"), "{found:?}");
    assert!(
        !found.iter().any(|v| v.starts_with("api.example.test")),
        "{found:?}"
    );
    // A password written with a `/`, `#` or `@`: each reading's password.
    for (value, password) in [
        ("postgres://app:pa/ss9Word@db:5432/app", "pa/ss9Word"),
        ("redis://:p#ssW0rd99@cache:6379", "p#ssW0rd99"),
        ("postgres://u:p@ss@w0rd!@db/app", "p@ss@w0rd!"),
    ] {
        assert!(
            kept(".env", &format!("DATABASE_URL={value}\n")).contains(password),
            "{value}"
        );
    }
}

/// The corpus holds every listed probe: audit 11's thirty cases and audit
/// 12's values, by id (D12-2, D12-6).
#[test]
fn the_corpus_holds_every_listed_probe() {
    let ids: BTreeSet<&str> = corpus().iter().filter_map(|(id, _)| *id).collect();
    for case in [
        "A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9", "A10", "A11", "A12", "A13", "A14",
        "B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8", "B9", "B10", "B11", "B12", "C1", "C2",
        "C3", "C4",
    ] {
        assert!(ids.contains(format!("a11-{case}").as_str()), "a11-{case}");
    }
    for n in 1..=52 {
        assert!(ids.contains(format!("a12-V{n:02}").as_str()), "a12-V{n:02}");
    }
}

fn corpus() -> Vec<(Option<&'static str>, &'static str)> {
    include_str!("testdata/secret_audit_values.txt")
        .lines()
        .filter(|line| !line.starts_with("# ") && !line.is_empty())
        .map(|line| match line.split_once('\t') {
            Some((id, value)) => (Some(id), value),
            None => (None, line),
        })
        .collect()
}

/// The names of each class, several a class (D12-2).
pub(super) const NEUTRAL: &[&str] = &[
    "SOME_SETTING",
    "APP_CONFIG",
    "LOG_LEVEL",
    "API_URL",
    "redirectUri",
    "SERVICE_ENDPOINT",
];
pub(super) const WEAK_LOCATING: &[&str] = &[
    "SOME_TOKEN_URL",
    "NEXTAUTH_URL",
    "TOKEN_ENDPOINT",
    "AUTH_CALLBACK",
    "authUrl",
    "API_KEY_ENDPOINT",
];
pub(super) const SECRET: &[&str] = &[
    "SESSION_TOKEN",
    "API_KEY",
    "AUTH",
    "clientKey",
    "SOME_SECRET",
    "DB_PASSWORD",
    "PRIVATE_KEY",
    "clientSecret",
    "SECRET_URL",
    "PASSWORD_RESET_URL",
];

/// The formats a value is read in: `.env`, its `export`, JSON, YAML, TOML.
fn read_as(format: usize, name: &str, value: &str) -> Option<BTreeSet<String>> {
    let quoted = || serde_json::to_string(value).unwrap();
    let (path, text) = match format {
        0 => (".env", format!("{name}={value}\n")),
        1 => (".env", format!("export {name}={value}\n")),
        2 if !value.contains('\n') => (
            "config.json",
            format!("{{{}: {}}}", serde_json::to_string(name).unwrap(), quoted()),
        ),
        3 if !value.contains('\n') => ("config.yml", format!("{name}: {}\n", quoted())),
        4 if !value.contains('\n') && !value.starts_with(['"', '\'']) => {
            ("config.toml", format!("{name} = {}\n", quoted()))
        }
        _ => return None,
    };
    Some(kept(path, &text))
}

/// D11-1, D12-2: the invariant of monotony as a property, over every
/// class's names and every format: within a class every name keeps the
/// same; published ⊆ neutral ⊆ weak locating ⊆ secret. Over the corpus
/// (every name, every format) and 10,000 generated values (a name of each
/// class and a format in turn).
#[test]
fn the_invariant_holds_over_every_class_and_format() {
    let mut broken = Vec::new();
    let mut checked = 0usize;
    let mut check = |value: &str, names: [&[&str]; 3], published: &[&str], formats: &[usize]| {
        for &format in formats {
            let read = |name: &str| read_as(format, name, value);
            let Some(neutral) = read(names[0][0]) else {
                continue;
            };
            let mut sets = Vec::new();
            for class in names {
                let first = read(class[0]).unwrap();
                for name in &class[1..] {
                    checked += 1;
                    let other = read(name).unwrap();
                    if other != first {
                        broken.push(format!(
                            "format {format}: {name} != {} for {value:?}",
                            class[0]
                        ));
                    }
                }
                sets.push(first);
            }
            for window in sets.windows(2) {
                checked += 1;
                if !window[0].is_subset(&window[1]) {
                    broken.push(format!(
                        "format {format}: a class keeps less for {value:?}: {:?}",
                        window[0].difference(&window[1]).collect::<Vec<_>>()
                    ));
                }
            }
            for name in published {
                checked += 1;
                let got = read(name).unwrap();
                if !got.is_subset(&neutral) {
                    broken.push(format!(
                        "format {format}: {name} keeps more for {value:?}: {:?}",
                        got.difference(&neutral).collect::<Vec<_>>()
                    ));
                }
            }
        }
    };
    let published: Vec<String> = PUBLISHED_NAME_PREFIXES
        .iter()
        .map(|prefix| format!("{prefix}SOME_SETTING"))
        .collect();
    let published: Vec<&str> = published.iter().map(String::as_str).collect();
    for (_, value) in corpus() {
        check(
            value,
            [NEUTRAL, WEAK_LOCATING, SECRET],
            &published,
            &[0, 1, 2, 3, 4],
        );
    }
    let mut generated = super::form_tests::generated_values(10_000);
    // Every position, by construction (pass 15): 200 values a position.
    for n in 0..200u64 {
        for &kind in PieceKind::ALL {
            generated.push(at_position(kind, n));
        }
    }
    for (at, value) in generated.iter().enumerate() {
        let pick = |names: &[&'static str]| -> &'static [&'static str] {
            let i = at % names.len();
            let j = (at / names.len() + 1) % names.len();
            Box::leak(vec![names[i], names[j]].into_boxed_slice())
        };
        check(
            value,
            [pick(NEUTRAL), pick(WEAK_LOCATING), pick(SECRET)],
            &[published[at % published.len()]],
            &[at % 5],
        );
    }
    eprintln!(
        "monotony over classes and formats: {} values, {checked} comparisons, {} broken",
        corpus().len() + generated.len(),
        broken.len()
    );
    assert!(
        broken.is_empty(),
        "{}: {:?}",
        broken.len(),
        &broken[..broken.len().min(10)]
    );
}

/// X5 (the twelfth audit's mutant), proven equivalent: under a secret's
/// name, a blank-cut piece holding an `@` that a neutral name keeps is
/// kept by the named rule alone (four characters or more, not trivial, not
/// a public form), so leaving such a piece out of the neutral branch there
/// changes nothing. The implication is checked over every piece of the
/// corpus and of the generated values.
#[test]
fn a_piece_with_an_at_kept_by_a_neutral_name_is_kept_by_the_named_rule() {
    let generated = super::form_tests::generated_values(10_000);
    let values = corpus()
        .into_iter()
        .map(|(_, v)| v.to_string())
        .chain(generated);
    let mut pieces = 0usize;
    for value in values {
        for piece in value.split_whitespace().filter(|piece| piece.contains('@')) {
            pieces += 1;
            if unnamed_value(piece, MIN_VALUE_CHARS) {
                assert!(
                    piece.chars().count() >= MIN_VALUE_CHARS
                        && !trivial_form(piece)
                        && !public_form(piece),
                    "{piece}"
                );
            }
        }
    }
    eprintln!("X5: {pieces} pieces with an @ checked");
}

/// The twelfth audit's probes (`essais12/audit12_tests.rs`), asserted: its
/// names of each kind and its four formats over its values (by id in the
/// corpus): a secret's or a locating name keeps every value all its
/// neutral names keep; a published name keeps nothing they all do not.
#[test]
fn the_twelfth_audits_probes() {
    const A_NEUTRAL: &[&str] = &["SOME_SETTING", "APP_CONFIG", "DATABASE_URL_FALLBACK"];
    const A_NAMED: &[&str] = &[
        "SOME_SECRET",
        "API_KEY",
        "DB_PASSWORD",
        "AUTH",
        "SESSION_TOKEN",
        "PRIVATE_KEY",
        "SENTRY_DSN",
        "SECRET_URL",
        "PASSWORD_RESET_URL",
        "GITHUB_PAT_TOKEN",
        "UPWDX_URL",
        "clientSecret",
        "x-api-key",
    ];
    const A_PUBLISHED: &[&str] = &[
        "VITE_SOME",
        "NEXT_PUBLIC_X",
        "PUBLIC_X",
        "EXPO_PUBLIC_TOKEN",
    ];
    const A_LOCATING: &[&str] = &[
        "SOME_TOKEN_URL",
        "TOKEN_ENDPOINT",
        "AUTH_CALLBACK",
        "REDIRECT_URI",
        "BASE_URL",
        "NEXTAUTH_URL",
        "OAUTH_ISSUER",
        "AUTH_HOST",
        "AUTH_DOMAIN",
        "AUTH_ORIGIN",
        "authUrl",
        "token-uri",
        "API_KEY_ENDPOINT",
    ];
    let file = |format: &str, name: &str, value: &str| -> (String, String) {
        match format {
            "env" => (".env".into(), format!("{name}={value}\n")),
            "json" => (
                "config.json".into(),
                serde_json::to_string(&serde_json::json!({ name: value })).unwrap(),
            ),
            "yaml" => (
                "config.yml".into(),
                format!("{name}: {}\n", serde_json::to_string(value).unwrap()),
            ),
            _ => (
                ".aws/credentials".into(),
                format!("[default]\n{name} = {value}\n"),
            ),
        }
    };
    let values: Vec<&str> = corpus()
        .into_iter()
        .filter(|(id, _)| id.is_some_and(|id| id.starts_with("a12-")))
        .map(|(_, v)| v)
        .collect();
    assert_eq!(values.len(), 52);
    let mut broken = Vec::new();
    for value in values {
        for format in ["env", "json", "yaml", "ini"] {
            let read = |name: &str| {
                let (path, text) = file(format, name, value);
                kept(&path, &text)
            };
            let all: BTreeSet<String> = A_NEUTRAL.iter().flat_map(|n| read(n)).collect();
            let every = A_NEUTRAL
                .iter()
                .map(|n| read(n))
                .reduce(|a, b| a.intersection(&b).cloned().collect())
                .unwrap();
            for name in A_NAMED.iter().chain(A_LOCATING) {
                let got = read(name);
                if !every.is_subset(&got) {
                    broken.push(format!(
                        "{format} {name}={value}: {:?}",
                        every.difference(&got).collect::<Vec<_>>()
                    ));
                }
            }
            for name in A_PUBLISHED {
                let got = read(name);
                if !got.is_subset(&all) {
                    broken.push(format!(
                        "{format} {name}={value}: {:?}",
                        got.difference(&all).collect::<Vec<_>>()
                    ));
                }
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{}: {:?}",
        broken.len(),
        &broken[..broken.len().min(10)]
    );
    // Its edges.
    for (path, text, value) in [
        (".git-credentials", "https://x-access-token:ghs_AbCdEfGhIjKl0123456789@github.com\nhttps://gitlab-ci-token:glcbt-AbCdEf0123456789xyz@gitlab.com\n", "glcbt-AbCdEf0123456789xyz"),
        (".env", "NEXT_PUBLIC_FIREBASE_KEY=\"-----BEGIN PRIVATE KEY-----\nMIIEvAbC123FAKEFAKEline1\nQz8vR2kLm9Xa7TbN4cPw6Yline2\n-----END PRIVATE KEY-----\n\"\n", "Qz8vR2kLm9Xa7TbN4cPw6Yline2"),
        (".env", "DB_CONN=https://x.example.com/a;password=Hunt3r2024/b\n", "Hunt3r2024/b"),
        (".env", "SOME_SETTING=https://u:p%40ss%2Fw0rd@cache.example.test:6379\n", "p@ss/w0rd"),
        (".env", "SOME_SETTING=http://u:Tok3nAbC@[2001:db8::1]:5432/db\n", "Tok3nAbC"),
    ] {
        let found = kept(path, text);
        assert!(found.contains(value), "{text}: {found:?}");
    }
}

/// D13-1: a path's `;` parameters are read both ways, up to the next `/` and
/// up to the end, and each segment stands alone: the token after a
/// parameter is kept alone under every name.
#[test]
fn a_paths_parameters_are_read_both_ways() {
    let token = "Zx9Yw8Vu7Ts6Rq5Po4Nm3Lk";
    for value in [
        format!("https://x.example.test/api;jsessionid=AbC123/hooks/{token}"),
        format!("https://x.example.test/api;v=2/tokens/{token}"),
        format!("https://x.example.test/a;b/{token}"),
    ] {
        for name in [
            "SOME_SETTING",
            "SOME_SECRET",
            "TOKEN_URL",
            "NEXT_PUBLIC_X",
            "API_URL",
        ] {
            let found = kept(".env", &format!("{name}={value}\n"));
            if name.starts_with("NEXT_PUBLIC") {
                // A published name keeps markers only: a bare token is none.
                continue;
            }
            assert!(found.contains(token), "{name}={value}: {found:?}");
        }
    }
    for name in ["SOME_SETTING", "SOME_SECRET", "NEXT_PUBLIC_X"] {
        let found = kept(
            ".env",
            &format!("{name}=https://x.example.test/a;password=Hunt3r2024/b\n"),
        );
        assert!(
            found.contains("Hunt3r2024") && found.contains("Hunt3r2024/b"),
            "{name}: {found:?}"
        );
    }
}

/// D13-4: `role` read after its escapes, by a reader that refuses two of
/// them; a nested `role` keeps the token too; the word in a value does not.
#[test]
fn the_role_is_read_after_its_escapes() {
    for (payload, public) in [
        (r#"{"role":"anon"}"#, true),
        (r#"{"role":"anon","note":"\"role\""}"#, true),
        (
            r#"{"iss":"supabase","ref":"abcdefghijklmnop","role":"anon","iat":1700000000,"exp":2000000000}"#,
            true,
        ),
        (r#"{"role":"\u0061non"}"#, true),
        (r#"{"\u0072ole":"service_role","role":"anon"}"#, false),
        (r#"{"role":"anon","\u0072ole":"anon"}"#, false),
        (r#"{"role":"service_role","role":"anon"}"#, false),
        (r#"{"role":"anon","app_metadata":{"role":"admin"}}"#, false),
        (r#"{"role":"anon","list":[{"role":"x"}]}"#, false),
        (r#"{"role":"anon"} trailing"#, false),
    ] {
        let token = jwt(payload);
        let found = kept(".env", &format!("NEXT_PUBLIC_KEY={token}\n"));
        assert_eq!(found.is_empty(), public, "{payload}");
    }
}

/// D13-5: under a weak locating name, V3's exemption is the closed list of
/// exact public forms only: a short token with an extension or an `@` is
/// kept; a Google OAuth client is not.
#[test]
fn v3_exempts_only_the_exact_public_forms() {
    for (value, piece) in [
        (
            "https://hooks.example.test/t/k3j9x2m1q8.json",
            "k3j9x2m1q8.json",
        ),
        (
            "https://hooks.example.test/t/a1b2c3d4@e5f6.io",
            "a1b2c3d4@e5f6.io",
        ),
    ] {
        assert!(
            kept(".env", &format!("INVITE_TOKEN_URL={value}\n")).contains(piece),
            "{value}"
        );
    }
    let client = "https://h.example.test/cb?client_id=123456-abc.apps.googleusercontent.com";
    assert!(kept(".env", &format!("AUTH_CALLBACK={client}\n")).is_empty());
    assert!(google_client(
        "123456789012-ab12cd34ef56gh78.apps.googleusercontent.com"
    ));
    for not in [
        "x.apps.googleusercontent.com",
        "-ab.apps.googleusercontent.com",
        "12-AB.apps.googleusercontent.com",
        "12-ab.apps.googleusercontent.com.evil",
    ] {
        assert!(!google_client(not), "{not}");
    }
}

/// D13-6, at the deduplication itself (L222): `Kept::add` of distinct values,
/// eight times as many, takes about eight times as long, not sixty-four. The
/// fastest of five runs of each size, so a loaded machine does not decide.
/// (At four times the size a scan's cost reads about tenfold, cache effects
/// being kind to the small one: a mutant that scans slipped through it.)
#[test]
fn the_index_of_kept_values_is_linear() {
    let fastest = |count: usize| {
        let values: Vec<String> = (0..count).map(|i| format!("Tok{i:012}AbCdEfGh")).collect();
        (0..5)
            .map(|_| {
                let mut kept = Kept::new(1);
                let started = std::time::Instant::now();
                for value in &values {
                    kept.add(value, |_| true);
                }
                assert_eq!(kept.values.len(), count);
                started.elapsed()
            })
            .min()
            .unwrap()
    };
    let small = fastest(2_000);
    let large = fastest(16_000);
    eprintln!("kept: 2000 {small:?}, 16000 {large:?}");
    assert!(
        large < small.max(std::time::Duration::from_millis(1)) * 24,
        "{small:?} {large:?}"
    );
}

/// D13-6: the values kept are deduplicated in linear time: 256 KiB of
/// distinct pairs.
#[test]
fn the_deduplication_is_linear() {
    // The fastest of five runs of each size: a machine under load (a
    // build, other suites) slows some runs, never every one of five, so
    // the ratio measures the work and not the load (L222). A quadratic
    // deduplication stays about sixteen times slower at four times the
    // size, in its fastest run as in any.
    const RUNS: usize = 5;
    let mut times = Vec::new();
    for kib in [64usize, 256] {
        let value = (0..kib * 1024 / 32)
            .map(|i| format!("password{i}=Tok{i:08}AbCdEfGh"))
            .collect::<Vec<_>>()
            .join(";");
        let text = format!("SOME_SETTING={value}\n");
        let mut fastest = std::time::Duration::MAX;
        for _ in 0..RUNS {
            let started = std::time::Instant::now();
            let found = kept(".env", &text);
            fastest = fastest.min(started.elapsed());
            assert!(found.len() >= kib * 1024 / 32, "{}", found.len());
        }
        times.push(fastest);
    }
    eprintln!("dedup: 64 KiB {:?}, 256 KiB {:?}", times[0], times[1]);
    // A value both readings of a path's parameters give (no `/` in it) is
    // added twice and listed once.
    let values = extract(
        Path::new(".env"),
        "DB_URL=jdbc:sqlserver://db:1433;user=sa;password=Hunt3r2024;\n",
    )
    .values;
    let distinct: BTreeSet<&String> = values.iter().collect();
    assert_eq!(values.len(), distinct.len(), "{values:?}");
    assert!(distinct.contains(&"Hunt3r2024".to_string()), "{values:?}");
    // Four times the size: well under sixteen times the time.
    assert!(
        times[1] < times[0].max(std::time::Duration::from_millis(1)) * 10,
        "{times:?}"
    );
}

/// A value that puts content at `kind`'s position (pass 15): one arm a
/// position, without a wildcard, so a position added to [`PieceKind`]
/// cannot be left out of the property's values (the build fails). `n` picks
/// the names, keys and the token's shape, varied: secret words, OAuth's and
/// the web's public names, a connection string's public keys, any word.
pub(super) fn at_position(kind: PieceKind, n: u64) -> String {
    const NAMES: &[&str] = &[
        "token",
        "password",
        "secret",
        "sig",
        "code",
        "scope",
        "state",
        "redirect_uri",
        "client_id",
        "nonce",
        "utm_source",
        "page",
        "lang",
        "Server",
        "Host",
        "Data Source",
        "Database",
        "Application Name",
        "User Id",
        "private_key_id",
        "item",
        "abandon",
        "zebra",
    ];
    let pick =
        |salt: u64, list: &[&'static str]| list[((n / 7 + salt) % list.len() as u64) as usize];
    let name = pick(1, NAMES);
    let other = pick(5, NAMES);
    let token = match n % 4 {
        0 => format!("Zq81xK7pQ2mZ9vL4nR8t{n:04}"),
        1 => format!("AbCdEf+GhIjKl/MnOpQr+StUv{n:03}=="),
        2 => format!(
            "XoAbCdEfGhIjKlMnOpQrSt{}",
            ["Uv", "Wx", "Yz"][(n % 3) as usize]
        ),
        _ => format!(
            "eyJhbGciOiJIUzI1NiJ9.{}.FAKEsig{n:04}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{{\"sub\":\"{n}\"}}"))
        ),
    };
    let word = pick(3, &["alpha", "item", "page", "view", "abandon"]);
    match kind {
        PieceKind::Whole => token,
        PieceKind::Line => format!("\"{word}\n{token}\n{word}\""),
        PieceKind::Blank => format!("{word} {token} {other}"),
        PieceKind::Phrase => {
            let words = "abandon ability able about above absent absorb abstract absurd abuse access accident";
            let joint = [" ", ", ", "\n", "-"][(n % 4) as usize];
            words.split(' ').collect::<Vec<_>>().join(joint)
        }
        PieceKind::User => format!("https://{token}@h.example.test/{word}"),
        PieceKind::Password => {
            // A quote at the password's start, now and then: a quoted piece
            // is no syntax to leave out under a secret's name (Z4).
            let quote = if n.is_multiple_of(3) { "\"" } else { "" };
            format!("https://{word}:{quote}{token}@h.example.test/{word}")
        }
        PieceKind::Host => format!("https://{word}{n}.example.test:8443/{word}"),
        PieceKind::Tail => format!("https://h.example.test/{word}/{token}?{name}={word}"),
        PieceKind::PathSegment => format!("https://h.example.test/{word}/{token}/{other}"),
        PieceKind::PathParam => format!("https://h.example.test/{word};{name}={token}/{other}"),
        PieceKind::QueryValue => format!("https://h.example.test/p?{name}={token}&{other}={word}"),
        PieceKind::QueryPart => format!("https://h.example.test/p?{token}"),
        PieceKind::FragmentValue => {
            format!("https://h.example.test/p#{name}={token}&{other}={word}")
        }
        PieceKind::FragmentPart => format!("https://h.example.test/p#{token}"),
        PieceKind::ParamKey => {
            format!("https://h.example.test/p?{}=1", token.trim_end_matches('='))
        }
        PieceKind::UrlWhole => format!("postgres://{word}:pa/{token}@db.example.test:5432/{word}"),
        PieceKind::PairKey => format!(
            "{}=1;{name}={word}",
            token.split(['+', '/', '=', '.']).next().unwrap_or("x")
        ),
        PieceKind::PairValue => format!("{name}={token};{other}={word}"),
        PieceKind::MapEntry => format!("{{ {name} = \"{token}\", {other} = \"{word}\" }}"),
        PieceKind::JsonField => {
            if n.is_multiple_of(2) {
                format!("{{\"{name}\":\"{token}\",\"{other}\":1}}")
            } else {
                format!("{{\"type\": \"service_account\", \"{name}\": \"{token}\", \"{other}\": \"{word}\"}}")
            }
        }
        PieceKind::BoundWhole => format!("{}{name}={token}{}", "{k=".repeat(9), "}".repeat(9)),
        PieceKind::BoundToken => {
            let mut address = format!("https://c.example.test/z?{name}={token}");
            for _ in 0..3 {
                address = format!(
                    "https://{word}.example.test/x?next={}",
                    urlencoding::encode(&address)
                );
            }
            address
        }
        PieceKind::Glued => format!("{word}{n}@example.test{token}"),
    }
}

/// Every position appears in the pieces the generated values give: the
/// coverage is measured, not assumed (pass 15).
#[test]
fn every_position_is_generated() {
    let mut missing = Vec::new();
    for &kind in PieceKind::ALL {
        let found = (0..24u64).any(|n| {
            let value = at_position(kind, n);
            value_pieces(&value)
                .iter()
                .chain(&glued_pieces(&value))
                .any(|piece| piece.kind == kind)
        });
        if !found {
            missing.push(kind);
        }
    }
    assert!(missing.is_empty(), "positions never generated: {missing:?}");
}

/// D14-1: a JSON object inside a value is read field by field, under its
/// own keys, whatever the format and the spacing.
#[test]
fn a_json_object_in_a_value_is_read_field_by_field() {
    let object =
        r#"{"type":"service_account","password":"Hunt3r2024","private_key_id":"ab12cd34ef56"}"#;
    let spaced = r#"{"type": "service_account", "password": "Hunt3r2024", "private_key_id": "ab12cd34ef56"}"#;
    let stringified = serde_json::to_string(object).unwrap();
    for (path, text) in [
        (".env", format!("APP_CONFIG={object}\n")),
        (".env", format!("GOOGLE_CREDENTIALS={object}\n")),
        (".env", format!("APP_CONFIG='{spaced}'\n")),
        (".env", format!("GOOGLE_CREDENTIALS='{spaced}'\n")),
        (".env", format!("INVITE_TOKEN_URL='{spaced}'\n")),
        ("config.yml", format!("app_config: '{object}'\n")),
        ("config.toml", format!("app_config = '{object}'\n")),
        ("config.json", format!("{{\"app_config\": {stringified}}}")),
        ("config.json", format!("{{\"app_config\": {object}}}")),
    ] {
        let found = kept(path, &text);
        assert!(
            found.contains("Hunt3r2024") && found.contains("ab12cd34ef56"),
            "{text}: {found:?}"
        );
    }
    // Under a published name: the password, a marker; the key id is none.
    let found = kept(".env", &format!("NEXT_PUBLIC_CONFIG={object}\n"));
    assert!(
        found.contains("Hunt3r2024") && !found.contains("ab12cd34ef56"),
        "{found:?}"
    );
}

/// D14-2: a query or fragment part with no key, or whose key is the token,
/// is judged whole and before its `=`: nothing is lost under a neutral name.
#[test]
fn a_part_without_a_name_is_judged_whole() {
    let token = "Ab12Cd34Ef56Gh78Ij90Kl";
    for (value, expected) in [
        (
            "https://x.example.test/cb?QWJjZGVmZ2hpams0NTY3ODkwMTIzNA==".to_string(),
            "QWJjZGVmZ2hpams0NTY3ODkwMTIzNA==",
        ),
        (
            "https://x.example.test/cb#QWJjZGVmZ2hpams0NTY3ODkwMTIzNA==".to_string(),
            "QWJjZGVmZ2hpams0NTY3ODkwMTIzNA==",
        ),
        (format!("https://x.example.test/cb?{token}=1"), token),
        (format!("https://x.example.test/cb?{token}"), token),
    ] {
        for name in ["SOME_SETTING", "SOME_SECRET", "INVITE_TOKEN_URL"] {
            let found = kept(".env", &format!("{name}={value}\n"));
            assert!(found.contains(expected), "{name}={value}: {found:?}");
        }
    }
}

/// D14-4: the flat scan at a bound keeps a standard base64 and a JWT whole,
/// and their parts; its characters are pinned.
#[test]
fn the_flat_scan_keeps_a_base64_and_a_jwt_whole() {
    let base64 = "AbCdEf+GhIjKl/MnOpQr+StUvWx/Yz0123456789==";
    let jwt = format!(
        "{}.{}.FAKEsignatureFAKEsignature0123",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#),
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"sub":"u1"}"#)
    );
    for token in [base64.to_string(), jwt] {
        let mut deep = format!("https://c.example.test/z?q={}", urlencoding::encode(&token));
        for _ in 0..3 {
            deep = format!(
                "https://h.example.test/x?next={}",
                urlencoding::encode(&deep)
            );
        }
        let maps = format!("{}q={token}{}", "{k=".repeat(9), "}".repeat(9));
        for value in [deep, maps] {
            for name in ["SOME_SETTING", "SOME_SECRET"] {
                let found = kept(".env", &format!("{name}={value}\n"));
                assert!(
                    found.contains(&token),
                    "{name}: {token} not alone in {found:?}"
                );
            }
        }
    }
    for c in "+/=._~-"
        .chars()
        .chain('a'..='z')
        .chain('A'..='Z')
        .chain('0'..='9')
    {
        assert!(super::pieces::token_character(c), "{c}");
    }
    for c in " \"'{}[]()<>,;:@&?#%!*$^`|\\".chars() {
        assert!(!super::pieces::token_character(c), "{c}");
    }
}

/// The fourteenth audit's connection strings (Z1's position): a token under
/// a connection string's public key is kept under every class.
#[test]
fn a_connection_strings_keys_are_read_under_every_name() {
    let token = "Ab12Cd34Ef56Gh78Ij90Kl";
    for value in [
        format!("Server={token};Database=app"),
        format!("Host=db;User Id={token};Password=Hunt3r2024"),
        format!("Data Source=db;Application Name={token}"),
    ] {
        for name in ["SOME_SETTING", "SOME_SECRET", "INVITE_TOKEN_URL"] {
            assert!(
                kept(".env", &format!("{name}={value}\n")).contains(token),
                "{name}={value}"
            );
        }
    }
}

/// D14-5, measured (run from a release build): the fourteenth audit's worst
/// cases of the reading's cost at 256 KiB and 1 MiB: distinct pairs, one
/// value repeated under distinct keys, distinct lines.
#[test]
#[ignore = "a measure, meant for a release build"]
fn the_reading_cost_measured() {
    for size in [256 * 1024usize, 1024 * 1024] {
        for (label, text) in [
            (
                "distinct",
                format!(
                    "SOME_SETTING={}\n",
                    (0..size / 32)
                        .map(|i| format!("password{i}=Tok{i:08}AbCdEfGh"))
                        .collect::<Vec<_>>()
                        .join(";")
                ),
            ),
            (
                "repeated",
                format!(
                    "SOME_SETTING={}\n",
                    (0..size / 32)
                        .map(|i| format!("password{i}=Tok00000001AbCdEfGh"))
                        .collect::<Vec<_>>()
                        .join(";")
                ),
            ),
            (
                "lines",
                (0..size / 32)
                    .map(|i| format!("PASSWORD_{i}=Tok{i:08}AbCdEfGh\n"))
                    .collect::<String>(),
            ),
        ] {
            let mut best = std::time::Duration::MAX;
            let mut count = 0;
            for _ in 0..3 {
                let started = std::time::Instant::now();
                count = extract(Path::new(".env"), &text).values.len();
                best = best.min(started.elapsed());
            }
            eprintln!(
                "cost\t{label}\t{} KiB\tbest of 3: {best:?}\t{count} values",
                size / 1024
            );
        }
    }
}

/// Under a published name, an inner field is read as a published name's
/// too: of a connection string, the password only (a marker), not a token
/// under a secret's key (pass 15: the driver, not the cut, sets the class).
#[test]
fn a_published_names_inner_fields_keep_markers_only() {
    let found = kept(
        ".env",
        "NEXT_PUBLIC_DB=Server=db;Token=Zq81xK7pQ2mZ9vL4nR8tW3yB;Password=Hunter2024!\n",
    );
    assert!(found.contains("Hunter2024!"), "{found:?}");
    assert!(!found.contains("Zq81xK7pQ2mZ9vL4nR8tW3yB"), "{found:?}");
    let found = kept(
        ".env",
        "SOME_SETTING=Server=db;Token=Zq81xK7pQ2mZ9vL4nR8tW3yB;Password=Hunter2024!\n",
    );
    assert!(
        found.contains("Hunter2024!") && found.contains("Zq81xK7pQ2mZ9vL4nR8tW3yB"),
        "{found:?}"
    );
}

/// D14-5: a value repeated under many keys lists at most sixteen of them,
/// so reading it stays linear.
#[test]
fn the_origin_keys_are_capped() {
    let text: String = (0..40)
        .map(|i| format!("PASSWORD_{i}=Tok00000001AbCdEfGh\n"))
        .collect();
    let extraction = extract(Path::new(".env"), &text);
    let at = extraction
        .values
        .iter()
        .position(|v| v == "Tok00000001AbCdEfGh")
        .expect("kept");
    assert_eq!(extraction.origins[at].keys.len(), MAX_ORIGIN_KEYS);
}

/// The neutral rule's own pieces, pinned: they apply under every name at
/// once, so the invariant cannot see them (M2, K1): a named value keeps
/// what a neutral name keeps (a long number), and a known prefix is a
/// token even before letters in lower case.
#[test]
fn the_neutral_rule_alone_is_pinned() {
    for (text, value) in [
        (
            "API_URL=https://x.example.test/cb?token=3141592653589793238462643",
            "3141592653589793238462643",
        ),
        ("SOME_SETTING=dapiabcdefghijklm", "dapiabcdefghijklm"),
    ] {
        assert!(kept(".env", &format!("{text}\n")).contains(value), "{text}");
    }
}
