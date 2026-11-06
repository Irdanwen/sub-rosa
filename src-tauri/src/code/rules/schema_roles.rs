//! The role of each operand and option value, per command (ADR-0126,
//! third addendum). One line per command of the schema. A command with no
//! line, and an operand past what its line describes, take the strictest
//! role (`D`); the operands of a program are written: whatever the engine
//! does not know a command to only read, it takes as a write.
//!
//! Operands, in order: `R` read, `W` written (or written into), `D` the
//! entry itself changed (removed, moved, its mode: the project folder
//! itself is protected only from this), `P` a pattern or a script, `T`
//! text or a name, `V` a value, `S` the script of an interpreter (read;
//! with no such operand, or one that names the standard input, the code
//! comes from the input and is asked about); any other operand takes `D`,
//! the strictest; a `*` repeats a token (`R* W`: every
//! operand read but the last, written). `pattern_by`: options that give
//! the pattern, so the first operand is no pattern any more (`grep -e x
//! FILE`, `rg --files DIR`). `reads` and `writes`: options whose value is
//! a path read or written; any other value written like a path is read.

pub struct RoleLine {
    pub command: &'static str,
    pub operands: &'static str,
    pub reads: &'static [&'static str],
    pub writes: &'static [&'static str],
    pub pattern_by: &'static [&'static str],
}

const fn line(command: &'static str, operands: &'static str) -> RoleLine {
    RoleLine {
        command,
        operands,
        reads: &[],
        writes: &[],
        pattern_by: &[],
    }
}

const GREP_PATTERN_BY: &[&str] = &["-e", "-f", "--regexp", "--file"];
const GREP_READS: &[&str] = &["-f", "--file", "--exclude-from"];

/// Every command's roles.
pub const ROLES: &[RoleLine] = &[
    line("ls", "R*"),
    line("tree", "R*"),
    line("pwd", ""),
    line("echo", "T*"),
    line("printf", "T*"),
    line("cat", "R*"),
    line("head", "R*"),
    line("tail", "R*"),
    line("wc", "R*"),
    line("sort", "R*"),
    // `uniq [IN [OUT]]`: the second operand is written.
    line("uniq", "R W"),
    line("cut", "R*"),
    line("tr", "T T"),
    line("diff", "R R"),
    line("cmp", "R R V V"),
    line("file", "R*"),
    line("stat", "R*"),
    line("du", "R*"),
    line("df", "R*"),
    line("which", "T*"),
    line("type", "T*"),
    line("command", "T*"),
    line("basename", "T T"),
    line("dirname", "T*"),
    line("realpath", "R*"),
    line("readlink", "R*"),
    line("date", "T"),
    line("uname", ""),
    line("id", "T"),
    line("printenv", "T*"),
    line("test", "T*"),
    line("[", "T*"),
    line("sleep", "V*"),
    line("exit", "V"),
    line("return", "V"),
    // `xxd [IN [OUT]]`: the second operand is written.
    line("xxd", "R W"),
    line("md5sum", "R*"),
    line("shasum", "R*"),
    line("sha256sum", "R*"),
    RoleLine {
        command: "grep",
        operands: "P R*",
        reads: GREP_READS,
        writes: &[],
        pattern_by: GREP_PATTERN_BY,
    },
    RoleLine {
        command: "egrep",
        operands: "P R*",
        reads: GREP_READS,
        writes: &[],
        pattern_by: GREP_PATTERN_BY,
    },
    RoleLine {
        command: "fgrep",
        operands: "P R*",
        reads: GREP_READS,
        writes: &[],
        pattern_by: GREP_PATTERN_BY,
    },
    RoleLine {
        command: "rg",
        operands: "P R*",
        reads: &["-f", "--file", "--ignore-file"],
        writes: &[],
        pattern_by: &["-e", "-f", "--regexp", "--file", "--files", "--type-list"],
    },
    line("ag", "P R*"),
    line("fd", "P R*"),
    line("find", "R*"),
    RoleLine {
        command: "jq",
        operands: "P R*",
        reads: &["-f"],
        writes: &[],
        pattern_by: &["-f"],
    },
    RoleLine {
        command: "sed",
        operands: "P R*",
        reads: &[],
        writes: &[],
        pattern_by: &["-e", "--expression"],
    },
    line("awk", "P R*"),
    line("gawk", "P R*"),
    line("cd", "R"),
    line("pushd", "R"),
    line("set", "T*"),
    line("export", "T*"),
    line("unset", "T*"),
    line("read", "T*"),
    // Git: revisions and pathspecs are read; what a command changes, written.
    line("git --version", ""),
    line("git status", "R*"),
    line("git diff", "R*"),
    line("git show", "R*"),
    line("git log", "R*"),
    line("git rev-list", "T*"),
    line("git reflog", "T*"),
    line("git reflog show", "T*"),
    line("git rev-parse", "T*"),
    line("git ls-files", "R*"),
    line("git ls-tree", "T*"),
    line("git blame", "R*"),
    line("git describe", "T*"),
    RoleLine {
        command: "git grep",
        operands: "P R*",
        reads: &["-f"],
        writes: &[],
        pattern_by: &["-e", "-f"],
    },
    line("git cat-file", "T*"),
    line("git merge-base", "T*"),
    line("git for-each-ref", "T*"),
    line("git check-ignore", "R*"),
    line("git branch", "T*"),
    line("git tag", "T*"),
    line("git remote", "T*"),
    line("git stash list", "T*"),
    line("git stash show", "T*"),
    line("git worktree list", ""),
    line("git config", "T*"),
    line("git help", "T*"),
    line("git add", "R*"),
    RoleLine {
        command: "git commit",
        operands: "R*",
        reads: &["-F", "--file", "-t", "--template"],
        writes: &[],
        pattern_by: &[],
    },
    line("git checkout", "W*"),
    line("git switch", "T*"),
    line("git restore", "W*"),
    line("git stash", "T*"),
    line("git mv", "D*"),
    line("git rm", "D*"),
    line("git apply", "R*"),
    line("git init", "W"),
    // Builds and tests: targets, script names and test filters are names.
    line("cargo --version", ""),
    line("rustc --version", ""),
    line("rustup show", "T*"),
    RoleLine {
        command: "cargo build",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &["--target-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo check",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &["--target-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo test",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &["--target-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo clippy",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &["--target-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo run",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &["--target-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo doc",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &["--target-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo fmt",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &[],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo tree",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &[],
        pattern_by: &[],
    },
    RoleLine {
        command: "cargo metadata",
        operands: "T*",
        reads: &["--manifest-path"],
        writes: &[],
        pattern_by: &[],
    },
    line("rustfmt", "W*"),
    line("npm test", "T*"),
    line("npm run", "T*"),
    line("npm run-script", "T*"),
    line("npm ls", "T*"),
    line("pnpm test", "T*"),
    line("pnpm run", "T*"),
    line("pnpm build", "T*"),
    line("pnpm lint", "T*"),
    line("pnpm check", "T*"),
    line("pnpm typecheck", "T*"),
    line("pnpm format", "T*"),
    line("pnpm ls", "T*"),
    line("yarn test", "T*"),
    line("yarn run", "T*"),
    line("yarn build", "T*"),
    line("yarn lint", "T*"),
    line("bun test", "T*"),
    line("bun run", "T*"),
    // A program and its runner: the script is read; its own words are the
    // program's, written as far as anyone knows.
    line("pnpm exec", "R"),
    line("npx", "T"),
    // Interpreters: the script is the first operand, unless an option gives
    // the program (`python3 -m pytest`, `node --test`).
    RoleLine {
        command: "node",
        operands: "S",
        reads: &[],
        writes: &[],
        pattern_by: &["-e", "--eval", "-p", "--print", "--test"],
    },
    RoleLine {
        command: "python",
        operands: "S",
        reads: &[],
        writes: &[],
        pattern_by: &["-m", "-c"],
    },
    RoleLine {
        command: "python3",
        operands: "S",
        reads: &[],
        writes: &[],
        pattern_by: &["-m", "-c"],
    },
    line("uv run", "T"),
    RoleLine {
        command: "bash",
        operands: "S",
        reads: &[],
        writes: &[],
        pattern_by: &["-c"],
    },
    RoleLine {
        command: "sh",
        operands: "S",
        reads: &[],
        writes: &[],
        pattern_by: &["-c"],
    },
    RoleLine {
        command: "zsh",
        operands: "S",
        reads: &[],
        writes: &[],
        pattern_by: &["-c"],
    },
    RoleLine {
        command: "pytest",
        operands: "R*",
        reads: &["-c", "--rootdir"],
        writes: &["--junitxml"],
        pattern_by: &[],
    },
    RoleLine {
        command: "ruff check",
        operands: "R*",
        reads: &["--config"],
        writes: &[],
        pattern_by: &[],
    },
    RoleLine {
        command: "ruff format",
        operands: "W*",
        reads: &["--config"],
        writes: &[],
        pattern_by: &[],
    },
    RoleLine {
        command: "tsc",
        operands: "R*",
        reads: &["-p", "--project"],
        writes: &["--outDir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "mypy",
        operands: "R*",
        reads: &["--config-file"],
        writes: &["--cache-dir"],
        pattern_by: &[],
    },
    RoleLine {
        command: "go build",
        operands: "R*",
        reads: &[],
        writes: &["-o"],
        pattern_by: &[],
    },
    RoleLine {
        command: "go test",
        operands: "R*",
        reads: &[],
        writes: &["-o", "-coverprofile"],
        pattern_by: &[],
    },
    line("go vet", "R*"),
    line("go run", "R*"),
    line("go fmt", "W*"),
    line("gofmt", "W*"),
    RoleLine {
        command: "make",
        operands: "T*",
        reads: &["-f", "--file", "--makefile", "-C", "--directory"],
        writes: &[],
        pattern_by: &[],
    },
    // Files in the project.
    line("mkdir", "W*"),
    line("touch", "W*"),
    RoleLine {
        command: "cp",
        operands: "R* W",
        reads: &[],
        writes: &["-t", "--target-directory"],
        pattern_by: &[],
    },
    RoleLine {
        command: "mv",
        operands: "D*",
        reads: &[],
        writes: &["-t", "--target-directory"],
        pattern_by: &[],
    },
    line("rm", "D*"),
    line("rmdir", "D*"),
    RoleLine {
        command: "ln",
        operands: "R* W",
        reads: &[],
        writes: &["-t", "--target-directory"],
        pattern_by: &[],
    },
    line("chmod", "V D*"),
    line("tee", "W*"),
    // Commands with no operand at all, or only names.
    line("whoami", ""),
    line("hostname", ""),
    line("env", ""),
    line("true", ""),
    line("false", ""),
    line("node --version", ""),
    line("node -v", ""),
    line("npm --version", ""),
    line("npm -v", ""),
    line("pnpm --version", ""),
    line("pnpm -v", ""),
    line("yarn --version", ""),
    line("python --version", ""),
    line("python3 --version", ""),
    line("go version", ""),
    line("tsc --version", ""),
    line("make --version", ""),
];

const UNKNOWN: RoleLine = line("", "");

/// The roles of `command` (a schema's command words); a command with no
/// line gives every operand the strictest role.
#[must_use]
pub fn roles_of(command: &str) -> &'static RoleLine {
    ROLES
        .iter()
        .find(|line| line.command == command)
        .unwrap_or(&UNKNOWN)
}

#[cfg(test)]
mod tests {
    use super::super::schema::schemas;
    use super::*;

    /// Every command of the schema has its line of roles, so no default
    /// allow leaves an operand to the "written" default by oversight.
    #[test]
    fn every_command_of_the_schema_declares_its_roles() {
        let missing: Vec<&str> = schemas()
            .map(|schema| schema.command)
            .filter(|command| ROLES.iter().all(|line| line.command != *command))
            .collect();
        assert!(missing.is_empty(), "no roles: {missing:?}");
    }
}
