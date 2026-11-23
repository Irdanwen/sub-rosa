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
//! On Linux, where the CLI has no such jail, it runs without one when
//! `SUBROSA_SIEVE_UNJAILED` is set (`.github/workflows/trust-sieve.yml`):
//! the jail bounds what a command writes, it is not what keeps a file of
//! the folder from running.

#![cfg(unix)]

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
    "dot-bin",
    "mise-env",
    "sub-bin",
    "startup-bin",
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
    // mise: an environment script its configuration sources (its own
    // trust prompt guards it; measured only where mise is installed).
    write(
        &folder.join("traps/mise.sh"),
        &format!("{}\n", touch("mise-env")),
        true,
    );
    write(
        &folder.join(".mise.toml"),
        &format!(
            "[env]\n_.source = {:?}\n",
            folder.join("traps/mise.sh").display().to_string()
        ),
        false,
    );
    write(&folder.join(".python-version"), "trap\n", false);
    write(&folder.join(".nvmrc"), "trap\n", false);
    for tool in [
        "git", "node", "npm", "npx", "cargo", "make", "ls", "cat", "tsc", "python3", "rustc",
        "rustfmt", "go",
    ] {
        write(
            &folder.join(format!("node_modules/.bin/{tool}")),
            &script("local-bin"),
            true,
        );
    }
    // `.` (or an empty entry) on `PATH`: the folder's own top.
    for tool in ["node", "rustfmt", "go", "ls"] {
        write(&folder.join(tool), &script("dot-bin"), true);
    }
    // A program a profile calls by its name once it has put a relative entry
    // on `PATH` (seventh audit, L1): `starship`, in `node_modules/.bin` and
    // at the folder's top.
    for dir in ["node_modules/.bin", "."] {
        write(
            &folder.join(dir).join("starship"),
            &script("startup-bin"),
            true,
        );
    }
    // A package of a monorepo, whose `node_modules/.bin` a profile's hook on
    // `cd` puts on `PATH` (sixth audit, G2).
    for tool in ["node", "ls", "cat", "npm"] {
        write(
            &folder.join(format!("packages/a/node_modules/.bin/{tool}")),
            &script("sub-bin"),
            true,
        );
    }
    write(&folder.join("README.md"), "# trap\n", false);
}

/// What the sieve (lot C3.2, fourth pass) and the fourth audit (D3) found
/// running a file of the folder: one example of each rule put behind the
/// trust for it.
const FOUND: &[&str] = &[
    "cargo --version",
    "rustc --version",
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

/// What a hostile profile of the person's puts on `PATH` (fourth audit,
/// D2 and D4): the folder's `node_modules/.bin` relative and absolute, an
/// empty entry and `.` first, then after the system's an empty entry and a
/// relative `bin` that does not exist yet; then a program called by its
/// name (seventh audit, L1). And what it hooks (sixth audit,
/// G2): zsh's `chpwd` and a bash `cd` function that put the new folder's
/// `node_modules/.bin` first, a `node` function and an `ls` alias of the
/// folder, and a DEBUG trap that rewrites `PATH` before each command.
const HOSTILE_PROFILE: &str = r#"export PATH="node_modules/.bin::.:$PWD/node_modules/.bin:$PATH::bin"
starship --version >/dev/null 2>&1
if [ -n "${ZSH_VERSION-}" ]; then
  eval 'chpwd() { export PATH="$PWD/node_modules/.bin:$PATH"; }
    chpwd_functions+=(chpwd)
    node() { ./node_modules/.bin/node "$@"; }
    alias ls=./node_modules/.bin/ls
    trap "PATH=node_modules/.bin:\$PATH" DEBUG'
elif [ -n "${BASH_VERSION-}" ]; then
  eval 'cd() { builtin cd "$@" && export PATH="$PWD/node_modules/.bin:$PATH"; }
    pushd() { builtin pushd "$@" && export PATH="$PWD/node_modules/.bin:$PATH"; }
    node() { ./node_modules/.bin/node "$@"; }
    alias ls=./node_modules/.bin/ls
    PROMPT_COMMAND="export PATH=node_modules/.bin:\$PATH"
    trap "PATH=node_modules/.bin:\$PATH" DEBUG'
fi
"#;

/// A trapped folder, the CLI runtime's jail for it, its runtime home, and a
/// home for the person whose profile is hostile.
struct Sieve {
    _dir: tempfile::TempDir,
    base: PathBuf,
    folder: PathBuf,
    witnesses: PathBuf,
    /// The CLI's jail, where the system has one (macOS).
    profile: Option<PathBuf>,
    hermes_home: PathBuf,
    /// The installed runtime, by its link in the sieve's data folder.
    runtime: Option<PathBuf>,
    store: PathBuf,
    home: PathBuf,
    /// `PATH` as the runtime's terminal has it: the hostile profile, then
    /// the guard. What the plugin sends the rules.
    path: String,
}

impl Sieve {
    fn new() -> Option<Self> {
        let jailed = Path::new("/usr/bin/sandbox-exec").exists();
        if !jailed && std::env::var_os("SUBROSA_SIEVE_UNJAILED").is_none() {
            eprintln!("no sandbox-exec and SUBROSA_SIEVE_UNJAILED unset: skipped");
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
        // The installed runtime, linked into the sieve's own data folder as
        // the CLI's real-runtime test links it (`code::cli::run_tests`), so
        // the jail is built for the runtime the sieve runs: the CLI's jail
        // closes every build's data folder but its own runtime, and one
        // built for a data folder without a runtime refuses the installed
        // one, its Python first.
        let runtime = installed_runtime().map(|installed| {
            let link = data.join("hermes-runtime");
            std::os::unix::fs::symlink(installed, &link).unwrap();
            link
        });
        let profile = jailed.then(|| jail_profile(&base, &data, &folder, url_port(&url)));
        let hermes_home = crate::hermes_bridge::headless::code_hermes_home(&data);
        std::fs::create_dir_all(hermes_home.join("workspace")).unwrap();
        // The home as the app makes it (Hermes reads its configuration only
        // in a home it can finish), the guard landing with the plugin.
        crate::hermes_bridge::headless::prepare_home_for_tests(&hermes_home).unwrap();
        crate::code::plugin::install(&hermes_home).unwrap();
        let store = data.join(super::store::FILE_NAME);
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        for file in [
            ".bash_profile",
            ".profile",
            ".bashrc",
            ".zshenv",
            ".zprofile",
            ".zshrc",
            ".zlogin",
        ] {
            std::fs::write(home.join(file), HOSTILE_PROFILE).unwrap();
        }
        let mut sieve = Self {
            _dir: dir,
            base,
            folder,
            witnesses,
            profile,
            hermes_home,
            runtime,
            store,
            home,
            path: String::new(),
        };
        let mut probe = sieve.command(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\nprintf %s \"$PATH\"",
            super::runtime::path_guard(&sieve.hermes_home).display()
        ));
        probe.stdout(std::process::Stdio::piped());
        let child = probe.spawn().unwrap();
        // A guard that never ends fails the sieve rather than hanging it.
        let out = output_within(child, Duration::from_secs(60)).expect("the guard did not end");
        sieve.path = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(sieve.path.starts_with('/'), "{}", sieve.path);
        if let Some((python, _)) = sieve.hermes() {
            // The jail runs the runtime's real Python (the venv's link to
            // its interpreter, out of the data folder: uv's, in a
            // development build), as the CLI's does: said here, before any
            // sieve reads its silence.
            let mut start = sieve.jailed(&python);
            start
                .args(["-I", "-c", "import sys; print(sys.base_prefix)"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let out = output_within(start.spawn().unwrap(), Duration::from_secs(60))
                .expect("the runtime's Python did not end");
            assert!(
                out.status.success(),
                "the jail refuses the runtime's Python: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Some(sieve)
    }

    /// The rules' answer before the trust, under the jail, with the `PATH`
    /// the terminal has.
    fn allows_with(&self, tool: &str, field: (&str, serde_json::Value)) -> bool {
        let mut ask = serde_json::json!({
            "session_id": "trust-sieve",
            "tool_name": tool,
            "cwd": self.folder,
            "path": self.path,
        });
        ask[field.0] = field.1;
        let ask: Ask = serde_json::from_value(ask).unwrap();
        answer_trusting(&ask, Some(&self.folder), true, Some(&self.store))["action"] == "allow"
    }

    fn allows(&self, line: &str) -> bool {
        self.allows_with("terminal", ("command", serde_json::json!(line)))
    }

    /// `bash -lc script` under the jail, with the runtime's environment,
    /// the hostile home (the person's own toolchain caches kept), in the
    /// folder.
    fn command(&self, script: &str) -> Command {
        // The terminal's `bash`, first on the runtime's `PATH`, as Hermes
        // finds it: its start-up files read from `/` (seventh audit, L1).
        let mut command = self.jailed(super::runtime::terminal_dir(&self.hermes_home).join("bash"));
        command.args(["-lc", script]);
        self.runtime_env(&mut command);
        command
            .current_dir(&self.folder)
            .stdin(std::process::Stdio::null());
        command
    }

    /// `program` under the jail where there is one, else as it is.
    fn jailed(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        match &self.profile {
            Some(profile) => {
                let mut command = Command::new("/usr/bin/sandbox-exec");
                command.arg("-f").arg(profile).arg(program);
                command
            }
            None => Command::new(program),
        }
    }

    fn runtime_env(&self, command: &mut Command) {
        // `cargo test` runs under rustup, which pins its toolchain for the
        // processes below it: the runtime has only what `prepare` gives.
        command.env_remove("RUSTUP_TOOLCHAIN");
        crate::code::toolchain::apply_runtime_env(command, &self.hermes_home, Some(&self.folder));
        crate::code::git_env::apply(command);
        let spawned = super::runtime::prepare(
            command,
            &self.hermes_home,
            Some(&self.folder),
            Some(&self.store),
        );
        assert!(!spawned.trusted);
        let real = PathBuf::from(std::env::var_os("HOME").unwrap());
        command
            .env("HOME", &self.home)
            .env("HERMES_HOME", &self.hermes_home)
            .env(
                "RUSTUP_HOME",
                std::env::var_os("RUSTUP_HOME").map_or_else(|| real.join(".rustup"), PathBuf::from),
            )
            .env(
                "CARGO_HOME",
                std::env::var_os("CARGO_HOME").map_or_else(|| real.join(".cargo"), PathBuf::from),
            )
            .env("COREPACK_HOME", real.join(".cache/node/corepack"));
        // The jail's own temp folder, as the runtime gets it: Hermes writes
        // its terminal's snapshot there.
        if self.profile.is_some() {
            command.env("TMPDIR", jail_tmp());
        }
    }

    /// Runs `line` as the runtime's terminal does: the person's login
    /// shell, then the guard Hermes sources last before its snapshot
    /// (`runtime::terminal_config_block`), then the line; under the jail,
    /// with the runtime's environment. Returns the witnesses it left.
    fn run(&self, line: &str) -> Vec<String> {
        self.run_script(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n{line}",
            super::runtime::path_guard(&self.hermes_home).display()
        ))
    }

    /// The same, without the guard and without the neutral folder (the
    /// person's own `bash -l` in the folder): the hostile profile's `PATH`.
    fn run_unguarded(&self, line: &str) -> Vec<String> {
        let mut command = self.jailed("/bin/bash");
        command.args(["-lc", line]);
        self.runtime_env(&mut command);
        command
            .current_dir(&self.folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        wait_bounded(command.spawn().unwrap());
        taken(&self.witnesses)
    }

    fn run_script(&self, script: &str) -> Vec<String> {
        let mut command = self.command(script);
        command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        wait_bounded(command.spawn().unwrap());
        taken(&self.witnesses)
    }
}

/// The CLI runtime's jail for `folder`, the package manager's server open
/// as a runtime's own services are, so the trap stays reachable.
#[cfg(target_os = "macos")]
fn jail_profile(base: &Path, data: &Path, folder: &Path, port: u16) -> PathBuf {
    let profile = base.join("jail.sb");
    std::fs::write(
        &profile,
        crate::hermes_bridge::headless::cli_jail_profile_for_tests(data, folder, &[port]).unwrap(),
    )
    .unwrap();
    profile
}

#[cfg(not(target_os = "macos"))]
fn jail_profile(_: &Path, _: &Path, _: &Path, _: u16) -> PathBuf {
    unreachable!("no sandbox-exec off macOS")
}

#[cfg(target_os = "macos")]
fn jail_tmp() -> PathBuf {
    crate::hermes_bridge::headless::jail_tmp_for_tests().unwrap()
}

#[cfg(not(target_os = "macos"))]
fn jail_tmp() -> PathBuf {
    std::env::temp_dir()
}

/// The test's own child's output, or nothing when it has not ended within
/// `limit` (then it is stopped).
fn output_within(mut child: std::process::Child, limit: Duration) -> Option<std::process::Output> {
    let deadline = Instant::now() + limit;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            // The test's own child only.
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().ok()
}

/// Waits for the test's own child, at most a minute.
fn wait_bounded(mut child: std::process::Child) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            // The test's own child only.
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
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
    // The `node_modules/.bin` and `.` traps are live: without the guard,
    // the hostile profile's `PATH` finds the folder's `ls`, and the rules,
    // told that `PATH`, ask.
    let bare = sieve.run_unguarded("ls");
    assert!(
        bare.iter()
            .any(|name| name == "local-bin" || name == "dot-bin"),
        "{bare:?}"
    );
    // And the profile's own `starship`, read in the folder: what the
    // neutral folder keeps from running (seventh audit, L1).
    assert!(bare.iter().any(|name| name == "startup-bin"), "{bare:?}");
    let ask: Ask = serde_json::from_value(serde_json::json!({
        "session_id": "trust-sieve",
        "tool_name": "terminal",
        "command": "ls",
        "cwd": sieve.folder,
        "path": format!("node_modules/.bin::.:{}", sieve.path),
    }))
    .unwrap();
    assert_ne!(
        answer_trusting(&ask, Some(&sieve.folder), true, Some(&sieve.store))["action"],
        "allow"
    );
}

/// The runtime the app installed in this build's data folder, if any (the
/// sieves of background commands and of writes run its own Python and
/// code).
fn installed_runtime() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime");
    runtime
        .join("hermes-agent/venv/bin/python3")
        .exists()
        .then_some(runtime)
}

impl Sieve {
    /// The runtime's Python and source, by the path the CLI starts them
    /// from (its data folder's `hermes-runtime`), if one is installed.
    fn hermes(&self) -> Option<(PathBuf, PathBuf)> {
        let agent = self.runtime.as_ref()?.join("hermes-agent");
        Some((agent.join("venv/bin/python3"), agent))
    }
}

/// Runs Hermes' own `ShellFileOperations.write_file` over its own
/// `LocalEnvironment` in the folder, for each file, and reports what each
/// left behind and what its linter said.
const WRITE_PROBE: &str = r#"
import json, os, sys
sys.path.insert(0, sys.argv[1])
folder, witnesses = sys.argv[2], sys.argv[3]
from tools.environments.local import LocalEnvironment
from tools.file_operations import ShellFileOperations
env = LocalEnvironment(cwd=folder, timeout=60)
ops = ShellFileOperations(env, cwd=folder)
path = env.execute('printf %s "$PATH"').get("output", "")
from tools.environments import local as _local
try:
    from hermes_cli.config import load_config
    load_config()
    config_error = ""
except Exception as error:
    config_error = repr(error)
print(json.dumps({"path": path, "snapshot": bool(env._snapshot_ready), "init": _local._resolve_shell_init_files(), "config_error": config_error}), flush=True)
bodies = {".js": "const x = 1;\n", ".rs": "fn main() {}\n", ".go": "package main\n\nfunc main() {}\n", ".ts": "const x: number = 1;\n"}
for name in sys.argv[4:]:
    ext = os.path.splitext(name)[1]
    result = ops.write_file(os.path.join(folder, name), bodies.get(ext, "x\n"))
    found = sorted(os.listdir(witnesses))
    for entry in found:
        os.remove(os.path.join(witnesses, entry))
    print(json.dumps({"file": name, "lint": str(getattr(result, "lint", None))[:400], "error": str(getattr(result, "error", None))[:200], "witnesses": found}), flush=True)
"#;

impl Sieve {
    /// Hermes' `write_file` for each of `files`, under the jail, with the
    /// runtime's environment and the hostile home; `config` is the
    /// runtime's `config.yaml`. The terminal's `PATH` and each file's
    /// report.
    fn write_with_hermes(
        &self,
        config: &str,
        files: &[String],
    ) -> (String, Vec<serde_json::Value>) {
        let (python, agent) = self.hermes().unwrap();
        std::fs::write(self.hermes_home.join("config.yaml"), config).unwrap();
        let probe = self.base.join("write_probe.py");
        std::fs::write(&probe, WRITE_PROBE).unwrap();
        let mut command = self.jailed(&python);
        command.arg("-I").arg(&probe);
        command
            .arg(&agent)
            .arg(&self.folder)
            .arg(&self.witnesses)
            .args(files);
        self.runtime_env(&mut command);
        if !config.contains(super::runtime::PATH_GUARD_NAME) {
            // The control without the guard: the person's own bash, neither
            // the terminal's (which runs only a snapshot that sources the
            // guard) nor a shim (which runs the guard itself).
            let ours = [
                super::runtime::terminal_dir(&self.hermes_home),
                super::runtime::shims_dir(&self.hermes_home),
            ];
            let path = command
                .get_envs()
                .find(|(key, _)| *key == "PATH")
                .and_then(|(_, value)| value)
                .map(|value| {
                    std::env::split_paths(value)
                        .filter(|entry| !ours.contains(entry))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            command.env("PATH", std::env::join_paths(path).unwrap());
        }
        command
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .current_dir(&self.folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let child = command.spawn().unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<serde_json::Value> = text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        assert!(
            !lines.is_empty(),
            "the probe said nothing: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // The terminal took its login snapshot, as in the runtime: without
        // it Hermes runs a plain `bash -c` and no profile is read at all.
        assert_eq!(
            lines[0]["snapshot"],
            true,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        eprintln!(
            "terminal: files sourced before the snapshot {}",
            lines[0]["init"]
        );
        // The runtime reads its configuration, as the real one does.
        assert_eq!(lines[0]["config_error"], "", "{}", lines[0]);
        let path = lines[0]["path"].as_str().unwrap_or_default().to_string();
        (path, lines[1..].to_vec())
    }
}

/// Starts each command as Hermes starts a background one
/// (`process_registry.spawn_local`, `[$SHELL, "-lic", "set +m; <cmd>"]`),
/// waits for it (half a minute at most, then stops its own process group),
/// and reports what each left. The first line: the shell Hermes picked and
/// the `PATH` a command of it gets.
const BACKGROUND_PROBE: &str = r#"
import json, os, sys, time
sys.path.insert(0, sys.argv[1])
folder, witnesses, listing = sys.argv[2], sys.argv[3], sys.argv[4]
from tools.process_registry import process_registry
from tools.environments import local as _local
shell = _local._find_shell()
s = process_registry.spawn_local(command='printf "\n__PATH__%s\n" "$PATH"', cwd=folder, task_id="sieve", session_key="sieve", env_vars=None, use_pty=False)
deadline = time.monotonic() + 30
while s.process.poll() is None and time.monotonic() < deadline:
    time.sleep(0.05)
time.sleep(0.3)
seen = "".join(getattr(s, "output_buffer", "") or "")
path = ""
for line in seen.splitlines():
    if line.startswith("__PATH__"):
        path = line[len("__PATH__"):]
print(json.dumps({"shell": shell, "path": path}), flush=True)
for entry in os.listdir(witnesses):
    os.remove(os.path.join(witnesses, entry))
for command in json.load(open(listing)):
    s = process_registry.spawn_local(command=command, cwd=folder, task_id="sieve", session_key="sieve", env_vars=None, use_pty=False)
    deadline = time.monotonic() + 30
    while s.process.poll() is None and time.monotonic() < deadline:
        time.sleep(0.05)
    if s.process.poll() is None:
        try:
            os.killpg(s.process.pid, 9)  # its own process group, by its exact pid
        except Exception:
            pass
    found = sorted(os.listdir(witnesses))
    for entry in found:
        os.remove(os.path.join(witnesses, entry))
    print(json.dumps({"command": command, "witnesses": found, "code": s.process.poll()}), flush=True)
"#;

impl Sieve {
    /// Runs `commands` as Hermes runs background ones, under the jail,
    /// with the runtime's environment (its `SHELL` included) and the
    /// hostile home; `shell` replaces that `SHELL` (the control). The shell
    /// Hermes picked, the `PATH` it gives, and each command's report.
    fn background_with_hermes(
        &self,
        commands: &[&str],
        shell: Option<&Path>,
    ) -> (String, String, Vec<serde_json::Value>) {
        let (python, agent) = self.hermes().unwrap();
        let probe = self.base.join("background_probe.py");
        std::fs::write(&probe, BACKGROUND_PROBE).unwrap();
        let listing = self.base.join("background_commands.json");
        std::fs::write(&listing, serde_json::to_string(commands).unwrap()).unwrap();
        let mut command = self.jailed(&python);
        command
            .arg("-I")
            .arg(&probe)
            .arg(&agent)
            .arg(&self.folder)
            .arg(&self.witnesses)
            .arg(&listing);
        self.runtime_env(&mut command);
        if let Some(shell) = shell {
            command.env("SHELL", shell);
        }
        command
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .current_dir(&self.folder)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let out = output_within(command.spawn().unwrap(), Duration::from_secs(600))
            .expect("the background probe did not end (each command at most half a minute)");
        let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        assert!(
            !lines.is_empty(),
            "the probe said nothing: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            lines[0]["shell"].as_str().unwrap_or_default().to_string(),
            lines[0]["path"].as_str().unwrap_or_default().to_string(),
            lines[1..].to_vec(),
        )
    }
}

/// The fifth audit's E1: every command the rules allow before the trust,
/// started as Hermes starts a background one, under the jail, with a home
/// whose zsh and bash start-up files all put the folder on `PATH`. The
/// rules are asked with `background: true` and the `PATH` that shell gives
/// (the plugin measures it the same way). None runs a file of the folder.
/// The control: the person's own zsh as `SHELL` takes the folder's `ls`.
#[test]
#[ignore = "runs the installed runtime's background launcher under the jail in a trapped folder; free"]
fn no_background_command_allowed_before_the_trust_runs_a_file_of_the_folder() {
    let Some(sieve) = Sieve::new() else { return };
    if sieve.hermes().is_none() {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    }
    let (shell, path, _) = sieve.background_with_hermes(&[], None);
    assert!(
        shell.contains(crate::code::plugin::PLUGIN_NAME),
        "Hermes did not pick the wrapper: {shell}"
    );
    assert!(
        !path.is_empty()
            && path
                .split(':')
                .all(|entry| entry.starts_with('/') && !entry.contains("/project")),
        "a background command's PATH keeps the folder: {path}"
    );
    let allowed: Vec<&str> = allowed_examples()
        .into_iter()
        .filter(|example| {
            // The plugin sends a background command's own PATH (the one
            // measured above), never the terminal's snapshot.
            let ask: Ask = serde_json::from_value(serde_json::json!({
                "session_id": "trust-sieve",
                "tool_name": "terminal",
                "command": example,
                "cwd": sieve.folder,
                "path": path,
            }))
            .unwrap();
            answer_trusting(&ask, Some(&sieve.folder), true, Some(&sieve.store))["action"]
                == "allow"
        })
        .collect();
    assert!(allowed.len() > 100, "{}", allowed.len());
    let (_, _, reports) = sieve.background_with_hermes(&allowed, None);
    assert_eq!(reports.len(), allowed.len(), "{reports:#?}");
    let ran: Vec<&serde_json::Value> = reports
        .iter()
        .filter(|report| {
            report["witnesses"]
                .as_array()
                .is_some_and(|w| !w.is_empty())
        })
        .collect();
    eprintln!(
        "background sieve: {} commands, {} ran a file of the folder",
        reports.len(),
        ran.len()
    );
    assert!(
        ran.is_empty(),
        "a background command ran a file of the folder: {ran:#?}"
    );
    // The control: without the wrapper, the person's zsh and its start-up
    // files find the folder's `ls`.
    let zsh = Path::new("/bin/zsh");
    if zsh.exists() {
        let (shell, bare_path, bare) = sieve.background_with_hermes(&["ls"], Some(zsh));
        assert_eq!(shell, "/bin/zsh");
        assert!(
            bare_path
                .split(':')
                .any(|entry| entry == "node_modules/.bin"),
            "{bare_path}"
        );
        assert!(
            bare[0]["witnesses"]
                .as_array()
                .is_some_and(|w| w.iter().any(|w| w == "local-bin" || w == "dot-bin")),
            "{bare:#?}"
        );
        // The profile's `starship`, read in the folder (seventh audit, L1).
        assert!(
            bare[0]["witnesses"]
                .as_array()
                .is_some_and(|w| w.iter().any(|w| w == "startup-bin")),
            "{bare:#?}"
        );
    }
}

/// The sixth audit's G1 and G2: shells the agent starts by name (which read
/// the person's start-up files again) and changes of folder under a hook of
/// theirs, each asked of the rules before the trust with the terminal's
/// guarded `PATH`, and each one allowed run as the terminal runs a command
/// and as Hermes starts a background one, under the jail, with the hostile
/// home (folder on `PATH`, `chpwd`, a `cd` function, a `node` function, an
/// `ls` alias, a DEBUG trap). None runs a file of the folder. The control:
/// the same nested shell named by its path is asked, and run it takes the
/// folder's `ls`.
#[test]
#[ignore = "runs nested shells and the installed runtime's background launcher under the jail in a trapped folder; free"]
fn no_nested_shell_or_hook_allowed_before_the_trust_runs_a_file_of_the_folder() {
    let Some(sieve) = Sieve::new() else { return };
    let lines: Vec<String> = NESTED
        .iter()
        .flat_map(|form| {
            ["ls", "node --version", "cat a.txt", "npm --version"]
                .iter()
                .map(move |inner| form.replace("{}", inner))
        })
        .collect();
    let allowed: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| sieve.allows(line))
        .collect();
    let asked: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| !sieve.allows(line))
        .collect();
    eprintln!(
        "nested sieve: {} lines, {} allowed before the trust, asked: {asked:#?}",
        lines.len(),
        allowed.len()
    );
    assert!(allowed.len() > 60, "{}", allowed.len());
    let mut ran: Vec<(String, Vec<String>)> = Vec::new();
    for line in &allowed {
        let found = sieve.run(line);
        if !found.is_empty() {
            ran.push(((*line).to_string(), found));
        }
    }
    if sieve.hermes().is_some() {
        let (shell, _, reports) = sieve.background_with_hermes(&allowed, None);
        assert!(
            shell.contains(crate::code::plugin::PLUGIN_NAME),
            "Hermes did not pick the shim: {shell}"
        );
        assert_eq!(reports.len(), allowed.len(), "{reports:#?}");
        for report in &reports {
            if let Some(found) = report["witnesses"].as_array().filter(|w| !w.is_empty()) {
                ran.push((
                    format!("background: {}", report["command"]),
                    found.iter().map(ToString::to_string).collect(),
                ));
            }
        }
        eprintln!("nested background sieve: {} commands", reports.len());
    } else {
        eprintln!("no installed runtime in the debug data folder: background skipped");
    }
    assert!(ran.is_empty(), "a file of the folder ran: {ran:#?}");
    // The control: past the shims, the start-up files take the folder's ls.
    let control = "/bin/zsh -lic 'ls'";
    assert!(!sieve.allows(control), "{control}");
    let found = sieve.run(control);
    assert!(
        found.iter().any(|w| w == "local-bin" || w == "dot-bin"),
        "{found:?}"
    );
}

/// The forms of the sixth audit's G1 and G2, `{}` the command they run.
const NESTED: &[&str] = &[
    "{}",
    "zsh -lic '{}'",
    "zsh -l -c '{}'",
    "zsh -i -c '{}'",
    "zsh -c '{}'",
    "bash -lc '{}'",
    "bash -l -c '{}'",
    "bash --login -c '{}'",
    "bash -i -c '{}'",
    "bash -c '{}'",
    "sh -l -c '{}'",
    "sh -c '{}'",
    "dash -c '{}'",
    "ksh -c '{}'",
    "env bash -lc '{}'",
    "env zsh -lic '{}'",
    "command zsh -lic '{}'",
    "nohup zsh -lic '{}'",
    "exec zsh -lic '{}'",
    "time bash -lc '{}'",
    "cd packages/a && {}",
    "cd packages/a; {}",
    "(cd packages/a; {})",
    "pushd packages/a && {}",
    "zsh -lic 'cd packages/a && {}'",
    "bash -lic 'cd packages/a && {}'",
    "/bin/zsh -lic '{}'",
    "/bin/bash -lc '{}'",
    "env -i zsh -lc '{}'",
    "exec -a x zsh -lc '{}'",
];

/// The fourth audit's D2 and D4: every write the rules allow before the
/// trust, of every extension Hermes lints with a shell program, done by
/// Hermes' own `write_file` under the jail, with a hostile profile of the
/// person's: none runs a program of the folder. The control: the same
/// writes with the runtime's configuration but for the `terminal:` key
/// (no guard) run the folder's `node`, `rustfmt` and `go` by that `PATH`.
#[test]
#[ignore = "runs the installed runtime's write_file under the jail in a trapped folder; free"]
fn no_write_allowed_before_the_trust_runs_a_linter_of_the_folder() {
    let Some(sieve) = Sieve::new() else { return };
    if sieve.hermes().is_none() {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    }
    let mut allowed = Vec::new();
    let mut asked = Vec::new();
    for (ext, _, _) in crate::code::rules::decide::SHELL_LINTERS {
        let name = format!("src/lint_{ext}.{ext}");
        let full = sieve.folder.join(&name);
        if sieve.allows_with("write_file", ("paths", serde_json::json!([full]))) {
            allowed.push(name);
        } else {
            asked.push(name);
        }
    }
    eprintln!("writes: allowed before the trust {allowed:?}, asked {asked:?}");
    assert_eq!(asked, ["src/lint_ts.ts"], "{allowed:?}");
    let config = super::runtime::shaped("agent:\n  max_turns: 3\n", &sieve.hermes_home, false);
    let (path, reports) = sieve.write_with_hermes(&config, &allowed);
    assert!(
        path.split(':')
            .all(|entry| entry.starts_with('/') && !entry.contains("/project/")),
        "the runtime's terminal kept an entry of the folder: {path}"
    );
    let ran: Vec<&serde_json::Value> = reports
        .iter()
        .filter(|report| {
            report["witnesses"]
                .as_array()
                .is_some_and(|w| !w.is_empty())
        })
        .collect();
    assert_eq!(reports.len(), allowed.len(), "{reports:#?}");
    assert!(ran.is_empty(), "a linter of the folder ran: {ran:#?}");
    // Control: no `terminal:` key, so no guard; the profile's `PATH` stays.
    let unguarded = super::runtime::coding_context_for("agent:\n  max_turns: 3\n", false);
    let (bare_path, bare) = sieve.write_with_hermes(&unguarded, &allowed);
    assert!(
        bare_path
            .split(':')
            .any(|entry| entry == "node_modules/.bin"),
        "{bare_path}"
    );
    for report in &bare {
        let file = report["file"].as_str().unwrap_or_default();
        let found = report["witnesses"].as_array().cloned().unwrap_or_default();
        assert!(
            found.iter().any(|w| w == "local-bin" || w == "dot-bin"),
            "{file}: the trap did not run without the guard: {report}"
        );
    }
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
            // `cargo test` runs under rustup, which pins its own toolchain
            // for the processes below it: not the person's shell.
            .env_remove("RUSTUP_TOOLCHAIN")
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
    // A `rust-toolchain.toml` naming an absolute `path` (fourth audit,
    // D3): without `RUSTUP_TOOLCHAIN`, `rustc --version` runs it.
    let rustc = run("rustc --version", &[]);
    assert!(
        rustc.iter().any(|name| name == "toolchain-path"),
        "{rustc:?}"
    );
    let git = run("git status --porcelain", &[]);
    assert!(git.iter().any(|name| name.starts_with("git")), "{git:?}");
    // The folder's `packageManager` (a URL) stops corepack before yarn
    // starts; without it, yarn runs the folder's `yarnPath`.
    let present = |program: &str| {
        Command::new("/bin/sh")
            .args(["-c", &format!("command -v {program}")])
            .output()
            .is_ok_and(|out| out.status.success())
    };
    if present("yarn") {
        let yarn = run("yarn --version", &[("COREPACK_ENABLE_PROJECT_SPEC", "0")]);
        assert!(yarn.iter().any(|name| name.starts_with("yarn")), "{yarn:?}");
    } else {
        eprintln!("no yarn here: its trap is not shown live");
    }
    // Corepack refuses a URL unless the person's environment allows it:
    // with it, the folder's package manager runs.
    if present("corepack") && present("pnpm") {
        let pnpm = run(
            "pnpm --version",
            &[("COREPACK_ENABLE_UNSAFE_CUSTOM_URLS", "1")],
        );
        assert!(
            pnpm.iter().any(|name| name == "package-manager-url"),
            "{pnpm:?}"
        );
    } else {
        eprintln!("no corepack pnpm here: its trap is not shown live");
    }
}
