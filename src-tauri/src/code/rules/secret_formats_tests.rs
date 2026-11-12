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
        let mut by_parser = Kept::new(MIN_VALUE_CHARS);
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
        // A default credential, even named (D7-2).
        "DB_PASSWORD=changeme\n",
    ] {
        assert!(kept(".env", text).is_empty(), "{text}");
    }
    for (text, value) in [
        ("PASS=Hk7!x2\n", "Hk7!x2"),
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
        let text = format!("{key}=Kq7xP2mZ9vL4nR8tW3yBfH6d\n");
        assert_eq!(
            kept(".env", &text),
            vec!["Kq7xP2mZ9vL4nR8tW3yBfH6d".to_string()],
            "{text}"
        );
        let json = format!("{{\"{key}\": \"Kq7xP2mZ9vL4nR8tW3yBfH6d\"}}");
        assert_eq!(
            kept("credentials.json", &json),
            vec!["Kq7xP2mZ9vL4nR8tW3yBfH6d".to_string()],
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
    // A token in an address's path, with a secret's shape: kept (since the
    // eleventh pass, twenty characters at the entropy, D10-4).
    assert!(kept(
        ".env",
        "HOOK=https://hooks.example.test/services/Zq81-long-hook-word-Kq8z\n"
    )
    .contains(&"Zq81-long-hook-word-Kq8z".to_string()));
    // An address gives its password whatever its field, and never itself
    // whole (D10-4).
    let url = kept(
        ".env",
        "DATABASE_URL=postgres://app:Pa55-w0rd-q@db.internal:5432/app\n",
    );
    assert_eq!(url, ["Pa55-w0rd-q"]);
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
            &["Zq81plainfragtoken"],
        ),
        (
            "HOOK=https://h.example.test/x?Zq81plainquerytokenXY\n",
            &["Zq81plainquerytokenXY"],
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
            "SLACK=https://hooks.slack.com/services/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\n",
            &["Zq81xK7pQ2mZ9vL4nR8tW3yB"],
        ),
        (
            "HOOK=https://h.example.test/a/Zq81%2Dplain%2Dpath%2Dtoken\n",
            &["Zq81-plain-path-token", "Zq81%2Dplain%2Dpath%2Dtoken"],
        ),
        (
            "AUTH_HEADER=Bearer https://h.example.test/t;sid=Zq81xK7pQ2mZ9vL4nR8tW3yB\n",
            &["Zq81xK7pQ2mZ9vL4nR8tW3yB"],
        ),
        // Under a field not named, an address alone with one `k=v` and no
        // `;` or `&`: only the query's reading keeps the value (the pairs'
        // reading does not apply).
        (
            "HOOK=https://h.example.test/x?ref=Zq81xK7pQ2mZ9vL4nR8tW3yB\n",
            &["Zq81xK7pQ2mZ9vL4nR8tW3yB"],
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
        // An address is never kept whole (D10-4), nor its host alone (a
        // named phrase that holds one, `Bearer https://...`, is kept as
        // the phrase it is).
        assert!(
            !found
                .iter()
                .any(|value| (value.contains("://") && !value.contains(' '))
                    || ["h.example.test", "hooks.slack.com", "db.internal"]
                        .contains(&value.as_str())),
            "{text}: {found:?}"
        );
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
    let query = kept(".env", "URL=https://h.example.test/x?token=ab/cd:ef@gh\n");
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
    // A piece that is not a `k=v` is kept only when it has a secret's
    // shape (D10-4: twenty characters at the entropy, or a known prefix).
    let pieces = kept(
        ".env",
        "URL=https://h.example.test/services/callback/v2/Ab12cd34/Ab12cd34Ef56gh78Ij90kL\n",
    );
    assert_eq!(pieces, ["Ab12cd34Ef56gh78Ij90kL"], "{pieces:?}");
    for value in ["services", "callback"] {
        assert!(!pieces.contains(&value.to_string()), "{value}: {pieces:?}");
    }
}

/// The rule after the second measure (ADR-0126 addendum): `session` and
/// `signature` no longer name a field; an address is never kept whole
/// (since the eleventh pass, D10-4), only its secret elements; words separated by
/// blanks are not kept under a field not named (since the seventh pass, by
/// D6-1b: a value with a blank is never a secret's shape there).
#[test]
fn the_rule_after_the_second_measure() {
    assert!(kept(".env", "SESSION_DRIVER=database\n").is_empty());
    assert!(kept(".env", "SESSION=database\n").is_empty());
    assert_eq!(
        kept(".env", "SESSION=Ab12cd34efGh56ij78klMn\n"),
        vec!["Ab12cd34efGh56ij78klMn".to_string()]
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
    // The same address with a token in its query: the token only, never
    // the address whole (D10-4).
    let token = "Zq81plainquerytokenX";
    let with = kept(
        ".env",
        &format!("API=https://api.example.test/v1/items?token={token}\n"),
    );
    assert_eq!(with, vec![token.to_string()]);
    // Under a field named as a secret too, an address is judged by its
    // elements (D10-4): a public one keeps nothing.
    assert!(kept(".env", "SECRET_URL=https://h/x\n").is_empty());
    // Words with blanks: left out under a field not named only.
    assert!(kept(".env", "SCOPE=openid email\n").is_empty());
    assert_eq!(
        kept(".env", "DB_PASSWORD=openid email\n"),
        vec!["openid email".to_string()]
    );
}

/// D8-1: under a field not named, only a secret's shape is kept: a known
/// token's prefix, or twenty characters or more at the measured entropy
/// and not made of words or versions. A region, a number, a section line,
/// a host, a model, a version, an address, a phrase: never.
#[test]
fn only_a_secret_s_shape_is_kept_under_a_field_not_named() {
    for value in [
        "eu-west-1",
        "us-gov-west-1",
        "12345678",
        "3.14159265",
        "[default]",
        "123456-abc.apps.googleusercontent.com",
        "postgresql",
        "TRUE",
        "two  blanks",
        "a lowercase phrase of thirty",
        "api.github.com",
        "callback-services",
        "production",
        "openid email",
        "eu-west-1x",
        "[abc][def]",
        "v1.2.3-beta",
        "callback2",
        "Callback-services",
        "a-lowercase-phrase-of-thirty-chars",
        "user@example.com",
        "gpt-4o-mini",
        "kimi-k2-7-code",
        "postgres:16-alpine",
        "web@1.4.2",
        "claude-sonnet-4-5-20250929",
        "acme-media-prod-2024-eu",
        // Too short without a token's prefix; too even (entropy).
        "Kq7xP2mZ9vL4nR",
        "AAAAAAAAAAAAAAAAAAAA1",
    ] {
        let text = format!("SETTING={value}\n");
        assert!(
            kept(".env", &text).is_empty(),
            "{text}: {:?}",
            kept(".env", &text)
        );
    }
    for value in [
        "Kq7xP2mZ9vL4nR8tW3yBfH6d",
        "sk_live_FAKE0123456789abcd",
        // Cut in segments, but random ones: no word, no version (D8-1).
        "ab12x9-cd34q7-ef56z1-gh78w3",
        "db.internal.example2",
        // Short, but a known token's prefix.
        "sk_live_ABCdef12",
        "a1b2c3d4e5f6g7h8i9j0.example.com",
        "FAKEwJalrXUtnFEMI/K7MDENG/bPxRfiCY",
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
        // (`p@ssw0rd` itself is a default credential since D7-2.)
        (".env", "MONGO_URI=mongodb+srv://user:p%40ssw0rd-x9@cluster0.x.mongodb.net/?retryWrites=true\n".into(), "p@ssw0rd-x9"),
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
        // A bucket's name: no secret's shape since D8-1.
        (".env", "S3_BUCKET=subrosa-media-prod2\n"),
    ] {
        assert!(kept(path, text).is_empty(), "{path}: {text}");
    }
}

/// The seventh audit's cases (`essais7/audit7_tests.rs`, `audit7_extract`),
/// each with what the eighth pass keeps (D7-2, D7-3, D1b).
#[test]
fn the_seventh_audits_cases() {
    let phrase =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";
    let kept_cases: &[(&str, &str, &str)] = &[
        (".env", "SEED=0123456789abcdef", "0123456789abcdef"),
        // Lower-case letters: kept only because the name says a secret.
        (".env", "WALLET_SEED=correcthorse", "correcthorse"),
        (".env", "MNEMONIC=staplebattery", "staplebattery"),
        (".env", "DBPASS=sunset", "sunset"),
        (".env", "USERPASS=sunsetboulevard", "sunsetboulevard"),
        (".env", "ACCESSKEY=abcdefgh", "abcdefgh"),
        (
            ".env",
            "OTP_URI=otpauth://totp/x?secret=JBSWY3DPEHPK3PXP",
            "JBSWY3DPEHPK3PXP",
        ),
        (
            ".env",
            "AZURE_SAS=sv=2020&sig=FAKEsAsSignature0123456789abcdefABCD%3D",
            "FAKEsAsSignature0123456789abcdefABCD=",
        ),
        (".env", "ADMIN_PW=sunshine", "sunshine"),
        (
            ".env",
            "JDBC=jdbc:mysql://h/db?user=u&password=ab12",
            "ab12",
        ),
        (
            ".env",
            "CONN=Server=h;Database=d;Uid=u;Pwd=Winter2024;",
            "Winter2024",
        ),
        (
            ".env",
            "CONN=Data Source=h;Initial Catalog=d;User ID=u;Password=hunterhunter;",
            "hunterhunter",
        ),
        (
            "config.json",
            "{\"db\":{\"user\":\"admin\",\"pass\":\"hunter2x\"}}",
            "hunter2x",
        ),
        (
            ".env",
            "HTTP_PROXY=http://user:p4ss@proxy.corp:3128",
            "p4ss",
        ),
        (
            ".env",
            "NOTIFY=https://hooks.slack.com/services/T0123ABCD/B0123ABCD/abcdefghij0123456789abcd",
            "abcdefghij0123456789abcd",
        ),
    ];
    for (path, text, value) in kept_cases {
        let found = kept(path, text);
        assert!(
            found.contains(&value.to_string()),
            "{text}: {value} not kept: {found:?}"
        );
    }
    // A recovery phrase, under any field, named or not (D7-3).
    for key in ["MNEMONIC", "WALLET_SEED", "BACKUP", "NOTE"] {
        let text = format!("{key}={phrase}");
        assert!(kept(".env", &text).contains(&phrase.to_string()), "{text}");
    }
    assert!(
        kept(".env", &format!("NOTE={} zoo", phrase)).is_empty(),
        "13 words: no phrase"
    );
    // Not kept: a default credential, even named (D7-2); a single word in
    // lower case under a field not named, whatever its length (D1b); a
    // value shorter than the threshold (D1c).
    for text in [
        "PASSWORD=demo",
        "PASSWORD=abc",
        "PASSWORD=12345678",
        "DB_PASSWORD=Postgres",
        "JWT_SECRET=changeme",
        "DB=Passw0rd",
        "DATABASE_URL=postgres://postgres:postgres@localhost:5432/app",
        "DATABASE_URL=mysql://root:root@localhost/app",
        "DATABASE_URL=postgres://localhost:5432/app",
        "ADMIN=hunterhunter",
        "ADMIN=correcthorsebatte",
        "ADMIN=correcthorsebatterystaplecorrecthorse",
        "ADMIN=Hunterfoxy",
        "DB=Hk7!x2q",
    ] {
        assert!(
            kept(".env", text).is_empty(),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
}

/// The list of default credentials stays closed (40 at most), and every
/// entry is in lower case (compared without case).
#[test]
fn the_default_credentials_are_a_closed_list() {
    assert!(
        DEFAULT_CREDENTIALS.len() <= 40,
        "{}",
        DEFAULT_CREDENTIALS.len()
    );
    for entry in DEFAULT_CREDENTIALS {
        assert_eq!(*entry, entry.to_ascii_lowercase());
    }
}

/// The BIP39 list is the published one.
#[test]
fn the_bip39_list_is_the_published_one() {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(BIP39_ENGLISH.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hex,
        "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
    );
    assert_eq!(BIP39_ENGLISH.lines().count(), 2048);
}

/// A database made by the test with the shape of gcloud's
/// `credentials.db`, through the SQLite the app links.
fn database(statements: &str) -> Vec<u8> {
    use libsqlite3_sys as ffi;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("credentials.db");
    let name = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
    let sql = std::ffi::CString::new(statements).unwrap();
    // SAFETY: a handle opened, used and closed here.
    unsafe {
        let mut db = std::ptr::null_mut();
        let flags = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE;
        assert_eq!(
            ffi::sqlite3_open_v2(name.as_ptr(), &mut db, flags, std::ptr::null()),
            ffi::SQLITE_OK
        );
        let code = ffi::sqlite3_exec(
            db,
            sql.as_ptr(),
            None,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        assert_eq!(code, ffi::SQLITE_OK);
        ffi::sqlite3_close(db);
    }
    std::fs::read(path).unwrap()
}

/// D7-5: `credentials.db` is read as its cells: the access token alone,
/// though its neighbours touch it in the file; the JSON of a credential.
#[test]
fn a_credentials_database_is_read_as_its_cells() {
    let bytes = database(
        "CREATE TABLE access_tokens (account_id TEXT PRIMARY KEY, access_token TEXT, token_expiry TIMESTAMP, rapt_token TEXT, id_token TEXT);\
         INSERT INTO access_tokens VALUES ('a@b.test', 'ya29.a0FAKEaccessToken0123456789', '2026-11-11 10:00:00', NULL, NULL);\
         CREATE TABLE credentials (account_id TEXT PRIMARY KEY, value BLOB);\
         INSERT INTO credentials VALUES ('a@b.test', '{\"client_id\":\"764-x.apps.googleusercontent.com\",\"client_secret\":\"d-FAKEclientSecret7\",\"refresh_token\":\"1//0gFAKErefreshToken0123456789\",\"type\":\"authorized_user\"}');",
    );
    let path = Path::new(".config/gcloud/credentials.db");
    let found = extract_bytes(path, &bytes);
    assert!(found.recognized);
    for value in [
        "ya29.a0FAKEaccessToken0123456789",
        "d-FAKEclientSecret7",
        "1//0gFAKErefreshToken0123456789",
    ] {
        assert!(
            found.values.contains(&value.to_string()),
            "{value}: {:?}",
            found.values
        );
    }
    assert!(!found.values.iter().any(|v| v.contains("googleusercontent")));
    // Not a database: its printable strings.
    let broken = extract_bytes(
        path,
        b"SQLite format 3\0broken ya29.a0FAKEaccessToken0123456789\0",
    );
    assert!(broken
        .values
        .contains(&"ya29.a0FAKEaccessToken0123456789".to_string()));
}

/// D7-3, measured: of the key names the projects on this disk use (their
/// code and templates, `KEY=` and `KEY:`), how many the glued roots name
/// as a secret beyond the earlier words, listed for judgment.
/// `SUBROSA_FP_REPOS` names the projects.
#[test]
#[ignore = "reads the source code of repositories on this disk"]
fn the_glued_roots_measured_on_real_key_names() {
    let Some(repos) = std::env::var_os("SUBROSA_FP_REPOS") else {
        return;
    };
    let mut names = std::collections::BTreeSet::new();
    for repo in std::env::split_paths(&repos) {
        let mut stack = vec![repo.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if matches!(
                    name.as_str(),
                    "node_modules"
                        | "target"
                        | ".git"
                        | "dist"
                        | "build"
                        | ".venv"
                        | "venv"
                        | "__pycache__"
                ) {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let relative = path.strip_prefix(&repo).unwrap_or(&path);
                if super::super::secret_names::is_secret_path(relative) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                for line in text.lines() {
                    let line = line.trim_start().trim_start_matches("export ");
                    let key: String = line
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    let rest = line[key.len()..].trim_start();
                    if key.len() >= 3
                        && key.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                        && key
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                        && (rest.starts_with('=') || rest.starts_with(':'))
                    {
                        names.insert(key);
                    }
                }
            }
        }
    }
    let named: Vec<&String> = names.iter().filter(|name| sensitive_key(name)).collect();
    let glued: Vec<&&String> = named
        .iter()
        .filter(|name| {
            key_words(name).iter().all(|word| {
                !SECRET_WORDS.contains(&word.as_str())
                    && !SECRET_ROOTS.iter().any(|root| word.contains(root))
            })
        })
        .collect();
    eprintln!(
        "key names: {} distinct, {} named as a secret, {} of them only by a glued root: {glued:?}",
        names.len(),
        named.len(),
        glued.len()
    );
}

/// D8-1, the threshold measured on two corpora: tokens of known shapes,
/// generated (hex, base62, base64, of the lengths real services use), and
/// the values under fields not named of the public `.env.example` files of
/// the projects on this disk and of the packages they install.
/// `SUBROSA_FP_REPOS` names the projects.
#[test]
#[ignore = "reads the templates of repositories on this disk"]
fn the_unnamed_threshold_is_measured() {
    use rand::Rng as _;
    let Some(repos) = std::env::var_os("SUBROSA_FP_REPOS") else {
        return;
    };
    let mut rng = rand::rng();
    let alphabets = [
        ("hex", "0123456789abcdef"),
        (
            "base62",
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
        ),
        (
            "base64",
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
        ),
    ];
    let mut tokens: Vec<f64> = Vec::new();
    for (_, alphabet) in alphabets {
        let symbols: Vec<char> = alphabet.chars().collect();
        for length in [20, 24, 32, 40, 64] {
            for _ in 0..200 {
                let token: String = (0..length)
                    .map(|_| symbols[rng.random_range(0..symbols.len())])
                    .collect();
                tokens.push(bits(&token));
            }
        }
    }
    tokens.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |share: f64| tokens[((tokens.len() as f64 - 1.0) * share) as usize];
    eprintln!(
        "generated tokens: {}; bits per character: min {:.2}, 1 % {:.2}, 5 % {:.2}, median {:.2}; at or above {UNNAMED_MIN_BITS}: {:.1} %",
        tokens.len(),
        tokens[0],
        at(0.01),
        at(0.05),
        at(0.5),
        100.0 * tokens.iter().filter(|b| **b >= UNNAMED_MIN_BITS).count() as f64 / tokens.len() as f64
    );
    let passing = tokens.iter().filter(|b| **b >= UNNAMED_MIN_BITS).count();
    assert!(
        passing * 100 >= tokens.len() * 99,
        "{passing} of {}",
        tokens.len()
    );
    // The public templates: `.env.example` and its kin, anywhere under the
    // projects (their installed packages too).
    let mut templates = Vec::new();
    for repo in std::env::split_paths(&repos) {
        let mut stack = vec![repo];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if matches!(name.as_str(), ".git" | "target") {
                    continue;
                }
                // Never through a link (pnpm's `node_modules` loops).
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    stack.push(path);
                } else if kind.is_file()
                    && super::super::secret_names::TEMPLATE_ENDS
                        .iter()
                        .any(|end| name.ends_with(end))
                    && name.contains("env")
                {
                    templates.push(path);
                }
            }
        }
    }
    let (mut long, mut above, mut kept) = (0usize, 0usize, Vec::new());
    for path in &templates {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines() {
            let Some((key, value)) = line.trim().trim_start_matches("export ").split_once('=')
            else {
                continue;
            };
            let value = unquoted(value.trim());
            if sensitive_key(key)
                || value.chars().count() < UNNAMED_MIN_CHARS
                || value.contains(char::is_whitespace)
            {
                continue;
            }
            long += 1;
            if bits(value) >= UNNAMED_MIN_BITS {
                above += 1;
                if !segmented_identifier(value) {
                    kept.push(format!("{key}={value}"));
                }
            }
        }
    }
    eprintln!(
        "public templates: {} files; {long} values of {UNNAMED_MIN_CHARS} characters or more under fields not named; {above} at or above {UNNAMED_MIN_BITS} bits; {} with a secret's shape: {kept:?}",
        templates.len(),
        kept.len()
    );
    // What the whole rule keeps of them since the tenth pass: a published
    // name (D9-1) and a public form (D9-2) left out.
    let still: Vec<&String> = kept
        .iter()
        .filter(|line| !extract(Path::new(".env"), line).values.is_empty())
        .collect();
    eprintln!(
        "of those, kept by the whole rule (published names and public forms left out): {}: {still:?}",
        still.len()
    );
    assert!(still.is_empty(), "{still:?}");
}

/// The eighth audit's cases (`essais8/audit8_tests.rs`), each with what the
/// ninth pass keeps (D8-1, D8-3).
#[test]
fn the_eighth_audits_cases() {
    // Public identifiers under fields not named: never kept.
    for text in [
        "OPENAI_MODEL=gpt-4o-mini",
        "DEFAULT_MODEL=kimi-k2-7-code",
        "DB_IMAGE=postgres:16-alpine",
        "SENTRY_RELEASE=web@1.4.2",
        "SUPPORT=support@carpe-diem.example",
        "APP_TAGLINE=\"open your mind and travel far with friends\"",
        "PASSPORT_COUNTRY=FR",
        "BUCKET=acme-media-prod-2024-eu",
    ] {
        assert!(
            kept(".env", text).is_empty(),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
    // Under fields not named, a known token's prefix or a long token.
    for (text, value) in [
        (
            "STRIPE=sk_live_FAKE0123456789abcd",
            "sk_live_FAKE0123456789abcd",
        ),
        (
            "HF=hf_FAKEaBcDeFgHiJkLmNoPqRsTuV",
            "hf_FAKEaBcDeFgHiJkLmNoPqRsTuV",
        ),
        (
            "SOMETHING=xK7pQ2mZ9vL4nR8tW3yBfH6d",
            "xK7pQ2mZ9vL4nR8tW3yBfH6d",
        ),
        (
            "LARAVEL_APP=base64:FAKEbXk9ZHVtbXlrZXlmb3JhdWRpdDEyMzQ1Njc4OTA=",
            "base64:FAKEbXk9ZHVtbXlrZXlmb3JhdWRpdDEyMzQ1Njc4OTA=",
        ),
    ] {
        assert!(
            kept(".env", text).contains(&value.to_string()),
            "{text}: {:?}",
            kept(".env", text)
        );
    }
    // Under fields named as a secret nothing changes.
    for (text, value) in [
        (
            "APP_KEY=base64:FAKEbXk9ZHVtbXlrZXlmb3JhdWRpdDEyMzQ1Njc4OTA=",
            "base64:FAKEbXk9ZHVtbXlrZXlmb3JhdWRpdDEyMzQ1Njc4OTA=",
        ),
        ("DB_PASSWORD=gpt-4o-mini", "gpt-4o-mini"),
    ] {
        assert!(kept(".env", text).contains(&value.to_string()), "{text}");
    }
    // D8-3: a phrase numbered or written with commas is kept as written and
    // in its canonical form (lower case, single spaces).
    let canonical =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";
    for text in [
        "MNEMONIC=\"1. abandon 2. ability 3. able 4. about 5. above 6. absent 7. absorb 8. abstract 9. absurd 10. abuse 11. access 12. accident\"",
        "MNEMONIC=abandon,ability,able,about,above,absent,absorb,abstract,absurd,abuse,access,accident",
        "WALLET=Abandon-Ability-Able-About-Above-Absent-Absorb-Abstract-Absurd-Abuse-Access-Accident",
    ] {
        let found = kept(".env", text);
        assert!(found.contains(&canonical.to_string()), "{text}: {found:?}");
    }
}

#[test]
fn the_token_prefixes_are_a_closed_list() {
    assert!(TOKEN_PREFIXES.len() <= 80);
    for prefix in TOKEN_PREFIXES {
        assert!(prefix.len() >= 2, "{prefix}");
        assert!(
            !prefix.starts_with("pk_"),
            "publishable keys are public: {prefix}"
        );
    }
    let mut sorted = TOKEN_PREFIXES.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), TOKEN_PREFIXES.len(), "no prefix twice");
}

/// A database the test may fail to make (a module this SQLite lacks).
fn maybe_database(statements: &str) -> Option<Vec<u8>> {
    use libsqlite3_sys as ffi;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    let name = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
    let sql = std::ffi::CString::new(statements).unwrap();
    // SAFETY: a handle opened, used and closed here.
    let code = unsafe {
        let mut db = std::ptr::null_mut();
        let flags = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE;
        ffi::sqlite3_open_v2(name.as_ptr(), &mut db, flags, std::ptr::null());
        let code = ffi::sqlite3_exec(
            db,
            sql.as_ptr(),
            None,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        ffi::sqlite3_close(db);
        code
    };
    (code == ffi::SQLITE_OK).then(|| std::fs::read(path).unwrap())
}

/// D8-2: the eighth audit's hostile databases (`make_hostile_db.py`), made
/// here: a generated column or a virtual table refuses the reading (the
/// printable strings, bounded, are read instead); no cell exceeds 64 KiB;
/// a view is never read; the rows read are bounded.
#[test]
fn a_hostile_database_is_refused_or_bounded() {
    use super::super::secret_sqlite::cells;
    for schema in [
        "CREATE TABLE t(a TEXT, b TEXT GENERATED ALWAYS AS (printf('%.*c', 100000000, 'x')) VIRTUAL); INSERT INTO t(a) VALUES ('row1');",
        "CREATE TABLE t(a TEXT, b BLOB GENERATED ALWAYS AS (zeroblob(100000000)) VIRTUAL); INSERT INTO t(a) VALUES ('row1');",
        "CREATE TABLE t(a TEXT, b TEXT AS (printf('%.*c', 100000000, 'x'))); INSERT INTO t(a) VALUES ('row1');",
    ] {
        let bytes = maybe_database(schema).unwrap();
        assert!(cells(&bytes).is_none(), "{schema}");
        let found = extract_bytes(Path::new(".config/gcloud/credentials.db"), &bytes);
        assert!(found.values.iter().all(|value| value.len() <= 64 * 1024));
    }
    if let Some(bytes) = maybe_database("CREATE VIRTUAL TABLE f USING fts5(x); INSERT INTO f VALUES ('ya29.FAKE-token-0123456789abcdef');") {
        assert!(cells(&bytes).is_none(), "a virtual table");
    }
    // A stored value over the limit is not read whole.
    let big = maybe_database("CREATE TABLE t(a TEXT); INSERT INTO t VALUES (printf('%.*c', 200000, 'z')); INSERT INTO t VALUES ('Zq81-small-token-0123456789');").unwrap();
    let read = cells(&big).unwrap_or_default();
    assert!(
        read.iter().all(|(_, value)| value.len() <= 64 * 1024),
        "a cell over 64 KiB"
    );
    // A view (whose SQL would make 100 MB) is never read; its table is.
    let view = maybe_database("CREATE TABLE t(a TEXT); INSERT INTO t VALUES ('refresh_token_FAKE_abcdef123456'); CREATE VIEW v AS SELECT printf('%.*c', 100000000, 'y') AS big; CREATE TRIGGER tr AFTER INSERT ON t BEGIN SELECT 1; END;").unwrap();
    let read = cells(&view).unwrap();
    assert_eq!(
        read,
        [(
            "a".to_string(),
            "refresh_token_FAKE_abcdef123456".to_string()
        )]
    );
    // Many rows: at most 50,000 cells.
    let rows = maybe_database("CREATE TABLE t(a TEXT); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<60000) INSERT INTO t SELECT 'tok' || i FROM n;").unwrap();
    assert!(cells(&rows).unwrap().len() <= 50_000);
}

/// D8-2, measured: the eighth audit's own databases
/// (`essais8/make_hostile_db.py`, written to `SUBROSA_HOSTILE_DB_DIR`):
/// each one's largest cell and the process's peak resident memory after.
#[test]
#[ignore = "reads databases made by the audit's script"]
fn the_hostile_databases_measured() {
    let Some(dir) = std::env::var_os("SUBROSA_HOSTILE_DB_DIR") else {
        return;
    };
    let peak = || {
        // SAFETY: getrusage fills the struct it is given.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        usage.ru_maxrss as u64
    };
    let before = peak();
    // The eighth audit's databases, the ninth's (`essais9`) and the
    // tenth's (`essais10`).
    for name in [
        "gen100m.db",
        "zeroblob.db",
        "rows.db",
        "view.db",
        "fts.db",
        "gen_comment.db",
        "stored_big.db",
        "without_rowid.db",
        "trigger_index.db",
        "corrupt.db",
        "stored_gen.db",
        "autoinc.db",
        "view_on_vtab.db",
        "unknown_module.db",
    ] {
        let Ok(bytes) = std::fs::read(Path::new(&dir).join(name)) else {
            continue;
        };
        let started = std::time::Instant::now();
        let read = super::super::secret_sqlite::cells(&bytes);
        if matches!(
            name,
            "gen100m.db"
                | "zeroblob.db"
                | "fts.db"
                | "gen_comment.db"
                | "stored_gen.db"
                | "view_on_vtab.db"
                | "unknown_module.db"
        ) {
            // A generated column (with a comment too, D9-6) or a virtual
            // table: refused.
            assert!(read.is_none(), "{name}");
        }
        let found = extract_bytes(Path::new(".config/gcloud/credentials.db"), &bytes);
        let largest = found.values.iter().map(String::len).max().unwrap_or(0);
        eprintln!(
            "{name}: {} bytes; cells {:?}; largest value kept {largest} bytes; {:?}; kept {:?}",
            bytes.len(),
            read.as_ref().map(Vec::len),
            started.elapsed(),
            found
                .values
                .iter()
                .map(|v| v.chars().take(40).collect::<String>())
                .collect::<Vec<_>>()
        );
        assert!(largest <= 64 * 1024, "{name}");
    }
    let after = peak();
    eprintln!(
        "peak resident memory: {} MiB before, {} MiB after",
        before / (1024 * 1024),
        after / (1024 * 1024)
    );
    assert!(
        after < before + 64 * 1024 * 1024,
        "the peak grew by more than 64 MiB"
    );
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
        ("eyJnot-base64!.eyJ%%%.sig".to_string(), true),
        (jwt(r#"{"role":"anon"}"#), false),
        (jwt(r#"{"iss":"supabase","ref":"x"}"#), false),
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

/// D10-4, as corrected: an address is never kept whole, under any name.
/// Its scheme, host and port never are; its password always is from four
/// characters; under a name that says a secret, every other piece is
/// judged as a named field's value unless it is made of words; under a
/// neutral name, by a secret's shape.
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
        "SECRET_URL=https://h.example.test/x",
        "AUTH_REPO=https://x-access-token@github.com/o/r.git",
        "AUTH_DOCS=https://docs.example.test/api.v2/getting-started",
    ] {
        let found = kept(".env", &format!("{text}\n"));
        assert!(found.is_empty(), "{text}: {found:?}");
    }
    for (text, value) in [
        // Under a name that says a secret: a piece that mixes letters and
        // digits, and an unprefixed token as the user.
        ("WEBHOOK_SECRET=https://x.example.test/hook/ab12cd34", "ab12cd34"),
        (
            "GIT_TOKEN=https://3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2fc1@github.com/o/r.git",
            "3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2fc1",
        ),
        (
            "SENTRY_DSN=https://c0ffee0123456789abcdef0123456789@o123456.ingest.sentry.io/1234567",
            "c0ffee0123456789abcdef0123456789",
        ),
        (
            "AUTH_HOOK=https://h.example.test/cb?ref=ab12cd34",
            "ab12cd34",
        ),
        // The password, under any name.
        (
            "REPO=https://x-access-token:ghs_FAKE0123456789abcdefghij@github.com/o/r.git",
            "ghs_FAKE0123456789abcdefghij",
        ),
        (
            "MIRROR=https://x-access-token:Qz8plainFAKE@github.com/o/r.git",
            "Qz8plainFAKE",
        ),
        // Under a neutral name: a secret's shape, the user's too (a Sentry
        // DSN's key, 32 hex, has one).
        (
            "ERROR_REPORTING=https://c0ffee0123456789abcdef0123456789@o123456.ingest.sentry.io/1234567",
            "c0ffee0123456789abcdef0123456789",
        ),
        (
            "SLACK_WEBHOOK=https://hooks.slack.com/services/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",
            "Zq81xK7pQ2mZ9vL4nR8tW3yB",
        ),
        (
            "DISCORD_WEBHOOK=https://discord.com/api/webhooks/123456789012345678/Zq81xK7pQ2mZ9vL4nR8tW3yB-aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5z",
            "Zq81xK7pQ2mZ9vL4nR8tW3yB-aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5z",
        ),
        ("API=https://api.example.test/v1?token=abc123def", "abc123def"),
        ("BLOB=https://acct.blob.example.test/c/f?sv=2024&sig=Zq8sigFAKE%3D", "Zq8sigFAKE%3D"),
        ("CALLBACK=https://app.example.test/cb?code=4FAKEcodeQ", "4FAKEcodeQ"),
        ("REPO=https://ghp_FAKE0123456789abcdefghijklmnop@github.com/o/r.git", "ghp_FAKE0123456789abcdefghijklmnop"),
        ("DATABASE_URL=postgres://app:Pa55-w0rd-q@db.internal:5432/app", "Pa55-w0rd-q"),
    ] {
        let found = kept(".env", &format!("{text}\n"));
        assert!(found.contains(&value.to_string()), "{text}: {found:?}");
        assert!(!found.iter().any(|v| v.contains("://")), "{text}: {found:?}");
        // Never the host, the scheme, the port, or a piece made of words.
        for never in [
            "x.example.test",
            "github.com",
            "hooks.slack.com",
            "https",
            "5432",
            "hook",
            "services",
            "x-access-token",
            "o123456.ingest.sentry.io",
        ] {
            assert!(!found.contains(&never.to_string()), "{text}: {never} in {found:?}");
        }
    }
    // Under a neutral name, the user is judged as any other piece: an
    // unprefixed token with a secret's shape is kept.
    assert_eq!(
        kept(
            ".env",
            "MIRROR=https://Zq81xK7pQ2mZ9vL4nR8tW3yB@git.example.test/r.git\n"
        ),
        ["Zq81xK7pQ2mZ9vL4nR8tW3yB"]
    );
    // What "made of words" is, written once.
    for piece in [
        "realms",
        "carpe",
        "oauth2",
        "x-access-token",
        "callback",
        "api.v2",
        "getting-started",
        "openid%20email",
        "openid+email",
    ] {
        assert!(made_of_words(piece), "{piece}");
    }
    for piece in [
        "ab12cd34",
        "3f9a8b7c",
        "Zq81-long",
        "",
        " ",
        "openid ab12cd34",
    ] {
        assert!(!made_of_words(piece), "{piece}");
    }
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
