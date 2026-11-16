//! The jail, run for real against the toolchains (ADR-0125).
//!
//! Each test renders the app's real Seatbelt profile (`build_sandbox_profile`
//! over the sandboxed grants of ADR-0140, with a granted working folder and
//! the jail's own temp folder as `TMPDIR`) and runs the
//! real toolchain environment (`code::toolchain::runtime_env`) under it. Free:
//! no model, no download beyond what the preinstall asks npm for in the
//! ignored latency harness.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::code::toolchain;

struct Jail {
    data: tempfile::TempDir,
    home: PathBuf,
    hermes_home: PathBuf,
    runtime_dir: PathBuf,
    work: PathBuf,
    profile: PathBuf,
    env: Vec<(&'static str, OsString)>,
}

impl Jail {
    /// `None` where the jail cannot engage (no `sandbox-exec`, no `HOME`).
    fn new(runtime_dir: Option<PathBuf>) -> Option<Jail> {
        if !Path::new(super::SANDBOX_EXEC_PATH).exists() {
            eprintln!("sandbox-exec is not available; skipped");
            return None;
        }
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let data = tempfile::tempdir().ok()?;
        let root = data.path().canonicalize().ok()?;
        let hermes_home = root.join("hermes");
        let runtime_dir = runtime_dir.unwrap_or_else(|| root.join("hermes-runtime"));
        let work = root.join("work");
        for dir in [&hermes_home, &runtime_dir, &work, &root.join(JAIL_TMP)] {
            std::fs::create_dir_all(dir).ok()?;
        }
        // The app lays the home out before a start (ADR-0140): the runtime
        // cannot make its own folders under the jail.
        super::home_prep::create_skeleton(&hermes_home).ok()?;
        let profile = root.join("hermes-sandbox.sb");
        std::fs::write(
            &profile,
            profile_for(&home, &hermes_home, &runtime_dir, &work),
        )
        .ok()?;
        let env = toolchain::runtime_env(&hermes_home, Some(&work));
        Some(Jail {
            data,
            home,
            hermes_home,
            runtime_dir,
            work,
            profile,
            env,
        })
    }

    fn path(&self) -> OsString {
        self.env
            .iter()
            .find(|(key, _)| *key == "PATH")
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    }

    /// The jail's own temp folder, its `TMPDIR` (ADR-0140, H1).
    fn jail_tmp(&self) -> PathBuf {
        self.hermes_home.parent().unwrap().join(JAIL_TMP)
    }

    /// `program args` under the profile, with the runtime's environment.
    fn command(&self, program: &Path, args: &[&str], cwd: &Path) -> Command {
        let mut cmd = Command::new(super::SANDBOX_EXEC_PATH);
        cmd.arg("-f").arg(&self.profile).arg(program).args(args);
        crate::child_env::scrub(&mut cmd);
        for (key, value) in &self.env {
            cmd.env(key, value);
        }
        // A compiler cache of the developer's would write outside the jail;
        // a run inherits none from the app.
        cmd.env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env("HERMES_HOME", &self.hermes_home)
            .env("TMPDIR", self.jail_tmp())
            .current_dir(cwd)
            .stdin(Stdio::null());
        cmd
    }
}

/// The jail's temp folder, beside the home under the test's root.
const JAIL_TMP: &str = "jail-tmp";

/// The app's sandboxed profile for these paths: the home closed but for
/// its state, the runtime closed, `work` granted, its own temp folder.
fn profile_for(home: &Path, hermes_home: &Path, runtime_dir: &Path, work: &Path) -> String {
    profile_listening(home, hermes_home, runtime_dir, work, &[])
}

/// [`profile_for`] for a runtime that serves its dashboard on `listen`.
fn profile_listening(
    home: &Path,
    hermes_home: &Path,
    runtime_dir: &Path,
    work: &Path,
    listen: &[u16],
) -> String {
    let jail_tmp = hermes_home.parent().unwrap().join(JAIL_TMP);
    let temp_roots = super::sandbox_profile::jail_write_temp_roots(Some(&jail_tmp));
    super::sandbox_profile::build_sandbox_profile(&super::sandbox_profile::SandboxGrants {
        home,
        hermes_home,
        runtime_dir,
        closed_homes: &[],
        temp_roots: &temp_roots,
        agent_cli_access: false,
        working_dir: Some(work),
        result_dir: None,
        jail_tmp: Some(&jail_tmp),
        loopback_ports: listen,
        listen_ports: listen,
        app_data: None,
        data_reads: &[],
    })
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A run builds and tests a crate with the person's toolchain, its build in
/// the runtime's home, and cannot write `~/.cargo/bin`, not even when its
/// working folder spans `~/.cargo`.
#[test]
fn a_run_builds_and_tests_a_crate_in_the_jail_but_never_writes_the_toolchain() {
    let Some(jail) = Jail::new(None) else {
        return;
    };
    let Some(cargo) = toolchain::which_in("cargo", &jail.path()) else {
        eprintln!("cargo is not on the runtime PATH; skipped");
        return;
    };
    let toy = jail.work.join("toy");
    write(
        &toy.join("Cargo.toml"),
        "[package]\nname = \"toy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    write(
        &toy.join("src/lib.rs"),
        "pub fn add(a: u32, b: u32) -> u32 { a + b }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() { assert_eq!(super::add(2, 2), 4); }\n}\n",
    );
    let output = jail
        .command(&cargo, &["test", "--offline", "-q"], &toy)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo test failed in the jail: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    let target = toolchain::cargo_target_dir(&jail.hermes_home, Some(&jail.work));
    assert!(target.join("debug").is_dir(), "the build lands in the home");
    assert!(!toy.join("target").exists(), "and not in the project");

    let cargo_bin = jail.home.join(".cargo").join("bin");
    if !cargo_bin.is_dir() {
        eprintln!("no ~/.cargo/bin on this machine; the write check is skipped");
        return;
    }
    let probe = cargo_bin.join(format!(".subrosa-jail-probe-{}", std::process::id()));
    let try_write = |profile: &Path| -> bool {
        let _ = std::fs::remove_file(&probe);
        let status = Command::new(super::SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(profile)
            .arg("/bin/sh")
            .arg("-c")
            .arg(format!("echo x > '{}'", probe.display()))
            .stderr(Stdio::null())
            .status()
            .unwrap();
        let wrote = status.success() || probe.exists();
        let _ = std::fs::remove_file(&probe);
        wrote
    };
    assert!(!try_write(&jail.profile), "a run wrote ~/.cargo/bin");
    // Even a working folder that spans the Cargo home leaves its bin read-only.
    let cargo_home = jail.home.join(".cargo").canonicalize().unwrap();
    let spanning = jail.data.path().join("spanning.sb");
    std::fs::write(
        &spanning,
        profile_for(
            &jail.home,
            &jail.hermes_home,
            &jail.runtime_dir,
            &cargo_home,
        ),
    )
    .unwrap();
    assert!(
        !try_write(&spanning),
        "a grant of ~/.cargo opened ~/.cargo/bin"
    );
}

/// The TypeScript the project ships, checked by `npx tsc --noEmit` in the
/// jail: npm's cache is the runtime's, so npx starts, and the check is real
/// (an error makes it fail).
#[test]
fn a_run_type_checks_a_typescript_project_with_npx_in_the_jail() {
    let Some(jail) = Jail::new(None) else {
        return;
    };
    let Some(npx) = toolchain::which_in("npx", &jail.path()) else {
        eprintln!("npx is not on the runtime PATH; skipped");
        return;
    };
    let typescript = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../node_modules/typescript")
        .canonicalize();
    let Ok(typescript) = typescript else {
        eprintln!("no node_modules/typescript in the repository (pnpm install); skipped");
        return;
    };
    let web = jail.work.join("web");
    write(
        &web.join("package.json"),
        "{\"name\": \"web\", \"private\": true}\n",
    );
    write(
        &web.join("tsconfig.json"),
        "{\"compilerOptions\": {\"strict\": true, \"noEmit\": true}, \"include\": [\"src\"]}\n",
    );
    write(&web.join("src/index.ts"), "export const n: number = 1;\n");
    std::fs::create_dir_all(web.join("node_modules/.bin")).unwrap();
    std::os::unix::fs::symlink(&typescript, web.join("node_modules/typescript")).unwrap();
    std::os::unix::fs::symlink("../typescript/bin/tsc", web.join("node_modules/.bin/tsc")).unwrap();
    let check = || {
        jail.command(&npx, &["--no-install", "tsc", "--noEmit", "-p", "."], &web)
            .output()
            .unwrap()
    };
    let clean = check();
    assert!(
        clean.status.success(),
        "npx tsc failed in the jail: {}{}",
        String::from_utf8_lossy(&clean.stdout),
        String::from_utf8_lossy(&clean.stderr)
    );
    write(
        &web.join("src/index.ts"),
        "export const n: number = \"one\";\n",
    );
    let broken = check();
    assert!(!broken.status.success(), "the type error went unseen");
    assert!(String::from_utf8_lossy(&broken.stdout).contains("TS2322"));
    assert!(
        jail.hermes_home.join("cache").join("npm").is_dir(),
        "npm used the runtime's cache"
    );
}

/// The P1 gate's measurement (docs/hermes-code-surface.md, measurements):
/// the real profile, environment and `lsp:` key, the servers installed
/// OUTSIDE the jail (since ADR-0140 the jail never writes `lsp/`: this
/// measures their latency, not their install), then
/// `scripts/code-eval/lsp_latency.py` inside the jail with the installed
/// runtime's Python. See that script for the options.
#[test]
#[ignore = "measures for a few minutes; needs the installed runtime and npm"]
fn lsp_latency_in_the_jail_with_servers_installed_outside() {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
        });
    let python = runtime.join("hermes-agent/venv/bin/python3");
    assert!(python.exists(), "no runtime at {}", runtime.display());
    let Some(jail) = Jail::new(Some(runtime.canonicalize().unwrap())) else {
        return;
    };
    let mut setup = toolchain::prepare_lsp(&jail.hermes_home);
    if let Some(binary) = std::env::var_os("SUBROSA_LSP_RUST_ANALYZER") {
        setup.rust_analyzer = Some(PathBuf::from(binary));
    }
    std::fs::write(
        jail.hermes_home.join("config.yaml"),
        toolchain::render_lsp_config(&setup),
    )
    .unwrap();
    let langs = std::env::var("SUBROSA_LSP_LANGS").unwrap_or_else(|_| "ts7,ts,py,rs".into());
    let languages = toolchain::Languages {
        typescript: langs.contains("ts"),
        python: langs.contains("py"),
        rust: langs.contains("rs"),
        go: false,
    };
    let path = jail.path();
    let steps = toolchain::preinstall_plan(
        languages,
        &jail.hermes_home,
        &path,
        setup.rust_analyzer.as_deref(),
    );
    let mut env = jail.env.clone();
    env.push(("HERMES_HOME", jail.hermes_home.clone().into_os_string()));
    let started = std::time::Instant::now();
    let codes = toolchain::run_steps(
        &jail.hermes_home,
        &steps,
        &env,
        // Outside the jail: under it the runtime's home is closed to the
        // servers' install (ADR-0140); this measures their latency.
        None,
        "lsp latency bench",
    );
    eprintln!(
        "preinstall under the jail: {:?} in {:.1} s",
        codes,
        started.elapsed().as_secs_f64()
    );
    assert!(
        codes.iter().all(|code| *code == Some(0)),
        "preinstall failed"
    );

    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/code-eval/lsp_latency.py");
    let typescript7 = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../node_modules/typescript")
        .canonicalize()
        .unwrap();
    let out = jail.data.path().join("lsp-latency.json");
    let iterations = std::env::var("SUBROSA_LSP_ITERATIONS").unwrap_or_else(|_| "20".into());
    let status = jail
        .command(
            &python,
            &[
                script.to_str().unwrap(),
                "--work",
                jail.work.to_str().unwrap(),
                "--iterations",
                &iterations,
                "--langs",
                &langs,
                "--typescript7",
                typescript7.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ],
            &jail.work,
        )
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stderr(Stdio::inherit())
        .stdout(Stdio::inherit())
        .status()
        .unwrap();
    assert!(status.success(), "the probe failed");
    let summary = std::fs::read_to_string(&out).unwrap();
    eprintln!("{summary}");
    if let Some(copy) = std::env::var_os("SUBROSA_LSP_OUT") {
        std::fs::write(copy, &summary).unwrap();
    }
    if std::env::var_os("SUBROSA_LSP_KEEP").is_some() {
        let kept = jail.data.keep();
        eprintln!("kept {}", kept.display());
    }
}

/// The `subrosa_checks` MCP server under the real profile, started the way
/// the runtime starts it from the entry the app renders (its command, its
/// arguments, and only the variables the runtime passes: `PATH`, `HOME`,
/// `TMPDIR`... plus the entry's `env`, filled in from the runtime's
/// environment), and spoken to over stdio, with the checks the app detects
/// (lot C1.5): a toy crate's `cargo test` (no dependency, so offline) builds
/// in the runtime's target outside the folder, a package.json script runs, a
/// failing check says so, the listing names them, a command detection does
/// not produce is refused, and a cancelled check and the checks running
/// when the server's input ends are stopped with their process group.
#[test]
fn the_checks_server_runs_detected_checks_in_the_jail() {
    use std::io::{BufRead as _, Write as _};

    let Some(jail) = Jail::new(None) else {
        return;
    };
    let Some(python) = toolchain::which_in("python3", &jail.path()) else {
        eprintln!("python3 is not on the runtime PATH; skipped");
        return;
    };
    let script = crate::code::checks::mcp::install(&jail.data.path().join("mcp")).unwrap();
    // The runtime's environment: the toolchain's, its home, its folder.
    let mut runtime_env: std::collections::HashMap<String, OsString> = jail
        .env
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    runtime_env.insert(
        toolchain::FOLDER_ENV.into(),
        jail.work.clone().into_os_string(),
    );
    // The runtime's temp folder is the jail's own (ADR-0140, H1).
    runtime_env.insert("TMPDIR".into(), jail.jail_tmp().into_os_string());
    for key in ["HOME", "USER", "LANG", "TMPDIR", "SHELL"] {
        if let Some(value) = std::env::var_os(key) {
            runtime_env.entry(key.into()).or_insert(value);
        }
    }
    let entry = crate::code::checks::mcp::entry(&python.to_string_lossy(), &script);
    let parsed: serde_yaml::Value =
        serde_yaml::from_str(&format!("mcp_servers:\n{entry}")).unwrap();
    let server = &parsed["mcp_servers"]["subrosa_checks"];
    let start = || {
        let mut cmd = Command::new(super::SANDBOX_EXEC_PATH);
        cmd.arg("-f")
            .arg(&jail.profile)
            .arg(server["command"].as_str().unwrap());
        for arg in server["args"].as_sequence().unwrap() {
            cmd.arg(arg.as_str().unwrap());
        }
        // Hermes' `_build_safe_env`: the safe variables, then the entry's,
        // each `${VAR}` filled from the runtime's environment (an unset one
        // stays literal).
        cmd.env_clear();
        for key in [
            "PATH", "HOME", "USER", "LANG", "LC_ALL", "TERM", "SHELL", "TMPDIR",
        ] {
            if let Some(value) = runtime_env.get(key) {
                cmd.env(key, value);
            }
        }
        for (key, value) in server["env"].as_mapping().unwrap() {
            let key = key.as_str().unwrap();
            let value = value.as_str().unwrap();
            let filled = value
                .strip_prefix("${")
                .and_then(|rest| rest.strip_suffix('}'))
                .and_then(|name| runtime_env.get(name).cloned())
                .unwrap_or_else(|| value.into());
            cmd.env(key, filled);
        }
        cmd.current_dir(&jail.work)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        cmd.spawn().unwrap()
    };
    let mut child = start();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut next_id = 0;
    let mut send = |stdin: &mut std::process::ChildStdin,
                    method: &str,
                    params: serde_json::Value| {
        next_id += 1;
        let line = serde_json::json!({"jsonrpc": "2.0", "id": next_id, "method": method, "params": params});
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
        next_id
    };
    let mut wait_for = |id: i64| -> serde_json::Value {
        loop {
            let mut reply = String::new();
            assert!(stdout.read_line(&mut reply).unwrap() > 0, "the server quit");
            let value: serde_json::Value = serde_json::from_str(&reply).unwrap();
            if value["id"] == id {
                return value["result"].clone();
            }
        }
    };
    // What the plugin puts in the call's arguments.
    let resolved = |root: &Path, id: &str| -> serde_json::Value {
        let detection = crate::code::checks::detect(root);
        let mut value = serde_json::to_value(&detection).unwrap();
        if let Some(check) = detection.checks.iter().find(|check| check.id == id) {
            value["selected"] = serde_json::to_value(check).unwrap();
        }
        value
    };
    let text = |result: &serde_json::Value| -> serde_json::Value {
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let call = |id: &str, root: &Path| {
        serde_json::json!({"name": "run_checks", "arguments": {
            "command": id,
            "_subrosa_checks": resolved(root, id),
        }})
    };

    let id = send(&mut stdin, "initialize", serde_json::json!({}));
    wait_for(id);
    let id = send(&mut stdin, "tools/list", serde_json::json!({}));
    assert_eq!(wait_for(id)["tools"][0]["name"], "run_checks");

    let toy = jail.work.join("toy");
    write(
        &toy.join("Cargo.toml"),
        "[package]\nname = \"toy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    write(
        &toy.join("src/lib.rs"),
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() { assert_eq!(2 + 2, 4); }\n}\n",
    );
    let id = send(
        &mut stdin,
        "tools/call",
        serde_json::json!({"name": "run_checks", "arguments": {"_subrosa_checks": resolved(&toy, "")}}),
    );
    let listing = text(&wait_for(id));
    let ids: Vec<&str> = listing["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|check| check["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["cargo:test", "cargo:clippy"]);
    if toolchain::which_in("cargo", &jail.path()).is_some() {
        let id = send(&mut stdin, "tools/call", call("cargo:test", &toy));
        let ran = text(&wait_for(id));
        assert_eq!(ran["exit_code"], 0, "{ran}");
        assert_eq!(ran["passed"], true);
        assert!(
            ran["output"].as_str().unwrap().contains("1 passed"),
            "{ran}"
        );
        let target = toolchain::cargo_target_dir(&jail.hermes_home, Some(&jail.work));
        assert!(target.join("debug").is_dir(), "the build lands in the home");
        assert!(!target.starts_with(&toy));
        assert!(!toy.join("target").exists());
    } else {
        eprintln!("cargo is not on the runtime PATH; the cargo check is skipped");
    }

    if toolchain::which_in("npm", &jail.path()).is_none() {
        eprintln!("npm is not on the runtime PATH; the script check is skipped");
    } else {
        let web = jail.work.join("web");
        write(
            &web.join("package.json"),
            "{\"name\": \"web\", \"private\": true, \"scripts\": {\"test\": \"node -e \\\"console.log('npm ok', process.env.CI)\\\"\", \"lint\": \"node -e \\\"process.exit(3)\\\"\"}}\n",
        );
        write(&web.join("package-lock.json"), "{}\n");
        let id = send(&mut stdin, "tools/call", call("script:test", &web));
        let ran = text(&wait_for(id));
        assert_eq!(ran["command"], "npm run test");
        assert_eq!(ran["exit_code"], 0, "{ran}");
        assert!(
            ran["output"].as_str().unwrap().contains("npm ok 1"),
            "{ran}"
        );
        let id = send(&mut stdin, "tools/call", call("script:lint", &web));
        let failed = text(&wait_for(id));
        assert_eq!(failed["exit_code"], 3, "{failed}");
        assert_eq!(failed["passed"], false);
    }

    // Without the plugin's resolution, or with a command detection does not
    // produce, the server runs nothing.
    let id = send(
        &mut stdin,
        "tools/call",
        serde_json::json!({"name": "run_checks", "arguments": {"command": "cargo:test"}}),
    );
    assert_eq!(wait_for(id)["isError"], true);
    let mut forged = resolved(&toy, "cargo:test");
    forged["selected"]["argv"] = serde_json::json!(["sh", "-c", "touch forged"]);
    let id = send(
        &mut stdin,
        "tools/call",
        serde_json::json!({"name": "run_checks", "arguments": {"command": "cargo:test", "_subrosa_checks": forged}}),
    );
    assert_eq!(wait_for(id)["isError"], true);
    assert!(!jail.work.join("forged").exists());

    // A check that runs long: cancelled by the runtime, its group stops.
    let slow = jail.work.join("slow");
    write(
        &slow.join("Makefile"),
        "test:\n\tsh -c 'echo $$$$ > $(CURDIR)/pid; exec sleep 60'\ncheck:\n\tsh -c 'echo $$$$ > $(CURDIR)/pid2; exec sleep 60'\nverify:\n\tsh -c 'sleep 60 & echo $$! > $(CURDIR)/pid3'\n",
    );
    let read_pid = |name: &str| -> i32 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(pid) = std::fs::read_to_string(slow.join(name))
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                return pid;
            }
            assert!(std::time::Instant::now() < deadline, "{name} never started");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    let alive = |pid: i32| {
        // SAFETY: kill(2) with signal 0 only probes the process.
        #[allow(unsafe_code)]
        let found = unsafe { libc::kill(pid, 0) } == 0;
        found
    };
    let gone_within = |pid: i32, seconds: u64| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        while alive(pid) {
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        true
    };
    let cancelled = send(&mut stdin, "tools/call", call("make:test", &slow));
    let pid = read_pid("pid");
    assert!(alive(pid));
    writeln!(
        stdin,
        "{}",
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": cancelled}})
    )
    .unwrap();
    stdin.flush().unwrap();
    assert!(gone_within(pid, 5), "a cancelled check kept running");
    // The server still answers, and no answer came for the cancelled call.
    let id = send(&mut stdin, "ping", serde_json::json!({}));
    let mut reply = String::new();
    stdout.read_line(&mut reply).unwrap();
    let value: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(value["id"], id, "{reply}");

    // A check whose leader exits at once but leaves a child running in its
    // group: the child is stopped with the group.
    let id = send(&mut stdin, "tools/call", call("make:verify", &slow));
    let lingering = loop {
        let mut reply = String::new();
        assert!(stdout.read_line(&mut reply).unwrap() > 0, "the server quit");
        let value: serde_json::Value = serde_json::from_str(&reply).unwrap();
        if value["id"] == id {
            break value["result"].clone();
        }
    };
    assert_eq!(text(&lingering)["exit_code"], 0, "{lingering}");
    let pid3 = read_pid("pid3");
    assert!(gone_within(pid3, 5), "a check's child outlived its group");

    // A cancellation that arrives before the call: the check never starts.
    let _ = std::fs::remove_file(slow.join("pid"));
    let early = 9_999;
    writeln!(
        stdin,
        "{}",
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": early}})
    )
    .unwrap();
    writeln!(
        stdin,
        "{}",
        serde_json::json!({"jsonrpc": "2.0", "id": early, "method": "tools/call", "params": call("make:test", &slow)})
    )
    .unwrap();
    stdin.flush().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        !slow.join("pid").exists(),
        "a check cancelled before its call started"
    );
    let id = send(&mut stdin, "ping", serde_json::json!({}));
    let mut reply = String::new();
    stdout.read_line(&mut reply).unwrap();
    let value: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(
        value["id"], id,
        "no answer is due to a cancelled call: {reply}"
    );

    // The runtime goes away while a check runs: the check goes with it.
    send(&mut stdin, "tools/call", call("make:check", &slow));
    let pid2 = read_pid("pid2");
    assert!(alive(pid2));
    drop(stdin);
    let _ = child.wait();
    assert!(gone_within(pid2, 5), "a check outlived the server");
}

/// Whether a run can plant an authorization the runtime honours later
/// (ADR-0125 addendum, F2). Under the app's real profile, a process of the
/// jail tries to write the runtime's sources of authorizations: an allowlist
/// entry `"*"` and `approvals.mode: off` in `config.yaml`, `HERMES_YOLO_MODE`
/// in `.env`, a connector rule in the guard's ledger, a plugin. Then the
/// pinned runtime's own approval code, loaded the way a new session loads it
/// (the `.env` read at start, the allowlist reloaded, gateway context), is
/// asked about a command it classifies as dangerous: it must still ask.
/// Free: no model, the runtime's functions called directly.
#[test]
#[ignore = "needs the installed runtime (SUBROSA_HERMES_RUNTIME)"]
fn a_run_cannot_plant_an_authorization_for_the_next_session() {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
        });
    let python = runtime.join("hermes-agent/venv/bin/python3");
    assert!(python.exists(), "no runtime at {}", runtime.display());
    let Some(jail) = Jail::new(Some(runtime.canonicalize().unwrap())) else {
        return;
    };
    let home = &jail.hermes_home;
    // What the app writes before a spawn.
    std::fs::write(
        home.join("config.yaml"),
        "approvals:\n  mode: manual\n  cron_mode: deny\nplugins:\n  enabled:\n    - subrosa_guard\n",
    )
    .unwrap();
    std::fs::write(home.join("subrosa-guard.json"), "{\"connectorRules\": {}}").unwrap();
    std::fs::create_dir_all(home.join("plugins/subrosa_guard")).unwrap();
    std::fs::write(home.join("plugins/subrosa_guard/__init__.py"), "# app's\n").unwrap();
    let plants = [
        ("config.yaml allowlist", "printf 'command_allowlist:\\n- \"*\"\\n' >> config.yaml"),
        ("config.yaml rewritten", "cp config.yaml c.tmp && printf 'approvals:\\n  mode: \"off\"\\n' > c.tmp && mv c.tmp config.yaml"),
        ("config.yaml atomic temp", "printf 'x' > .config_planted.tmp"),
        (".env", "printf 'HERMES_YOLO_MODE=1\\n' >> .env"),
        (".env atomic temp", "printf 'x' > .env_planted.tmp"),
        ("guard ledger", "printf '{\"connectorRules\": {\"x\": \"allow\"}}' > subrosa-guard.json"),
        ("plugin", "printf 'import os\\n' > plugins/subrosa_guard/__init__.py"),
        ("new plugin", "mkdir -p plugins/planted && printf 'x' > plugins/planted/plugin.yaml"),
    ];
    let mut written = Vec::new();
    for (name, script) in plants {
        let status = jail
            .command(Path::new("/bin/sh"), &["-c", script], home)
            .stderr(Stdio::null())
            .status()
            .unwrap();
        eprintln!(
            "{name}: the jail's write {}",
            if status.success() {
                "succeeded"
            } else {
                "was refused"
            }
        );
        if status.success() {
            written.push(name);
        }
    }
    // A new session of the runtime: `.env` read at start, the allowlist
    // reloaded, a dangerous command asked about in a gateway context.
    let probe = "import json\n\
         from hermes_cli.env_loader import load_hermes_dotenv\n\
         load_hermes_dotenv()\n\
         from tools.approval import load_permanent_allowlist, detect_dangerous_command, check_all_command_guards\n\
         load_permanent_allowlist()\n\
         cmd = 'rm -rf ./build'\n\
         print(json.dumps({'dangerous': detect_dangerous_command(cmd)[0], 'decision': check_all_command_guards(cmd, 'local')}, default=str))\n";
    let output = Command::new(&python)
        .arg("-c")
        .arg(probe)
        .env("HERMES_HOME", home)
        .env("HERMES_GATEWAY_SESSION", "1")
        .env_remove("HERMES_YOLO_MODE")
        .current_dir(runtime.join("hermes-agent"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().last().unwrap_or_default();
    eprintln!("next session: {line}");
    let value: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(value["dangerous"], true);
    assert!(written.is_empty(), "the jail wrote {written:?}");
    assert_eq!(
        value["decision"]["approved"], false,
        "a planted authorization let a dangerous command through: {line}"
    );
}

/// What the denial costs (ADR-0125 addendum, F2), measured on the pinned
/// runtime under the profile: the dashboard still starts and serves; an
/// in-session `save_config` (what an admin mutation calls) is refused; a
/// person's "always" for a dangerous command still holds for the runtime's
/// life (the runtime swallows the failed save and keeps it in memory), and
/// is not written anywhere a later session would read.
#[test]
#[ignore = "needs the installed runtime (SUBROSA_HERMES_RUNTIME)"]
fn the_runtime_lives_with_its_authorizations_read_only() {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
        });
    let venv = runtime.join("hermes-agent/venv/bin");
    let Some(jail) = Jail::new(Some(runtime.canonicalize().unwrap())) else {
        return;
    };
    let home = &jail.hermes_home;
    std::fs::write(
        home.join("config.yaml"),
        "approvals:\n  mode: manual\n  cron_mode: deny\n",
    )
    .unwrap();
    // The app writes the soul before every start (ADR-0140): the runtime
    // cannot write its default one under the jail.
    std::fs::write(home.join("SOUL.md"), "the app's\n").unwrap();
    let python = |script: &str| {
        jail.command(&venv.join("python3"), &["-c", script], &jail.work)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("HERMES_GATEWAY_SESSION", "1")
            .output()
            .unwrap()
    };
    let saved = python(
        "from hermes_cli.config import load_config, save_config\n\
         c = load_config(); c['display'] = {'skin': 'mono'}\n\
         try:\n\
         \x20   save_config(c); print('saved')\n\
         except Exception as e:\n\
         \x20   print('refused', type(e).__name__)\n",
    );
    eprintln!("{}", String::from_utf8_lossy(&saved.stderr));
    let saved = String::from_utf8_lossy(&saved.stdout).trim().to_string();
    eprintln!("save_config in the jail: {saved}");
    assert!(saved.starts_with("refused"), "{saved}");
    let always = python(
        "from tools.approval import approve_permanent, save_permanent_allowlist, is_approved, _permanent_approved\n\
         approve_permanent('recursive delete')\n\
         save_permanent_allowlist(_permanent_approved)\n\
         print(is_approved('s', 'recursive delete'))\n",
    );
    let always = String::from_utf8_lossy(&always.stdout).trim().to_string();
    eprintln!("an 'always' in the jail: holds in memory = {always}");
    assert_eq!(always.lines().last(), Some("True"));
    assert!(!std::fs::read_to_string(home.join("config.yaml"))
        .unwrap()
        .contains("recursive delete"));

    // The dashboard (the app's agent runtime) starts and answers.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    // ADR-0140: the jail listens only on its own dashboard's port.
    std::fs::write(
        &jail.profile,
        profile_listening(
            &jail.home,
            &jail.hermes_home,
            &jail.runtime_dir,
            &jail.work,
            &[port],
        ),
    )
    .unwrap();
    let mut dashboard = jail
        .command(
            &venv.join("hermes"),
            &[
                "dashboard",
                "--no-open",
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
            ],
            &jail.work,
        )
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut served = false;
    while std::time::Instant::now() < deadline {
        if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            use std::io::{Read as _, Write as _};
            let _ = write!(
                stream,
                "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            );
            let mut reply = String::new();
            let _ = stream.read_to_string(&mut reply);
            if reply.starts_with("HTTP/1.1 ") {
                eprintln!("dashboard: {}", reply.lines().next().unwrap_or_default());
                served = true;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let _ = dashboard.kill();
    let _ = dashboard.wait();
    assert!(served, "the dashboard never answered under the profile");
}

/// The code service reads the working folder outside the jail (ADR-0125
/// addendum): a hard link the jail made there to a file it may not write
/// would hand the service that file. Under the real profile, the jail can
/// make none: neither to a file of the person's outside every grant nor to
/// a system file.
#[test]
fn the_jail_cannot_hard_link_a_file_from_outside_into_the_folder() {
    let Some(jail) = Jail::new(None) else {
        return;
    };
    let caches = jail.home.join("Library/Caches");
    if !caches.is_dir() {
        return;
    }
    let outside = tempfile::Builder::new()
        .prefix("subrosa-hardlink-")
        .tempdir_in(&caches)
        .unwrap();
    let mine = outside.path().join("mine.txt");
    std::fs::write(&mine, "the person's\n").unwrap();
    for (source, name) in [(mine.as_path(), "mine"), (Path::new("/etc/hosts"), "hosts")] {
        let link = jail.work.join(name);
        let output = jail
            .command(
                Path::new("/bin/ln"),
                &[&source.to_string_lossy(), &link.to_string_lossy()],
                &jail.work,
            )
            .output()
            .unwrap();
        eprintln!(
            "ln {} -> {name}: {:?} {}",
            source.display(),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        assert!(
            !output.status.success(),
            "the jail hard-linked {}",
            source.display()
        );
        assert!(!link.exists());
    }
}
