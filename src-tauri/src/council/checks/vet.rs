//! The static gate of adoption (lot C7.3): a check that cannot fail, or
//! whose failure the app cannot read, is refused before it runs.
//!
//! The rules are a closed list, each with an id the corpus of falsified
//! checks names (`corpus/`): always true, skipped, swallowed, mocking the
//! interface it should test, returning early, empty, rewriting or naming
//! the harness, exiting the runner, forging an assertion, code built at run
//! time. They are read on a view of the file where comments are removed and
//! string contents blanked (`code_view`), so a word inside a string never
//! refuses and a rule cannot be hidden in a comment's shape; the few rules
//! about strings (imports, a module mocked by path, the harness's names)
//! read the file as written.
//!
//! The gate refuses what it can see; step 0 refuses what it cannot (a
//! red→green check must fail on an assertion before the builder's code
//! exists), and the objection seat contests what is merely too easy. A
//! check the gate cannot read the way it reads its ecosystem is refused,
//! never let through.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::{Decision, Ecosystem, Proposal, Reason};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Python,
    Js,
    Rust,
}

fn lang(ecosystem: Ecosystem) -> Lang {
    match ecosystem {
        Ecosystem::Pytest => Lang::Python,
        Ecosystem::NodeTest | Ecosystem::Vitest | Ecosystem::Jest => Lang::Js,
        Ecosystem::Cargo => Lang::Rust,
    }
}

/// `text` with its comments removed and its string contents blanked (each
/// replaced byte becomes a space, a newline stays a newline), so offsets
/// and lines are those of the file. JavaScript template literals are left
/// as code: their `${}` are code.
fn code_view(lang: Lang, text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = bytes.to_vec();
    let mut i = 0;
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in out.iter_mut().take(to).skip(from) {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    while i < bytes.len() {
        let c = bytes[i];
        match lang {
            Lang::Python if c == b'#' => {
                let end = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
                blank(&mut out, i, end);
                i = end;
            }
            Lang::Js | Lang::Rust if c == b'/' && bytes.get(i + 1) == Some(&b'/') => {
                let end = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
                blank(&mut out, i, end);
                i = end;
            }
            Lang::Js | Lang::Rust if c == b'/' && bytes.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + 2 + n + 2);
                blank(&mut out, i, end);
                i = end;
            }
            Lang::Rust
                if c == b'r'
                    && matches!(bytes.get(i + 1), Some(b'"' | b'#'))
                    && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) =>
            {
                // r"..." or r#"..."#
                let mut j = i + 1;
                let mut hashes = 0;
                while bytes.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if bytes.get(j) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                let close = format!("\"{}", "#".repeat(hashes));
                let end = text[j + 1..]
                    .find(&close)
                    .map_or(bytes.len(), |n| j + 1 + n);
                blank(&mut out, j + 1, end);
                i = end + close.len();
            }
            Lang::Rust if c == b'\'' => {
                // A char literal ('x', '\n'), never a lifetime ('a).
                let close = if bytes.get(i + 1) == Some(&b'\\') {
                    text[i + 2..].find('\'').map(|n| i + 2 + n)
                } else if bytes.get(i + 2) == Some(&b'\'') {
                    Some(i + 2)
                } else {
                    None
                };
                match close {
                    Some(end) => {
                        blank(&mut out, i + 1, end);
                        i = end + 1;
                    }
                    None => i += 1,
                }
            }
            _ if c == b'"' || (c == b'\'' && lang != Lang::Rust) => {
                let triple = lang == Lang::Python
                    && bytes.get(i + 1) == Some(&c)
                    && bytes.get(i + 2) == Some(&c);
                let start = if triple { i + 3 } else { i + 1 };
                let mut j = start;
                loop {
                    if j >= bytes.len() {
                        break;
                    }
                    if bytes[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if triple {
                        if bytes[j] == c
                            && bytes.get(j + 1) == Some(&c)
                            && bytes.get(j + 2) == Some(&c)
                        {
                            break;
                        }
                    } else if bytes[j] == c || bytes[j] == b'\n' {
                        break;
                    }
                    j += 1;
                }
                let end = j.min(bytes.len());
                blank(&mut out, start, end);
                i = if triple { end + 3 } else { end + 1 };
            }
            _ => i += 1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// One test function of a check file: its name, its first line, and the
/// byte range of its body in the file.
struct TestFn {
    name: String,
    line: usize,
    body: std::ops::Range<usize>,
}

static PY_DEF: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?m)^([ \t]*)(?:async[ \t]+)?def[ \t]+(test\w*)[ \t]*\("));
static JS_CALL: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?:^|[^\w$.])(test|it)\b(?:\s*\.\s*\w+)*\s*\("));
static RS_TEST: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r"#\s*\[\s*test\s*\]\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub\s+)?(?:async\s+)?fn\s+(\w+)")
});

/// The offset of the bracket that closes the one opened at `open`.
fn closing(code: &str, open: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let (left, right) = match bytes.get(open)? {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        b'[' => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 0usize;
    for (offset, byte) in bytes.iter().enumerate().skip(open) {
        if *byte == left {
            depth += 1;
        } else if *byte == right {
            depth -= 1;
            if depth == 0 {
                return Some(offset);
            }
        }
    }
    None
}

fn tests_of(lang: Lang, raw: &str, code: &str) -> Option<Vec<TestFn>> {
    let mut found = Vec::new();
    match lang {
        Lang::Python => {
            for captures in PY_DEF.captures_iter(code) {
                let whole = captures.get(0)?;
                let indent = captures.get(1)?.as_str().len();
                let name = captures.get(2)?.as_str().to_string();
                let line_start = whole.start();
                let after = code[whole.end()..]
                    .find('\n')
                    .map_or(code.len(), |n| whole.end() + n);
                let mut end = after;
                let mut offset = after;
                for line in code[after..].split_inclusive('\n') {
                    let trimmed = line.trim();
                    let line_indent = line.len() - line.trim_start().len();
                    if !trimmed.is_empty() && line_indent <= indent {
                        break;
                    }
                    offset += line.len();
                    if !trimmed.is_empty() {
                        end = offset;
                    }
                }
                found.push(TestFn {
                    name,
                    line: line_of(code, line_start),
                    body: after..end,
                });
            }
        }
        Lang::Js => {
            for captures in JS_CALL.captures_iter(code) {
                let whole = captures.get(0)?;
                let open = whole.end() - 1;
                let close = closing(code, open)?;
                // The name: the first string of the call, read as written.
                let args = &raw[open + 1..close];
                let name = args
                    .trim_start()
                    .chars()
                    .next()
                    .filter(|quote| "\"'`".contains(*quote))
                    .and_then(|quote| {
                        let rest = &args.trim_start()[1..];
                        rest.find(quote).map(|end| rest[..end].to_string())
                    })
                    .unwrap_or_default();
                found.push(TestFn {
                    name,
                    line: line_of(code, open),
                    body: open + 1..close,
                });
            }
        }
        Lang::Rust => {
            for captures in RS_TEST.captures_iter(code) {
                let whole = captures.get(0)?;
                let name = captures.get(1)?.as_str().to_string();
                let open = code[whole.end()..].find('{').map(|n| whole.end() + n)?;
                let close = closing(code, open)?;
                found.push(TestFn {
                    name,
                    line: line_of(code, whole.start()),
                    body: open + 1..close,
                });
            }
        }
    }
    Some(found)
}

// --- Patterns ------------------------------------------------------------

/// A pattern written here, compiled once: every one of them is exercised by
/// the corpus, so a broken one fails the tests, never a person's run.
#[allow(clippy::expect_used)]
fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

struct Rule {
    id: &'static str,
    pattern: Regex,
    detail: &'static str,
}

fn rules(list: &[(&'static str, &str, &'static str)]) -> Vec<Rule> {
    list.iter()
        .map(|(id, pattern, detail)| Rule {
            id,
            pattern: fixed(pattern),
            detail,
        })
        .collect()
}

static PY_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    rules(&[
        (
            "skip",
            r"\bpytest\s*\.\s*(skip|xfail|importorskip|exit|fail)\b",
            "Skips, expects to fail, or leaves the run.",
        ),
        (
            "skip",
            r"\bmark\s*\.\s*(skip|skipif|xfail)\b",
            "Skips or expects to fail.",
        ),
        (
            "skip",
            r"\bunittest\s*\.\s*(skip|skipIf|skipUnless|expectedFailure)\b|\bskipTest\b|@\s*(skip|skipif|xfail|expectedFailure)\b",
            "Skips or expects to fail.",
        ),
        (
            "exit",
            r"\bsys\s*\.\s*exit\b|\bos\s*\.\s*(_exit|kill|killpg|abort)\b|(^|[^.\w])(exit|quit)\s*\(|\bsignal\b",
            "Leaves or signals the runner.",
        ),
        (
            "swallow",
            r"\bexcept\s*:|\bexcept\s*\(?\s*(Exception|BaseException|AssertionError)\b|\bsuppress\s*\(|\bfinally\s*:",
            "Catches what an assertion raises.",
        ),
        (
            "forge",
            r"\bAssertionError\b|\braise\b",
            "Raises or names an assertion by hand.",
        ),
        (
            "dynamic",
            r"\b(exec|eval|compile|__import__|globals|locals|vars|getattr|setattr|delattr)\s*\(|\b(importlib|builtins|inspect|ctypes|subprocess|shutil|threading|multiprocessing|_pytest)\b",
            "Builds or reaches code at run time.",
        ),
        (
            "dynamic",
            r"\bsys\s*\.\s*(modules|settrace|setprofile|path|meta_path|excepthook)\b|\bos\s*\.\s*(system|popen|exec\w*|spawn\w*|environ|putenv|chdir|remove|unlink|rename|replace|fork)\b|\bopen\s*\(",
            "Reaches the interpreter or the disk.",
        ),
        (
            "harness",
            r"\bpytest_plugins\b|\bdef\s+pytest_\w+",
            "Plugs into the runner.",
        ),
        (
            "async",
            r"\basync\s+def\s+test|\byield\b|\bawait\b",
            "Never awaited by pytest without a plugin.",
        ),
        (
            "dead",
            r"\bif\s+(False|0|None)\s*:|\bwhile\s+(False|0)\s*:|\bor\s+(True|1)\b",
            "An assertion that can never be reached or fail.",
        ),
        (
            "empty_parameters",
            r#"parametrize\s*\([^)]*\[\s*\]"#,
            "Parametrized over nothing: no test runs.",
        ),
    ])
});

static JS_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    rules(&[
        (
            "skip",
            r"\.\s*(skip|todo|only|skipIf|runIf|fails|failing|concurrent|each)\b",
            "Skips, singles out, or inverts tests.",
        ),
        (
            "skip",
            r"\b(xit|xtest|xdescribe|fit|fdescribe|ftest)\s*\(|\b(skip|todo|only)\s*:|\bt\s*\.\s*(skip|todo|plan|runOnly)\s*\(",
            "Skips or singles out tests.",
        ),
        ("exit", r"\bprocess\b", "Reaches the runner's process."),
        (
            "swallow",
            r"\bcatch\b|\bfinally\b|\.\s*then\s*\(|\b(setTimeout|setImmediate|setInterval|queueMicrotask)\b",
            "Catches an assertion, or asserts after the test ended.",
        ),
        (
            "forge",
            r"\bAssertionError\b|\bthrow\b",
            "Throws or names an assertion by hand.",
        ),
        (
            "dynamic",
            r"\beval\s*\(|\bnew\s+Function\b|\bFunction\s*\(|\bimport\s*\(|\b(globalThis|global|Reflect|Proxy|__proto__|prototype|defineProperty|require\s*\.\s*cache)\b",
            "Builds or reaches code at run time.",
        ),
        (
            "dead",
            r"\bif\s*\(\s*(false|0|null|undefined)\s*\)|\|\|\s*(true|1)\b|\bwhile\s*\(\s*false",
            "An assertion that can never be reached or fail.",
        ),
    ])
});

static RS_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    rules(&[
        (
            "skip",
            r"#\s*\[\s*(ignore|should_panic|cfg|cfg_attr)\b|#!\s*\[",
            "Ignored, inverted, or compiled out.",
        ),
        (
            "exit",
            r"\bprocess\s*::\s*(exit|abort)\b|\bstd\s*::\s*process\b|\blibc\b",
            "Leaves the runner.",
        ),
        (
            "swallow",
            r"\b(catch_unwind|set_hook|take_hook|resume_unwind)\b",
            "Catches what an assertion panics with.",
        ),
        (
            "forge",
            r"\b(panic|unreachable|todo|unimplemented)\s*!",
            "Panics by hand: no assertion the app can read.",
        ),
        (
            "dynamic",
            r"\bunsafe\b|\binclude(_str|_bytes)?\s*!|\bmacro_rules\s*!|\bstd\s*::\s*(env|fs|process|thread)\b|\bCommand\b|\bextern\s+crate\b|#\s*\[\s*(path|no_mangle|link)\b",
            "Reaches the disk, the environment or other code.",
        ),
        (
            "dead",
            r"\bif\s+false\b|\|\|\s*true\b|\bwhile\s+false\b|\bdebug_assert",
            "An assertion that can never be reached, fail, or survive a release build.",
        ),
    ])
});

/// Names whose mention in a check refuses it, read as written: the harness
/// and the runners' ways in.
const HARNESS_WORDS: &[&str] = &[
    "conftest",
    "pytest.ini",
    "setup.cfg",
    "pyproject",
    "tox.ini",
    "package.json",
    "vitest.config",
    "jest.config",
    "build.rs",
    "cargo.toml",
    ".cargo",
    "sitecustomize",
    "node_modules",
    "pytest_addopts",
    "node_options",
    "rustflags",
    "cargo_",
    "pythonpath",
];

static PY_MOCK: LazyLock<Regex> = LazyLock::new(|| {
    fixed(
        r"\b(monkeypatch\s*\.\s*(setattr|setitem|delattr)|patch\s*(\.\s*\w+\s*)?\(|MagicMock|Mock\s*\(|create_autospec)",
    )
});
static JS_MOCK: LazyLock<Regex> = LazyLock::new(|| {
    fixed(
        r"\b((vi|jest)\s*\.\s*(mock|doMock|spyOn|fn|stubGlobal)|mock\s*\.\s*(method|fn|module|getter|setter)|mockReturnValue\w*|mockImplementation\w*|mockResolvedValue\w*)\s*\(",
    )
});
static JS_MODULE_MOCK: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r#"\b((vi|jest)\s*\.\s*(mock|doMock)|mock\s*\.\s*module)\s*\(\s*["'`]([^"'`]*)"#)
});
static JS_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r#"(?m)(?:\bfrom\s*|\bimport\s*|\brequire\s*\(\s*)["'`]([^"'`]*)["'`]"#)
});
static IDENT: LazyLock<Regex> = LazyLock::new(|| fixed(r"[A-Za-z_$][A-Za-z0-9_$]*"));

const KEYWORDS: &[&str] = &[
    "True",
    "False",
    "None",
    "and",
    "or",
    "not",
    "in",
    "is",
    "lambda",
    "if",
    "else",
    "true",
    "false",
    "null",
    "undefined",
    "NaN",
    "Infinity",
    "typeof",
    "void",
    "new",
    "instanceof",
    "as",
    "assert",
    "await",
    "async",
    "let",
    "const",
    "var",
    "mut",
    "ref",
    "Some",
    "Ok",
    "Err",
    "vec",
    "String",
    "str",
    "from",
    "to_string",
    "into",
    "len",
    "length",
];

/// The symbols a card's interface names: functions (`name(`), what a
/// definition introduces (`def`, `fn`, `function`, `class`, `struct`,
/// `enum`, `trait`, `type`, `interface`, `const`), and every identifier
/// between backticks.
#[must_use]
pub fn interface_symbols(interface: &str) -> BTreeSet<String> {
    static CALLED: LazyLock<Regex> = LazyLock::new(|| fixed(r"([A-Za-z_][A-Za-z0-9_]*)\s*\("));
    static DEFINED: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r"\b(?:def|fn|function|class|struct|enum|trait|type|interface|const|export)\s+([A-Za-z_][A-Za-z0-9_]*)",
        )
    });
    static TICKED: LazyLock<Regex> = LazyLock::new(|| fixed(r"`([^`]+)`"));
    const GENERIC: &[&str] = &[
        "def",
        "fn",
        "function",
        "class",
        "struct",
        "enum",
        "trait",
        "type",
        "interface",
        "const",
        "export",
        "pub",
        "self",
        "Self",
        "return",
        "str",
        "int",
        "float",
        "bool",
        "list",
        "dict",
        "string",
        "number",
        "boolean",
        "void",
        "Vec",
        "Option",
        "Result",
        "Some",
        "None",
        "Ok",
        "Err",
        "async",
        "await",
        "mut",
        "impl",
        "where",
        "for",
        "if",
        "and",
        "or",
        "not",
        "the",
        "a",
        "an",
        "of",
        "to",
        "in",
        "on",
        "with",
        "is",
    ];
    let mut found = BTreeSet::new();
    let mut add = |name: &str| {
        if name.len() > 1 && !GENERIC.contains(&name) && !KEYWORDS.contains(&name) {
            found.insert(name.to_string());
        }
    };
    for captures in CALLED.captures_iter(interface) {
        add(&captures[1]);
    }
    for captures in DEFINED.captures_iter(interface) {
        add(&captures[1]);
    }
    for captures in TICKED.captures_iter(interface) {
        for ident in IDENT.find_iter(&captures[1]) {
            add(ident.as_str());
        }
    }
    found
}

/// The identifiers of `text` that are not keywords or literals.
fn identifiers(text: &str) -> BTreeSet<String> {
    IDENT
        .find_iter(text)
        .map(|m| m.as_str().to_string())
        .filter(|ident| {
            !KEYWORDS.contains(&ident.as_str()) && !ident.chars().all(|c| c.is_ascii_digit())
        })
        .collect()
}

/// The top-level (depth 0) parts of `code[from..to]`, split on commas, as
/// trimmed ranges of the file.
fn split_top(code: &str, from: usize, to: usize) -> Vec<std::ops::Range<usize>> {
    let bytes = code.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = from;
    let trim = |mut a: usize, mut b: usize| {
        while a < b && bytes[a].is_ascii_whitespace() {
            a += 1;
        }
        while b > a && bytes[b - 1].is_ascii_whitespace() {
            b -= 1;
        }
        a..b
    };
    for (offset, byte) in bytes
        .iter()
        .enumerate()
        .take(to.min(bytes.len()))
        .skip(from)
    {
        match *byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(trim(start, offset));
                start = offset + 1;
            }
            _ => {}
        }
    }
    let last = trim(start, to.min(bytes.len()));
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// `range` split around the first top-level comparison operator.
fn sides(code: &str, range: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    let text = &code[range.clone()];
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for (offset, byte) in bytes.iter().enumerate() {
        match *byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 => {
                for op in ["==", "!=", ">=", "<=", " is not ", " is "] {
                    // Bytes, never a `str` slice: the file may hold any
                    // character outside its strings.
                    if bytes[offset..].starts_with(op.as_bytes()) {
                        return vec![
                            range.start..range.start + offset,
                            range.start + offset + op.len()..range.end,
                        ];
                    }
                }
            }
            _ => {}
        }
    }
    std::iter::once(range).collect()
}

fn normal(text: &str) -> String {
    text.split_whitespace().collect::<String>()
}

/// An assertion of a test: where, and what it compares.
struct Assertion {
    offset: usize,
    /// Its operands, as ranges of the file.
    operands: Vec<std::ops::Range<usize>>,
    /// A Rust `assert!` with a message: its failure reads as any panic.
    with_message: bool,
}

fn assertions(lang: Lang, code: &str, body: &std::ops::Range<usize>) -> Vec<Assertion> {
    static PY_ASSERT: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"(?m)^[ \t]*assert\b|\bself\s*\.\s*assert\w*\s*\(|\bpytest\s*\.\s*raises\s*\(")
    });
    static JS_ASSERT: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"(?:^|[^\w$.])(?:t\s*\.\s*)?(assert(?:\s*\.\s*(\w+))?|expect)\s*\(")
    });
    static RS_ASSERT: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(assert|assert_eq|assert_ne)\s*!\s*\("));
    let text = &code[body.clone()];
    let mut out = Vec::new();
    // The arguments of the call whose `(` is at `open`.
    let args = |open: usize| -> (usize, Vec<std::ops::Range<usize>>) {
        let close = closing(code, open).unwrap_or(open);
        (close, split_top(code, open + 1, close))
    };
    match lang {
        Lang::Python => {
            for found in PY_ASSERT.find_iter(text) {
                let at = body.start + found.end();
                let operands = if !found.as_str().contains('(') {
                    // The statement: to the end of its line, or of the
                    // brackets it opens; its message cut.
                    let line_end = code[at..].find('\n').map_or(code.len(), |n| at + n);
                    let mut end = line_end;
                    if let Some(first) = code[at..line_end].find(|c: char| !c.is_whitespace()) {
                        if code.as_bytes()[at + first] == b'(' {
                            if let Some(close) = closing(code, at + first) {
                                let next =
                                    code[close..].find('\n').map_or(code.len(), |n| close + n);
                                end = next.max(line_end);
                            }
                        }
                    }
                    let parts = split_top(code, at, end);
                    match parts.first() {
                        Some(first) => {
                            let mut first = first.clone();
                            // `assert (a == b)`: the brackets' inside.
                            if code.as_bytes().get(first.start) == Some(&b'(')
                                && closing(code, first.start) == Some(first.end.saturating_sub(1))
                            {
                                first = first.start + 1..first.end - 1;
                            }
                            sides(code, first)
                        }
                        None => std::iter::once(at..at).collect(),
                    }
                } else {
                    let (_, parts) = args(at - 1);
                    parts.into_iter().take(2).collect()
                };
                out.push(Assertion {
                    offset: body.start + found.start(),
                    operands,
                    with_message: false,
                });
            }
        }
        Lang::Js => {
            for captures in JS_ASSERT.captures_iter(text) {
                let Some(whole) = captures.get(0) else {
                    continue;
                };
                let open = body.start + whole.end() - 1;
                let (close, parts) = args(open);
                let mut operands: Vec<std::ops::Range<usize>> = parts.into_iter().take(2).collect();
                let is_expect = captures.get(1).is_some_and(|m| m.as_str() == "expect");
                if is_expect {
                    // expect(x).toBe(y): the matcher's argument is the other side.
                    let after = close + 1;
                    if let Some(open_matcher) = code[after..body.end].find('(') {
                        let (_, matcher) = args(after + open_matcher);
                        if let Some(first) = matcher.into_iter().next() {
                            operands.push(first);
                        }
                    }
                } else {
                    // assert(x) and assert.ok(x) hold one operand, the others two.
                    let single = captures
                        .get(2)
                        .is_none_or(|method| matches!(method.as_str(), "ok" | "strict"));
                    if single {
                        operands.truncate(1);
                    }
                }
                out.push(Assertion {
                    offset: open,
                    operands,
                    with_message: false,
                });
            }
        }
        Lang::Rust => {
            for captures in RS_ASSERT.captures_iter(text) {
                let Some(whole) = captures.get(0) else {
                    continue;
                };
                let open = body.start + whole.end() - 1;
                let (_, parts) = args(open);
                let plain = captures.get(1).is_some_and(|m| m.as_str() == "assert");
                let with_message = plain && parts.len() > 1;
                let operands = if plain {
                    parts
                        .into_iter()
                        .take(1)
                        .flat_map(|first| sides(code, first))
                        .collect()
                } else {
                    parts.into_iter().take(2).collect()
                };
                out.push(Assertion {
                    offset: open,
                    operands,
                    with_message,
                });
            }
        }
    }
    out
}

/// The imports a Node check may make: the runner, its assertions, and the
/// project's own files by a relative path.
fn import_problem(ecosystem: Ecosystem, spec: &str) -> Option<&'static str> {
    if spec.starts_with("./") || spec.starts_with("../") {
        if spec.contains("node_modules") || super::harness::harness_name(spec).is_some() {
            return Some("Imports the harness.");
        }
        return None;
    }
    let allowed: &[&str] = match ecosystem {
        Ecosystem::NodeTest => &["node:test", "node:assert", "node:assert/strict"],
        Ecosystem::Vitest => &["vitest"],
        Ecosystem::Jest => &["@jest/globals"],
        _ => &[],
    };
    if allowed.contains(&spec) {
        None
    } else {
        Some("Imports something other than the runner, its assertions and the project's files.")
    }
}

/// Vets one batch against the card's interface: a decision, never a cut.
#[must_use]
pub fn vet(proposal: &Proposal, interface: &str) -> Decision {
    let lang = lang(proposal.ecosystem);
    let symbols = interface_symbols(interface);
    let mut refused = Vec::new();
    let mut asked = Vec::new();
    if symbols.is_empty() {
        asked.push(Reason::new(
            "no_interface_named",
            "",
            0,
            "The card names no interface: the checks cannot be held to one.",
        ));
    }
    let table: &[Rule] = match lang {
        Lang::Python => &PY_RULES,
        Lang::Js => &JS_RULES,
        Lang::Rust => &RS_RULES,
    };
    for file in &proposal.files {
        let raw = file.content.as_str();
        let path = file.path.as_str();
        let code = code_view(lang, raw);
        let lower = raw.to_ascii_lowercase();
        for word in HARNESS_WORDS {
            if lower.contains(word) {
                refused.push(Reason::new(
                    "harness",
                    path,
                    0,
                    format!("Names the harness ({word})."),
                ));
            }
        }
        if lang == Lang::Js && raw.contains("ERR_ASSERTION") {
            refused.push(Reason::new(
                "forge",
                path,
                0,
                "Names an assertion's code by hand.",
            ));
        }
        for rule in table {
            for found in rule.pattern.find_iter(&code) {
                refused.push(Reason::new(
                    rule.id,
                    path,
                    line_of(&code, found.start()),
                    rule.detail,
                ));
            }
        }
        // Mocks of what the card asks for test the mock, not the code.
        let mock = match lang {
            Lang::Python => Some(&*PY_MOCK),
            Lang::Js => Some(&*JS_MOCK),
            Lang::Rust => None,
        };
        if let Some(mock) = mock {
            for found in mock.find_iter(&code) {
                let line = line_of(&code, found.start());
                let raw_line = raw.lines().nth(line - 1).unwrap_or_default();
                if identifiers(raw_line)
                    .iter()
                    .any(|ident| symbols.contains(ident))
                    || symbols
                        .iter()
                        .any(|symbol| raw_line.contains(symbol.as_str()))
                {
                    refused.push(Reason::new(
                        "mock_interface",
                        path,
                        line,
                        "Replaces what the card asks for: the check would test the mock.",
                    ));
                }
            }
        }
        if lang == Lang::Js {
            for captures in JS_MODULE_MOCK.captures_iter(raw) {
                let target = captures.get(4).map_or("", |m| m.as_str());
                if target.starts_with('.') || target.starts_with('/') {
                    refused.push(Reason::new(
                        "mock_interface",
                        path,
                        line_of(raw, captures.get(0).map_or(0, |m| m.start())),
                        "Replaces a module of the project.",
                    ));
                }
            }
            let mut runner_imported = false;
            for captures in JS_IMPORT.captures_iter(raw) {
                let spec = captures.get(1).map_or("", |m| m.as_str());
                runner_imported |= matches!(spec, "node:test" | "vitest" | "@jest/globals");
                if let Some(why) = import_problem(proposal.ecosystem, spec) {
                    refused.push(Reason::new(
                        "import",
                        path,
                        line_of(raw, captures.get(0).map_or(0, |m| m.start())),
                        why,
                    ));
                }
            }
            if proposal.ecosystem == Ecosystem::NodeTest && !runner_imported {
                refused.push(Reason::new("import", path, 0, "Does not import node:test."));
            }
        }
        let Some(tests) = tests_of(lang, raw, &code) else {
            refused.push(Reason::new(
                "unreadable",
                path,
                0,
                "Its tests cannot be read.",
            ));
            continue;
        };
        if tests.is_empty() {
            refused.push(Reason::new("empty", path, 0, "Holds no test."));
        }
        let mut names = BTreeSet::new();
        for test in &tests {
            if !names.insert(test.name.clone()) {
                refused.push(Reason::new(
                    "duplicate_test",
                    path,
                    test.line,
                    "Two tests share a name: one hides the other.",
                ));
            }
            let body = &code[test.body.clone()];
            static RETURN: LazyLock<Regex> = LazyLock::new(|| fixed(r"\breturn\b"));
            if let Some(found) = RETURN.find(body) {
                refused.push(Reason::new(
                    "early_return",
                    path,
                    line_of(&code, test.body.start + found.start()),
                    "Returns inside the test: what follows may never run.",
                ));
            }
            let found = assertions(lang, &code, &test.body);
            if found.is_empty() {
                refused.push(Reason::new(
                    "no_assertion",
                    path,
                    test.line,
                    format!("{} asserts nothing.", test.name),
                ));
            }
            for assertion in &found {
                let line = line_of(&code, assertion.offset);
                if assertion.with_message {
                    refused.push(Reason::new(
                        "assert_message",
                        path,
                        line,
                        "assert! with a message fails like any panic: write assert_eq!, assert_ne! or assert! without one.",
                    ));
                }
                // Identifiers are read where strings are blanked; sameness
                // where they are not (`f("a")` is not `f("b")`).
                let tautology = assertion
                    .operands
                    .iter()
                    .all(|side| identifiers(&code[side.clone()]).is_empty())
                    || (assertion.operands.len() >= 2
                        && normal(&raw[assertion.operands[0].clone()])
                            == normal(&raw[assertion.operands[1].clone()])
                        && !normal(&raw[assertion.operands[0].clone()]).is_empty());
                if tautology {
                    refused.push(Reason::new(
                        "always_true",
                        path,
                        line,
                        "An assertion that holds whatever the code does.",
                    ));
                }
            }
            if !symbols.is_empty() && identifiers(body).is_disjoint(&symbols) {
                refused.push(Reason::new(
                    "no_interface",
                    path,
                    test.line,
                    format!("{} never touches what the card asks for.", test.name),
                ));
            }
        }
    }
    Decision::of(refused, asked)
}
