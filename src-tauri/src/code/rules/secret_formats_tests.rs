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
            &["https://registry.npmjs.org/", "true"],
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
            &["123-x.apps.googleusercontent.com", "acme-prod-2024"],
        ),
        (
            "service-account.json",
            "{\n  \"type\": \"service_account\",\n  \"private_key_id\": \"abc\",\n  \"private_key\": \"-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKEFAKE\\nAbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKEFAKE\\n-----END PRIVATE KEY-----\\n\",\n  \"client_email\": \"x@acme-prod.iam.example.test\"\n}\n",
            &[
                "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKEFAKE",
                "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKEFAKE",
                "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwFAKEFAKEFAKEFAKEAbCdEfGhIjKlMnOpQrStUvWxYz0123456789FAKEFAKE",
            ],
            &["service_account", "x@acme-prod.iam.example.test"],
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
            &["acme-prod-2024", "eu-west-1"],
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
            &["prod", "x"],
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
            &["fakeuser", "github.com"],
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
                "acme-prod-2024",
                "123456-abc.apps.googleusercontent.com",
                "db.internal.example.com",
                "AcmeDashboard",
                "postgres://app:Pa55-w0rd-q@db.internal:5432/app",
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

/// D1c: what is not kept by design, said in the addendum. In a secret
/// field, a password made of dictionary words is kept from eight
/// characters; shorter, a PIN, a placeholder, a reference to another
/// variable, or a word under a name that says nothing, is not.
#[test]
fn short_and_dictionary_passwords_are_not_kept() {
    for text in [
        "PASS=Hk7!x2\n",
        "PIN=48213\n",
        "ACCOUNT=12345678901\n",
        "ADMIN=correcthorsebattery\n",
        "DB_PASSWORD=changeme\n",
        "DB_PASSWORD=${OTHER_PASSWORD}\n",
    ] {
        assert!(kept(".env", text).is_empty(), "{text}");
    }
    for (text, value) in [
        ("DB_PASSWORD=correcthorsebattery\n", "correcthorsebattery"),
        ("ADMIN_PASSWORD=sunshine-dragon\n", "sunshine-dragon"),
        ("DB_PASSWORD=$ecretPa55\n", "$ecretPa55"),
    ] {
        assert_eq!(kept(".env", text), vec![value.to_string()], "{text}");
    }
}

/// A key is read word by word: a word that names a secret wins over a
/// public one beside it (`SUPPORT_TOKEN` holds no `port`), a last word
/// that names a setting about the secret does not (`SESSION_DRIVER`), and
/// a public name still goes through the test of entropy.
#[test]
fn a_secret_word_wins_over_a_public_one() {
    for key in [
        "SUPPORT_TOKEN",
        "PASSPORT_SECRET",
        "GHOST_TOKEN",
        "AUTH_URL_SECRET",
        "_authToken",
        "apiKey",
        "clientSecret",
        "client_secret",
        "AWS_SECRET_ACCESS_KEY",
        "aws_access_key_id",
        "client-key-data",
        "SESSION_COOKIE",
        "x-api-key",
    ] {
        assert!(sensitive_key(key), "{key}");
    }
    for key in [
        "PORT",
        "SUPPORT_EMAIL",
        "HOST",
        "DATABASE_URL",
        "SESSION_DRIVER",
        "TOKEN_TYPE",
        "PRIVATE_KEY_PATH",
        "REGION",
        "KEYBOARD_LAYOUT",
        "MONKEY_COUNT",
    ] {
        assert!(!sensitive_key(key), "{key}");
    }
    let text = "SUPPORT_TOKEN=Support-tok-77\nPASSPORT_SECRET=Passport-sec-88\nGHOST_TOKEN=ghost-admin-99\nAUTH_URL_SECRET=auth-url-sec-11\nDATABASE_URL=postgres://app:Pa55-w0rd-q@db.internal:5432/app\nSESSION_DRIVER=database\n";
    let mut found = kept(".env", text);
    found.sort();
    assert_eq!(
        found,
        [
            "Pa55-w0rd-q",
            "Passport-sec-88",
            "Support-tok-77",
            "auth-url-sec-11",
            "ghost-admin-99"
        ]
    );
    assert_eq!(
        kept(
            ".env",
            "SUPPORT_EMAIL=Zx8Qp2Lm9Vt4Rk7Wn3Hy\nPORT=8080\nHOST=db.example.test\n"
        ),
        vec!["Zx8Qp2Lm9Vt4Rk7Wn3Hy".to_string()],
        "a public name goes through the test of entropy"
    );
}

/// In a secret field, no public shape is judged: a password that reads as
/// an email, a path, a host or a region is the secret (the shapes are for
/// the test of entropy alone).
#[test]
fn a_secret_field_keeps_its_value_whatever_its_shape() {
    for value in [
        "p@ss.word",
        "/abc/def/ghi",
        "db.internal.example",
        "eu-west-1",
        "user@example.com",
        "arn:aws:iam::1",
        "12345678",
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
            "API_KEY={}\nSTRIPE_SECRET_KEY=sk_live_{}\nDATABASE_URL=postgres://app:{}@db.internal:5432/app\nAWS_REGION=eu-west-1\nS3_BUCKET=acme-prod-2024\nGOOGLE_CLIENT_ID=123456-abc.apps.googleusercontent.com\nNEXT_PUBLIC_API_URL=https://api.example.com\nSENTRY_DSN=https://{}@o123.ingest.sentry.io/456\nLOG_LEVEL=warn\nPORT=3000\nNODE_ENV=production\nAPP_NAME=AcmeDashboard\nSESSION_SECRET={}\nJWT_SECRET={}\n",
            t("sk-"), t(""), t("Pw-"), t(""), t(""), t("")
        )),
        (".npmrc", format!("registry=https://registry.npmjs.org/\n//registry.npmjs.org/:_authToken=npm_{}\n", t(""))),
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
        "false positives: {} source files of {} repositories, {} values kept from {} fake secret files; files holding a kept value: {}",
        files.len(),
        std::env::split_paths(&repos).count(),
        kept_values.len(),
        fake_files().len(),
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
    assert!(files.len() > 100, "too few source files read");
    assert!(hits.is_empty());
}

/// The values kept from the same fake files hold no public setting.
#[test]
fn the_fake_files_keep_no_public_setting() {
    for (path, text) in fake_files() {
        let found = extract(Path::new(path), &text);
        assert!(found.recognized, "{path}");
        assert!(!found.values.is_empty(), "{path}");
        for public in [
            "eu-west-1",
            "acme-prod-2024",
            "123456-abc.apps.googleusercontent.com",
            "123-x.apps.googleusercontent.com",
            "https://api.example.com",
            "AcmeDashboard",
            "fakeuser",
            "production",
            "[default]",
            "prod",
            "admin",
        ] {
            assert!(
                !found.values.iter().any(|v| v == public),
                "{path}: {public}"
            );
        }
    }
}
