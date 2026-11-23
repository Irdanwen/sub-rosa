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

fn installed_runtime() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime");
    let ready = runtime.join("runtime.json").exists()
        && Path::new(FRAMEWORK_PYTHON).join("python3").exists()
        && Path::new(HOMEBREW).join("rg").exists();
    if !ready {
        eprintln!("no installed runtime, framework python or rg here: skipped");
    }
    ready.then_some(runtime)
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
    // A tool of the person's, in a place the runtime's `PATH` takes from
    // the home (`~/.local/bin`): the same version on both machines, until
    // a test removes or replaces the recipient's.
    for home in [&sender_home, &recipient_home] {
        if !home.join(".local/bin/deno").exists() {
            fake_tool(home, "1.46.3");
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
    }
}

/// The persons' rules: `deno` allowed, then `more` (the last
/// match wins).
fn rules_with(more: &[&str]) -> String {
    let mut rules = vec![r#"{"tool": "terminal", "pattern": "deno *", "action": "allow"}"#];
    rules.extend_from_slice(more);
    format!("{{\"rules\": [{}]}}", rules.join(", "))
}

/// A `deno` that says its version, and greets with it.
fn fake_tool(home: &Path, version: &str) {
    let path = home.join(".local/bin/deno");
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
    let output = Command::new(program)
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

fn sender_path() -> String {
    format!("{HOMEBREW}:{FRAMEWORK_PYTHON}:{SYSTEM}")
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
        &sender_path(),
        &[("SUBROSA_DEV_API_KEY", "cdm_played")],
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let run_id = run.run_id();
    let bundle = m.sender_area.join(format!("{name}.bundle"));
    let key = m.sender_area.join(format!("{name}.key"));
    let seed = m.seed.to_string_lossy().into_owned();
    let exported = cli(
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
        &sender_path(),
        &[],
    );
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
    let (out, into) = replay(&m, &bundle, &key, "clone", &sender_path(), &[]);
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
        let (out, into) = replay(m, path, key, &format!("never-{n}"), &sender_path(), &[]);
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
    let (out, _) = replay(&m, &bundle, &key_file, "fine", &sender_path(), &[]);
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
    let deno = m.recipient_home.join(".local/bin/deno");
    std::fs::remove_file(&deno).unwrap();
    let (out, _) = replay(&m, &bundle, &key, "no-deno", &sender_path(), &[]);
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
    fake_tool(&m.recipient_home, "2.0.1");
    let (out, _) = replay(&m, &bundle, &key, "new-deno", &sender_path(), &[]);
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
    fake_tool(&m.recipient_home, "1.46.3");

    // A stricter rule here: `deno` refused (step 3).
    write(
        &m.recipient_data.join("code-cli/code-rules.json"),
        &rules_with(&[r#"{"tool": "terminal", "pattern": "deno *", "action": "deny"}"#]),
    );
    let (out, _) = replay(&m, &bundle, &key, "strict", &sender_path(), &[]);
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
    let (out, into) = replay(&m, &bundle, &key, "asked", &sender_path(), &[]);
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
    let (out, into) = replay(&m, &bundle, &key, "probe", &sender_path(), &[]);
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
        &sender_path(),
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
        let (out, _) = replay(
            &m,
            &bundle,
            &key,
            &format!("replay-{name}"),
            &sender_path(),
            &[],
        );
        let v = verdict(&out);
        println!("{name}: {v}");
        assert_eq!(
            (out.code, v["outcome"].as_str()),
            (Some(0), Some("identical")),
            "{name}: {v:#}\n{}",
            out.stderr
        );
        identical.push(name.to_string());
    }
    assert!(identical.len() >= 5, "{identical:?}");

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
    let deno = m.recipient_home.join(".local/bin/deno");
    std::fs::remove_file(&deno).unwrap();
    let (out, _) = replay(
        &m,
        &bundle,
        &key,
        &format!("real-no-deno-{}", std::process::id()),
        &sender_path(),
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
    fake_tool(&m.recipient_home, "2.0.1");
    let (out, _) = replay(
        &m,
        &bundle,
        &key,
        &format!("real-new-deno-{}", std::process::id()),
        &sender_path(),
        &[],
    );
    fake_tool(&m.recipient_home, "1.46.3");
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
        &sender_path(),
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
