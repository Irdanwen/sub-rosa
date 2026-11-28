//! The static gate's patterns (moved out of `vet.rs` unchanged, the
//! file-size ratchet: a file never grows past its ceiling): the rules of
//! each ecosystem, the harness's words, the mocking packages and the
//! regular expressions the gate reads with.

use super::*;

// --- Patterns ------------------------------------------------------------

/// A pattern written here, compiled once: every one of them is exercised by
/// the corpus, so a broken one fails the tests, never a person's run.
#[allow(clippy::expect_used)]
pub(super) fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

pub(super) struct Rule {
    pub(super) id: &'static str,
    pub(super) pattern: Regex,
    pub(super) detail: &'static str,
}

pub(super) fn rules(list: &[(&'static str, &str, &'static str)]) -> Vec<Rule> {
    list.iter()
        .map(|(id, pattern, detail)| Rule {
            id,
            pattern: fixed(pattern),
            detail,
        })
        .collect()
}

pub(super) static PY_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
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

pub(super) static JS_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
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

pub(super) static RS_RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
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
pub(super) const HARNESS_WORDS: &[&str] = &[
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
pub(super) const MOCKING_PACKAGES: &[&str] = &[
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

pub(super) static PY_MOCK: LazyLock<Regex> = LazyLock::new(|| {
    fixed(
        r"\b(monkeypatch\s*\.\s*(setattr|setitem|delattr)|patch\s*(\.\s*\w+\s*)?\(|MagicMock|Mock\s*\(|create_autospec)",
    )
});
pub(super) static JS_MOCK: LazyLock<Regex> = LazyLock::new(|| {
    fixed(
        r"\b((vi|jest)\s*\.\s*(mock|doMock|spyOn|fn|stubGlobal)|mock\s*\.\s*(method|fn|module|getter|setter)|mockReturnValue\w*|mockImplementation\w*|mockResolvedValue\w*)\s*\(",
    )
});
pub(super) static JS_MODULE_MOCK: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r#"\b((vi|jest)\s*\.\s*(mock|doMock)|mock\s*\.\s*module)\s*\(\s*["'`]([^"'`]*)"#)
});
pub(super) static JS_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r#"(?m)(?:\bfrom\s*|\bimport\s*|\brequire\s*\(\s*)["'`]([^"'`]*)["'`]"#)
});
pub(super) static IDENT: LazyLock<Regex> = LazyLock::new(|| fixed(r"[A-Za-z_$][A-Za-z0-9_$]*"));

pub(super) const KEYWORDS: &[&str] = &[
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
