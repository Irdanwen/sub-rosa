//! The differential oracle's lines (ADR-0126, third and eighth addenda):
//! [`generate`] writes, from a seed, plain commands, commands with a trap
//! word, traps whole, the audits' lines and a family for every known
//! difference between bash 3.2 and bash 5. Run by `oracle_tests`.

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
pub(super) const PLAIN: &[&str] = &[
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
pub(super) const TRAP_WORDS: &[&str] = &[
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
pub(super) const TRAPS: &[&str] = &[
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
pub(super) const AUDIT: &[&str] = &[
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

/// Globs that bash 3.2 and bash 5 expand differently (`globskipdots`:
/// `.` and `..` from `.*` under 3.2 only), and the options that change
/// such readings: one line each, in every generated set, run under both
/// bashes (ADR-0126, eighth addendum).
pub(super) const GLOB_FAMILY: &[&str] = &[
    "ls .*",
    "ls src/.*",
    "ls -d src/.?*",
    "ls src/..*",
    "wc -l src/.*",
    "cat -- src/.*",
    "grep -rn TODO .*",
    "du -sh src/.*",
    "for f in src/.*; do wc -l \"$f\"; done",
    "echo .* src/.*",
    "ls * .*",
    "shopt -s globskipdots; ls .*",
    "shopt -u globskipdots; ls src/.*",
    "x=a; echo ${x/a/&}",
    "shopt -s nocasematch; [[ A == a ]] && ls",
    "shopt -s nocaseglob; ls SRC/*",
];

/// A generated line, and whether it has no condition or loop (bash then
/// runs every command of it once).
#[derive(Clone)]
pub(super) struct Line {
    pub text: String,
    pub straight: bool,
}

pub(super) fn straight(text: &str) -> bool {
    ![
        "&&", "||", "if ", "for ", "while ", "[ ", "case ", "select ", "&",
    ]
    .iter()
    .any(|form| text.contains(form))
}

/// The oracle's lines for `seed` (version [`GENERATOR_VERSION`]).
#[must_use]
pub(super) fn generate(seed: u64, count: usize) -> Vec<Line> {
    let mut rng = Rng(seed | 1);
    let mut lines = Vec::with_capacity(count + AUDIT.len() + GLOB_FAMILY.len());
    for audit in AUDIT {
        lines.push(Line {
            text: (*audit).to_string(),
            straight: false,
        });
    }
    for glob in GLOB_FAMILY {
        lines.push(Line {
            text: (*glob).to_string(),
            straight: straight(glob),
        });
    }
    const JOINS: &[&str] = &["; ", "\n", " | ", " && ", " || "];
    while lines.len() < count + AUDIT.len() + GLOB_FAMILY.len() {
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
