//! What the engine understands of a command (ADR-0126 addendum,
//! 2026-11-02): **an allow decides only a command understood in full.**
//!
//! A schema lists, for one command (`rg`, `git grep`, `cargo test`), the
//! options known to be harmless: short options alone (`flags`), short
//! options that take a value (`valued`, attached `-e<x>` or apart), long
//! options (`name`, `name=` which takes a value, `name?` whose value can
//! only be attached, `name==` which takes two), and the options that run a
//! program or write a file (`danger`: `rg --pre`, `fd -x`, `sort -o`...).
//! Long options are resolved the way getopt_long does: an unambiguous
//! abbreviation is the option it abbreviates (`--pre` and `--pre-g`), so a
//! prefix of a dangerous option is that option, and an ambiguous one is
//! not understood.
//!
//! [`check`] reads a command against its schema and returns the floors it
//! raises, whatever any rule says:
//!
//! - a computed word (`$x`, `$(...)`) anywhere but as the value of a known
//!   option (it could expand to an option, or to a path no one resolved);
//! - a glob that is not an option's (`*`, `src/*.rs`): a path no one
//!   resolved, which the shell may even expand to `-something`;
//! - a dangerous option, by name;
//! - an option the schema does not list.
//!
//! A command no schema describes is understood only as far as the person's
//! own rule spells it: every option it carries must be written, literally,
//! in the pattern of the allow rule that decides it (`curl -s *` allows
//! `curl -s https://x`, not `curl -o ~/x https://x`). The app's defaults
//! never allow a command without a schema (a test holds every default).

use super::shell::{Floor, Word};

/// How a command's words after its name are read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Options anywhere (GNU), operands, `--` ends the options.
    Standard,
    /// Like `Standard` until the first operand, a program or a script
    /// (`node x.js`, `pnpm exec vitest`): what follows is its own.
    Program,
    /// No option and no operand: the command exactly (`git --version`).
    Exact,
    /// Every word is an operand (`test`, `[`, `exit`).
    Operands,
    /// Go's flags: one dash, whole words (`-run`, `-count=1`).
    SingleDash,
    /// `find`: starting points, then an expression of primaries.
    Find,
}

pub struct Schema {
    /// The command and the words that name it (`git grep`).
    pub command: &'static str,
    pub flags: &'static str,
    pub valued: &'static str,
    pub long: &'static [&'static str],
    pub danger: &'static [&'static str],
    pub mode: Mode,
}

const fn s(
    command: &'static str,
    flags: &'static str,
    valued: &'static str,
    long: &'static [&'static str],
    danger: &'static [&'static str],
) -> Schema {
    Schema {
        command,
        flags,
        valued,
        long,
        danger,
        mode: Mode::Standard,
    }
}

const fn program(
    command: &'static str,
    flags: &'static str,
    valued: &'static str,
    long: &'static [&'static str],
    danger: &'static [&'static str],
) -> Schema {
    Schema {
        command,
        flags,
        valued,
        long,
        danger,
        mode: Mode::Program,
    }
}

const fn exact(command: &'static str) -> Schema {
    Schema {
        command,
        flags: "",
        valued: "",
        long: &[],
        danger: &[],
        mode: Mode::Exact,
    }
}

const fn operands(command: &'static str) -> Schema {
    Schema {
        command,
        flags: "",
        valued: "",
        long: &[],
        danger: &[],
        mode: Mode::Operands,
    }
}

const GREP_LONG: &[&str] = &[
    "extended-regexp",
    "fixed-strings",
    "basic-regexp",
    "perl-regexp",
    "regexp=",
    "file=",
    "ignore-case",
    "no-ignore-case",
    "word-regexp",
    "line-regexp",
    "null-data",
    "no-messages",
    "invert-match",
    "max-count=",
    "byte-offset",
    "line-number",
    "line-buffered",
    "with-filename",
    "no-filename",
    "label=",
    "only-matching",
    "quiet",
    "silent",
    "binary-files=",
    "text",
    "directories=",
    "devices=",
    "recursive",
    "include=",
    "exclude=",
    "exclude-dir=",
    "files-without-match",
    "files-with-matches",
    "count",
    "initial-tab",
    "null",
    "before-context=",
    "after-context=",
    "context=",
    "color?",
    "colour?",
];

const DIFF_LONG: &[&str] = &[
    "stat?",
    "numstat",
    "shortstat",
    "name-only",
    "name-status",
    "cached",
    "staged",
    "patch",
    "no-patch",
    "unified=",
    "color?",
    "no-color",
    "word-diff?",
    "ignore-space-change",
    "ignore-all-space",
    "ignore-blank-lines",
    "ignore-cr-at-eol",
    "minimal",
    "patience",
    "histogram",
    "diff-filter=",
    "relative?",
    "find-renames?",
    "find-copies?",
    "no-renames",
    "check",
    "exit-code",
    "quiet",
    "raw",
    "summary",
    "full-index",
    "binary",
    "abbrev?",
    "no-prefix",
    "function-context",
    "text",
    "no-ext-diff",
    "no-textconv",
    "color-moved?",
    "merge-base",
    "dirstat?",
    "compact-summary",
    "src-prefix=",
    "dst-prefix=",
    "submodule?",
    "ignore-submodules?",
    "irreversible-delete",
    "stat-width=",
    "word-diff-regex=",
    "anchored=",
    "inter-hunk-context=",
    "no-indent-heuristic",
    "indent-heuristic",
];

const LOG_LONG: &[&str] = &[
    "oneline",
    "graph",
    "all",
    "decorate?",
    "no-decorate",
    "format=",
    "pretty?",
    "abbrev-commit",
    "author=",
    "committer=",
    "since=",
    "until=",
    "after=",
    "before=",
    "grep=",
    "max-count=",
    "skip=",
    "reverse",
    "follow",
    "first-parent",
    "merges",
    "no-merges",
    "date=",
    "left-right",
    "cherry-pick",
    "branches?",
    "tags?",
    "remotes?",
    "simplify-by-decoration",
    "ancestry-path",
    "boundary",
    "show-signature",
    "topo-order",
    "date-order",
    "author-date-order",
    "full-history",
    "no-walk?",
    "relative-date",
    "log-size",
    "parents",
    "children",
    "invert-grep",
    "all-match",
    "regexp-ignore-case",
    "extended-regexp",
    "fixed-strings",
    "perl-regexp",
    "count",
    "mailmap",
    "no-mailmap",
    "notes?",
    "no-notes",
    "show-notes?",
    "source",
    "exclude=",
    "glob=",
    "min-parents=",
    "max-parents=",
    "no-merges",
    "since-as-filter=",
];

const GIT_DIFF_DANGER: &[&str] = &[
    "--output",
    "--ext-diff",
    "--textconv",
    "-O",
    "--open-files-in-pager",
];

const CARGO_LONG: &[&str] = &[
    "package=",
    "workspace",
    "all",
    "exclude=",
    "lib",
    "bins",
    "bin=",
    "examples",
    "example=",
    "tests",
    "test=",
    "benches",
    "bench=",
    "all-targets",
    "features=",
    "all-features",
    "no-default-features",
    "release",
    "profile=",
    "target=",
    "target-dir=",
    "manifest-path=",
    "locked",
    "offline",
    "frozen",
    "jobs=",
    "keep-going",
    "message-format=",
    "quiet",
    "verbose",
    "color=",
    "no-fail-fast",
    "doc",
    "no-run",
    "no-deps",
    "document-private-items",
    "future-incompat-report",
    "timings?",
    "ignore-rust-version",
];
const CARGO_DANGER: &[&str] = &["--config", "-Z", "--open", "-C"];

const NODE_RUN_LONG: &[&str] = &[
    "silent",
    "if-present",
    "workspace=",
    "workspaces",
    "include-workspace-root",
    "recursive",
    "filter=",
    "parallel",
    "stream",
    "workspace-root",
    "reporter=",
    "aggregate-output",
    "no-bail",
    "sequential",
    "reverse",
    "report-summary",
    "use-stderr",
];
const NODE_RUN_DANGER: &[&str] = &[
    "--script-shell",
    "--node-options",
    "--userconfig",
    "--globalconfig",
    "--prefix",
    "--config",
    "--shell-emulator",
];

/// Every schema the engine knows.
pub const SCHEMAS: &[Schema] = &[
    // --- Reading ------------------------------------------------------------
    s(
        "ls",
        "1aAbBcCdfFgGhHiklLmnopqrRsStTuUvwxX@eO%,",
        "IwT",
        &[
            "all",
            "almost-all",
            "color?",
            "human-readable",
            "classify?",
            "sort=",
            "time=",
            "reverse",
            "recursive",
            "directory",
            "group-directories-first",
            "ignore=",
            "format=",
            "full-time",
            "inode",
            "dereference",
            "size",
            "width=",
            "indicator-style=",
            "quoting-style=",
            "hide=",
            "literal",
            "no-group",
            "numeric-uid-gid",
            "author",
            "block-size=",
            "escape",
            "file-type",
            "si",
            "tabsize=",
            "time-style=",
            "zero",
            "hyperlink?",
            "dereference-command-line",
        ],
        &[],
    ),
    s(
        "tree",
        "adfFghilpqrstuxDACJNQUvc",
        "LPI",
        &[
            "noreport",
            "dirsfirst",
            "charset=",
            "filelimit=",
            "gitignore",
            "prune",
            "matchdirs",
            "ignore-case",
            "sort=",
            "du",
            "si",
            "timefmt=",
        ],
        &["-o", "-R"],
    ),
    s("pwd", "LP", "", &[], &[]),
    s("echo", "neE", "", &[], &[]),
    s("printf", "", "", &[], &["-v"]),
    s(
        "cat",
        "AbeEnstTuvl",
        "",
        &[
            "number",
            "number-nonblank",
            "squeeze-blank",
            "show-all",
            "show-ends",
            "show-tabs",
            "show-nonprinting",
        ],
        &[],
    ),
    s(
        "head",
        "qvz0123456789",
        "nc",
        &[
            "lines=",
            "bytes=",
            "quiet",
            "silent",
            "verbose",
            "zero-terminated",
        ],
        &[],
    ),
    s(
        "tail",
        "fFqvrz0123456789",
        "ncsb",
        &[
            "lines=",
            "bytes=",
            "follow?",
            "retry",
            "quiet",
            "silent",
            "verbose",
            "zero-terminated",
            "sleep-interval=",
        ],
        &["--pid"],
    ),
    s(
        "wc",
        "clmwL",
        "",
        &["lines", "words", "chars", "bytes", "max-line-length"],
        &["--files0-from"],
    ),
    s(
        "sort",
        "bdfgiMhnRrVcCsuz",
        "ktS",
        &[
            "numeric-sort",
            "reverse",
            "unique",
            "key=",
            "field-separator=",
            "ignore-case",
            "human-numeric-sort",
            "version-sort",
            "stable",
            "check?",
            "zero-terminated",
            "general-numeric-sort",
            "month-sort",
            "dictionary-order",
            "ignore-leading-blanks",
            "buffer-size=",
            "parallel=",
            "merge",
            "debug",
        ],
        &[
            "-o",
            "--output",
            "--compress-program",
            "-T",
            "--temporary-directory",
            "--files0-from",
            "--random-source",
        ],
    ),
    s(
        "uniq",
        "cdDiuz",
        "fsw",
        &[
            "count",
            "repeated",
            "unique",
            "ignore-case",
            "skip-fields=",
            "skip-chars=",
            "check-chars=",
            "zero-terminated",
            "all-repeated?",
            "group?",
        ],
        &[],
    ),
    s(
        "cut",
        "nsz",
        "bcdf",
        &[
            "bytes=",
            "characters=",
            "delimiter=",
            "fields=",
            "complement",
            "only-delimited",
            "output-delimiter=",
            "zero-terminated",
        ],
        &[],
    ),
    s(
        "tr",
        "cCdst",
        "",
        &["complement", "delete", "squeeze-repeats", "truncate-set1"],
        &[],
    ),
    s(
        "diff",
        "abBdeEilnNpqrsStTuwyZ0123456789",
        "CUDFIWxX",
        &[
            "unified?",
            "context?",
            "recursive",
            "brief",
            "ignore-case",
            "ignore-all-space",
            "ignore-space-change",
            "ignore-blank-lines",
            "new-file",
            "side-by-side",
            "color?",
            "exclude=",
            "label=",
            "strip-trailing-cr",
            "text",
            "report-identical-files",
            "no-dereference",
            "minimal",
            "suppress-common-lines",
            "width=",
        ],
        &["--to-file", "--from-file"],
    ),
    s(
        "cmp",
        "bls",
        "in",
        &["print-bytes", "verbose", "silent", "quiet"],
        &[],
    ),
    s(
        "file",
        "bLhiIkNszZ0",
        "",
        &[
            "brief",
            "mime",
            "mime-type",
            "mime-encoding",
            "dereference",
            "no-dereference",
        ],
        &[],
    ),
    s(
        "stat",
        "LFlnqrsxt",
        "fc",
        &["dereference", "format=", "printf=", "terse", "file-system"],
        &[],
    ),
    s(
        "du",
        "achHklLmsxPAgbB0",
        "dtX",
        &[
            "max-depth=",
            "summarize",
            "human-readable",
            "all",
            "apparent-size",
            "total",
            "exclude=",
            "threshold=",
            "si",
            "bytes",
            "block-size=",
            "dereference",
            "one-file-system",
            "count-links",
        ],
        &[],
    ),
    s(
        "df",
        "ahHiklmPTg",
        "Btx",
        &[
            "human-readable",
            "all",
            "local",
            "total",
            "si",
            "inodes",
            "portability",
            "type=",
            "exclude-type=",
            "print-type",
        ],
        &[],
    ),
    s("which", "as", "", &[], &[]),
    s("type", "afptP", "", &[], &[]),
    s("command", "pvV", "", &[], &[]),
    s("basename", "az", "s", &["multiple", "suffix=", "zero"], &[]),
    s("dirname", "z", "", &["zero"], &[]),
    s(
        "realpath",
        "eELmPqsz",
        "",
        &[
            "relative-to=",
            "relative-base=",
            "canonicalize-existing",
            "canonicalize-missing",
            "logical",
            "physical",
            "quiet",
            "strip",
            "no-symlinks",
            "zero",
        ],
        &[],
    ),
    s(
        "readlink",
        "efmnqsvz",
        "",
        &[
            "canonicalize",
            "canonicalize-existing",
            "canonicalize-missing",
            "no-newline",
            "quiet",
            "silent",
            "verbose",
            "zero",
        ],
        &[],
    ),
    s(
        "date",
        "uRjnI",
        "dfrv",
        &[
            "utc",
            "universal",
            "iso-8601?",
            "rfc-3339=",
            "rfc-email",
            "date=",
            "reference=",
            "debug",
        ],
        &["-s", "--set"],
    ),
    s(
        "uname",
        "amnoprsvi",
        "",
        &[
            "all",
            "kernel-name",
            "nodename",
            "kernel-release",
            "kernel-version",
            "machine",
            "processor",
            "hardware-platform",
            "operating-system",
        ],
        &[],
    ),
    exact("whoami"),
    s("id", "aGgnpPru", "", &[], &[]),
    exact("hostname"),
    exact("env"),
    s("printenv", "0", "", &["null"], &[]),
    exact("true"),
    exact("false"),
    Schema {
        command: "test",
        flags: "",
        valued: "",
        long: TEST_OPERATORS,
        danger: &[],
        mode: Mode::Operands,
    },
    Schema {
        command: "[",
        flags: "",
        valued: "",
        long: TEST_OPERATORS,
        danger: &[],
        mode: Mode::Operands,
    },
    operands("sleep"),
    operands("exit"),
    operands("return"),
    s("xxd", "bEipsuCcl0123456789", "glos", &[], &["-r"]),
    s(
        "md5sum",
        "bctwz",
        "",
        &[
            "binary", "check", "tag", "text", "quiet", "status", "strict", "warn", "zero",
        ],
        &[],
    ),
    s(
        "shasum",
        "0bctUpsw",
        "a",
        &[
            "algorithm=",
            "binary",
            "check",
            "text",
            "tag",
            "status",
            "warn",
            "strict",
            "quiet",
        ],
        &[],
    ),
    s(
        "sha256sum",
        "bctwz",
        "",
        &[
            "binary", "check", "tag", "text", "quiet", "status", "strict", "warn", "zero",
        ],
        &[],
    ),
    s(
        "grep",
        "abcEFGhHiIlLnoqrRsTuUvwxzZPV0123456789",
        "ABCdDemf",
        GREP_LONG,
        &[],
    ),
    s(
        "egrep",
        "abchHiIlLnoqrRsTuUvwxzZV0123456789",
        "ABCdDemf",
        GREP_LONG,
        &[],
    ),
    s(
        "fgrep",
        "abchHiIlLnoqrRsTuUvwxzZV0123456789",
        "ABCdDemf",
        GREP_LONG,
        &[],
    ),
    s(
        "rg",
        "abcFhHiIlnNopqsSuUvVwx0.",
        "ABCefgtTmMjEdr",
        &[
            "hidden",
            "no-ignore",
            "no-ignore-vcs",
            "no-ignore-dot",
            "no-ignore-parent",
            "type=",
            "type-not=",
            "glob=",
            "iglob=",
            "ignore-case",
            "smart-case",
            "case-sensitive",
            "fixed-strings",
            "word-regexp",
            "line-regexp",
            "files",
            "files-with-matches",
            "files-without-match",
            "count",
            "count-matches",
            "only-matching",
            "line-number",
            "no-line-number",
            "with-filename",
            "no-filename",
            "heading",
            "no-heading",
            "context=",
            "before-context=",
            "after-context=",
            "max-count=",
            "max-depth=",
            "max-columns=",
            "json",
            "vimgrep",
            "color=",
            "colors=",
            "sort=",
            "sortr=",
            "multiline",
            "multiline-dotall",
            "pcre2",
            "replace=",
            "invert-match",
            "trim",
            "unrestricted",
            "stats",
            "quiet",
            "no-messages",
            "column",
            "null",
            "regexp=",
            "file=",
            "type-list",
            "max-filesize=",
            "threads=",
            "passthru",
            "text",
            "binary",
            "encoding=",
            "no-config",
            "debug",
            "field-match-separator=",
            "field-context-separator=",
            "path-separator=",
            "glob-case-insensitive",
            "byte-offset",
            "crlf",
            "null-data",
            "one-file-system",
        ],
        &[
            "--pre",
            "--pre-glob",
            "--hostname-bin",
            "-L",
            "--follow",
            "-z",
            "--search-zip",
        ],
    ),
    s(
        "ag",
        "aAchHiklLnoQrsSuUvw0",
        "ABCGgm",
        &[
            "hidden",
            "ignore-case",
            "case-sensitive",
            "smart-case",
            "literal",
            "count",
            "files-with-matches",
            "files-without-matches",
            "word-regexp",
            "context=",
            "after=",
            "before=",
            "max-count=",
            "depth=",
            "nocolor",
            "noheading",
            "nogroup",
            "column",
            "vimgrep",
            "skip-vcs-ignores",
            "unrestricted",
            "all-types",
            "ignore=",
            "ignore-dir=",
        ],
        &["--pager", "-f", "--follow", "-z", "--search-zip"],
    ),
    s(
        "fd",
        "HIsiFagpl0u",
        "tedEcSjo",
        &[
            "hidden",
            "no-ignore",
            "no-ignore-vcs",
            "type=",
            "extension=",
            "exclude=",
            "max-depth=",
            "min-depth=",
            "exact-depth=",
            "glob",
            "regex",
            "fixed-strings",
            "full-path",
            "absolute-path",
            "list-details",
            "print0",
            "max-results=",
            "changed-within=",
            "changed-before=",
            "size=",
            "ignore-case",
            "case-sensitive",
            "color=",
            "threads=",
            "one-file-system",
            "prune",
            "strip-cwd-prefix?",
        ],
        &[
            "-x",
            "-X",
            "--exec",
            "--exec-batch",
            "-L",
            "--follow",
            "--base-directory",
            "--search-path",
        ],
    ),
    Schema {
        command: "find",
        flags: "",
        valued: "",
        long: &[],
        danger: &[],
        mode: Mode::Find,
    },
    s(
        "jq",
        "nrjacsSCMeE",
        "f",
        &[
            "null-input",
            "raw-input",
            "slurp",
            "compact-output",
            "raw-output",
            "join-output",
            "ascii-output",
            "sort-keys",
            "color-output",
            "monochrome-output",
            "tab",
            "indent=",
            "arg==",
            "argjson==",
            "exit-status",
            "seq",
            "stream",
        ],
        &["--rawfile", "--slurpfile", "-L"],
    ),
    s(
        "sed",
        "nErsuz",
        "el",
        &[
            "quiet",
            "silent",
            "expression=",
            "regexp-extended",
            "separate",
            "null-data",
            "debug",
            "posix",
            "line-length=",
            "unbuffered",
            "sandbox",
        ],
        &["-i", "--in-place", "-f", "--file", "-e<"],
    ),
    s(
        "awk",
        "",
        "vF",
        &["field-separator=", "assign="],
        &[
            "-f",
            "--file",
            "-i",
            "--include",
            "-l",
            "--load",
            "-E",
            "--exec",
        ],
    ),
    s(
        "gawk",
        "",
        "vF",
        &["field-separator=", "assign="],
        &[
            "-f",
            "--file",
            "-i",
            "--include",
            "-l",
            "--load",
            "-E",
            "--exec",
        ],
    ),
    s("cd", "LPe@", "", &[], &[]),
    s("pushd", "n", "", &[], &[]),
    s("set", "abefhkmnptuvxBCEHPT", "o", &[], &[]),
    s("unset", "fvn", "", &[], &[]),
    s("read", "ers", "adinNptu", &[], &[]),
    // --- Version control, reading -----------------------------------------
    exact("git --version"),
    s(
        "git status",
        "sbuvz",
        "",
        &[
            "short",
            "branch",
            "porcelain?",
            "long",
            "verbose",
            "untracked-files?",
            "ignored?",
            "ignore-submodules?",
            "column?",
            "no-column",
            "ahead-behind",
            "no-ahead-behind",
            "renames",
            "no-renames",
            "show-stash",
            "null",
        ],
        &[],
    ),
    s(
        "git diff",
        "pusRabwWzMCBDl0123456789",
        "U",
        DIFF_LONG,
        GIT_DIFF_DANGER,
    ),
    s(
        "git show",
        "pusRabwWzMCBDl0123456789",
        "U",
        DIFF_LONG,
        GIT_DIFF_DANGER,
    ),
    s(
        "git log",
        "pusRabwWzMCBDlL0123456789",
        "nUSG",
        LOG_LONG,
        GIT_DIFF_DANGER,
    ),
    s("git rev-list", "0123456789", "n", LOG_LONG, GIT_DIFF_DANGER),
    s("git reflog", "0123456789", "n", LOG_LONG, GIT_DIFF_DANGER),
    s(
        "git reflog show",
        "0123456789",
        "n",
        LOG_LONG,
        GIT_DIFF_DANGER,
    ),
    s(
        "git rev-parse",
        "q",
        "",
        &[
            "short?",
            "abbrev-ref?",
            "verify",
            "show-toplevel",
            "git-dir",
            "is-inside-work-tree",
            "absolute-git-dir",
            "show-prefix",
            "show-cdup",
            "symbolic-full-name",
            "git-common-dir",
            "is-bare-repository",
            "quiet",
            "sq",
        ],
        &[],
    ),
    s(
        "git ls-files",
        "cdmotsuikzvfe",
        "xX",
        &[
            "cached",
            "deleted",
            "modified",
            "others",
            "ignored",
            "stage",
            "unmerged",
            "killed",
            "exclude-standard",
            "error-unmatch",
            "full-name",
            "abbrev?",
            "exclude=",
            "directory",
            "no-empty-directory",
            "eol",
            "recurse-submodules",
            "format=",
        ],
        &[],
    ),
    s(
        "git ls-tree",
        "rdtlz",
        "",
        &[
            "name-only",
            "name-status",
            "full-name",
            "full-tree",
            "abbrev?",
            "long",
            "object-only",
            "format=",
        ],
        &[],
    ),
    s(
        "git blame",
        "bcflnpstweMC",
        "L",
        &[
            "porcelain",
            "line-porcelain",
            "incremental",
            "show-email",
            "show-name",
            "show-number",
            "root",
            "show-stats",
            "date=",
            "ignore-rev=",
            "color-lines",
            "color-by-age",
        ],
        &["--contents"],
    ),
    s(
        "git describe",
        "",
        "",
        &[
            "tags",
            "all",
            "long",
            "abbrev?",
            "always",
            "dirty?",
            "contains",
            "exact-match",
            "match=",
            "exclude=",
            "first-parent",
            "candidates=",
        ],
        &[],
    ),
    s(
        "git grep",
        "ainvwlLchHcopqzEFGPI0123456789",
        "efABCm",
        &[
            "cached",
            "untracked",
            "no-index",
            "recurse-submodules",
            "ignore-case",
            "word-regexp",
            "invert-match",
            "files-with-matches",
            "files-without-match",
            "count",
            "line-number",
            "column",
            "heading",
            "break",
            "show-function",
            "function-context",
            "max-depth=",
            "extended-regexp",
            "fixed-strings",
            "perl-regexp",
            "basic-regexp",
            "all-match",
            "and",
            "or",
            "not",
            "threads=",
            "color?",
            "no-color",
            "null",
            "only-matching",
            "quiet",
            "text",
            "full-name",
            "exclude-standard",
            "max-count=",
            "context=",
            "before-context=",
            "after-context=",
        ],
        &["-O", "--open-files-in-pager", "--textconv"],
    ),
    s(
        "git cat-file",
        "tpsex",
        "",
        &[],
        &[
            "--textconv",
            "--filters",
            "--batch",
            "--batch-check",
            "--batch-command",
        ],
    ),
    s(
        "git merge-base",
        "a",
        "",
        &["all", "octopus", "is-ancestor", "independent", "fork-point"],
        &[],
    ),
    s(
        "git for-each-ref",
        "",
        "",
        &[
            "format=",
            "sort=",
            "count=",
            "points-at=",
            "merged?",
            "no-merged?",
            "contains?",
            "no-contains?",
            "shell",
            "perl",
            "python",
            "tcl",
        ],
        &[],
    ),
    s(
        "git check-ignore",
        "qvnz",
        "",
        &["quiet", "verbose", "non-matching", "no-index"],
        &[],
    ),
    s(
        "git branch",
        "arvl",
        "",
        &[
            "show-current",
            "list",
            "all",
            "remotes",
            "verbose",
            "sort=",
            "format=",
            "contains?",
            "merged?",
            "no-merged?",
            "points-at=",
            "column?",
            "no-column",
            "color?",
            "no-color",
        ],
        &[
            "-d",
            "-D",
            "-m",
            "-M",
            "-c",
            "-C",
            "-f",
            "--delete",
            "--move",
            "--copy",
            "--force",
            "--set-upstream-to",
            "--unset-upstream",
            "--edit-description",
            "-u",
        ],
    ),
    s(
        "git tag",
        "l",
        "n",
        &[
            "list",
            "sort=",
            "contains?",
            "no-contains?",
            "points-at=",
            "merged?",
            "no-merged?",
            "format=",
            "column?",
        ],
        &[
            "-d",
            "-a",
            "-s",
            "-f",
            "-m",
            "-F",
            "-u",
            "--delete",
            "--annotate",
            "--sign",
            "--force",
            "--message",
            "--file",
            "-e",
            "--edit",
        ],
    ),
    s("git remote", "v", "", &["verbose"], &[]),
    s("git stash list", "", "", LOG_LONG, GIT_DIFF_DANGER),
    s("git stash show", "pusR", "", DIFF_LONG, GIT_DIFF_DANGER),
    s(
        "git worktree list",
        "",
        "",
        &["porcelain", "verbose", "z"],
        &[],
    ),
    s(
        "git config",
        "lz",
        "",
        &[
            "get",
            "get-all",
            "get-regexp",
            "list",
            "local",
            "show-origin",
            "show-scope",
            "name-only",
            "null",
            "type=",
            "default=",
            "includes",
            "no-includes",
            "global",
            "system",
            "worktree",
        ],
        &[
            "--add",
            "--unset",
            "--unset-all",
            "--replace-all",
            "--rename-section",
            "--remove-section",
            "--edit",
            "-e",
            "--file",
            "-f",
            "--blob",
        ],
    ),
    s(
        "git help",
        "ag",
        "",
        &["all", "guides"],
        &["-w", "--web", "-m", "--man", "-i", "--info"],
    ),
    // --- Version control, writing (under the jail) --------------------------
    s(
        "git add",
        "AnvfuN",
        "",
        &[
            "all",
            "update",
            "dry-run",
            "verbose",
            "force",
            "intent-to-add",
            "ignore-errors",
            "ignore-removal",
            "no-all",
            "renormalize",
            "chmod=",
            "sparse",
        ],
        &["-e", "--edit", "-p", "--patch", "-i", "--interactive"],
    ),
    s(
        "git commit",
        "aqvsnoiz",
        "mFCt",
        &[
            "all",
            "message=",
            "file=",
            "amend",
            "no-edit",
            "quiet",
            "verbose",
            "signoff",
            "no-verify",
            "allow-empty",
            "allow-empty-message",
            "only",
            "include",
            "fixup=",
            "squash=",
            "author=",
            "date=",
            "reuse-message=",
            "cleanup=",
            "untracked-files?",
            "dry-run",
            "short",
            "porcelain",
            "trailer=",
            "reset-author",
            "no-gpg-sign",
        ],
        &[
            "-e",
            "--edit",
            "-c",
            "--reedit-message",
            "-p",
            "--patch",
            "--interactive",
            "-S",
            "--gpg-sign",
        ],
    ),
    s(
        "git checkout",
        "fqmt",
        "bB",
        &[
            "quiet",
            "force",
            "merge",
            "detach",
            "track?",
            "no-track",
            "orphan=",
            "ours",
            "theirs",
            "conflict=",
            "ignore-other-worktrees",
            "overwrite-ignore",
            "progress",
            "no-progress",
            "guess",
            "no-guess",
        ],
        &["-p", "--patch"],
    ),
    s(
        "git switch",
        "dfmqt",
        "cC",
        &[
            "create=",
            "force-create=",
            "detach",
            "discard-changes",
            "force",
            "merge",
            "quiet",
            "track?",
            "no-track",
            "guess",
            "no-guess",
            "orphan=",
            "progress",
            "no-progress",
        ],
        &[],
    ),
    s(
        "git restore",
        "SWqm",
        "s",
        &[
            "source=",
            "staged",
            "worktree",
            "quiet",
            "merge",
            "ours",
            "theirs",
            "ignore-unmerged",
            "overlay",
            "no-overlay",
            "conflict=",
            "progress",
        ],
        &["-p", "--patch"],
    ),
    s(
        "git stash",
        "uakq",
        "m",
        &[
            "include-untracked",
            "all",
            "keep-index",
            "no-keep-index",
            "quiet",
            "message=",
            "staged",
            "index",
        ],
        &["-p", "--patch"],
    ),
    s("git mv", "fkvn", "", &["force", "verbose", "dry-run"], &[]),
    s(
        "git rm",
        "frnq",
        "",
        &[
            "cached",
            "force",
            "dry-run",
            "quiet",
            "ignore-unmatch",
            "sparse",
        ],
        &[],
    ),
    s(
        "git apply",
        "Rv",
        "p",
        &[
            "check",
            "stat",
            "numstat",
            "summary",
            "index",
            "cached",
            "3way",
            "reverse",
            "reject",
            "verbose",
            "whitespace=",
            "exclude=",
            "include=",
            "unidiff-zero",
            "allow-empty",
            "recount",
        ],
        &["--directory"],
    ),
    s(
        "git init",
        "q",
        "b",
        &["quiet", "initial-branch="],
        &["--template", "--separate-git-dir", "--bare"],
    ),
    // --- Builds, tests, programs (under the jail) ---------------------------
    exact("cargo --version"),
    s("rustc --version", "v", "", &["verbose"], &[]),
    s("rustup show", "v", "", &["verbose"], &[]),
    s("cargo build", "qvr", "pjF", CARGO_LONG, CARGO_DANGER),
    s("cargo check", "qvr", "pjF", CARGO_LONG, CARGO_DANGER),
    s("cargo test", "qvr", "pjF", CARGO_LONG, CARGO_DANGER),
    s("cargo clippy", "qvr", "pjF", CARGO_LONG, CARGO_DANGER),
    s("cargo run", "qvr", "pjF", CARGO_LONG, CARGO_DANGER),
    s("cargo doc", "qvr", "pjF", CARGO_LONG, CARGO_DANGER),
    s(
        "cargo fmt",
        "qv",
        "p",
        &[
            "all",
            "check",
            "package=",
            "manifest-path=",
            "message-format=",
            "verbose",
            "quiet",
        ],
        CARGO_DANGER,
    ),
    s(
        "cargo tree",
        "qvd",
        "pFie",
        &[
            "no-dedupe",
            "duplicates",
            "invert=",
            "depth=",
            "edges=",
            "prefix=",
            "charset=",
            "format=",
            "features=",
            "all-features",
            "target=",
            "manifest-path=",
            "package=",
            "workspace",
            "locked",
            "offline",
        ],
        CARGO_DANGER,
    ),
    s(
        "cargo metadata",
        "qv",
        "",
        &[
            "no-deps",
            "format-version=",
            "features=",
            "all-features",
            "filter-platform=",
            "manifest-path=",
            "locked",
            "offline",
        ],
        CARGO_DANGER,
    ),
    s(
        "rustfmt",
        "qv",
        "",
        &[
            "check",
            "edition=",
            "emit=",
            "verbose",
            "quiet",
            "files-with-diff",
        ],
        &["--config-path"],
    ),
    exact("node --version"),
    exact("node -v"),
    exact("npm --version"),
    exact("npm -v"),
    exact("pnpm --version"),
    exact("pnpm -v"),
    exact("yarn --version"),
    exact("python --version"),
    exact("python3 --version"),
    exact("go version"),
    exact("tsc --version"),
    exact("make --version"),
    s("npm test", "s", "w", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("npm run", "s", "w", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("npm run-script", "s", "w", NODE_RUN_LONG, NODE_RUN_DANGER),
    s(
        "npm ls",
        "a",
        "",
        &[
            "all",
            "depth=",
            "json",
            "parseable",
            "long",
            "omit=",
            "link",
            "production",
            "dev",
        ],
        NODE_RUN_DANGER,
    ),
    s("pnpm test", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("pnpm run", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("pnpm build", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("pnpm lint", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("pnpm check", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("pnpm typecheck", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("pnpm format", "rws", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s(
        "pnpm ls",
        "r",
        "",
        &[
            "depth=",
            "json",
            "long",
            "parseable",
            "prod",
            "dev",
            "recursive",
        ],
        NODE_RUN_DANGER,
    ),
    program("pnpm exec", "rc", "F", NODE_RUN_LONG, NODE_RUN_DANGER),
    s("yarn test", "", "", &[], NODE_RUN_DANGER),
    s("yarn run", "", "", &[], NODE_RUN_DANGER),
    s("yarn build", "", "", &[], NODE_RUN_DANGER),
    s("yarn lint", "", "", &[], NODE_RUN_DANGER),
    s(
        "bun test",
        "",
        "t",
        &[
            "watch",
            "bail?",
            "timeout=",
            "test-name-pattern=",
            "coverage",
        ],
        &[],
    ),
    s(
        "bun run",
        "",
        "",
        &["silent", "bun"],
        &["--eval", "-e", "--print", "-p"],
    ),
    program(
        "npx",
        "yq",
        "",
        &["yes", "no", "no-install", "quiet"],
        &["-c", "--call", "-p", "--package"],
    ),
    program(
        "node",
        "",
        "",
        &[
            "test",
            "watch",
            "enable-source-maps",
            "no-warnings",
            "trace-warnings",
            "max-old-space-size=",
            "experimental-strip-types",
            "experimental-vm-modules",
            "test-reporter=",
            "test-name-pattern=",
        ],
        &[
            "-e",
            "--eval",
            "-p",
            "--print",
            "-i",
            "--interactive",
            "-r",
            "--require",
            "--import",
            "--loader",
            "--experimental-loader",
        ],
    ),
    program("python", "BdEhIOqsSuvVxW", "XWm", &[], &["-c", "-i"]),
    program("python3", "BdEhIOqsSuvVxW", "XWm", &[], &["-c", "-i"]),
    s(
        "tsc",
        "bpw",
        "p",
        &[
            "noEmit",
            "project=",
            "build",
            "pretty",
            "watch",
            "listFiles",
            "incremental",
            "skipLibCheck",
            "strict",
            "declaration",
            "emitDeclarationOnly",
            "outDir=",
            "rootDir=",
            "target=",
            "module=",
            "lib=",
            "jsx=",
            "showConfig",
            "listEmittedFiles",
            "extendedDiagnostics",
            "noEmitOnError",
            "verbose",
            "force",
            "clean",
            "dry",
        ],
        &["--plugins", "--generateTrace"],
    ),
    s(
        "mypy",
        "",
        "pm",
        &[
            "strict",
            "ignore-missing-imports",
            "no-incremental",
            "show-error-codes",
            "pretty",
            "config-file=",
            "python-version=",
            "follow-imports=",
            "exclude=",
            "check-untyped-defs",
            "disallow-untyped-defs",
            "warn-unused-ignores",
            "no-error-summary",
            "explicit-package-bases",
            "namespace-packages",
            "cache-dir=",
        ],
        &[
            "--install-types",
            "--shadow-file",
            "--junit-xml",
            "--html-report",
            "--txt-report",
            "--linecount-report",
            "--cobertura-xml-report",
            "--xml-report",
            "--any-exprs-report",
            "--lineprecision-report",
            "--linecoverage-report",
            "--memory-xml-report",
            "-c",
            "--command",
        ],
    ),
    s(
        "pytest",
        "xqvslr",
        "knmc",
        &[
            "tb=",
            "maxfail=",
            "lf",
            "last-failed",
            "ff",
            "failed-first",
            "collect-only",
            "durations=",
            "no-header",
            "disable-warnings",
            "verbose",
            "quiet",
            "exitfirst",
            "capture=",
            "showlocals",
            "color=",
            "deselect=",
            "ignore=",
            "strict-markers",
            "runxfail",
            "sw",
            "stepwise",
            "co",
            "rootdir=",
            "junitxml=",
            "cov=",
            "cov-report=",
        ],
        &["-p", "--pdb", "--trace", "--pdbcls"],
    ),
    program(
        "uv run",
        "q",
        "",
        &[
            "no-sync", "frozen", "locked", "project=", "quiet", "offline",
        ],
        &[
            "--with",
            "--with-requirements",
            "--python",
            "-p",
            "--script",
        ],
    ),
    s(
        "ruff check",
        "qen",
        "",
        &[
            "fix",
            "diff",
            "select=",
            "ignore=",
            "extend-select=",
            "config=",
            "output-format=",
            "show-fixes",
            "unsafe-fixes",
            "line-length=",
            "target-version=",
            "quiet",
            "exit-zero",
            "statistics",
            "no-cache",
        ],
        &[],
    ),
    s(
        "ruff format",
        "q",
        "",
        &[
            "check",
            "diff",
            "config=",
            "line-length=",
            "quiet",
            "no-cache",
        ],
        &[],
    ),
    Schema {
        command: "go build",
        flags: "",
        valued: "",
        long: GO_FLAGS,
        danger: GO_DANGER,
        mode: Mode::SingleDash,
    },
    Schema {
        command: "go test",
        flags: "",
        valued: "",
        long: GO_FLAGS,
        danger: GO_DANGER,
        mode: Mode::SingleDash,
    },
    Schema {
        command: "go vet",
        flags: "",
        valued: "",
        long: GO_FLAGS,
        danger: GO_DANGER,
        mode: Mode::SingleDash,
    },
    Schema {
        command: "go run",
        flags: "",
        valued: "",
        long: GO_FLAGS,
        danger: GO_DANGER,
        mode: Mode::SingleDash,
    },
    Schema {
        command: "go fmt",
        flags: "",
        valued: "",
        long: GO_FLAGS,
        danger: GO_DANGER,
        mode: Mode::SingleDash,
    },
    s("gofmt", "lwdse", "r", &[], &[]),
    s(
        "make",
        "kinsBetqrRwS",
        "jfCo",
        &[
            "jobs?",
            "keep-going",
            "dry-run",
            "silent",
            "quiet",
            "always-make",
            "directory=",
            "file=",
            "makefile=",
            "no-print-directory",
            "print-directory",
            "ignore-errors",
            "question",
            "trace",
            "warn-undefined-variables",
            "environment-overrides",
        ],
        &["--eval", "-E"],
    ),
    program(
        "bash",
        "eux",
        "o",
        &[],
        &["-c", "-s", "-i", "--rcfile", "--init-file", "-O", "+O"],
    ),
    program("sh", "eux", "o", &[], &["-c", "-s", "-i"]),
    program("zsh", "eux", "o", &[], &["-c", "-s", "-i"]),
    // --- Files in the project ----------------------------------------------
    s("mkdir", "pv", "m", &["parents", "verbose", "mode="], &[]),
    s(
        "touch",
        "acfhm",
        "rtd",
        &["no-create", "date=", "reference="],
        &[],
    ),
    s(
        "cp",
        "aRrfinpvlsuxHLPTX",
        "t",
        &[
            "recursive",
            "force",
            "no-clobber",
            "preserve?",
            "archive",
            "target-directory=",
            "verbose",
            "update?",
            "dereference",
            "no-dereference",
            "interactive",
            "parents",
            "no-target-directory",
        ],
        &[],
    ),
    s(
        "mv",
        "finvuT",
        "tS",
        &[
            "force",
            "interactive",
            "no-clobber",
            "verbose",
            "update?",
            "target-directory=",
            "no-target-directory",
            "suffix=",
        ],
        &[],
    ),
    s(
        "rm",
        "rRfidv",
        "",
        &[
            "recursive",
            "force",
            "interactive?",
            "dir",
            "verbose",
            "one-file-system",
            "preserve-root?",
        ],
        &["--no-preserve-root"],
    ),
    s(
        "rmdir",
        "pv",
        "",
        &["parents", "verbose", "ignore-fail-on-non-empty"],
        &[],
    ),
    s(
        "ln",
        "sfnvTirLP",
        "tS",
        &[
            "symbolic",
            "force",
            "no-dereference",
            "verbose",
            "target-directory=",
            "no-target-directory",
            "relative",
            "logical",
            "physical",
        ],
        &[],
    ),
    s(
        "chmod",
        "RvcfhHLP",
        "",
        &[
            "recursive",
            "verbose",
            "changes",
            "silent",
            "quiet",
            "reference=",
        ],
        &[],
    ),
    s("tee", "aip", "", &["append", "ignore-interrupts"], &[]),
];

/// `test`'s operators: the only words of `test` and `[` that start with
/// a dash.
const TEST_OPERATORS: &[&str] = &[
    "-a", "-b", "-c", "-d", "-e", "-f", "-g", "-h", "-k", "-n", "-o", "-p", "-r", "-s", "-t", "-u",
    "-w", "-x", "-z", "-L", "-S", "-G", "-O", "-N", "-nt", "-ot", "-ef", "-eq", "-ne", "-lt",
    "-le", "-gt", "-ge",
];

const GO_FLAGS: &[&str] = &[
    "v",
    "race",
    "run=",
    "count=",
    "timeout=",
    "cover",
    "coverprofile=",
    "short",
    "bench=",
    "benchmem",
    "tags=",
    "p=",
    "failfast",
    "json",
    "x",
    "mod=",
    "trimpath",
    "o=",
    "skip=",
    "shuffle=",
    "cpu=",
    "parallel=",
    "list=",
    "buildvcs=",
    "a",
    "n",
    "l",
    "w",
    "d",
    "s",
];
const GO_DANGER: &[&str] = &[
    "-exec",
    "-toolexec",
    "-ldflags",
    "-gcflags",
    "-asmflags",
    "-overlay",
    "-modfile",
    "-pgo",
    "-vettool",
];

/// `find`'s primaries a rule may let through, with how many words each
/// takes; anything else, or a computed word, is not understood.
const FIND_PRIMARIES: &[(&str, usize)] = &[
    ("-name", 1),
    ("-iname", 1),
    ("-path", 1),
    ("-ipath", 1),
    ("-wholename", 1),
    ("-iwholename", 1),
    ("-regex", 1),
    ("-iregex", 1),
    ("-regextype", 1),
    ("-type", 1),
    ("-xtype", 1),
    ("-maxdepth", 1),
    ("-mindepth", 1),
    ("-mtime", 1),
    ("-mmin", 1),
    ("-atime", 1),
    ("-amin", 1),
    ("-ctime", 1),
    ("-cmin", 1),
    ("-newer", 1),
    ("-newermt", 1),
    ("-size", 1),
    ("-perm", 1),
    ("-user", 1),
    ("-group", 1),
    ("-uid", 1),
    ("-gid", 1),
    ("-links", 1),
    ("-inum", 1),
    ("-samefile", 1),
    ("-lname", 1),
    ("-ilname", 1),
    ("-empty", 0),
    ("-not", 0),
    ("-a", 0),
    ("-and", 0),
    ("-o", 0),
    ("-or", 0),
    ("-print", 0),
    ("-print0", 0),
    ("-prune", 0),
    ("-depth", 0),
    ("-xdev", 0),
    ("-mount", 0),
    ("-readable", 0),
    ("-writable", 0),
    ("-executable", 0),
    ("-ls", 0),
    ("-quit", 0),
    ("-true", 0),
    ("-false", 0),
    ("-nouser", 0),
    ("-nogroup", 0),
    ("-noleaf", 0),
    ("-printf", 1),
    ("-P", 0),
    ("!", 0),
    ("(", 0),
    (")", 0),
    (",", 0),
];
const FIND_DANGER: &[&str] = &[
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls",
    "-L", "-H", "-follow",
];

/// The schema for a command's words, and how many words name it.
#[must_use]
pub fn schema_for(words: &[Word]) -> Option<(&'static Schema, usize)> {
    SCHEMAS
        .iter()
        .filter_map(|schema| {
            let parts: Vec<&str> = schema.command.split(' ').collect();
            (parts.len() <= words.len()
                && parts
                    .iter()
                    .zip(words)
                    .all(|(part, word)| word.lit() == Some(*part)))
            .then_some((schema, parts.len()))
        })
        .max_by_key(|(_, len)| *len)
}

/// A program of the project named by its path (`./build.sh`): its words
/// are its own, every one still checked for computed words and globs.
fn is_program_path(word: &Word) -> bool {
    word.lit().is_some_and(|name| {
        name.starts_with("./") || name.starts_with("../") || name.starts_with('/')
    })
}

/// The floors one command raises from what the engine understands of it;
/// `true` when a schema read it (an allow may then decide it, when no
/// floor came back).
#[must_use]
pub fn check(words: &[Word]) -> (Vec<Floor>, bool) {
    let mut floors = Vec::new();
    if words.is_empty() {
        return (floors, true);
    }
    if is_program_path(&words[0]) {
        free_words(&words[1..], &mut floors);
        return (floors, true);
    }
    let Some((schema, start)) = schema_for(words) else {
        // No schema: computed words and globs are still not understood.
        free_words(&words[1..], &mut floors);
        return (floors, false);
    };
    let rest = &words[start..];
    match schema.mode {
        Mode::Exact => {
            if let Some(first) = rest.first() {
                floors.push(Floor::new("option_unknown", first.shown()));
            }
        }
        Mode::Operands => {
            free_words(rest, &mut floors);
            for word in rest {
                if let Word::Lit(text) = word {
                    if text.len() > 1
                        && text.starts_with('-')
                        && !schema.long.contains(&text.as_str())
                    {
                        floors.push(Floor::new("option_unknown", text.clone()));
                    }
                }
            }
        }
        Mode::Find => find(rest, &mut floors),
        Mode::Standard | Mode::Program | Mode::SingleDash => standard(schema, rest, &mut floors),
    }
    (floors, true)
}

/// Words that are not options: a computed word or a glob is not
/// understood.
fn free_words(words: &[Word], floors: &mut Vec<Floor>) {
    for word in words {
        match word {
            Word::Dyn(_) => floors.push(Floor::new("computed_word", word.shown())),
            // A glob is never understood, an option-looking one included
            // (`-e*` may expand to `-exec`).
            Word::Glob(text) => floors.push(Floor::new("glob_word", text.clone())),
            Word::Lit(_) => {}
        }
    }
}

/// The option an option word names: exact, or the one option a
/// getopt_long abbreviation stands for. Returns the entry and whether it
/// is dangerous; `Err` with the floor otherwise.
fn long_option<'a>(schema: &'a Schema, name: &str, dash: &str) -> Result<&'a str, Floor> {
    let shown = format!("{dash}{name}");
    let bare = |entry: &'a str| entry.trim_end_matches(['=', '?']);
    let danger_names: Vec<&str> = schema
        .danger
        .iter()
        .filter_map(|entry| entry.strip_prefix(dash))
        .filter(|entry| dash == "-" || !entry.starts_with('-'))
        .filter(|entry| dash != "-" || entry.len() > 1 || schema.mode == Mode::SingleDash)
        .collect();
    // A dangerous option first, by its name or by an abbreviation of it:
    // the harmless list never overrides the dangerous one.
    if danger_names.iter().any(|danger| danger.starts_with(name)) {
        return Err(Floor::new("option_danger", shown));
    }
    if let Some(entry) = schema.long.iter().find(|entry| bare(entry) == name) {
        return Ok(entry);
    }
    let safe: Vec<&str> = schema
        .long
        .iter()
        .copied()
        .filter(|entry| bare(entry).starts_with(name))
        .collect();
    match safe.as_slice() {
        // An abbreviation of one option only, as getopt_long reads it (Go's
        // flags take no abbreviation).
        [one] if !name.is_empty() && schema.mode != Mode::SingleDash => Ok(one),
        _ => Err(Floor::new("option_unknown", shown)),
    }
}

fn standard(schema: &Schema, words: &[Word], floors: &mut Vec<Floor>) {
    let mut i = 0;
    let mut operands_only = false;
    while i < words.len() {
        let word = &words[i];
        i += 1;
        let text = match word {
            Word::Dyn(_) => {
                floors.push(Floor::new("computed_word", word.shown()));
                continue;
            }
            Word::Glob(text) => {
                floors.push(Floor::new("glob_word", text.clone()));
                continue;
            }
            Word::Lit(text) => text.as_str(),
        };
        if operands_only || text == "-" || !text.starts_with('-') {
            if schema.mode == Mode::Program && !operands_only {
                // The program: what follows is its own.
                free_words(&words[i..], floors);
                return;
            }
            continue;
        }
        if text == "--" {
            operands_only = true;
            continue;
        }
        let long = schema.mode == Mode::SingleDash || text.starts_with("--");
        if long {
            let dash = if text.starts_with("--") { "--" } else { "-" };
            let body = &text[dash.len()..];
            let (name, value) = match body.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (body, None),
            };
            match long_option(schema, name, dash) {
                Err(floor) => floors.push(floor),
                Ok(entry) => {
                    if entry.ends_with("==") {
                        // `--arg name value`.
                        i += 2;
                    } else if entry.ends_with('=') {
                        if value.is_none() {
                            i += 1;
                        }
                    } else if !entry.ends_with('?') && value.is_some() {
                        floors.push(Floor::new("option_unknown", text));
                    }
                }
            }
            continue;
        }
        // A cluster of short options: `-rn`, `-n20`, `-e<script>`.
        let cluster: Vec<char> = text.chars().skip(1).collect();
        for (at, c) in cluster.iter().enumerate() {
            let attached = at + 1 < cluster.len();
            let short = format!("-{c}");
            if schema.danger.contains(&short.as_str()) {
                floors.push(Floor::new("option_danger", short));
                break;
            }
            if attached && schema.danger.contains(&format!("-{c}<").as_str()) {
                floors.push(Floor::new("option_danger", text));
                break;
            }
            if schema.flags.contains(*c) {
                continue;
            }
            if schema.valued.contains(*c) {
                if !attached {
                    i += 1;
                }
                // `python -m pytest`: the module is the program, and what
                // follows is its own.
                if schema.mode == Mode::Program && *c == 'm' {
                    let value = if attached { None } else { words.get(i - 1) };
                    if matches!(value, Some(Word::Dyn(_) | Word::Glob(_))) {
                        floors.push(Floor::new(
                            "computed_word",
                            value.map(Word::shown).unwrap_or_default(),
                        ));
                    }
                    free_words(&words[i..], floors);
                    return;
                }
                break;
            }
            floors.push(Floor::new("option_unknown", short));
            break;
        }
    }
}

fn find(words: &[Word], floors: &mut Vec<Floor>) {
    // A computed word or a glob anywhere in `find`'s words: a starting
    // point no one resolved, or a primary it may become (`-e*` is `-exec`
    // once the disk has a file named so).
    free_words(words, floors);
    let mut i = 0;
    // The starting points.
    while let Some(word) = words.get(i) {
        let text = word.shown();
        if text.starts_with('-') || text == "(" || text == "!" {
            break;
        }
        i += 1;
    }
    while let Some(word) = words.get(i) {
        i += 1;
        let Some(text) = word.lit() else { continue };
        if FIND_DANGER.contains(&text) {
            floors.push(Floor::new("option_danger", text));
            if text.starts_with("-exec") || text.starts_with("-ok") {
                while let Some(next) = words.get(i) {
                    i += 1;
                    if matches!(next.lit(), Some(";" | "+")) {
                        break;
                    }
                }
            }
            continue;
        }
        match FIND_PRIMARIES.iter().find(|(name, _)| *name == text) {
            Some((_, takes)) => i += takes,
            None => floors.push(Floor::new("option_unknown", text)),
        }
    }
}

/// Whether every option of `words` is written, literally, in `pattern`
/// (a person's rule about a command no schema describes).
#[must_use]
pub fn options_in_pattern(words: &[Word], pattern: &str) -> Option<String> {
    let written: Vec<&str> = pattern.split(' ').collect();
    let mut after_dashes = false;
    for word in words.iter().skip(1) {
        let Some(text) = word.lit() else {
            // A computed word or a glob where options are read is an
            // option the rule does not list.
            if after_dashes {
                continue;
            }
            return Some(word.shown().to_string());
        };
        if text == "--" {
            after_dashes = true;
            continue;
        }
        if !after_dashes && text.starts_with('-') && text != "-" && !written.contains(&text) {
            return Some(text.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dangerous list is read before the harmless one: a name in both
    /// is dangerous.
    #[test]
    fn the_dangerous_list_is_read_first() {
        let schema = Schema {
            command: "tool",
            flags: "",
            valued: "",
            long: &["install-types", "pre"],
            danger: &["--install-types", "--pre-glob"],
            mode: Mode::Standard,
        };
        assert!(long_option(&schema, "install-types", "--").is_err());
        // `--pre` abbreviates `--pre-glob` as much as it names `pre`.
        assert!(long_option(&schema, "pre", "--").is_err());
    }

    /// No option is both harmless and dangerous for one command: the
    /// engine reads the dangerous list first, and a name in both would
    /// say the schema was written carelessly.
    #[test]
    fn no_option_is_both_harmless_and_dangerous() {
        let mut both = Vec::new();
        for schema in SCHEMAS {
            for danger in schema.danger {
                if danger.ends_with('<') {
                    // `-e<`: only the attached form of a valued option.
                    continue;
                }
                let long = danger.strip_prefix("--").or_else(|| {
                    (schema.mode == Mode::SingleDash).then(|| danger.trim_start_matches('-'))
                });
                match long {
                    Some(name) => {
                        if schema
                            .long
                            .iter()
                            .any(|entry| entry.trim_end_matches(['=', '?']) == name)
                        {
                            both.push(format!("{}: {danger}", schema.command));
                        }
                    }
                    None => {
                        let short = danger.trim_start_matches(['-', '+']);
                        let mut chars = short.chars();
                        if let (Some(c), None) = (chars.next(), chars.next()) {
                            if schema.flags.contains(c) || schema.valued.contains(c) {
                                both.push(format!("{}: {danger}", schema.command));
                            }
                        } else if schema.long.contains(danger) {
                            both.push(format!("{}: {danger}", schema.command));
                        }
                    }
                }
            }
        }
        for danger in FIND_DANGER {
            if FIND_PRIMARIES.iter().any(|(name, _)| name == danger) {
                both.push(format!("find: {danger}"));
            }
        }
        assert!(both.is_empty(), "harmless and dangerous at once: {both:#?}");
    }
}
