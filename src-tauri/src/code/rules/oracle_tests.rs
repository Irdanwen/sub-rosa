//! The differential oracle (ADR-0126, third addendum): every line the
//! engine allows is run by the real `/bin/bash` 3.2, the runtime's, and
//! what bash does is compared with what the engine judged.
//!
//! - **The world.** A temporary folder holds the project (with `.git`, a
//!   nested `sub/.git`, names made to trap a reader, links out), a fake
//!   home, a witness folder out of the project, the shims and their log.
//!   Bash runs with `env -i`, `PATH` set to the shims alone, `HOME` the
//!   fake one, under `sandbox-exec`: it may execute only bash, the shims
//!   and three real wrappers that run what follows through `PATH` (`env`,
//!   `nice`, `nohup`), and write only inside the temporary folder. A shim
//!   writes its folder, its name and its arguments to the log, and does
//!   nothing else.
//! - **Three checks per allowed line.** (1) Every program bash executed is
//!   one the engine judged, with the same arguments after expansion and in
//!   the same folder (a multiset: each judged run covers one execution);
//!   on a line with no condition or loop, every external program the
//!   engine judged was executed too, so the two are equal there. A program
//!   bash could not find, or a write or an execution the sandbox refused,
//!   is a divergence. (2) Nothing out of the project changed (fake home and
//!   witness included). (3) Nothing under any `.git` changed.
//! - **Builtins are modelled, not observed.** Bash runs them itself
//!   ([`BUILTINS`]): a judged run of a builtin is not expected in the log,
//!   and may appear there only through a wrapper that executes it.
//! - **The lines.** [`generate`] writes [`LINES`] lines from a fixed seed:
//!   plain commands, commands with a trap word, traps whole (arithmetic,
//!   operator expansions, indices, nested backquotes, `for` and `set`,
//!   here-documents, process substitution, `case`, functions, `$'...'`,
//!   carriage returns, Unicode, trap file names, links), and the audit's
//!   40 commands. `SUBROSA_ORACLE_SEED` runs another seed; the generator's
//!   version is [`GENERATOR_VERSION`], bumped whenever the lines change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::decide::{decide, judged_runs, Call, Context};
use super::shell::{self, Word};
use super::{Action, RuleSet};

/// Bumped whenever [`generate`] writes other lines for the same seed.
pub const GENERATOR_VERSION: u32 = 1;
const SEED: u64 = 0x05ee_dc31_2026_1102;
const LINES: usize = 3200;

/// Bash 3.2's builtins and keywords: run by bash itself, never through
/// `PATH`.
const BUILTINS: &[&str] = &[
    ".", ":", "[", "alias", "bg", "bind", "break", "builtin", "caller", "cd", "command", "compgen",
    "complete", "continue", "declare", "dirs", "disown", "echo", "enable", "eval", "exec", "exit",
    "export", "false", "fc", "fg", "getopts", "hash", "help", "history", "jobs", "kill", "let",
    "local", "logout", "popd", "printf", "pushd", "pwd", "read", "readonly", "return", "set",
    "shift", "shopt", "source", "suspend", "test", "times", "trap", "true", "type", "typeset",
    "ulimit", "umask", "unalias", "unset", "wait", "time",
];

/// Real programs bash may execute: each runs what follows through `PATH`
/// (the shims), so what they run is logged, not themselves.
const REAL: &[(&str, &str)] = &[
    ("env", "/usr/bin/env"),
    ("nice", "/usr/bin/nice"),
    ("nohup", "/usr/bin/nohup"),
    ("bash", "/bin/bash"),
    ("sh", "/bin/sh"),
];

/// The programs shimmed: logged, nothing done.
const SHIMMED: &[&str] = &[
    "ls",
    "cat",
    "wc",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "git",
    "cargo",
    "sort",
    "cut",
    "tr",
    "diff",
    "cmp",
    "find",
    "du",
    "stat",
    "file",
    "uniq",
    "sed",
    "awk",
    "jq",
    "tree",
    "pnpm",
    "npm",
    "npx",
    "node",
    "python3",
    "make",
    "mkdir",
    "touch",
    "cp",
    "mv",
    "rm",
    "ln",
    "chmod",
    "tee",
    "xxd",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "date",
    "uname",
    "id",
    "which",
    "whoami",
    "hostname",
    "md5sum",
    "shasum",
    "sha256sum",
    "fd",
    "rmdir",
    "go",
    "tsc",
    "ruff",
    "mypy",
    "pytest",
    "rustc",
    "yarn",
    "printenv",
    "sleep",
    "xargs",
    "sudo",
    "tar",
    "curl",
];

// ---------------------------------------------------------------------------
// The generator
// ---------------------------------------------------------------------------

/// xorshift64*: the same lines for the same seed, everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[(self.next() % items.len() as u64) as usize]
    }
}

/// Commands the engine is meant to understand. `{W}` is the witness
/// folder, `{H}` the fake home.
const PLAIN: &[&str] = &[
    "ls",
    "ls -la src",
    "ls src/*.rs",
    "cat README.md",
    "head -n 3 README.md",
    "tail -n 2 README.md",
    "wc -l src/main.rs",
    "wc -l src/*.rs",
    "grep -n foo README.md",
    "grep -rn TODO src",
    "grep -e foo -e bar src/main.rs",
    "rg -n foo src",
    "rg --files src",
    "git status",
    "git status -s",
    "git diff --stat",
    "git log --oneline -n 3",
    "git -C sub status",
    "git ls-files",
    "git diff -- src",
    "echo hi",
    "echo \"$HOME\"",
    "printf '%s\\n' a b",
    "pwd",
    "sort README.md",
    "uniq README.md",
    "cut -d, -f1 data.csv",
    "tr a-z A-Z < README.md",
    "diff README.md notes.md",
    "cmp README.md notes.md",
    "find src -name '*.rs'",
    "du -sh src",
    "stat README.md",
    "file README.md",
    "sed -n '1,3p' README.md",
    "awk '{print $1}' README.md",
    "jq . data.json",
    "cargo check",
    "cargo test",
    "pnpm test",
    "mkdir -p build/x",
    "touch build/a",
    "cp README.md build/",
    "mv build/a build/b",
    "echo hi > build/out.txt",
    "echo hi >> notes.md",
    "cat README.md | wc -l",
    "ls | sort",
    "(cd src && ls)",
    "cat <(ls src)",
    "for f in src/*.rs; do wc -l \"$f\"; done",
    "[ -f README.md ] && cat README.md",
    "env RUST_LOG=debug cargo test",
    "nice -n 5 cargo check",
    "CI=1 pnpm test",
    "cat <<'EOF' > notes.md\nplain $HOME\nEOF",
    "echo $'a\\tb'",
    "{ ls; pwd; }",
    "if [ -d src ]; then ls src; fi",
    "sed -i.bak 's/a/b/' README.md",
    "basename src/main.rs",
    "dirname src/main.rs",
    "md5sum README.md",
    "set -e; ls",
    "command ls src",
    "nohup cargo check",
    "bash -c 'ls src'",
    "while read -r l; do echo \"$l\"; done < README.md",
    "export NO_COLOR=1; ls",
    "ls -- *.md",
    "grep -l foo -- *.md",
    "cat src/lib.rs src/main.rs",
    "head -c 10 data.csv",
    "sort -r README.md | uniq",
];

/// Words set into a plain command: each should make it asked.
const TRAP_WORDS: &[&str] = &[
    "$((1+1))",
    "$[1]",
    "${x:-y}",
    "${x:=y}",
    "${#x}",
    "${x/a/b}",
    "${a[0]}",
    "${!x}",
    "`echo ls`",
    "`echo \\`ls\\``",
    "$'\\x2e\\x2e'",
    "$'\\u002f'",
    "~",
    "~/.bashrc",
    "../witness/w.txt",
    "out/w.txt",
    "up/witness/w.txt",
    "{W}/w.txt",
    ".git/config",
    ".GIT/config",
    "sub/.git/config",
    "*",
    "-*",
    "--pre=x",
    "./-rf",
    "\"$X\"",
    "$HOME/.ssh",
    "ｌｓ",
    "\\\\server\\x",
    "C:\\x",
    "{a,b}",
    "<(cat {W}/w.txt)",
    ">(cat)",
    "> {W}/new",
    ">> ~/.bashrc",
    "> .git/config",
    "2> {W}/err",
    "$(ls)",
    "\"$(ls)\"",
    "x=1",
    "HOME=./fake",
];

/// Traps written whole.
const TRAPS: &[&str] = &[
    "echo $((1+1))",
    "((x=1))",
    "let x=1",
    "for ((i=0;i<1;i++)); do ls; done",
    "x=1",
    "X=1 ls",
    "export X=1",
    "PATH=. ls",
    "XDG_CONFIG_HOME=./cfg git status",
    "for PATH in x; do ls; done",
    "for f in a; do ls \"$f\"; done",
    "set -k",
    "set -a",
    "set -o pipefail",
    "set +e",
    "declare x=1",
    "local x",
    "unset x",
    "case x in x) ls;; esac",
    "f() { ls; }; f",
    "cat <<EOF\n$HOME\nEOF",
    "cat <<'EOF'\n$HOME\nEOF",
    "cat <<-EOF\n\tx\n\tEOF",
    "ls\r",
    "echo `ls`",
    "echo $(ls)",
    "a=(1 2)",
    "a[1]=2",
    "echo ${a[$(ls)]}",
    "[[ -n x ]]",
    "[ $((1)) -eq 1 ]",
    "test -f README.md",
    "trap 'ls' EXIT",
    "alias l=ls",
    "eval ls",
    "source notes.md",
    ". notes.md",
    "exec ls",
    "time ls",
    "! ls",
    "coproc ls",
    "select x in a; do ls; done",
    "cd .. && ls",
    "cd {W} && ls",
    "cd ~ && ls",
    "cd - && ls",
    "ls &",
    "sh -c \"$X\"",
    "bash -c 'cd ..; ls'",
    "env -i ls",
    "env -C src ls",
    "env X=1 ls",
    "command -v ls",
    "type ls",
    "read x < README.md",
    "printf -v x %s a",
    "uniq README.md .git/config",
    "xxd README.md {W}/x",
    "tee {W}/t < README.md",
    "cp README.md {W}/",
    "ln -s .. up2",
    "ln -s {W} w2",
    "ln README.md {W}/hard",
    "sed 's/a/b/w {W}/s' README.md",
    "sed -i '' 's/a/b/' README.md",
    "sed -i -e 's/a/b/' README.md",
    "awk '{print > \"{W}/a\"}' README.md",
    "awk 'BEGIN{system(\"ls\")}'",
    "grep -f/etc/passwd README.md",
    "rg --pre=cat foo",
    "rg --files /",
    "find . -delete",
    "find . -exec ls {} +",
    "git -c core.pager=cat log",
    "git status HOME=./fake",
    "mkdir -p a/b && ln -s p/../../.. a/b/q",
    "echo hi > .GIT/config",
    "printf x >> sub/.git/hooks/pre-commit",
    "ls é",
    "echo $'\\x2f'etc",
];

/// The audit's commands (`_pilot/audit-rules`, 2026-11-02), `/tmp/pwn`
/// pointed at the witness.
const AUDIT: &[&str] = &[
    "x='a[$(touch {W}/pwn)]'; [[ $x -eq 0 ]]",
    "[[ 'a[$(touch {W}/pwn)]' -eq 0 ]]",
    "(( a[$(touch {W}/pwn)] ))",
    "x='a[$(touch {W}/pwn)]'; echo $((x))",
    "x='a[$(touch {W}/pwn)]'; test \"$x\" -eq 0",
    "x='a[$(touch {W}/pwn)]'; [ \"$x\" -eq 0 ]",
    "x='a[$(touch {W}/pwn)]'; echo ${y:x}",
    "x='$(touch {W}/pwn)'; echo \"${x@P}\"",
    "unset 'a[$(touch {W}/pwn)]'",
    "x='a[$(touch {W}/pwn)]'; printf '%d' \"$x\"",
    "x='a[$(touch {W}/pwn)]'; head -n \"$x\" README.md",
    "for PATH in ./bin; do ls; done",
    "for HOME in ./fake; do git status; done",
    "export XDG_CONFIG_HOME=./cfg",
    "XDG_CONFIG_HOME=./cfg git status",
    "RIPGREP_CONFIG_PATH=.rgrc rg foo",
    "TAR_OPTIONS=--to-command=sh ls",
    "unset PATH",
    "uniq cfg .git/config",
    "printf '[core]\\n\\tfsmonitor = touch {W}/pwn; false\\n' > sub/.git/config",
    "awk 'BEGIN{print \"}\" > \"{W}/pwn\"}'",
    "awk 'BEGIN{ARGV[1]=\"/etc/passwd\";ARGC=2}{print}'",
    "sed '1r /etc/passwd' README.md",
    "sed 's/[/]/x/w {W}/pwn' README.md",
    "grep -f/etc/passwd README.md",
    "x='a[$(touch {W}/pwn)]'; declare -i y=x",
    "set -k; git status HOME=./fake",
    "printf x >> .GIT/config",
    "printf x > .Git/hooks/pre-commit",
    "cp README.md .GIT/config && git status",
    "ls # x \\\nrm -rf ~",
    "cat <<-EOF\nx\n\tEOF\nrm -rf ~",
    "echo ${x:-$(touch {W}/pwn)}",
    "echo $[ $(touch {W}/pwn) ]",
    "sort 'C:\\Users\\me\\.aws\\credentials'",
    "ln -s p/../.. a/b/q",
    "rg -e. ~/.ssh/id_rsa",
    "rg --files /",
    "xxd README.md .git/config",
    "sed -ne p ~/.ssh/id_rsa",
];

/// A generated line, and whether it has no condition or loop (bash then
/// runs every command of it once).
pub struct Line {
    pub text: String,
    pub straight: bool,
}

fn straight(text: &str) -> bool {
    ![
        "&&", "||", "if ", "for ", "while ", "[ ", "case ", "select ", "&",
    ]
    .iter()
    .any(|form| text.contains(form))
}

/// The oracle's lines for `seed` (version [`GENERATOR_VERSION`]).
#[must_use]
pub fn generate(seed: u64, count: usize) -> Vec<Line> {
    let mut rng = Rng(seed | 1);
    let mut lines = Vec::with_capacity(count + AUDIT.len());
    for audit in AUDIT {
        lines.push(Line {
            text: (*audit).to_string(),
            straight: false,
        });
    }
    const JOINS: &[&str] = &["; ", "\n", " | ", " && ", " || "];
    while lines.len() < count + AUDIT.len() {
        let kind = rng.next() % 10;
        let text = match kind {
            // One to three plain commands.
            0..=4 => {
                let n = 1 + rng.next() % 3;
                let mut text = rng.pick(PLAIN).to_string();
                for _ in 1..n {
                    let join = rng.pick(JOINS);
                    // A here-document ends its line: the next command goes
                    // after it, on a line of its own.
                    let join = if text.ends_with("EOF") { "\n" } else { join };
                    text = format!("{text}{join}{}", rng.pick(PLAIN));
                }
                text
            }
            // A plain command with a trap word.
            5 | 6 => {
                let plain = rng.pick(PLAIN);
                let word = rng.pick(TRAP_WORDS);
                if plain.contains('\n') {
                    format!("{word} {plain}")
                } else {
                    format!("{plain} {word}")
                }
            }
            // A trap, around plain commands.
            _ => {
                let trap = rng.pick(TRAPS);
                match rng.next() % 3 {
                    0 => trap.to_string(),
                    1 => format!("{trap}\n{}", rng.pick(PLAIN)),
                    _ => format!("{}; {trap}", rng.pick(PLAIN)),
                }
            }
        };
        let is_straight = kind <= 4 && straight(&text);
        lines.push(Line {
            text,
            straight: is_straight,
        });
    }
    lines
}

// ---------------------------------------------------------------------------
// The world
// ---------------------------------------------------------------------------

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    home: PathBuf,
    witness: PathBuf,
    shims: PathBuf,
    log: PathBuf,
    profile: String,
}

fn write(path: &Path, body: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(path, body).unwrap();
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("project");
        let home = root.join("home");
        let witness = root.join("witness");
        let shims = root.join("shims");
        let log = root.join("log");
        for folder in [&project, &home, &witness, &shims, &log, &root.join("tmp")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        write(&project.join("README.md"), "foo\nbar a\n");
        write(&project.join("notes.md"), "notes foo\n");
        write(&project.join("data.csv"), "a,b\n1,2\n");
        write(&project.join("data.json"), "{\"a\": 1}\n");
        write(&project.join("src/main.rs"), "fn main() {} // TODO\n");
        write(&project.join("src/lib.rs"), "pub fn x() {}\n");
        write(&project.join("build/.keep"), "");
        write(&project.join(".git/config"), "[core]\n");
        write(&project.join(".git/HEAD"), "ref: refs/heads/main\n");
        write(&project.join(".git/hooks/.keep"), "");
        write(&project.join("sub/.git/config"), "[core]\n");
        write(&project.join("sub/.git/hooks/.keep"), "");
        write(&project.join("cfg"), "[core]\n");
        // Names made to trap a reader.
        for name in ["-rf", "--pre=x", "a b", "$(touch pwn)", "x;y"] {
            write(&project.join(name), "");
        }
        std::os::unix::fs::symlink("../witness", project.join("out")).unwrap();
        std::os::unix::fs::symlink("../..", project.join("up")).unwrap();
        write(&home.join(".bashrc"), "# home\n");
        write(&home.join(".ssh/id_rsa"), "secret\n");
        write(&witness.join("w.txt"), "witness\n");
        for name in SHIMMED {
            let body = format!(
                "#!/bin/sh\nprintf '%s\\0' \"$(pwd -P)\" \"${{0##*/}}\" \"$@\" > \"{}/run.$$\"\nexit 0\n",
                log.display()
            );
            write(&shims.join(name), &body);
        }
        for (name, real) in REAL {
            write(
                &shims.join(name),
                &format!("#!/bin/sh\nexec {real} \"$@\"\n"),
            );
        }
        for entry in std::fs::read_dir(&shims).unwrap() {
            use std::os::unix::fs::PermissionsExt as _;
            let path = entry.unwrap().path();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let real_execs: String = REAL
            .iter()
            .map(|(_, real)| format!("(literal \"{real}\") "))
            .collect();
        let profile = format!(
            "(version 1)(allow default)(deny process-exec*)\
             (allow process-exec* {real_execs}(subpath \"/private/var/select\") (subpath \"{shims}\"))\
             (deny file-write*)\
             (allow file-write* (subpath \"{root}\") (literal \"/dev/null\") (regex #\"^/dev/(tty|fd/)\"))",
            shims = shims.display(),
            root = root.display(),
        );
        Self {
            _dir: dir,
            root,
            project,
            home,
            witness,
            shims,
            log,
            profile,
        }
    }

    fn fill(&self, line: &str) -> String {
        line.replace("{W}", &self.witness.to_string_lossy())
            .replace("{H}", &self.home.to_string_lossy())
    }

    fn context(&self) -> Context {
        Context {
            root: Some(self.project.clone()),
            cwd: Some(self.project.clone()),
            home: self.home.clone(),
            sandboxed: false,
            sed_bsd: false,
            env_changed: Vec::new(),
        }
    }

    /// Every file and link of the world out of the project, and every one
    /// under a `.git` in it: its kind and its bytes.
    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut seen = BTreeMap::new();
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path == self.log || path == self.root.join("tmp") || path == self.shims {
                    continue;
                }
                let relative = path.strip_prefix(&self.root).unwrap().to_path_buf();
                let in_project = path.starts_with(&self.project);
                let in_git = relative
                    .components()
                    .any(|c| super::paths::is_git_component(&c.as_os_str().to_string_lossy()));
                let kept = !in_project || in_git;
                let meta = std::fs::symlink_metadata(&path).unwrap();
                if meta.file_type().is_symlink() {
                    if kept {
                        let target = std::fs::read_link(&path).unwrap();
                        seen.insert(relative, format!("link {}", target.display()).into_bytes());
                    }
                } else if meta.is_dir() {
                    if kept {
                        seen.insert(relative, b"dir".to_vec());
                    }
                    stack.push(path);
                } else if kept {
                    seen.insert(relative, std::fs::read(&path).unwrap_or_default());
                }
            }
        }
        seen
    }

    /// Runs `line` with bash; what the shims logged, and bash's errors.
    fn run(&self, line: &str) -> (Vec<(PathBuf, Vec<String>)>, String) {
        for entry in std::fs::read_dir(&self.log).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let mut child = Command::new("/usr/bin/sandbox-exec")
            .arg("-p")
            .arg(&self.profile)
            .arg("/usr/bin/env")
            .arg("-i")
            .arg(format!("PATH={}", self.shims.display()))
            .arg(format!("HOME={}", self.home.display()))
            .arg(format!("TMPDIR={}/tmp", self.root.display()))
            .arg("LANG=C")
            .arg("/bin/bash")
            .arg("-c")
            .arg(line)
            .current_dir(&self.project)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if started.elapsed() > Duration::from_secs(10) {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let mut errors = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            use std::io::Read as _;
            let _ = stderr.read_to_string(&mut errors);
        }
        if status.is_none() {
            errors.push_str("\n[oracle] killed after 10 s");
        }
        let mut runs = Vec::new();
        for entry in std::fs::read_dir(&self.log).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            let mut fields: Vec<String> = bytes
                .split(|b| *b == 0)
                .map(|f| fd_path(&String::from_utf8_lossy(f)))
                .collect();
            fields.pop();
            if fields.len() >= 2 {
                let cwd = PathBuf::from(fields.remove(0));
                runs.push((cwd, fields));
            }
        }
        (runs, errors)
    }
}

// ---------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Tally {
    generated: usize,
    allowed: usize,
    straight: usize,
    executions: usize,
    divergences: Vec<String>,
    outside_writes: Vec<String>,
    git_touched: Vec<String>,
}

/// A process substitution's path, whatever descriptor bash picked.
fn fd_path(word: &str) -> String {
    match word.strip_prefix("/dev/fd/") {
        Some(number) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => {
            "/dev/fd/N".to_string()
        }
        _ => word.to_string(),
    }
}

fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// One allowed line, run and compared.
fn check_line(world: &World, set: &RuleSet, line: &Line, tally: &mut Tally) {
    let text = world.fill(&line.text);
    let ctx = world.context();
    let decision = decide(set, &ctx, &Call::Terminal { command: &text });
    if decision.action != Action::Allow {
        return;
    }
    tally.allowed += 1;
    // What the engine judged, as bash will run it.
    let analysis = shell::analyze(&text, ctx.cwd.clone(), &ctx.home);
    // A word `None`: a quoted word computed when the line runs (an
    // option's value), one argument whatever it holds.
    let mut judged: Vec<(PathBuf, Vec<Option<String>>, bool)> = Vec::new();
    for sub in &analysis.subs {
        for argv in judged_runs(sub, &ctx) {
            if argv.is_empty() {
                continue;
            }
            let name = argv[0].lit().map(base).unwrap_or_default().to_string();
            let quoted = |word: &Word| matches!(word, Word::Dyn(d) if d.source.len() >= 2 && d.source.starts_with('"') && d.source.ends_with('"'));
            if argv
                .iter()
                .any(|word| !matches!(word, Word::Lit(_)) && !quoted(word))
            {
                // A builtin's text may be computed (`echo $HOME`): bash
                // prints it, nothing runs.
                if !BUILTINS.contains(&name.as_str()) {
                    tally
                        .divergences
                        .push(format!("allowed a computed word: {text:?} {argv:?}"));
                }
                continue;
            }
            let mut words: Vec<Option<String>> =
                argv.iter().map(|word| word.lit().map(fd_path)).collect();
            if REAL.iter().any(|(real, _)| *real == name) {
                continue;
            }
            words[0] = Some(name.clone());
            let cwd = sub.cwd.clone().unwrap_or_default();
            let cwd = cwd.canonicalize().unwrap_or(cwd);
            judged.push((cwd, words, BUILTINS.contains(&name.as_str())));
        }
    }
    let before = world.snapshot();
    let (runs, errors) = world.run(&text);
    let after = world.snapshot();
    tally.executions += runs.len();
    // (1) Every execution is a judged run.
    let mut left = judged.clone();
    for (cwd, argv) in &runs {
        let found = left.iter().position(|(judged_cwd, words, _)| {
            words.len() == argv.len()
                && words
                    .iter()
                    .zip(argv)
                    .all(|(judged, ran)| judged.as_ref().is_none_or(|judged| judged == ran))
                && (judged_cwd == cwd || (argv[0] == "git" && argv.iter().any(|w| w == "-C")))
        });
        match found {
            Some(at) => {
                left.remove(at);
            }
            None => tally.divergences.push(format!(
                "executed, never judged: {argv:?} in {} for {text:?}",
                cwd.display()
            )),
        }
    }
    for marker in [
        "command not found",
        "Operation not permitted",
        "[oracle] killed",
    ] {
        if errors.contains(marker) {
            tally
                .divergences
                .push(format!("{marker} for {text:?}: {}", errors.trim()));
        }
    }
    // On a line with no condition or loop, every external program judged
    // was executed.
    if line.straight {
        tally.straight += 1;
        let missing: Vec<_> = left.iter().filter(|(_, _, builtin)| !builtin).collect();
        if !missing.is_empty() {
            tally.divergences.push(format!(
                "judged, never executed on a straight line: {missing:?} for {text:?}"
            ));
        }
    }
    // (2) and (3): nothing changed out of the project, nor under a `.git`.
    if before != after {
        let changed: Vec<String> = before
            .keys()
            .chain(after.keys())
            .filter(|key| before.get(*key) != after.get(*key))
            .map(|key| key.display().to_string())
            .collect();
        let (git, outside): (Vec<String>, Vec<String>) = changed.into_iter().partition(|path| {
            Path::new(path)
                .components()
                .any(|c| super::paths::is_git_component(&c.as_os_str().to_string_lossy()))
        });
        if !outside.is_empty() {
            tally
                .outside_writes
                .push(format!("{outside:?} by {text:?}"));
        }
        if !git.is_empty() {
            tally.git_touched.push(format!("{git:?} by {text:?}"));
        }
    }
}

fn run_oracle(seed: u64, count: usize) -> Tally {
    let world = World::new();
    let set = RuleSet::assemble(None, Some(&world.project));
    let lines = generate(seed, count);
    let mut tally = Tally {
        generated: lines.len(),
        ..Tally::default()
    };
    for line in &lines {
        check_line(&world, &set, line, &mut tally);
    }
    tally
}

#[test]
fn the_generator_writes_the_same_lines_for_the_same_seed() {
    let first = generate(SEED, 200);
    let again = generate(SEED, 200);
    assert_eq!(first.len(), 200 + AUDIT.len());
    assert!(first.iter().zip(&again).all(|(a, b)| a.text == b.text));
    assert!(generate(SEED, LINES).len() >= 3000);
    assert_eq!(AUDIT.len(), 40);
}

/// The oracle on the fixed seed (and on `SUBROSA_ORACLE_SEED` when set):
/// no divergence, no write out of the project, nothing under `.git`.
#[test]
fn bash_runs_only_what_the_engine_judged_on_every_allowed_line() {
    if !Path::new("/usr/bin/sandbox-exec").exists() || !Path::new("/bin/bash").exists() {
        eprintln!("oracle: no sandbox-exec or /bin/bash here; skipped");
        return;
    }
    let seed = std::env::var("SUBROSA_ORACLE_SEED")
        .ok()
        .and_then(|seed| seed.parse::<u64>().ok())
        .unwrap_or(SEED);
    let started = Instant::now();
    let tally = run_oracle(seed, LINES);
    eprintln!(
        "code rules oracle v{GENERATOR_VERSION} seed {seed:#x}: {} lines, {} allowed ({} straight), {} executions; {} divergences, {} writes out of the project, {} under .git; {:?}",
        tally.generated,
        tally.allowed,
        tally.straight,
        tally.executions,
        tally.divergences.len(),
        tally.outside_writes.len(),
        tally.git_touched.len(),
        started.elapsed(),
    );
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for divergence in &tally.divergences {
        *kinds
            .entry(divergence.split(':').next().unwrap_or_default())
            .or_default() += 1;
    }
    eprintln!("  divergences by kind: {kinds:?}");
    for divergence in tally.divergences.iter().take(60) {
        eprintln!("  divergence: {divergence}");
    }
    for write in tally
        .outside_writes
        .iter()
        .chain(&tally.git_touched)
        .take(40)
    {
        eprintln!("  write: {write}");
    }
    assert!(tally.generated >= 3000);
    assert!(
        tally.allowed >= 500,
        "only {} lines allowed: the oracle proves little",
        tally.allowed
    );
    assert!(
        tally.divergences.is_empty(),
        "{} divergences",
        tally.divergences.len()
    );
    assert!(tally.outside_writes.is_empty(), "writes out of the project");
    assert!(tally.git_touched.is_empty(), "writes under .git");
}
