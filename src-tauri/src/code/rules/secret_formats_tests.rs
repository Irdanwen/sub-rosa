//! Lot C3.5, sixth pass (D1a, D1c, D1d): each format of the table keeps its
//! secret fields and nothing public. The fifth audit's cases (`essais5/`)
//! are here. Fake values only.

use std::path::Path;

use base64::Engine as _;

use super::*;

fn kept(path: &str, text: &str) -> Vec<String> {
    extract(Path::new(path), text).values
}

/// Every format: the secret field kept, alone; what is public, left out.
#[test]
fn each_format_keeps_its_secret_fields_and_nothing_public() {
    let cases: &[(&str, &str, &[&str], &[&str])] = &[
        (
            ".npmrc",
            "registry=https://registry.npmjs.org/\n//registry.npmjs.org/:_authToken=npm_FAKEa1b2c3d4e5f6g7h8i9\nalways-auth=true\n",
            &["npm_FAKEa1b2c3d4e5f6g7h8i9"],
            // `always-auth` is named, but `true` is a trivial form.
            &["true", "https", "registry.npmjs.org", "https://registry.npmjs.org/"],
        ),
        (
            ".npmrc",
            "//npm.example.test/:_auth=dXNlcjpGYWtlLVBhc3N3b3JkLTc3\n",
            &["dXNlcjpGYWtlLVBhc3N3b3JkLTc3", "user:Fake-Password-77", "Fake-Password-77"],
            &[],
        ),
        (
            ".netrc",
            "machine api.example.test login fakeuser password ghp_FAKE0123456789abcdef\n",
            &["ghp_FAKE0123456789abcdef"],
            &["api.example.test", "fakeuser"],
        ),
        (
            ".pgpass",
            "db.internal:5432:app:appuser:Fake-Pg-Pass-77\n# comment:x:y:z:w\nh:1:d:u:with\\:colon-99\n",
            &["Fake-Pg-Pass-77", "with:colon-99"],
            &["db.internal", "5432", "appuser"],
        ),
        (
            "credentials.json",
            "{\"installed\":{\"client_id\":\"123-x.apps.googleusercontent.com\",\"client_secret\":\"GOCSPX-FAKE-abcdef123\",\"project_id\":\"acme-prod-2024\",\"auth_uri\":\"https://accounts.example.test/o/oauth2/auth\"}}",
            &["GOCSPX-FAKE-abcdef123"],
            &["123-x.apps.googleusercontent.com", "oauth2"],
        ),
        (
            "service-account.json",
            "{\n  \"type\": \"service_account\",\n  \"private_key_id\": \"abc\",\n  \"private_key\": \"-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKEFAKE\\nAbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKEFAKE\\n-----END PRIVATE KEY-----\\n\",\n  \"client_email\": \"x@acme-prod.iam.example.test\"\n}\n",
            &[
                "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKEFAKE",
                "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKEFAKE",
                "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKEFAKEAbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKEFAKE",
            ],
            &["-----BEGIN PRIVATE KEY-----", "service_account", "abc"],
        ),
        (
            "home/.docker/config.json",
            "{\"auths\":{\"https://index.docker.io/v1/\":{\"auth\":\"dXNlcjpGYWtlLURvY2tlci05OQ==\"}}}",
            &["dXNlcjpGYWtlLURvY2tlci05OQ==", "user:Fake-Docker-99", "Fake-Docker-99"],
            &["https://index.docker.io/v1/"],
        ),
        (
            "terraform.tfstate",
            "{\"outputs\":{\"db_password\":{\"value\":\"Tf-Out-Secret-55\",\"sensitive\":true},\"bucket\":{\"value\":\"acme-prod-2024\",\"sensitive\":false}},\"resources\":[{\"instances\":[{\"attributes\":{\"password\":\"Tf-Attr-Pass-66\",\"region\":\"eu-west-1\"}}]}]}",
            &["Tf-Out-Secret-55", "Tf-Attr-Pass-66"],
            &["eu-west-1"],
        ),
        (
            // A sensitive output is kept from four characters.
            "prod.tfstate",
            "{\"outputs\":{\"pin\":{\"value\":\"Pq7x\",\"sensitive\":true},\"count\":{\"value\":\"Pq7y\",\"sensitive\":false}}}",
            &["Pq7x"],
            &["Pq7y"],
        ),
        (
            "home/.kube/config",
            "apiVersion: v1\nclusters:\n- cluster:\n    certificate-authority-data: LS0tLS1CRUdJTiBDRVJUSUZJQ0FURS0tLS0tCk1JSUNGQUtFCg==\n    server: https://k8s.example.test:6443\n  name: prod\nusers:\n- name: x\n  user:\n    token: eyJhbGciOiJSUzI1NiJ9.FAKE0123.FAKE4567\n    client-key-data: LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpGQUtFCg==\n",
            &[
                "eyJhbGciOiJSUzI1NiJ9.FAKE0123.FAKE4567",
                "LS0tLS1CRUdJTiBSU0EgUFJJVkFURSBLRVktLS0tLQpGQUtFCg==",
            ],
            // The authority's certificate is public, but its name says no
            // secret: it goes through the test of entropy, which keeps it
            // (a token's shape), as any field whose name is not secret.
            &["prod", "x", "https", "k8s.example.test", "https://k8s.example.test:6443"],
        ),
        (
            "home/.config/gh/hosts.yml",
            "github.com:\n    user: fakeuser\n    oauth_token: gho_FAKE0123456789abcdefABCDEF\n    git_protocol: https\n",
            &["gho_FAKE0123456789abcdefABCDEF"],
            &["fakeuser", "https"],
        ),
        (
            "home/.aws/credentials",
            "[default]\naws_access_key_id = AKIAFAKE0123456789XY\naws_secret_access_key = FAKEwJalrXUtnFEMI/K7MDENG/bPxRfiCY\nregion = eu-west-1\n",
            &["FAKEwJalrXUtnFEMI/K7MDENG/bPxRfiCY"],
            &["[default]", "eu-west-1"],
        ),
        (
            ".git-credentials",
            "https://fakeuser:ghp_FAKEgitcred0123456789@github.com\n",
            &["ghp_FAKEgitcred0123456789"],
            &["github.com", "fakeuser"],
        ),
        (
            "server.key",
            "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCFAKEline1\nAbCdEfGhIjKlMnOpQrStUvWxYz0123456789line2\n-----END PRIVATE KEY-----\n",
            &[
                "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCFAKEline1",
                "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789line2",
            ],
            &["-----BEGIN PRIVATE KEY-----"],
        ),
        (
            ".env",
            "export API_KEY=\"sk-live-4f9c2e7a1b3d5f60FAKE\"\nDATABASE_URL=postgres://app:Pa55-w0rd-q@db.internal:5432/app\nAWS_REGION=eu-west-1\nS3_BUCKET=acme-prod-2024\nGOOGLE_CLIENT_ID=123456-abc.apps.googleusercontent.com\nDATABASE_HOST=db.internal.example.com\nAPP_NAME=AcmeDashboard\nPRIVATE_KEY=\"-----BEGIN KEY-----\nQWxhZGRpbjpvcGVuIHNlc2FtZQFAKEline\n-----END KEY-----\"\nRANDOM_LOOKING=Zx8Qp2Lm9Vt4Rk7Wn3Hy\n",
            &[
                "sk-live-4f9c2e7a1b3d5f60FAKE",
                "Pa55-w0rd-q",
                "QWxhZGRpbjpvcGVuIHNlc2FtZQFAKEline",
                "Zx8Qp2Lm9Vt4Rk7Wn3Hy",
            ],
            &[
                "eu-west-1",
                "123456-abc.apps.googleusercontent.com",
                "db.internal.example.com",
                "postgres",
                "5432",
            ],
        ),
    ];
    for (path, text, secret, public) in cases {
        let found = kept(path, text);
        for value in *secret {
            assert!(
                found.contains(&value.to_string()),
                "{path}: {value} not kept: {found:?}"
            );
        }
        for value in *public {
            assert!(
                !found.contains(&value.to_string()),
                "{path}: {value} kept: {found:?}"
            );
        }
        assert!(extract(Path::new(path), text).recognized, "{path}");
    }
}

/// The app reads YAML line by line (it ships no YAML parser): on the shapes
/// secret files write, it keeps what a full parser's tree would.
#[test]
fn yaml_read_by_lines_keeps_what_a_parser_would() {
    let docs = [
        // A kubeconfig: lists, maps, a token, key data in base64.
        "apiVersion: v1\nclusters:\n- cluster:\n    certificate-authority-data: TFMwdExTMUNSVWRKVGlCRFJWSlU=\n    server: https://k8s.example.test:6443\n  name: prod\ncontexts:\n- context:\n    cluster: prod\n    user: admin\n  name: prod\ncurrent-context: prod\nkind: Config\nusers:\n- name: admin\n  user:\n    client-key-data: LS0tLS1CRUdJTkZha2VLZXlEYXRhOTg3NjU0MzIx\n    token: \"Kb7f3a9c2e1d4b6a8f0e2c4a6b8d0f1e3a5c7\" # the admin's\n",
        // gh's hosts.yml.
        "github.com:\n    user: fakeuser\n    oauth_token: Gh0123456789abcdefABCDEF0123\n    git_protocol: https\n",
        // A block scalar, single quotes, a comment, a document marker.
        "---\n# made by the test\napi:\n  key: 'Sq-it''s-9f8e7d6c5b4a3210'\n  private_key: |\n    -----BEGIN PRIVATE KEY-----\n    MIIEvQIBADANBgkqhkiG9w0BAQEFAASCFake0123\n    AbCdEfGhIjKlMnOpQrStUvWxYz9876543210\n    -----END PRIVATE KEY-----\n  region: eu-west-1\n",
        // A document written as JSON.
        "{\"password\": \"Js-0a1b2c3d4e5f6g7h\", \"host\": \"db.example.test\"}",
    ];
    for doc in docs {
        let by_lines = kept("secrets.yaml", doc);
        let tree: serde_json::Value = serde_yaml::from_str(doc).unwrap();
        let mut by_parser = Kept {
            values: Vec::new(),
            min: MIN_VALUE_CHARS,
        };
        super::tree(&tree, None, &mut by_parser);
        let (mut a, mut b) = (by_lines.clone(), by_parser.values);
        a.sort();
        b.sort();
        assert_eq!(a, b, "{doc}");
        assert!(!by_lines.is_empty(), "{doc}");
        assert!(extract(Path::new("secrets.yaml"), doc).recognized);
    }
    assert!(kept("secrets.yaml", docs[0])
        .contains(&"Kb7f3a9c2e1d4b6a8f0e2c4a6b8d0f1e3a5c7".to_string()));
    assert!(kept("secrets.yaml", docs[2]).contains(&"Sq-it's-9f8e7d6c5b4a3210".to_string()));
    assert!(!extract(Path::new("secrets.yaml"), "just words, no field\n").recognized);
}

/// D1c: what is not kept by design, said in the addendum: under a field
/// named as a secret, a value shorter than four characters or trivial (a
/// PIN, a numeric password); under one not named, a value shorter than
/// eight or of a public form (a number, words in lower case). A
/// dictionary password under a named field is kept.
#[test]
fn short_and_dictionary_passwords_are_not_kept() {
    for text in [
        "PIN=48213\n",
        "ACCOUNT=12345678901\n",
        "SHORT=abc1234\n",
        "DB_PASSWORD=abc\n",
        "DB_PASSWORD=12345678\n",
        "API_KEY=1234\n",
        "ADMIN=correcthorsebattery\n",
    ] {
        assert!(kept(".env", text).is_empty(), "{text}");
    }
    for (text, value) in [
        ("PASS=Hk7!x2\n", "Hk7!x2"),
        ("DB_PASSWORD=changeme\n", "changeme"),
        ("DB_PASSWORD=${OTHER_PASSWORD}\n", "${OTHER_PASSWORD}"),
        ("DB_PASSWORD=correcthorsebattery\n", "correcthorsebattery"),
        ("ADMIN_PASSWORD=sunshine-dragon\n", "sunshine-dragon"),
        ("DB_PASSWORD=$ecretPa55\n", "$ecretPa55"),
        ("API_KEY=ab12\n", "ab12"),
    ] {
        assert_eq!(kept(".env", text), vec![value.to_string()], "{text}");
    }
}

/// Fail closed: in a secret file every field's value is kept, whatever its
/// field's name; no name leaves a value out (the fifth review's holes:
/// `SUPPORT_TOKEN` read as `port`, `Authorization`, `PASSWORD1`, `SECRET2`
/// and `AUTH_HEADER` lost). A value with blanks is kept in pieces too.
#[test]
fn every_field_of_a_secret_file_is_kept_whatever_its_name() {
    for key in [
        "Authorization",
        "PASSWORD1",
        "SECRET2",
        "AUTH_HEADER",
        "SUPPORT_TOKEN",
        "PASSPORT_SECRET",
        "GHOST_TOKEN",
        "AUTH_URL_SECRET",
        "PORT_LABEL",
        "SUPPORT_EMAIL",
        "HOST_ALIAS",
        "APP_NAME",
        "TOKEN_TYPE_NOTE",
    ] {
        let text = format!("{key}=Kq-plain-value-9\n");
        assert_eq!(
            kept(".env", &text),
            vec!["Kq-plain-value-9".to_string()],
            "{text}"
        );
        let json = format!("{{\"{key}\": \"Kq-plain-value-9\"}}");
        assert_eq!(
            kept("credentials.json", &json),
            vec!["Kq-plain-value-9".to_string()],
            "{json}"
        );
    }
    let header = kept(".env", "AUTH_HEADER=Bearer Zq81-plain-token-x\n");
    assert!(
        header.contains(&"Zq81-plain-token-x".to_string()),
        "{header:?}"
    );
    assert!(
        header.contains(&"Bearer Zq81-plain-token-x".to_string()),
        "{header:?}"
    );
    // A name by a root or with trailing digits is named: a password of
    // lower-case words, which a field not named leaves out, is kept.
    for key in [
        "Authorization",
        "PASSWORD1",
        "SECRET2",
        "clientSecret",
        "x_authtoken",
    ] {
        let text = format!("{key}=correcthorsebattery\n");
        assert_eq!(
            kept(".env", &text),
            vec!["correcthorsebattery".to_string()],
            "{text}"
        );
    }
    assert!(kept(".env", "ADMIN=correcthorsebattery\n").is_empty());
    // Its pieces cut on blanks are kept from eight: not `Bearer`.
    assert!(!header.contains(&"Bearer".to_string()), "{header:?}");
    // A named setting of a trivial form, a setting in lower case: not kept.
    assert!(kept(".npmrc", "always-auth=true\n").is_empty());
    assert!(kept(".env", "NODE_ENV=production\n").is_empty());
    let yaml = kept(
        "secrets.yaml",
        "headers:\n  Authorization: Basic dXNlcjpwYXNzd29yZA==\n",
    );
    assert!(
        yaml.contains(&"dXNlcjpwYXNzd29yZA==".to_string()),
        "{yaml:?}"
    );
    // A value that is not an address, though it holds `://`: kept whole.
    let odd = kept(
        ".env",
        "DB_PASSWORD=a b://c-d-e-f\nTOKEN=x_y://zq-81-plain\n",
    );
    for value in ["a b://c-d-e-f", "x_y://zq-81-plain"] {
        assert!(odd.contains(&value.to_string()), "{value}: {odd:?}");
    }
    // A token in an address's path, in plain words: kept.
    assert!(kept(
        ".env",
        "HOOK=https://hooks.example.test/services/Zq81-long-hook-word\n"
    )
    .contains(&"Zq81-long-hook-word".to_string()));
    // An address gives its password whatever its field.
    let url = kept(
        ".env",
        "DATABASE_URL=postgres://app:Pa55-w0rd-q@db.internal:5432/app\n",
    );
    for value in [
        "postgres://app:Pa55-w0rd-q@db.internal:5432/app",
        "Pa55-w0rd-q",
    ] {
        assert!(url.contains(&value.to_string()), "{value}: {url:?}");
    }
    for value in ["postgres", "5432", "app", "db.internal"] {
        assert!(!url.contains(&value.to_string()), "{value}: {url:?}");
    }
}

/// An address is kept whole and in pieces, cut on `/ ? # & = : @ ;`, as
/// written and decoded: a token in the fragment, a piece of the query
/// without `=`, a password in percent escapes, a token in the path. Whole,
/// it is left out only when none of its pieces is kept and it holds no
/// password.
#[test]
fn an_address_is_kept_whole_and_in_pieces() {
    let cases: &[(&str, &[&str])] = &[
        (
            "CALLBACK=https://h.example.test/cb#access_token=Zq81plainfragtoken\n",
            &[
                "Zq81plainfragtoken",
                "https://h.example.test/cb#access_token=Zq81plainfragtoken",
            ],
        ),
        (
            "HOOK=https://h.example.test/x?Zq81plainquerytoken\n",
            &[
                "Zq81plainquerytoken",
                "https://h.example.test/x?Zq81plainquerytoken",
            ],
        ),
        (
            "DATABASE_URL=postgres://app:eu%2Dwest%2D1@db.internal:5432/app\n",
            &["eu-west-1", "eu%2Dwest%2D1"],
        ),
        (
            "DATABASE_URL=postgres://app:p%40ss%2Fw0rd-x@db.internal:5432/app\n",
            &["p@ss/w0rd-x", "p%40ss%2Fw0rd-x"],
        ),
        (
            "SLACK=https://hooks.slack.com/services/T0123ABCD/B0456EFGH/XXXXabcdXXXXabcdXXXXabcd\n",
            &[
                "T0123ABCD",
                "B0456EFGH",
                "XXXXabcdXXXXabcdXXXXabcd",
                "https://hooks.slack.com/services/T0123ABCD/B0456EFGH/XXXXabcdXXXXabcdXXXXabcd",
            ],
        ),
        (
            "HOOK=https://h.example.test/a/Zq81%2Dplain%2Dpath%2Dtoken\n",
            &["Zq81-plain-path-token", "Zq81%2Dplain%2Dpath%2Dtoken"],
        ),
        (
            "AUTH_HEADER=Bearer https://h.example.test/t;sid=Zq81plainsemitoken\n",
            &["Zq81plainsemitoken"],
        ),
    ];
    for (text, values) in cases {
        let found = kept(".env", text);
        for value in *values {
            assert!(
                found.contains(&value.to_string()),
                "{text}: {value} not kept: {found:?}"
            );
        }
    }
    // Under a field not named, an address with no element kept is public:
    // nothing of it is kept.
    let server = kept(".env", "SERVER=https://k8s.example.test:6443\n");
    assert!(server.is_empty(), "{server:?}");
    for value in ["https", "6443", "k8s.example.test"] {
        assert!(!server.contains(&value.to_string()), "{value}: {server:?}");
    }
    // A `k=v` value is kept whole, whatever it holds: a secret cut by
    // `/ : @` into short pieces does not escape.
    let query = kept(".env", "URL=https://h.example.test/x?code=ab/cd:ef@gh\n");
    assert!(query.contains(&"ab/cd:ef@gh".to_string()), "{query:?}");
    // A `k=v` value is judged by its key: named, from four; not named,
    // from eight and outside the public forms.
    let named = kept(
        ".env",
        "URL=https://h.example.test/x?token=ab12&q=cd34&mode=production\n",
    );
    assert!(named.contains(&"ab12".to_string()), "{named:?}");
    for value in ["cd34", "production"] {
        assert!(!named.contains(&value.to_string()), "{value}: {named:?}");
    }
    // A piece that is not a `k=v` is kept only when it reads as a token.
    let pieces = kept(
        ".env",
        "URL=https://h.example.test/services/callback/v2/Ab12cd34\n",
    );
    assert!(pieces.contains(&"Ab12cd34".to_string()), "{pieces:?}");
    for value in ["services", "callback"] {
        assert!(!pieces.contains(&value.to_string()), "{value}: {pieces:?}");
    }
}

/// The rule after the second measure (ADR-0126 addendum): `session` and
/// `signature` no longer name a field; an address under a field not named
/// is kept whole only when one of its elements is; words separated by
/// blanks are not kept under a field not named (since the seventh pass, by
/// D6-1b: a value with a blank is never a secret's shape there).
#[test]
fn the_rule_after_the_second_measure() {
    assert!(kept(".env", "SESSION_DRIVER=database\n").is_empty());
    assert!(kept(".env", "SESSION=database\n").is_empty());
    assert_eq!(
        kept(".env", "SESSION=Ab12cd34ef\n"),
        vec!["Ab12cd34ef".to_string()]
    );
    for key in [
        "SESSION_SECRET",
        "SESSION_TOKEN",
        "SESSION_KEY",
        "SIGNATURE_KEY",
    ] {
        let text = format!("{key}=database\n");
        assert_eq!(kept(".env", &text), vec!["database".to_string()], "{text}");
    }
    assert!(kept(".env", "EVENT_SIGNATURE=localhost\n").is_empty());
    for key in ["COOKIE", "LOG_SALT"] {
        let text = format!("{key}=database\n");
        assert_eq!(kept(".env", &text), vec!["database".to_string()], "{text}");
    }
    // A public address, under a field not named: nothing kept.
    assert!(kept(".env", "API=https://api.example.test/v1/items\n").is_empty());
    // The same address with a token in its query: kept whole, and the token.
    let token = "Zq81plainquerytokenX";
    let with = kept(
        ".env",
        &format!("API=https://api.example.test/v1/items?token={token}\n"),
    );
    for value in [
        format!("https://api.example.test/v1/items?token={token}"),
        token.to_string(),
    ] {
        assert!(with.contains(&value), "{value}: {with:?}");
    }
    // Under a field named as a secret, the address whole is kept always.
    assert_eq!(
        kept(".env", "SECRET_URL=https://h/x\n"),
        vec!["https://h/x".to_string()]
    );
    // Words with blanks: left out under a field not named only.
    assert!(kept(".env", "SCOPE=openid email\n").is_empty());
    assert_eq!(
        kept(".env", "DB_PASSWORD=openid email\n"),
        vec!["openid email".to_string()]
    );
}

/// What leaves a value out is its form alone, the whole value compared: a
/// region, a boolean, a number, a section line, a public OAuth client.
/// A field whose name says a secret keeps even those forms.
#[test]
fn only_a_public_value_form_leaves_a_value_out() {
    for value in [
        "eu-west-1",
        "us-gov-west-1",
        "12345678",
        "3.14159265",
        "[default]",
        "123456-abc.apps.googleusercontent.com",
        "postgresql",
        "mongodb+srv",
        "TRUE",
        // A phrase under a field not named: never a secret's shape (D6-1b).
        "two  blanks",
        "a lowercase phrase of thirty",
        "api.github.com",
        "db.internal.example",
        "callback-services",
        "response_type",
        "production",
        "localhost",
        "Api.GitHub.com",
        "openid email",
        "two words-and_more",
    ] {
        let text = format!("SETTING={value}\n");
        assert!(kept(".env", &text).is_empty(), "{text}");
    }
    for value in [
        "eu-west-1x",
        "eu-west-12",
        "eu-west-1-a",
        "[abc][def]",
        // Letters and digits, and no host name (D6-3): kept.
        "v1.2.3-beta",
        "db.internal.example2",
        "callback2",
        "Callback-services",
        "a-lowercase-phrase-of-thirty-chars",
        "user@example.com",
    ] {
        let text = format!("SETTING={value}\n");
        assert_eq!(kept(".env", &text), vec![value.to_string()], "{text}");
    }
    // A field named as a secret: neither the words in lower case nor the
    // host name apply; a trivial form still does (a numeric password).
    assert!(kept(".env", "DB_PASSWORD=12345678\n").is_empty());
    for value in ["api.github.com", "localhost-dev"] {
        let text = format!("DB_PASSWORD={value}\n");
        assert_eq!(kept(".env", &text), vec![value.to_string()], "{text}");
    }
    assert_eq!(
        kept(".env", "DB_PASSWORD=correcthorsebattery\n"),
        vec!["correcthorsebattery".to_string()]
    );
}

/// In a secret field, any shape is the secret: a password that reads as an
/// email, a path, a host or a region.
#[test]
fn a_secret_field_keeps_its_value_whatever_its_shape() {
    for value in [
        "p@ss.word",
        "/abc/def/ghi",
        "db.internal.example",
        "eu-west-1",
        "user@example.com",
        "arn:aws:iam::1",
        "correcthorsebattery",
        "localhost-dev",
    ] {
        let dotenv = format!("DB_PASSWORD={value}\n");
        assert_eq!(kept(".env", &dotenv), vec![value.to_string()], "{dotenv}");
        let json = format!("{{\"password\": \"{value}\"}}");
        assert_eq!(
            kept("credentials.json", &json),
            vec![value.to_string()],
            "{json}"
        );
        let netrc = format!("machine h login u password {value}\n");
        assert_eq!(kept(".netrc", &netrc), vec![value.to_string()], "{netrc}");
    }
}

/// A format not known, or a file that does not read as its format: tokens
/// of high entropy only.
#[test]
fn an_unknown_format_keeps_its_tokens_of_high_entropy() {
    let text = "token for the deploy: Zx8Qp2Lm9Vt4Rk7Wn3Hy, region eu-west-1, host db.internal.example.com\n";
    let found = extract(Path::new("secrets"), text);
    assert!(!found.recognized);
    assert_eq!(found.values, vec!["Zx8Qp2Lm9Vt4Rk7Wn3Hy".to_string()]);
    let broken = extract(
        Path::new("credentials.json"),
        "{\"client_secret\": \"GOCSPX-FAKE-abcdef1234\",",
    );
    assert!(!broken.recognized);
    assert_eq!(broken.values, vec!["GOCSPX-FAKE-abcdef1234".to_string()]);
    assert!(extract(Path::new("a.p12"), "\u{0}\u{1}binary")
        .values
        .is_empty());
}

fn fake_token(prefix: &str) -> String {
    format!("{prefix}{}", uuid::Uuid::new_v4().simple())
}

/// Fake secret files as projects write them, each format of the table:
/// secrets with public settings beside them.
fn fake_files() -> Vec<(&'static str, String)> {
    let t = fake_token;
    vec![
        (".env", format!(
            "API_KEY={}\nSTRIPE_SECRET_KEY=sk_live_{}\nDATABASE_URL=postgres://app:{}@db.internal:5432/app\nAWS_REGION=eu-west-1\nS3_BUCKET=acme-prod-2024\nGOOGLE_CLIENT_ID=123456-abc.apps.googleusercontent.com\nNEXT_PUBLIC_API_URL=https://api.example.com\nSENTRY_DSN=https://{}@o123.ingest.sentry.io/456\nLOG_LEVEL=warn\nPORT=3000\nNODE_ENV=production\nAPP_NAME=AcmeDashboard\nSESSION_SECRET={}\nJWT_SECRET={}\nOAUTH_CALLBACK=https://app.example.com/oauth/callback?response_type=code&client_id=123456-abc.apps.googleusercontent.com&scope=openid%20email#state=xyz\nSLACK_WEBHOOK=https://hooks.slack.com/services/T{}/B{}/{}\nAUTH_HEADER=Bearer {}\nSESSION_DRIVER=database\n",
            t("sk-"), t(""), t("Pw-"), t(""), t(""), t(""), &t("").to_uppercase()[..10], &t("").to_uppercase()[..10], t(""), t("")
        )),
        (".npmrc", format!("registry=https://registry.npmjs.org/\n//registry.npmjs.org/:_authToken=npm_{}\nalways-auth=true\n", t(""))),
        (".netrc", format!("machine api.github.com login fakeuser password ghp_{}\n", t(""))),
        (".pgpass", format!("db.internal:5432:app:appuser:{}\n", t("Pg-"))),
        ("credentials.json", format!(
            "{{\"installed\":{{\"client_id\":\"123-x.apps.googleusercontent.com\",\"client_secret\":\"GOCSPX-{}\",\"project_id\":\"acme-prod-2024\",\"redirect_uris\":[\"http://localhost\"]}}}}",
            t("")
        )),
        ("home/.docker/config.json", format!("{{\"auths\":{{\"https://index.docker.io/v1/\":{{\"auth\":\"{}\"}}}}}}", {
            base64::engine::general_purpose::STANDARD.encode(format!("fakeuser:{}", t("Dk-")))
        })),
        ("home/.kube/config", format!(
            "apiVersion: v1\nclusters:\n- cluster:\n    server: https://k8s.example.com:6443\n  name: prod\ncontexts:\n- context:\n    cluster: prod\n    user: admin\n  name: prod\ncurrent-context: prod\nusers:\n- name: admin\n  user:\n    token: eyJ{}\n",
            t("")
        )),
        ("home/.aws/credentials", format!(
            "[default]\naws_access_key_id = AKIA{}\naws_secret_access_key = {}\nregion = eu-west-1\n",
            &t("").to_uppercase()[..16], t("")
        )),
        ("home/.config/gh/hosts.yml", format!("github.com:\n    user: fakeuser\n    oauth_token: gho_{}\n    git_protocol: https\n", t(""))),
        ("terraform.tfstate", format!(
            "{{\"version\":4,\"outputs\":{{\"db_password\":{{\"value\":\"{}\",\"sensitive\":true}},\"bucket\":{{\"value\":\"acme-prod-2024\",\"sensitive\":false}}}}}}",
            t("")
        )),
        ("server.key", format!(
            "-----BEGIN PRIVATE KEY-----\nMIIE{}\n{}\n-----END PRIVATE KEY-----\n",
            t(""), t("")
        )),
        (".git-credentials", format!("https://fakeuser:ghp_{}@github.com\n", t(""))),
        ("service-account.json", format!(
            "{{\"type\":\"service_account\",\"project_id\":\"acme-prod-2024\",\"private_key_id\":\"{}\",\"private_key\":\"-----BEGIN PRIVATE KEY-----\\n{}\\n-----END PRIVATE KEY-----\\n\",\"client_email\":\"deploy@acme-prod-2024.iam.gserviceaccount.com\",\"client_id\":\"104857600123456789012\",\"auth_uri\":\"https://accounts.google.com/o/oauth2/auth\",\"token_uri\":\"https://oauth2.googleapis.com/token\",\"universe_domain\":\"googleapis.com\"}}",
            t(""), t("")
        )),
    ]
}

/// D1d: the values kept from realistic fake secret files are found in the
/// source files of real repositories (their code only, never a secret file
/// of theirs) as rarely as measured. `SUBROSA_FP_REPOS` names the folders
/// (separated by `:`); ignored without it.
#[test]
#[ignore = "reads the source code of repositories on this disk"]
fn the_false_positives_are_measured_on_real_repositories() {
    let Some(repos) = std::env::var_os("SUBROSA_FP_REPOS") else {
        return;
    };
    const SOURCE: &[&str] = &[
        "rs", "ts", "tsx", "js", "jsx", "mjs", "py", "go", "swift", "kt", "java", "rb", "md",
        "json", "yaml", "yml", "toml", "html", "css", "sql", "sh",
    ];
    const SKIP: &[&str] = &[
        "node_modules",
        "target",
        ".git",
        "dist",
        "build",
        ".venv",
        "venv",
    ];
    let mut files: Vec<(String, String)> = Vec::new();
    for repo in std::env::split_paths(&repos) {
        let mut stack = vec![repo.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(listing) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in listing.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if path.is_dir() {
                    if !SKIP.contains(&name.as_str()) {
                        stack.push(path);
                    }
                    continue;
                }
                let relative = path.strip_prefix(&repo).unwrap_or(&path);
                // Never a secret file of theirs, never a template of one.
                if super::super::secret_names::is_secret_path(relative)
                    || name.to_lowercase().contains(".env")
                    || name.to_lowercase().contains("credential")
                {
                    continue;
                }
                let source = path
                    .extension()
                    .is_some_and(|e| SOURCE.contains(&e.to_string_lossy().as_ref()));
                if source && entry.metadata().is_ok_and(|m| m.len() < 2_000_000) {
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        files.push((path.to_string_lossy().into_owned(), text));
                    }
                }
            }
        }
    }
    let lowered: Vec<String> = files.iter().map(|(_, text)| text.to_lowercase()).collect();
    let mut kept_values = Vec::new();
    for (path, text) in fake_files() {
        let found = extract(Path::new(path), &text);
        assert!(found.recognized, "{path}");
        kept_values.extend(found.values);
    }
    let mut hits = Vec::new();
    for (at, (path, text)) in files.iter().enumerate() {
        for value in &kept_values {
            let found = text.contains(value.as_str())
                || (value.chars().count() >= super::super::secret_values::CASE_BLIND_CHARS
                    && lowered[at].contains(&value.to_lowercase()));
            if found {
                hits.push((path.clone(), value.clone()));
            }
        }
    }
    eprintln!(
        "false positives: {} source files of {} repositories, {} values kept from {} fake secret files; files holding a kept value: {} ({} hits)",
        files.len(),
        std::env::split_paths(&repos).count(),
        kept_values.len(),
        fake_files().len(),
        hits.iter().map(|(path, _)| path).collect::<std::collections::HashSet<_>>().len(),
        hits.len()
    );
    for (path, value) in &hits {
        eprintln!("  {path}: {value}");
    }
    // What reading lines and `KEY=` alone (the fifth pass) kept besides,
    // and the files that would have been refused for it.
    let settings = [
        "eu-west-1",
        "acme-prod-2024",
        "123456-abc.apps.googleusercontent.com",
        "https://api.example.com",
        "AcmeDashboard",
        "production",
        "[default]",
        "https://registry.npmjs.org/",
        "https://k8s.example.com:6443",
        "db.internal",
    ];
    let would = files
        .iter()
        .filter(|(_, text)| settings.iter().any(|s| text.contains(s)))
        .count();
    eprintln!("files that hold a public setting of the same fake files (refused had it been kept): {would}");
    // The value form "an address, whole": the addresses of the fake files,
    // and the files that would be refused if they were kept whole.
    let addresses = [
        "https://registry.npmjs.org/",
        "https://api.example.com",
        "http://localhost",
        "https://index.docker.io/v1/",
        "https://accounts.google.com/o/oauth2/auth",
        "https://oauth2.googleapis.com/token",
        "https://k8s.example.com:6443",
    ];
    let by_address = files
        .iter()
        .filter(|(_, text)| addresses.iter().any(|a| text.contains(a)))
        .count();
    eprintln!("files that hold an address of the fake files (refused had addresses been kept whole): {by_address}");
    assert!(files.len() > 100, "too few source files read");
    // The target set after the measures (ADR-0126 addendum): fewer than one
    // source file in a hundred holds a value kept; every hit is printed
    // above. Measured with the rule decided: 1 of 21,730 (the token
    // endpoint of a service account, under `token_uri`, a field named as a
    // secret whose address is kept whole).
    let refused: std::collections::HashSet<&String> = hits.iter().map(|(path, _)| path).collect();
    assert!(
        refused.len() * 100 < files.len(),
        "{} of {} source files hold a kept value",
        refused.len(),
        files.len()
    );
}

/// The values kept from the same fake files hold no public setting.
#[test]
fn the_fake_files_keep_no_public_form() {
    for (path, text) in fake_files() {
        let found = extract(Path::new(path), &text);
        assert!(found.recognized, "{path}");
        assert!(!found.values.is_empty(), "{path}");
        // Public by their form, pieces of an address that read as no token,
        // and addresses that hold no element kept.
        for public in [
            "eu-west-1",
            "123456-abc.apps.googleusercontent.com",
            "123-x.apps.googleusercontent.com",
            "https",
            "[default]",
            "3000",
            "true",
            "production",
            "api.github.com",
            "registry.npmjs.org",
            "github.com",
            "services",
            "callback",
            "code",
            "Bearer",
            "database",
            "openid email",
            "https://registry.npmjs.org/",
            "http://localhost",
            "https://api.example.com",
        ] {
            assert!(
                !found.values.iter().any(|v| v == public),
                "{path}: {public}"
            );
        }
    }
}

/// The sixth audit's cases (`essais6/audit6_extract_tests.rs`), each with
/// what the seventh pass keeps (D6-1b, D6-3). Fake values only.
#[test]
fn the_sixth_audits_cases() {
    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJyb2xlIjoic2VydmljZSJ9.Qm9vVGhpc0lzQUZha2VTaWduYXR1cmUx";
    let kept_cases: Vec<(&str, String, &str)> = vec![
        (".env", "ADMIN_PW=correcthorsebattery\n".into(), "correcthorsebattery"),
        (".env", "ADMIN_PW=purple monkey dish\n".into(), "purple monkey dish"),
        (".env", "DB_PASSCODE=sunsetboulevard\n".into(), "sunsetboulevard"),
        (".env", "WIFI_PSK=hunter\n".into(), "hunter"),
        (".env", "DOOR_PIN=ab12\n".into(), "ab12"),
        (".env", format!("SUPABASE_SERVICE_ROLE={jwt}\n"), jwt),
        (".env", "MAPBOX_DOWNLOADS=sk.a1b2c3d4e5.f6g7h8i9\n".into(), "sk.a1b2c3d4e5.f6g7h8i9"),
        (".env", "CONN_STRING=Server=db;User Id=sa;Password=Hunter2024!;\n".into(), "Hunter2024!"),
        (
            "credentials.json",
            "{\"ConnectionStrings\":{\"Default\":\"Server=db;Database=app;User Id=sa;Password=Hunter2024!;\"}}".into(),
            "Hunter2024!",
        ),
        (".env", "JDBC_URL=jdbc:postgresql://db:5432/app?user=app&password=Secret12345\n".into(), "Secret12345"),
        (".env", "JDBC_MS=jdbc:sqlserver://db:1433;databaseName=app;password=Secret67890\n".into(), "Secret67890"),
        // A JDBC address with its password in `user:pass@`: no `k=v` pair
        // gives it, only the address read with its `jdbc:` scheme.
        (".env", "JDBC_URL=jdbc:mysql://app:Secret-Pass-9@db:3306/app\n".into(), "Secret-Pass-9"),
        (".env", "MONGO_URI=mongodb+srv://user:p%40ssw0rd@cluster0.x.mongodb.net/?retryWrites=true\n".into(), "p@ssw0rd"),
        (".env", "REDIS_URL=redis://:mypass1@cache:6379/0\n".into(), "mypass1"),
        ("terraform.tfvars", "db = { password = \"hunterhunter2\" }\n".into(), "hunterhunter2"),
        (".credentials", "password=hunterhunter2\nuser=bob\n".into(), "hunterhunter2"),
        ("secrets", "db_password: hunterhunter2\n".into(), "hunterhunter2"),
        (
            ".config/gcloud/credentials.db",
            "SQLite format 3\u{0}\u{0}refresh_token1//0gFAKErefreshTOKEN123456\n".into(),
            "refresh_token1//0gFAKErefreshTOKEN123456",
        ),
        (".npmrc", "//registry.npmjs.org/:_authToken=npm_FAKEa1b2c3d4e5f6g7h8i9\n".into(), "npm_FAKEa1b2c3d4e5f6g7h8i9"),
        (".netrc", "machine api.example.test login fakeuser password ghp_FAKE0123456789abcdef\n".into(), "ghp_FAKE0123456789abcdef"),
        (".pgpass", "db.internal:5432:app:appuser:Fake-Pg-Pass-77\n".into(), "Fake-Pg-Pass-77"),
        (".env", "S3_BUCKET=subrosa-media-prod2\n".into(), "subrosa-media-prod2"),
        // A host whose label reads as a token is no host name (D6-3).
        (
            ".env",
            "SERVICE=a1b2c3d4e5f6g7h8i9j0.example.com\n".into(),
            "a1b2c3d4e5f6g7h8i9j0.example.com",
        ),
    ];
    for (path, text, value) in &kept_cases {
        let found = kept(path, text);
        assert!(
            found.contains(&value.to_string()),
            "{path}: {value} not kept: {found:?}"
        );
    }
    // Not kept: a phrase or a name under a field not named (D6-1b), and
    // what D1c says (a PIN, a number).
    for (path, text) in [
        (".env", "APP_NAME=\"Sub Rosa\"\n"),
        (".env", "VITE_APP_TITLE=\"Carpe Diem\"\n"),
        (".env", "SENTRY_ORG=carpe-diem\n"),
        (".env", "BUNDLE_ID=xyz.carpediem.subrosa\n"),
        (
            ".env",
            "OPERATOR_BASE=https://carpe-diem.xyz/api/operator/v1\n",
        ),
        (".env", "PIN=4821\n"),
        (".env", "RECOVERY_CODES=84629375028461\n"),
    ] {
        assert!(kept(path, text).is_empty(), "{path}: {text}");
    }
}
