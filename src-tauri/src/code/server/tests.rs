//! The service's own tests (lot C6.4): its words, its declared egress, its
//! refusal of a run without a sandbox, and that it listens on nothing but
//! the loopback.
use super::*;

fn words(list: &[&str]) -> std::vec::IntoIter<String> {
    list.iter()
        .map(|s| (*s).to_string())
        .collect::<Vec<_>>()
        .into_iter()
}

#[test]
fn the_service_words_parse_and_anything_else_is_refused() {
    assert_eq!(
        parse("serve", words(&["--data-dir", "/d", "--unsandboxed-runs"])).unwrap(),
        Command::Serve {
            data_dir: Some(PathBuf::from("/d")),
            unsandboxed_runs: true
        }
    );
    assert_eq!(
        parse("serve", words(&[])).unwrap(),
        Command::Serve {
            data_dir: None,
            unsandboxed_runs: false
        }
    );
    // Not a word of serve's: refused, never ignored.
    assert!(parse("serve", words(&["--listen", "0.0.0.0:80"])).is_err());
    assert!(parse("serve", words(&["now"])).is_err());
    assert!(parse("jobs", words(&["--unsandboxed-runs"])).is_err());
    assert_eq!(
        parse("account", words(&["login", "--name", "NUC"])).unwrap(),
        Command::Account {
            data_dir: None,
            action: AccountAction::Login("NUC".into())
        }
    );
    assert!(parse("account", words(&["pair", "--name", "x"])).is_err());
    assert!(parse("account", words(&["export-key"])).is_err());
    assert_eq!(
        parse("approvals", words(&["accept", "k1", "--data-dir", "/d"])).unwrap(),
        Command::Approvals {
            data_dir: Some(PathBuf::from("/d")),
            action: ApprovalsAction::Accept("k1".into())
        }
    );
    assert!(parse("approvals", words(&["accept"])).is_err());
    // No word accepts a key from the command line.
    assert!(parse("approvals", words(&["accept", "k1", "ABCD"])).is_err());
    match parse(
        "submit",
        words(&["--dir", "/w", "--data-dir", "/d", "--prompt", "x"]),
    )
    .unwrap()
    {
        Command::Submit { data_dir, run_args } => {
            assert_eq!(data_dir, Some(PathBuf::from("/d")));
            assert_eq!(
                run_args,
                ["--dir", "/w", "--data-dir", "/d", "--prompt", "x"]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_service_speaks_only_to_https_origins_it_names() {
    let hosts = declared_egress(
        Some("https://subrosa.example.org"),
        "https://api.carpe-diem.example",
    )
    .unwrap();
    assert_eq!(
        hosts,
        ["subrosa.example.org:443", "api.carpe-diem.example:443"]
    );
    // No account: Carpe Diem alone.
    assert_eq!(
        declared_egress(None, "https://cd.example:8443").unwrap(),
        ["cd.example:8443"]
    );
    for refused in [
        "http://subrosa.example.org",
        "ftp://subrosa.example.org",
        "https://user:pass@subrosa.example.org",
        "not a url",
        "http://192.168.1.10:8080",
    ] {
        assert!(
            declared_egress(Some(refused), "https://cd.example").is_err(),
            "{refused}"
        );
        assert!(declared_egress(None, refused).is_err(), "{refused}");
    }
    // A loopback http origin: a debug build's test service only.
    assert_eq!(
        declared_egress(Some("http://127.0.0.1:47310"), "https://cd.example").is_ok(),
        cfg!(debug_assertions)
    );
}

#[test]
fn a_machine_without_a_sandbox_runs_nothing_unless_the_person_said_so() {
    assert!(refusal(false, false).is_some());
    assert!(refusal(false, true).is_none());
    assert!(refusal(true, false).is_none());
    assert!(refusal(true, true).is_none());
}

#[test]
fn a_job_runs_on_the_services_folder_whatever_it_named() {
    let stripped = strip_data_dir(
        [
            "run",
            "--data-dir",
            "/elsewhere",
            "--dir",
            "/w",
            "--data-dir=/other",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect(),
    );
    assert_eq!(stripped, ["run", "--dir", "/w"]);
}

#[test]
fn the_units_key_is_read_from_its_credential_file_only() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(KEY_CREDENTIAL), "cdm_unit_key_value\n").unwrap();
    let with = |pairs: Vec<(&'static str, std::ffi::OsString)>| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
        }
    };
    let key = unit_credential_from(with(vec![(
        "CREDENTIALS_DIRECTORY",
        dir.path().as_os_str().to_owned(),
    )]))
    .unwrap()
    .unwrap();
    assert_eq!(key.expose_str(), "cdm_unit_key_value");
    // Never printed by a debug format (a journal line that names it).
    assert!(!format!("{key:?}").contains("cdm_unit_key_value"));
    // Without the unit's credential there is none: never the variable a
    // one-off `run` reads, which every process of the user can see.
    let none = unit_credential_from(with(vec![(
        "SUBROSA_DEV_API_KEY",
        std::ffi::OsString::from("cdm_from_the_environment"),
    )]));
    assert!(none.unwrap().is_none());
    // A credential folder without the file: none either.
    let empty = tempfile::tempdir().unwrap();
    assert!(unit_credential_from(with(vec![(
        "CREDENTIALS_DIRECTORY",
        empty.path().as_os_str().to_owned(),
    )]))
    .unwrap()
    .is_none());
}

/// The TCP sockets this process listens on, with their addresses.
pub(crate) fn listening_sockets() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", "-a", "-p", &std::process::id().to_string()])
            .args(["-iTCP", "-sTCP:LISTEN", "-F", "n"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix('n').map(str::to_string))
            .collect()
    }
    #[cfg(target_os = "linux")]
    {
        let mut inodes = std::collections::HashSet::new();
        for entry in std::fs::read_dir("/proc/self/fd").unwrap().flatten() {
            if let Ok(target) = std::fs::read_link(entry.path()) {
                let target = target.to_string_lossy().into_owned();
                if let Some(inode) = target
                    .strip_prefix("socket:[")
                    .and_then(|t| t.strip_suffix(']'))
                {
                    inodes.insert(inode.to_string());
                }
            }
        }
        let mut out = Vec::new();
        for table in ["/proc/self/net/tcp", "/proc/self/net/tcp6"] {
            for line in std::fs::read_to_string(table)
                .unwrap_or_default()
                .lines()
                .skip(1)
            {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() > 9 && fields[3] == "0A" && inodes.contains(fields[9]) {
                    out.push(fields[1].to_string());
                }
            }
        }
        out
    }
}

/// Whether a listening address is the loopback's.
pub(crate) fn loopback(address: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        address.starts_with("127.0.0.1:") || address.starts_with("[::1]:")
    }
    #[cfg(target_os = "linux")]
    {
        // /proc's hex: 0100007F is 127.0.0.1, the IPv6 loopback ends in 1.
        address.starts_with("0100007F:") || address.starts_with("00000000000000000000000001000000:")
    }
}

#[test]
fn a_runs_servers_listen_on_the_loopback_only() {
    // The servers a run of the service opens in this process: the code
    // service (plugins and tools) and a run's egress proxy.
    let _service = crate::code::service::ensure_started().expect("the code service starts");
    let _proxy = crate::code::egress_proxy::RunProxy::open(crate::code::egress_proxy::RunEgress {
        run_id: "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f99".into(),
        declared: Vec::new(),
        added: Vec::new(),
        pass_env: Vec::new(),
        secret_env: Vec::new(),
        ledger: Some(std::sync::Arc::new(
            crate::code::egress_proxy::MemoryLedger::default(),
        )),
    })
    .expect("the egress proxy opens");
    let listening = listening_sockets();
    assert!(!listening.is_empty(), "the servers listen");
    let open: Vec<&String> = listening.iter().filter(|a| !loopback(a)).collect();
    assert!(open.is_empty(), "listening beyond the loopback: {open:?}");
}
