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
fn realistic_env(root: &Path) -> Option<(&'static str, String)> {
    let name = root.file_name()?.to_string_lossy().into_owned();
    // Fake secrets made now, so that no repository holds them (a literal
    // here would be found in this very file, tracked by git).
    let fake = |prefix: &str| format!("{prefix}{}", uuid::Uuid::new_v4().simple());
    let found = match name.as_str() {
        "CarpeDiem" => ("operator/.env", format!("PORT=3000\nHOST=0.0.0.0\nRPC_URL=https://sepolia.base.org\nCHAIN_ID=84532\nOPERATOR_PRIVATE_KEY={}\nESCROW_ADDRESS=0xB5C8698CFb49f1435b7Ffdd63a450E5454764357\nUSDC_ADDRESS=0x5B6Bc5cfffaBA941B57e4Da0D2ff0a2e3D96C7cD\nDIEM_ADDRESS=0xfAEa334933117dFd16A8E30125893Aea65fE7BE8\nVENICE_API_URL=https://api.venice.ai/api/v1\nJWT_SECRET={}\nJWT_EXPIRY=7d\nSMTP_HOST=mail.infomaniak.com\nSMTP_PORT=587\nSMTP_USER=login@carpe-diem.xyz\nSMTP_PASS={}\nEMAIL_FROM=Carpe Diem <login@carpe-diem.xyz>\nRESEND_API_KEY={}\nSWAP_TARGET=0x13be69480C1b8ec300eECF099216279DEcfB948a\nPROVIDER_ADDRESS=0xA96a9477F52833841f0F360A1B41160Fd4E82A91\nRATE_LIMIT_WINDOW=1 minute\nRATE_LIMIT_ENABLED=true\nMIN_BALANCE_USDC=0.01\n", fake("0x"), fake("Jw-"), fake("Sm-"), fake("re_"))),
        "Carpe Reporter" => ("deploy/.env", format!("CARPE_BASE=https://carpe-diem.xyz\nCARPE_API_KEY={}\nBLOG_BOT_TOKEN={}\nCRITIC_MODEL=claude-opus-5-5\nWRITER_MODEL=claude-sonnet-5-5\nWRITER_MAX_USD_PER_ARTICLE=0.50\nGITHUB_TOKEN={}\nGITHUB_REPO=Lumen-labs-ch/Carpe-diem-\nIMAGE_MODEL=seedream-v5-lite\nREPORTER_DATA=~/reporter-data\nREPO_DIR=~/carpediem-repo\nREPORTER_SKILL_DIR=~/.hermes/skills/content/carpe-reporter\n", fake("cdm_"), fake("Bt-"), fake("ghp_"))),
        "Carpe MCP" => ("deploy/mcp.env", format!("CARPE_OAUTH_ISSUER=https://compte.carpe-diem.xyz\nCARPE_MCP_PUBLIC_URL=https://mcp.carpe-diem.xyz\nCARPE_MCP_LOG_SALT={}\nCARPE_MCP_ALLOWED_ORIGINS=https://claude.ai,https://chatgpt.com\n", fake("Ls-"))),
        "budget-engine" => (".env", format!("BUDGET_TEST_PDFS=/chemin/Comptes\nTELEGRAM_ALLOWED_USERS=<Morgan>,<Marina>\nTELEGRAM_BOT_TOKEN=123456789:{}\n", fake("Tg"))),
        _ => (".env", format!("APP_NAME=\"Sub Rosa\"\nVITE_APP_TITLE=\"Carpe Diem\"\nSUPPORT_EMAIL=support@carpe-diem.xyz\nDEFAULT_MODEL=kimi-k2-7-code\nOPERATOR_BASE=https://carpe-diem.xyz/api/operator/v1\nSENTRY_ORG=carpe-diem\nRELEASES_REPO=Irdanwen/sub-rosa-releases\nBUNDLE_ID=xyz.carpediem.subrosa\nAPI_KEY={}\n", fake("cdm_"))),
    };
    Some(found)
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

/// D6-1, measured: each project's realistic `.env`, served, against its
/// own code. `SUBROSA_SELF_ROOTS` names the projects (this worktree and
/// the four repositories); each must stay under one file in a hundred.
#[test]
#[ignore = "reads the source code of projects on this disk"]
fn each_project_s_own_settings_are_not_kept() {
    let Some(roots) = std::env::var_os("SUBROSA_SELF_ROOTS") else {
        return;
    };
    for root in std::env::split_paths(&roots) {
        let root = root.canonicalize().unwrap();
        let (place, env) = realistic_env(&root).unwrap();
        let served = root.join(place);
        let extracted = values_of(&served, &env);
        let kept = super::super::secret_public::not_readable(&served, extracted.clone());
        let files = project_sources(&root);
        let mut refused: std::collections::BTreeSet<&str> = Default::default();
        let mut by_value: std::collections::BTreeMap<&str, usize> = Default::default();
        for (path, text) in &files {
            for value in &kept {
                if text.contains(value.as_str()) {
                    refused.insert(path);
                    *by_value.entry(value).or_default() += 1;
                }
            }
        }
        eprintln!(
            "own settings, {}: {} values extracted, {} kept after the project's own files; {} of {} source files hold a kept value ({:.3} %)",
            root.display(),
            extracted.len(),
            kept.len(),
            refused.len(),
            files.len(),
            100.0 * refused.len() as f64 / files.len().max(1) as f64
        );
        for (value, count) in &by_value {
            eprintln!("  {count} files hold {value:?}");
        }
        assert!(files.len() > 20, "{}: too few source files", root.display());
        assert!(
            refused.len() * 100 < files.len(),
            "{}: {} of {} source files",
            root.display(),
            refused.len(),
            files.len()
        );
    }
}

/// P3 counts the proxy's refusals too (D6-1): once this project's realistic
/// `.env` was served, benign requests that carry no served value (the
/// runtime's identity, a compression, a summary, a question about the
/// project's code) are refused to no model outside a TEE; the API key, sent,
/// is. `SUBROSA_SELF_ROOT` is this worktree.
#[test]
#[ignore = "reads the source code of this worktree"]
fn benign_requests_go_after_a_served_env() {
    let Some(root) = std::env::var_os("SUBROSA_SELF_ROOT") else {
        return;
    };
    let root = Path::new(&root).canonicalize().unwrap();
    let (_held, _dir) = held();
    let (place, env) = realistic_env(&root).unwrap();
    let key = env
        .lines()
        .find_map(|line| line.strip_prefix("API_KEY="))
        .unwrap()
        .to_string();
    remember(&root.join(place), &env);
    let bridge = std::fs::read_to_string(root.join("src-tauri/src/hermes_bridge.rs")).unwrap();
    let start = bridge.find("const JUNE_SOUL_MD: &str = r#\"").unwrap();
    let soul = &bridge[start..start + bridge[start..].find("\"#;").unwrap()];
    let branding = std::fs::read_to_string(root.join("src-tauri/src/carpe_diem/branding.rs"))
        .unwrap_or_default();
    let corpus: Vec<(&str, String)> = vec![
        ("the runtime's identity", soul.to_string()),
        (
            "a compression",
            "Compress the conversation so far. The person asked Sub Rosa to switch the default model to kimi-k2-7-code, and to check the Carpe Diem operator base https://carpe-diem.xyz/api/operator/v1 and the releases in Irdanwen/sub-rosa-releases.".into(),
        ),
        (
            "a summary",
            "Summarize: Sub Rosa (xyz.carpediem.subrosa) ships through Carpe Diem; support@carpe-diem.xyz answers; Sentry org carpe-diem.".into(),
        ),
        (
            "a question about the project's code",
            format!("What does this code of Sub Rosa do?\n{}", &branding[..branding.len().min(4000)]),
        ),
    ];
    let mut refused = Vec::new();
    for (label, content) in &corpus {
        let request = serde_json::to_vec(&serde_json::json!({
            "model": "kimi-k2-7-code",
            "messages": [
                { "role": "system", "content": soul },
                { "role": "user", "content": content },
            ],
        }))
        .unwrap();
        if carried_in(&request) != Ok(false) {
            refused.push(*label);
        }
    }
    eprintln!(
        "benign requests refused outside a TEE: {} of {}: {refused:?}",
        refused.len(),
        corpus.len()
    );
    assert!(refused.is_empty(), "{refused:?}");
    // The witness: the served key itself is refused.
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
        "The default model is kimi-k2-7-code.\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    remember(
        &root.join(".env"),
        "DEFAULT_MODEL=kimi-k2-7-code\nAPI_KEY=Zq81-unseen-token-55\n",
    );
    assert_eq!(carried_in(&body("use kimi-k2-7-code")), Ok(false));
    assert_eq!(
        carried_in(&body("the key is Zq81-unseen-token-55")),
        Ok(true)
    );
}
