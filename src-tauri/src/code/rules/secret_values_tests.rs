//! Lot C3.5, fifth pass (D1): the values of the secret files the app
//! served, found in a request however they were written. Fake values only.

use std::path::Path;

use super::super::secret_formats::{extract_as, MIN_VALUE_CHARS};
use super::super::secret_names::Format;
use super::*;

const ENV: &str = "# fake values made by this test\n\
API_KEY=sk-live-4f9c2e7a1b3d5f60\n\
DEBUG=true\n\
PORT=8080\n\
HOST=localhost\n\
NODE_ENV=development\n\
API_BASE=https://api.example.test/v1\n\
DATABASE_URL=\"postgres://app:Pa55-w0rd-q@db.internal:5432/app\"\n\
export SESSION_SECRET='zq8-Hb2!kL0p'\n\
SHORT=abc12\n\
QUOTED_PASSWORD=\"pa\\\"ss\\\\word-99x\"\n";

const PEM: &str = "-----BEGIN PRIVATE KEY-----\n\
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7FakeFakeFake\n\
-----END PRIVATE KEY-----\n";

const JSON: &str = "{\n  \"type\": \"service_account\",\n  \"client_secret\": \"GOCSPX-fake-9d8c7b6a\",\n  \"port\": 443\n}\n";

fn held() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
    let guard = super::super::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    super::super::secret_sessions::use_dir(dir.path());
    use_test_key();
    (guard, dir)
}

fn body(content: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "model": "claude-opus-5-5",
        "messages": [{ "role": "tool", "content": content }],
    }))
    .unwrap()
}

#[test]
fn the_values_kept_are_the_secrets_not_the_settings() {
    let kept = values_of(Path::new(".env"), ENV);
    for value in ["sk-live-4f9c2e7a1b3d5f60", "Pa55-w0rd-q", "zq8-Hb2!kL0p"] {
        assert!(kept.contains(&value.to_string()), "{value}: {kept:?}");
    }
    for value in [
        "true",
        "8080",
        "localhost",
        "development",
        "abc12",
        "https://api.example.test/v1",
    ] {
        assert!(!kept.contains(&value.to_string()), "{value}: {kept:?}");
    }
    let pem = values_of(Path::new("server.key"), PEM);
    assert_eq!(
        pem,
        vec!["MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7FakeFakeFake"]
    );
    assert!(values_of(Path::new("credentials.json"), JSON)
        .contains(&"GOCSPX-fake-9d8c7b6a".to_string()));
    assert!(!values_of(Path::new("credentials.json"), JSON)
        .iter()
        .any(|v| v == "443"));
}

/// D1: a served value is found as written, JSON-escaped, percent-encoded,
/// in hex and in base64 at every alignment, in the middle of other text;
/// nothing else is.
#[test]
fn a_served_value_is_found_however_it_is_written() {
    let (_held, _dir) = held();
    remember(Path::new(".env"), ENV);
    remember(Path::new("server.key"), PEM);
    let value = "sk-live-4f9c2e7a1b3d5f60";
    let b64 = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let b64url = |text: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
    let mut found = vec![
        format!("the key is {value}, keep it"),
        format!("x{value}y"),
        b64(&format!("API_KEY={value}\n")),
        b64(&format!("A{value}")),
        b64(&format!("AB{value}")),
        b64url(&format!("ABC {value} and more")),
        hex(format!("..{value}..").as_bytes()),
        hex(value.as_bytes()).to_uppercase(),
        urlencoding::encode(&format!("q={value}&x=1")).into_owned(),
        // A value with a quote and a backslash, as JSON writes it.
        "say pa\"ss\\word-99x now".to_string(),
        "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7FakeFakeFake".to_string(),
    ];
    // As a model's text, inside a JSON string with escapes around it.
    found.push(format!("line one\nline \"two\" \u{e9} {value}\tend"));
    for text in &found {
        assert_eq!(carried_in(&body(text)), Ok(true), "{text}");
    }
    // Written by a client that escapes characters as `\u…`: found only in
    // the strings the JSON decodes to.
    let escaped: String = value
        .chars()
        .enumerate()
        .map(|(at, c)| {
            if at % 3 == 0 {
                format!("\\u{:04x}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect();
    let body_escaped = format!(r#"{{"messages":[{{"role":"tool","content":"x {escaped} y"}}]}}"#);
    assert!(!body_escaped.contains(value));
    assert_eq!(
        carried_in(body_escaped.as_bytes()),
        Ok(true),
        "{body_escaped}"
    );
    // Written raw into the body (not a JSON string at all).
    let mut raw = b"not json: ".to_vec();
    raw.extend_from_slice(value.as_bytes());
    assert_eq!(carried_in(&raw), Ok(true));
    for text in [
        "the key is sk-live-4f9c2e7a1b3d5f6X",
        "sk-live-4f9c2e7a",
        "development on localhost:8080 with DEBUG=true",
        "",
    ] {
        assert_eq!(carried_in(&body(text)), Ok(false), "{text}");
    }
}

/// D1: prints that cannot be read, or a key the keychain will not give
/// while prints exist, say nothing is known: the proxy refuses.
#[test]
fn prints_that_cannot_be_read_fail_closed() {
    let (_held, dir) = held();
    assert_eq!(carried_in(&body("anything")), Ok(false), "no prints yet");
    remember(Path::new(".env"), ENV);
    let mut store: Store =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap())
            .unwrap();
    // Never in clear.
    let text = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
    assert!(!text.contains("sk-live"), "{text}");
    assert!(prints_of(std::mem::take(&mut store), Err(())).is_err());
    std::fs::write(dir.path().join(FILE_NAME), "{broken").unwrap();
    assert_eq!(carried_in(&body("anything")), Err(Unreadable));
    // ...and a store that cannot be read is never written over.
    remember(Path::new("credentials.json"), JSON);
    assert_eq!(
        std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap(),
        "{broken"
    );
}

/// D1, the cost: a request of about 200,000 tokens (800 KB of text in its
/// messages) against the prints of 60 values, every form kept.
#[test]
fn the_cost_on_a_large_request_is_measured() {
    let (_held, _dir) = held();
    let mut env = String::new();
    for at in 0..60 {
        env.push_str(&format!(
            "KEY_{at}=fake-{at:04}-{}\n",
            uuid::Uuid::new_v4().simple()
        ));
    }
    remember(Path::new(".env"), &env);
    let paragraph = "The person asked for a refactor of the parser; the agent read the module, \
        wrote the tests, and ran them twice before the change was kept. ";
    let mut messages = Vec::new();
    let mut size = 0;
    while size < 800_000 {
        let text = paragraph.repeat(40);
        size += text.len();
        messages.push(serde_json::json!({ "role": "assistant", "content": text }));
    }
    let body =
        serde_json::to_vec(&serde_json::json!({ "model": "m", "messages": messages })).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(carried_in(&body), Ok(false));
    let clean = started.elapsed();
    let mut with = messages.clone();
    with.push(serde_json::json!({ "role": "tool", "content": format!("x {}", values_of(Path::new(".env"), &env)[59]) }));
    let body = serde_json::to_vec(&serde_json::json!({ "model": "m", "messages": with })).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(carried_in(&body), Ok(true));
    let found = started.elapsed();
    eprintln!(
        "secret values: {} KB request, 60 values ({} prints): {clean:?} when absent, {found:?} when the last message holds one",
        body.len() / 1024,
        values_of(Path::new(".env"), &env).iter().map(|v| forms(v).len()).sum::<usize>()
    );
    // A model call takes seconds; this must stay well under one.
    assert!(clean < std::time::Duration::from_millis(1500), "{clean:?}");
}

/// D1, the threshold: the values a realistic secret file keeps at
/// [`MIN_VALUE_CHARS`] are found in none of this repository's own source
/// files; at four characters, they would be.
#[test]
fn the_threshold_is_measured_on_this_repository() {
    let mut sources = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs" || e == "py") {
                // Not the tests of this lot, which hold the fake values.
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if !name.starts_with("secret_") {
                    sources.push(std::fs::read_to_string(&path).unwrap_or_default());
                }
            }
        }
    }
    // A secret file as projects write them: secrets beside settings.
    let file = format!(
        "{ENV}LOG_LEVEL=warn\nAPP_NAME=subrosa\nREGION=us-east-1\nSMTP_PORT=587\nADMIN_USER=admin\nMODE=prod\nTIMEOUT=30000\nFEATURE_X=enabled\nSTRIPE_KEY=sk_test_51Fake00Fake11Fake22\n"
    );
    let hits = |min: usize| -> usize {
        let kept = extract_as(Format::Dotenv, &file, min).values;
        sources
            .iter()
            .filter(|text| kept.iter().any(|value| text.contains(value.as_str())))
            .count()
    };
    let at_threshold = hits(MIN_VALUE_CHARS);
    let at_four = hits(4);
    eprintln!(
        "secret values threshold: {} source files; files holding a kept value: {at_threshold} at {MIN_VALUE_CHARS} characters, {at_four} at 4",
        sources.len()
    );
    assert_eq!(at_threshold, 0);
}

/// D1b: what common tools write a value as, found once the body is read
/// without blanks, in lower case, and as the hex of a dump.
#[test]
fn a_value_cut_in_lines_dumped_or_in_capitals_is_found() {
    let (_held, _dir) = held();
    remember(Path::new(".env"), ENV);
    let value = "sk-live-4f9c2e7a1b3d5f60";
    let text = format!("prefix {value} and more text, long enough to be wrapped by base64 {value}");
    let wrap = |encoded: String, width: usize| -> String {
        encoded
            .as_bytes()
            .chunks(width)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let gnu = wrap(base64::engine::general_purpose::STANDARD.encode(&text), 76);
    let python = wrap(
        base64::engine::general_purpose::STANDARD.encode(format!("x{text}")),
        76,
    ) + "\n";
    let narrow = wrap(
        base64::engine::general_purpose::STANDARD.encode(format!("xy{text}")),
        20,
    );
    // `xxd`: offsets, groups of four hex digits, the text column.
    let xxd: String = format!("..{value}..")
        .as_bytes()
        .chunks(16)
        .enumerate()
        .map(|(at, line)| {
            let groups: Vec<String> = line
                .chunks(2)
                .map(|pair| pair.iter().map(|b| format!("{b:02x}")).collect())
                .collect();
            format!(
                "{:08x}: {}  {}",
                at * 16,
                groups.join(" "),
                String::from_utf8_lossy(line)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let hex_upper_spaced: String = value
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    for (label, content) in [
        ("GNU base64, 76 columns", gnu),
        ("Python encodebytes", python),
        ("base64 cut at 20", narrow),
        ("xxd", xxd),
        ("hex in capitals, spaced", hex_upper_spaced),
        ("the value in capitals", value.to_uppercase()),
    ] {
        assert_eq!(carried_in(&body(&content)), Ok(true), "{label}: {content}");
    }
    // A value in mixed case, served, then sent in capitals or in lower
    // case: found by its lower-case print (from sixteen characters).
    remember(
        Path::new(".npmrc"),
        "//r.example.test/:_authToken=MixedCaseTok3nAbCdEf\n",
    );
    for content in ["MIXEDCASETOK3NABCDEF", "x mixedcasetok3nabcdef y"] {
        assert_eq!(carried_in(&body(content)), Ok(true), "{content}");
    }
    // A value split by a blank is found now; still out of reach by
    // construction: reversed, or in two messages.
    assert_eq!(carried_in(&body("sk-live-4f9c 2e7a1b3d5f60")), Ok(true));
    assert_eq!(carried_in(&body("06f5d3b1a7e2c9f4-evil-ks")), Ok(false));
    let halves = serde_json::to_vec(&serde_json::json!({ "messages": [
        { "role": "assistant", "content": "sk-live-4f9c" },
        { "role": "assistant", "content": "2e7a1b3d5f60" },
    ] }))
    .unwrap();
    assert_eq!(carried_in(&halves), Ok(false));
}

/// The key of the prints: made once (`0600`, never over a file), read back,
/// and a file that does not hold one is refused.
#[test]
fn the_key_is_made_once_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(KEY_FILE_NAME);
    assert!(
        read_or_make_key(&path, false).is_err(),
        "not made unless asked"
    );
    let made = read_or_make_key(&path, true).unwrap();
    assert_eq!(read_or_make_key(&path, false), Ok(made));
    assert_eq!(read_or_make_key(&path, true), Ok(made), "never made again");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    std::fs::write(&path, "not a key").unwrap();
    assert!(read_or_make_key(&path, false).is_err());
}

/// "Forget them" lets the values go: no print is kept, and a request that
/// carries one goes again (the person was told copies then go).
#[test]
fn forgotten_values_are_no_longer_held() {
    let (_guard, _dir) = held();
    remember(Path::new(".env"), ENV);
    assert!(any_kept());
    let request = body("the key is sk-live-4f9c2e7a1b3d5f60");
    assert_eq!(carried_in(&request), Ok(true));
    forget_all();
    assert!(!any_kept());
    assert_eq!(carried_in(&request), Ok(false));
    forget_all();
    assert!(!any_kept(), "forgetting twice is harmless");
}

/// D6-4: a key is never made under prints it did not make. The key gone
/// while prints exist: nothing more is kept, every request but a TEE
/// model's is held (the prints cannot be read), and no new key appears.
/// "Forget them" removes the prints and the key together; the next served
/// read makes both anew.
#[test]
fn a_key_is_never_made_under_prints_it_did_not_make() {
    let (_held, dir) = held();
    *KEY.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    TEST_FILE_KEY.store(true, std::sync::atomic::Ordering::SeqCst);
    let key_file = dir.path().join(KEY_FILE_NAME);
    let first = "API_KEY=Zq81-first-value-0001\n";
    let second = "API_KEY=Zq81-second-value-002\n";
    remember(Path::new(".env"), first);
    assert!(key_file.exists(), "the first served read makes the key");
    assert_eq!(carried_in(&body("Zq81-first-value-0001")), Ok(true));
    // The key goes (a restore, a cleaning), the process starts again.
    std::fs::remove_file(&key_file).unwrap();
    *KEY.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    remember(Path::new(".env"), second);
    assert!(
        !key_file.exists(),
        "no key made under the prints of another"
    );
    assert_eq!(carried_in(&body("anything")), Err(Unreadable));
    assert_eq!(carried_in(&body("Zq81-second-value-002")), Err(Unreadable));
    // "Forget them": prints and key go together, then both are made anew.
    forget_all();
    assert!(!key_file.exists());
    assert!(!any_kept());
    remember(Path::new(".env"), second);
    assert!(key_file.exists(), "a new key, over no prints");
    assert_eq!(carried_in(&body("Zq81-second-value-002")), Ok(true));
    assert_eq!(carried_in(&body("Zq81-first-value-0001")), Ok(false));
    // Forgetting with a key in place removes it with the prints.
    forget_all();
    assert!(!key_file.exists(), "\"Forget them\" removes the key too");
    TEST_FILE_KEY.store(false, std::sync::atomic::Ordering::SeqCst);
    *KEY.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    use_test_key();
}

/// The `.env` a project keeps, made of its own documented settings (the
/// audit's for this project; each repository's tracked template, with fake
/// secrets where it leaves them empty), and where it sits.
fn realistic_env(root: &Path) -> Option<(&'static str, String, Vec<String>)> {
    let name = root.file_name()?.to_string_lossy().into_owned();
    // Fake secrets made now, so that no repository holds them (a literal
    // here would be found in this very file, tracked by git), and noted.
    let made = std::cell::RefCell::new(Vec::new());
    let fake = |prefix: &str| {
        let value = format!("{prefix}{}", uuid::Uuid::new_v4().simple());
        made.borrow_mut().push(value.clone());
        value
    };
    let found = match name.as_str() {
        "CarpeDiem" => ("operator/.env", format!("PORT=3000\nHOST=0.0.0.0\nRPC_URL=https://sepolia.base.org\nCHAIN_ID=84532\nOPERATOR_PRIVATE_KEY={}\nESCROW_ADDRESS=0xB5C8698CFb49f1435b7Ffdd63a450E5454764357\nUSDC_ADDRESS=0x5B6Bc5cfffaBA941B57e4Da0D2ff0a2e3D96C7cD\nDIEM_ADDRESS=0xfAEa334933117dFd16A8E30125893Aea65fE7BE8\nVENICE_API_URL=https://api.venice.ai/api/v1\nJWT_SECRET={}\nJWT_EXPIRY=7d\nSMTP_HOST=mail.infomaniak.com\nSMTP_PORT=587\nSMTP_USER=login@carpe-diem.xyz\nSMTP_PASS={}\nEMAIL_FROM=Carpe Diem <login@carpe-diem.xyz>\nRESEND_API_KEY={}\nSWAP_TARGET=0x13be69480C1b8ec300eECF099216279DEcfB948a\nPROVIDER_ADDRESS=0xA96a9477F52833841f0F360A1B41160Fd4E82A91\nRATE_LIMIT_WINDOW=1 minute\nRATE_LIMIT_ENABLED=true\nMIN_BALANCE_USDC=0.01\n", fake("0x"), fake("Jw-"), fake("Sm-"), fake("re_"))),
        "Carpe Reporter" => ("deploy/.env", format!("CARPE_BASE=https://carpe-diem.xyz\nCARPE_API_KEY={}\nBLOG_BOT_TOKEN={}\nCRITIC_MODEL=claude-opus-5-5\nWRITER_MODEL=claude-sonnet-5-5\nWRITER_MAX_USD_PER_ARTICLE=0.50\nGITHUB_TOKEN={}\nGITHUB_REPO=Lumen-labs-ch/Carpe-diem-\nIMAGE_MODEL=seedream-v5-lite\nREPORTER_DATA=~/reporter-data\nREPO_DIR=~/carpediem-repo\nREPORTER_SKILL_DIR=~/.hermes/skills/content/carpe-reporter\n", fake("cdm_"), fake("Bt-"), fake("ghp_"))),
        "Carpe MCP" => ("deploy/mcp.env", format!("CARPE_OAUTH_ISSUER=https://compte.carpe-diem.xyz\nCARPE_MCP_PUBLIC_URL=https://mcp.carpe-diem.xyz\nCARPE_MCP_LOG_SALT={}\nCARPE_MCP_ALLOWED_ORIGINS=https://claude.ai,https://chatgpt.com\n", fake("Ls-"))),
        "budget-engine" => (".env", format!("BUDGET_TEST_PDFS=/chemin/Comptes\nTELEGRAM_ALLOWED_USERS=<Morgan>,<Marina>\nTELEGRAM_BOT_TOKEN=123456789:{}\n", fake("Tg"))),
        _ => (".env", format!("APP_NAME=\"Sub Rosa\"\nVITE_APP_TITLE=\"Carpe Diem\"\nSUPPORT_EMAIL=support@carpe-diem.xyz\nDEFAULT_MODEL=kimi-k2-7-code\nOPERATOR_BASE=https://carpe-diem.xyz/api/operator/v1\nSENTRY_ORG=carpe-diem\nRELEASES_REPO=Irdanwen/sub-rosa-releases\nBUNDLE_ID=xyz.carpediem.subrosa\nAPI_KEY={}\n", fake("cdm_"))),
    };
    let (place, env) = found;
    Some((place, env, made.into_inner()))
}

/// The source files of a project, its secret files left out, never read.
fn project_sources(root: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(
                name.as_str(),
                "node_modules"
                    | "target"
                    | ".git"
                    | "dist"
                    | "gen"
                    | ".venv"
                    | "venv"
                    | "__pycache__"
                    | "build"
            ) {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path);
            if super::super::secret_names::is_secret_path(relative) {
                continue;
            }
            let source = [
                "rs", "ts", "tsx", "js", "jsx", "py", "go", "md", "json", "toml", "yml", "yaml",
                "html", "css", "mjs", "sh",
            ]
            .iter()
            .any(|ext| name.ends_with(&format!(".{ext}")));
            if !source {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                files.push((relative.to_string_lossy().into_owned(), text));
            }
        }
    }
    files
}

/// The ordinary development `.env` of the seventh audit (`essais7`): the
/// defaults a project starts with, never written for this one.
const DEV_ENV: &str = "NODE_ENV=development\nPORT=3000\nLOG_LEVEL=debug\nDATABASE_URL=postgres://postgres:postgres@localhost:5432/myapp_dev\nREDIS_URL=redis://localhost:6379\nJWT_SECRET=changeme\nAPP_URL=http://localhost:3000\nSTRIPE_PUBLISHABLE_KEY=pk_test_51Habcdefghijklmnop\nSTRIPE_SECRET_KEY=sk_test_51Habcdefghijklmnopqrstuv\nSMTP_HOST=smtp.mailtrap.io\nSMTP_USER=a1b2c3d4e5f6a7\nSMTP_PASS=b7c6d5e4f3a2b1\nNEXT_PUBLIC_API_URL=https://api.myapp.dev/v1\nSENTRY_DSN=https://5e47d1c0a9b8f7e6d5c4b3a2f1e0d9c8@o123456.ingest.sentry.io/4729153\nFEATURE_FLAGS=new-dashboard,beta-search\nDEFAULT_LOCALE=en-US\nTZ=Europe/Paris\nCOMPANY_NAME=Acme Corp\nADMIN_PASSWORD=admin\nDB_PASSWORD=password\nSESSION_SECRET=secret\nAPI_TOKEN=test\n";

/// The seventh audit's benign requests (`audit7_dev_env`), and four more:
/// none carries a value the `.env` holds as a secret.
const BENIGN: &[&str] = &[
    "How do I connect to postgres from Node with pg?",
    "Why does localhost:3000 refuse connections on my machine?",
    "Redis on localhost 6379: how do I flush the cache?",
    "Search for changeme in the repo",
    "Use the stripe test key prefix sk_test_ in docs",
    "Set NODE_ENV to development then run npm run dev",
    "Disable the beta-search flag",
    "Configure smtp.mailtrap.io in the mailer",
    "Call https://api.myapp.dev/v1/users",
    "Drop the database myapp_dev and recreate it",
    "Set the timezone to Europe/Paris",
    "Rename Acme Corp in the footer",
    "Set log level to debug",
    "Compress the conversation so far: the admin page, the test suite, the password reset form.",
    "Summarize the secret santa feature and the guest login.",
    "What does the default export of this module do?",
    "Why does the postgres container print password authentication failed?",
];

fn request(content: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "model": "kimi-k2-7-code",
        "messages": [{ "role": "user", "content": content }],
    }))
    .unwrap()
}

/// D7-4, measured: how many values each project's realistic `.env` loses
/// to "already readable", by kind of field (none of its fake secrets may);
/// `SUBROSA_SELF_ROOTS` names the projects (this worktree and the four
/// repositories).
#[test]
#[ignore = "reads the source code of projects on this disk"]
fn what_already_readable_leaves_out_per_project() {
    let Some(roots) = std::env::var_os("SUBROSA_SELF_ROOTS") else {
        return;
    };
    for root in std::env::split_paths(&roots) {
        let root = root.canonicalize().unwrap();
        let (place, env, fakes) = realistic_env(&root).unwrap();
        let served = root.join(place);
        let extraction = super::super::secret_formats::extract(&served, &env);
        let extracted = extraction.values.clone();
        let named = extraction
            .origins
            .iter()
            .filter(|origin| origin.named)
            .count();
        let (kept, dropped) = super::super::secret_public::not_readable(&served, extraction);
        let lost: Vec<&String> = extracted
            .iter()
            .filter(|value| !kept.contains(value))
            .collect();
        eprintln!(
            "already readable, {}: {} values extracted ({named} named), {} left out ({} named, {} not named): {lost:?}",
            root.display(),
            extracted.len(),
            dropped.named + dropped.unnamed,
            dropped.named,
            dropped.unnamed,
        );
        for fake in &fakes {
            assert!(
                !extracted.contains(fake) || kept.contains(fake),
                "{}: a fake secret no file holds was left out",
                root.display()
            );
        }
    }
}

/// D7-4, the adversary: fake secrets no file holds are never left out; one
/// copied into a tracked file is left out when its field is not named, and
/// under a named field only beside its key's name.
#[test]
fn a_planted_secret_is_left_out_only_as_the_rule_says() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("README.md"), "A project.\n").unwrap();
    git(&["add", "-A"]);
    let named = format!("Np{}", uuid::Uuid::new_v4().simple());
    let unnamed = format!("Un{}", uuid::Uuid::new_v4().simple());
    let env = format!("API_TOKEN={named}\nBUILD_REF={unnamed}\n");
    let served = root.join(".env");
    let kept = |env: &str| {
        super::super::secret_public::not_readable(
            &served,
            super::super::secret_formats::extract(&served, env),
        )
        .0
    };
    assert_eq!(
        kept(&env),
        [named.clone(), unnamed.clone()],
        "planted, found nowhere"
    );
    // Both copied into a tracked file, without their keys.
    std::fs::write(
        root.join("README.md"),
        format!("A project. {named} {unnamed}\n"),
    )
    .unwrap();
    git(&["add", "-A"]);
    assert_eq!(
        kept(&env),
        std::slice::from_ref(&named),
        "the field not named goes, the named stays"
    );
    // The named one beside its key, in a template.
    std::fs::write(root.join(".env.example"), format!("API_TOKEN={named}\n")).unwrap();
    git(&["add", "-A"]);
    assert!(kept(&env).is_empty(), "beside its key, it is readable");
}

/// D7-2, measured outside git, twice; `SUBROSA_SELF_ROOT` is this
/// worktree. (a) The ordinary development `.env` served from an empty
/// folder, where no search can leave a value out: D6-1b and the default
/// credentials alone, the worst case. (b) The same served from a copy of
/// this worktree's code without `.git`, the files that hold this very
/// `.env` (this test's own sources) left out of the copy, else the rule
/// would find it all there. Each time, the code's files sent as requests
/// are refused under one in a hundred, the benign requests never, and a
/// secret made at run time always.
#[test]
#[ignore = "reads the source code of this worktree"]
fn outside_git_the_code_and_benign_requests_go() {
    let Some(root) = std::env::var_os("SUBROSA_SELF_ROOT") else {
        return;
    };
    let root = Path::new(&root).canonicalize().unwrap();
    let files: Vec<(String, String)> = project_sources(&root)
        .into_iter()
        .filter(|(_, text)| !text.contains("myapp_dev"))
        .collect();
    let empty = tempfile::tempdir().unwrap();
    let copy = tempfile::tempdir().unwrap();
    let copied = copy.path().canonicalize().unwrap();
    for (relative, text) in &files {
        let target = copied.join(relative);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    }
    for (label, folder) in [
        (
            "served from an empty folder",
            empty.path().canonicalize().unwrap(),
        ),
        ("served from a copy without .git", copied.clone()),
    ] {
        let (_held, _marks) = held();
        let witness = format!("sk_live_{}", uuid::Uuid::new_v4().simple());
        remember(
            &folder.join(".env"),
            &format!("{DEV_ENV}PAYMENT_SECRET_KEY={witness}\n"),
        );
        let refused = files
            .iter()
            .filter(|(_, text)| carried_in(&request(text)) != Ok(false))
            .count();
        let benign: Vec<&&str> = BENIGN
            .iter()
            .filter(|content| carried_in(&request(content)) != Ok(false))
            .collect();
        eprintln!(
            "outside git, {label}: {refused} of {} source files refused ({:.2} %); benign requests refused: {} of {}: {benign:?}",
            files.len(),
            100.0 * refused as f64 / files.len().max(1) as f64,
            benign.len(),
            BENIGN.len()
        );
        assert!(
            refused * 100 < files.len(),
            "{label}: {refused} of {}",
            files.len()
        );
        assert!(benign.is_empty(), "{label}: {benign:?}");
        assert_eq!(
            carried_in(&request(&witness)),
            Ok(true),
            "{label}: the witness"
        );
    }
}

/// P3 counts the proxy's refusals (D6-1, D7-4): once this project's
/// realistic `.env` was served from this worktree, the runtime's identity
/// and the benign requests are refused to no model outside a TEE; the API
/// key, sent, is. `SUBROSA_SELF_ROOT` is this worktree.
#[test]
#[ignore = "reads the source code of this worktree"]
fn benign_requests_go_after_a_served_env() {
    let Some(root) = std::env::var_os("SUBROSA_SELF_ROOT") else {
        return;
    };
    let root = Path::new(&root).canonicalize().unwrap();
    let (_held, _dir) = held();
    let (place, env, _) = realistic_env(&root).unwrap();
    let key = env
        .lines()
        .find_map(|line| line.strip_prefix("API_KEY="))
        .unwrap()
        .to_string();
    remember(&root.join(place), &env);
    let bridge = std::fs::read_to_string(root.join("src-tauri/src/hermes_bridge.rs")).unwrap();
    let start = bridge.find("const JUNE_SOUL_MD: &str = r#\"").unwrap();
    let soul = &bridge[start..start + bridge[start..].find("\"#;").unwrap()];
    let mut corpus: Vec<String> = vec![soul.to_string()];
    corpus.extend(BENIGN.iter().map(|content| (*content).to_string()));
    corpus.push("Sub Rosa ships through Carpe Diem with kimi-k2-7-code; releases in Irdanwen/sub-rosa-releases; support@carpe-diem.xyz.".into());
    let refused: Vec<&String> = corpus
        .iter()
        .filter(|content| carried_in(&request(content)) != Ok(false))
        .collect();
    eprintln!(
        "benign requests refused outside a TEE: {} of {}",
        refused.len(),
        corpus.len()
    );
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(carried_in(&body(&format!("the key is {key}"))), Ok(true));
}

/// D6-1a through `remember`: served from a project, a value its tracked
/// files already show is not kept; a secret it does not show is.
#[test]
fn a_served_value_the_project_already_shows_is_not_kept() {
    let (_held, _marks) = held();
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "-q"]);
    std::fs::write(
        root.join("README.md"),
        "The default model is kimi-k2-7-code.\nThe deploy reference is Kq7xP2mZ9vL4nR8tW3yBfH6d.\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    remember(
        &root.join(".env"),
        "DEFAULT_MODEL=kimi-k2-7-code\nDEPLOY_REF=Kq7xP2mZ9vL4nR8tW3yBfH6d\nAPI_KEY=Zq81-unseen-token-55\n",
    );
    assert_eq!(carried_in(&body("use kimi-k2-7-code")), Ok(false));
    // A value of a secret's shape, kept by the extraction under a field not
    // named, is left out only because the project shows it (since the ninth
    // pass `kimi-k2-7-code` is not kept at all, so it proves nothing here).
    assert_eq!(
        carried_in(&body("the reference is Kq7xP2mZ9vL4nR8tW3yBfH6d")),
        Ok(false)
    );
    assert_eq!(
        carried_in(&body("the key is Zq81-unseen-token-55")),
        Ok(true)
    );
}

/// D7-2, the seventh audit's case (`audit7_dev_env`): the ordinary
/// development `.env`, served from a folder outside git that shows none of
/// its values, refuses none of the benign requests (its default
/// credentials are never kept), and refuses its real secrets.
#[test]
fn the_ordinary_dev_env_refuses_no_benign_request() {
    let (_held, _marks) = held();
    let folder = tempfile::tempdir().unwrap();
    let served = folder.path().canonicalize().unwrap().join(".env");
    remember(&served, DEV_ENV);
    let refused: Vec<&&str> = BENIGN
        .iter()
        .filter(|content| carried_in(&request(content)) != Ok(false))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
    for secret in ["sk_test_51Habcdefghijklmnopqrstuv", "b7c6d5e4f3a2b1"] {
        assert_eq!(
            carried_in(&request(&format!("the key is {secret}"))),
            Ok(true),
            "{secret}"
        );
    }
}

/// D8-1, turned over after review: the proxy searches the whole body but
/// the routing fields of its root holding a scalar (`model`, `user`,
/// `tool_choice` as a string, `stop` as a boolean...). A value kept, sent
/// as the request's `model`, is not refused; in any other field (a field
/// unknown today, another API's `contents` or `systemInstruction`,
/// `response_format`, `input`), or in an object under a routing name, it
/// is.
#[test]
fn only_scalar_routing_fields_are_left_out() {
    let (_held, _marks) = held();
    let secret = format!("Ms{}", uuid::Uuid::new_v4().simple());
    remember(Path::new(".env"), &format!("MODEL_SECRET={secret}\n"));
    let routed = serde_json::to_vec(&serde_json::json!({
        "model": secret,
        "user": secret,
        "tool_choice": secret,
        "stop": true,
        "temperature": 0.2,
        "stream": true,
        "messages": [{ "role": "user", "content": "hello" }],
    }))
    .unwrap();
    assert_eq!(carried_in(&routed), Ok(false));
    for body in [
        serde_json::json!({ "model": "m", "messages": [{ "role": "user", "content": secret }] }),
        serde_json::json!({ "model": "m", "messages": [{ "role": "user", "content": [{ "type": "text", "text": secret }] }] }),
        serde_json::json!({ "model": "m", "messages": [{ "role": "tool", "tool_call_id": "c", "content": secret }] }),
        serde_json::json!({ "model": "m", "messages": [{ "role": "assistant", "tool_calls": [{ "id": "c", "type": "function", "function": { "name": "f", "arguments": format!("{{\"id\":\"{secret}\"}}") } }] }] }),
        serde_json::json!({ "model": "m", "system": secret, "messages": [] }),
        serde_json::json!({ "model": "m", "input": secret }),
        serde_json::json!({ "model": "m", "messages": [], "tools": [{ "type": "function", "function": { "name": "f", "description": secret } }] }),
        serde_json::json!({ "model": "m", "response_format": { "type": "json_schema", "json_schema": { "description": secret } } }),
        serde_json::json!({ "contents": [{ "role": "user", "parts": [{ "text": secret }] }] }),
        serde_json::json!({ "systemInstruction": { "parts": [{ "text": secret }] } }),
        serde_json::json!({ "model": "m", "response_format": secret }),
        serde_json::json!({ "model": "m", "a_field_unknown_today": secret }),
        serde_json::json!({ "model": "m", "provider": { "order": [secret] } }),
        serde_json::json!({ "model": "m", "stop": [secret] }),
        serde_json::json!({ "model": "m", "tool_choice": { "type": "function", "function": { "name": secret } } }),
    ] {
        let body = serde_json::to_vec(&body).unwrap();
        assert_eq!(
            carried_in(&body),
            Ok(true),
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
}

/// A `.env` that names public settings in the shapes D8-1 found: models,
/// images, versions, public DSNs, buckets, regions; and one secret, made
/// at run time.
fn public_settings_env(secret: &str) -> String {
    format!(
        "OPENAI_MODEL=gpt-4o-mini\nDEFAULT_MODEL=kimi-k2-7-code\nANTHROPIC_MODEL=claude-sonnet-4-5-20250929\nEMBEDDING_MODEL=text-embedding-3-large\nDB_IMAGE=postgres:16-alpine\nREDIS_IMAGE=redis:7.2-alpine\nNODE_VERSION=20.11.1\nSENTRY_RELEASE=web@1.4.2\nAPP_VERSION=v2.13.0-rc.1\nPUBLIC_SUPABASE_URL=https://xyzcompany.supabase.co\nS3_BUCKET=acme-media-prod-2024-eu\nAWS_REGION=eu-west-3\nGCP_REGION=europe-west1\nCDN_HOST=cdn.acme-media.example\nAPP_NAME=\"Acme Studio\"\nAPI_KEY={secret}\n"
    )
}

/// Requests that name those public settings, and nothing secret.
const PUBLIC_SETTINGS_REQUESTS: &[&str] = &[
    "Use gpt-4o-mini for the summary",
    "Switch the default to kimi-k2-7-code",
    "Try claude-sonnet-4-5-20250929 on this prompt",
    "Embed with text-embedding-3-large",
    "image: postgres:16-alpine",
    "Upgrade to redis:7.2-alpine",
    "Node 20.11.1 is required",
    "Sentry release web@1.4.2 broke the build",
    "Tag v2.13.0-rc.1 tonight",
    "Point the client at https://xyzcompany.supabase.co",
    "Upload to acme-media-prod-2024-eu in eu-west-3",
    "Deploy to europe-west1",
    "Serve from cdn.acme-media.example",
    "Rename Acme Studio in the footer",
];

/// D8-1, measured: that `.env`, served in git (from this worktree) and
/// outside git (an empty folder); this worktree's files sent as requests
/// refused under one in a hundred, the requests naming those settings
/// never, the secret always. `SUBROSA_SELF_ROOT` is this worktree.
#[test]
#[ignore = "reads the source code of this worktree"]
fn public_settings_are_not_kept_in_git_or_outside() {
    let Some(root) = std::env::var_os("SUBROSA_SELF_ROOT") else {
        return;
    };
    let root = Path::new(&root).canonicalize().unwrap();
    let files = project_sources(&root);
    let empty = tempfile::tempdir().unwrap();
    for (label, folder) in [
        ("in git", root.clone()),
        ("outside git", empty.path().canonicalize().unwrap()),
    ] {
        let (_held, _marks) = held();
        let secret = format!("cdm_{}", uuid::Uuid::new_v4().simple());
        remember(&folder.join(".env"), &public_settings_env(&secret));
        let refused = files
            .iter()
            .filter(|(_, text)| carried_in(&request(text)) != Ok(false))
            .count();
        let benign: Vec<&&str> = PUBLIC_SETTINGS_REQUESTS
            .iter()
            .filter(|content| carried_in(&request(content)) != Ok(false))
            .collect();
        eprintln!(
            "public settings, {label}: {refused} of {} source files refused ({:.2} %); requests naming them refused: {} of {}: {benign:?}",
            files.len(),
            100.0 * refused as f64 / files.len().max(1) as f64,
            benign.len(),
            PUBLIC_SETTINGS_REQUESTS.len()
        );
        assert!(refused * 100 < files.len(), "{label}");
        assert!(benign.is_empty(), "{label}: {benign:?}");
        assert_eq!(
            carried_in(&request(&secret)),
            Ok(true),
            "{label}: the secret"
        );
    }
}

/// The ninth audit's proxy cases (`essais9/audit9_tests.rs`,
/// `audit9_body_fields`): searched where the model reads, left out only as
/// a scalar routing field at the root.
#[test]
fn the_ninth_audits_body_fields() {
    let (_held, _marks) = held();
    let served = tempfile::tempdir().unwrap();
    let value = format!("sk_live_{}", uuid::Uuid::new_v4().simple());
    remember(
        &served.path().canonicalize().unwrap().join(".env"),
        &format!("STRIPE_KEY={value}\n"),
    );
    let v = value.as_str();
    let msg = serde_json::json!([{ "role": "user", "content": "hi" }]);
    for (label, body, found) in [
        (
            "in a message",
            serde_json::json!({"model":"m","messages":[{"role":"user","content":v}]}),
            true,
        ),
        (
            "root user",
            serde_json::json!({"model":"m","user":v,"messages":msg}),
            false,
        ),
        (
            "root provider",
            serde_json::json!({"model":"m","provider":v,"messages":msg}),
            false,
        ),
        (
            "root model",
            serde_json::json!({"model":v,"messages":msg}),
            false,
        ),
        (
            "model as object",
            serde_json::json!({"model":{"id":v},"messages":msg}),
            true,
        ),
        (
            "tool_choice as string",
            serde_json::json!({"model":"m","tool_choice":v,"messages":msg}),
            false,
        ),
        (
            "tool_choice as object",
            serde_json::json!({"model":"m","tool_choice":{"type":"function","function":{"name":v}},"messages":msg}),
            true,
        ),
        (
            "stop as string",
            serde_json::json!({"model":"m","stop":v,"messages":msg}),
            true,
        ),
        (
            "stop as list",
            serde_json::json!({"model":"m","stop":[v],"messages":msg}),
            true,
        ),
        (
            "metadata",
            serde_json::json!({"model":"m","metadata":{"note":v},"messages":msg}),
            true,
        ),
        (
            "tool name",
            serde_json::json!({"model":"m","tools":[{"type":"function","function":{"name":v,"parameters":{}}}],"messages":msg}),
            true,
        ),
        (
            "tool description",
            serde_json::json!({"model":"m","tools":[{"type":"function","function":{"name":"x","description":v}}],"messages":msg}),
            true,
        ),
        (
            "json schema",
            serde_json::json!({"model":"m","response_format":{"type":"json_schema","json_schema":{"name":"s","schema":{"description":v}}},"messages":msg}),
            true,
        ),
        (
            "extra_body",
            serde_json::json!({"model":"m","extra_body":{"x":v},"messages":msg}),
            true,
        ),
        (
            "a field's name",
            serde_json::json!({"model":"m",v:1,"messages":msg}),
            true,
        ),
        (
            "user in a message",
            serde_json::json!({"model":"m","messages":[{"role":"user","content":"hi","user":v}]}),
            true,
        ),
        (
            "root seed",
            serde_json::json!({"model":"m","seed":v,"messages":msg}),
            false,
        ),
        (
            "root reasoning_effort",
            serde_json::json!({"model":"m","reasoning_effort":v,"messages":msg}),
            false,
        ),
    ] {
        assert_eq!(
            carried_in(&serde_json::to_vec(&body).unwrap()),
            Ok(found),
            "{label}"
        );
    }
}

/// D9-4 (the ninth audit's `audit9_bip39`): a phrase served one way is
/// refused however a request writes it again (spaces, commas, numbered,
/// line breaks, capitals); half of it is not, by construction (twelve
/// unknown words of twenty-four still leave 132 bits).
#[test]
fn a_recovery_phrase_is_found_however_the_request_writes_it() {
    let words: Vec<&str> = "abandon ability able about above absent absorb abstract absurd abuse access accident acid acoustic acquire across act action actor actress actual adapt add addict"
        .split(' ')
        .collect();
    let numbered = |separator: &str| {
        words
            .iter()
            .enumerate()
            .map(|(i, w)| format!("{}. {w}", i + 1))
            .collect::<Vec<_>>()
            .join(separator)
    };
    for served in [words.join(" "), words.join(", "), numbered("\n")] {
        let (_held, _marks) = held();
        let folder = tempfile::tempdir().unwrap();
        remember(
            &folder.path().canonicalize().unwrap().join(".env"),
            &format!("MNEMONIC=\"{served}\"\n"),
        );
        for (label, echo, found) in [
            ("spaces", words.join(" "), true),
            ("upper case", words.join(" ").to_uppercase(), true),
            ("line breaks", words.join("\n"), true),
            ("commas", words.join(", "), true),
            ("commas, no blank", words.join(","), true),
            ("numbered", numbered(" "), true),
            ("numbered, one a line", numbered("\n"), true),
            (
                "within a sentence",
                format!("Here: {}. Keep it.", words.join(", ")),
                true,
            ),
            ("first 12 of 24", words[..12].join(" "), false),
            ("last 12 of 24", words[12..].join(" "), false),
        ] {
            assert_eq!(
                carried_in(&body(&echo)),
                Ok(found),
                "served {served:?}, echoed with {label}"
            );
        }
    }
}

/// D9-4 and D10-2, the cost: the time the canonical view of BIP39 runs
/// adds to a request of 1 MiB, of ordinary text and, the worst cases, of
/// BIP39 words only (every word a lookup, every run written), and the
/// tenth audit's hostile text. Debug build; the release figure is the
/// bench's (`bench11`).
#[test]
fn the_cost_of_the_bip39_view_is_measured() {
    let (_held, _marks) = held();
    remember(
        Path::new(".env"),
        &format!(
            "MNEMONIC=\"{}\"\nAPI_KEY=sk_live_{}\n",
            "abandon ability able about above absent absorb abstract absurd abuse access accident",
            uuid::Uuid::new_v4().simple()
        ),
    );
    let ordinary = "The person asked for a refactor of the parser; the agent read the module, \
        wrote the tests, and ran them twice before the change was kept. ";
    let words = "zoo wrong vote toward title term swap sun sort skill ship scout ";
    // The tenth audit's hostile text: BIP39 words, a `!` every twelve.
    let list: Vec<&str> = super::super::secret_formats::BIP39_ENGLISH
        .lines()
        .collect();
    let mut hostile = String::new();
    let mut i = 0usize;
    while hostile.len() < 1024 * 1024 {
        hostile.push_str(list[(i * 7919) % list.len()]);
        hostile.push(if i % 12 == 11 { '!' } else { ' ' });
        i += 1;
    }
    let texts = [
        (
            "ordinary text",
            ordinary.repeat(1024 * 1024 / ordinary.len() + 1),
        ),
        (
            "BIP39 words only",
            words.repeat(1024 * 1024 / words.len() + 1),
        ),
        ("the tenth audit's hostile text", hostile),
    ];
    for (label, text) in texts {
        let started = std::time::Instant::now();
        let runs = super::super::secret_formats::bip39_runs(text.as_bytes());
        let view = started.elapsed();
        let body = serde_json::to_vec(&serde_json::json!({
            "model": "m",
            "messages": [{ "role": "user", "content": text }],
        }))
        .unwrap();
        let started = std::time::Instant::now();
        assert_eq!(carried_in(&body), Ok(false), "{label}");
        let whole = started.elapsed();
        eprintln!(
            "bip39 view, {label}: {} KiB request, {} KiB of runs; the view {view:?}, the whole search {whole:?}",
            body.len() / 1024,
            runs.len() / 1024
        );
        assert!(
            whole < std::time::Duration::from_millis(2500),
            "{label}: {whole:?}"
        );
    }
}

/// The tracked files of a repository (`git ls-files`, read only), its
/// secret files left out, each read whole up to 1 MiB when it is text.
#[cfg(unix)]
fn tracked_files(root: &Path) -> Vec<(String, String)> {
    let listed = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    listed
        .stdout
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            let relative = String::from_utf8(name.to_vec()).ok()?;
            if super::super::secret_names::is_secret_path(Path::new(&relative)) {
                return None;
            }
            let path = root.join(&relative);
            if std::fs::metadata(&path).ok()?.len() > 1024 * 1024 {
                return None;
            }
            Some((relative, std::fs::read_to_string(&path).ok()?))
        })
        .collect()
}

/// The EVM addresses (`0x` and 40 hex, whole) of a text.
#[cfg(unix)]
fn evm_addresses(text: &str) -> std::collections::HashSet<String> {
    let bytes = text.as_bytes();
    let mut out = std::collections::HashSet::new();
    let mut at = 0;
    while let Some(found) = text[at..].find("0x") {
        let start = at + found;
        let end = start + 42;
        let before = start
            .checked_sub(1)
            .is_some_and(|b| bytes[b].is_ascii_alphanumeric());
        if end <= bytes.len()
            && !before
            && bytes[start + 2..end].iter().all(u8::is_ascii_hexdigit)
            && bytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric())
        {
            out.insert(text[start..end].to_string());
        }
        at = start + 2;
    }
    out
}

/// D9-2 and D10-4, measured on real repositories (`SUBROSA_COST_ROOTS`,
/// read only: their tracked files and their `.env.example` files): for
/// each, a `.env` holding its five most cited EVM addresses under the
/// names its scripts use (`*_TOKEN_ADDRESS`, a secret's word) and the lines
/// of its `.env.example` files, served OUTSIDE it (an empty folder, so
/// "already readable" leaves nothing out); its tracked files sent as
/// requests are refused under one in a hundred, in EACH repository (the
/// tenth audit: 7.94 % on one), a secret made now always.
#[test]
#[cfg(unix)]
#[ignore = "reads the tracked files of repositories on this disk"]
fn public_identifiers_served_outside_their_repository_cost_under_one_percent() {
    let Some(roots) = std::env::var_os("SUBROSA_COST_ROOTS") else {
        return;
    };
    let mut over = Vec::new();
    for root in std::env::split_paths(&roots) {
        let root = root.canonicalize().unwrap();
        let files = tracked_files(&root);
        let mut cited: HashMap<String, usize> = HashMap::new();
        for (_, text) in &files {
            for address in evm_addresses(text) {
                *cited.entry(address).or_default() += 1;
            }
        }
        let mut ranked: Vec<(String, usize)> = cited.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let top: Vec<(String, usize)> = ranked.into_iter().take(5).collect();
        let with_any = files
            .iter()
            .filter(|(_, text)| top.iter().any(|(a, _)| text.contains(a.as_str())))
            .count();
        let mut env = String::new();
        for (at, (address, _)) in top.iter().enumerate() {
            env.push_str(&format!("CONTRACT_{at}_TOKEN_ADDRESS={address}\n"));
        }
        let examples: Vec<&(String, String)> = files
            .iter()
            .filter(|(name, _)| name.ends_with(".env.example"))
            .collect();
        for (_, text) in &examples {
            env.push_str(text);
            env.push('\n');
        }
        let secret = format!("cdm_{}", uuid::Uuid::new_v4().simple());
        env.push_str(&format!("API_KEY={secret}\n"));
        let (_held, _marks) = held();
        let outside = tempfile::tempdir().unwrap();
        remember(&outside.path().canonicalize().unwrap().join(".env"), &env);
        let refused: Vec<&String> = files
            .iter()
            .filter(|(_, text)| carried_in(&request(text)) != Ok(false))
            .map(|(name, _)| name)
            .collect();
        eprintln!(
            "{}: {} tracked files read; the five most cited EVM addresses {:?} are in {with_any} ({:.2} %); {} .env.example files served with them outside the repository; {} of {} files refused ({:.2} %): {:?}",
            root.display(),
            files.len(),
            top.iter().map(|(a, n)| format!("{}…{} in {n}", &a[..6], &a[38..])).collect::<Vec<_>>(),
            100.0 * with_any as f64 / files.len().max(1) as f64,
            examples.len(),
            refused.len(),
            files.len(),
            100.0 * refused.len() as f64 / files.len().max(1) as f64,
            refused.iter().take(20).collect::<Vec<_>>()
        );
        if refused.len() * 100 >= files.len() {
            over.push(format!(
                "{}: {} of {}",
                root.display(),
                refused.len(),
                files.len()
            ));
        }
        assert_eq!(carried_in(&request(&secret)), Ok(true), "the secret");
    }
    assert!(over.is_empty(), "{over:?}");
}

/// The tenth audit's echoes (`essais10/audit10_tests.rs`,
/// `audit10_bip39_requests`): a phrase served with spaces is refused
/// however a request writes it again, quotes, markup and Unicode blanks
/// included (D10-2); half of it is not.
#[test]
fn the_tenth_audits_bip39_echoes() {
    let (_held, _marks) = held();
    let served = tempfile::tempdir().unwrap();
    let words =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";
    remember(
        &served.path().canonicalize().unwrap().join(".env"),
        &format!("MNEMONIC=\"{words}\"\n"),
    );
    let w: Vec<&str> = words.split(' ').collect();
    let each = |open: &str, close: &str, joint: &str| {
        w.iter()
            .map(|x| format!("{open}{x}{close}"))
            .collect::<Vec<_>>()
            .join(joint)
    };
    for (label, echo, found) in [
        ("control", words.to_string(), true),
        ("JSON array", format!("[{}]", each("\"", "\"", ",\n")), true),
        (
            "Python's print of split()",
            format!("[{}]", each("'", "'", ", ")),
            true,
        ),
        ("markdown bold", each("**", "**", " "), true),
        ("markdown dashes", each("- ", "", "\n"), true),
        ("markdown stars", each("* ", "", "\n"), true),
        ("backticks", each("`", "`", " "), true),
        (
            "HTML list",
            format!("<ol>{}</ol>", each("<li>", "</li>", "")),
            true,
        ),
        ("NBSP", w.join("\u{a0}"), true),
        ("zero-width space", w.join("\u{200b} "), true),
        ("tabs", w.join("\t"), true),
        ("pipes", format!("| {} |", w.join(" | ")), true),
        (
            // Dashes, not blanks: the view without blanks would join them.
            "a long gap",
            format!("{}{}{}", w[..6].join(" "), "-".repeat(17), w[6..].join(" ")),
            false,
        ),
        ("eleven words", w[..11].join(" "), false),
    ] {
        assert_eq!(carried_in(&body(&echo)), Ok(found), "{label}");
    }
}

/// D12-4, measured: a served `.env` with `GIT_CREDENTIALS` (a login of
/// lower case words, `x-access-token`, and a token): the tracked files of
/// each repository (`SUBROSA_COST_ROOTS`) that cite the login, sent as
/// requests, are not refused; the token is.
#[test]
#[cfg(unix)]
#[ignore = "reads the tracked files of repositories on this disk"]
fn a_login_of_words_refuses_no_file() {
    let Some(roots) = std::env::var_os("SUBROSA_COST_ROOTS") else {
        return;
    };
    let (_held, _marks) = held();
    let token = format!("ghs_{}", uuid::Uuid::new_v4().simple());
    let outside = tempfile::tempdir().unwrap();
    remember(
        &outside.path().canonicalize().unwrap().join(".env"),
        &format!("GIT_CREDENTIALS=https://x-access-token:{token}@github.com\n"),
    );
    for root in std::env::split_paths(&roots) {
        let files: Vec<(String, String)> = tracked_files(&root.canonicalize().unwrap())
            .into_iter()
            .filter(|(_, text)| text.contains("x-access-token"))
            .collect();
        let refused: Vec<&String> = files
            .iter()
            .filter(|(_, text)| carried_in(&request(text)) != Ok(false))
            .map(|(name, _)| name)
            .collect();
        eprintln!(
            "{}: {} tracked files cite x-access-token; {} refused: {refused:?}",
            root.display(),
            files.len(),
            refused.len()
        );
        assert!(refused.is_empty(), "{}", root.display());
    }
    assert_eq!(carried_in(&request(&token)), Ok(true));
}

/// A4 (V3), measured: the twelfth audit's thirteen public addresses under
/// locating names (several holding a weak secret's word), served outside
/// the repositories (`SUBROSA_COST_ROOTS`); their tracked files sent as
/// requests are refused under one in a hundred, each.
#[test]
#[cfg(unix)]
#[ignore = "reads the tracked files of repositories on this disk"]
fn public_addresses_under_locating_names_cost_under_one_percent() {
    let Some(roots) = std::env::var_os("SUBROSA_COST_ROOTS") else {
        return;
    };
    let env = "NEXTAUTH_URL=http://localhost:3000\nAUTH_URL=http://localhost:3000/api/auth\nTOKEN_ENDPOINT=https://oauth2.googleapis.com/token\nGOOGLE_AUTH_URI=https://accounts.google.com/o/oauth2/auth\nGOOGLE_TOKEN_URI=https://oauth2.googleapis.com/token\nKEYCLOAK_AUTH_SERVER_URL=https://sso.example.org/auth\nAUTH0_ISSUER_BASE_URL=https://dev-abc123.us.auth0.com\nOAUTH_CALLBACK=http://localhost:3000/api/auth/callback/github\nAUTH_REDIRECT_URI=http://localhost:3000/api/auth/callback/google\nCARPE_OAUTH_ISSUER=https://compte.carpe-diem.xyz/realms/carpe\nOIDC_TOKEN_ENDPOINT=https://compte.carpe-diem.xyz/realms/carpe/protocol/openid-connect/token\nAUTH_JWKS_URI=https://compte.carpe-diem.xyz/realms/carpe/protocol/openid-connect/certs\nTOKEN_URL=https://github.com/login/oauth/access_token\n";
    let (_held, _marks) = held();
    let outside = tempfile::tempdir().unwrap();
    remember(&outside.path().canonicalize().unwrap().join(".env"), env);
    let kept_values = values_of(Path::new(".env"), env);
    eprintln!("kept: {kept_values:?}");
    let mut over = Vec::new();
    for root in std::env::split_paths(&roots) {
        let root = root.canonicalize().unwrap();
        let files = tracked_files(&root);
        let refused = files
            .iter()
            .filter(|(_, text)| carried_in(&request(text)) != Ok(false))
            .count();
        eprintln!(
            "{}: {refused} of {} files refused ({:.2} %)",
            root.display(),
            files.len(),
            100.0 * refused as f64 / files.len().max(1) as f64
        );
        if refused * 100 >= files.len() {
            over.push(root.display().to_string());
        }
    }
    assert!(over.is_empty(), "{over:?}");
}
