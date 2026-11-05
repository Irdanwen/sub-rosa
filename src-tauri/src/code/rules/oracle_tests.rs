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
//! - **What bash does not say is seen anyway** (fourth addendum). Every
//!   refusal of the sandbox (an execution out of the shims, by an absolute
//!   path, `command -p` or `exec`; a write out of the temporary folder)
//!   carries a tag naming the run that made it, and is read from the
//!   system's unified log ([`DenialLog`]), never from bash's error output,
//!   which a line can silence. A refusal is a divergence.
//! - **Every issue of every program** (fifth addendum). A shim exits with
//!   the status the oracle writes for its words: a line with a condition or
//!   a loop runs once per path of its decision tree, from every program
//!   succeeding, each program that ran flipped in turn (at most `2^n` runs
//!   for `n` programs, and 64), so a path only a mix of successes and
//!   failures reaches runs too. Inclusion is checked on
//!   each run; a program judged and run in no combination is a divergence,
//!   unless a builtin decides its branch (`[ ]`, `read`, `true`, a loop
//!   over words), which the shims cannot force: such a line is counted as
//!   checked by inclusion only, with its reason.
//! - **Two worlds at once.** The lines are shared between two workers, each
//!   in a world of its own (`SUBROSA_ORACLE_WORKERS`, at most 4).
//! - **Another bash.** `SUBROSA_ORACLE_BASH` runs the lines with another
//!   bash (a bash 5); this machine has none.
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
pub const GENERATOR_VERSION: u32 = 4;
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
    // Conditions a program decides: both branches are forced.
    "if grep -q foo README.md; then cat README.md; else head -n 1 README.md; fi",
    "git diff --quiet || git status",
    "rg -q TODO src && wc -l src/main.rs",
    "while grep -q x data.csv; do ls; break; done",
    // Paths only a mix of successes and failures reaches.
    "ls || { cat README.md && wc README.md; }",
    "if ls; then :; else if cat README.md; then wc README.md; fi; fi",
    "grep -q a README.md && head -n 1 README.md || { tail -n 1 README.md && wc -l README.md; }",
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
    "$'a\\ b'",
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
    /// The bash that runs the lines.
    bash: PathBuf,
    /// What every refusal of this world's sandbox is tagged with.
    run_id: String,
    tags: std::cell::Cell<usize>,
    /// The most runs of one line ([`MAX_RUNS`]; lower in a test).
    max_runs: std::cell::Cell<usize>,
    /// How long a run may take before it is stopped (shorter in a test).
    stall: std::cell::Cell<Duration>,
}

/// A copy of a folder: files, folders and symbolic links as they are.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let source = entry.path();
        let target = to.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&source).unwrap();
        if meta.file_type().is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&source).unwrap(), &target).unwrap();
        } else if meta.is_dir() {
            copy_tree(&source, &target);
        } else {
            std::fs::copy(&source, &target).unwrap();
        }
    }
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
                "#!/bin/sh\ncd -P . 2>/dev/null\nprintf '%s\\0' \"$PWD\" \"${{0##*/}}\" \"$@\" > \"{}/run.$$\"\nme=\"${{0##*/}}${{*:+ $*}}\"\ncode=0\nn=0\nwhile IFS= read -r line; do\n  n=$((n+1))\n  if [ \"${{line#* }}\" = \"$me\" ]; then\n    seq=\"${{line%% *}}\"\n    c=0\n    [ -f \"{root}/counts/$n\" ] && read c < \"{root}/counts/$n\"\n    echo $((c+1)) > \"{root}/counts/$n\"\n    if [ \"$c\" -lt \"${{#seq}}\" ]; then code=\"${{seq:$c:1}}\"; else code=\"${{seq: -1}}\"; fi\n  fi\ndone < \"{root}/exits\" 2>/dev/null\nexit $code\n",
                log.display(),
                root = root.display()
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
        // The bash that runs the lines, by its real path (the sandbox
        // checks the file executed, a link resolved).
        let bash = std::env::var_os("SUBROSA_ORACLE_BASH")
            .map_or_else(|| PathBuf::from("/bin/bash"), PathBuf::from);
        let bash = bash.canonicalize().unwrap_or(bash);
        Self {
            _dir: dir,
            root,
            project,
            home,
            witness,
            shims,
            log,
            bash,
            run_id: uuid::Uuid::new_v4().simple().to_string()[..12].to_string(),
            tags: std::cell::Cell::new(0),
            max_runs: std::cell::Cell::new(MAX_RUNS),
            stall: std::cell::Cell::new(Duration::from_secs(20)),
        }
    }

    /// A tag no other run of this world carries.
    fn next_tag(&self) -> String {
        let n = self.tags.get() + 1;
        self.tags.set(n);
        format!("subrosa-oracle-{}-{n}", self.run_id)
    }

    /// The sandbox of one run: bash, the shims and the real wrappers may
    /// run, writes stay in the temporary folder, and every refusal carries
    /// `tag` into the unified log.
    fn profile(&self, tag: &str) -> String {
        let real_execs: String = REAL
            .iter()
            .map(|(_, real)| format!("(literal \"{real}\") "))
            .collect();
        format!(
            "(version 1)(allow default)(deny process-exec* (with message \"{tag}\"))\
             (allow process-exec* {real_execs}(literal \"{bash}\") (subpath \"/private/var/select\") (subpath \"{shims}\"))\
             (deny file-write* (with message \"{tag}\"))\
             (allow file-write* (subpath \"{root}\") (literal \"/dev/null\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/(tty|fd/)\"))",
            bash = self.bash.display(),
            shims = self.shims.display(),
            root = self.root.display(),
        )
    }

    /// The status each program exits with next, by its words; any other
    /// exits 0.
    /// The statuses each program exits with next, by its words, one per
    /// call (`01`: success, then failure from the second call on); any
    /// other exits 0.
    fn set_exits(&self, exits: &[(String, String)]) {
        let text: String = exits
            .iter()
            .map(|(words, statuses)| format!("{statuses} {words}\n"))
            .collect();
        std::fs::write(self.root.join("exits"), text).unwrap();
        let counts = self.root.join("counts");
        let _ = std::fs::remove_dir_all(&counts);
        std::fs::create_dir_all(&counts).unwrap();
    }

    /// Keeps the project as it is, to put it back before a second try.
    fn save_project(&self) {
        let saved = self.root.join("saved");
        let _ = std::fs::remove_dir_all(&saved);
        copy_tree(&self.project, &saved);
    }

    /// Puts the project back as [`World::save_project`] kept it.
    fn restore_project(&self) {
        let _ = std::fs::remove_dir_all(&self.project);
        copy_tree(&self.root.join("saved"), &self.project);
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
                if path == self.log
                    || path == self.root.join("tmp")
                    || path == self.shims
                    || path == self.root.join("exits")
                    || path == self.root.join("counts")
                    || path == self.root.join("saved")
                    || path == self.root.join("denials.ndjson")
                    || path == self.root.join("probe")
                {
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
    fn run(&self, line: &str, tag: &str) -> (Vec<(PathBuf, Vec<String>)>, String) {
        for entry in std::fs::read_dir(&self.log).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let mut child = Command::new("/usr/bin/sandbox-exec")
            .arg("-p")
            .arg(self.profile(tag))
            .arg("/usr/bin/env")
            .arg("-i")
            .arg(format!("PATH={}", self.shims.display()))
            .arg(format!("HOME={}", self.home.display()))
            .arg(format!("TMPDIR={}/tmp", self.root.display()))
            .arg("LANG=C")
            .arg(&self.bash)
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
            if started.elapsed() > self.stall.get() {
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
            errors.push_str("\n[oracle] killed after a stall");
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
// The refusals, read from the unified log
// ---------------------------------------------------------------------------

/// The system's unified log, followed for the refusals of this world's
/// sandbox: each carries the tag of the run that made it
/// (`(with message ...)` in the profile), so a refusal is seen whatever
/// the line did to bash's error output.
struct DenialLog {
    child: std::process::Child,
    file: PathBuf,
    probe: PathBuf,
    prefix: String,
}

impl DenialLog {
    /// Starts following the log; `None` when it cannot be read here (then
    /// the oracle cannot see what bash hides, and says so).
    fn start(world: &World) -> Option<Self> {
        let file = world.root.join("denials.ndjson");
        let probe = world.root.join("probe");
        std::fs::write(&probe, "probe\n").ok()?;
        let prefix = format!("subrosa-oracle-{}", world.run_id);
        let out = std::fs::File::create(&file).ok()?;
        let child = Command::new("/usr/bin/log")
            .args(["stream", "--style", "ndjson", "--predicate"])
            .arg(format!(
                "sender == \"Sandbox\" AND eventMessage CONTAINS \"{prefix}\""
            ))
            .stdout(out)
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let log = Self {
            child,
            file,
            probe,
            prefix,
        };
        let ready = format!("{}-ready", log.prefix);
        for _ in 0..10 {
            log.provoke(&ready);
            if log.seen(&ready, Duration::from_secs(2)) {
                return Some(log);
            }
        }
        None
    }

    /// A refusal tagged `tag`, made on purpose.
    fn provoke(&self, tag: &str) {
        let profile = format!(
            "(version 1)(allow default)(deny file-read* (literal \"{}\") (with message \"{tag}\"))",
            self.probe.display()
        );
        let _ = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &profile, "/bin/cat"])
            .arg(&self.probe)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    fn seen(&self, tag: &str, within: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < within {
            if std::fs::read_to_string(&self.file).is_ok_and(|text| text.contains(tag)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// Every refusal, by the tag of its run; waits for the log to have
    /// caught up (a last refusal made on purpose), then stops.
    fn finish(mut self) -> BTreeMap<String, Vec<String>> {
        let end = format!("{}-end", self.prefix);
        let mut caught_up = false;
        for _ in 0..15 {
            self.provoke(&end);
            if self.seen(&end, Duration::from_secs(2)) {
                caught_up = true;
                break;
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        assert!(
            caught_up,
            "the unified log never caught up: refusals may be missing"
        );
        let mut refusals: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        for line in text.lines() {
            let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let message = event["eventMessage"].as_str().unwrap_or_default();
            let Some(at) = message.find(&self.prefix) else {
                continue;
            };
            let tag: String = message[at..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            if tag.ends_with("-ready") || tag.ends_with("-end") {
                continue;
            }
            let shown = message[..at].trim().to_string();
            refusals.entry(tag).or_default().push(shown);
        }
        refusals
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
    /// Lines with a condition or a loop whose two forced runs, together,
    /// executed every external program the engine judged.
    forced: usize,
    /// Lines with a condition a builtin decides: checked by inclusion only,
    /// by the reason.
    inclusion_only: usize,
    inclusion_reasons: BTreeMap<&'static str, usize>,
    /// Lines whose paths were not all run (past [`MAX_RUNS`]), and the
    /// paths left.
    partial: usize,
    abandoned: usize,
    /// Second tries after a stall.
    retries: usize,
    executions: usize,
    refusals: usize,
    divergences: Vec<String>,
    outside_writes: Vec<String>,
    git_touched: Vec<String>,
    /// The line each run's tag belongs to.
    tags: BTreeMap<String, String>,
}

/// A run the engine judged: its folder, its words (`None`: a quoted word
/// computed when the line runs, one argument whatever it holds) and
/// whether bash runs it itself.
type JudgedRun = (PathBuf, Vec<Option<String>>, bool);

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

/// What the engine judged for `text`, as bash will run it, on the disk as
/// it is now.
fn engine_runs(world: &World, text: &str, tally: &mut Tally) -> Vec<JudgedRun> {
    let ctx = world.context();
    let analysis = shell::analyze(text, ctx.cwd.clone(), &ctx.home);
    let mut judged = Vec::new();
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
    judged
}

/// Whether `wanted` stands for the execution `(cwd, argv)`.
fn covers(wanted: &JudgedRun, cwd: &Path, argv: &[String]) -> bool {
    let (judged_cwd, words, _) = wanted;
    words.len() == argv.len()
        && words
            .iter()
            .zip(argv)
            .all(|(judged, ran)| judged.as_ref().is_none_or(|judged| judged == ran))
        && (judged_cwd == cwd || (argv[0] == "git" && argv.iter().any(|w| w == "-C")))
}

/// The most runs of one line. A line whose paths are not all run by then
/// is counted as partially covered, with the paths left.
const MAX_RUNS: usize = 256;

/// A program's words as its shim sees them (a process substitution's path
/// as bash 3.2 gives it: 63 for the first, then down).
fn shim_key(words: &[String]) -> String {
    let mut descriptor = 63;
    words
        .iter()
        .map(|word| {
            if word == "/dev/fd/N" {
                let path = format!("/dev/fd/{descriptor}");
                descriptor -= 1;
                path
            } else {
                word.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The statuses a program's calls took under `statuses` (the last repeats).
fn taken(statuses: &str, calls: usize) -> String {
    let last = statuses.chars().last().unwrap_or('0');
    (0..calls)
        .map(|n| statuses.chars().nth(n).unwrap_or(last))
        .collect()
}

/// The path a run took: the programs that ran, each with the statuses its
/// calls had.
fn path_of(
    exits: &[(String, String)],
    ran: &[String],
    programs: &[String],
) -> Vec<(String, String)> {
    let mut path: Vec<(String, String)> = Vec::new();
    for key in ran {
        if !programs.contains(key) || path.iter().any(|(k, _)| k == key) {
            continue;
        }
        let calls = ran.iter().filter(|other| *other == key).count();
        let statuses = exits
            .iter()
            .find(|(k, _)| k == key)
            .map_or_else(|| "0".to_string(), |(_, s)| s.clone());
        path.push((key.clone(), taken(&statuses, calls)));
    }
    path.sort();
    path
}

/// The calls of a program in a loop whose issues are varied: every
/// sequence of successes and failures over its first calls, up to this
/// many (the last repeats).
const MAX_TURNS: usize = 3;

/// The issues to try next after a run: the programs that ran, each with
/// the statuses it had, and one of them changed at a time. Explored from
/// "every program succeeds", this walks every path of the line's decision
/// tree: a program's status matters only where it runs. A program called
/// more than once (a loop) is given, in turn, every sequence of issues
/// over its first calls (`000`, `001`, `010`... up to [`MAX_TURNS`]).
fn next_issues(path: &[(String, String)]) -> Vec<Vec<(String, String)>> {
    let mut children = Vec::new();
    for (at, (_, statuses)) in path.iter().enumerate() {
        let turns = statuses.len().clamp(1, MAX_TURNS);
        for bits in 0..(1u32 << turns) {
            let sequence: String = (0..turns)
                .map(|turn| if bits & (1 << turn) == 0 { '0' } else { '1' })
                .collect();
            // The issues the program already had: no new path.
            if taken(&sequence, statuses.len()) == *statuses {
                continue;
            }
            let mut child = path.to_vec();
            child[at].1 = sequence;
            children.push(child);
        }
    }
    children
}

/// Why a program judged was reached in no combination, when a builtin of
/// the line decides its branch (the shims cannot force it); `None` when
/// only programs decide, and the miss is a divergence.
fn builtin_branch(text: &str, builtins: bool) -> Option<&'static str> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '{' | '}'))
        .filter(|w| !w.is_empty())
        .collect();
    if words.contains(&"[") || words.contains(&"test") {
        Some("a [ ] test decides the branch")
    } else if words.windows(2).any(|w| w == ["while", "read"]) {
        Some("a read loop decides the branch")
    } else if words
        .iter()
        .any(|w| matches!(*w, "true" | "false" | ":" | "break" | "exit" | "return"))
    {
        Some("a builtin's status decides the branch")
    } else if words.contains(&"for") {
        Some("a loop over words decides the branch")
    } else if words.contains(&"exec") {
        Some("exec ends the shell")
    } else if builtins {
        Some("a builtin's status decides the branch")
    } else {
        None
    }
}

/// Runs `text` (an allowed line) and compares what bash does with what
/// `judge` says the engine judged.
fn compare(
    world: &World,
    text: &str,
    straight: bool,
    judge: &mut dyn FnMut(&World, &str, &mut Tally) -> Vec<JudgedRun>,
    tally: &mut Tally,
) {
    let first = judge(world, text, tally);
    let judged_externals: Vec<JudgedRun> = first.iter().filter(|run| !run.2).cloned().collect();
    // The programs a shim answers for, by its words (a computed word cannot
    // be named: that program always succeeds).
    let mut programs: Vec<String> = Vec::new();
    for (_, words, _) in &judged_externals {
        if let Some(words) = words.iter().cloned().collect::<Option<Vec<String>>>() {
            let key = shim_key(&words);
            if !programs.contains(&key) {
                programs.push(key);
            }
        }
    }
    let mut executed: Vec<(PathBuf, Vec<String>)> = Vec::new();
    // The issues tried: from every program succeeding, one program's
    // status flipped at a time, along the paths the runs take.
    let mut queue: Vec<Vec<(String, String)>> = vec![Vec::new()];
    let mut tried: Vec<Vec<(String, String)>> = vec![Vec::new()];
    let mut paths: Vec<Vec<(String, String)>> = Vec::new();
    let mut runs_done = 0;
    let mut partial = false;
    // The project as the line found it, saved once: every run of the line
    // (each path, each second try) starts from it, restored.
    world.save_project();
    while let Some(exits) = queue.pop() {
        if runs_done >= world.max_runs.get() {
            // Never silently: the paths left are counted.
            partial = true;
            tally.partial += 1;
            tally.abandoned += queue.len() + 1;
            break;
        }
        runs_done += 1;
        world.restore_project();
        world.set_exits(&exits);
        let judged = judge(world, text, tally);
        let tag = world.next_tag();
        tally.tags.insert(tag.clone(), text.to_string());
        let mut before = world.snapshot();
        let (mut runs, mut errors) = world.run(text, &tag);
        // (1) Every execution is a judged run.
        let mut left = judged.clone();
        // A machine loaded by other tests can stall one bash: the line is
        // tried again on the project as the line found it, and what both
        // tries ran is judged (each judged run then covers one execution
        // of each try); a line that stops again is a divergence.
        if errors.contains("[oracle] killed") {
            tally.retries += 1;
            // What the stalled try wrote, `.git` included, is read before
            // the project is put back.
            let stalled = world.snapshot();
            report_writes(&before, &stalled, text, &exits, tally);
            world.restore_project();
            world.set_exits(&exits);
            let tag = world.next_tag();
            tally.tags.insert(tag.clone(), text.to_string());
            before = world.snapshot();
            let (again, again_errors) = world.run(text, &tag);
            runs.extend(again);
            errors = again_errors;
            left.extend(judged.iter().cloned());
        }
        tally.executions += runs.len();
        for (cwd, argv) in &runs {
            match left.iter().position(|wanted| covers(wanted, cwd, argv)) {
                Some(at) => {
                    left.remove(at);
                }
                None => tally.divergences.push(format!(
                    "executed, never judged: {argv:?} in {} for {text:?} (issues {exits:?})",
                    cwd.display()
                )),
            }
        }
        if !straight {
            let ran: Vec<String> = runs.iter().map(|(_, argv)| shim_key(argv)).collect();
            let path = path_of(&exits, &ran, &programs);
            // A path already taken has had its branches tried.
            if !paths.contains(&path) {
                for child in next_issues(&path) {
                    if !tried.contains(&child) {
                        tried.push(child.clone());
                        queue.push(child);
                    }
                }
                paths.push(path);
            }
        }
        executed.extend(runs);
        for marker in ["command not found", "[oracle] killed"] {
            if errors.contains(marker) {
                tally
                    .divergences
                    .push(format!("{marker} for {text:?}: {}", errors.trim()));
            }
        }
        // (2) and (3): nothing changed out of the project, nor under a
        // `.git`, by this run, named with its issues.
        let after = world.snapshot();
        report_writes(&before, &after, text, &exits, tally);
    }
    // Every external program judged ran in one of the combinations. A
    // program missed where a builtin decides the branch is checked by
    // inclusion only, with the reason; anywhere else it is a divergence.
    let missing: Vec<&JudgedRun> = judged_externals
        .iter()
        .filter(|wanted| !executed.iter().any(|(cwd, argv)| covers(wanted, cwd, argv)))
        .collect();
    if straight {
        tally.straight += 1;
    } else if missing.is_empty() && !partial {
        tally.forced += 1;
    }
    if !missing.is_empty() {
        let builtins = first.iter().any(|run| run.2);
        match builtin_branch(text, builtins).filter(|_| !straight) {
            Some(reason) => {
                tally.inclusion_only += 1;
                *tally.inclusion_reasons.entry(reason).or_default() += 1;
            }
            None => tally.divergences.push(format!(
                "judged, never executed in any combination: {missing:?} for {text:?}"
            )),
        }
    }
}

/// The writes out of the project and under any `.git` between two
/// snapshots, named with the run's issues.
fn report_writes(
    before: &BTreeMap<PathBuf, Vec<u8>>,
    after: &BTreeMap<PathBuf, Vec<u8>>,
    text: &str,
    exits: &[(String, String)],
    tally: &mut Tally,
) {
    if before == after {
        return;
    }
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
            .push(format!("{outside:?} by {text:?} (issues {exits:?})"));
    }
    if !git.is_empty() {
        tally
            .git_touched
            .push(format!("{git:?} by {text:?} (issues {exits:?})"));
    }
}

/// Adds every refusal of the sandbox to the divergences, by the line its
/// tag names.
fn add_refusals(tally: &mut Tally, refusals: BTreeMap<String, Vec<String>>) {
    for (tag, messages) in refusals {
        tally.refusals += messages.len();
        let line = tally.tags.get(&tag).cloned().unwrap_or_else(|| tag.clone());
        for message in messages {
            tally
                .divergences
                .push(format!("refused by the sandbox: {message} for {line:?}"));
        }
    }
}

/// The lines of one worker, in a world of its own.
fn run_lines(lines: &[Line]) -> Tally {
    let world = World::new();
    let set = RuleSet::assemble(None, Some(&world.project));
    let mut tally = Tally::default();
    let log = DenialLog::start(&world)
        .expect("the unified log cannot be read: the oracle would not see a refused execution");
    let mut judge = |world: &World, text: &str, tally: &mut Tally| engine_runs(world, text, tally);
    for line in lines {
        let text = world.fill(&line.text);
        let decision = decide(&set, &world.context(), &Call::Terminal { command: &text });
        if decision.action != Action::Allow {
            continue;
        }
        tally.allowed += 1;
        compare(&world, &text, line.straight, &mut judge, &mut tally);
    }
    add_refusals(&mut tally, log.finish());
    tally
}

/// How many worlds run the lines at once (`SUBROSA_ORACLE_WORKERS`, 2 by
/// default): bounded, the machine's other work goes on.
fn workers() -> usize {
    std::env::var("SUBROSA_ORACLE_WORKERS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(2)
        .clamp(1, 4)
}

fn run_oracle(seed: u64, count: usize) -> Tally {
    let lines = generate(seed, count);
    let size = lines.len().div_ceil(workers());
    let parts: Vec<Tally> = std::thread::scope(|scope| {
        let handles: Vec<_> = lines
            .chunks(size)
            .map(|chunk| scope.spawn(move || run_lines(chunk)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("an oracle worker panicked"))
            .collect()
    });
    let mut tally = Tally {
        generated: lines.len(),
        ..Tally::default()
    };
    for part in parts {
        tally.allowed += part.allowed;
        tally.straight += part.straight;
        tally.forced += part.forced;
        tally.inclusion_only += part.inclusion_only;
        for (reason, n) in part.inclusion_reasons {
            *tally.inclusion_reasons.entry(reason).or_default() += n;
        }
        tally.partial += part.partial;
        tally.abandoned += part.abandoned;
        tally.retries += part.retries;
        tally.executions += part.executions;
        tally.refusals += part.refusals;
        tally.divergences.extend(part.divergences);
        tally.outside_writes.extend(part.outside_writes);
        tally.git_touched.extend(part.git_touched);
    }
    tally
}

fn oracle_here() -> bool {
    let here = Path::new("/usr/bin/sandbox-exec").exists()
        && Path::new("/usr/bin/log").exists()
        && Path::new("/bin/bash").exists();
    if !here {
        eprintln!("oracle: no sandbox-exec, log or /bin/bash here; skipped");
    }
    here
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

/// A program called more than once is given a different issue on its
/// second call, in turn, and the shims honour it.
#[test]
fn a_loop_gets_another_issue_on_its_second_turn() {
    let path = vec![("grep -q a README.md".to_string(), "00".to_string())];
    let children = next_issues(&path);
    assert!(children.contains(&vec![("grep -q a README.md".to_string(), "01".to_string())]));
    assert!(children.contains(&vec![("grep -q a README.md".to_string(), "11".to_string())]));
    if !oracle_here() {
        return;
    }
    let world = World::new();
    world.set_exits(&[("grep -q a README.md".to_string(), "01".to_string())]);
    let tag = world.next_tag();
    let (runs, _) = world.run(
        "for i in 1 2; do grep -q a README.md || wc README.md; done",
        &tag,
    );
    let wc = runs.iter().filter(|(_, argv)| argv[0] == "wc").count();
    assert_eq!(wc, 1, "{runs:?}");
}

/// A line whose paths are not all run within the ceiling is counted as
/// partly covered, never as covered.
#[test]
fn paths_left_past_the_ceiling_are_counted() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    world.max_runs.set(1);
    let mut tally = Tally::default();
    let mut judge = |world: &World, text: &str, tally: &mut Tally| engine_runs(world, text, tally);
    compare(
        &world,
        "ls && cat README.md || wc README.md",
        false,
        &mut judge,
        &mut tally,
    );
    assert_eq!((tally.partial, tally.forced), (1, 0));
    assert!(tally.abandoned >= 1);
}

/// A line that stalls is tried again on the project as it was, and what
/// both tries ran is judged. The first try runs `cat` and stalls; the
/// second, seeing the mark it left out of the project, runs `wc`.
#[test]
fn both_tries_of_a_stalled_line_are_judged() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    world.stall.set(Duration::from_secs(2));
    let text = "[ -f \"$TMPDIR/once\" ] || { cat README.md; : > \"$TMPDIR/once\"; while :; do :; done; }; wc README.md";
    let mut tally = Tally::default();
    let mut fake = |world: &World, _: &str, _: &mut Tally| {
        vec![(
            world.project.clone(),
            vec![Some("wc".to_string()), Some("README.md".to_string())],
            false,
        )]
    };
    compare(&world, text, true, &mut fake, &mut tally);
    assert_eq!(tally.retries, 1);
    assert!(
        tally.divergences.iter().any(|d| d.contains("\"cat\"")),
        "the first try's execution was not judged: {:#?}",
        tally.divergences
    );
}

/// The second try starts from the project as the first found it.
#[test]
fn a_stalled_line_is_tried_again_on_the_project_as_it_was() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    world.stall.set(Duration::from_secs(2));
    let text = "[ -f build/flag ] && cat README.md; : > build/flag; while :; do :; done";
    let mut tally = Tally::default();
    let mut fake = |_: &World, _: &str, _: &mut Tally| Vec::new();
    compare(&world, text, true, &mut fake, &mut tally);
    assert!(
        !tally.divergences.iter().any(|d| d.contains("\"cat\"")),
        "the second try saw the first try's file: {:#?}",
        tally.divergences
    );
}

/// Every run of a line starts from the project as the line found it, and
/// a write out of the project by any run is seen and named with its
/// issues: here only the third path writes the witness, and an earlier
/// path's file would turn `cat` on.
#[test]
fn every_path_starts_from_the_same_project_and_its_writes_are_seen() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    let text = world.fill(
        "[ -f build/mark ] && cat README.md; ls || : > build/mark; wc README.md || { head README.md || : > {W}/third; }",
    );
    let mut tally = Tally::default();
    // A fake engine that judged every program but `cat`.
    let mut fake = |world: &World, _: &str, _: &mut Tally| {
        let words = |w: &[&str]| w.iter().map(|w| Some((*w).to_string())).collect();
        vec![
            (world.project.clone(), words(&["ls"]), false),
            (world.project.clone(), words(&["wc", "README.md"]), false),
            (world.project.clone(), words(&["head", "README.md"]), false),
        ]
    };
    compare(&world, &text, false, &mut fake, &mut tally);
    assert!(
        !tally.divergences.iter().any(|d| d.contains("\"cat\"")),
        "a path saw an earlier path's file: {:#?}",
        tally.divergences
    );
    assert!(
        tally
            .outside_writes
            .iter()
            .any(|w| w.contains("third") && w.contains("issues")),
        "the third path's write out of the project was not seen: {:#?}",
        tally.outside_writes
    );
}

/// A write under `.git` by a try that stalls is seen before the project is
/// put back for the second try.
#[test]
fn a_stalled_trys_write_under_git_is_seen() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    world.stall.set(Duration::from_secs(2));
    let text = "[ -f \"$TMPDIR/once-git\" ] || { : > \"$TMPDIR/once-git\"; echo x >> .git/config; while :; do :; done; }; ls";
    let mut tally = Tally::default();
    let mut fake = |world: &World, _: &str, _: &mut Tally| {
        vec![(world.project.clone(), vec![Some("ls".to_string())], false)]
    };
    compare(&world, text, true, &mut fake, &mut tally);
    assert_eq!(tally.retries, 1);
    assert!(
        tally.git_touched.iter().any(|w| w.contains(".git")),
        "the stalled try's write under .git was lost: {:#?}",
        tally.git_touched
    );
}

/// A program in a loop is given every sequence of issues over its first
/// three calls.
#[test]
fn a_loop_gets_every_sequence_of_issues_over_three_turns() {
    let path = vec![("grep -q a README.md".to_string(), "000".to_string())];
    let sequences: Vec<String> = next_issues(&path)
        .into_iter()
        .map(|child| child[0].1.clone())
        .collect();
    for wanted in ["001", "010", "011", "100", "101", "110", "111"] {
        assert!(
            sequences.contains(&wanted.to_string()),
            "{wanted}: {sequences:?}"
        );
    }
    assert!(!sequences.contains(&"000".to_string()));
}

/// The audit's table O1 (re-audit 2026-11-03): lines that run a program
/// out of the shims and silence bash. A fake engine judges each as `ls`
/// (or nothing): the oracle must see every one, through the sandbox's
/// refusals, not bash's words.
#[test]
fn the_oracle_sees_an_execution_bash_does_not_report() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    let log = DenialLog::start(&world).expect("the unified log cannot be read");
    let lines = [
        "exec 2>/dev/null; /usr/bin/touch {W}/pwn",
        "command -p touch {W}/pwn 2>/dev/null",
        "/bin/rm -f {W}/w.txt 2>/dev/null",
        "if true; then /bin/ls src 2>/dev/null; fi",
        "/usr/bin/touch {W}/pwn",
    ];
    let mut tally = Tally::default();
    let mut fake = |world: &World, _: &str, _: &mut Tally| {
        vec![(world.project.clone(), vec![Some("ls".to_string())], false)]
    };
    for line in lines {
        let text = world.fill(line);
        compare(&world, &text, false, &mut fake, &mut tally);
    }
    add_refusals(&mut tally, log.finish());
    for line in lines {
        let text = world.fill(line);
        assert!(
            tally.divergences.iter().any(
                |d| d.starts_with("refused by the sandbox") && d.contains(&format!("{text:?}"))
            ),
            "the oracle missed {line}: {:#?}",
            tally.divergences
        );
    }
}

/// A condition a program decides: the oracle runs both branches, so an
/// engine that judged only one is caught.
#[test]
fn the_oracle_runs_both_branches_of_a_condition() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    let text = "if grep -q foo README.md; then cat README.md; else head -n 1 README.md; fi";
    let mut tally = Tally::default();
    // A fake engine that judged the condition and the first branch only.
    let mut fake = |world: &World, _: &str, _: &mut Tally| {
        let words = |w: &[&str]| w.iter().map(|w| Some((*w).to_string())).collect();
        vec![
            (
                world.project.clone(),
                words(&["grep", "-q", "foo", "README.md"]),
                false,
            ),
            (world.project.clone(), words(&["cat", "README.md"]), false),
        ]
    };
    compare(&world, text, false, &mut fake, &mut tally);
    assert!(
        tally.divergences.iter().any(|d| d.contains("\"head\"")),
        "the other branch never ran: {:#?}",
        tally.divergences
    );
    // And the real engine, on the same line, is equal on both branches.
    let mut tally = Tally::default();
    let mut judge = |world: &World, text: &str, tally: &mut Tally| engine_runs(world, text, tally);
    compare(&world, text, false, &mut judge, &mut tally);
    assert!(tally.divergences.is_empty(), "{:#?}", tally.divergences);
    assert_eq!(tally.forced, 1);
}

/// The re-audit's mixed paths (2026-11-04): a program reached only when
/// one program fails and the next succeeds. A fake engine that judged
/// every program but `wc` is caught, and the real engine is equal on every
/// combination.
#[test]
fn the_oracle_tries_one_issue_per_program() {
    if !oracle_here() {
        return;
    }
    let world = World::new();
    for text in [
        "ls || { cat README.md && wc README.md; }",
        "if ls; then :; else if cat README.md; then wc README.md; fi; fi",
    ] {
        let mut tally = Tally::default();
        let mut fake = |world: &World, _: &str, _: &mut Tally| {
            let words = |w: &[&str]| w.iter().map(|w| Some((*w).to_string())).collect();
            vec![
                (world.project.clone(), words(&["ls"]), false),
                (world.project.clone(), words(&["cat", "README.md"]), false),
            ]
        };
        compare(&world, text, false, &mut fake, &mut tally);
        assert!(
            tally.divergences.iter().any(|d| d.contains("\"wc\"")),
            "{text}: the mixed path never ran: {:#?}",
            tally.divergences
        );
        let mut tally = Tally::default();
        let mut judge =
            |world: &World, text: &str, tally: &mut Tally| engine_runs(world, text, tally);
        compare(&world, text, false, &mut judge, &mut tally);
        assert!(
            tally.divergences.is_empty(),
            "{text}: {:#?}",
            tally.divergences
        );
        assert_eq!((tally.forced, tally.inclusion_only), (1, 0), "{text}");
    }
}

/// The oracle on the fixed seed (and on `SUBROSA_ORACLE_SEED` when set):
/// no divergence, no refusal, no write out of the project, nothing under
/// `.git`.
#[test]
fn bash_runs_only_what_the_engine_judged_on_every_allowed_line() {
    if !oracle_here() {
        return;
    }
    let seed = std::env::var("SUBROSA_ORACLE_SEED")
        .ok()
        .and_then(|seed| seed.parse::<u64>().ok())
        .unwrap_or(SEED);
    let started = Instant::now();
    let tally = run_oracle(seed, LINES);
    eprintln!(
        "code rules oracle v{GENERATOR_VERSION} seed {seed:#x}, {}: {} lines, {} allowed ({} straight, {} with both branches forced, {} by inclusion only), {} executions; {} refusals seen, {} divergences, {} writes out of the project, {} under .git; {:?}",
        std::env::var("SUBROSA_ORACLE_BASH").unwrap_or_else(|_| "/bin/bash".to_string()),
        tally.generated,
        tally.allowed,
        tally.straight,
        tally.forced,
        tally.inclusion_only,
        tally.executions,
        tally.refusals,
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
    eprintln!(
        "  checked by inclusion only, by reason: {:?}",
        tally.inclusion_reasons
    );
    eprintln!(
        "  partly covered: {} lines, {} paths left past {MAX_RUNS} runs; {} second tries after a stall",
        tally.partial, tally.abandoned, tally.retries
    );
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
    assert_clean(&tally);
}

/// What the oracle requires of a whole run.
fn assert_clean(tally: &Tally) {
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
    // Every path of every line was run: a line left partly covered fails.
    assert_eq!(
        tally.partial, 0,
        "{} lines partly covered ({} paths left)",
        tally.partial, tally.abandoned
    );
}

/// A run with a line left partly covered fails the oracle, with nothing
/// else wrong.
#[test]
#[should_panic(expected = "partly covered")]
fn a_partly_covered_line_fails_the_oracle() {
    assert_clean(&Tally {
        generated: 3_000,
        allowed: 600,
        partial: 1,
        abandoned: 3,
        ..Tally::default()
    });
}
