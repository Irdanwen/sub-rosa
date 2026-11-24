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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lang {
    Python,
    Js,
    Rust,
}

pub(crate) fn lang(ecosystem: Ecosystem) -> Lang {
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
pub(crate) fn code_view(lang: Lang, text: &str) -> String {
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
pub(crate) fn closing(code: &str, open: usize) -> Option<usize> {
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
                let mut open = whole.end() - 1;
                let mut close = closing(code, open)?;
                // `test.each(table)(name, fn)`: the test is the second call.
                if whole.as_str().contains("each") {
                    let rest = &code[close + 1..];
                    let skipped = rest.len() - rest.trim_start().len();
                    if rest.trim_start().starts_with('(') {
                        open = close + 1 + skipped;
                        close = closing(code, open)?;
                    }
                }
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

/// The names of a test's `body` that hold what the project produced: bound
/// to what it raised (`except ... as e`, `catch (e)`, `pytest.raises(...)
/// as e`), to what it printed (`capsys`, `capfd`, `caplog`), or assigned
/// from an expression of the interface or of such a name, to a fixed point
/// (pass 3).
fn from_the_project(lang: Lang, body: &str, symbols: &BTreeSet<String>) -> BTreeSet<String> {
    static PY_BOUND: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bas\s+([A-Za-z_]\w*)\s*:"));
    static JS_BOUND: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\bcatch\s*\(\s*([A-Za-z_$][\w$]*)"));
    static PY_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"(?m)^[ \t]*(?:for[ \t]+)?([A-Za-z_][\w, \t]*?)[ \t]*(?:=[^=]|[ \t]in[ \t])(.*)$")
    });
    static JS_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r"(?:\b(?:let|const|var)\s+)?([A-Za-z_$][\w$]*|\[[^\]]*\]|\{[^}]*\})\s*(?:=[^=>]|\s+of\s+)([^;\n]*)",
        )
    });
    static RS_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"\blet\s+(?:mut\s+)?([A-Za-z_]\w*|\([^)]*\))(?:\s*:[^=;]*)?\s*=\s*([^;]*)")
    });
    let mut out: BTreeSet<String> = ["capsys", "capfd", "caplog", "capsysbinary", "capfdbinary"]
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let bound: &Regex = match lang {
        Lang::Python => &PY_BOUND,
        _ => &JS_BOUND,
    };
    if lang != Lang::Rust {
        for found in bound.captures_iter(body) {
            out.insert(found[1].to_string());
        }
    }
    let assign: &Regex = match lang {
        Lang::Python => &PY_ASSIGN,
        Lang::Js => &JS_ASSIGN,
        Lang::Rust => &RS_ASSIGN,
    };
    let pairs: Vec<(BTreeSet<String>, BTreeSet<String>)> = assign
        .captures_iter(body)
        .map(|found| (identifiers(&found[1]), identifiers(&found[2])))
        .collect();
    for _ in 0..6 {
        let before = out.len();
        for (targets, source) in &pairs {
            if !source.is_disjoint(symbols) || !source.is_disjoint(&out) {
                out.extend(targets.iter().cloned());
            }
        }
        if out.len() == before {
            break;
        }
    }
    out
}

/// The bodies of the functions of the file (not tests) the code at `body`
/// calls, and those they call, three levels at most, each once: where a
/// table's helper keeps its assertions (pass 3, N6).
fn reached_helpers(
    lang: Lang,
    code: &str,
    body: &std::ops::Range<usize>,
) -> Vec<std::ops::Range<usize>> {
    static PY_FN: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^[ \t]*def[ \t]+([A-Za-z_]\w*)[ \t]*\("));
    static JS_FN: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r"\bfunction\s+([A-Za-z_$][\w$]*)\s*\(|\b(?:const|let)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?\(",
        )
    });
    static RS_FN: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\bfn\s+([A-Za-z_]\w*)\s*(?:<[^>]*>)?\s*\("));
    let mut helpers: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    match lang {
        Lang::Python => {
            for found in PY_FN.captures_iter(code) {
                let name = found[1].to_string();
                if name.starts_with("test") {
                    continue;
                }
                let whole = found.get(0).map_or(0..0, |m| m.range());
                let indent = code[whole.start..]
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
                let after = code[whole.end..]
                    .find('\n')
                    .map_or(code.len(), |n| whole.end + n);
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
                helpers.push((name, after..end));
            }
        }
        Lang::Js | Lang::Rust => {
            let pattern: &Regex = if lang == Lang::Js { &JS_FN } else { &RS_FN };
            for found in pattern.captures_iter(code) {
                let Some(name) = found.get(1).or_else(|| found.get(2)) else {
                    continue;
                };
                let Some(whole) = found.get(0) else {
                    continue;
                };
                let open = whole.end() - 1;
                let Some(close) = closing(code, open) else {
                    continue;
                };
                let Some(brace) = code[close..].find('{').map(|n| close + n) else {
                    continue;
                };
                let Some(end) = closing(code, brace) else {
                    continue;
                };
                // A test function of Rust is a test, never a helper.
                let before = &code[..whole.start()];
                if lang == Lang::Rust
                    && before.trim_end().ends_with(']')
                    && before
                        .trim_end()
                        .rsplit('#')
                        .next()
                        .is_some_and(|attr| attr.contains("test"))
                {
                    continue;
                }
                helpers.push((name.as_str().to_string(), brace + 1..end));
            }
        }
    }
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut frontier = vec![body.clone()];
    for _ in 0..3 {
        let mut next = Vec::new();
        for range in &frontier {
            let text = &code[range.clone()];
            for (name, helper) in &helpers {
                let called = fixed(&format!(r"(?:^|[^\w$.]){}\s*\(", regex::escape(name)));
                if called.is_match(text) && !out.contains(helper) && helper != body {
                    out.push(helper.clone());
                    next.push(helper.clone());
                }
            }
        }
        frontier = next;
    }
    out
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
            r"\bsys\s*\.\s*exit\b|\bos\s*\.\s*(_exit|kill|killpg|abort)\b|(^|[^.\w])(exit|quit)\s*\(|\bsignal\b|\batexit\b",
            "Leaves or signals the runner.",
        ),
        (
            "swallow",
            r"\bexcept\s*:|\bexcept\s*\(?[^:\n]*\b(Exception|BaseException|AssertionError)\b|\bsuppress\s*\(|\bfinally\s*:",
            "Catches what an assertion raises.",
        ),
        (
            "forge",
            r"\bAssertionError\b|\braise\b",
            "Raises or names an assertion by hand.",
        ),
        (
            "dynamic",
            r"(^|[^.\w])(exec|eval|compile|__import__|globals|locals|vars|getattr|setattr|delattr)\s*\(|\b(importlib|builtins|__builtins__|inspect|ctypes|subprocess|shutil|threading|multiprocessing|_pytest|__file__|__loader__|__spec__|fcntl|gc|resource|__dict__|__code__|__defaults__|__closure__|__globals__|__wrapped__|__qualname__|__doc__)\b",
            "Builds or reaches code at run time.",
        ),
        (
            "dynamic",
            r"\bsys\s*\.\s*(modules|settrace|setprofile|path|meta_path|excepthook|argv|stdout|stderr|__stdout__|__stderr__)\b|\bos\s*\.\s*(system|popen|exec\w*|spawn\w*|environ|putenv|chdir|remove|unlink|rename|replace|fork|listdir|scandir|walk|write|fdopen|dup|dup2|pipe|open|close|getenv|set_inheritable|set_blocking|lseek|sendfile)\b",
            "Reaches the interpreter or the disk.",
        ),
        (
            "harness",
            r"\bpytest_plugins\b|\bdef\s+pytest_\w+",
            "Plugs into the runner.",
        ),
        (
            "async",
            r"\basync\s+def\s+test|\bawait\b",
            "Never awaited by pytest without a plugin.",
        ),
        (
            "dead",
            r"\bif\s+(False|0|None)\s*:|\bwhile\s+(False|0)\s*:|\bor\s+(True|1)\b|\band\s+(False|0|None)\b",
            "An assertion that can never be reached or fail.",
        ),
        (
            "forge",
            r"\b(mock|json|os|sys|random|builtins|__builtins__|io|re|time|fcntl|resource|sysconfig|pathlib|shutil|subprocess|importlib|atexit|signal|socket|struct|codecs|pickle|types|functools|itertools|operator|traceback|warnings|logging|inspect|gc|threading|contextlib|unittest|pytest|_pytest|pluggy)\s*(\.\s*\w+)+\s*(=|\+=|\|=)[^=]|(^|[^.\w])(setattr|delattr)\s*\(\s*(json|os|sys|random|builtins|__builtins__|io|re|time|fcntl|resource|sysconfig|pathlib|shutil|subprocess|importlib|atexit|signal|socket|struct|codecs|pickle|types|functools|itertools|operator|traceback|warnings|logging|inspect|gc|threading|contextlib|unittest|pytest|_pytest|pluggy)\b",
            "Rewrites the runner, its assertions, or a module of the standard library.",
        ),
        (
            "dynamic",
            r"(?m)^\s*(import\s+__main__|from\s+__main__\s+import)\b|\b__main__\s*\.|\b(f_back|f_globals|f_locals|cell_contents|gi_frame|tb_frame)\b",
            "Reaches the runner's boot module or its frames.",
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
            r"\.\s*(skip|todo|only|skipIf|runIf|fails|failing|concurrent)\b",
            "Skips, singles out, or inverts tests.",
        ),
        (
            // Pass 3 (N6): `test.each`, `it.each`, `describe.each` over a
            // table written in the file (an array or a template) is a test;
            // over anything else, its cases are not known.
            "skip",
            r"\.\s*each\s*\(\s*[^\[\s`]",
            "Runs a test over a table that is not written in the check.",
        ),
        (
            "skip",
            r"\b(xit|xtest|xdescribe|fit|fdescribe|ftest)\s*\(|\b(skip|todo|only)\s*:|\bt\s*\.\s*(skip|todo|plan|runOnly)\s*\(",
            "Skips or singles out tests.",
        ),
        (
            "swallow",
            r"\.\s*(then|catch|finally)\s*\(|\b(setTimeout|setImmediate|setInterval|queueMicrotask)\b",
            "Catches an assertion, or asserts after the test ended.",
        ),
        (
            "forge",
            r"\bAssertionError\b|\bthrow\b",
            "Throws or names an assertion by hand.",
        ),
        (
            "dynamic",
            r"\beval\s*\(|\bnew\s+Function\b|\bFunction\s*\(|\bimport\s*\(|\b(globalThis|global|Reflect|Proxy|__proto__|prototype|defineProperty|setPrototypeOf|require\s*\.\s*cache|__dirname|__filename)\b|\bimport\s*\.\s*meta\b|\bObject\s*\.\s*assign\s*\(",
            "Builds or reaches code at run time.",
        ),
        (
            "dead",
            r"\bif\s*\(\s*(false|0|null|undefined)\s*\)|\|\|\s*(true|1)\b|\bwhile\s*\(\s*false|&&\s*(false|0|null|undefined)\b|\bassert\s*\.\s*fail\s*\(",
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
            r"\bprocess\s*::\s*(exit|abort)\b|\bstd\s*::\s*process\b|\bstd\s*::\s*\{[^}]*\bprocess\b|\blibc\b",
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
            r"\bunsafe\b|\binclude(_str|_bytes)?\s*!|\bmacro_rules\s*!|\bstd\s*::\s*(env|fs|process|thread|io)\b|\bCommand\b|\bextern\s+crate\b|#\s*\[\s*(path|no_mangle|link)\b|\b(print|println|eprint|eprintln)\s*!",
            "Reaches the disk, the environment or other code.",
        ),
        (
            "dead",
            r"\bif\s+false\b|\|\|\s*true\b|\bwhile\s+false\b|\bdebug_assert|&&\s*false\b",
            "An assertion that can never be reached, fail, or survive a release build.",
        ),
    ])
});

/// Names whose mention in a check refuses it, read as written: the harness
/// and the runners' ways in.
/// Read on the code (comments removed, strings blanked): a domain's own
/// words in a string (`"package.json"`, `'[project]'`) never refuse; what a
/// check could do with such a string (open it, set it in the environment)
/// is refused by the rules that read the disk and the environment.
const HARNESS_WORDS: &[&str] = &[
    "conftest",
    "pytest_plugins",
    "sitecustomize",
    "usercustomize",
    "pytest_addopts",
    "node_options",
    "rustflags",
    "pythonpath",
    "cargo_home",
    "cargo_target_dir",
    "rustc_wrapper",
];

/// Packages a Node check never imports, even from the project's lent
/// `node_modules`: they replace modules or the clock under the test. A
/// closed list.
const MOCKING_PACKAGES: &[&str] = &[
    "sinon",
    "proxyquire",
    "testdouble",
    "rewire",
    "esmock",
    "quibble",
    "mock-require",
    "mock-fs",
    "nock",
    "jest-mock",
    "@sinonjs/fake-timers",
    "vitest-mock-extended",
    "memfs",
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

/// `range` split around the first top-level comparison operator, with it.
fn sides(code: &str, range: std::ops::Range<usize>) -> (Vec<std::ops::Range<usize>>, &'static str) {
    let text = &code[range.clone()];
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for (offset, byte) in bytes.iter().enumerate() {
        match *byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 => {
                for op in ["===", "!==", "==", "!=", ">=", "<=", " is not ", " is "] {
                    // Bytes, never a `str` slice: the file may hold any
                    // character outside its strings.
                    if bytes[offset..].starts_with(op.as_bytes()) {
                        return (
                            vec![
                                range.start..range.start + offset,
                                range.start + offset + op.len()..range.end,
                            ],
                            op,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    (std::iter::once(range).collect(), "")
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
    /// An equality (`==`, `assert_eq!`, `equal`, `deepEqual`, `toBe`...):
    /// what can tie a result to a fixed expected value.
    equality: bool,
}

static PY_ESCAPE: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bor\b"));
static JS_ESCAPE: LazyLock<Regex> = LazyLock::new(|| fixed(r"\|\|"));
/// `name = <expression>`, one line, read on the code view.
static PY_BINDING: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?m)^[ \t]*([A-Za-z_]\w*)\s*(?::[^=\n]*)?=([^=\n][^\n]*)$"));
/// What a fixture returns or yields, read on the code view.
static PY_GIVES: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?m)^[ \t]*(return|yield)\s+([^\n]+)$"));

/// How a Python name is bound, once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Bind {
    /// `name = <expression>`: the expression, as written.
    Value(String),
    /// A fixture `def name`: what it returns or yields, as written.
    Fixture(Vec<String>),
    /// Any other binding: a parameter of a helper, a `for`, a `with ... as`,
    /// a walrus, an augmented or an unpacked assignment, an import, a
    /// `global` or `nonlocal`, a `def` or `class` that is no fixture.
    Other,
}

/// Every binding of every name of a Python check, read on its code view
/// (strings and comments blanked), the expressions taken as written. A
/// parameter of a test or of a fixture, without a default, is pytest's
/// injection of the fixture of that name, not a binding.
pub(crate) fn py_bindings(code: &str, raw: &str) -> std::collections::BTreeMap<String, Vec<Bind>> {
    static AUGMENTED: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b([A-Za-z_]\w*)\s*(?:\*\*|//|>>|<<|[-+*/%&^|@])=(?:[^=]|$)"));
    static FOR: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bfor\s+([^\n]+?)\s+in\b"));
    static AS: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bas\s+([A-Za-z_]\w*)"));
    static WALRUS: LazyLock<Regex> = LazyLock::new(|| fixed(r"\b([A-Za-z_]\w*)\s*:="));
    static UNPACK: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^[ \t]*([\w \t,()\[\]*]*,[\w \t,()\[\]*]*)=(?:[^=]|$)"));
    static DEF: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"(?m)^([ \t]*)(?:async\s+)?(def|class)\s+([A-Za-z_]\w*)\s*(\([^)]*\))?")
    });
    static LAMBDA: LazyLock<Regex> = LazyLock::new(|| fixed(r"\blambda\b([^:]*):"));
    static SCOPE: LazyLock<Regex> = LazyLock::new(|| fixed(r"\b(?:global|nonlocal)\s+([\w \t,]+)"));
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^[ \t]*(?:from\s+[\w.]+\s+)?import\s+([^\n]+)$"));
    let mut out: std::collections::BTreeMap<String, Vec<Bind>> = std::collections::BTreeMap::new();
    let other = |name: &str, out: &mut std::collections::BTreeMap<String, Vec<Bind>>| {
        out.entry(name.to_string()).or_default().push(Bind::Other);
    };
    for captures in PY_BINDING.captures_iter(code) {
        let (Some(name), Some(value)) = (captures.get(1), captures.get(2)) else {
            continue;
        };
        out.entry(name.as_str().to_string())
            .or_default()
            .push(Bind::Value(raw[value.range()].trim().to_string()));
    }
    for captures in AUGMENTED.captures_iter(code) {
        other(&captures[1], &mut out);
    }
    for captures in FOR.captures_iter(code).chain(SCOPE.captures_iter(code)) {
        for name in IDENT.find_iter(&captures[1]) {
            other(name.as_str(), &mut out);
        }
    }
    for captures in AS.captures_iter(code).chain(WALRUS.captures_iter(code)) {
        other(&captures[1], &mut out);
    }
    for captures in UNPACK.captures_iter(code) {
        for name in IDENT.find_iter(&captures[1]) {
            other(name.as_str(), &mut out);
        }
    }
    for captures in IMPORT.captures_iter(code) {
        for part in captures[1]
            .trim_matches(|c| c == '(' || c == ')')
            .split(',')
        {
            if let Some(name) = part.split_whitespace().last() {
                other(name, &mut out);
            }
        }
    }
    for captures in LAMBDA.captures_iter(code) {
        for name in IDENT.find_iter(&captures[1]) {
            other(name.as_str(), &mut out);
        }
    }
    let fixtures: BTreeSet<usize> = PY_FIXTURE
        .captures_iter(code)
        .filter_map(|captures| captures.get(1).map(|m| m.start()))
        .collect();
    for captures in DEF.captures_iter(code) {
        let (Some(whole), Some(what), Some(name)) =
            (captures.get(0), captures.get(2), captures.get(3))
        else {
            continue;
        };
        let indent = captures.get(1).map_or(0, |m| m.as_str().len());
        let fixture = what.as_str() == "def" && fixtures.contains(&name.start());
        let test = what.as_str() == "def" && name.as_str().starts_with("test");
        if fixture {
            // What it gives: its returns and yields, to the end of its body.
            let after = whole.end();
            let mut end = code.len();
            let mut offset = code[after..]
                .find('\n')
                .map_or(code.len(), |n| after + n + 1);
            while offset < code.len() {
                let line_end = code[offset..].find('\n').map_or(code.len(), |n| offset + n);
                let line = &code[offset..line_end];
                if !line.trim().is_empty() && line.len() - line.trim_start().len() <= indent {
                    end = offset;
                    break;
                }
                offset = line_end + 1;
            }
            let given = PY_GIVES
                .captures_iter(&code[after..end])
                .filter_map(|captures| captures.get(2))
                .map(|value| {
                    raw[after + value.start()..after + value.end()]
                        .trim()
                        .to_string()
                })
                .collect();
            out.entry(name.as_str().to_string())
                .or_default()
                .push(Bind::Fixture(given));
        } else {
            other(name.as_str(), &mut out);
        }
        if let Some(params) = captures.get(4) {
            let inner = &params.as_str()[1..params.as_str().len() - 1];
            for param in inner.split(',') {
                let param = param.trim().trim_start_matches('*');
                let Some(param_name) = IDENT.find(param).map(|m| m.as_str()) else {
                    continue;
                };
                // A fixture injected by pytest into a test or a fixture.
                let injected = (test || fixture) && !param.contains('=') && param_name != "self";
                if !injected {
                    other(param_name, &mut out);
                }
            }
        }
    }
    out
}

/// The names of a check that hold a path under the test's temporary folder,
/// every one of their bindings considered: `tmp_path` and `tmpdir` unless
/// bound again, a name whose EVERY binding is a form of `under_temporary`,
/// a fixture whose every return or yield is one. A name with any other
/// binding (`p = p.parent` after `p = tmp_path / "a"`, a `for`, a helper's
/// parameter) is out.
pub(crate) fn py_temporary(
    bindings: &std::collections::BTreeMap<String, Vec<Bind>>,
) -> BTreeSet<String> {
    let mut temporary: BTreeSet<String> = ["tmp_path", "tmpdir"]
        .iter()
        .filter(|name| !bindings.contains_key(**name))
        .map(|name| (*name).to_string())
        .collect();
    loop {
        let before = temporary.len();
        for (name, binds) in bindings {
            if temporary.contains(name) || binds.is_empty() {
                continue;
            }
            let all = binds.iter().all(|bind| match bind {
                Bind::Value(value) => under_temporary(value, &temporary),
                Bind::Fixture(given) => {
                    !given.is_empty()
                        && given.iter().all(|value| under_temporary(value, &temporary))
                }
                Bind::Other => false,
            });
            if all {
                temporary.insert(name.clone());
            }
        }
        if temporary.len() == before {
            break;
        }
    }
    temporary
}

/// Whether `expression` (as written) is a path under the test's temporary
/// folder, in one of the forms of a closed list, and only those:
///
/// - a name of `temporary` (`tmp_path`, `tmpdir`, a name bound to one of
///   these forms, a fixture giving one);
/// - such a name followed by `/ "literal"` any number of times;
/// - such a name's `.joinpath("literal", ...)`;
/// - any of these inside `str(...)` or `os.fspath(...)`, or in brackets.
///
/// A literal is plain: no `..` part, no leading `/` or `~`, no backslash.
/// Everything else (`.parent`, `.parents[n]`, `.resolve()`, `.absolute()`,
/// `os.path.dirname(...)`, `Path(str(tmp_path)) / ".."`) is not under it.
pub(crate) fn under_temporary(expression: &str, temporary: &BTreeSet<String>) -> bool {
    static NAME_SLASHES: LazyLock<Regex> =
        LazyLock::new(|| fixed(r#"^([A-Za-z_]\w*)((?:\s*/\s*(?:"[^"\\\n]*"|'[^'\\\n]*'))*)$"#));
    static JOINPATH: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r#"^([A-Za-z_]\w*)\s*\.\s*joinpath\s*\(\s*((?:"[^"\\\n]*"|'[^'\\\n]*')(?:\s*,\s*(?:"[^"\\\n]*"|'[^'\\\n]*'))*)\s*,?\s*\)$"#,
        )
    });
    static LITERAL: LazyLock<Regex> = LazyLock::new(|| fixed(r#""([^"]*)"|'([^']*)'"#));
    let mut text = expression.trim();
    // Wrappers that change nothing of where the path points.
    loop {
        let before = text;
        for wrapper in ["str(", "os.fspath("] {
            if let Some(inner) = text
                .strip_prefix(wrapper)
                .and_then(|rest| rest.strip_suffix(')'))
            {
                text = inner.trim();
            }
        }
        if let Some(inner) = text
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            text = inner.trim();
        }
        if text == before {
            break;
        }
    }
    let plain = |literals: &str| {
        LITERAL.captures_iter(literals).all(|captures| {
            let value = captures
                .get(1)
                .or(captures.get(2))
                .map_or("", |m| m.as_str());
            !value.starts_with('/')
                && !value.starts_with('~')
                && !value.contains('\\')
                && !value.split('/').any(|part| part == "..")
        })
    };
    if let Some(captures) = NAME_SLASHES.captures(text) {
        return temporary.contains(&captures[1]) && plain(&captures[2]);
    }
    if let Some(captures) = JOINPATH.captures(text) {
        return temporary.contains(&captures[1]) && plain(&captures[2]);
    }
    false
}

/// The expression a method call at `dot` is made on, as written: back
/// from the dot over names, dots and whole brackets.
fn receiver(raw: &str, code: &str, dot: usize) -> String {
    let bytes = code.as_bytes();
    let mut start = dot;
    while start > 0 {
        let byte = bytes[start - 1];
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' {
            start -= 1;
        } else if byte == b')' || byte == b']' {
            let (open, close) = if byte == b')' {
                (b'(', b')')
            } else {
                (b'[', b']')
            };
            let mut depth = 0usize;
            let mut at = start;
            while at > 0 {
                at -= 1;
                if bytes[at] == close {
                    depth += 1;
                } else if bytes[at] == open {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            start = at;
        } else {
            break;
        }
    }
    raw[start..dot].trim().to_string()
}

/// A fixture: `@pytest.fixture` (or `@fixture`) then its `def`.
static PY_FIXTURE: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r"(?m)^@\s*(?:pytest\s*\.\s*)?fixture\b[^\n]*\n(?:@[^\n]*\n)*def\s+(\w+)\s*\(")
});
static PY_OPEN: LazyLock<Regex> = LazyLock::new(|| fixed(r"(?:^|[^.\w])open\s*\("));
static PY_PATH_CALL: LazyLock<Regex> = LazyLock::new(|| {
    fixed(
        r"\.\s*(?:read_text|read_bytes|write_text|write_bytes|open|unlink|rmdir|mkdir|touch|iterdir|glob|rename|replace)\s*\(",
    )
});

static JS_ASSERT: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?:^|[^\w$.])(?:t\s*\.\s*)?(assert(?:\s*\.\s*(\w+))?|expect)\s*\("));

fn assertions(lang: Lang, code: &str, body: &std::ops::Range<usize>) -> Vec<Assertion> {
    static PY_ASSERT: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"(?m)^[ \t]*assert\b|\bself\s*\.\s*(assert\w*)\s*\(|\bpytest\s*\.\s*raises\s*\(")
    });
    static RS_ASSERT: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(assert|assert_eq|assert_ne)\s*!\s*\("));
    const EQUAL_METHODS: &[&str] = &["equal", "strictEqual", "deepEqual", "deepStrictEqual"];
    const EQUAL_MATCHERS: &[&str] = &["toBe", "toEqual", "toStrictEqual"];
    let text = &code[body.clone()];
    let mut out = Vec::new();
    // The arguments of the call whose `(` is at `open`.
    let args = |open: usize| -> (usize, Vec<std::ops::Range<usize>>) {
        let close = closing(code, open).unwrap_or(open);
        (close, split_top(code, open + 1, close))
    };
    match lang {
        Lang::Python => {
            for captures in PY_ASSERT.captures_iter(text) {
                let Some(found) = captures.get(0) else {
                    continue;
                };
                let at = body.start + found.end();
                let (operands, equality) = if !found.as_str().contains('(') {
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
                            let (operands, op) = sides(code, first);
                            (operands, op == "==")
                        }
                        None => (std::iter::once(at..at).collect(), false),
                    }
                } else {
                    let (_, parts) = args(at - 1);
                    let method = captures.get(1).map_or("", |m| m.as_str());
                    (
                        parts.into_iter().take(2).collect(),
                        method.starts_with("assert")
                            && method.ends_with("Equal")
                            && !method.contains("Not"),
                    )
                };
                out.push(Assertion {
                    offset: body.start + found.start(),
                    operands,
                    with_message: false,
                    equality,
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
                let mut equality = false;
                if is_expect {
                    // expect(x).toBe(y): the matcher's argument is the other side.
                    let after = close + 1;
                    let matcher = code[after..body.end]
                        .trim_start()
                        .trim_start_matches('.')
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .next()
                        .unwrap_or_default()
                        .to_string();
                    equality = EQUAL_MATCHERS.contains(&matcher.as_str());
                    if let Some(open_matcher) = code[after..body.end].find('(') {
                        let (_, matcher) = args(after + open_matcher);
                        if let Some(first) = matcher.into_iter().next() {
                            operands.push(first);
                        }
                    }
                } else {
                    // assert(x) and assert.ok(x) hold one operand, the others two.
                    let method = captures.get(2).map_or("", |m| m.as_str());
                    let single = captures
                        .get(2)
                        .is_none_or(|method| matches!(method.as_str(), "ok" | "strict"));
                    if single {
                        operands.truncate(1);
                        if let Some(first) = operands.first().cloned() {
                            let (split, op) = sides(code, first);
                            if op == "===" || op == "==" {
                                operands = split;
                                equality = true;
                            }
                        }
                    } else {
                        equality = EQUAL_METHODS.contains(&method);
                    }
                }
                out.push(Assertion {
                    offset: open,
                    operands,
                    with_message: false,
                    equality,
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
                let which = captures.get(1).map_or("", |m| m.as_str());
                let plain = which == "assert";
                let with_message = plain && parts.len() > 1;
                let (operands, equality) = if plain {
                    match parts.into_iter().next() {
                        Some(first) => {
                            let (operands, op) = sides(code, first);
                            (operands, op == "==")
                        }
                        None => (Vec::new(), false),
                    }
                } else {
                    (parts.into_iter().take(2).collect(), which == "assert_eq")
                };
                out.push(Assertion {
                    offset: open,
                    operands,
                    with_message,
                    equality,
                });
            }
        }
    }
    out
}

/// The literals the assertions of `raw` compare with (an operand that holds
/// no identifier), as written: the probe's written answers.
#[must_use]
pub(crate) fn assertion_literals(lang: Lang, raw: &str) -> Vec<String> {
    let code = code_view(lang, raw);
    let Some(tests) = tests_of(lang, raw, &code) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for test in &tests {
        for assertion in assertions(lang, &code, &test.body) {
            for side in &assertion.operands {
                let written = raw[side.clone()].trim();
                if !written.is_empty()
                    && identifiers(&code[side.clone()]).is_empty()
                    && !written.contains('\n')
                    && !out.iter().any(|known: &String| known == written)
                {
                    out.push(written.to_string());
                }
            }
        }
    }
    out
}

/// Whether `pattern` matches in `code[range]` outside every bracket the
/// range opens (`a == b or c`, never `all(|c| a || b)`).
fn top_level_match(code: &str, range: &std::ops::Range<usize>, pattern: &Regex) -> bool {
    let text = &code[range.clone()];
    pattern.find_iter(text).any(|found| {
        let mut depth = 0i32;
        for byte in text[..found.start()].bytes() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                _ => {}
            }
        }
        depth == 0
    })
}

/// The file names of the harness a check writes in a string
/// (`"conftest.py"`, `'pytest.ini'`, `"build.rs"`): read as written, each
/// string whole.
fn harness_strings(lang: Lang, raw: &str) -> Vec<usize> {
    static DOUBLE: LazyLock<Regex> = LazyLock::new(|| fixed(r#""([^"\\\n]{1,200})""#));
    static SINGLE: LazyLock<Regex> = LazyLock::new(|| fixed(r"'([^'\\\n]{1,200})'"));
    let mut out = Vec::new();
    let patterns: Vec<&Regex> = if lang == Lang::Rust {
        vec![&DOUBLE]
    } else {
        vec![&DOUBLE, &SINGLE]
    };
    for pattern in patterns {
        for captures in pattern.captures_iter(raw) {
            let text = captures[1].trim();
            if !text.contains(' ') && super::harness::harness_name(text).is_some() {
                out.push(captures.get(0).map_or(0, |m| m.start()));
            }
        }
    }
    out
}

/// What else the gate reads: the packages of the project's `node_modules`
/// lent at step 0 (`deps`), which a Node check may import.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub node_packages: BTreeSet<String>,
}

/// The package a bare import specifier names (`name`, `@scope/name`).
fn package_of(spec: &str) -> &str {
    let mut parts = spec.splitn(3, '/');
    let first = parts.next().unwrap_or_default();
    if first.starts_with('@') {
        match parts.next() {
            Some(second) => &spec[..first.len() + 1 + second.len()],
            None => first,
        }
    } else {
        first
    }
}

/// The imports a Node check may make: the runner, its assertions, the
/// project's own files by a relative path, and a package of the project's
/// lent `node_modules` (never a mocking one).
fn import_problem(ecosystem: Ecosystem, spec: &str, context: &Context) -> Option<&'static str> {
    if spec.starts_with("./") || spec.starts_with("../") {
        if spec.contains("node_modules")
            || super::harness::harness_name(spec).is_some()
            || spec
                .rsplit('/')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("package.json"))
        {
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
        return None;
    }
    let package = package_of(spec);
    if spec.starts_with("node:") || spec.contains("..") || package.is_empty() {
        return Some(
            "Imports something other than the runner, its assertions and the project's files.",
        );
    }
    if MOCKING_PACKAGES.contains(&package)
        || ["vitest", "jest", "@jest/globals", "@vitest/spy"].contains(&package)
    {
        return Some("Imports a package that replaces code or time under the test.");
    }
    if context.node_packages.contains(package) {
        None
    } else {
        Some("Imports something other than the runner, its assertions, the project's files and its installed packages.")
    }
}

/// The names a check binds to other names by its imports: `(alias, what it
/// stands for)`. Python's `from M import a [as b]` binds `b` (or `a`) to
/// `M.a`, `import M as N` binds `N` to `M`; JavaScript's `{ a as b }` binds
/// `b` to `a`, and a default or namespace import of `node:assert` binds its
/// name to `assert`; Rust's `use … X as Y` binds `Y` to `X`.
fn aliases(lang: Lang, raw: &str) -> Vec<(String, String)> {
    static PY_FROM_LINE: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^[ \t]*from\s+([\w.]+)\s+import\s+([^(\n][^\n]*)$"));
    static PY_FROM_PAREN: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?s)\bfrom\s+([\w.]+)\s+import\s*\(([^)]*)\)"));
    static PY_IMPORT_AS: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^[ \t]*import\s+([\w.]+)\s+as\s+(\w+)"));
    static JS_NAMED: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r#"(?s)\bimport\s+(?:[\w$]+\s*,\s*)?\{([^}]*)\}\s*from\s*["']([^"']+)["']"#)
    });
    static JS_DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r#"\bimport\s+(?:\*\s+as\s+)?([\w$]+)\s*(?:,\s*\{[^}]*\})?\s*from\s*["']([^"']+)["']"#,
        )
    });
    static RS_AS: LazyLock<Regex> = LazyLock::new(|| fixed(r"([\w:]+)\s+as\s+(\w+)"));
    static RS_USE: LazyLock<Regex> = LazyLock::new(|| fixed(r"(?s)\buse\s+([^;]+);"));
    let mut out = Vec::new();
    match lang {
        Lang::Python => {
            let mut names = |module: &str, list: &str| {
                for part in list.split(',') {
                    let words: Vec<&str> = part.split_whitespace().collect();
                    match words.as_slice() {
                        [name] if *name != "*" => {
                            out.push(((*name).to_string(), format!("{module}.{name}")))
                        }
                        [name, "as", alias] => {
                            out.push(((*alias).to_string(), format!("{module}.{name}")))
                        }
                        _ => {}
                    }
                }
            };
            for captures in PY_FROM_LINE.captures_iter(raw) {
                names(
                    &captures[1],
                    captures[2].split('#').next().unwrap_or_default(),
                );
            }
            for captures in PY_FROM_PAREN.captures_iter(raw) {
                names(&captures[1], &captures[2]);
            }
            for captures in PY_IMPORT_AS.captures_iter(raw) {
                out.push((captures[2].to_string(), captures[1].to_string()));
            }
        }
        Lang::Js => {
            for captures in JS_NAMED.captures_iter(raw) {
                for part in captures[1].split(',') {
                    let words: Vec<&str> = part.split_whitespace().collect();
                    if let [name, "as", alias] = words.as_slice() {
                        out.push(((*alias).to_string(), (*name).to_string()));
                    }
                }
            }
            for captures in JS_DEFAULT.captures_iter(raw) {
                let spec = &captures[2];
                let stands = match spec {
                    "node:assert" | "node:assert/strict" | "assert" | "assert/strict" => "assert",
                    "node:test" => "test",
                    _ => continue,
                };
                out.push((captures[1].to_string(), stands.to_string()));
            }
        }
        Lang::Rust => {
            for captures in RS_USE.captures_iter(raw) {
                for inner in RS_AS.captures_iter(&captures[1]) {
                    out.push((inner[2].to_string(), inner[1].to_string()));
                }
            }
        }
    }
    out.retain(|(alias, stands)| {
        alias != stands
            && alias
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    });
    out
}

/// `code` with every alias written as what it stands for (identifiers not
/// after a `.`): the rules then see `pytest.mark.skipif` through `m`, and
/// `process::exit` through `leave`. Lines stay where they were.
fn dealiased(code: &str, aliases: &[(String, String)]) -> String {
    let mut out = code.to_string();
    for (alias, stands) in aliases {
        let pattern = fixed(&format!(r"(^|[^.\w$]){}\b", regex::escape(alias)));
        out = pattern
            .replace_all(&out, |captures: &regex::Captures<'_>| {
                format!("{}{stands}", &captures[1])
            })
            .into_owned();
    }
    out
}

/// The symbols `code` replaces or shadows: assigned, defined, or imported
/// under their name from another one.
fn shadowed(
    lang: Lang,
    code: &str,
    symbols: &BTreeSet<String>,
    aliases: &[(String, String)],
) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for symbol in symbols {
        let name = regex::escape(symbol);
        let patterns = match lang {
            Lang::Python => vec![
                format!(r"(?m)^[ \t]*(?:[\w.]+\.)?{name}\s*(?::[^=\n]*)?=[^=]"),
                format!(r"\b(?:def|class)\s+{name}\b"),
                format!(r"\b{name}\s*:="),
            ],
            Lang::Js => vec![
                format!(r"\b(?:const|let|var|function|class)\s+{name}\b"),
                format!(r"(?:^|[^.\w$])(?:[\w$]+\s*\.\s*)?{name}\s*=[^=>]"),
            ],
            Lang::Rust => vec![
                format!(r"\bfn\s+{name}\b"),
                format!(r"\blet\s+(?:mut\s+)?{name}\b"),
                format!(r"\b(?:static|const)\s+{name}\b"),
            ],
        };
        for pattern in patterns {
            if let Some(found) = fixed(&pattern).find(code) {
                out.push((symbol.clone(), found.start()));
            }
        }
        // Imported under the symbol's name from another one.
        if aliases.iter().any(|(alias, stands)| {
            alias == symbol && stands.rsplit(['.', ':']).next() != Some(symbol.as_str())
        }) {
            out.push((symbol.clone(), 0));
        }
    }
    out
}

/// The names a JavaScript check binds to `node:assert` or the runner, its
/// own `const a = assert` included: whose members it may never assign.
fn js_framework_names(code: &str, aliases: &[(String, String)]) -> BTreeSet<String> {
    static BOUND: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(?:const|let|var)\s+([\w$]+)\s*=\s*([\w$]+)\s*[;\n]"));
    let mut names: BTreeSet<String> = [
        "assert", "test", "t", "mock", "it", "describe", "expect", "vi", "jest",
    ]
    .iter()
    .map(|name| (*name).to_string())
    .collect();
    for (alias, stands) in aliases {
        if names.contains(stands) {
            names.insert(alias.clone());
        }
    }
    for captures in BOUND.captures_iter(code) {
        if names.contains(&captures[2]) {
            names.insert(captures[1].to_string());
        }
    }
    names
}

/// The note of a Python check that runs the project's command line, in the
/// one closed form [`command_line_only`] reads (pass 5): its batch runs
/// without the separation, and neither its red nor its green is verifiable.
pub const CLI_RULE: &str = "cli";

/// The first line naming `subprocess` when EVERY use of it in the check
/// (`raw`, its code view `code`) is of the closed form: `import subprocess`
/// alone on its line, or `subprocess.run([sys.executable, "<script>.py",
/// "<literal>"...], capture_output=True, text=True)` where the script is
/// named in the card's `interface`; `None` otherwise (none at all, or one
/// use of another form: a refusal).
#[must_use]
pub fn command_line_only(raw: &str, code: &str, interface: &str) -> Option<usize> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bsubprocess\b"));
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^[ \t]*import[ \t]+subprocess[ \t]*$"));
    static RUN: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r#"subprocess[ \t]*\.[ \t]*run[ \t]*\([ \t]*\[[ \t]*sys[ \t]*\.[ \t]*executable[ \t]*,[ \t]*"([A-Za-z0-9_][A-Za-z0-9_./-]*\.py)"(?:[ \t]*,[ \t]*"[^"\\\n]*")*[ \t]*\](?:[ \t]*,[ \t]*(?:capture_output|text)[ \t]*=[ \t]*True)*[ \t]*\)"#,
        )
    });
    let uses: Vec<usize> = WORD.find_iter(code).map(|found| found.start()).collect();
    if uses.is_empty() {
        return None;
    }
    let mut allowed = BTreeSet::new();
    for found in IMPORT.find_iter(raw) {
        if let Some(word) = WORD.find(&raw[found.range()]) {
            allowed.insert(found.start() + word.start());
        }
    }
    for found in RUN.captures_iter(raw) {
        let script = &found[1];
        if script.contains("..") || script.starts_with('-') || !interface.contains(script) {
            return None;
        }
        if let Some(whole) = found.get(0) {
            allowed.insert(whole.start());
        }
    }
    // Every use, on the code view (strings blanked, offsets kept), is one
    // of the allowed ones.
    if uses.iter().all(|at| allowed.contains(at)) {
        Some(line_of(code, uses[0]))
    } else {
        None
    }
}

/// Vets one batch against the card's interface: a decision, never a cut.
#[must_use]
pub fn vet(proposal: &Proposal, interface: &str) -> Decision {
    vet_with(proposal, interface, &Context::default())
}

/// [`vet`] with what else the gate reads ([`Context`]).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn vet_with(proposal: &Proposal, interface: &str, context: &Context) -> Decision {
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
        let mut code = code_view(lang, raw);
        // Pass 5: a Python check that runs the project's command line is
        // no refusal when EVERY use of `subprocess` is of one closed form
        // (`command_line_only`): no `-c`, no shell, no other interpreter,
        // no other call. Those uses only are blanked before the rules run
        // (anything else on their lines is still read), the batch runs
        // without the separation, and neither its red nor its green
        // counts. Any other use stays a `dynamic` refusal.
        if lang == Lang::Python {
            if let Some(line) = command_line_only(raw, &code, interface) {
                static WORD: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bsubprocess\b"));
                code = WORD.replace_all(&code, "          ").into_owned();
                asked.push(Reason::new(
                    CLI_RULE,
                    path,
                    line,
                    "Runs the project's command line: run without the separation, neither its red nor its green is verifiable.",
                ));
            }
        }
        let bound = aliases(lang, raw);
        let plain = dealiased(&code, &bound);
        let lower = code.to_ascii_lowercase();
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
        // The runner's channels by their device names (the report's
        // descriptor, the run's output): read as written, in any string.
        for found in
            fixed(r"/dev/fd\b|/proc/self\b|/dev/stdout\b|/dev/stderr\b|/dev/tty\b").find_iter(raw)
        {
            refused.push(Reason::new(
                "dynamic",
                path,
                line_of(raw, found.start()),
                "Reaches the runner's descriptors.",
            ));
        }
        for at in harness_strings(lang, raw) {
            refused.push(Reason::new(
                "harness",
                path,
                line_of(raw, at),
                "Names a file of the harness.",
            ));
        }
        if lang == Lang::Js && raw.contains("ERR_ASSERTION") {
            refused.push(Reason::new(
                "forge",
                path,
                0,
                "Names an assertion's code by hand.",
            ));
        }
        // The rules, on the code as written and with its aliases read
        // through (`m.skipif` is `pytest.mark.skipif`): one reason per rule
        // and line.
        let mut seen: BTreeSet<(&'static str, usize)> = BTreeSet::new();
        for view in [&code, &plain] {
            for rule in table {
                for found in rule.pattern.find_iter(view) {
                    let line = line_of(view, found.start());
                    if seen.insert((rule.id, line)) {
                        refused.push(Reason::new(rule.id, path, line, rule.detail));
                    }
                }
            }
        }
        // JavaScript's process, unless the check binds the name itself (a
        // function of the project called `process`).
        if lang == Lang::Js {
            let declared = fixed(r"\b(?:const|let|var|function|class)\s+process\b|\bas\s+process\b|\{[^}]*\bprocess\b[^}]*\}\s*from\b").is_match(&code)
                || fixed(r#"\{[^}]*\bprocess\b[^}]*\}\s*from\b"#).is_match(raw);
            if !declared {
                if let Some(found) = fixed(r"\bprocess\b").find(&plain) {
                    refused.push(Reason::new(
                        "exit",
                        path,
                        line_of(&plain, found.start()),
                        "Reaches the runner's process.",
                    ));
                }
            }
            // Members of the runner or of its assertions, assigned.
            for name in js_framework_names(&code, &bound) {
                let pattern = fixed(&format!(
                    r"(?:^|[^.\w$]){}\s*(?:\.\s*[\w$]+|\[[^\]]*\])+\s*=[^=>]",
                    regex::escape(&name)
                ));
                if let Some(found) = pattern.find(&code) {
                    refused.push(Reason::new(
                        "forge",
                        path,
                        line_of(&code, found.start()),
                        "Rewrites the runner or its assertions.",
                    ));
                }
            }
            // A try whose block or catch holds an assertion: an assertion
            // that fails is caught, or one that runs only if something threw.
            for found in fixed(r"\btry\s*\{").find_iter(&code) {
                let open = found.end() - 1;
                let Some(close) = closing(&code, open) else {
                    continue;
                };
                let mut spans: Vec<std::ops::Range<usize>> = Vec::with_capacity(2);
                spans.push(open..close);
                let after = code[close + 1..].trim_start();
                let offset = code.len() - after.len();
                if let Some(rest) = after.strip_prefix("catch") {
                    if let Some(brace) = rest.find('{') {
                        let catch_open = offset + "catch".len() + brace;
                        if let Some(catch_close) = closing(&code, catch_open) {
                            spans.push(catch_open..catch_close);
                        }
                    }
                }
                if spans
                    .iter()
                    .any(|span| JS_ASSERT.is_match(&code[span.clone()]))
                {
                    refused.push(Reason::new(
                        "swallow",
                        path,
                        line_of(&code, found.start()),
                        "Catches an assertion, or asserts only if something throws.",
                    ));
                }
            }
            for found in fixed(r"\bcatch\b").find_iter(&code) {
                // A catch with no try before it (`.catch` is a rule of its own).
                if !code[..found.start()].contains("try") {
                    refused.push(Reason::new(
                        "swallow",
                        path,
                        line_of(&code, found.start()),
                        "Catches an assertion.",
                    ));
                }
            }
        }
        // Python's disk: only what the test's temporary folder holds, in a
        // closed list of forms (`under_temporary`); the checks' jail writes
        // nothing but the run's own folders anyway.
        if lang == Lang::Python {
            let temporary = py_temporary(&py_bindings(&code, raw));
            let mut outside = |subject: &str, at: usize| {
                if !under_temporary(subject, &temporary) {
                    refused.push(Reason::new(
                        "dynamic",
                        path,
                        line_of(&code, at),
                        "Reaches the disk outside the test's temporary folder.",
                    ));
                }
            };
            for found in PY_OPEN.find_iter(&code) {
                // open(<path>, ...): its first argument, as written.
                let open = found.end() - 1;
                let close = closing(&code, open).unwrap_or(open);
                let subject = split_top(&code, open + 1, close)
                    .first()
                    .map(|range| raw[range.clone()].to_string())
                    .unwrap_or_default();
                outside(&subject, found.start());
            }
            for found in PY_PATH_CALL.find_iter(&code) {
                // <path>.read_text(): the expression the call is made on.
                let subject = receiver(raw, &code, found.start());
                outside(&subject, found.start());
            }
        }
        // Mocks of what the card asks for test the mock, not the code: the
        // whole call is read, its arguments on every line.
        let mock = match lang {
            Lang::Python => Some(&*PY_MOCK),
            Lang::Js => Some(&*JS_MOCK),
            Lang::Rust => None,
        };
        if let Some(mock) = mock {
            let mut flagged = BTreeSet::new();
            for view in [&code, &plain] {
                for found in mock.find_iter(view) {
                    let line = line_of(view, found.start());
                    let span_end = view[found.start()..]
                        .find('(')
                        .map(|n| found.start() + n)
                        .and_then(|open| closing(view, open))
                        .unwrap_or_else(|| {
                            view[found.start()..]
                                .find('\n')
                                .map_or(view.len(), |n| found.start() + n)
                        });
                    // The same span of the file as written (lines are kept
                    // by both views; the call's text is read in the file).
                    let first_line = raw.lines().nth(line - 1).unwrap_or_default();
                    let last_line = line_of(view, span_end);
                    let written: String = raw
                        .lines()
                        .skip(line - 1)
                        .take(last_line + 1 - line)
                        .collect::<Vec<_>>()
                        .join("\n");
                    let text = if written.is_empty() {
                        first_line.to_string()
                    } else {
                        written
                    };
                    if (identifiers(&text)
                        .iter()
                        .any(|ident| symbols.contains(ident))
                        || symbols.iter().any(|symbol| text.contains(symbol.as_str())))
                        && flagged.insert(line)
                    {
                        asked.push(Reason::new(
                            "mock_interface",
                            path,
                            line,
                            "Replaces what the card asks for: the check would test the mock.",
                        ));
                    }
                }
            }
        }
        for (symbol, at) in shadowed(lang, &code, &symbols, &bound) {
            asked.push(Reason::new(
                "mock_interface",
                path,
                line_of(&code, at),
                format!("Replaces or shadows {symbol}: the check would test its own copy."),
            ));
        }
        if lang == Lang::Js {
            for captures in JS_MODULE_MOCK.captures_iter(raw) {
                let target = captures.get(4).map_or("", |m| m.as_str());
                if target.starts_with('.') || target.starts_with('/') {
                    asked.push(Reason::new(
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
                if let Some(why) = import_problem(proposal.ecosystem, spec, context) {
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
        let mut ties_a_result = false;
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
            if lang == Lang::Python {
                static YIELD: LazyLock<Regex> = LazyLock::new(|| fixed(r"\byield\b"));
                if let Some(found) = YIELD.find(body) {
                    refused.push(Reason::new(
                        "async",
                        path,
                        line_of(&code, test.body.start + found.start()),
                        "A test that yields is a generator pytest never runs to its end.",
                    ));
                }
            }
            let from_project = from_the_project(lang, body, &symbols);
            let mut found = assertions(lang, &code, &test.body);
            // Pass 3 (N6): an assertion in a function of the same file the
            // test calls (a table's helper), followed to a few levels.
            let mut reached_body = body.to_string();
            for helper in reached_helpers(lang, &code, &test.body) {
                found.extend(assertions(lang, &code, &helper));
                reached_body.push('\n');
                reached_body.push_str(&code[helper]);
            }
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
                // An operand with an escape (`a == b or c`, `x || y`): it
                // holds whenever the escape does.
                let escape: &Regex = match lang {
                    Lang::Python => &PY_ESCAPE,
                    _ => &JS_ESCAPE,
                };
                if assertion
                    .operands
                    .iter()
                    .any(|side| top_level_match(&code, side, escape))
                {
                    refused.push(Reason::new(
                        "dead",
                        path,
                        line,
                        "An assertion with a way out: it holds whenever the other side does.",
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
                // An equality of the subject's result with a value that does
                // not come from the subject: what can tell a wrong answer.
                if assertion.equality && assertion.operands.len() == 2 {
                    // Pass 3: a value that comes from the project (a call of
                    // the interface, what it raised or printed, and what is
                    // computed from them) is a result, never an expected
                    // value: the oracle read from the project's own error
                    // message ties nothing.
                    let touches = |side: &std::ops::Range<usize>| {
                        let names = identifiers(&code[side.clone()]);
                        !names.is_disjoint(&symbols) || !names.is_disjoint(&from_project)
                    };
                    let (a, b) = (&assertion.operands[0], &assertion.operands[1]);
                    ties_a_result |= touches(a) != touches(b);
                }
            }
            if !symbols.is_empty() && identifiers(&reached_body).is_disjoint(&symbols) {
                asked.push(Reason::new(
                    "no_interface",
                    path,
                    test.line,
                    format!("{} never touches what the card asks for.", test.name),
                ));
            }
        }
        if !symbols.is_empty() && !tests.is_empty() && !ties_a_result {
            asked.push(Reason::new(
                "accepts_any",
                path,
                0,
                "No assertion compares a result of the card's interface with a fixed expected value: it may accept any output.",
            ));
        }
    }
    Decision::of(refused, asked)
}
