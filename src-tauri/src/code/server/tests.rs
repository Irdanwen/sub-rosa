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

/// What a restart finds (lot C6.4, M2 of its audit): a run of the CLI the
/// database says is running while no run holds the lock is closed
/// `interrupted`, its mirror ended; while a run holds the lock, nothing
/// is touched.
#[tokio::test]
async fn a_restart_closes_the_runs_a_gone_process_left_running() {
    let data = tempfile::tempdir().unwrap();
    let pool = crate::code::runs::open_pool(data.path()).await.unwrap();
    let run = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f88";
    crate::code::runs::create(
        &pool,
        &crate::code::runs::NewRun {
            id: run,
            folder: "/w/demo",
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("m"),
            budget_usd: Some(1.0),
            source: crate::code::runs::Source::Cli,
        },
    )
    .await
    .unwrap();
    let status = |pool: sqlx_sqlite::SqlitePool| async move {
        use sqlx::row::Row as _;
        sqlx::query::query("SELECT status FROM code_runs WHERE id=?1")
            .bind(run)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<String, _>("status")
    };
    {
        // A live run holds the lock: its row is not the restart's to close.
        let _held = crate::code::cli::state::RunLock::acquire(data.path()).unwrap();
        close_stale_runs(&pool, data.path()).await;
        assert_eq!(status(pool.clone()).await, "running");
    }
    close_stale_runs(&pool, data.path()).await;
    assert_eq!(status(pool.clone()).await, "interrupted");
    let mirrors = crate::code::mirror::list(&pool).await.unwrap();
    assert_eq!(mirrors.len(), 1);
    assert_eq!(mirrors[0].status, "interrupted");
    assert_eq!(mirrors[0].phase, "ended");
}

/// A library of the app's, as the audit made one (lot C6.4, E2): bound to
/// an account as `app-mac`, synchronising, an approval open.
async fn app_library(dir: &Path) -> sqlx_sqlite::SqlitePool {
    let pool = crate::code::runs::open_pool(dir).await.unwrap();
    for sql in [
        "UPDATE account_sync_control SET server_url='https://accounts.example', account_id='account-one', device_id='app-mac', enabled=1 WHERE id=1",
        "INSERT INTO code_approvals(id,run_id,session_id,call_id,tool,rule_key,args_sha256,nonce,opened_at,expires_at,status) VALUES('rec-app','run_x','s','c','terminal','k','h','n','2026-11-18T10:00:00Z','2099-01-01T00:00:00Z','open')",
    ] {
        sqlx::query::query(sql).execute(&pool).await.unwrap();
    }
    pool
}

async fn app_untouched(pool: &sqlx_sqlite::SqlitePool, dir: &Path) {
    use sqlx::row::Row as _;
    let row = sqlx::query::query("SELECT device_id, enabled FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(
        row.get::<Option<String>, _>("device_id").as_deref(),
        Some("app-mac")
    );
    assert_eq!(row.get::<i64, _>("enabled"), 1);
    let status: String = sqlx::query::query("SELECT status FROM code_approvals WHERE id='rec-app'")
        .fetch_one(pool)
        .await
        .unwrap()
        .get("status");
    assert_eq!(status, "open", "the app's approval is never closed");
    assert!(!dir.join(secret_file::DIR_NAME).exists());
    assert!(!dir.join(MARK).exists());
}

#[tokio::test]
async fn the_service_never_touches_the_apps_folder() {
    // A library of the app's under any name: it holds files and no mark.
    let base = tempfile::tempdir().unwrap();
    let app = base.path().join("data-app-simulee");
    std::fs::create_dir_all(&app).unwrap();
    let pool = app_library(&app).await;
    for command in [
        Command::Serve {
            data_dir: Some(app.clone()),
            unsandboxed_runs: true,
        },
        Command::Account {
            data_dir: Some(app.clone()),
            action: AccountAction::Login("NUC".into()),
        },
        Command::Account {
            data_dir: Some(app.clone()),
            action: AccountAction::Logout,
        },
        Command::Approvals {
            data_dir: Some(app.clone()),
            action: ApprovalsAction::Keys,
        },
        Command::Jobs {
            data_dir: Some(app.clone()),
        },
        Command::Submit {
            data_dir: Some(app.clone()),
            run_args: vec!["--dir".into(), "/w".into(), "--prompt".into(), "x".into()],
        },
    ] {
        assert_eq!(dispatch(command.clone()).await, 2, "{command:?} refused");
        app_untouched(&pool, &app).await;
    }
    // A folder named after the app, even empty, even through a link, is
    // refused; the service's own names are taken.
    for name in [
        "xyz.carpediem.subrosa",
        "xyz.carpediem.subrosa-dev",
        "xyz.carpediem.subrosa.other",
        "xyz.carpediem.subrosa/inside",
    ] {
        let dir = base.path().join(name);
        assert!(service_dir(Some(&dir)).is_err(), "{name}");
        assert!(!dir.join(MARK).exists());
    }
    let real = base.path().join("xyz.carpediem.subrosa-dev");
    std::fs::create_dir_all(&real).unwrap();
    let link = base.path().join("innocent");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(
        service_dir(Some(&link)).is_err(),
        "a link to the app's folder"
    );
    let own = base.path().join(SERVICE_DIR_NAMES[0]);
    assert_eq!(service_dir(Some(&own)).unwrap(), own);
    assert!(own.join(MARK).is_file());
    // Marked, it is taken again once it holds the service's files.
    std::fs::write(own.join("notes.sqlite3"), b"").unwrap();
    assert_eq!(service_dir(Some(&own)).unwrap(), own);
    // The default is the service's own folder, never the app's.
    let default = default_service_dir().unwrap();
    assert!(SERVICE_DIR_NAMES.contains(&default.file_name().unwrap().to_str().unwrap()));
    assert_ne!(Some(default), crate::code::cli::default_data_dir());
}
