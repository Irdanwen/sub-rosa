//! The app's own rules (ADR-0126), the first of the three sources: the
//! person's settings come after them and the project's file after those,
//! and the last rule that matches wins. Without any rule, the answer is
//! "ask".
//!
//! Three kinds of command run without asking:
//!
//! - **reading**: listing, searching, showing a file or the history. They
//!   write nothing, anywhere.
//! - **files in the project**: `mkdir`, `cp`, `mv`, a single `rm`, `sed -i`.
//!   The timeline records every write in the folder and can undo it
//!   (ADR-0124); a path out of the project, the project folder itself and
//!   its `.git` are asked about whatever the rule says.
//! - **builds, tests and the project's own programs**, only under the write
//!   jail (`sandboxed`): what they run is the project's code, which no rule
//!   can read, and the jail bounds what it writes. Without the jail
//!   (Windows, the unrestricted mode), they ask.
//!
//! Every rule carries examples it must match and must not match; a test
//! loads them all through the same check as a person's rules.

use super::Action;

/// One of the app's rules.
pub struct Default {
    pub tool: &'static str,
    pub pattern: &'static str,
    pub action: Action,
    pub sandboxed: bool,
    pub matches: &'static [&'static str],
    pub not_matches: &'static [&'static str],
}

const fn read(
    pattern: &'static str,
    matches: &'static [&'static str],
    not_matches: &'static [&'static str],
) -> Default {
    Default {
        tool: "terminal",
        pattern,
        action: Action::Allow,
        sandboxed: false,
        matches,
        not_matches,
    }
}

const fn jailed(
    pattern: &'static str,
    matches: &'static [&'static str],
    not_matches: &'static [&'static str],
) -> Default {
    Default {
        tool: "terminal",
        pattern,
        action: Action::Allow,
        sandboxed: true,
        matches,
        not_matches,
    }
}

const fn ask(
    pattern: &'static str,
    matches: &'static [&'static str],
    not_matches: &'static [&'static str],
) -> Default {
    Default {
        tool: "terminal",
        pattern,
        action: Action::Ask,
        sandboxed: false,
        matches,
        not_matches,
    }
}

const fn tool(tool: &'static str, sandboxed: bool, matches: &'static [&'static str]) -> Default {
    Default {
        tool,
        pattern: "*",
        action: Action::Allow,
        sandboxed,
        matches,
        not_matches: &[],
    }
}

pub const DEFAULTS: &[Default] = &[
    // --- Reading, everywhere ------------------------------------------------
    read("ls *", &["ls", "ls -la src"], &["lsof"]),
    read("tree *", &["tree -L 2"], &[]),
    read("pwd *", &["pwd"], &[]),
    read("echo *", &["echo hi", "echo"], &["echoo"]),
    read("printf *", &["printf '%s\\n' x"], &[]),
    read("cat *", &["cat README.md"], &["catalog"]),
    read("head *", &["head -n 20 x"], &[]),
    read("tail *", &["tail -f log"], &[]),
    read("wc *", &["wc -l x"], &[]),
    read("sort *", &["sort x"], &[]),
    read("uniq *", &["uniq -c"], &[]),
    read("cut *", &["cut -d: -f1"], &[]),
    read("tr *", &["tr a b"], &["true"]),
    read("diff *", &["diff a b"], &[]),
    read("cmp *", &["cmp a b"], &[]),
    read("comm *", &["comm a b"], &[]),
    read("file *", &["file x"], &[]),
    read("stat *", &["stat x"], &[]),
    read("du *", &["du -sh ."], &[]),
    read("df *", &["df -h"], &[]),
    read("which *", &["which cargo"], &[]),
    read("whereis *", &["whereis git"], &[]),
    read("type *", &["type ls"], &[]),
    read("command -v *", &["command -v git"], &["command git"]),
    read("command -V *", &["command -V git"], &[]),
    read("basename *", &["basename a/b"], &[]),
    read("dirname *", &["dirname a/b"], &[]),
    read("realpath *", &["realpath ."], &[]),
    read("readlink *", &["readlink -f x"], &[]),
    read("date *", &["date +%F"], &[]),
    read("uname *", &["uname -a"], &[]),
    read("whoami", &["whoami"], &[]),
    read("id *", &["id -u"], &["idea"]),
    read("hostname", &["hostname"], &[]),
    read("env", &["env"], &["env X=1 ls"]),
    read("printenv *", &["printenv PATH"], &[]),
    read("true", &["true"], &[]),
    read("false", &["false"], &[]),
    read("test *", &["test -f x"], &[]),
    read("[ *", &["[ -f x ]"], &[]),
    read("sleep *", &["sleep 1"], &[]),
    read("seq *", &["seq 1 3"], &[]),
    read("expr *", &["expr 1 + 1"], &[]),
    read("nl *", &["nl x"], &[]),
    read("column *", &["column -t"], &[]),
    read("fold *", &["fold -w 80"], &[]),
    read("rev *", &["rev"], &[]),
    read("tac *", &["tac x"], &[]),
    read("paste *", &["paste a b"], &[]),
    read("join *", &["join a b"], &[]),
    read("xxd *", &["xxd x"], &[]),
    read("od *", &["od -c x"], &[]),
    read("hexdump *", &["hexdump -C x"], &[]),
    read("strings *", &["strings x"], &[]),
    read("md5 *", &["md5 x"], &[]),
    read("md5sum *", &["md5sum x"], &[]),
    read("shasum *", &["shasum -a 256 x"], &[]),
    read("sha256sum *", &["sha256sum x"], &[]),
    read("sha1sum *", &["sha1sum x"], &[]),
    read("cksum *", &["cksum x"], &[]),
    read("grep *", &["grep -rn foo src"], &[]),
    read("egrep *", &["egrep x y"], &[]),
    read("fgrep *", &["fgrep x y"], &[]),
    read("rg *", &["rg -n foo"], &[]),
    read("ag *", &["ag foo"], &[]),
    read("fd *", &["fd -e rs"], &[]),
    read("find *", &["find . -name '*.rs'"], &["finder"]),
    // What find deletes or writes itself asks; what it runs is judged apart.
    ask(
        "find * -delete*",
        &["find . -name '*.o' -delete"],
        &["find . -name x"],
    ),
    ask("find * -fprint*", &["find . -fprint out"], &[]),
    ask("find * -fls *", &["find . -fls out"], &[]),
    read("jq *", &["jq .name package.json"], &[]),
    read("yq *", &["yq .x a.yaml"], &[]),
    // sed and awk read; what writes or runs (`sed -i` aside) is a floor.
    read("sed *", &["sed -n 1,20p x", "sed -i s/a/b/ x"], &[]),
    read("awk *", &["awk '{print $1}' x"], &[]),
    read("gawk *", &["gawk 1 x"], &[]),
    read("cd *", &["cd src", "cd"], &[]),
    read("pushd *", &["pushd src"], &[]),
    read("popd *", &["popd"], &[]),
    read("dirs *", &["dirs"], &[]),
    read("exit *", &["exit 1"], &[]),
    read("return *", &["return 0"], &[]),
    read("set *", &["set -euo pipefail"], &[]),
    read("unset *", &["unset X"], &[]),
    read("wait *", &["wait"], &[]),
    read("read *", &["read -r line"], &[]),
    // Version control, reading.
    read(
        "git status *",
        &["git status", "git status --short"],
        &["git stash"],
    ),
    read("git diff *", &["git diff", "git diff --stat HEAD~1"], &[]),
    read("git log *", &["git log --oneline -5"], &[]),
    read("git show *", &["git show HEAD:src/x.rs"], &[]),
    read("git rev-parse *", &["git rev-parse HEAD"], &[]),
    read("git ls-files *", &["git ls-files"], &[]),
    read("git ls-tree *", &["git ls-tree HEAD"], &[]),
    read("git blame *", &["git blame x"], &[]),
    read("git describe *", &["git describe --tags"], &[]),
    read("git grep *", &["git grep foo"], &[]),
    read("git shortlog *", &["git shortlog -sn"], &[]),
    read("git reflog", &["git reflog"], &["git reflog expire"]),
    read("git reflog show *", &["git reflog show"], &[]),
    read("git cat-file *", &["git cat-file -p HEAD"], &[]),
    read("git merge-base *", &["git merge-base a b"], &[]),
    read("git name-rev *", &["git name-rev HEAD"], &[]),
    read("git for-each-ref *", &["git for-each-ref"], &[]),
    read("git check-ignore *", &["git check-ignore x"], &[]),
    read("git count-objects *", &["git count-objects -v"], &[]),
    read("git rev-list *", &["git rev-list --count HEAD"], &[]),
    read("git diff-tree *", &["git diff-tree HEAD"], &[]),
    read(
        "git symbolic-ref --short *",
        &["git symbolic-ref --short HEAD"],
        &[],
    ),
    read("git branch", &["git branch"], &["git branch x"]),
    read(
        "git branch --show-current",
        &["git branch --show-current"],
        &[],
    ),
    read("git branch -a *", &["git branch -a"], &[]),
    read("git branch -r *", &["git branch -r"], &[]),
    read("git branch -v*", &["git branch -vv"], &[]),
    read("git branch --list *", &["git branch --list"], &[]),
    read("git tag", &["git tag"], &["git tag v1"]),
    read("git tag -l *", &["git tag -l v*"], &[]),
    read("git tag --list *", &["git tag --list"], &[]),
    read("git remote", &["git remote"], &["git remote add x y"]),
    read("git remote -v", &["git remote -v"], &[]),
    read("git stash list *", &["git stash list"], &[]),
    read("git stash show *", &["git stash show -p"], &[]),
    read("git worktree list *", &["git worktree list"], &[]),
    read(
        "git config --get *",
        &["git config --get user.name"],
        &["git config user.name x"],
    ),
    read("git config --list *", &["git config --list"], &[]),
    read("git config -l *", &["git config -l"], &[]),
    read(
        "git config --get-regexp *",
        &["git config --get-regexp alias"],
        &[],
    ),
    read("git --version", &["git --version"], &[]),
    read("git help *", &["git help log"], &[]),
    // Versions of the usual tools.
    read("cargo --version", &["cargo --version"], &[]),
    read("rustc --version *", &["rustc --version"], &[]),
    read("rustup show *", &["rustup show"], &[]),
    read("node --version", &["node --version"], &[]),
    read("node -v", &["node -v"], &[]),
    read("npm --version", &["npm --version"], &[]),
    read("npm -v", &["npm -v"], &[]),
    read("pnpm --version", &["pnpm --version"], &[]),
    read("pnpm -v", &["pnpm -v"], &[]),
    read("yarn --version", &["yarn --version"], &[]),
    read("python --version", &["python --version"], &[]),
    read("python3 --version", &["python3 --version"], &[]),
    read("go version", &["go version"], &[]),
    read("uv --version", &["uv --version"], &[]),
    read("bun --version", &["bun --version"], &[]),
    read("deno --version", &["deno --version"], &[]),
    read("tsc --version", &["tsc --version"], &[]),
    read("make --version", &["make --version"], &[]),
    read("npm ls *", &["npm ls"], &[]),
    read("pnpm ls *", &["pnpm ls"], &[]),
    read("pnpm list *", &["pnpm list"], &[]),
    read("cargo tree *", &["cargo tree -d"], &[]),
    read("cargo metadata *", &["cargo metadata --no-deps"], &[]),
    // --- Files in the project, everywhere ------------------------------------
    read("mkdir *", &["mkdir -p src/a"], &[]),
    read("touch *", &["touch x"], &[]),
    read("cp *", &["cp a b"], &[]),
    read("mv *", &["mv a b"], &[]),
    read("rm *", &["rm x"], &[]),
    read("rmdir *", &["rmdir x"], &[]),
    read("ln *", &["ln -s a b"], &[]),
    read("chmod *", &["chmod +x x.sh"], &[]),
    read("tee *", &["tee out.txt"], &[]),
    // A recursive or forced deletion asks: the timeline restores files, not
    // what an ignored build folder took hours to make.
    ask("rm -*r*", &["rm -rf build", "rm -r x"], &["rm x"]),
    ask("rm -*R*", &["rm -Rf build"], &[]),
    ask("rm --recursive*", &["rm --recursive x"], &[]),
    ask("rm * -*r*", &["rm build -rf"], &["rm my-dir"]),
    // --- Version control writes, under the jail -----------------------------
    jailed("git add *", &["git add -A"], &[]),
    jailed("git commit *", &["git commit -m wip"], &[]),
    jailed("git checkout *", &["git checkout main"], &[]),
    jailed("git switch *", &["git switch -c x"], &[]),
    jailed("git restore *", &["git restore x"], &[]),
    jailed("git stash *", &["git stash", "git stash pop"], &[]),
    jailed("git mv *", &["git mv a b"], &[]),
    jailed("git rm *", &["git rm x"], &[]),
    jailed("git apply *", &["git apply x.patch"], &[]),
    jailed("git init", &["git init"], &[]),
    // --- Builds, tests, the project's programs, under the jail --------------
    jailed("cargo build *", &["cargo build --release"], &[]),
    jailed("cargo check *", &["cargo check"], &[]),
    jailed("cargo test *", &["cargo test -p x"], &[]),
    jailed("cargo clippy *", &["cargo clippy -- -D warnings"], &[]),
    jailed("cargo fmt *", &["cargo fmt"], &[]),
    jailed("cargo run *", &["cargo run --bin x"], &[]),
    jailed("cargo doc *", &["cargo doc"], &[]),
    jailed("cargo bench *", &["cargo bench"], &[]),
    jailed("cargo nextest *", &["cargo nextest run"], &[]),
    jailed("rustfmt *", &["rustfmt x.rs"], &[]),
    jailed("npm test *", &["npm test"], &[]),
    jailed("npm run *", &["npm run build -- --watch"], &[]),
    jailed("npm run-script *", &["npm run-script lint"], &[]),
    jailed("pnpm test *", &["pnpm test"], &[]),
    jailed("pnpm run *", &["pnpm run build"], &[]),
    jailed("pnpm exec *", &["pnpm exec vitest"], &[]),
    jailed("pnpm build *", &["pnpm build"], &[]),
    jailed("pnpm lint *", &["pnpm lint"], &[]),
    jailed("pnpm check *", &["pnpm check"], &[]),
    jailed("pnpm typecheck *", &["pnpm typecheck"], &[]),
    jailed("pnpm format *", &["pnpm format"], &[]),
    jailed("yarn test *", &["yarn test"], &[]),
    jailed("yarn run *", &["yarn run build"], &[]),
    jailed("yarn build *", &["yarn build"], &[]),
    jailed("yarn lint *", &["yarn lint"], &[]),
    jailed("bun test *", &["bun test"], &[]),
    jailed("bun run *", &["bun run x"], &[]),
    jailed("npx tsc *", &["npx tsc --noEmit"], &[]),
    jailed("npx vitest *", &["npx vitest run"], &[]),
    jailed("npx jest *", &["npx jest"], &[]),
    jailed("npx eslint *", &["npx eslint ."], &[]),
    jailed("npx prettier *", &["npx prettier --check ."], &[]),
    jailed("npx biome *", &["npx biome check"], &[]),
    jailed("tsc *", &["tsc --noEmit"], &[]),
    jailed("vitest *", &["vitest run"], &[]),
    jailed("jest *", &["jest"], &[]),
    jailed("eslint *", &["eslint ."], &[]),
    jailed("prettier *", &["prettier --write x"], &[]),
    jailed("biome *", &["biome check"], &[]),
    jailed("node *", &["node scripts/x.mjs"], &[]),
    jailed("python *", &["python x.py"], &[]),
    jailed("python3 *", &["python3 -m pytest"], &[]),
    jailed("pytest *", &["pytest -q"], &[]),
    jailed("uv run *", &["uv run pytest"], &[]),
    jailed("ruff *", &["ruff check ."], &[]),
    jailed("black *", &["black ."], &[]),
    jailed("mypy *", &["mypy ."], &[]),
    jailed("go build *", &["go build ./..."], &[]),
    jailed("go test *", &["go test ./..."], &[]),
    jailed("go vet *", &["go vet ./..."], &[]),
    jailed("go run *", &["go run ."], &[]),
    jailed("go fmt *", &["go fmt ./..."], &[]),
    jailed("gofmt *", &["gofmt -l ."], &[]),
    jailed("make *", &["make", "make test"], &[]),
    jailed("swift build *", &["swift build"], &[]),
    jailed("swift test *", &["swift test"], &[]),
    jailed("deno test *", &["deno test"], &[]),
    jailed("./*", &["./build.sh", "./scripts/x.sh --y"], &["../x.sh"]),
    jailed("bash *", &["bash scripts/x.sh"], &[]),
    jailed("sh *", &["sh x.sh"], &[]),
    jailed("zsh *", &["zsh x.sh"], &[]),
    // Under the jail too: code written in the command line itself, package
    // installers (they fetch from the network and run install scripts),
    // and what installs outside the project.
    ask(
        "python* -c *",
        &["python3 -c 'print(1)'"],
        &["python3 x.py"],
    ),
    ask(
        "python* -m pip *",
        &["python3 -m pip install x"],
        &["python3 -m pytest"],
    ),
    ask("python* -m ensurepip*", &["python3 -m ensurepip"], &[]),
    ask("node -e *", &["node -e 'x'"], &[]),
    ask("node --eval*", &["node --eval x"], &[]),
    ask("node -p *", &["node -p 1"], &[]),
    ask("make install*", &["make install"], &["make test"]),
    // --- The other tools of a code run --------------------------------------
    tool("write_file", false, &["src/x.rs"]),
    tool("patch", false, &["src/x.rs"]),
    tool("read_file", false, &["src/x.rs"]),
    tool("search_files", false, &["src"]),
    tool("execute_code", true, &["print(1)"]),
    tool("process", true, &["y"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_keeps_its_own_examples() {
        let (rules, refused) = super::super::load_defaults();
        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(rules.len(), DEFAULTS.len());
        for default in DEFAULTS {
            assert!(
                !default.matches.is_empty(),
                "{} has no example",
                default.pattern
            );
        }
    }
}
