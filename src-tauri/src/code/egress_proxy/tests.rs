//! The proxy's judgment, without a socket: names, addresses, the run's
//! list, the TLS greeting, the stand-ins and the profile's last section.

use std::net::IpAddr;

use super::host::{normalize, split_authority, Pattern, Target};
use super::{address, masking, policy, profile, tls};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn name(text: &str) -> Target {
    Target::Name(text.into())
}

/// A ClientHello record naming `host` (or none), as a TLS client sends it.
pub(super) fn client_hello(host: Option<&str>) -> Vec<u8> {
    let mut extensions = Vec::new();
    // An extension before the name, as real clients send.
    extensions.extend_from_slice(&[0x00, 0x17, 0x00, 0x00]);
    if let Some(host) = host {
        let entry_len = 3 + host.len();
        extensions.extend_from_slice(&0u16.to_be_bytes());
        extensions.extend_from_slice(&((entry_len + 2) as u16).to_be_bytes());
        extensions.extend_from_slice(&(entry_len as u16).to_be_bytes());
        extensions.push(0);
        extensions.extend_from_slice(&(host.len() as u16).to_be_bytes());
        extensions.extend_from_slice(host.as_bytes());
    }
    let mut body = vec![0x03, 0x03];
    body.extend_from_slice(&[7u8; 32]);
    body.push(0);
    body.extend_from_slice(&[0x00, 0x02, 0x13, 0x01]);
    body.extend_from_slice(&[0x01, 0x00]);
    body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
    body.extend_from_slice(&extensions);
    let mut handshake = vec![0x01];
    handshake.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    handshake.extend_from_slice(&body);
    let mut record = vec![0x16, 0x03, 0x01];
    record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
    record.extend_from_slice(&handshake);
    record
}

#[test]
fn a_host_is_compared_in_one_form() {
    assert_eq!(normalize("GitHub.COM."), Some(name("github.com")));
    assert_eq!(normalize("bücher.de"), Some(name("xn--bcher-kva.de")));
    assert_eq!(normalize("127.1"), Some(Target::Ip(ip("127.0.0.1"))));
    assert_eq!(normalize("0x7f.0.0.1"), Some(Target::Ip(ip("127.0.0.1"))));
    assert_eq!(normalize("2130706433"), Some(Target::Ip(ip("127.0.0.1"))));
    assert_eq!(
        normalize("[::ffff:127.0.0.1]"),
        Some(Target::Ip(ip("::ffff:127.0.0.1")))
    );
    for bad in [
        "",
        "a b.com",
        "a/b.com",
        "user@a.com",
        "a..com",
        "a.com..",
        "%41.com",
        "-a.com",
    ] {
        assert_eq!(normalize(bad), None, "{bad}");
    }
    assert_eq!(split_authority("github.com:443"), Some(("github.com", 443)));
    assert_eq!(split_authority("[::1]:443"), Some(("[::1]", 443)));
    assert_eq!(split_authority("github.com"), None);
    assert_eq!(split_authority("github.com:0"), None);
    assert_eq!(split_authority("github.com:+443"), None);
    assert_eq!(split_authority("::1:443"), None);
}

#[test]
fn a_wildcard_is_one_exact_label_and_only_where_declared() {
    let wildcard = Pattern::declared("*.example.com").unwrap();
    assert!(wildcard.matches(&name("a.example.com")));
    for not in [
        "example.com",
        "a.b.example.com",
        "aexample.com",
        "a.example.com.evil.org",
        "example.com.a",
    ] {
        assert!(!wildcard.matches(&name(not)), "{not}");
    }
    // A wildcard over a top-level name would open a whole domain.
    assert_eq!(Pattern::declared("*.com"), None);
    // The run's list reads wildcards only from `DECLARED_EGRESS`.
    assert!(policy::RunList::from_declared(&["*.example.com"]).is_none());
    assert!(policy::RunList::from_declared(&["sites you allow"]).is_none());
    let mut list = policy::RunList::from_declared(&["github.com"]).unwrap();
    assert_eq!(list.add("*.npmjs.org"), Err("wildcard"));
    assert_eq!(
        list.add("Registry.NPMJS.org."),
        Ok("registry.npmjs.org".into())
    );
    assert_eq!(
        list.judge(&name("registry.npmjs.org"), 443, true),
        Ok("added for this run")
    );
    assert_eq!(
        list.judge(&name("www.npmjs.org"), 443, true),
        Err("not on the run's list")
    );
    assert_eq!(list.judge(&name("github.com"), 443, true), Ok("declared"));
    assert_eq!(
        list.judge(&name("api.github.com"), 443, true),
        Err("not on the run's list")
    );
}

#[test]
fn private_loopback_link_local_and_embedded_addresses_are_refused() {
    for refused in [
        "127.0.0.1",
        "127.255.0.9",
        "0.0.0.0",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.107.124.23",
        "224.0.0.1",
        "255.255.255.255",
        "192.0.2.1",
        "::1",
        "::",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:8.8.8.8",
        "::127.0.0.1",
        "fe80::1",
        "fc00::1",
        "fd00:ec2::254",
        "ff02::1",
        "64:ff9b::7f00:1",
        "2002:7f00:1::1",
        "2001:0:4136:e378::1",
        "2001:db8::1",
    ] {
        assert!(
            address::refused(ip(refused)).is_some(),
            "{refused} must be refused"
        );
    }
    for public in [
        "8.8.8.8",
        "140.82.112.3",
        "172.32.0.1",
        "100.128.0.1",
        "2606:4700:4700::1111",
        "2a00:1450::1",
    ] {
        assert_eq!(address::refused(ip(public)), None, "{public} is public");
    }
    // A mapped public address is still refused: never guess what a stack
    // does with it.
    assert!(address::refused(ip("::ffff:8.8.8.8")).is_some());
}

#[test]
fn the_refusal_wins_over_the_list_and_over_the_person() {
    let mut list = policy::RunList::from_declared(&["127.0.0.1", "github.com"]).unwrap();
    // A declared loopback address is refused all the same.
    assert_eq!(
        list.judge(&Target::Ip(ip("127.0.0.1")), 443, true),
        Err("loopback")
    );
    // The person cannot allow what is refused.
    for refused in [
        "localhost",
        "metadata.google.internal",
        "printer.local",
        "nas",
        "169.254.169.254",
        "[::ffff:127.0.0.1]",
        "foo.localhost",
    ] {
        assert!(list.add(refused).is_err(), "{refused} cannot be allowed");
    }
    // An address never declared is refused even public.
    assert_eq!(
        list.judge(&Target::Ip(ip("8.8.8.8")), 443, true),
        Err("ip-literal")
    );
    // The ports: a tunnel to 443, a plain request to 80, nothing else.
    assert_eq!(list.judge(&name("github.com"), 22, true), Err("port"));
    assert_eq!(list.judge(&name("github.com"), 80, true), Err("port"));
    assert_eq!(list.judge(&name("github.com"), 443, false), Err("port"));
    assert_eq!(list.judge(&name("github.com"), 80, false), Ok("declared"));
    // What a listed name resolves to decides, every address of it.
    assert_eq!(policy::judge_resolved(&[ip("140.82.112.3")]), Ok(()));
    assert_eq!(
        policy::judge_resolved(&[ip("140.82.112.3"), ip("127.0.0.1")]),
        Err("resolves to loopback")
    );
    assert_eq!(
        policy::judge_resolved(&[ip("10.0.0.5")]),
        Err("resolves to a private address")
    );
    assert_eq!(
        policy::judge_resolved(&[ip("169.254.169.254")]),
        Err("resolves to link-local")
    );
    assert_eq!(policy::judge_resolved(&[]), Err("unresolved"));
}

#[test]
fn the_tls_greeting_names_its_host_or_is_refused() {
    let hello = client_hello(Some("GitHub.com"));
    assert_eq!(tls::read(&hello), tls::Hello::Names("github.com".into()));
    assert_eq!(tls::read(&hello[..20]), tls::Hello::Incomplete);
    assert_eq!(tls::read(&client_hello(None)), tls::Hello::Unreadable);
    assert_eq!(tls::read(b"GET / HTTP/1.1\r\n"), tls::Hello::NotTls);
    // A record that lies about its lengths is unreadable, never read past.
    let mut broken = hello.clone();
    broken[8] = 0xff;
    assert_eq!(tls::read(&broken), tls::Hello::Unreadable);
}

#[test]
fn a_stand_in_is_found_across_chunks_and_in_basic_values() {
    let masked = masking::stand_ins(
        &[("NPM_TOKEN".into(), vec!["registry.npmjs.org".into()])],
        |name| name == "NPM_TOKEN",
    );
    assert_eq!(masked.len(), 1);
    let stand_in = masked[0].stand_in.clone();
    assert!(stand_in.starts_with("subrosa-masked-npm-token-"));
    let text = format!("Authorization: Bearer {stand_in}\r\n");
    let (first, second) = text.as_bytes().split_at(30);
    let mut scanner = masking::Scanner::default();
    assert!(!scanner.feed(first));
    assert!(scanner.feed(second));
    let seen = scanner.found().cloned();
    assert_eq!(
        masking::refusal(&masked, seen.as_ref(), "evil.example.org"),
        "masked credential to a host not approved for it"
    );
    assert_eq!(
        masking::refusal(&masked, seen.as_ref(), "registry.npmjs.org"),
        "masked credential in clear text"
    );
    // In capitals, percent-encoded, in base64 at every alignment and in
    // both alphabets, across chunks: seen too (D7).
    let upper = stand_in.to_ascii_uppercase();
    let percent: String = stand_in.bytes().map(|b| format!("%{b:02X}")).collect();
    let partial = stand_in.replace('-', "%2d");
    let mut spellings = vec![upper, percent, partial];
    {
        use base64::Engine as _;
        for lead in ["", "a", "ab"] {
            let text = format!("{lead}{stand_in}");
            spellings.push(base64::engine::general_purpose::STANDARD.encode(&text));
            spellings.push(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&text));
        }
    }
    for spelled in spellings {
        let body = format!("data={spelled}&x=1");
        let (first, second) = body.as_bytes().split_at(body.len() / 2);
        let mut scanner = masking::Scanner::default();
        let seen = scanner.feed(first) || scanner.feed(second);
        assert!(seen, "{spelled} must be seen");
        assert_eq!(
            masking::refusal(&masked, scanner.found(), "evil.example.org"),
            "masked credential, encoded"
        );
    }
    assert!(!masking::Scanner::default().feed(b"subrosa masked nothing here %7E"));
    use base64::Engine as _;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("me:{stand_in}"));
    let decoded = masking::decoded_basic(&format!(
        "GET / HTTP/1.1\r\nauthorization: Basic {basic}\r\n"
    ));
    assert!(masking::Scanner::default().feed(&decoded[0]));
    // A variable that is not set gets no stand-in; a proxy variable is
    // never masked.
    assert!(masking::stand_ins(&[("GH_TOKEN".into(), vec![])], |_| false).is_empty());
    assert!(!masking::maskable("HTTPS_PROXY"));
    assert!(!masking::maskable("HERMES_HOME"));
    assert!(!masking::maskable("A-B"));
}

#[test]
fn the_runs_network_is_the_profiles_last_word() {
    let section = profile::network_section(&[4100, 4200]);
    let profile = format!("(version 1)\n(allow default)\n(deny file-write*)\n{section}");
    assert!(profile::ends_on_the_runs_network(&profile, &[4100, 4200]));
    // A rule after it, or a port that is not the run's, breaks it.
    assert!(!profile::ends_on_the_runs_network(
        &format!("{profile}(allow network-outbound (remote ip \"*:*\"))\n"),
        &[4100, 4200]
    ));
    assert!(!profile::ends_on_the_runs_network(&profile, &[4100]));
    // The refusal before the broad allow would be overruled by it.
    let early = format!("(version 1)\n{section}(allow default)\n");
    assert!(!profile::ends_on_the_runs_network(&early, &[4100, 4200]));
    // A port of the run not granted again after the refusal.
    let missing = format!(
        "(version 1)\n(allow default)\n{}",
        profile::network_section(&[4100])
    );
    assert!(!profile::ends_on_the_runs_network(&missing, &[4100, 4200]));
}

/// The CLI's real profile, with a run's proxy: its network section is the
/// last word, and names the proxy and the runtime's own ports.
#[cfg(target_os = "macos")]
#[test]
fn the_cli_profile_ends_on_the_runs_network() {
    let data = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let proxy = super::RunProxy::open(super::RunEgress {
        run_id: "run-profile".into(),
        ledger: Some(memory()),
        ..Default::default()
    })
    .unwrap();
    let (profile, ports) = crate::hermes_bridge::headless::cli_profile_with_egress_for_tests(
        data.path(),
        &work.path().canonicalize().unwrap(),
        &proxy,
    )
    .unwrap();
    assert!(
        profile::ends_on_the_runs_network(&profile, &ports),
        "the run's network must close the profile:\n{}",
        &profile[profile.len().saturating_sub(800)..]
    );
}

/// A ledger in memory, for a proxy the test opens.
pub(super) fn memory() -> std::sync::Arc<dyn super::LedgerSink> {
    std::sync::Arc::new(super::MemoryLedger::default())
}

#[test]
fn the_runtime_gets_the_proxy_with_its_token_and_the_declared_variables_only() {
    let person = |name: &str| -> Option<std::ffi::OsString> {
        match name {
            "NPM_TOKEN" => Some("npm_real_secret".into()),
            "MY_SECRET" => Some("real-secret".into()),
            "RUST_LOG" => Some("debug".into()),
            "LEAKY" => Some("cdm_abcdefghijklmnop".into()),
            _ => None,
        }
    };
    let proxy = super::RunProxy::open_with(
        super::RunEgress {
            run_id: "run-env".into(),
            pass_env: vec!["RUST_LOG".into(), "LEAKY".into(), "ABSENT".into()],
            secret_env: vec!["MY_SECRET".into(), "NPM_TOKEN".into()],
            ledger: Some(memory()),
            ..Default::default()
        },
        std::sync::Arc::new(super::SystemNet),
        person,
    )
    .unwrap();
    let env: std::collections::HashMap<String, String> = proxy.env().into_iter().collect();
    let url = &env["HTTPS_PROXY"];
    assert!(
        url.starts_with("http://run:") && url.ends_with(&format!("@127.0.0.1:{}", proxy.port()))
    );
    for name in [
        "HTTP_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        assert_eq!(&env[name], url);
    }
    assert_eq!(env["NO_PROXY"], "127.0.0.1,localhost,::1");
    // Declared plain: as it is. Declared secret: a stand-in, never the
    // value. A provider key under any name, or a variable not set: absent.
    assert_eq!(env["RUST_LOG"], "debug");
    assert!(env["NPM_TOKEN"].starts_with(masking::PREFIX));
    assert!(env["MY_SECRET"].starts_with(masking::PREFIX));
    assert!(!env.values().any(|value| value.contains("real")));
    assert!(!env.contains_key("LEAKY"));
    assert!(!env.contains_key("ABSENT"));
    assert!(!env.contains_key("GH_TOKEN"));
    // Opening refuses what the run cannot hold, and a run with no ledger.
    for (declared, added, ledger) in [
        (vec!["not-declared.example.org"], vec![], Some(memory())),
        (vec![], vec!["localhost".to_string()], Some(memory())),
        (vec![], vec!["*.npmjs.org".to_string()], Some(memory())),
        (vec![], vec![], None),
    ] {
        assert!(super::RunProxy::open(super::RunEgress {
            run_id: "run-refused".into(),
            declared,
            added,
            ledger,
            ..Default::default()
        })
        .is_err());
    }
    assert!(super::RunProxy::open(super::RunEgress {
        run_id: "run-refused".into(),
        pass_env: vec!["HTTPS_PROXY".into()],
        ledger: Some(memory()),
        ..Default::default()
    })
    .is_err());
}

#[test]
fn the_declared_list_holds_no_wildcard_but_the_permitted_ones() {
    // Exactly none permitted today: a wildcard over a shared front (a CDN)
    // would let a tunnel for one name reach another behind the same front.
    assert!(policy::PERMITTED_WILDCARDS.is_empty());
    for row in crate::egress::DECLARED_EGRESS {
        let wildcard = row.host.contains('*')
            || matches!(Pattern::declared(row.host), Some(Pattern::OneLabelUnder(_)));
        assert!(
            !wildcard || policy::PERMITTED_WILDCARDS.contains(&row.host),
            "{} is a wildcard the declared list may not hold",
            row.host
        );
    }
    // And a run cannot be opened on one that is not permitted, even when
    // the table declares it.
    assert!(policy::RunList::from_declared(&["*.sharepoint.com"]).is_none());
    let table = [crate::egress::EgressHost {
        host: "*.cdn.example.org",
        reach: crate::egress::Reach::WhenAsked,
        reason: "A shared front, declared here only to be refused.",
    }];
    assert!(policy::RunList::from_declared_in(&["*.cdn.example.org"], &table).is_none());
    // The same table with an exact name opens.
    let exact = [crate::egress::EgressHost {
        host: "cdn.example.org",
        reach: crate::egress::Reach::WhenAsked,
        reason: "An exact name, which a run may hold.",
    }];
    assert!(policy::RunList::from_declared_in(&["cdn.example.org"], &exact).is_some());
}

#[test]
fn this_machines_networks_refuse_even_a_public_range() {
    let networks = vec![(ip("2a01:e0a:1:2::5"), 64)];
    assert_eq!(
        policy::judge_local(&[ip("2a01:e0a:1:2::77")], Some(&networks)),
        Err("on this machine's network")
    );
    assert_eq!(
        policy::judge_local(&[ip("2606:4700:4700::1111")], Some(&networks)),
        Ok(())
    );
    assert_eq!(
        policy::judge_local(&[ip("2606:4700:4700::1111")], None),
        Err("this machine's networks cannot be read")
    );
}

/// The run's environment is a closed list (D8): the audit's three names,
/// an unknown one and a provider key are absent; who the person is, the
/// locale and the shell pass; what the app set on the command stays.
#[test]
fn the_runs_environment_is_a_closed_list() {
    let person: Vec<(std::ffi::OsString, std::ffi::OsString)> = [
        ("HOME", "/Users/me"),
        ("USER", "me"),
        ("LANG", "fr_FR.UTF-8"),
        ("LC_ALL", "/etc/evil"),
        ("SHELL", "/bin/zsh"),
        ("TERM", "xterm-256color"),
        ("HOMEBREW_GITHUB_API_TOKEN", "ghp_real"),
        ("GH_ENTERPRISE_TOKEN", "ghe_real"),
        ("npm_config__authToken", "npm_real"),
        ("CARGO_REGISTRY_TOKEN", "cargo_real"),
        ("AWS_SECRET_ACCESS_KEY", "aws_real"),
        ("SOMETHING_NOBODY_PLANNED", "x"),
        ("SSH_AUTH_SOCK", "/private/tmp/ssh"),
        ("PATH", "/Users/me/bin:/usr/bin"),
    ]
    .into_iter()
    .map(|(name, value)| (name.into(), value.into()))
    .collect();
    let mut command = std::process::Command::new("/usr/bin/true");
    command.env("HERMES_HOME", "/data/code-cli/hermes");
    command.env("PATH", "/toolchain/bin:/usr/bin");
    command.env("HTTPS_PROXY", "http://run:t@127.0.0.1:1");
    command.env_remove("OPENAI_API_KEY");
    crate::hermes_bridge::headless::close_the_environment_from(&mut command, person.into_iter());
    let env: std::collections::HashMap<String, String> = command
        .get_envs()
        .filter_map(|(name, value)| {
            Some((name.to_str()?.to_string(), value?.to_str()?.to_string()))
        })
        .collect();
    for absent in [
        "HOMEBREW_GITHUB_API_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "npm_config__authToken",
        "CARGO_REGISTRY_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "SOMETHING_NOBODY_PLANNED",
        "SSH_AUTH_SOCK",
        "LC_ALL",
    ] {
        assert!(!env.contains_key(absent), "{absent} entered the run");
    }
    assert!(!env.values().any(|value| value.contains("_real")));
    assert_eq!(env["HOME"], "/Users/me");
    assert_eq!(env["USER"], "me");
    assert_eq!(env["LANG"], "fr_FR.UTF-8");
    assert_eq!(env["SHELL"], "/bin/zsh");
    assert_eq!(env["HERMES_HOME"], "/data/code-cli/hermes");
    assert_eq!(env["PATH"], "/toolchain/bin:/usr/bin");
    assert!(env["HTTPS_PROXY"].starts_with("http://run:"));
    assert_eq!(env[crate::hermes_bridge::headless::ENV_CLOSED_MARK], "1");
}
