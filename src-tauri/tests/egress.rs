//! Where this binary is allowed to send bytes.
//!
//! "Your prompts do not go anywhere else" is the product. It was an argument
//! about architecture — true, and unmeasured. The audit proposed proving it by
//! diverting DNS to a collector and exercising every flow; that test is green
//! whenever a flow simply fails to run, which is the worst property a security
//! test can have.
//!
//! This is the static version, and it holds for a reason the runtime one does
//! not: an HTTP client that is never built cannot send anything, so if every
//! client comes from `http_client` and every destination is a declared
//! constant, the set of reachable hosts is the set below. Adding a destination
//! then means editing this file, in the same commit, where a reviewer sees it.
// Integration tests fail by panicking; the production rules on unwrap and
// expect (Cargo.toml [lints]) stop at this crate boundary.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::path::Path;

// The list itself lives in `src/egress.rs`, not here: the Privacy screen in
// Settings renders the same rows, so a destination that fails this test is also
// one the user would never have been shown. Two copies would let those drift.
use os_june_lib::egress::{Reach, DECLARED_EGRESS};

/// Files allowed to build a `reqwest::Client` outside `http_client`, and why.
fn client_factory_exempt(path: &str) -> bool {
    // The import fetcher's policy is STRICTER than the shared one: it
    // re-validates every redirect target against the SSRF preflight
    // (`ingest/link.rs`), which the shared factory cannot express because it
    // does not know about import links. Weakening it to use the factory would
    // be a downgrade.
    path.ends_with("ingest/fetch.rs") || path.ends_with("http_client.rs")
}

fn rust_sources(dir: &Path, out: &mut Vec<(String, String)>) {
    let mut found = Vec::new();
    collect_sources(dir, &mut found);
    let test_only = test_only_modules(&found);
    out.extend(found.into_iter().filter(|(path, _)| {
        !test_only
            .iter()
            .any(|module| path == module || (module.ends_with('/') && path.starts_with(module)))
    }));
}

fn collect_sources(dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            // A module's test file (`tests.rs`, `sync_tests.rs`) is compiled
            // only under `#[cfg(test)]` where its parent declares it, so it is
            // fixtures, like the inline test modules `shipping_code` drops.
            && !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with("tests.rs"))
        {
            if let Ok(source) = std::fs::read_to_string(&path) {
                out.push((path.display().to_string().replace('\\', "/"), source));
            }
        }
    }
}

/// The files of every module declared `#[cfg(test)] mod name;` (the web
/// client's exports, `agent_lite::web_features`): compiled only for tests,
/// they are fixtures like a `tests.rs`, whatever their name. Each entry is a
/// file path, or a folder path ending in `/`.
fn test_only_modules(sources: &[(String, String)]) -> Vec<String> {
    let mut modules = Vec::new();
    for (path, source) in sources {
        let Some((folder, file)) = path.rsplit_once('/') else {
            continue;
        };
        let parent = if ["mod.rs", "lib.rs", "main.rs"].contains(&file) {
            folder.to_string()
        } else {
            path.trim_end_matches(".rs").to_string()
        };
        let mut after_cfg_test = false;
        // A `#[path = "file.rs"]` between `#[cfg(test)]` and the `mod`
        // names the module's file (C8.1's `prison`, in `corpus_prison.rs`),
        // beside the declaring file; other attributes there are passed over.
        let mut path_attr: Option<String> = None;
        for line in source.lines().map(str::trim) {
            if after_cfg_test {
                if let Some(file) = line
                    .strip_prefix("#[path = \"")
                    .and_then(|rest| rest.strip_suffix("\"]"))
                {
                    path_attr = Some(file.to_string());
                    continue;
                }
                if line.starts_with("#[") {
                    continue;
                }
                let declared = line
                    .strip_prefix("pub(crate) mod ")
                    .or_else(|| line.strip_prefix("pub mod "))
                    .or_else(|| line.strip_prefix("mod "))
                    .and_then(|rest| rest.strip_suffix(';'));
                if let Some(name) = declared {
                    match path_attr.take() {
                        Some(file) => modules.push(format!("{folder}/{file}")),
                        None => {
                            modules.push(format!("{parent}/{name}.rs"));
                            modules.push(format!("{parent}/{name}/"));
                        }
                    }
                }
            }
            after_cfg_test = line == "#[cfg(test)]";
            path_attr = None;
        }
    }
    modules
}

/// Merge of C8.1: a test module whose file a `#[path]` names, with other
/// attributes beside, is that file.
#[test]
fn a_test_module_named_by_its_path_attribute_is_that_file() {
    let sources = vec![(
        "src/code/auto/mod.rs".to_string(),
        "#[cfg(test)]\n#[path = \"corpus_prison.rs\"]\nmod prison;\n#[cfg(test)]\n#[cfg(target_os = \"macos\")]\nmod pass8;\nmod shipping;\n".to_string(),
    )];
    assert_eq!(
        test_only_modules(&sources),
        vec![
            "src/code/auto/corpus_prison.rs".to_string(),
            "src/code/auto/pass8.rs".to_string(),
            "src/code/auto/pass8/".to_string(),
        ]
    );
}

#[test]
fn a_module_declared_for_tests_only_is_not_scanned_as_shipping_code() {
    let sources = vec![(
        "src/agent_lite/mod.rs".to_string(),
        "#[cfg(test)]\nmod web_features;\nmod shipping;\n".to_string(),
    )];
    assert_eq!(
        test_only_modules(&sources),
        vec![
            "src/agent_lite/web_features.rs".to_string(),
            "src/agent_lite/web_features/".to_string(),
        ]
    );
}

/// The source with `#[cfg(test)]` modules and comment lines removed.
///
/// Fixtures are the bulk of the host names in this crate — `cdn.example.com`,
/// `auth.linear.app`, `192.168.1.10` — and they are exactly the strings a test
/// SHOULD contain. Scanning them would make this file a list of test data.
fn shipping_code(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut depth: i32 = 0;
    let mut in_test_module = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if !in_test_module && trimmed.starts_with("#[cfg(test)]") {
            in_test_module = true;
            depth = 0;
            continue;
        }
        if in_test_module {
            depth += line.matches('{').count() as i32;
            depth -= line.matches('}').count() as i32;
            if depth <= 0 && line.contains('}') {
                in_test_module = false;
            }
            continue;
        }
        if trimmed.starts_with("//") || trimmed.starts_with("*") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Host names appearing in `https://…` / `http://…` literals.
fn hosts_in(source: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for (index, _) in source.match_indices("://") {
        let before = &source[..index];
        if !(before.ends_with("https") || before.ends_with("http")) {
            continue;
        }
        let rest = &source[index + 3..];
        let host: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .collect();
        // A host with no dot is not a host: it is `{base}`, a truncated
        // fixture, or a scheme-relative fragment.
        if !host.contains('.') {
            continue;
        }
        hosts.push(host.trim_matches('.').to_ascii_lowercase());
    }
    hosts.retain(|host| !host.is_empty());
    hosts.sort();
    hosts.dedup();
    hosts
}

fn is_declared(host: &str) -> bool {
    DECLARED_EGRESS.iter().any(|entry| host == entry.host)
}

/// Strings shaped like a URL that are formats, not destinations: the first
/// line of every Git LFS pointer, which the legacy review recognises.
const FORMAT_MARKERS: &[&str] = &["version https://git-lfs.github.com/spec/v1"];

/// Hosts that appear in source but are not destinations: documentation links,
/// XML namespaces, licence URLs, schema identifiers.
fn not_a_destination(host: &str) -> bool {
    const NON_DESTINATIONS: &[&str] = &[
        "localhost",
        "example.com",
        "example.org",
        "www.w3.org",
        "schema.tauri.app",
        "docs.rs",
        "rustsec.org",
        "developer.apple.com",
        "developer.mozilla.org",
        "www.rfc-editor.org",
        "datatracker.ietf.org",
        "creativecommons.org",
        "www.gnu.org",
        "opensource.org",
        "spdx.org",
        "purl.org",
        // The Office Open XML namespaces written into every DOCX, XLSX and
        // PPTX the app produces (ADR-0089, ADR-0090).
        "schemas.openxmlformats.org",
        // The URI naming Word's compatibility setting in a note's DOCX, so
        // the file opens without a compatibility banner (ADR-0176).
        "schemas.microsoft.com",
        "ns.adobe.com",
        "www.apple.com",
        "itunes.apple.com",
        "rss.applemarketingtools.com",
        // The Windows webview's own origin, patched into a Hermes config file.
        // It is what the app is called, not somewhere it goes.
        "tauri.localhost",
    ];
    NON_DESTINATIONS.contains(&host)
        || host.ends_with(".local")
        || host.starts_with("127.")
        || host.starts_with("0.0.0.0")
        || host == "[::1]"
        || host == "::1"
}

#[test]
fn every_http_client_comes_from_the_shared_factory() {
    let mut sources = Vec::new();
    rust_sources(Path::new("src"), &mut sources);
    assert!(sources.len() > 40, "the scan is looking in the wrong place");

    let mut offenders = Vec::new();
    for (path, source) in &sources {
        if client_factory_exempt(path) {
            continue;
        }
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || trimmed.starts_with("///") {
                continue;
            }
            if line.contains("reqwest::Client::builder()")
                || line.contains("reqwest::Client::new()")
            {
                offenders.push(format!("{path}:{}: {}", index + 1, line.trim()));
            }
        }
    }

    assert_eq!(
        offenders,
        Vec::<String>::new(),
        "build clients through `crate::http_client` so the redirect policy, the \
         timeout, and the inventory in this file all still mean something."
    );
}

#[test]
fn no_undeclared_host_appears_in_the_source() {
    let mut sources = Vec::new();
    rust_sources(Path::new("src"), &mut sources);

    let mut undeclared: Vec<String> = Vec::new();
    for (path, source) in &sources {
        // Format markers written in a URL's shape, never fetched: only
        // their exact text is exempt, not their host.
        let scrubbed = FORMAT_MARKERS
            .iter()
            .fold(shipping_code(source), |text, marker| {
                text.replace(marker, "")
            });
        for host in hosts_in(&scrubbed) {
            if is_declared(&host) || not_a_destination(&host) {
                continue;
            }
            undeclared.push(format!("{host}  ({path})"));
        }
    }
    undeclared.sort();
    undeclared.dedup();

    assert_eq!(
        undeclared,
        Vec::<String>::new(),
        "a new outbound destination must be declared in DECLARED_EGRESS with a \
         reason, or listed as not-a-destination if it is a documentation link. \
         The settings screen reads the same list, so an undeclared host would \
         also be one the user is never shown."
    );
}

/// Sites that build a URL whose host is not a literal, and why each is
/// nevertheless bounded. Every entry names what decides the host.
fn computed_host_is_accounted_for(path: &str, line: &str) -> bool {
    // A pasted import link with no scheme. The host is the user's, and every
    // one of them goes through `validate_public_http_url` in june-api: HTTPS,
    // then a DNS preflight requiring every resolved address to be public.
    if path.ends_with("ingest/link.rs") && line.contains("format!(\"https://{trimmed}\")") {
        return true;
    }
    // The configured Carpe Diem base, bounded by `validate_base_url` (https
    // outside loopback) and shown to the user on the Privacy screen.
    if line.contains("base_url()") || line.contains("catalog_base_url()") || line.contains("{base}")
    {
        return true;
    }
    // A connector's own address, or one its sign-in metadata names (ADR-0092).
    // The person chose the connector, and `connectors::mcp::validate_endpoint`
    // admits only https, or plain http on this machine, before any of these
    // origins is built; every request is also a row in the egress ledger.
    if path.ends_with("connectors/oauth.rs")
        && (line.contains("format!(\"https://{host}{port}\")")
            || line.contains("format!(\"http://{host}{port}\")"))
    {
        return true;
    }
    // A media file the backend told us to fetch, often a signed CDN URL on
    // another host. The key is attached only when the host matches the
    // backend's (`same_host`), so a redirect elsewhere carries no credential.
    if path.ends_with("carpe_diem/media.rs") && line.contains("resolve_media_url") {
        return true;
    }
    false
}

/// The hole the literal scan leaves: `format!("https://{host}/x")` names no
/// host, so the scan above cannot see it. This does not try to prove such a
/// site is safe — it makes it impossible to add one without saying where the
/// host comes from.
#[test]
fn every_computed_host_says_what_decides_it() {
    let mut sources = Vec::new();
    rust_sources(Path::new("src"), &mut sources);

    let mut unaccounted = Vec::new();
    for (path, source) in &sources {
        for (index, line) in shipping_code(source).lines().enumerate() {
            // An http(s) scheme immediately followed by an interpolation is a
            // host this file cannot read. Other schemes are not egress:
            // `sqlite://` names a file, `ipc:` names the webview bridge.
            let computed = line.contains("http://{")
                || line.contains("https://{")
                || line.contains("ws://{")
                || line.contains("wss://{");
            if !computed {
                continue;
            }
            if computed_host_is_accounted_for(path, line) {
                continue;
            }
            unaccounted.push(format!("{path}:{}: {}", index + 1, line.trim()));
        }
    }

    assert_eq!(
        unaccounted,
        Vec::<String>::new(),
        "this URL's host is computed, so DECLARED_EGRESS cannot see it. Add a \
         row to `computed_host_is_accounted_for` naming what bounds the host, \
         or build the URL from a declared constant."
    );
}

#[test]
fn the_computed_host_scan_can_see_one() {
    // The guard above is worthless if the pattern never matches.
    let sample = "let url = format!(\"https://{host}/collect\");";
    assert!(sample.contains("https://{"));
    // And that a database path is not mistaken for a destination.
    assert!(!"format!(\"sqlite://{}\", path.display())".contains("https://{"));
    assert!(!computed_host_is_accounted_for("src/telemetry.rs", sample));
}

#[test]
fn the_declared_list_is_the_one_the_user_reads() {
    // Shape assertions live next to the constant, in `src/egress.rs`. What
    // belongs here is the link between the two: every host in the source is in
    // the list, and the list is what the settings screen renders.
    assert!(DECLARED_EGRESS.len() >= 8, "the list looks truncated");
    assert!(DECLARED_EGRESS
        .iter()
        .any(|entry| entry.reach == Reach::Always));
    assert!(DECLARED_EGRESS
        .iter()
        .any(|entry| entry.reach == Reach::WhenAsked));
}

#[test]
fn the_scanner_can_see_a_host_when_there_is_one() {
    // A scan that silently matched nothing would pass forever.
    let sample = r#"let url = "https://telemetry.example.net/collect";"#;
    assert_eq!(hosts_in(sample), vec!["telemetry.example.net".to_string()]);
    assert!(!is_declared("telemetry.example.net"));
    assert!(!not_a_destination("telemetry.example.net"));
}

/// The code service (ADR-0124) is a destination of its own runtime only: it
/// binds loopback, drops a peer that is not loopback, and is reached at the
/// declared `127.0.0.1` row. A listener on another address would be a new
/// way in, so it fails here.
#[test]
fn the_code_service_listens_on_loopback_only() {
    let source = std::fs::read_to_string("src/code/service/mod.rs").unwrap();
    let source = shipping_code(&source);
    let binds: Vec<&str> = source
        .lines()
        .filter(|line| line.contains("TcpListener::bind"))
        .collect();
    assert!(!binds.is_empty(), "the scan is looking in the wrong place");
    assert!(
        binds
            .iter()
            .all(|line| line.contains("Ipv4Addr::LOCALHOST") || line.contains("\"127.0.0.1")),
        "{binds:?}"
    );
    assert!(source.contains("is_loopback()"));
    assert!(hosts_in(&source).iter().all(|host| host == "127.0.0.1"));
    assert!(is_declared("127.0.0.1"));
}
