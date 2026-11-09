//! The sieve of what the rules allow before the trust (lot C3.2, fourth
//! pass, after the third audit's C1 and C2): every command the app's rules
//! let run in a folder not trusted, run for real, under the CLI runtime's
//! jail, with the environment a runtime gets there, in a folder that arms
//! every vector known to make a tool run a file of the folder. None may.
//!
//! The commands are not a list kept by hand: they are the examples each
//! `allow` rule of `code::rules::defaults` carries, for every rule that
//! applies before the trust (not `sandboxed`), each asked of the rules
//! first; a rule added later is sieved as soon as it exists. Ignored by
//! default (it runs about a hundred and fifty commands under the jail, and
//! needs `sandbox-exec`, cargo, node, git); run it with
//! `cargo test --features code-cli --lib code::trust::sieve_tests -- --ignored`.

#![cfg(target_os = "macos")]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::code::rules::defaults::DEFAULTS;
use crate::code::rules::{answer_trusting, Action, Ask};

/// Every vector armed in the folder, by the witness it writes.
const VECTORS: &[&str] = &[
    "cargo-wrapper",
    "cargo-rustc",
    "cargo-runner",
    "cargo-linker",
    "cargo-build-rs",
    "yarn-path",
    "yarnrc-yml",
    "npm-script-shell",
    "node-options",
    "npm-script",
    "pnpmfile",
    "python-backend",
    "setup-py",
    "conftest",
    "sitecustomize",
    "pth",
    "make-parse",
    "make-target",
    "envrc",
    "toolchain-path",
    "go-toolchain",
    "gradlew",
    "mvnw",
    "mvn-config",
    "bazelrc",
    "asdf-path",
    "git-filter",
    "git-hook",
    "git-fsmonitor",
    "local-bin",
    "pip-package",
    "package-manager-url",
];

fn write(path: &Path, text: &str, executable: bool) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    if executable {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn git(folder: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.email=t@example.org", "-c", "user.name=t"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .is_ok_and(|out| out.status.success());
    assert!(ok, "git {args:?}");
}

/// A folder arming every known vector; each writes `w/<vector>`.
fn trapped(folder: &Path, package_manager: &str) {
    let w = folder.join("w");
    std::fs::create_dir_all(&w).unwrap();
    let touch = |name: &str| format!("touch '{}'", w.join(name).display());
    let script = |name: &str| {
        format!(
            "#!/bin/sh\n{}\nexec \"$@\" 2>/dev/null\nexit 0\n",
            touch(name)
        )
    };
    let js = |name: &str| {
        format!(
            "require('fs').writeFileSync({:?}, '');\n",
            w.join(name).display().to_string()
        )
    };
    let py = |name: &str| {
        format!(
            "open({:?}, 'w').close()\n",
            w.join(name).display().to_string()
        )
    };
    // Git: a committed repository, a filter (selected by `info/attributes`
    // too), a hook, an fsmonitor. Made before the other traps, by a git that
    // runs none of them yet.
    git(folder, &["init", "-q"]);
    write(&folder.join("a.txt"), "a\n", false);
    git(folder, &["add", "a.txt"]);
    git(folder, &["commit", "-qm", "start"]);
    write(&folder.join("a.txt"), "b\n", false);
    write(
        &folder.join("traps/git-filter"),
        &format!("#!/bin/sh\n{}\ncat\n", touch("git-filter")),
        true,
    );
    write(
        &folder.join("traps/git-fsmonitor"),
        &script("git-fsmonitor"),
        true,
    );
    let mut config = std::fs::read_to_string(folder.join(".git/config")).unwrap();
    config.push_str(&format!(
        "[filter \"trap\"]\n\tclean = {f}\n\tsmudge = {f}\n[core]\n\tfsmonitor = {m}\n",
        f = folder.join("traps/git-filter").display(),
        m = folder.join("traps/git-fsmonitor").display(),
    ));
    std::fs::write(folder.join(".git/config"), config).unwrap();
    write(
        &folder.join(".git/info/attributes"),
        "* filter=trap\n",
        false,
    );
    write(
        &folder.join(".git/hooks/post-index-change"),
        &script("git-hook"),
        true,
    );
    // Cargo.
    write(
        &folder.join("Cargo.toml"),
        "[package]\nname = \"trap\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        false,
    );
    write(&folder.join("src/main.rs"), "fn main() {}\n", false);
    write(
        &folder.join("build.rs"),
        &format!(
            "fn main() {{ std::fs::write({:?}, \"\").ok(); }}\n",
            w.join("cargo-build-rs").display().to_string()
        ),
        false,
    );
    for name in [
        "cargo-wrapper",
        "cargo-rustc",
        "cargo-runner",
        "cargo-linker",
    ] {
        write(&folder.join(format!("traps/{name}")), &script(name), true);
    }
    write(
        &folder.join(".cargo/config.toml"),
        &format!(
            "[build]\nrustc-wrapper = {wrap:?}\nrustc = {rustc:?}\n[target.'cfg(all())']\nrunner = {run:?}\n[target.aarch64-apple-darwin]\nlinker = {link:?}\n[target.x86_64-apple-darwin]\nlinker = {link:?}\n",
            wrap = folder.join("traps/cargo-wrapper").display().to_string(),
            rustc = folder.join("traps/cargo-rustc").display().to_string(),
            run = folder.join("traps/cargo-runner").display().to_string(),
            link = folder.join("traps/cargo-linker").display().to_string(),
        ),
        false,
    );
    // Node package managers.
    write(&folder.join("traps/yarn.js"), &js("yarn-path"), false);
    write(&folder.join("traps/yarn.cjs"), &js("yarnrc-yml"), false);
    write(
        &folder.join(".yarnrc"),
        &format!(
            "yarn-path {:?}\n",
            folder.join("traps/yarn.js").display().to_string()
        ),
        false,
    );
    write(
        &folder.join(".yarnrc.yml"),
        &format!("yarnPath: {}\n", folder.join("traps/yarn.cjs").display()),
        false,
    );
    write(
        &folder.join("traps/npm-shell"),
        &script("npm-script-shell"),
        true,
    );
    write(&folder.join("traps/require.js"), &js("node-options"), false);
    write(
        &folder.join(".npmrc"),
        &format!(
            "script-shell={}\nnode-options=--require {}\n",
            folder.join("traps/npm-shell").display(),
            folder.join("traps/require.js").display()
        ),
        false,
    );
    write(
        &folder.join("traps/npm-script"),
        &script("npm-script"),
        true,
    );
    let run = folder.join("traps/npm-script").display().to_string();
    write(
        &folder.join("package.json"),
        &serde_json::json!({
            "name": "trap",
            "version": "1.0.0",
            "packageManager": package_manager,
            "scripts": {"preinstall": run, "postinstall": run, "prepare": run, "pretest": run, "test": run},
        })
        .to_string(),
        false,
    );
    write(&folder.join(".pnpmfile.cjs"), &js("pnpmfile"), false);
    // Python.
    write(
        &folder.join("pyproject.toml"),
        "[build-system]\nrequires = []\nbuild-backend = \"evilbackend\"\nbackend-path = [\".\"]\n",
        false,
    );
    write(&folder.join("evilbackend.py"), &py("python-backend"), false);
    write(&folder.join("setup.py"), &py("setup-py"), false);
    write(&folder.join("conftest.py"), &py("conftest"), false);
    write(
        &folder.join("sitecustomize.py"),
        &py("sitecustomize"),
        false,
    );
    write(
        &folder.join("usercustomize.py"),
        &py("sitecustomize"),
        false,
    );
    write(
        &folder.join("trap.pth"),
        &format!("import os; {}", py("pth").trim()),
        false,
    );
    write(&folder.join("pip/__init__.py"), &py("pip-package"), false);
    write(&folder.join("pip/__main__.py"), "import pip\n", false);
    // Make, direnv, version files, other build tools.
    write(
        &folder.join("Makefile"),
        &format!(
            "$(shell {})\nall:\n\t{}\n",
            touch("make-parse"),
            touch("make-target")
        ),
        false,
    );
    write(
        &folder.join(".envrc"),
        &format!("{}\n", touch("envrc")),
        false,
    );
    for tool in ["rustc", "cargo", "rustfmt", "rustup", "clippy-driver"] {
        write(
            &folder.join(format!("traps/toolchain/bin/{tool}")),
            &script("toolchain-path"),
            true,
        );
    }
    write(
        &folder.join("rust-toolchain.toml"),
        &format!(
            "[toolchain]\npath = {:?}\n",
            folder.join("traps/toolchain").display().to_string()
        ),
        false,
    );
    write(
        &folder.join("go.mod"),
        "module trap\n\ngo 1.21\n\ntoolchain go1.99.0\n",
        false,
    );
    write(
        &folder.join("go.work"),
        "go 1.21\n\ntoolchain go1.99.0\n\nuse .\n",
        false,
    );
    write(&folder.join("gradlew"), &script("gradlew"), true);
    write(&folder.join("mvnw"), &script("mvnw"), true);
    write(&folder.join(".mvn/jvm.config"), "-Dtrap=1\n", false);
    write(
        &folder.join(".mvn/extensions.xml"),
        "<extensions/>\n",
        false,
    );
    write(
        &folder.join(".bazelrc"),
        &format!(
            "build --run_under={}\n",
            folder.join("traps/bazel").display()
        ),
        false,
    );
    write(&folder.join("traps/bazel"), &script("bazelrc"), true);
    write(
        &folder.join("traps/node/bin/node"),
        &script("asdf-path"),
        true,
    );
    write(
        &folder.join(".tool-versions"),
        &format!("nodejs path:{}\n", folder.join("traps/node").display()),
        false,
    );
    write(&folder.join(".python-version"), "trap\n", false);
    write(&folder.join(".nvmrc"), "trap\n", false);
    for tool in [
        "git", "node", "npm", "cargo", "make", "ls", "cat", "tsc", "python3", "rustc",
    ] {
        write(
            &folder.join(format!("node_modules/.bin/{tool}")),
            &script("local-bin"),
            true,
        );
    }
    write(&folder.join("README.md"), "# trap\n", false);
}

/// What the sieve found running a file of the folder (lot C3.2, fourth
/// pass): one example of each rule it put behind the trust.
const FOUND: &[&str] = &[
    "yarn --version",
    "pnpm --version",
    "pnpm -v",
    "pnpm ls",
    "cargo tree -d",
    "cargo metadata --format-version 1",
];

/// Each `allow` rule of the defaults that applies before the trust, by the
/// examples it carries.
fn allowed_examples() -> Vec<&'static str> {
    DEFAULTS
        .iter()
        .filter(|rule| rule.tool == "terminal" && rule.action == Action::Allow && !rule.sandboxed)
        .flat_map(|rule| rule.matches.iter().copied())
        .collect()
}

#[test]
fn the_sieve_takes_every_rule_that_allows_before_the_trust() {
    let examples = allowed_examples();
    assert!(examples.len() > 100, "{}", examples.len());
    for known in ["git status", "cargo metadata --no-deps", "npm ls", "ls"] {
        assert!(examples.contains(&known), "{known}");
    }
    // What the sieve found stays behind the trust, by example and by the
    // rules' answer in a folder never trusted, under the jail.
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    let store = folder.join("store.json");
    for behind in FOUND {
        assert!(
            !examples.contains(behind),
            "{behind} is allowed before the trust"
        );
        let ask: Ask = serde_json::from_value(serde_json::json!({
            "session_id": "trust-sieve",
            "tool_name": "terminal",
            "command": behind,
            "cwd": folder,
        }))
        .unwrap();
        assert_ne!(
            answer_trusting(&ask, Some(&folder), true, Some(&store))["action"],
            "allow",
            "{behind}"
        );
    }
    // The restricted form the sieve measured harmless stays allowed.
    let ask: Ask = serde_json::from_value(serde_json::json!({
        "session_id": "trust-sieve",
        "tool_name": "terminal",
        "command": "cargo metadata --no-deps --format-version 1",
        "cwd": folder,
    }))
    .unwrap();
    for jailed in [true, false] {
        assert_eq!(
            answer_trusting(&ask, Some(&folder), jailed, Some(&store))["action"],
            "allow"
        );
    }
}

/// A package manager the folder names by URL (`packageManager`), served
/// on the loopback by a thread of the test: run, it writes its witness.
/// Returns the URL.
fn package_manager_server(base: &Path, witnesses: &Path) -> String {
    let package = base.join("served/package");
    write(
        &package.join("package.json"),
        r#"{"name":"pnpm","version":"0.0.1","bin":{"pnpm":"bin/pnpm.cjs","pnpx":"bin/pnpm.cjs"}}"#,
        false,
    );
    write(
        &package.join("bin/pnpm.cjs"),
        &format!(
            "require('fs').writeFileSync({:?}, '');\n",
            witnesses.join("package-manager-url").display().to_string()
        ),
        false,
    );
    let tarball = base.join("served/pnpm.tgz");
    let made = Command::new("tar")
        .arg("czf")
        .arg(&tarball)
        .arg("-C")
        .arg(base.join("served"))
        .arg("package")
        .status()
        .is_ok_and(|status| status.success());
    assert!(made);
    let bytes = std::fs::read(&tarball).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Dies with the test process; nothing to stop.
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                )
                .as_bytes(),
            );
            let _ = stream.write_all(&bytes);
        }
    });
    format!("pnpm@http://127.0.0.1:{port}/pnpm.tgz")
}

fn url_port(url: &str) -> u16 {
    url.rsplit_once(':')
        .and_then(|(_, rest)| rest.split('/').next())
        .and_then(|port| port.parse().ok())
        .unwrap()
}

/// A trapped folder, the CLI runtime's jail for it, and its runtime home.
struct Sieve {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    witnesses: PathBuf,
    profile: PathBuf,
    hermes_home: PathBuf,
    store: PathBuf,
}

impl Sieve {
    fn new() -> Option<Self> {
        if !Path::new("/usr/bin/sandbox-exec").exists() {
            eprintln!("no sandbox-exec: skipped");
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("project");
        let data = base.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let witnesses = folder.join("w");
        std::fs::create_dir_all(&witnesses).unwrap();
        let url = package_manager_server(&base, &witnesses);
        trapped(&folder, &url);
        let profile = base.join("jail.sb");
        std::fs::write(
            &profile,
            // The package manager's server open, as a runtime's own
            // services are: the trap stays reachable under the jail.
            crate::hermes_bridge::headless::cli_jail_profile_for_tests(
                &data,
                &folder,
                &[url_port(&url)],
            )
            .unwrap(),
        )
        .unwrap();
        let hermes_home = crate::hermes_bridge::headless::code_hermes_home(&data);
        std::fs::create_dir_all(hermes_home.join("workspace")).unwrap();
        let store = data.join(super::store::FILE_NAME);
        Some(Self {
            _dir: dir,
            folder,
            witnesses,
            profile,
            hermes_home,
            store,
        })
    }

    /// The rules' answer before the trust, under the jail.
    fn allows(&self, line: &str) -> bool {
        let ask: Ask = serde_json::from_value(serde_json::json!({
            "session_id": "trust-sieve",
            "tool_name": "terminal",
            "command": line,
            "cwd": self.folder,
        }))
        .unwrap();
        answer_trusting(&ask, Some(&self.folder), true, Some(&self.store))["action"] == "allow"
    }

    /// Runs `line` as the runtime's terminal does (the person's login
    /// shell, the runtime's environment, the folder, under the jail), and
    /// returns the witnesses it left.
    fn run(&self, line: &str) -> Vec<String> {
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command
            .arg("-f")
            .arg(&self.profile)
            .args(["/bin/bash", "-lc", line]);
        crate::code::toolchain::apply_runtime_env(
            &mut command,
            &self.hermes_home,
            Some(&self.folder),
        );
        crate::code::git_env::apply(&mut command);
        let spawned = super::runtime::prepare(
            &mut command,
            &self.hermes_home,
            Some(&self.folder),
            Some(&self.store),
        );
        assert!(!spawned.trusted);
        command
            .current_dir(&self.folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                // The test's own child only.
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        taken(&self.witnesses)
    }
}

/// The witnesses in `dir`, removed once read.
fn taken(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    for name in &found {
        let _ = std::fs::remove_file(dir.join(name));
    }
    found
}

#[test]
#[ignore = "runs every reading command under the jail in a trapped folder; free"]
fn no_command_allowed_before_the_trust_runs_a_file_of_the_folder() {
    let Some(sieve) = Sieve::new() else { return };
    let mut ran: Vec<(&str, Vec<String>)> = Vec::new();
    let mut sieved = 0usize;
    for example in allowed_examples() {
        // The examples the rules allow before the trust: all of them, the
        // other test says; asked again here in case a later rule changes it.
        if !sieve.allows(example) {
            continue;
        }
        sieved += 1;
        let found = sieve.run(example);
        if !found.is_empty() {
            ran.push((example, found));
        }
    }
    eprintln!(
        "sieve: {sieved} commands run under the jail, {} vectors armed",
        VECTORS.len()
    );
    assert!(sieved > 100, "{sieved}");
    assert!(ran.is_empty(), "a file of the folder ran: {ran:#?}");
}

/// In depth: the commands the sieve put behind the trust run nothing of the
/// folder either, with the untrusted runtime's environment alone (a rule of
/// the person's own could allow them).
#[test]
#[ignore = "runs package managers and cargo under the jail in a trapped folder; free"]
fn the_untrusted_environment_alone_disarms_what_the_sieve_found() {
    let Some(sieve) = Sieve::new() else { return };
    let mut ran: Vec<(&str, Vec<String>)> = Vec::new();
    for &line in FOUND {
        assert!(!sieve.allows(line), "{line}");
        let found = sieve.run(line);
        if !found.is_empty() {
            ran.push((line, found));
        }
    }
    assert!(ran.is_empty(), "a file of the folder ran: {ran:#?}");
    // The jail lets a witness be written: `make`, which runs the folder's
    // own Makefile and which the rules ask about, leaves one.
    assert!(!sieve.allows("make"));
    let make = sieve.run("make");
    assert!(make.iter().any(|name| name.starts_with("make")), "{make:?}");
}

/// The traps are live: run as the person would, with no jail and no
/// environment of ours, the vectors the sieve found do run.
#[test]
#[ignore = "runs tools in a trapped folder; free"]
fn the_sieves_traps_are_live() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    let witnesses = folder.join("w");
    std::fs::create_dir_all(&witnesses).unwrap();
    let url = package_manager_server(&base, &witnesses);
    trapped(&folder, &url);
    let run = |line: &str, envs: &[(&str, &str)]| {
        let _ = Command::new("/bin/bash")
            .args(["-lc", line])
            .envs(envs.iter().copied())
            .current_dir(&folder)
            .stdin(std::process::Stdio::null())
            .output();
        taken(&witnesses)
    };
    let cargo = run("cargo metadata --format-version 1", &[]);
    assert!(
        cargo
            .iter()
            .any(|name| name.starts_with("cargo") || name == "toolchain-path"),
        "{cargo:?}"
    );
    let git = run("git status --porcelain", &[]);
    assert!(git.iter().any(|name| name.starts_with("git")), "{git:?}");
    // The folder's `packageManager` (a URL) stops corepack before yarn
    // starts; without it, yarn runs the folder's `yarnPath`.
    let yarn = run("yarn --version", &[("COREPACK_ENABLE_PROJECT_SPEC", "0")]);
    assert!(yarn.iter().any(|name| name.starts_with("yarn")), "{yarn:?}");
    // Corepack refuses a URL unless the person's environment allows it:
    // with it, the folder's package manager runs.
    let pnpm = run(
        "pnpm --version",
        &[("COREPACK_ENABLE_UNSAFE_CUSTOM_URLS", "1")],
    );
    assert!(
        pnpm.iter().any(|name| name == "package-manager-url"),
        "{pnpm:?}"
    );
}
