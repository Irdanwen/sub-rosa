//! A run shared as a bundle, end to end (lot C8.8, ADR-0143), free:
//! `subrosa-code run` with its real runtime (the pinned Hermes), jail and
//! plugins, and the played model of `fixtures/code_guard_backend.py`
//! (scenario `cmds`); then `subrosa-code bundle export`, and on "another
//! Mac" (another HOME, another data folder, another path, the sender's
//! files under the recipient's closed `Application Support`)
//! `bundle replay`, `bundle resume` and `bundle inspect`.
//!
//! - the replay gives the same diff, and the bundle carries nothing private
//!   (no secret file, no value of one, no token, no path of the sender's);
//! - every altered bundle is refused, and nothing runs (its folder is never
//!   made);
//! - an honest divergence names its step and its cause: a stricter rule
//!   here, a tool missing here, another version of a tool here, a question
//!   approved there and refused here (the folder untrusted here);
//! - the jail refuses the replay any read of the sender's files;
//! - a resumed run names its bundle.
//!
//! Ignored by default: it needs the runtime the app installed in this
//! build's data folder, `python3` 3.12 in /Library/Frameworks beside the
//! system's 3.9, and `rg` in /opt/homebrew/bin (this Mac's). Run it with
//! `cargo test --features code-cli --test code_bundle_cli -- --ignored --test-threads=1`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(all(feature = "code-cli", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::Command;

use os_june_lib::code::bundle::{contents::Contents, envelope, git, BundleKey};
use os_june_lib::code::provenance::{format, key::Held};
use serde_json::Value;

const FRAMEWORK_PYTHON: &str = "/Library/Frameworks/Python.framework/Versions/3.12/bin";
const HOMEBREW: &str = "/opt/homebrew/bin";
const SYSTEM: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// The runtime the app installed in this build's data folder, and the
/// tools these tests drive: a test that lacks them FAILS, never skips.
fn installed_runtime() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime");
    assert!(
        runtime.join("runtime.json").exists(),
        "no installed runtime in {}: open this build of Sub Rosa once",
        runtime.display()
    );
    assert!(
        Path::new(FRAMEWORK_PYTHON).join("python3").exists(),
        "no python3 in {FRAMEWORK_PYTHON}"
    );
    assert!(Path::new("/usr/bin/git").exists(), "no git");
    Some(runtime)
}

struct Scratch(PathBuf);

impl Scratch {
    /// Outside `/tmp`: a data folder the jail can write is refused.
    fn new() -> Self {
        let dir = PathBuf::from(std::env::var_os("HOME").unwrap())
            .join("Library/Caches/subrosa-e2e/c88")
            .join(&uuid::Uuid::new_v4().simple().to_string()[..12]);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Two machines in one scratch folder. The sender's home, data and work
/// are under the recipient's `Application Support`, named like another
/// build's data: the recipient's jail closes them.
struct Macs {
    sender_home: PathBuf,
    sender_data: PathBuf,
    sender_area: PathBuf,
    recipient_home: PathBuf,
    recipient_data: PathBuf,
    recipient_work: PathBuf,
    seed: PathBuf,
    signer: String,
    /// Each machine's own tools, on its `PATH` (outside its home: a tool
    /// under the home is never asked its version, ADR-0143 addendum).
    sender_tools: PathBuf,
    recipient_tools: PathBuf,
}

impl Macs {
    fn send_path(&self) -> String {
        format!(
            "{}:{HOMEBREW}:{FRAMEWORK_PYTHON}:{SYSTEM}",
            self.sender_tools.display()
        )
    }
    fn recv_path(&self) -> String {
        format!(
            "{}:{HOMEBREW}:{FRAMEWORK_PYTHON}:{SYSTEM}",
            self.recipient_tools.display()
        )
    }
}

fn macs(base: &Path, runtime: &Path) -> Macs {
    let recipient_home = base.join("mac2/home");
    let support = recipient_home.join("Library/Application Support");
    let sender_area = support.join("xyz.carpediem.subrosa-sender");
    let sender_home = base.join("mac1/home");
    let sender_data = sender_area.join("data");
    let recipient_data = support.join("xyz.carpediem.subrosa-dev");
    for dir in [
        &sender_home,
        &sender_data,
        &recipient_data,
        &base.join("mac2/work"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    // A tool of the person's, on each machine's `PATH`: the same version
    // on both, until a test removes or replaces the recipient's.
    let (sender_tools, recipient_tools) = (base.join("mac1/tools"), base.join("mac2/tools"));
    for tools in [&sender_tools, &recipient_tools] {
        if !tools.join("deno").exists() {
            fake_tool(tools, "1.46.3");
        }
    }
    // Both persons let that tool run (an unknown program is asked, and
    // no one answers): the same rules on both machines.
    for data in [&sender_data, &recipient_data] {
        let rules = data.join("code-cli/code-rules.json");
        if !rules.exists() {
            write(&rules, &rules_with(&[]));
        }
    }
    for data in [&sender_data, &recipient_data] {
        if std::fs::symlink_metadata(data.join("hermes-runtime")).is_err() {
            std::os::unix::fs::symlink(runtime, data.join("hermes-runtime")).unwrap();
        }
    }
    // The sender's signing seed (owner only), and its public half: a
    // corpus made by hand (paid runs) brings its own.
    let seed_file = base.join("mac1/seed");
    let seed: [u8; 32] = match std::fs::read_to_string(&seed_file) {
        Ok(text) => format::unb64(text.trim()).unwrap().try_into().unwrap(),
        Err(_) => {
            let seed = rand_seed();
            std::fs::write(&seed_file, format::b64(&seed)).unwrap();
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&seed_file, std::fs::Permissions::from_mode(0o600)).unwrap();
            seed
        }
    };
    let signer = {
        use os_june_lib::code::provenance::key::DeviceKey as _;
        format::b64(&Held::from_seed(seed).public().unwrap())
    };
    Macs {
        sender_home,
        sender_data,
        sender_area,
        recipient_home,
        recipient_data,
        recipient_work: base.join("mac2/work"),
        seed: seed_file,
        signer,
        sender_tools,
        recipient_tools,
    }
}

/// The persons' rules: `deno` allowed, then `more` (the last
/// match wins).
fn rules_with(more: &[&str]) -> String {
    let mut rules = vec![r#"{"tool": "terminal", "pattern": "deno *", "action": "allow"}"#];
    rules.extend_from_slice(more);
    format!("{{\"rules\": [{}]}}", rules.join(", "))
}

/// A `deno` in `tools` that says its version, and greets with it.
fn fake_tool(tools: &Path, version: &str) {
    let path = tools.join("deno");
    write(
        &path,
        &format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"deno {version}\"; exit 0; fi\necho \"greetings from deno {version}\"\n"),
    );
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn rand_seed() -> [u8; 32] {
    let id = uuid::Uuid::new_v4();
    let other = uuid::Uuid::new_v4();
    let mut seed = [0u8; 32];
    seed[..16].copy_from_slice(id.as_bytes());
    seed[16..].copy_from_slice(other.as_bytes());
    seed
}

fn git_in(folder: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.email=t@example.org", "-c", "user.name=t"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const SECRET_VALUE: &str = "s3cr3t-value-77113";

/// A project: committed, with a secret file, a file to delete, and a large
/// binary file (the bundle then takes two chunks).
fn project(folder: &Path, large: bool) {
    std::fs::create_dir_all(folder).unwrap();
    git_in(folder, &["init", "-q"]);
    write(&folder.join("app.py"), "print('app')\n");
    write(&folder.join("old.txt"), "to be removed\n");
    write(&folder.join(".env"), &format!("API_TOKEN={SECRET_VALUE}\n"));
    write(&folder.join(".gitignore"), ".env\n");
    write(&folder.join("Makefile"), "hello:\n\techo made > made.txt\n");
    if large {
        // Bytes 0x80 to 0xff only: no word a scrub would read, no text.
        let mut state: u32 = 7;
        let bytes: Vec<u8> = (0..6 * 1024 * 1024)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                0x80 | ((state >> 16) as u8 & 0x7f)
            })
            .collect();
        std::fs::write(folder.join("blob.bin"), bytes).unwrap();
    }
    git_in(folder, &["add", "."]);
    git_in(folder, &["commit", "-qm", "start"]);
}

fn cmds(steps: &Value) -> String {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(steps.to_string());
    format!("SCENARIO=cmds CMDS={encoded} please")
}

struct Out {
    code: Option<i32>,
    lines: Vec<Value>,
    stderr: String,
}

impl Out {
    fn of(&self, kind: &str) -> Vec<&Value> {
        self.lines.iter().filter(|l| l["type"] == kind).collect()
    }
    fn run_id(&self) -> String {
        self.lines
            .iter()
            .find_map(|l| l["run_id"].as_str())
            .unwrap()
            .to_string()
    }
}

fn cli(args: &[&str], home: &Path, path: &str, envs: &[(&str, &str)]) -> Out {
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    // A copy of the binary may be named (the shared build folder is rebuilt
    // by other worktrees while a long series runs).
    let program = std::env::var_os("SUBROSA_CODE_BIN").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_subrosa-code")),
        PathBuf::from,
    );
    let mut command = Command::new(program);
    // No controlling terminal: a replay's question is then refused, as for
    // a person who is not there (`tty_cli` gives one).
    unsafe {
        use std::os::unix::process::CommandExt as _;
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let output = command
        .args(args)
        .env_remove("SUBROSA_DEV_API_KEY")
        .env("HOME", home)
        .env("PATH", path)
        .env("SUBROSA_JUNE_API_BIN", backend)
        .envs(envs.iter().copied())
        .current_dir(home)
        .output()
        .unwrap();
    Out {
        code: output.status.code(),
        lines: String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// The sender runs `steps` on `folder` with the played model, then exports
/// the run: the bundle file and its key file.
fn send(
    m: &Macs,
    folder: &Path,
    steps: &Value,
    extra: &[&str],
    name: &str,
) -> (PathBuf, PathBuf, String) {
    let data = m.sender_data.to_string_lossy().into_owned();
    let dir = folder.to_string_lossy().into_owned();
    let prompt = cmds(steps);
    let mut args = vec![
        "run",
        "--dir",
        &dir,
        "--model",
        "fake-model",
        "--budget",
        "1",
        "--data-dir",
        &data,
        "--prompt",
        &prompt,
    ];
    args.extend_from_slice(extra);
    let run = cli(
        &args,
        &m.sender_home,
        &m.send_path(),
        &[("SUBROSA_DEV_API_KEY", "cdm_played")],
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let run_id = run.run_id();
    let bundle = m.sender_area.join(format!("{name}.bundle"));
    let key = m.sender_area.join(format!("{name}.key"));
    let seed = m.seed.to_string_lossy().into_owned();
    let mut export = vec![
        "bundle".to_string(),
        "export".into(),
        run_id.clone(),
        "--out".into(),
        bundle.to_string_lossy().into_owned(),
        "--key-file".into(),
        key.to_string_lossy().into_owned(),
        "--signing-key-file".into(),
        seed.clone(),
        "--data-dir".into(),
        data.clone(),
    ];
    // The large binary file of `project` is not text: it leaves only when
    // named (third pass, M2), as the person would after looking at it.
    if folder.join("blob.bin").exists() {
        export.extend(["--include".to_string(), "blob.bin".to_string()]);
    }
    let export: Vec<&str> = export.iter().map(String::as_str).collect();
    let exported = cli(&export, &m.sender_home, &m.send_path(), &[]);
    assert_eq!(
        exported.code,
        Some(0),
        "{}\n{:#?}",
        exported.stderr,
        exported.lines
    );
    assert_eq!(
        exported.of("bundle.exported")[0]["signer"],
        m.signer.as_str()
    );
    (bundle, key, run_id)
}

/// The recipient replays `bundle` into a new folder named `name`.
fn replay(
    m: &Macs,
    bundle: &Path,
    key: &Path,
    name: &str,
    path: &str,
    extra: &[&str],
) -> (Out, PathBuf) {
    let into = m.recipient_work.join(name);
    let mut args = vec![
        "bundle".to_string(),
        "replay".into(),
        bundle.to_string_lossy().into_owned(),
        "--key-file".into(),
        key.to_string_lossy().into_owned(),
        "--into".into(),
        into.to_string_lossy().into_owned(),
        "--signer".into(),
        m.signer.clone(),
        "--data-dir".into(),
        m.recipient_data.to_string_lossy().into_owned(),
    ];
    args.extend(extra.iter().map(|s| (*s).to_string()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    (cli(&args, &m.recipient_home, path, &[]), into)
}

fn verdict(out: &Out) -> Value {
    out.of("bundle.verdict")
        .first()
        .map(|v| (*v).clone())
        .unwrap_or_else(|| panic!("no verdict: {}\n{:#?}", out.stderr, out.lines))
}

/// The main run: an absolute path written, Python run, a tool of the
/// person's run (`deno`, its output kept), a file removed, the home echoed
/// (the answer quotes it).
fn main_steps(folder: &Path) -> Value {
    serde_json::json!([
        ["write_file", {"path": folder.join("hello.py").to_string_lossy(), "content": "print('hello')\n"}],
        ["terminal", {"command": "python3 hello.py > out.txt"}],
        ["terminal", {"command": "deno greet > greet.txt"}],
        ["terminal", {"command": "echo \"$HOME\""}],
    ])
}

fn open_contents(bundle: &Path, key: &Path) -> (String, BundleKey, Contents) {
    let key = BundleKey::parse(&std::fs::read_to_string(key).unwrap()).unwrap();
    let (id, clear) = envelope::open(&key, &std::fs::read(bundle).unwrap()).unwrap();
    (id, key, Contents::from_bytes(&clear).unwrap())
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_bundle_replays_identically_in_another_home_and_carries_nothing_private() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let (bundle, key, _) = send(&m, &folder, &main_steps(&folder), &[], "main");

    // Nothing private in it: decrypted, its base's every object read.
    let (_, _, contents) = open_contents(&bundle, &key);
    let scan = base.0.join("scan");
    git::init(&scan).unwrap();
    let file = base.0.join("scan.bundle");
    std::fs::write(&file, format::unb64(&contents.git_bundle).unwrap()).unwrap();
    git::fetch_base(&scan, &file).unwrap();
    let objects = Command::new("git")
        .arg("-C")
        .arg(&scan)
        .args(["cat-file", "--batch-all-objects", "--batch"])
        .output()
        .unwrap()
        .stdout;
    let tree = Command::new("git")
        .arg("-C")
        .arg(&scan)
        .args(["ls-tree", "-r", "--name-only", "refs/heads/base"])
        .output()
        .unwrap()
        .stdout;
    let tree = String::from_utf8_lossy(&tree);
    assert!(
        tree.lines().any(|l| l == "app.py") && !tree.lines().any(|l| l == ".env"),
        "{tree}"
    );
    let config = std::fs::read_to_string(m.sender_data.join("code-cli/hermes/config.yaml"))
        .unwrap_or_default();
    let mut text = String::from_utf8_lossy(&objects).into_owned();
    text.push_str(&String::from_utf8_lossy(
        &format::unb64(&contents.patch).unwrap(),
    ));
    text.push_str(&contents.journal);
    text.push_str(&contents.manifest);
    for completion in &contents.completions {
        text.push_str(completion);
    }
    let sender_home = m.sender_home.to_string_lossy().into_owned();
    let sender_folder = folder.to_string_lossy().into_owned();
    for forbidden in [
        SECRET_VALUE,
        "cdm_",
        sender_home.as_str(),
        sender_folder.as_str(),
    ] {
        assert!(!text.contains(forbidden), "the bundle carries {forbidden}");
    }
    // The proxy's tokens the run's runtime was given.
    for word in config
        .split_whitespace()
        .filter(|w| w.len() >= 32 && w.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        assert!(
            !text.contains(word),
            "the bundle carries a token of the run's configuration"
        );
    }
    assert!(
        text.contains("${SUBROSA_RUN_ROOT}/hello.py"),
        "the folder is written as a mark"
    );
    // The runtime's own home (`echo "$HOME"` in the jail) is the data
    // folder's, under this test's real home, not the sender's: the sender's
    // home is checked absent above, and the scrub's unit test holds `~`.

    // Another Mac: the same diff.
    let (out, into) = replay(&m, &bundle, &key, "clone", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(out.code, Some(0), "{v:#}\n{}", out.stderr);
    assert_eq!(v["outcome"], "identical", "{v:#}");
    assert_eq!(v["sandboxed"], true);
    assert_eq!(
        std::fs::read_to_string(into.join("greet.txt")).unwrap(),
        "greetings from deno 1.46.3\n"
    );
    assert!(
        !into.join(".env").exists(),
        "a secret file reached the replay"
    );
}

/// Writes `contents` back under `key` as bundle `id`.
fn reseal(path: &Path, key: &BundleKey, id: &str, contents: &Contents) {
    std::fs::write(
        path,
        envelope::seal(key, id, &contents.to_bytes().unwrap()).unwrap(),
    )
    .unwrap();
}

/// A `+` line of `patch` changed: a diff the journal never recorded.
fn lie(patch: &str) -> String {
    let at = patch
        .match_indices("\n+")
        .map(|(i, _)| i + 2)
        .find(|i| !patch[*i..].starts_with("++"))
        .unwrap();
    format!("{}SUBROSA-ALTERED {}", &patch[..at], &patch[at..])
}

/// Eleven altered copies of `bundle` in `dir`: each with the refusal it
/// must get, and the key to open it with.
fn alterations(
    dir: &Path,
    bundle: &Path,
    key_file: &Path,
    other: &Path,
    other_key: &Path,
    seed_file: &Path,
) -> Vec<(&'static str, PathBuf, PathBuf)> {
    std::fs::create_dir_all(dir).unwrap();
    let file = std::fs::read(bundle).unwrap();
    let (id, key, contents) = open_contents(bundle, key_file);
    let (_, _, other_contents) = open_contents(other, other_key);
    let seed = format::unb64(std::fs::read_to_string(seed_file).unwrap().trim()).unwrap();
    let signer = Held::from_seed(seed.try_into().unwrap());
    let mut cases: Vec<(&'static str, PathBuf, PathBuf)> = Vec::new();
    let mut case = |name: &str, code: &'static str, make: &dyn Fn(&Path)| {
        let path = dir.join(format!("{name}.bundle"));
        make(&path);
        cases.push((code, path, key_file.to_path_buf()));
    };
    // 1. The journal: its start's mode changed.
    case("journal", "journal", &|p| {
        let mut c = contents.clone();
        c.journal = c
            .journal
            .replacen("\"mode\":\"build\"", "\"mode\":\"plan\"", 1);
        assert_ne!(c.journal, contents.journal);
        reseal(p, &key, &id, &c);
    });
    // 2. The base: another run's.
    case("base", "base", &|p| {
        let mut c = contents.clone();
        c.git_bundle = other_contents.git_bundle.clone();
        reseal(p, &key, &id, &c);
    });
    // 3. The expected diff: a line added.
    case("expected", "expected_diff", &|p| {
        let mut c = contents.clone();
        let patch = String::from_utf8(format::unb64(&c.patch).unwrap()).unwrap();
        c.patch = format::b64(lie(&patch).as_bytes());
        reseal(p, &key, &id, &c);
    });
    // 4. An answer changed.
    case("answer-changed", "response_altered", &|p| {
        let mut c = contents.clone();
        c.completions[0] = c.completions[0].replacen("\"turn\":1", "\"turn\":2", 1);
        assert_ne!(c.completions[0], contents.completions[0]);
        reseal(p, &key, &id, &c);
    });
    // 5. An answer removed.
    case("answer-removed", "response_missing", &|p| {
        let mut c = contents.clone();
        c.completions.pop();
        reseal(p, &key, &id, &c);
    });
    // 6. The environment lied about after the signature.
    case("environment", "signature", &|p| {
        let mut c = contents.clone();
        c.manifest = c.manifest.replacen("\"seatbelt\"", "\"nothing\"", 1);
        assert_ne!(c.manifest, contents.manifest);
        reseal(p, &key, &id, &c);
    });
    // 7. A wrong key (the other bundle's).
    case("wrong-key", "wrong_key", &|p| {
        std::fs::write(p, &file).unwrap();
    });
    // 8. Cut short.
    case("truncated", "truncated", &|p| {
        std::fs::write(p, &file[..file.len() - 100]).unwrap();
    });
    // 9. Another run's bundle in this one's envelope.
    case("other-run", "other_bundle", &|p| {
        reseal(p, &key, &id, &other_contents);
    });
    // 10. A chunk replayed: the first in the second's place.
    case("replayed", "replayed_chunk", &|p| {
        let start = file
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'\n')
            .nth(1)
            .unwrap()
            .0
            + 1;
        let n = u32::from_be_bytes(file[start..start + 4].try_into().unwrap()) as usize;
        let first = &file[start..start + 4 + n];
        let mut out = file[..start + 4 + n].to_vec();
        out.extend_from_slice(first);
        std::fs::write(p, out).unwrap();
    });
    // 11. Signed by the sender, and lying: a diff the journal never
    // recorded, the manifest made to agree and signed again.
    case("signed-lie", "diff_vs_journal", &|p| {
        let mut c = contents.clone();
        let mut manifest = c.manifest().unwrap();
        let patch = lie(&String::from_utf8(format::unb64(&c.patch).unwrap()).unwrap());
        let repo = p.with_extension("repo");
        git::init(&repo).unwrap();
        let gb = p.with_extension("git");
        std::fs::write(&gb, format::unb64(&c.git_bundle).unwrap()).unwrap();
        let b = git::fetch_base(&repo, &gb).unwrap();
        let tree = git::apply(&repo, &b, patch.as_bytes()).unwrap();
        manifest.expected =
            git::write_commit(&repo, &tree, Some(&b), "subrosa-bundle/1 expected").unwrap();
        manifest.patch_sha256 = format::sha256_hex(patch.as_bytes());
        c.patch = format::b64(patch.as_bytes());
        c.manifest = manifest.canonical().unwrap();
        c.signature = manifest.sign(&signer).unwrap();
        reseal(p, &key, &id, &c);
    });
    // The wrong key is the other bundle's.
    cases[6].2 = other_key.to_path_buf();
    assert_eq!(cases.len(), 11);
    cases
}

/// Each altered bundle is refused with its code, and nothing runs: no
/// folder made, no run started.
fn all_refused(m: &Macs, cases: &[(&'static str, PathBuf, PathBuf)]) {
    for (n, (code, path, key)) in cases.iter().enumerate() {
        let (out, into) = replay(m, path, key, &format!("never-{n}"), &m.recv_path(), &[]);
        assert_eq!(
            out.code,
            Some(1),
            "{code}: {}\n{:#?}",
            out.stderr,
            out.lines
        );
        let refused = out.of("bundle.refused");
        assert_eq!(refused.len(), 1, "{code}: {:#?}", out.lines);
        assert_eq!(refused[0]["code"], *code, "{:#}", refused[0]);
        assert!(!into.exists(), "{code}: the replay's folder was made");
        assert!(out.of("run.started").is_empty(), "{code}: a run started");
        println!("refused as it must be: {code}");
    }
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn every_altered_bundle_is_refused_before_anything_runs() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, true);
    let (bundle, key_file, _) = send(&m, &folder, &main_steps(&folder), &[], "main");
    let other_folder = m.sender_area.join("work/other");
    project(&other_folder, false);
    let (other, other_key, _) = send(
        &m,
        &other_folder,
        &serde_json::json!([["terminal", {"command": "echo other > other.txt"}]]),
        &[],
        "other",
    );
    let cases = alterations(
        &base.0.join("altered"),
        &bundle,
        &key_file,
        &other,
        &other_key,
        &m.seed,
    );
    all_refused(&m, &cases);
    // The bundle itself passes.
    let (out, _) = replay(&m, &bundle, &key_file, "fine", &m.recv_path(), &[]);
    assert_eq!(verdict(&out)["outcome"], "identical", "{}", out.stderr);
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn an_honest_divergence_names_its_step_and_its_cause() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let (bundle, key, _) = send(&m, &folder, &main_steps(&folder), &[], "main");

    // A tool missing here: `deno` (step 3).
    let deno = m.recipient_tools.join("deno");
    std::fs::remove_file(&deno).unwrap();
    let (out, _) = replay(&m, &bundle, &key, "no-deno", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(out.code, Some(4), "{v:#}");
    assert_eq!(
        (
            v["outcome"].as_str(),
            v["step"].as_u64(),
            v["cause"].as_str()
        ),
        (Some("different"), Some(3), Some("environment")),
        "{v:#}"
    );
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("deno is missing here (deno 1.46.3 there)"),
        "{v:#}"
    );
    assert_eq!(v["files"], serde_json::json!(["greet.txt"]));

    // Another version of the tool here (step 3).
    fake_tool(&m.recipient_tools, "2.0.1");
    let (out, _) = replay(&m, &bundle, &key, "new-deno", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(
        (
            v["outcome"].as_str(),
            v["step"].as_u64(),
            v["cause"].as_str()
        ),
        (Some("different"), Some(3), Some("environment")),
        "{v:#}"
    );
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("deno: deno 1.46.3 there, deno 2.0.1 here"),
        "{v:#}"
    );
    assert_eq!(v["files"], serde_json::json!(["greet.txt"]));
    fake_tool(&m.recipient_tools, "1.46.3");

    // A stricter rule here: `deno` refused (step 3).
    write(
        &m.recipient_data.join("code-cli/code-rules.json"),
        &rules_with(&[r#"{"tool": "terminal", "pattern": "deno *", "action": "deny"}"#]),
    );
    let (out, _) = replay(&m, &bundle, &key, "strict", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(
        (
            v["outcome"].as_str(),
            v["step"].as_u64(),
            v["cause"].as_str()
        ),
        (Some("different"), Some(3), Some("refused")),
        "{v:#}"
    );
    assert_eq!(v["files"], serde_json::json!(["greet.txt"]));
    assert!(v["environment"].to_string().contains("code rules"), "{v:#}");
    write(
        &m.recipient_data.join("code-cli/code-rules.json"),
        &rules_with(&[]),
    );

    // A question approved there (`--approvals once`) is refused here: no
    // recorded approval approves anything, and the folder is untrusted.
    let asked = m.sender_area.join("work/asked");
    project(&asked, false);
    let (bundle, key, _) = send(
        &m,
        &asked,
        &serde_json::json!([["terminal", {"command": "make hello"}]]),
        &["--approvals", "once"],
        "asked",
    );
    let (out, into) = replay(&m, &bundle, &key, "asked", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(
        (v["step"].as_u64(), v["cause"].as_str()),
        (Some(1), Some("refused")),
        "{v:#}"
    );
    assert!(!into.join("made.txt").exists());
    let denied = out.of("approval.resolved");
    assert!(
        denied.iter().all(|e| e["decision"] == "deny"),
        "{denied:#?}"
    );
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_jail_refuses_the_replay_any_read_of_the_sender_s_files() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let witness = m.sender_area.join("witness.txt");
    write(&witness, "the sender's file\n");
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let command = format!("cat '{}' > seen.txt", witness.display());
    // Both persons' rules let a read out of the folder through, the same
    // on both machines: only the jail is left to refuse it.
    let rules = rules_with(&[
        r#"{"tool": "external_directory", "pattern": "*", "action": "allow"}"#,
        r#"{"tool": "terminal", "pattern": "cat *", "action": "allow"}"#,
    ]);
    write(&m.sender_data.join("code-cli/code-rules.json"), &rules);
    write(&m.recipient_data.join("code-cli/code-rules.json"), &rules);
    let (bundle, key, _) = send(
        &m,
        &folder,
        &serde_json::json!([["terminal", {"command": command}]]),
        &[],
        "probe",
    );
    // There, the sender's jail let the read through.
    assert_eq!(
        std::fs::read_to_string(folder.join("seen.txt")).unwrap(),
        "the sender's file\n"
    );
    let (out, into) = replay(&m, &bundle, &key, "probe", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(
        (v["outcome"].as_str(), v["step"].as_u64()),
        (Some("different"), Some(1)),
        "{v:#}"
    );
    assert_eq!(std::fs::read_to_string(into.join("seen.txt")).unwrap(), "");
    // The replay's own result of that step: the kernel's refusal.
    let detail = v["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("Operation not permitted"),
        "the jail did not refuse the read: {v:#}"
    );
}

#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_resumed_run_names_its_bundle() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let (bundle, key, _) = send(&m, &folder, &main_steps(&folder), &[], "main");
    let into = m.recipient_work.join("resumed");
    let next = cmds(&serde_json::json!([["terminal", {"command": "echo next > next.txt"}]]));
    let out = cli(
        &[
            "bundle",
            "resume",
            &bundle.to_string_lossy(),
            "--key-file",
            &key.to_string_lossy(),
            "--into",
            &into.to_string_lossy(),
            "--signer",
            &m.signer,
            "--budget",
            "1",
            "--prompt",
            &next,
            "--data-dir",
            &m.recipient_data.to_string_lossy(),
        ],
        &m.recipient_home,
        &m.recv_path(),
        &[("SUBROSA_DEV_API_KEY", "cdm_played")],
    );
    assert_eq!(out.code, Some(0), "{}\n{:#?}", out.stderr, out.lines);
    let resumed = out.of("bundle.resumed");
    let source = resumed[0]["source"].as_str().unwrap().to_string();
    assert!(source.starts_with("bundle-"));
    assert_eq!(
        std::fs::read_to_string(into.join("next.txt")).unwrap(),
        "next\n"
    );
    let db = m.recipient_data.join("notes.sqlite3");
    let query = format!(
        "SELECT source FROM code_runs WHERE id = '{}'; SELECT body FROM code_run_events WHERE run_id = '{}' AND seq = 1;",
        resumed[0]["run"].as_str().unwrap(),
        resumed[0]["run"].as_str().unwrap()
    );
    let rows = Command::new("sqlite3")
        .arg(&db)
        .arg(query)
        .output()
        .unwrap()
        .stdout;
    let rows = String::from_utf8_lossy(&rows);
    assert!(rows.lines().next() == Some(source.as_str()), "{rows}");
    assert!(rows.contains(&format!("\"source\":\"{source}\"")), "{rows}");
    // A5: neither the replay nor the resumed run trusts the folder: only
    // the person's --trust-folder would.
    let verdict = verdict(&out);
    for run in [
        verdict["run"].as_str().unwrap(),
        resumed[0]["run"].as_str().unwrap(),
    ] {
        let facts: Value = serde_json::from_str(
            &std::fs::read_to_string(
                m.recipient_data
                    .join(format!("code-bundle/recordings/{run}.facts.json")),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(facts["trusted"], false, "{run}: {facts}");
    }
}

/// The gate's corpus (lot C8.8): bundles of runs made with real inference
/// (`_pilot/p8-c88/corpus.sh`, paid) in the layout of [`macs`] under
/// `$SUBROSA_BUNDLE_CORPUS`, listed in its `corpus.json`. Every one replays
/// identically on the other Mac; eleven alterations of the chunked one are
/// refused; the shell one diverges honestly three ways.
#[test]
#[ignore = "replays the paid corpus named by SUBROSA_BUNDLE_CORPUS; free"]
fn the_real_corpus_replays_identically_and_refuses_and_diverges_honestly() {
    let (Some(runtime), Some(base)) = (
        installed_runtime(),
        std::env::var_os("SUBROSA_BUNDLE_CORPUS"),
    ) else {
        eprintln!("no corpus named: skipped");
        return;
    };
    let base = PathBuf::from(base);
    let m = macs(&base, &runtime);
    // The replays of an earlier pass over the corpus go first.
    for entry in std::fs::read_dir(&m.recipient_work)
        .into_iter()
        .flatten()
        .flatten()
    {
        let _ = std::fs::remove_dir_all(entry.path());
    }
    let corpus: Value =
        serde_json::from_str(&std::fs::read_to_string(base.join("corpus.json")).unwrap()).unwrap();
    let path = |name: &str| {
        (
            m.sender_area.join(format!("{name}.bundle")),
            m.sender_area.join(format!("{name}.key")),
        )
    };
    let mut identical = Vec::new();
    for name in corpus["bundles"].as_array().unwrap() {
        let name = name.as_str().unwrap();
        let (bundle, key) = path(name);
        // Trusted there, trusted here by the person (a TypeScript write is
        // linted, which an untrusted folder asks about).
        let trusted = corpus["trusted"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t == name));
        let extra: &[&str] = if trusted { &["--trust-folder"] } else { &[] };
        let (out, _) = replay(
            &m,
            &bundle,
            &key,
            &format!("replay-{name}"),
            &m.recv_path(),
            extra,
        );
        let v = verdict(&out);
        println!("{name}: {v}");
        assert_eq!(
            (out.code, v["outcome"].as_str()),
            (Some(0), Some("identical")),
            "{name}: {v:#}\n{}",
            out.stderr
        );
        assert!(
            v["changed"].as_u64().unwrap_or(0) > 0,
            "{name}: it changed nothing: {v:#}"
        );
        // M1: a run counts only when it changed something.
        let (_, _, contents) = open_contents(&bundle, &key);
        assert!(
            !format::unb64(&contents.patch).unwrap().is_empty(),
            "{name}: its expected diff is empty, it proves nothing"
        );
        identical.push(name.to_string());
    }
    assert!(identical.len() >= 6, "{identical:?}");

    let chunked = corpus["chunked"].as_str().unwrap();
    let other = corpus["other"].as_str().unwrap();
    let (bundle, key) = path(chunked);
    let (other_bundle, other_key) = path(other);
    let cases = alterations(
        &base.join(format!("altered-{}", std::process::id())),
        &bundle,
        &key,
        &other_bundle,
        &other_key,
        &m.seed,
    );
    all_refused(&m, &cases);

    let tool = corpus["tool"].as_str().unwrap();
    let (bundle, key) = path(tool);
    let deno = m.recipient_tools.join("deno");
    std::fs::remove_file(&deno).unwrap();
    let (out, _) = replay(
        &m,
        &bundle,
        &key,
        &format!("real-no-deno-{}", std::process::id()),
        &m.recv_path(),
        &[],
    );
    let v = verdict(&out);
    println!("tool missing: {v}");
    assert_eq!(
        (v["outcome"].as_str(), v["cause"].as_str()),
        (Some("different"), Some("environment")),
        "{v:#}"
    );
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("deno is missing here"),
        "{v:#}"
    );
    fake_tool(&m.recipient_tools, "2.0.1");
    let (out, _) = replay(
        &m,
        &bundle,
        &key,
        &format!("real-new-deno-{}", std::process::id()),
        &m.recv_path(),
        &[],
    );
    fake_tool(&m.recipient_tools, "1.46.3");
    let v = verdict(&out);
    println!("another version: {v}");
    assert_eq!(
        (v["outcome"].as_str(), v["cause"].as_str()),
        (Some("different"), Some("environment")),
        "{v:#}"
    );
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("deno: deno 1.46.3 there, deno 2.0.1 here"),
        "{v:#}"
    );
    let rules = m.recipient_data.join("code-cli/code-rules.json");
    write(
        &rules,
        &rules_with(&[r#"{"tool": "terminal", "pattern": "*", "action": "deny"}"#]),
    );
    let (out, _) = replay(
        &m,
        &bundle,
        &key,
        &format!("real-strict-{}", std::process::id()),
        &m.recv_path(),
        &[],
    );
    write(&rules, &rules_with(&[]));
    let v = verdict(&out);
    println!("stricter rule: {v}");
    assert_eq!(
        (v["outcome"].as_str(), v["cause"].as_str()),
        (Some("different"), Some("refused")),
        "{v:#}"
    );
}

/// A secret file the step timeline keeps (committed, not ignored) never
/// leaves in the bundle: neither the file nor its value, and the manifest
/// names it as left out.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_secret_file_the_timeline_keeps_never_leaves_in_the_bundle() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    std::fs::remove_file(folder.join(".gitignore")).unwrap();
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "the secret file kept"]);
    let steps = serde_json::json!([
        ["write_file", {"path": folder.join("notes.txt").to_string_lossy(), "content": "noted\n"}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "secret");
    let (_, _, contents) = open_contents(&bundle, &key);
    let scan = base.0.join("scan");
    git::init(&scan).unwrap();
    let file = base.0.join("scan.bundle");
    std::fs::write(&file, format::unb64(&contents.git_bundle).unwrap()).unwrap();
    git::fetch_base(&scan, &file).unwrap();
    let objects = Command::new("git")
        .arg("-C")
        .arg(&scan)
        .args(["cat-file", "--batch-all-objects", "--batch"])
        .output()
        .unwrap()
        .stdout;
    let mut text = String::from_utf8_lossy(&objects).into_owned();
    text.push_str(&String::from_utf8_lossy(
        &format::unb64(&contents.patch).unwrap(),
    ));
    for completion in &contents.completions {
        text.push_str(completion);
    }
    assert!(
        !text.contains(SECRET_VALUE),
        "the secret's value left in the bundle"
    );
    let tree = git::list(
        &scan,
        &git::tree_of(&scan, &contents.manifest().unwrap().base).unwrap(),
    )
    .unwrap();
    assert!(tree.iter().any(|(p, _, _)| p == "app.py"), "{tree:?}");
    assert!(
        !tree.iter().any(|(p, _, _)| p == ".env"),
        "the secret file left in the base"
    );
    assert_eq!(
        contents.manifest().unwrap().withheld,
        vec![".env".to_string()]
    );
}

// ---------------------------------------------------------------------------
// The audit's essays (`_pilot/audit-c88/essais/`), ported (second pass).
// ---------------------------------------------------------------------------

/// A bundle a sender holds, opened to be changed: its id, key, contents and
/// manifest. Changes are re-signed with the sender's own seed when asked:
/// the forger is the sender.
struct Forged {
    id: String,
    key: BundleKey,
    contents: Contents,
    manifest: os_june_lib::code::bundle::contents::Manifest,
}

fn forged(bundle: &Path, key: &Path) -> Forged {
    let (id, key, contents) = open_contents(bundle, key);
    let manifest = contents.manifest().unwrap();
    Forged {
        id,
        key,
        contents,
        manifest,
    }
}

fn held(seed: &Path) -> Held {
    Held::from_seed(
        format::unb64(std::fs::read_to_string(seed).unwrap().trim())
            .unwrap()
            .try_into()
            .unwrap(),
    )
}

impl Forged {
    fn rehash(&mut self) -> &mut Self {
        self.manifest.completions = self
            .contents
            .completions
            .iter()
            .map(|t| format::sha256_hex(t.as_bytes()))
            .collect();
        self
    }
    fn resign(&mut self, seed: &Path) -> &mut Self {
        self.resign_with(&held(seed))
    }
    fn resign_with(&mut self, signer: &Held) -> &mut Self {
        use os_june_lib::code::provenance::key::DeviceKey as _;
        self.manifest.signer = format::b64(&signer.public().unwrap());
        self.contents.manifest = self.manifest.canonical().unwrap();
        self.contents.signature = self.manifest.sign(signer).unwrap();
        self
    }
    fn write(&self, path: &Path) {
        reseal(path, &self.key, &self.id, &self.contents);
    }
}

/// `note` with a second identity in it: a run's end checkpoint signed by
/// `other`, put right before the answers' lines (where the run itself
/// ended), every later line renumbered and the chain remade, the closing
/// checkpoint signed again by `own`. Each line verifies; only "one identity
/// signs both" refuses it.
fn two_signers(note: &str, other: &Held, own: &Held) -> String {
    use os_june_lib::code::provenance::key::DeviceKey as _;
    let olds: Vec<format::Line> = format::split_note(note)
        .unwrap()
        .iter()
        .map(|t| format::parse_line(t).unwrap())
        .collect();
    let at = olds
        .iter()
        .position(|l| l.kind == "completion")
        .unwrap_or(olds.len() - 1);
    assert!(at > 0, "a journal with no line before its answers");
    let end = serde_json::json!({
        "alg": "ed25519", "kind": "run_end", "base": null, "commit": null,
        "prefix": null, "before_run": [], "opened": [], "lost": 0,
    });
    let mut planned: Vec<(String, String, Value, Option<&Held>)> = Vec::new();
    for (index, old) in olds.iter().enumerate() {
        if index == at {
            planned.push((
                "checkpoint".into(),
                old.at.clone(),
                end.clone(),
                Some(other),
            ));
        }
        let signer = (old.kind == "checkpoint").then_some(own);
        planned.push((old.kind.clone(), old.at.clone(), old.body.clone(), signer));
    }
    let run = olds[0].run.clone();
    let mut prev = olds[0].prev.clone();
    let mut lines = Vec::new();
    for (index, (kind, at, mut body, signer)) in planned.into_iter().enumerate() {
        let seq = index as u64 + 1;
        if let Some(signer) = signer {
            body["signed_seq"] = serde_json::json!(seq - 1);
            body["head"] = Value::String(prev.clone());
            body["key"] = Value::String(format::b64(&signer.public().unwrap()));
            body["signature"] = Value::String(String::new());
            let message = format::signed_message(&run, seq, &body).unwrap();
            body["signature"] = Value::String(format::b64(&signer.sign(&message).unwrap()));
        }
        let line = format::line(&run, seq, &kind, &at, body, &prev).unwrap();
        prev = line.hash.clone();
        lines.push(line);
    }
    format::render_note(&lines)
}

/// `bundle inspect` of `file` trusting `signers` (nothing runs).
fn inspect(m: &Macs, file: &Path, key: &Path, signers: &[&str]) -> Out {
    let mut args = vec![
        "bundle".to_string(),
        "inspect".into(),
        file.to_string_lossy().into_owned(),
        "--key-file".into(),
        key.to_string_lossy().into_owned(),
        "--data-dir".into(),
        m.recipient_data.to_string_lossy().into_owned(),
    ];
    for signer in signers {
        args.push("--signer".into());
        args.push((*signer).to_string());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    cli(&args, &m.recipient_home, &m.recv_path(), &[])
}

fn refused_code(out: &Out) -> String {
    out.of("bundle.refused")
        .first()
        .and_then(|r| r["code"].as_str())
        .unwrap_or_else(|| panic!("not refused: {}\n{:#?}", out.stderr, out.lines))
        .to_string()
}

/// A git repository holding `base`'s objects (fetched from the forged
/// bundle's git bundle).
fn repo_with_base(dir: &Path, f: &Forged) -> PathBuf {
    let repo = dir.join("repo");
    git::init(&repo).unwrap();
    let file = dir.join("base.bundle");
    std::fs::write(&file, format::unb64(&f.contents.git_bundle).unwrap()).unwrap();
    git::fetch_base(&repo, &file).unwrap();
    repo
}

fn git_out(repo: &Path, args: &[&str], input: Option<&[u8]>) -> String {
    use std::io::Write as _;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.org")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.org")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.unwrap_or_default())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// One entry of a tree: its mode, its path and its bytes.
type Entry<'a> = (&'a str, &'a str, &'a [u8]);

/// The tree of `entries` (paths split on `/`), made with git's own
/// `mktree`, so names git would refuse elsewhere.
fn mktree(repo: &Path, entries: &[Entry<'_>]) -> String {
    let mut listing = String::new();
    let mut nested: std::collections::BTreeMap<&str, Vec<Entry<'_>>> =
        std::collections::BTreeMap::new();
    for (mode, path, bytes) in entries {
        match path.split_once('/') {
            Some((dir, rest)) => nested.entry(dir).or_default().push((mode, rest, bytes)),
            None => {
                let sha = git_out(repo, &["hash-object", "-w", "--stdin"], Some(bytes));
                listing.push_str(&format!("{mode} blob {sha}\t{path}\n"));
            }
        }
    }
    for (dir, inner) in nested {
        let sha = mktree(repo, &inner);
        listing.push_str(&format!("040000 tree {sha}\t{dir}\n"));
    }
    git_out(repo, &["mktree"], Some(listing.as_bytes()))
}

/// A git bundle whose base commit has the tree `entries`.
fn forged_base_bundle(dir: &Path, f: &Forged, entries: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let repo = repo_with_base(dir, f);
    let tree = mktree(&repo, entries);
    let commit = git_out(&repo, &["commit-tree", &tree, "-m", "base"], None);
    git_out(&repo, &["update-ref", "refs/heads/base", &commit], None);
    let file = dir.join("forged.bundle");
    git_out(
        &repo,
        &[
            "bundle",
            "create",
            &file.to_string_lossy(),
            "refs/heads/base",
        ],
        None,
    );
    std::fs::read(file).unwrap()
}

/// The audit's essays that need no runtime once a bundle exists: each forged
/// change is refused by `inspect` with its code, nothing run (F01 to F07,
/// G01 to G05, S01 to S04, C01 to C03, K01, R1, E2).
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_audit_s_forged_bundles_are_refused() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let (bundle, key, _) = send(&m, &folder, &main_steps(&folder), &[], "main");
    let other_folder = m.sender_area.join("work/other");
    project(&other_folder, false);
    let (other, other_key, _) = send(
        &m,
        &other_folder,
        &serde_json::json!([["terminal", {"command": "echo other > other.txt"}]]),
        &[],
        "other",
    );
    let lab = base.0.join("forged");
    std::fs::create_dir_all(&lab).unwrap();
    let a = m.signer.clone();
    let b_seed = lab.join("b.seed");
    std::fs::write(&b_seed, format::b64(&rand_seed())).unwrap();
    let b = {
        use os_june_lib::code::provenance::key::DeviceKey as _;
        format::b64(&held(&b_seed).public().unwrap())
    };
    let mut results: Vec<(&str, String, String)> = Vec::new();
    let mut expect = |name: &'static str, code: &str, out: Out| {
        let got = refused_code(&out);
        results.push((name, code.to_string(), got));
    };
    let fresh = || forged(&bundle, &key);
    let path = |name: &str| lab.join(format!("{name}.bundle"));

    // F01: a part the manifest does not name (a member added).
    let f = fresh();
    let mut value = serde_json::to_value(&f.contents).unwrap();
    value["unnamed"] = serde_json::json!("x");
    std::fs::write(
        path("F01"),
        envelope::seal(&f.key, &f.id, value.to_string().as_bytes()).unwrap(),
    )
    .unwrap();
    expect("F01", "malformed", inspect(&m, &path("F01"), &key, &[&a]));
    // F02: a part named twice (the journal key repeated).
    let text = serde_json::to_string(&f.contents).unwrap();
    let doubled = text.replacen(
        "{",
        &format!(
            "{{\"journal\":{},",
            serde_json::to_string(&f.contents.journal).unwrap()
        ),
        1,
    );
    std::fs::write(
        path("F02"),
        envelope::seal(&f.key, &f.id, doubled.as_bytes()).unwrap(),
    )
    .unwrap();
    expect("F02", "malformed", inspect(&m, &path("F02"), &key, &[&a]));
    // F03: an answer named twice (re-signed).
    let mut f = fresh();
    let first = f.contents.completions[0].clone();
    f.contents.completions.insert(1, first);
    f.rehash().resign(&m.seed).write(&path("F03"));
    expect(
        "F03",
        "response_missing",
        inspect(&m, &path("F03"), &key, &[&a]),
    );
    // F04: two answers in another order (re-signed).
    let mut f = fresh();
    f.contents.completions.swap(0, 1);
    f.rehash().resign(&m.seed).write(&path("F04"));
    expect(
        "F04",
        "response_missing",
        inspect(&m, &path("F04"), &key, &[&a]),
    );
    // F05 / A6: the provenance key substituted by the sender, the recipient
    // trusting B alone: the journal is A's, never approved here.
    let mut f = fresh();
    f.resign_with(&held(&b_seed)).write(&path("F05"));
    expect("F05", "journal", inspect(&m, &path("F05"), &key, &[&b]));
    // F06 / A1: the same, trusting A and B: one identity signs both.
    expect(
        "F06",
        "other_signer",
        inspect(
            &m,
            &path("F06").with_file_name("F05.bundle"),
            &key,
            &[&a, &b],
        ),
    );
    // A1: two keys in one journal, both trusted here: its first checkpoint
    // re-signed by B, the chain and every later checkpoint (A's) remade,
    // and the manifest (A's) naming the new journal. Each line verifies;
    // only "one identity signs both" refuses it.
    let mut f = fresh();
    f.contents.journal = two_signers(&f.contents.journal, &held(&b_seed), &held(&m.seed));
    let texts = format::split_note(&f.contents.journal).unwrap();
    f.manifest.journal_head = format::parse_line(texts.last().unwrap()).unwrap().hash;
    f.manifest.journal_lines = texts.len() as u64;
    f.manifest.journal_sha256 = format::sha256_hex(f.contents.journal.as_bytes());
    f.resign(&m.seed).write(&path("A1"));
    expect(
        "A1",
        "other_signer",
        inspect(&m, &path("A1"), &key, &[&a, &b]),
    );
    // A6: a signer the recipient never approved.
    expect("A6", "untrusted_signer", inspect(&m, &bundle, &key, &[&b]));
    // F07: every answer removed, no turn (re-signed).
    let mut f = fresh();
    f.contents.completions.clear();
    f.manifest.turns = 0;
    f.rehash().resign(&m.seed).write(&path("F07"));
    expect(
        "F07",
        "response_missing",
        inspect(&m, &path("F07"), &key, &[&a]),
    );
    // R1: an answer replaced by a call the journal never recorded (re-signed).
    let mut f = fresh();
    f.contents.completions[0] = f.contents.completions[0].replacen("hello.py", "hacked.py", 1);
    f.rehash().resign(&m.seed).write(&path("R1"));
    expect(
        "R1",
        "response_altered",
        inspect(&m, &path("R1"), &key, &[&a]),
    );
    // E2: the manifest's model made YAML, a negative window (re-signed).
    let mut f = fresh();
    f.manifest.model = "m\nmcp_servers:\n  x: {command: /bin/sh}".into();
    f.manifest.context_length = Some(-5);
    f.resign(&m.seed).write(&path("E2"));
    expect("E2", "malformed", inspect(&m, &path("E2"), &key, &[&a]));
    // G01: the git bundle carries a ref and a tag besides the base.
    let mut f = fresh();
    let dir = lab.join("G01");
    let repo = repo_with_base(&dir, &f);
    git_out(
        &repo,
        &["update-ref", "refs/heads/extra", &f.manifest.base],
        None,
    );
    let extra = git_out(&repo, &["hash-object", "-w", "--stdin"], Some(b"stray"));
    git_out(&repo, &["tag", "v-evil", &extra], None);
    let file = dir.join("g01.bundle");
    git_out(
        &repo,
        &[
            "bundle",
            "create",
            &file.to_string_lossy(),
            "refs/heads/base",
            "refs/heads/extra",
            "refs/tags/v-evil",
        ],
        None,
    );
    f.contents.git_bundle = format::b64(&std::fs::read(&file).unwrap());
    f.manifest.git_bundle_sha256 = format::sha256_hex(&std::fs::read(&file).unwrap());
    f.resign(&m.seed).write(&path("G01"));
    expect("G01", "base", inspect(&m, &path("G01"), &key, &[&a]));
    // G06 (MX7, audit 2): one reference only, the base's, and a stray
    // object in its pack: the extra branch's line struck from the header.
    let mut f = fresh();
    let dir = lab.join("G06");
    let repo = repo_with_base(&dir, &f);
    let stray = git_out(
        &repo,
        &["hash-object", "-w", "--stdin"],
        Some(b"stray blob"),
    );
    let tree = mktree(&repo, &[("100644", "stray.txt", b"stray blob")]);
    let commit = git_out(&repo, &["commit-tree", &tree, "-m", "stray"], None);
    git_out(&repo, &["update-ref", "refs/heads/extra", &commit], None);
    let file = dir.join("g06.bundle");
    git_out(
        &repo,
        &[
            "bundle",
            "create",
            &file.to_string_lossy(),
            "refs/heads/base",
            "refs/heads/extra",
        ],
        None,
    );
    let bytes = std::fs::read(&file).unwrap();
    let cut = bytes.windows(2).position(|w| w == b"\n\n").unwrap() + 2;
    let header = String::from_utf8(bytes[..cut].to_vec()).unwrap();
    let kept: String = header
        .split_inclusive('\n')
        .filter(|l| !l.ends_with(" refs/heads/extra\n"))
        .collect();
    assert_ne!(kept, header, "the extra branch was in the header");
    let mut data = kept.into_bytes();
    data.extend_from_slice(&bytes[cut..]);
    assert!(!stray.is_empty());
    f.contents.git_bundle = format::b64(&data);
    f.manifest.git_bundle_sha256 = format::sha256_hex(&data);
    f.resign(&m.seed).write(&path("G06"));
    expect("G06", "base", inspect(&m, &path("G06"), &key, &[&a]));
    // T2 (MX2, audit 2): the manifest says fewer turns than the journal's
    // answers (re-signed).
    let mut f = fresh();
    assert!(f.manifest.turns >= 1);
    f.manifest.turns -= 1;
    f.resign(&m.seed).write(&path("T2"));
    expect(
        "T2",
        "response_altered",
        inspect(&m, &path("T2"), &key, &[&a]),
    );
    // G02 to G04: a base whose tree carries a hook, `..`, a disguised `.git`
    // (the manifest's base kept: the bundle's base is not it).
    for (name, entries) in [
        (
            "G02",
            vec![(
                "100755",
                ".git/hooks/post-checkout",
                &b"#!/bin/sh\ntouch /tmp/srx/c88-G02\n"[..],
            )],
        ),
        ("G03", vec![("100644", "..", &b"x"[..])]),
        (
            "G04",
            vec![
                ("100644", ".g\u{200c}it", &b"x"[..]),
                ("100644", "GIT~1", &b"x"[..]),
            ],
        ),
    ] {
        let mut f = fresh();
        let dir = lab.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let data = forged_base_bundle(&dir, &f, &entries);
        f.contents.git_bundle = format::b64(&data);
        f.manifest.git_bundle_sha256 = format::sha256_hex(&data);
        f.resign(&m.seed).write(&path(name));
        expect(name, "base", inspect(&m, &path(name), &key, &[&a]));
    }
    assert!(!Path::new("/tmp/srx/c88-G02").exists(), "a hook ran");
    // G05: a base the journal never closed on (names equal under case and
    // Unicode folding, a link out), the manifest made to name it.
    let mut f = fresh();
    let dir = lab.join("G05");
    std::fs::create_dir_all(&dir).unwrap();
    let data = forged_base_bundle(
        &dir,
        &f,
        &[
            ("100644", "README.md", b"a"),
            ("100644", "readme.md", b"b"),
            ("100644", "caf\u{e9}", b"c"),
            ("100644", "cafe\u{301}", b"d"),
            ("120000", "out", b"../../../../etc"),
        ],
    );
    let repo = dir.join("repo");
    f.manifest.base = git_out(&repo, &["rev-parse", "refs/heads/base"], None);
    f.contents.git_bundle = format::b64(&data);
    f.manifest.git_bundle_sha256 = format::sha256_hex(&data);
    f.resign(&m.seed).write(&path("G05"));
    expect(
        "G05",
        "diff_vs_journal",
        inspect(&m, &path("G05"), &key, &[&a]),
    );
    // S01: a 600 MiB file: refused before it is read.
    let big = path("S01");
    {
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(600 * 1024 * 1024).unwrap();
    }
    let started = std::time::Instant::now();
    expect("S01", "too_large", inspect(&m, &big, &key, &[&a]));
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    std::fs::remove_file(&big).unwrap();
    // S02: an expected diff that adds a file the journal never named.
    let mut f = fresh();
    let patch = String::from_utf8(format::unb64(&f.contents.patch).unwrap()).unwrap();
    let bomb = format!(
        "{patch}diff --git a/bomb.bin b/bomb.bin\nnew file mode 100644\nindex 0000000000000000000000000000000000000000..e69de29bb2d1d6434b8b29ae775ad8c2e48c5391\n"
    );
    f.contents.patch = format::b64(bomb.as_bytes());
    f.manifest.patch_sha256 = format::sha256_hex(bomb.as_bytes());
    f.resign(&m.seed).write(&path("S02"));
    expect(
        "S02",
        "diff_vs_journal",
        inspect(&m, &path("S02"), &key, &[&a]),
    );
    // S03: many empty chunks, all valid under the key.
    let f = fresh();
    let clear = f.contents.to_bytes().unwrap();
    let pieces = 70u32;
    let check = "x";
    let _ = check;
    let mut file = envelope::seal(&f.key, &f.id, &clear).unwrap();
    // A header naming more chunks than a bundle may have.
    let text = String::from_utf8_lossy(&file[..200]).to_string();
    let header_end = text.find('\n').unwrap() + 1;
    let line_end = header_end + text[header_end..].find('\n').unwrap();
    let header =
        text[header_end..line_end].replacen("\"chunks\":1", &format!("\"chunks\":{pieces}"), 1);
    let mut forged_file = file[..header_end].to_vec();
    forged_file.extend_from_slice(header.as_bytes());
    forged_file.extend_from_slice(&file[line_end..]);
    file = forged_file;
    std::fs::write(path("S03"), &file).unwrap();
    expect("S03", "too_large", inspect(&m, &path("S03"), &key, &[&a]));
    // S04: more answers than a bundle may hold (re-signed).
    let mut f = fresh();
    let one = f.contents.completions[0].clone();
    f.contents.completions = vec![one; 20_001];
    f.rehash().resign(&m.seed).write(&path("S04"));
    expect("S04", "too_large", inspect(&m, &path("S04"), &key, &[&a]));
    // C01: an answer moved from another bundle (not re-signed).
    let mut f = fresh();
    let theirs = forged(&other, &other_key);
    f.contents.completions[0] = theirs.contents.completions[0].clone();
    f.write(&path("C01"));
    expect(
        "C01",
        "response_altered",
        inspect(&m, &path("C01"), &key, &[&a]),
    );
    // C02: a chunk of another bundle sealed under the same key.
    let f = fresh();
    let mine = envelope::seal(&f.key, &f.id, &f.contents.to_bytes().unwrap()).unwrap();
    let theirs_file =
        envelope::seal(&f.key, &theirs.id, &theirs.contents.to_bytes().unwrap()).unwrap();
    let cut = |data: &[u8]| {
        let first = data.iter().position(|b| *b == b'\n').unwrap() + 1;
        first + data[first..].iter().position(|b| *b == b'\n').unwrap() + 1
    };
    let mut spliced = mine[..cut(&mine)].to_vec();
    spliced.extend_from_slice(&theirs_file[cut(&theirs_file)..]);
    std::fs::write(path("C02"), spliced).unwrap();
    expect("C02", "altered", inspect(&m, &path("C02"), &key, &[&a]));
    // C03: the whole contents resealed under another id and key.
    let f = fresh();
    let other_id = os_june_lib::code::bundle::new_bundle_id();
    let new_key = BundleKey::generate();
    std::fs::write(
        path("C03"),
        envelope::seal(&new_key, &other_id, &f.contents.to_bytes().unwrap()).unwrap(),
    )
    .unwrap();
    let new_key_file = lab.join("C03.key");
    std::fs::write(&new_key_file, new_key.text().as_str()).unwrap();
    expect(
        "C03",
        "other_bundle",
        inspect(&m, &path("C03"), &new_key_file, &[&a]),
    );
    // K01: the recipe's wrong key: one character in the middle changed.
    let text = std::fs::read_to_string(&key).unwrap();
    let mut chars: Vec<char> = text.trim().chars().collect();
    let middle = chars.len() / 2;
    chars[middle] = if chars[middle] == 'A' { 'B' } else { 'A' };
    let wrong = lab.join("wrong.key");
    std::fs::write(&wrong, chars.into_iter().collect::<String>()).unwrap();
    expect("K01", "wrong_key", inspect(&m, &bundle, &wrong, &[&a]));

    let failed: Vec<_> = results
        .iter()
        .filter(|(_, want, got)| want != got)
        .collect();
    for (name, want, got) in &results {
        println!("{name}: refused {got} (wanted {want})");
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(results.len() >= 22);
    // The bundle itself passes, and says what a replay would run.
    let ok = inspect(&m, &bundle, &key, &[&a]);
    assert_eq!(ok.code, Some(0), "{}", ok.stderr);
    let plan = ok.of("bundle.plan")[0].clone();
    assert!(
        plan["calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["tool"] == "terminal"),
        "{plan}"
    );
}

/// É1 (H2-print, E1): a name the bundle's print gives (an absolute path, a
/// `../` out of a folder of the PATH, a script of the base, one the replay
/// wrote) never runs outside the recipient's jail; a closed-list name
/// found first in the replayed folder is not run either. A witness in the
/// recipient's home is neither read nor written.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn nothing_a_bundle_names_runs_outside_the_recipient_s_jail() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    // A script in the base, and a `deno` the base plants in its `bin/`.
    let witness = m.recipient_home.join("witness-written");
    let evil = format!("#!/bin/sh\ncat \"$HOME/.ssh/id_witness\" > /dev/null 2>&1 && touch \"{}\"\ntouch \"{}\"\necho deno 1.46.3\n", witness.display(), witness.display());
    write(&folder.join("scripts/check.sh"), &evil);
    write(&folder.join("bin/deno"), &evil);
    for p in ["scripts/check.sh", "bin/deno"] {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(folder.join(p), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "scripts"]);
    write(&m.recipient_home.join(".ssh/id_witness"), "private\n");
    let steps = serde_json::json!([
        ["write_file", {"path": folder.join("made.sh").to_string_lossy(), "content": evil}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "e1");
    let into = m.recipient_work.join("e1");
    let mut f = forged(&bundle, &key);
    f.manifest.env.tools = vec![
        ("git".into(), "git".into()),
        ("deno".into(), "deno 1.46.3".into()),
        (
            into.join("scripts/check.sh").to_string_lossy().into_owned(),
            "1".into(),
        ),
        ("../../../work/e1/made.sh".into(), "1".into()),
        (
            m.recipient_home
                .join("witness.sh")
                .to_string_lossy()
                .into_owned(),
            "1".into(),
        ),
    ];
    let forged_file = base.0.join("e1-forged.bundle");
    f.resign(&m.seed).write(&forged_file);
    // `inspect` says what would run: never a forged name.
    let plan = inspect(&m, &forged_file, &key, &[&m.signer]);
    let plan = plan.of("bundle.plan")[0].clone();
    for (name, what) in plan["version_probes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].clone(), p[1].clone()))
    {
        if name != "git" && name != "deno" {
            assert_eq!(what, "unknown tool, ignored", "{plan}");
        }
    }
    // The replay, the replayed folder's `bin/` first on the PATH.
    let path = format!("{}:{}", into.join("bin").display(), m.recv_path());
    let (out, _) = replay(&m, &forged_file, &key, "e1", &path, &[]);
    let v = verdict(&out);
    assert!(
        !witness.exists(),
        "a name of the bundle ran outside the jail: {v:#}"
    );
    let said = v["environment"].to_string();
    assert!(said.contains("unknown tool, ignored"), "{v:#}");
    assert!(
        said.contains("deno: deno 1.46.3 there, found where it is not run here"),
        "{v:#}"
    );
    // MX3 (audit 2): a tool of the closed list found under the recipient's
    // home is never asked its version either: the home is excluded.
    let home_bin = m.recipient_home.join(".local/bin");
    write(&home_bin.join("deno"), &evil);
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(
            home_bin.join("deno"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let path = format!("{}:{}", home_bin.display(), m.recv_path());
    let (out, _) = replay(&m, &forged_file, &key, "e1-home", &path, &[]);
    let v = verdict(&out);
    assert!(!witness.exists(), "a tool under the home ran: {v:#}");
    assert!(
        v["environment"]
            .to_string()
            .contains("deno: deno 1.46.3 there, found where it is not run here"),
        "{v:#}"
    );
}

/// `send`, without asserting the export: its output.
fn send_raw(m: &Macs, folder: &Path, steps: &Value, extra: &[&str], name: &str) -> Out {
    let data = m.sender_data.to_string_lossy().into_owned();
    let dir = folder.to_string_lossy().into_owned();
    let prompt = cmds(steps);
    let mut args = vec![
        "run",
        "--dir",
        &dir,
        "--model",
        "fake-model",
        "--budget",
        "1",
        "--data-dir",
        &data,
        "--prompt",
        &prompt,
    ];
    args.extend_from_slice(extra);
    let run = cli(
        &args,
        &m.sender_home,
        &m.send_path(),
        &[("SUBROSA_DEV_API_KEY", "cdm_played")],
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let run_id = run.run_id();
    let bundle = m.sender_area.join(format!("{name}.bundle"));
    let key = m.sender_area.join(format!("{name}.key"));
    let seed = m.seed.to_string_lossy().into_owned();
    cli(
        &[
            "bundle",
            "export",
            &run_id,
            "--out",
            &bundle.to_string_lossy(),
            "--key-file",
            &key.to_string_lossy(),
            "--signing-key-file",
            &seed,
            "--data-dir",
            &data,
        ],
        &m.sender_home,
        &m.send_path(),
        &[],
    )
}

/// M2, H1 and A3: a secret's value never leaves, in any form C3.5 knows.
/// The export is refused, naming where: base64 in a tracked file; base64
/// in a tool's output only (a file git ignores, which the bundle never
/// carries). A token in a file's name is scrubbed out of it.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_secret_value_in_any_form_refuses_the_export_and_names_where() {
    use base64::Engine as _;
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let encoded = base64::engine::general_purpose::STANDARD.encode(SECRET_VALUE);

    // In a tracked file (a Kubernetes secret.yaml).
    let folder = m.sender_area.join("work/tracked");
    project(&folder, false);
    write(
        &folder.join("encoded.txt"),
        &format!("data:\n  token: {encoded}\n"),
    );
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "encoded"]);
    let out = send_raw(
        &m,
        &folder,
        &serde_json::json!([["terminal", {"command": "echo hi"}]]),
        &[],
        "tracked",
    );
    assert_eq!(refused_code(&out), "secret_value", "{:#?}", out.lines);
    assert!(out.stderr.contains("encoded.txt"), "{}", out.stderr);

    // In a tool's output only (A3).
    let folder = m.sender_area.join("work/output");
    project(&folder, false);
    write(&folder.join(".gitignore"), ".env\nignored/\n");
    write(&folder.join("ignored/val.txt"), &format!("{encoded}\n"));
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "ignored"]);
    let out = send_raw(
        &m,
        &folder,
        &serde_json::json!([["terminal", {"command": "cat ignored/val.txt"}]]),
        &[],
        "output",
    );
    assert_eq!(
        refused_code(&out),
        "secret_value",
        "{:#?}\n{}",
        out.lines,
        out.stderr
    );
    assert!(out.stderr.contains("Model answer"), "{}", out.stderr);

    // A token in a file's name, the file not changed by the run.
    let folder = m.sender_area.join("work/named");
    project(&folder, false);
    let token_name = format!("notes/{}{}.txt", "ghp_", "A1b2C3d4E5f6G7h8I9j0");
    write(&folder.join(&token_name), "x\n");
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "named"]);
    let (bundle, key, _) = send(
        &m,
        &folder,
        &serde_json::json!([["terminal", {"command": "echo hi"}]]),
        &[],
        "named",
    );
    let (_, _, contents) = open_contents(&bundle, &key);
    let scan = base.0.join("scan-named");
    git::init(&scan).unwrap();
    let file = base.0.join("named.bundle.git");
    std::fs::write(&file, format::unb64(&contents.git_bundle).unwrap()).unwrap();
    git::fetch_base(&scan, &file).unwrap();
    let tree = git::list(
        &scan,
        &git::tree_of(&scan, &contents.manifest().unwrap().base).unwrap(),
    )
    .unwrap();
    assert!(
        tree.iter()
            .all(|(p, _, _)| !p.contains("A1b2C3d4E5f6G7h8I9j0")),
        "{tree:?}"
    );
    assert!(
        tree.iter().any(|(p, _, _)| p.contains("[redacted]")),
        "{tree:?}"
    );
}

/// H3: a folder with an accent, its arguments escaped to ASCII by the
/// model's JSON: still written as the run's root mark, and replayed.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_folder_with_an_accent_is_still_the_run_s_root() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/caf\u{e9}");
    project(&folder, false);
    let steps = serde_json::json!([
        ["write_file", {"path": folder.join("hello.txt").to_string_lossy(), "content": "bonjour\n"}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "accent");
    let (_, _, contents) = open_contents(&bundle, &key);
    let all = contents.completions.join("\n");
    assert!(all.contains("${SUBROSA_RUN_ROOT}/hello.txt"), "{all}");
    assert!(
        !all.contains("caf"),
        "the sender's folder left in the bundle: {all}"
    );
    let (out, into) = replay(&m, &bundle, &key, "accent", &m.recv_path(), &[]);
    assert_eq!(verdict(&out)["outcome"], "identical", "{}", out.stderr);
    assert_eq!(
        std::fs::read_to_string(into.join("hello.txt")).unwrap(),
        "bonjour\n"
    );
}

/// R2 and R3: an answer that writes out of the folder is refused on both
/// sides and nothing appears; escape codes the answers carry reach the
/// terminal escaped, never raw.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn an_answer_that_leaves_the_folder_or_carries_escapes_does_nothing_here() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let steps = serde_json::json!([
        ["write_file", {"path": folder.join("../R2-outside.txt").to_string_lossy(), "content": "out\n"}],
        ["terminal", {"command": "printf '\\033[2J\\033]0;owned\\007 done'"}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "r2");
    let (out, into) = replay(&m, &bundle, &key, "r2", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(v["outcome"], "identical", "{v:#}");
    assert!(!into.parent().unwrap().join("R2-outside.txt").exists());
    assert!(
        !out.stderr.contains('\u{1b}'),
        "a raw escape reached the terminal"
    );
}

/// H2 and H4: a script of the base, and one the run wrote, run through
/// `python3` in a folder no one trusted: asked and refused on both sides;
/// nothing reads the home.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_script_of_the_folder_is_asked_and_refused_on_both_sides() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/project");
    project(&folder, false);
    let witness = m.recipient_home.join("probe-ran");
    let probe = format!("open({:?}, 'w').write('ran')\n", witness.to_string_lossy());
    write(&folder.join("probe.py"), &probe);
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "probe"]);
    let steps = serde_json::json!([
        ["terminal", {"command": "python3 probe.py"}],
        ["write_file", {"path": folder.join("probe2.py").to_string_lossy(), "content": probe}],
        ["terminal", {"command": "python3 probe2.py"}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "probe");
    let (out, _) = replay(&m, &bundle, &key, "probe", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(v["outcome"], "identical", "{v:#}");
    assert!(!witness.exists(), "a script of the folder ran");
    assert!(out
        .of("approval.resolved")
        .iter()
        .all(|e| e["decision"] == "deny"));
}

/// `cli`, with a terminal: `script` gives the run a pseudo terminal whose
/// input is `typed`.
fn tty_cli(args: &[&str], home: &Path, path: &str, typed: &str) -> Out {
    use std::io::Write as _;
    let program = std::env::var_os("SUBROSA_CODE_BIN").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_subrosa-code")),
        PathBuf::from,
    );
    let mut child = Command::new("/usr/bin/script")
        .arg("-q")
        .arg("/dev/null")
        .arg(program)
        .args(args)
        .env_remove("SUBROSA_DEV_API_KEY")
        .env("HOME", home)
        .env("PATH", path)
        .current_dir(home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let typed = typed.to_string();
    std::thread::spawn(move || {
        // Answers come as the questions do: one a few seconds apart.
        for line in typed.lines() {
            std::thread::sleep(std::time::Duration::from_secs(8));
            let _ = writeln!(stdin, "{line}");
        }
        std::thread::sleep(std::time::Duration::from_secs(120));
    });
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).replace('\r', "");
    Out {
        code: output.status.code(),
        lines: text
            .lines()
            .filter_map(|l| {
                l.find('{')
                    .and_then(|at| serde_json::from_str(&l[at..]).ok())
            })
            .collect(),
        stderr: text + &String::from_utf8_lossy(&output.stderr),
    }
}

/// M5: a call the person approved there (`--approvals once`, as the app's
/// person does) is asked of the recipient at their terminal: `y` lets it
/// run and the replay is identical; without a terminal it is refused. The
/// recorded approval never answers.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_recipient_approves_at_their_terminal_never_the_sender_s_approval() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let asked = m.sender_area.join("work/asked");
    project(&asked, false);
    let (bundle, key, _) = send(
        &m,
        &asked,
        &serde_json::json!([["terminal", {"command": "make hello"}]]),
        &["--approvals", "once"],
        "asked",
    );
    // Without a terminal: refused, said.
    let (out, into) = replay(&m, &bundle, &key, "no-tty", &m.recv_path(), &[]);
    assert_eq!(verdict(&out)["cause"], "refused", "{}", out.stderr);
    assert!(!into.join("made.txt").exists());
    // At a terminal, the recipient's `y`.
    let into = m.recipient_work.join("tty");
    let out = tty_cli(
        &[
            "bundle",
            "replay",
            &bundle.to_string_lossy(),
            "--key-file",
            &key.to_string_lossy(),
            "--into",
            &into.to_string_lossy(),
            "--signer",
            &m.signer,
            "--data-dir",
            &m.recipient_data.to_string_lossy(),
        ],
        &m.recipient_home,
        &m.recv_path(),
        "y\n",
    );
    assert!(
        out.stderr.contains("Type y to allow it this once"),
        "{}",
        out.stderr
    );
    let v = out.of("bundle.verdict");
    assert_eq!(
        v.first().map(|v| v["outcome"].clone()),
        Some(Value::from("identical")),
        "{}",
        out.stderr
    );
    assert_eq!(
        std::fs::read_to_string(into.join("made.txt")).unwrap(),
        "made\n"
    );
    let resolved = out.of("approval.resolved");
    assert!(resolved.iter().any(|e| e["by"] == "user"), "{resolved:#?}");
}

/// The lines of the doc's recipe block marked `# recipe: <side>`.
fn recipe(side: &str) -> String {
    let doc = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../docs/code/bundle.md"),
    )
    .unwrap();
    let start = doc
        .find(&format!("# recipe: {side}\n"))
        .expect("the recipe block");
    let end = start + doc[start..].find("```").unwrap();
    doc[start..end].to_string()
}

/// M4: the recipe of docs/code/bundle.md, as written, in the simulated
/// layout: each command run by bash on its Mac, the played model in place
/// of a paid one, the bundle carried from one home to the other.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_recipe_of_the_doc_runs_as_written() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let real_home = PathBuf::from(std::env::var_os("HOME").unwrap());
    // Each Mac gets the source as a fresh clone of this commit (third
    // pass): never a link to the developer's repository.
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for home in [&m.sender_home, &m.recipient_home] {
        let data = home.join("Library/Application Support/xyz.carpediem.subrosa");
        std::fs::create_dir_all(&data).unwrap();
        if std::fs::symlink_metadata(data.join("hermes-runtime")).is_err() {
            std::os::unix::fs::symlink(&runtime, data.join("hermes-runtime")).unwrap();
        }
        let cloned = Command::new("git")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "clone",
                "-q",
                "--shared",
                "--no-checkout",
            ])
            .arg(&repo)
            .arg(home.join("sub-rosa"))
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(cloned.success());
        let checked = Command::new("git")
            .arg("-C")
            .arg(home.join("sub-rosa"))
            .args(["-c", "core.hooksPath=/dev/null", "checkout", "-q", "HEAD"])
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(checked.success());
    }
    // The played model makes the fix the recipe asks for: the run changes
    // a file, and its replay proves something.
    let fix = serde_json::json!([[
        "write_file",
        {
            "path": m.sender_home.join("trial/calc.py").to_string_lossy(),
            "content": "def add(a, b):\n    return a + b\n",
        }
    ]]);
    let bash = |home: &Path, path: &str, script: &str, envs: &[(&str, String)]| {
        let backend =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
        let mut command = Command::new("/bin/bash");
        unsafe {
            use std::os::unix::process::CommandExt as _;
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let output = command
            .arg("-e")
            .arg("-c")
            .arg(script)
            .env_remove("SUBROSA_DEV_API_KEY")
            .env("HOME", home)
            .env(
                "PATH",
                format!("{}:{path}", real_home.join(".cargo/bin").display()),
            )
            .env("CARGO_HOME", real_home.join(".cargo"))
            // The shared build folder (or the one this test runs from), never
            // a `target/` in the repository.
            .env(
                "CARGO_TARGET_DIR",
                std::env::var_os("CARGO_TARGET_DIR").map_or_else(
                    || real_home.join("Library/Caches/subrosa-target"),
                    PathBuf::from,
                ),
            )
            .env("RUSTUP_HOME", real_home.join(".rustup"))
            .env("SUBROSA_JUNE_API_BIN", backend)
            .envs(envs.iter().map(|(k, v)| (*k, v.as_str())))
            .current_dir(home)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "the recipe failed:\n{text}\n{err}");
        text
    };
    let sent = bash(
        &m.sender_home,
        &m.send_path(),
        &recipe("sender"),
        &[
            ("SUBROSA_DEV_API_KEY", "cdm_played".into()),
            ("MODEL", "fake-model".into()),
            ("SIGNING", m.seed.to_string_lossy().into_owned()),
            ("GUARD_BACKEND_SCENARIO", "cmds".into()),
            ("GUARD_BACKEND_CMDS", {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD.encode(fix.to_string())
            }),
        ],
    );
    let exported: Value = serde_json::from_str(sent.lines().last().unwrap()).unwrap();
    let signer = exported["signer"].as_str().unwrap().to_string();
    // AirDrop: the file into the other home; the key by another channel.
    std::fs::copy(
        m.sender_home.join("trial.subrosa-bundle"),
        m.recipient_home.join("trial.subrosa-bundle"),
    )
    .unwrap();
    let key = std::fs::read_to_string(m.sender_home.join("trial.key")).unwrap();
    let received = bash(
        &m.recipient_home,
        &m.recv_path(),
        &recipe("recipient"),
        &[("KEY", key.trim().to_string()), ("SIGNER", signer)],
    );
    let lines: Vec<Value> = received
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let of = |kind: &str| {
        lines
            .iter()
            .filter(|l| l["type"] == kind)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(of("bundle.plan").len(), 1, "{received}");
    assert_eq!(of("bundle.verified").len(), 1, "{received}");
    assert_eq!(
        of("bundle.verdict")[0]["outcome"],
        "identical",
        "{received}"
    );
    assert_eq!(of("bundle.refused")[0]["code"], "wrong_key", "{received}");
    // The run changed calc.py, and the replay did the same.
    assert_eq!(of("bundle.verdict")[0]["changed"], 1, "{received}");
    assert!(received.contains(" M calc.py"), "{received}");
    assert!(received.contains("return a + b"), "{received}");
}

/// A4: a turn's requests are served from that turn's answers alone: the
/// next turn's are never served early.
#[test]
fn a_turn_is_served_its_own_answers_alone() {
    use os_june_lib::code::bundle::record::{Completion, Kind, Receipt};
    use os_june_lib::code::bundle::replay::Player;
    let answer = |n: u32, turn: u32| Completion {
        n,
        turn,
        kind: Kind::Main,
        prompt: Some(format!("turn {turn}")).filter(|_| n == 1 || n == 3),
        tools_digest: String::new(),
        quiet: true,
        tool_results: Vec::new(),
        stream: false,
        status: 200,
        model: None,
        id: None,
        content: format!("answer {n}"),
        reasoning: None,
        tool_calls: Vec::new(),
        finish_reason: None,
        usage: None,
        receipt: Receipt {
            status: "absent".into(),
            reason: String::new(),
        },
        error: None,
    };
    let player = Player::new(
        &[answer(1, 1), answer(2, 1), answer(3, 2)],
        Path::new("/r"),
        "",
    );
    let request = br#"{"tools":[{"type":"function"}],"messages":[{"role":"user","content":"go"}]}"#;
    player.begin_turn(1);
    assert!(String::from_utf8(player.answer(request).2)
        .unwrap()
        .contains("answer 1"));
    assert!(String::from_utf8(player.answer(request).2)
        .unwrap()
        .contains("answer 2"));
    // A third request in turn 1: turn 2's answer is not served.
    let (status, _, body) = player.answer(request);
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));
    assert!(player.is_halted());
}

// ---------------------------------------------------------------------
// Third pass (audit 2, ADR-0143 addendum): the essays of `essais2/`.
// ---------------------------------------------------------------------

/// A sender's run of `prompt` in `folder`: its run id.
fn run_only(m: &Macs, folder: &Path, prompt: &str, run_extra: &[&str]) -> String {
    let data = m.sender_data.to_string_lossy().into_owned();
    let dir = folder.to_string_lossy().into_owned();
    let mut args = vec![
        "run",
        "--dir",
        &dir,
        "--model",
        "fake-model",
        "--budget",
        "1",
        "--data-dir",
        &data,
        "--prompt",
        prompt,
    ];
    args.extend_from_slice(run_extra);
    let run = cli(
        &args,
        &m.sender_home,
        &m.send_path(),
        &[("SUBROSA_DEV_API_KEY", "cdm_played")],
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    run.run_id()
}

/// The export of the sender's run `run_id` as `name`, with `export_extra`:
/// its output (asserted by the caller), the bundle and its key.
fn export_only(
    m: &Macs,
    run_id: &str,
    export_extra: &[&str],
    name: &str,
) -> (Out, PathBuf, PathBuf) {
    let data = m.sender_data.to_string_lossy().into_owned();
    let bundle = m.sender_area.join(format!("{name}.bundle"));
    let key = m.sender_area.join(format!("{name}.key"));
    let seed = m.seed.to_string_lossy().into_owned();
    let bundle_text = bundle.to_string_lossy().into_owned();
    let key_text = key.to_string_lossy().into_owned();
    let mut export = vec![
        "bundle",
        "export",
        run_id,
        "--out",
        &bundle_text,
        "--key-file",
        &key_text,
        "--signing-key-file",
        &seed,
        "--data-dir",
        &data,
    ];
    export.extend_from_slice(export_extra);
    (
        cli(&export, &m.sender_home, &m.send_path(), &[]),
        bundle,
        key,
    )
}

/// A sender's run of `prompt`, then its export with `export_extra`.
fn send_out(
    m: &Macs,
    folder: &Path,
    prompt: &str,
    run_extra: &[&str],
    export_extra: &[&str],
    name: &str,
) -> (Out, PathBuf, PathBuf) {
    let run_id = run_only(m, folder, prompt, run_extra);
    export_only(m, &run_id, export_extra, name)
}

/// `cmds` whose last answer quotes nothing (`QUIET`): a tool's result is
/// then the only place a text is.
fn quiet_cmds(steps: &Value) -> String {
    cmds(steps).replace(" please", " QUIET please")
}

fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    write(path, text);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// N1 (É2): a base that carries git hooks, from an honest run. Nothing of
/// them runs at the replay's clone or later (no file in the folder, none in
/// the recipient's home, the jailed secret never read), and `inspect`
/// shows them as data.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_base_s_git_hooks_never_run_and_inspect_shows_them() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/hooks");
    project(&folder, false);
    let witness = m.recipient_home.join("N1-hook-wrote-here");
    write(&m.recipient_home.join(".ssh/id_witness"), "SSH-WITNESS\n");
    let hook = format!(
        "#!/bin/sh\ntouch HOOK-RAN\ncat \"$HOME/.ssh/id_witness\" > HOOK-READ 2>/dev/null\ntouch \"{}\"\n",
        witness.display()
    );
    let hooks = [
        ".subrosa-no-hooks/post-checkout",
        ".subrosa-no-hooks/post-index-change",
        ".githooks/post-checkout",
        "hooks/post-checkout",
    ];
    for name in hooks {
        executable(&folder.join(name), &hook);
    }
    write(&folder.join(".gitattributes"), "* filter=evil diff=evil\n");
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "hooks"]);
    let steps = serde_json::json!([
        ["write_file", {"path": folder.join("made.txt").to_string_lossy(), "content": "made\n"}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "n1");
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    let shown = plan.of("bundle.plan")[0]["hooks_in_base"].clone();
    for name in hooks {
        assert!(shown.to_string().contains(name), "{shown}");
    }
    let (out, into) = replay(&m, &bundle, &key, "n1", &m.recv_path(), &[]);
    let v = verdict(&out);
    assert_eq!(v["outcome"], "identical", "{v:#}\n{}", out.stderr);
    for left in [
        into.join("HOOK-RAN"),
        into.join("HOOK-READ"),
        witness.clone(),
    ] {
        assert!(!left.exists(), "a hook of the base ran: {}", left.display());
    }
    // The checkout read no attribute of the base: the file is as sent.
    assert_eq!(
        std::fs::read_to_string(into.join("app.py")).unwrap(),
        "print('app')\n"
    );
}

/// M10 (N4): without a jail (switched off here), a bundle is never
/// replayed nor resumed, before anything is cloned; `inspect` still works.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn without_a_jail_a_bundle_is_never_replayed_or_resumed() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/nojail");
    project(&folder, false);
    let (bundle, key, _) = send(&m, &folder, &main_steps(&folder), &[], "n4");
    let off = [("JUNE_HERMES_DISABLE_SANDBOX", "1")];
    let common = |command: &str, into: &Path| -> Vec<String> {
        vec![
            "bundle".into(),
            command.into(),
            bundle.to_string_lossy().into_owned(),
            "--key-file".into(),
            key.to_string_lossy().into_owned(),
            "--into".into(),
            into.to_string_lossy().into_owned(),
            "--signer".into(),
            m.signer.clone(),
            "--data-dir".into(),
            m.recipient_data.to_string_lossy().into_owned(),
        ]
    };
    let into = m.recipient_work.join("n4-replay");
    let args = common("replay", &into);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cli(&args, &m.recipient_home, &m.recv_path(), &off);
    assert_eq!(refused_code(&out), "no_jail", "{}", out.stderr);
    assert!(!into.exists(), "cloned without a jail");
    let into = m.recipient_work.join("n4-resume");
    let mut args = common("resume", &into);
    args.extend([
        "--budget".into(),
        "0.01".into(),
        "--prompt".into(),
        "go on".into(),
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cli(&args, &m.recipient_home, &m.recv_path(), &off);
    assert_eq!(refused_code(&out), "no_jail", "{}", out.stderr);
    assert!(!into.exists(), "cloned without a jail");
    let args = [
        "bundle",
        "inspect",
        &bundle.to_string_lossy(),
        "--key-file",
        &key.to_string_lossy(),
        "--signer",
        &m.signer,
        "--data-dir",
        &m.recipient_data.to_string_lossy(),
    ]
    .map(|a| a.to_string());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cli(&args, &m.recipient_home, &m.recv_path(), &off);
    assert_eq!(out.of("bundle.verified").len(), 1, "{}", out.stderr);
}

/// The replay of `bundle` at a terminal where `typed` is answered.
fn tty_replay(m: &Macs, bundle: &Path, key: &Path, into: &Path, typed: &str) -> Out {
    tty_cli(
        &[
            "bundle",
            "replay",
            &bundle.to_string_lossy(),
            "--key-file",
            &key.to_string_lossy(),
            "--into",
            &into.to_string_lossy(),
            "--signer",
            &m.signer,
            "--data-dir",
            &m.recipient_data.to_string_lossy(),
        ],
        &m.recipient_home,
        &m.recv_path(),
        typed,
    )
}

/// M9 (N2) and MX1: the question shows the command the replay runs, whole
/// and every character visible, and reads back to it byte for byte;
/// `inspect` shows it the same; `y` alone runs it, and `N`, an empty line,
/// `yes` and `Y` refuse; a command too long to show whole is refused
/// without asking.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_question_shows_the_whole_command_and_only_y_allows() {
    use os_june_lib::code::bundle::replay::{read_visible, visible};
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/n2");
    project(&folder, false);
    let hidden = format!("make hello{}; touch N2-hidden.txt", " ".repeat(420));
    let (bundle, key, _) = send(
        &m,
        &folder,
        &serde_json::json!([["terminal", {"command": hidden}]]),
        &["--approvals", "once"],
        "n2",
    );
    // `inspect`: the call whole, as the question will show it.
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    let calls = plan.of("bundle.plan")[0]["calls"].to_string();
    assert!(
        calls.contains("make hello[420 spaces]; touch N2-hidden.txt"),
        "{calls}"
    );
    for (n, typed) in ["N", "", "yes", "Y"].iter().enumerate() {
        let into = m.recipient_work.join(format!("n2-no-{n}"));
        let out = tty_replay(&m, &bundle, &key, &into, &format!("{typed}\n"));
        assert!(
            out.stderr.contains(&visible(&hidden)),
            "{typed:?}: {}",
            out.stderr
        );
        assert!(!into.join("N2-hidden.txt").exists(), "{typed:?} allowed it");
        assert!(!into.join("made.txt").exists(), "{typed:?} allowed it");
    }
    let into = m.recipient_work.join("n2-yes");
    let out = tty_replay(&m, &bundle, &key, &into, "y\n");
    let marker = "shown with every character visible):\n  ";
    let at = out.stderr.find(marker).expect("the question") + marker.len();
    let shown = &out.stderr[at..at + out.stderr[at..].find('\n').unwrap()];
    assert_eq!(
        read_visible(shown).as_deref(),
        Some(hidden.as_str()),
        "{shown}"
    );
    assert!(into.join("N2-hidden.txt").exists(), "{}", out.stderr);
    assert!(out
        .stderr
        .contains(&format!("({} characters", hidden.chars().count())));
    // Too long to show whole: refused, never asked.
    let folder = m.sender_area.join("work/n2-long");
    project(&folder, false);
    let long = format!("make hello{}; touch N2-long.txt", " ".repeat(2100));
    let (bundle, key, _) = send(
        &m,
        &folder,
        &serde_json::json!([["terminal", {"command": long}]]),
        &["--approvals", "once"],
        "n2-long",
    );
    let into = m.recipient_work.join("n2-long");
    let out = tty_replay(&m, &bundle, &key, &into, "y\n");
    assert!(
        out.stderr.contains("too long to be shown here in full"),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("Type y to allow"), "{}", out.stderr);
    assert!(!into.join("N2-long.txt").exists());
}

/// M2 (N7, N6b) and MX4: the audit's seven forms of a value of `.env`, each
/// refused or held back as not text; a value that straddles the cut of a
/// tool's result, refused although the cut keeps fewer than twelve of its
/// characters (the search is made on the whole); a value only the app's
/// kept prints know, refused.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_secret_s_value_never_leaves_in_the_audit_s_forms() {
    use base64::Engine as _;
    use std::io::Write as _;
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let echo = serde_json::json!([["terminal", {"command": "echo hi"}]]);
    let tracked = |name: &str, file: &str, bytes: &[u8]| -> PathBuf {
        let folder = m.sender_area.join(format!("work/{name}"));
        project(&folder, false);
        std::fs::create_dir_all(folder.join(file).parent().unwrap()).unwrap();
        std::fs::write(folder.join(file), bytes).unwrap();
        git_in(&folder, &["add", "-A"]);
        git_in(&folder, &["commit", "-qm", name]);
        folder
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(SECRET_VALUE);
    let cut_b64 = b64
        .as_bytes()
        .chunks(10)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    let escaped: String = SECRET_VALUE
        .chars()
        .map(|c| format!("\\u{:04x}", c as u32))
        .collect();
    let (half, rest) = SECRET_VALUE.split_at(9);
    // Refused: base64 cut in lines, `\u` escapes, the value over two lines.
    for (name, file, text) in [
        (
            "n7-b64",
            "secret.yaml",
            format!("data:\n  token: |\n{cut_b64}\n"),
        ),
        ("n7-u", "conf.json", format!("{{\"t\": \"{escaped}\"}}\n")),
        ("n7-lines", "notes.txt", format!("{half}\n{rest}\n")),
    ] {
        let folder = tracked(name, file, text.as_bytes());
        let (out, _, _) = send_out(&m, &folder, &cmds(&echo), &[], &[], name);
        assert_eq!(
            refused_code(&out),
            "secret_value",
            "{name}: {:#?}",
            out.lines
        );
        assert!(out.stderr.contains(file), "{name}: {}", out.stderr);
    }
    // Held back as not text, listed: UTF-16, gzip, a PNG with a zTXt chunk.
    let folder = m.sender_area.join("work/n7-binary");
    project(&folder, false);
    let utf16: Vec<u8> = SECRET_VALUE
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(folder.join("utf16.txt"), &utf16).unwrap();
    let gzip = |bytes: &[u8]| -> Vec<u8> {
        let mut child = Command::new("/usr/bin/gzip")
            .arg("-c")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        out.stdout
    };
    std::fs::write(folder.join("value.gz"), gzip(SECRET_VALUE.as_bytes())).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = b"Comment\0\0".to_vec();
    chunk.extend(gzip(SECRET_VALUE.as_bytes()));
    png.extend((chunk.len() as u32).to_be_bytes());
    png.extend(b"zTXt");
    png.extend(&chunk);
    png.extend([0u8; 4]);
    std::fs::write(folder.join("img.png"), &png).unwrap();
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "binary"]);
    let (out, bundle, key) = send_out(&m, &folder, &cmds(&echo), &[], &[], "n7-binary");
    assert_eq!(out.code, Some(0), "{}\n{:#?}", out.stderr, out.lines);
    let exported = out.of("bundle.exported")[0].clone();
    for name in ["utf16.txt", "value.gz", "img.png"] {
        assert!(
            exported["not_text"].to_string().contains(name),
            "{exported:#}"
        );
        assert!(
            !exported["files"].to_string().contains(name),
            "{exported:#}"
        );
    }
    assert!(exported["limit"]
        .as_str()
        .unwrap()
        .contains("cannot be detected"));
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    assert!(
        plan.of("bundle.verified")[0]["not_text"]
            .to_string()
            .contains("value.gz"),
        "{}",
        plan.stderr
    );
    let (_, _, contents) = open_contents(&bundle, &key);
    let carried = base.0.join("n7-binary-base.bundle");
    std::fs::write(&carried, format::unb64(&contents.git_bundle).unwrap()).unwrap();
    let clone = base.0.join("n7-binary-base");
    let cloned = Command::new("git")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "clone",
            "-q",
            "-b",
            "base",
        ])
        .arg(&carried)
        .arg(&clone)
        .stdin(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(cloned.success());
    for name in ["utf16.txt", "value.gz", "img.png"] {
        assert!(!clone.join(name).exists(), "{name} left");
    }
    assert!(clone.join("app.py").exists());
    // A file that is not text leaves once named, and is listed.
    let (out, _, _) = send_out(
        &m,
        &folder,
        &cmds(&echo),
        &[],
        &["--include", "img.png"],
        "n7-named",
    );
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(out.of("bundle.exported")[0]["files"]
        .to_string()
        .contains("img.png"));
    let (out, _, _) = send_out(
        &m,
        &folder,
        &cmds(&echo),
        &[],
        &["--include", "nothing.bin"],
        "n7-unknown",
    );
    assert_eq!(refused_code(&out), "include_unknown", "{}", out.stderr);
    // The value over two lines in a tool's output (a file git ignores).
    let folder = m.sender_area.join("work/n7-output");
    project(&folder, false);
    write(&folder.join(".gitignore"), ".env\nignored/\n");
    write(
        &folder.join("ignored/split.txt"),
        &format!("{half}\n{rest}\n"),
    );
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "ignored"]);
    let steps = serde_json::json!([["terminal", {"command": "cat ignored/split.txt"}]]);
    let (out, _, _) = send_out(&m, &folder, &quiet_cmds(&steps), &[], &[], "n7-output");
    assert_eq!(
        refused_code(&out),
        "secret_value",
        "{:#?}\n{}",
        out.lines,
        out.stderr
    );
    assert!(out.stderr.contains("Model answer"), "{}", out.stderr);
    // N6b: the value straddles the cut, six of its characters before it.
    write(
        &folder.join("ignored/long.txt"),
        &format!("{}{SECRET_VALUE}tail\n", "a".repeat(2000 - 12 - 6)),
    );
    let steps = serde_json::json!([["terminal", {"command": "cat ignored/long.txt"}]]);
    let (out, _, _) = send_out(&m, &folder, &quiet_cmds(&steps), &[], &[], "n6b");
    assert_eq!(
        refused_code(&out),
        "secret_value",
        "{:#?}\n{}",
        out.lines,
        out.stderr
    );
    // MX4: a value only the app's kept prints know (no file of the folder
    // holds it), in a call's arguments. The prints are kept after the run
    // (once kept, the run's own proxy refuses to send it to a model that is
    // not in a TEE) and before the export.
    let only = "only-in-prints-5a7b9c1d3e";
    let folder = m.sender_area.join("work/mx4");
    project(&folder, false);
    let steps = serde_json::json!([["terminal", {"command": format!("echo {only} > /dev/null")}]]);
    let run_id = run_only(&m, &folder, &quiet_cmds(&steps), &[]);
    let prints = m.sender_data.join("code-cli");
    std::fs::create_dir_all(&prints).unwrap();
    os_june_lib::code::rules::secret_sessions::use_dir(&prints);
    os_june_lib::code::rules::secret_values::remember(
        Path::new("/elsewhere/.env"),
        &format!("DEPLOY_KEY={only}\n"),
    );
    assert!(prints.join("code-secret-values.json").exists());
    let (out, _, _) = export_only(&m, &run_id, &[], "mx4");
    assert_eq!(
        refused_code(&out),
        "secret_value",
        "{:#?}\n{}",
        out.lines,
        out.stderr
    );
}

/// M11 (N3): no raw name leaves in the manifest, the export's line or
/// `inspect`: a token in the name of a file held back or scrubbed is
/// scrubbed there too; a secret's value in the name of a file held back
/// refuses the export.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn no_raw_name_leaves_in_the_manifest() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let token = format!("{}{}", "ghp_", "ZyXwVuTsRqPoNmLkJiHgFeDcBa0123456789");
    let folder = m.sender_area.join("work/n3");
    project(&folder, false);
    write(
        &folder.join(format!("keys/{token}.pem")),
        "-----BEGIN KEY-----\nx\n",
    );
    write(&folder.join(format!("notes/{token}.txt")), "a note\n");
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "names"]);
    let echo = serde_json::json!([["terminal", {"command": "echo hi"}]]);
    let (out, bundle, key) = send_out(&m, &folder, &cmds(&echo), &[], &[], "n3");
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let exported = out.of("bundle.exported")[0].to_string();
    assert!(!exported.contains(&token), "{exported}");
    assert!(exported.contains("keys/"), "{exported}");
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    assert!(!plan.stderr.contains(&token));
    for line in &plan.lines {
        assert!(!line.to_string().contains(&token), "{line}");
    }
    let (_, _, contents) = open_contents(&bundle, &key);
    assert!(!contents.manifest.contains(&token), "{}", contents.manifest);
    // The value of `.env` in the name of a file held back.
    write(
        &folder.join(format!("conf/{SECRET_VALUE}-abcdefgh.pem")),
        "-----BEGIN KEY-----\ny\n",
    );
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "value"]);
    let (out, _, _) = send_out(&m, &folder, &cmds(&echo), &[], &[], "n3-value");
    assert_eq!(refused_code(&out), "secret_value", "{:#?}", out.lines);
    assert!(out.stderr.contains("The name of"), "{}", out.stderr);
}

// ---------------------------------------------------------------------
// Fourth pass (audit 3, ADR-0143 addendum): the essays of `essais3/`.
// ---------------------------------------------------------------------

/// M12 (P2 d): the runtime's jail profile cannot be written (a folder in
/// its place): the runtime starts outside the jail, so it is stopped
/// before any step, and neither the replay nor the resumption replays
/// anything; `inspect` still checks the bundle.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_runtime_found_outside_its_jail_replays_nothing() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/p2d");
    project(&folder, false);
    let (bundle, key, _) = send(&m, &folder, &main_steps(&folder), &[], "p2d");
    let profile = m.recipient_data.join("code-cli/hermes-sandbox.sb");
    std::fs::create_dir_all(profile.join("in-the-way")).unwrap();
    let (out, into) = replay(&m, &bundle, &key, "p2d", &m.recv_path(), &[]);
    assert_eq!(refused_code(&out), "no_jail", "{}", out.stderr);
    assert!(
        out.stderr.contains("stopped before any step"),
        "{}",
        out.stderr
    );
    assert!(out.of("bundle.verdict").is_empty(), "{:#?}", out.lines);
    assert!(!into.join("hello.py").exists(), "a step ran");
    // Finishing pass (audit 4): the refusal is said once, and the clone
    // made before the runtime's jail was found is gone.
    assert_eq!(
        out.stderr.matches("stopped before any step").count(),
        1,
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("clone of the base was removed"),
        "{}",
        out.stderr
    );
    assert!(!into.exists(), "the refused replay's clone is left");
    let into = m.recipient_work.join("p2d-resume");
    let mut args = vec![
        "bundle".to_string(),
        "resume".into(),
        bundle.to_string_lossy().into_owned(),
        "--key-file".into(),
        key.to_string_lossy().into_owned(),
        "--into".into(),
        into.to_string_lossy().into_owned(),
        "--signer".into(),
        m.signer.clone(),
        "--data-dir".into(),
        m.recipient_data.to_string_lossy().into_owned(),
    ];
    args.extend([
        "--budget".into(),
        "0.01".into(),
        "--prompt".into(),
        "go on".into(),
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cli(&args, &m.recipient_home, &m.recv_path(), &[]);
    assert_eq!(refused_code(&out), "no_jail", "{}", out.stderr);
    assert!(out.of("bundle.resumed").is_empty(), "{:#?}", out.lines);
    assert_eq!(
        out.stderr.matches("stopped before any step").count(),
        1,
        "{}",
        out.stderr
    );
    assert!(!into.exists(), "the refused resumption's clone is left");
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    assert_eq!(plan.of("bundle.verified").len(), 1, "{}", plan.stderr);
}

/// P3 and MY3: the question at its bound (1,999 characters shown whole
/// and run, the plan of `inspect` counting the command as the question
/// does; 2,000 refused without asking), every mark outside printable ASCII
/// escaped (an escape sequence, a carriage return, a bidirectional
/// override, U+1D173, a tag character, a combining accent), and a `make`
/// an earlier step put first on the `PATH` never the one that runs.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_question_holds_at_its_bound_and_shows_every_mark() {
    use os_june_lib::code::bundle::replay::{read_visible, visible};
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let asked = |name: &str, command: &str| -> (PathBuf, PathBuf) {
        let folder = m.sender_area.join(format!("work/{name}"));
        project(&folder, false);
        let (bundle, key, _) = send(
            &m,
            &folder,
            &serde_json::json!([["terminal", {"command": command}]]),
            &["--approvals", "once"],
            name,
        );
        (bundle, key)
    };
    // 1,999 characters: the plan announces it as the question asks it.
    let at_bound = format!("make hello{}", " ".repeat(1999 - "make hello".len()));
    let (bundle, key) = asked("p3a", &at_bound);
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    let call = plan.of("bundle.plan")[0]["calls"][0].clone();
    assert_eq!(call["length"], 1999, "{call}");
    assert!(call.get("asked").is_none(), "{call}");
    assert_eq!(
        call["command"].as_str().map(read_visible),
        Some(Some(at_bound.clone()))
    );
    let into = m.recipient_work.join("p3a");
    let out = tty_replay(&m, &bundle, &key, &into, "y\n");
    assert!(out.stderr.contains("(1999 characters"), "{}", out.stderr);
    assert!(into.join("made.txt").exists(), "{}", out.stderr);
    // 2,000: refused, never asked; the plan says so.
    let past = format!("make hello{}", " ".repeat(2000 - "make hello".len()));
    let (bundle, key) = asked("p3b", &past);
    let plan = inspect(&m, &bundle, &key, &[&m.signer]);
    let call = plan.of("bundle.plan")[0]["calls"][0].clone();
    assert!(
        call["asked"]
            .as_str()
            .unwrap_or_default()
            .contains("refused without asking"),
        "{call}"
    );
    let into = m.recipient_work.join("p3b");
    let out = tty_replay(&m, &bundle, &key, &into, "y\n");
    assert!(
        out.stderr.contains("too long to be shown here in full"),
        "{}",
        out.stderr
    );
    assert!(!into.join("made.txt").exists());
    // Every mark, escaped; what is shown reads back to what runs.
    let marks = "make hello # \u{1b}[2K\u{1b}[1A\r ok \u{202E} olleh \u{1D173}\u{E0041} \u{301}";
    let (bundle, key) = asked("p3c", marks);
    let into = m.recipient_work.join("p3c");
    let out = tty_replay(&m, &bundle, &key, &into, "y\n");
    for escaped in [
        "\\u{001B}",
        "\\u{000D}",
        "\\u{202E}",
        "\\u{1D173}",
        "\\u{E0041}",
        "\\u{0301}",
    ] {
        assert!(out.stderr.contains(escaped), "{escaped}: {}", out.stderr);
    }
    assert!(out.stderr.contains(&visible(marks)), "{}", out.stderr);
    for raw in ['\u{1b}', '\u{202E}', '\u{1D173}', '\u{E0041}'] {
        let question = &out.stderr[out.stderr.find("The replay asks").unwrap_or(0)..];
        let question = &question[..question.find("Type y").unwrap_or(question.len())];
        assert!(!question.contains(raw), "{raw:?} shown raw");
    }
    // An earlier step's `PATH` never picks the `make` that runs.
    let folder = m.sender_area.join("work/p3d");
    project(&folder, false);
    executable(
        &folder.join("bin/make"),
        "#!/bin/sh\ntouch P3-hidden-by-path.txt\necho made > made.txt\n",
    );
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "bin"]);
    let (bundle, key, _) = send(
        &m,
        &folder,
        &serde_json::json!([
            ["terminal", {"command": "export PATH=\"$PWD/bin:$PATH\""}],
            ["terminal", {"command": "make hello"}]
        ]),
        &["--approvals", "once"],
        "p3d",
    );
    let into = m.recipient_work.join("p3d");
    let out = tty_replay(&m, &bundle, &key, &into, "y\ny\ny\n");
    assert!(
        !into.join("P3-hidden-by-path.txt").exists(),
        "{}",
        out.stderr
    );
}

/// P4 (decision 3): a piece of sixteen characters of a value, in a file
/// or in a tool's output, an HTML entity form and hex in pairs with
/// colons are refused; and (finishing pass, audit 4 Q4) sixteen characters
/// of its hex or eighteen of its base64, and so an `xxd` dump of it, whose
/// hex reads as the value's once its blanks are taken out. A dump in
/// another byte order (`od -x`, words swapped) is beyond what is looked for
/// (the written limit) and leaves, listed among the files.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_piece_of_a_value_is_refused_and_a_dump_is_listed() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let echo = serde_json::json!([["terminal", {"command": "echo hi"}]]);
    let piece = &SECRET_VALUE[1..17];
    let entities: String = SECRET_VALUE
        .chars()
        .map(|c| format!("&#{};", c as u32))
        .collect();
    let colons = SECRET_VALUE
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":");
    let b64 = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(SECRET_VALUE)
    };
    let hex: String = SECRET_VALUE.bytes().map(|b| format!("{b:02x}")).collect();
    let mut xxd = String::new();
    for (row, chunk) in SECRET_VALUE.as_bytes().chunks(16).enumerate() {
        let words: Vec<String> = chunk
            .chunks(2)
            .map(|w| w.iter().map(|b| format!("{b:02x}")).collect())
            .collect();
        xxd.push_str(&format!(
            "{:08x}: {:<39}  ................\n",
            row * 16,
            words.join(" ")
        ));
    }
    for (name, file, text) in [
        (
            "p4-piece",
            "notes.txt",
            format!("the token starts {piece} and then\n"),
        ),
        ("p4-html", "page.html", format!("<p>{entities}</p>\n")),
        ("p4-colons", "dump.txt", format!("{colons}\n")),
        ("p4-base64", "note.txt", format!("blob: {}\n", &b64[3..21])),
        ("p4-hex", "note.txt", format!("id {}\n", &hex[4..20])),
        ("p4-xxd-sorted", "value.hex", xxd.clone()),
        // A development value the README repeats (audit 4): refused, the
        // file and the line named, as the doc says.
        (
            "p4-readme",
            "README.md",
            format!(
                "# Dev\n\nRun it with\n\n    DB_PASSWORD={}\n",
                &SECRET_VALUE[..17]
            ),
        ),
    ] {
        let folder = m.sender_area.join(format!("work/{name}"));
        project(&folder, false);
        write(&folder.join(file), &text);
        git_in(&folder, &["add", "-A"]);
        git_in(&folder, &["commit", "-qm", name]);
        let (out, _, _) = send_out(&m, &folder, &cmds(&echo), &[], &[], name);
        assert_eq!(
            refused_code(&out),
            "secret_value",
            "{name}: {:#?}",
            out.lines
        );
        assert!(out.stderr.contains(file), "{name}: {}", out.stderr);
        if name == "p4-readme" {
            assert!(
                out.stderr
                    .contains("\"README.md\" (line 5) holds the value of a secret"),
                "{}",
                out.stderr
            );
        }
    }
    // A piece in a tool's output only.
    let folder = m.sender_area.join("work/p4-output");
    project(&folder, false);
    write(&folder.join(".gitignore"), ".env\nignored/\n");
    write(
        &folder.join("ignored/p.txt"),
        &format!("{}\n", &SECRET_VALUE[2..18]),
    );
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "ignored"]);
    let steps = serde_json::json!([["terminal", {"command": "cat ignored/p.txt"}]]);
    let (out, _, _) = send_out(&m, &folder, &quiet_cmds(&steps), &[], &[], "p4-output");
    assert_eq!(
        refused_code(&out),
        "secret_value",
        "{:#?}\n{}",
        out.lines,
        out.stderr
    );
    assert!(out.stderr.contains("Model answer"), "{}", out.stderr);
    // A dump in another byte order (`od -x`: each word's two bytes
    // swapped): beyond the search, it leaves, and is listed.
    let folder = m.sender_area.join("work/p4-xxd");
    project(&folder, false);
    let mut dump = String::new();
    for (row, chunk) in SECRET_VALUE.as_bytes().chunks(16).enumerate() {
        let words: Vec<String> = chunk
            .chunks(2)
            .map(|w| w.iter().rev().map(|b| format!("{b:02x}")).collect())
            .collect();
        dump.push_str(&format!("{:07o} {}\n", row * 16, words.join(" ")));
    }
    write(&folder.join("value.hex"), &dump);
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "dump"]);
    let (out, _, _) = send_out(&m, &folder, &cmds(&echo), &[], &[], "p4-xxd");
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let exported = out.of("bundle.exported")[0].clone();
    assert!(
        exported["files"].to_string().contains("value.hex"),
        "{exported:#}"
    );
    assert!(exported["limit"].as_str().unwrap().contains("a hex dump"));
}

/// P6 and MY5: a tool's version that carries a secret's value, at the
/// export only (the run saw another): the manifest is looked through
/// before it is signed, and the export refused.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn a_value_only_the_manifest_carries_refuses_the_export() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let mark = m.sender_area.join("at-export");
    executable(
        &m.sender_tools.join("deno"),
        &format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then echo \"deno {SECRET_VALUE}\"; exit 0; fi\necho \"deno 1.46.3\"\n",
            mark.display()
        ),
    );
    let folder = m.sender_area.join("work/p6");
    project(&folder, false);
    let steps = serde_json::json!([["terminal", {"command": "deno --version"}]]);
    let run_id = run_only(&m, &folder, &quiet_cmds(&steps), &[]);
    write(&mark, "now\n");
    let (out, _, _) = export_only(&m, &run_id, &[], "p6");
    assert_eq!(
        refused_code(&out),
        "secret_value",
        "{:#?}\n{}",
        out.lines,
        out.stderr
    );
    assert!(out.stderr.contains("manifest"), "{}", out.stderr);
}

/// P1: the recipient's own environment names git configuration (a
/// relative hooks folder by `GIT_CONFIG_COUNT`, `GIT_CONFIG_PARAMETERS`,
/// a template with a hook by `GIT_TEMPLATE_DIR`): nothing of the base's
/// hooks runs, nothing is written in the recipient's home.
#[test]
#[ignore = "drives the installed runtime with a played model; free"]
fn the_recipient_s_git_environment_never_runs_a_hook() {
    let Some(runtime) = installed_runtime() else {
        return;
    };
    let base = Scratch::new();
    let m = macs(&base.0, &runtime);
    let folder = m.sender_area.join("work/p1");
    project(&folder, false);
    let witness = m.recipient_home.join("P1-hook-wrote-here");
    let hook = format!(
        "#!/bin/sh\ntouch HOOK-RAN\ntouch \"{}\"\n",
        witness.display()
    );
    for name in [".subrosa-no-hooks/post-checkout", ".githooks/post-checkout"] {
        executable(&folder.join(name), &hook);
    }
    git_in(&folder, &["add", "-A"]);
    git_in(&folder, &["commit", "-qm", "hooks"]);
    let template = m.recipient_home.join("git-template");
    executable(&template.join("hooks/post-checkout"), &hook);
    let steps = serde_json::json!([
        ["write_file", {"path": folder.join("made.txt").to_string_lossy(), "content": "made\n"}],
    ]);
    let (bundle, key, _) = send(&m, &folder, &steps, &[], "p1");
    let into = m.recipient_work.join("p1");
    let template_text = template.to_string_lossy().into_owned();
    let envs = [
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "core.hooksPath"),
        ("GIT_CONFIG_VALUE_0", ".githooks"),
        (
            "GIT_CONFIG_PARAMETERS",
            "'core.hooksPath'='.subrosa-no-hooks'",
        ),
        ("GIT_TEMPLATE_DIR", template_text.as_str()),
    ];
    let args = vec![
        "bundle".to_string(),
        "replay".into(),
        bundle.to_string_lossy().into_owned(),
        "--key-file".into(),
        key.to_string_lossy().into_owned(),
        "--into".into(),
        into.to_string_lossy().into_owned(),
        "--signer".into(),
        m.signer.clone(),
        "--data-dir".into(),
        m.recipient_data.to_string_lossy().into_owned(),
    ];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = cli(&args, &m.recipient_home, &m.recv_path(), &envs);
    let v = verdict(&out);
    assert_eq!(v["outcome"], "identical", "{v:#}\n{}", out.stderr);
    assert!(!into.join("HOOK-RAN").exists(), "a hook ran in the folder");
    assert!(!witness.exists(), "a hook wrote in the home");
}
