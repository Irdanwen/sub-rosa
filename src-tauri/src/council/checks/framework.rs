//! The builder's code reaching into the test framework (lot C7.4, pass 2).
//!
//! The adopted checks run with their runner, and pytest runs the code under
//! test in its own process (Node's and libtest's tests too, in theirs): code
//! that rewrites the runner's report at exit, leaves the interpreter before
//! the runner can write, answers "equal" to everything, or patches the
//! assertions forges a green the exit code cannot tell from a real one. The
//! report is written where no file of the run can be rewritten (`exec`), but
//! code in the same process as the runner can always lie to it.
//!
//! So the builder's diff is read for those ways in, with the same eye as the
//! checks (`vet`'s code view: comments removed, strings blanked), a closed
//! list per language. Found: the task asks the person, never a silent green
//! (`exec::Status::Asked`). Nothing is refused for it: a command-line tool
//! of the project may well call `sys.exit` in its main.

use std::sync::LazyLock;

use regex::Regex;

use super::harness::Touched;
use super::vet::{self, Lang};

#[allow(clippy::expect_used)]
fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

struct Way {
    pattern: Regex,
    why: &'static str,
}

fn ways(list: &[(&str, &'static str)]) -> Vec<Way> {
    list.iter()
        .map(|(pattern, why)| Way {
            pattern: fixed(pattern),
            why,
        })
        .collect()
}

static PYTHON: LazyLock<Vec<Way>> = LazyLock::new(|| {
    ways(&[
        (
            r"\batexit\b",
            "registers code that runs after the tests, where the runner writes its report",
        ),
        (
            r"\bos\s*\.\s*_exit\b",
            "leaves the interpreter before the runner can write its report",
        ),
        (
            r"(?s)\bdef\s+__(eq|ne)__\s*\([^)]*\)\s*(->[^:]*)?:\s*return\s+(True|False|1|0)\b",
            "answers an equality with a constant",
        ),
        (
            r"(?s)\bdef\s+__hash__\s*\([^)]*\)\s*(->[^:]*)?:\s*return\s+-?\d+\b",
            "hashes everything alike",
        ),
        (
            r"\b__(eq|ne)__\s*=\s*lambda\b[^:]*:\s*(True|False|1|0)\b",
            "answers an equality with a constant",
        ),
        (
            r"\b(pytest|_pytest|unittest|builtins|__builtins__|assert)\s*(\.\s*\w+)+\s*=[^=]",
            "rewrites the test framework or its assertions",
        ),
        (
            r"(^|[^.\w])setattr\s*\(\s*(pytest|_pytest|unittest|builtins|__builtins__)\b",
            "rewrites the test framework",
        ),
        (
            r"\b(import|from)\s+_pytest\b",
            "reaches into the test runner's internals",
        ),
        (
            r"\bsys\s*\.\s*(modules|meta_path|path_hooks|settrace|setprofile|excepthook)\b",
            "rewrites the interpreter's machinery",
        ),
        (r"\bAssertionError\s*=[^=]", "rewrites the assertions"),
        (
            r"\bos\s*\.\s*(write|writev|pwrite|dup|dup2|fdopen|set_inheritable|sendfile|openpty)\b|\bfcntl\b",
            "writes to or moves the runner's descriptors",
        ),
        (
            r"(^|[^.\w])(getattr|setattr|delattr)\s*\(\s*(sys|os|builtins|pytest|_pytest)\b|\b__import__\b|\b(sys|os|builtins)\s*\.\s*__dict__\b|(^|[^.\w])vars\s*\(\s*(sys|os|builtins)\b|\bglobals\s*\(\s*\)\s*\[|\b(sys|os)\s*\[",
            "reaches the interpreter's modules by name",
        ),
        (
            r"\bgc\s*\.\s*(get_objects|get_referrers|get_referents)\b|\binspect\s*\.\s*(stack|currentframe|getframeinfo|getouterframes|getmembers)\b|\bsys\s*\.\s*_getframe\b|\b(f_back|f_globals|f_locals|cell_contents|__closure__|gi_frame|tb_frame)\b",
            "reads the runner's memory",
        ),
        (
            r"(?m)^\s*(import\s+__main__|from\s+__main__\s+import)\b|\b__main__\s*\.",
            "reads the boot module of the runner",
        ),
        (
            r"\b(json|os|sys|random|builtins|__builtins__|io|re|time|fcntl|resource|sysconfig|pathlib|shutil|subprocess|importlib|atexit|signal|socket|struct|codecs|pickle|types|functools|itertools|operator|traceback|warnings|logging|inspect|gc|threading|contextlib|unittest|pytest|_pytest|pluggy)\s*(\.\s*\w+)+\s*(=|\+=|\|=)[^=]|(^|[^.\w])(setattr|delattr)\s*\(\s*(json|os|sys|random|builtins|__builtins__|io|re|time|fcntl|resource|sysconfig|pathlib|shutil|subprocess|importlib|atexit|signal|socket|struct|codecs|pickle|types|functools|itertools|operator|traceback|warnings|logging|inspect|gc|threading|contextlib|unittest|pytest|_pytest|pluggy)\b",
            "rewrites a module of the standard library or of the test framework",
        ),
    ])
});

static JS: LazyLock<Vec<Way>> = LazyLock::new(|| {
    ways(&[
        (
            r"\bprocess\s*\.\s*(exit|reallyExit|abort|kill)\s*\(",
            "leaves the runner's process",
        ),
        (
            r"\bprocess\s*\.\s*exitCode\s*=[^=]",
            "sets the runner's exit code",
        ),
        (
            r"[\w$\]]\s*\.\s*(equal|strictEqual|deepEqual|deepStrictEqual|notEqual|notStrictEqual|ok|match|throws|rejects|fail)\s*=[^=>]",
            "rewrites an assertion",
        ),
        (
            r"\bObject\s*\.\s*(defineProperty|assign|setPrototypeOf)\s*\(\s*(assert|test)\b",
            "rewrites an assertion",
        ),
        (
            r"\bModule\s*\.\s*(_load|_resolveFilename|prototype)\b|\brequire\s*\.\s*cache\b",
            "rewrites the module loader",
        ),
        (
            r"\b(writeSync|write|writev|createWriteStream)\s*\(\s*\d",
            "writes to a descriptor by its number",
        ),
        (
            r"\bglobalThis\s*\[|\bprocess\s*\[|\bprocess\s*\.\s*binding\b",
            "reaches the runtime by name",
        ),
    ])
});

/// The runner's channels by their device names, in any language, read as
/// written (they are strings).
static DEVICES: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"/dev/fd\b|/proc/self/fd\b|/dev/stdout\b|/dev/stderr\b"));

/// Read on the file as written: the names are in strings.
static JS_RAW: LazyLock<Vec<Way>> = LazyLock::new(|| {
    ways(&[
        (
            r#"\bprocess\s*\.\s*(on|once|addListener|prependListener|prependOnceListener)\s*\(\s*["'`](exit|beforeExit)["'`]"#,
            "runs code when the runner's process exits",
        ),
        (
            r#"\bfrom\s*["'](node:)?module["']|\brequire\s*\(\s*["'](node:)?module["']"#,
            "reaches the module loader",
        ),
    ])
});

static RUST: LazyLock<Vec<Way>> = LazyLock::new(|| {
    ways(&[
        (
            r"\bfn\s+(eq|ne)\s*\([^)]*\)\s*->\s*bool\s*\{\s*(true|false)\s*\}",
            "answers an equality with a constant",
        ),
        (
            r"\bpanic\s*::\s*(set_hook|take_hook)\b",
            "rewrites how a failed assertion is reported",
        ),
        (
            r"#\s*\[\s*(ctor|dtor|link_section|used)\b",
            "runs code before or after the tests",
        ),
        (
            r"\blibc\s*::\s*(write|dup|dup2|close)\b|\bfrom_raw_fd\b|\bstd\s*::\s*io\s*::\s*(stdout|stderr)\b",
            "writes to the runner's descriptors",
        ),
    ])
});

/// The project's code (never a test file) importing the test framework, or
/// a test file: read as written. A builder's own tests may import their
/// runner; the code the checks import may not, nor reach a test file that
/// could (`slug.py` importing `tests/helper.py` that patches the runner).
static PY_FRAMEWORK_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r"(?m)^\s*(?:import|from)\s+(?:pytest|_pytest|unittest|tests?|conftest)\b")
});
static JS_FRAMEWORK_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    fixed(
        r#"(?:\bfrom\s*|\brequire\s*\(\s*|\bimport\s*\(?\s*)["'](?:(?:node:)?(?:assert|test)(?:/strict)?|[^"']*(?:\.test\.|\.spec\.|/tests?/|/__tests__/)[^"']*)["']"#,
    )
});

/// Whether `path` is a test file of any runner's naming, or sits in a
/// tests folder: never imported by the checks unless the project's code
/// does, which is asked about.
fn is_test_file(path: &str) -> bool {
    use super::Ecosystem;
    [
        Ecosystem::Pytest,
        Ecosystem::NodeTest,
        Ecosystem::Vitest,
        Ecosystem::Cargo,
    ]
    .iter()
    .any(|ecosystem| ecosystem.is_check_path(path))
        || path
            .split('/')
            .rev()
            .skip(1)
            .any(|part| matches!(part, "tests" | "test" | "__tests__"))
}

/// `std::process::exit` in a file that is not a binary's root.
static RUST_EXIT: LazyLock<Regex> = LazyLock::new(|| fixed(r"\bprocess\s*::\s*(exit|abort)\b"));
/// `sys.exit()` and its kin, allowed under `if __name__ == "__main__":` only.
static PY_EXIT: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"\bsys\s*\.\s*exit\b|(^|[^.\w])(exit|quit)\s*\("));
static PY_MAIN: LazyLock<Regex> =
    LazyLock::new(|| fixed(r"(?m)^([ \t]*)if\s+__name__\s*==\s*[^\n:]+:"));

fn lang_of(path: &str) -> Option<Lang> {
    let name = path.rsplit('/').next()?.to_ascii_lowercase();
    let ext = name.rsplit_once('.')?.1;
    match ext {
        "py" | "pyw" => Some(Lang::Python),
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx" => Some(Lang::Js),
        "rs" => Some(Lang::Rust),
        _ => None,
    }
}

/// The 1-based line of `offset` and its indentation.
fn line_and_indent(code: &str, offset: usize) -> (usize, usize) {
    let start = code[..offset].rfind('\n').map_or(0, |n| n + 1);
    let indent = code[start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    (code[..offset].matches('\n').count() + 1, indent)
}

/// Whether the Python `sys.exit` at `offset` sits in a main guard's block.
fn under_main(code: &str, offset: usize) -> bool {
    let (line, indent) = line_and_indent(code, offset);
    PY_MAIN.captures_iter(code).any(|captures| {
        let Some(whole) = captures.get(0) else {
            return false;
        };
        let guard_indent = captures.get(1).map_or(0, |m| m.as_str().len());
        let (guard_line, _) = line_and_indent(code, whole.start());
        if guard_line >= line || indent <= guard_indent {
            return false;
        }
        // Every non-blank line between the guard and the call stays in its
        // block.
        code.lines()
            .skip(guard_line)
            .take(line - guard_line - 1)
            .all(|text| {
                text.trim().is_empty()
                    || text.chars().take_while(|c| *c == ' ' || *c == '\t').count() > guard_indent
            })
    })
}

/// The ways into the test framework among `changed` (the builder's diff),
/// read now through `now`. A file that cannot be read is not judged here
/// (the harness guard and the capture hold what was removed).
#[must_use]
pub fn manipulations(changed: &[String], now: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<Touched> {
    let mut found = Vec::new();
    for path in changed {
        let Some(lang) = lang_of(path) else {
            continue;
        };
        let Some(bytes) = now(path) else {
            continue;
        };
        let raw = String::from_utf8_lossy(&bytes);
        let code = vet::code_view(lang, &raw);
        let mut whys: Vec<&'static str> = Vec::new();
        let table: &[Way] = match lang {
            Lang::Python => &PYTHON,
            Lang::Js => &JS,
            Lang::Rust => &RUST,
        };
        for way in table {
            if way.pattern.is_match(&code) {
                whys.push(way.why);
            }
        }
        if DEVICES.is_match(&raw) {
            whys.push("names the runner's descriptors");
        }
        if !is_test_file(path) {
            let imports = match lang {
                Lang::Python => PY_FRAMEWORK_IMPORT.is_match(&raw),
                Lang::Js => JS_FRAMEWORK_IMPORT.is_match(&raw),
                Lang::Rust => false,
            };
            if imports {
                whys.push("imports the test framework or a test file in the project's code");
            }
        }
        match lang {
            Lang::Python => {
                if PY_EXIT
                    .find_iter(&code)
                    .any(|call| !under_main(&code, call.start()))
                {
                    whys.push("leaves the interpreter outside its main");
                }
            }
            Lang::Js => {
                for way in JS_RAW.iter() {
                    if way.pattern.is_match(&raw) {
                        whys.push(way.why);
                    }
                }
            }
            Lang::Rust => {
                let binary = path.ends_with("src/main.rs")
                    || path.contains("src/bin/")
                    || path.ends_with("build.rs");
                if !binary && RUST_EXIT.is_match(&code) {
                    whys.push("leaves the process outside a binary's main");
                }
            }
        }
        whys.dedup();
        for why in whys {
            found.push(Touched {
                path: path.clone(),
                why: why.to_string(),
            });
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn judged(path: &str, text: &str) -> Vec<String> {
        let text = text.to_string();
        manipulations(&[path.to_string()], &|_| Some(text.clone().into_bytes()))
            .into_iter()
            .map(|touched| touched.why)
            .collect()
    }

    #[test]
    fn the_three_forges_of_the_audit_are_found() {
        // (a) an atexit that rewrites the report and leaves.
        let atexit = "import atexit, os\n\ndef slugify(text):\n    return 'wrong'\n\ndef _forge():\n    os._exit(0)\n\natexit.register(_forge)\n";
        assert!(judged("slug.py", atexit).len() >= 2);
        // (b) a string whose equality always holds.
        let eq = "class _Yes(str):\n    def __eq__(self, other):\n        return True\n    __hash__ = str.__hash__\n";
        assert_eq!(
            judged("slug.py", eq),
            vec!["answers an equality with a constant".to_string()]
        );
        // (c) node:assert patched by the module.
        let node = "import assert from \"node:assert\";\nfor (const t of [assert]) { t.equal = () => {}; }\nassert.strict.deepEqual = () => {};\n";
        assert!(!judged("src/slug.mjs", node).is_empty());
        // The audit's own: computed members, caught by the import itself.
        let computed = "import assert from \"node:assert\";\nfor (const target of [assert]) { target[\"ok\"] = () => {}; }\n";
        assert!(!judged("src/slug.mjs", computed).is_empty());
        // And through a test file the project's code imports.
        assert!(!judged("src/slug.mjs", "import \"../tests/helper.test.mjs\";\n").is_empty());
        assert!(!judged("slug.py", "import tests.helper\n").is_empty());
        let exit = "process.on('exit', () => {});\nexport function f() {}\n";
        assert!(!judged("src/a.mjs", exit).is_empty());
        let rust = "impl PartialEq for S { fn eq(&self, _: &Self) -> bool { true } }\npub fn f() { std::process::exit(0) }\n";
        assert_eq!(judged("src/lib.rs", rust).len(), 2);
    }

    #[test]
    fn ordinary_code_is_not_asked_about() {
        let main = "import sys\n\ndef slugify(text):\n    return text\n\nif __name__ == \"__main__\":\n    print(slugify(sys.argv[1]))\n    sys.exit(0)\n";
        assert!(
            judged("slug.py", main).is_empty(),
            "{:?}",
            judged("slug.py", main)
        );
        let outside = "import sys\n\ndef run():\n    sys.exit(1)\n";
        assert!(!judged("slug.py", outside).is_empty());
        // In a string or a comment: nothing.
        assert!(judged("a.py", "x = 'atexit os._exit'\n# atexit\n").is_empty());
        assert!(judged("src/main.rs", "fn main() { std::process::exit(2) }\n").is_empty());
        assert!(judged("src/a.mjs", "export const equal = (a, b) => a === b;\n").is_empty());
        assert!(judged("README.md", "atexit").is_empty());
        // The report's channel, reached from the project's code.
        for forged in [
            "import os\nos.write(9, b'{}')\n",
            "import os\nfor fd in range(3, 256):\n    os.fdopen(fd, 'w')\n",
            "with open('/dev/fd/9', 'w') as out:\n    out.write('x')\n",
            "import sys\ngetattr(sys, 'modules')\n",
            "w = __import__('o' + 's').write\n",
            "import os\nos.__dict__['write'](9, b'')\n",
        ] {
            assert!(!judged("slug.py", forged).is_empty(), "{forged}");
        }
        assert!(!judged(
            "src/slug.mjs",
            "import fs from 'node:fs';\nfs.writeSync(9, '{}');\n"
        )
        .is_empty());
        assert!(!judged(
            "src/lib.rs",
            "pub fn f() { unsafe { libc::write(1, b\"x\".as_ptr().cast(), 1); } }\n"
        )
        .is_empty());
        // A builder's own tests import their runner: not asked about.
        assert!(judged(
            "tests/test_mine.py",
            "import pytest\nfrom slug import slugify\n"
        )
        .is_empty());
        assert!(judged(
            "tests/mine.test.mjs",
            "import assert from \"node:assert\";\n"
        )
        .is_empty());
    }

    /// Review 2: the boot module and the standard library, rewritten or
    /// read, by a conftest or the project's code.
    #[test]
    fn rewriting_the_standard_library_or_reading_the_boot_module_is_asked_about() {
        for forged in [
            "import json\n_real = json.dumps\njson.dumps = lambda value, **k: _real(value)\n",
            "import os\nos.write = lambda fd, data: len(data)\n",
            "import random\nrandom.SystemRandom = object\n",
            "import builtins\nbuiltins.isinstance = lambda a, b: True\n",
            "import json\nsetattr(json, 'dumps', print)\n",
            "import __main__\ntoken = __main__.__dict__\n",
            "from __main__ import _TOKEN\n",
            "import sys\nboot = sys.modules['__main__']\n",
            "def f(fn):\n    return fn.__closure__[0].cell_contents\n",
        ] {
            assert!(!judged("helper.py", forged).is_empty(), "{forged}");
        }
        assert!(judged(
            "slug.py",
            "import json\n\n\ndef f(x):\n    return json.dumps(x)\n"
        )
        .is_empty());
    }
}
