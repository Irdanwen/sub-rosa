//! The discrimination probe (lot C7.3, pass 2): the semantic barrier of
//! adoption, after step 0.
//!
//! The static gate cannot win a race against aliases, respellings and checks
//! that accept anything: it stays a cheap first filter. What decides is
//! this. The app writes WRONG implementations of what the card asks for
//! itself, lays each over a disposable export of step 0, and runs the
//! candidate checks against it, in the checks' jail, with its own command
//! line. A check that passes on a wrong implementation would pass on a
//! builder who did not do the task: it is refused, the stub named.
//!
//! - The targets are the functions the card's interface names, in the
//!   modules the card names or the checks import from the project, and only
//!   where the app can replace them for sure: a module-level `def` (or a
//!   module the card names, where an appended `def` wins), a JavaScript
//!   `export function` / `export const` (renamed, a new export appended), a
//!   Rust `fn` whose body is found. Nothing else is guessed: with no target
//!   the probe is inconclusive and the person is asked, never adopted in
//!   silence.
//! - The wrong answers (pass 3: written at the original's own signature,
//!   ordinary code, no catch-all parameter, no mark), per ecosystem and per
//!   what the signature returns: nothing (`None`, `undefined`, the return
//!   type's `Default`), the input as it came, an empty value, a constant,
//!   raising; and the plausible ones: the input made to look like the
//!   answer with a letter changed, the input transformed halfway, the
//!   answers the checks expect altered (a letter, a dash added or removed,
//!   the case swapped), a number the checks name ± 1, doubled, 0 or negated,
//!   a truth and its contrary, the expected list reversed or a element
//!   short or more; in Rust typed values (`0`, `1`, `T::MAX`, a `String`).
//!   What is altered is drawn from the probe's seed, written in the
//!   manifest. A look-alike never equals an answer the checks write (the
//!   guard folds case and punctuation). Any of them green: refused. Each
//!   costs one run in the jail, so the list is bounded.
//! - The answers written in the checks themselves (each literal an assertion
//!   compares with) are stubs too: a check one of them satisfies passes on a
//!   builder who hardcodes the answer. That is asked about, not refused:
//!   a single honest example is common, and the person decides.
//! - A Rust stub that does not compile proves nothing; when none of them
//!   compiles the probe is inconclusive: asked.
//!
//! "Green" is the runner's success exit, or a report whose every test of a
//! file passed or was skipped: fail closed, a run that said success on a
//! wrong implementation refuses whatever its report says.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::outcome::{Run, TestStatus};
use super::vet::{self, Lang};
use super::{CheckFile, Decision, Ecosystem, Proposal, Reason};

/// One wrong implementation: the files the app writes over the project's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stub {
    /// What the person and the author read (`returns None`, `raises TypeError`...).
    pub name: String,
    /// An answer taken from the checks themselves: asked about, not refused.
    pub literal: bool,
    pub files: Vec<CheckFile>,
}

/// A function the app can replace, and where.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    path: String,
    symbol: String,
}

#[allow(clippy::expect_used)]
fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// The functions an interface names: called (`name(`) or defined (`def`,
/// `fn`, `function`).
#[must_use]
pub fn interface_functions(interface: &str) -> BTreeSet<String> {
    static CALLED: LazyLock<Regex> = LazyLock::new(|| fixed(r"([A-Za-z_][A-Za-z0-9_]*)\s*\("));
    static DEFINED: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b(?:def|fn|function)\s+([A-Za-z_][A-Za-z0-9_]*)"));
    let symbols = vet::interface_symbols(interface);
    let mut out = BTreeSet::new();
    for captures in CALLED
        .captures_iter(interface)
        .chain(DEFINED.captures_iter(interface))
    {
        let name = &captures[1];
        if symbols.contains(name) {
            out.insert(name.to_string());
        }
    }
    out
}

/// The module paths an interface names, of `lang`'s extensions.
#[must_use]
pub(crate) fn interface_modules(lang: Lang, interface: &str) -> Vec<String> {
    static PATH: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"(?:^|[\s`(])((?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+\.(py|mjs|cjs|js|rs))\b")
    });
    let mut out = Vec::new();
    for captures in PATH.captures_iter(interface) {
        let ext = &captures[2];
        let ok = match lang {
            Lang::Python => ext == "py",
            Lang::Js => matches!(ext, "mjs" | "cjs" | "js"),
            Lang::Rust => ext == "rs",
        };
        let path = captures[1].to_string();
        if ok && !out.contains(&path) && super::path_problem(&path).is_none() {
            out.push(path);
        }
    }
    out
}

/// One parameter of a signature, as the app writes it again.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Param {
    /// `*`, `**` (Python) or `...` (JavaScript), or nothing.
    star: &'static str,
    name: String,
    default: Option<String>,
}

/// The parts of `text` between top-level commas (brackets and quotes held).
fn top_commas(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut current = String::new();
    for c in text.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '(' | '[' | '{' | '<' => depth += 1,
                ')' | ']' | '}' | '>' => depth -= 1,
                ',' if depth == 0 => {
                    out.push(std::mem::take(&mut current));
                    continue;
                }
                _ => {}
            },
        }
        current.push(c);
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// The parameters written in `params` (the inside of a signature's
/// parentheses), types left out, `self` dropped.
fn parse_params(params: &str) -> Vec<Param> {
    let mut out = Vec::new();
    for part in top_commas(params) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (star, rest) = if let Some(rest) = part.strip_prefix("**") {
            ("**", rest)
        } else if let Some(rest) = part.strip_prefix("...") {
            ("...", rest)
        } else if let Some(rest) = part.strip_prefix('*') {
            ("*", rest)
        } else {
            ("", part)
        };
        let (head, default) = match rest.split_once('=') {
            Some((head, default)) if !head.contains("=>") => {
                (head, Some(default.trim().to_string()))
            }
            _ => (rest, None),
        };
        let name: String = head
            .split(':')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_start_matches("mut ")
            .trim()
            .to_string();
        if name == "self" || name == "&self" || name == "&mut self" || name == "/" {
            continue;
        }
        if (!name.is_empty() || star != "*")
            && !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        {
            continue;
        }
        out.push(Param {
            star,
            name,
            default,
        });
    }
    out
}

/// The parameters the interface gives `symbol` (`slugify(text: str)`).
fn interface_params(interface: &str, symbol: &str) -> Vec<Param> {
    let pattern = fixed(&format!(r"\b{symbol}\s*\("));
    let Some(found) = pattern.find(interface) else {
        return Vec::new();
    };
    let open = found.end() - 1;
    let Some(close) = vet::closing(interface, open) else {
        return Vec::new();
    };
    parse_params(&interface[open + 1..close])
}

/// What the interface says `symbol` returns (`-> str`, `): string`).
fn interface_return(interface: &str, symbol: &str) -> String {
    let pattern = fixed(&format!(r"\b{symbol}\s*\("));
    let Some(found) = pattern.find(interface) else {
        return String::new();
    };
    let open = found.end() - 1;
    let Some(close) = vet::closing(interface, open) else {
        return String::new();
    };
    let rest = interface[close + 1..].trim_start();
    let rest = rest
        .strip_prefix("->")
        .or_else(|| rest.strip_prefix(':'))
        .unwrap_or("");
    rest.trim()
        .split(|c: char| c == ',' || c == ';' || c == '{' || c.is_whitespace())
        .next()
        .unwrap_or_default()
        .to_string()
}

fn py_params(params: &[Param]) -> String {
    params
        .iter()
        .map(|param| match &param.default {
            Some(default) => format!("{}{}={default}", param.star, param.name),
            None => format!("{}{}", param.star, param.name),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn js_params(params: &[Param]) -> String {
    params
        .iter()
        .filter(|param| param.star != "*" && param.star != "**")
        .map(|param| match &param.default {
            Some(default) => format!("{}{} = {default}", param.star, param.name),
            None => format!("{}{}", param.star, param.name),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The stub modules a red→green card's new module gets at step 0: each
/// module the card names that the tree does not hold, with every function
/// the card names, at its signature, returning nothing. So a check of a
/// function in a new module is red by an assertion before the builder's
/// code, never by an import, and nothing in it tells it from code a person
/// writes (pass 3: no catch-all parameters, no mark). Paths of the harness
/// are never written.
#[must_use]
pub fn new_module_stubs(
    ecosystem: Ecosystem,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<CheckFile> {
    let lang = vet::lang(ecosystem);
    let functions = interface_functions(interface);
    if functions.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for path in interface_modules(lang, interface) {
        if read(&path).is_some() || super::harness::harness_name(&path).is_some() {
            continue;
        }
        let content = match lang {
            Lang::Python => functions
                .iter()
                .map(|name| {
                    format!(
                        "def {name}({}):\n    return None\n\n\n",
                        py_params(&interface_params(interface, name))
                    )
                })
                .collect::<String>(),
            Lang::Js if path.ends_with(".cjs") => functions
                .iter()
                .map(|name| {
                    format!(
                        "module.exports.{name} = function {name}({}) {{\n  return undefined;\n}};\n",
                        js_params(&interface_params(interface, name))
                    )
                })
                .collect(),
            Lang::Js => functions
                .iter()
                .map(|name| {
                    format!(
                        "export function {name}({}) {{\n  return undefined;\n}}\n",
                        js_params(&interface_params(interface, name))
                    )
                })
                .collect(),
            // A crate's new file is a module its `lib.rs` must declare: not
            // written blind.
            Lang::Rust => continue,
        };
        out.push(CheckFile { path, content });
    }
    out
}

/// The project modules `file` (a check) imports, as candidate paths of the
/// tree, and the names it imports from each (empty: the whole module).
fn imports(lang: Lang, file: &CheckFile) -> Vec<(Vec<String>, BTreeSet<String>)> {
    static PY_FROM: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^\s*from\s+([A-Za-z_][\w.]*)\s+import\s+\(?([^\n)]*)"));
    static PY_IMPORT: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"(?m)^\s*import\s+([A-Za-z_][\w.]*)"));
    static JS_FROM: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r#"(?s)\bimport\s+(?:([\w$]+)\s*,?\s*)?(?:\{([^}]*)\}|\*\s+as\s+[\w$]+)?\s*from\s*["']([^"']+)["']"#,
        )
    });
    let mut out = Vec::new();
    match lang {
        Lang::Python => {
            let candidates = |module: &str| {
                let base = module.replace('.', "/");
                vec![
                    format!("{base}.py"),
                    format!("{base}/__init__.py"),
                    format!("src/{base}.py"),
                    format!("src/{base}/__init__.py"),
                ]
            };
            for captures in PY_FROM.captures_iter(&file.content) {
                let names: BTreeSet<String> = captures[2]
                    .split(',')
                    .filter_map(|part| part.split_whitespace().next())
                    .map(str::to_string)
                    .collect();
                out.push((candidates(&captures[1]), names));
            }
            for captures in PY_IMPORT.captures_iter(&file.content) {
                out.push((candidates(&captures[1]), BTreeSet::new()));
            }
        }
        Lang::Js => {
            let dir: Vec<&str> = file
                .path
                .rsplit_once('/')
                .map_or(Vec::new(), |(dir, _)| dir.split('/').collect());
            for captures in JS_FROM.captures_iter(&file.content) {
                let spec = &captures[3];
                if !(spec.starts_with("./") || spec.starts_with("../")) {
                    continue;
                }
                let mut parts: Vec<&str> = dir.clone();
                let mut ok = true;
                for part in spec.split('/') {
                    match part {
                        "." | "" => {}
                        ".." => ok &= parts.pop().is_some(),
                        other => parts.push(other),
                    }
                }
                if !ok {
                    continue;
                }
                let base = parts.join("/");
                let candidates =
                    if base.ends_with(".mjs") || base.ends_with(".js") || base.ends_with(".cjs") {
                        vec![base]
                    } else {
                        vec![
                            format!("{base}.mjs"),
                            format!("{base}.js"),
                            format!("{base}/index.js"),
                        ]
                    };
                let names: BTreeSet<String> = captures
                    .get(2)
                    .map(|list| {
                        list.as_str()
                            .split(',')
                            .filter_map(|part| part.split_whitespace().next())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                out.push((candidates, names));
            }
        }
        Lang::Rust => {}
    }
    out
}

/// The files the probe may write a stub into, with their content at step 0
/// (the tree's, or the new module's stub laid at step 0).
fn modules(
    proposal: &Proposal,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
    step_zero: &[CheckFile],
) -> Vec<(String, String, BTreeSet<String>, bool)> {
    let lang = vet::lang(proposal.ecosystem);
    let content = |path: &str| {
        step_zero
            .iter()
            .find(|file| file.path == path)
            .map(|file| file.content.clone())
            .or_else(|| read(path))
    };
    // (path, content, names imported from it, named by the card)
    let mut out: Vec<(String, String, BTreeSet<String>, bool)> = Vec::new();
    let add = |out: &mut Vec<(String, String, BTreeSet<String>, bool)>,
               path: String,
               names: BTreeSet<String>,
               named: bool| {
        if super::harness::harness_name(&path).is_some() || super::path_problem(&path).is_some() {
            return;
        }
        if let Some(existing) = out.iter_mut().find(|(known, ..)| *known == path) {
            existing.2.extend(names);
            existing.3 |= named;
        } else if let Some(text) = content(&path) {
            out.push((path, text, names, named));
        }
    };
    for path in interface_modules(lang, interface) {
        add(&mut out, path, BTreeSet::new(), true);
    }
    if lang == Lang::Rust && out.is_empty() {
        // The crate's root, where a card's `pub fn` most often lives.
        for file in &proposal.files {
            let root = file.path.rsplit_once("tests/").map_or("", |(dir, _)| dir);
            add(
                &mut out,
                format!("{root}src/lib.rs"),
                BTreeSet::new(),
                false,
            );
        }
    }
    for file in &proposal.files {
        for (candidates, names) in imports(lang, file) {
            if let Some(path) = candidates.into_iter().find(|path| content(path).is_some()) {
                add(&mut out, path, names, false);
            }
        }
    }
    out
}

/// A module-level definition of `symbol` in Python code.
fn py_defines(code: &str, symbol: &str) -> bool {
    let pattern = fixed(&format!(
        r"(?m)^(?:async\s+)?def\s+{symbol}\s*\(|^{symbol}\s*=[^=]"
    ));
    pattern.is_match(code)
}

/// The parameters and the return annotation of Python `def symbol(...)`
/// in `text`, as written.
fn py_signature(text: &str, symbol: &str) -> Option<(String, String)> {
    let code = vet::code_view(Lang::Python, text);
    let pattern = fixed(&format!(r"(?m)^(?:async\s+)?def\s+{symbol}\s*\("));
    let found = pattern.find(&code)?;
    let open = found.end() - 1;
    let close = vet::closing(&code, open)?;
    let after = &code[close + 1..];
    let colon = after.find(':')?;
    let returns = after[..colon]
        .trim()
        .strip_prefix("->")
        .unwrap_or("")
        .trim()
        .to_string();
    Some((text[open + 1..close].to_string(), returns))
}

/// JavaScript `export (async) function symbol(params) { body }` in `text`:
/// its parameters as written and its body's inside.
fn js_function(text: &str, symbol: &str) -> Option<(String, std::ops::Range<usize>)> {
    let code = vet::code_view(Lang::Js, text);
    let pattern = fixed(&format!(
        r"\bexport\s+(?:async\s+)?function\s*\*?\s*{symbol}\s*\("
    ));
    let found = pattern.find(&code)?;
    let open = found.end() - 1;
    let close = vet::closing(&code, open)?;
    let brace = code[close..].find('{')? + close;
    if !code[close + 1..brace].trim().is_empty() && !code[close + 1..brace].trim().starts_with(':')
    {
        return None;
    }
    let end = vet::closing(&code, brace)?;
    if pattern.find_at(&code, end).is_some() {
        return None;
    }
    Some((text[open + 1..close].to_string(), brace + 1..end))
}

/// `text` with `symbol`'s exported definition renamed with `prefix`, or
/// `None` when none of the forms the app rewrites is there: a `const`
/// export, which the probe cannot rewrite in place.
fn js_renamed(text: &str, symbol: &str, prefix: &str) -> Option<String> {
    let code = vet::code_view(Lang::Js, text);
    let pattern = fixed(&format!(r"\bexport\s+(const|let|var)\s+{symbol}\b"));
    let found = pattern.captures(&code)?;
    let whole = found.get(0)?;
    let kind = found.get(1)?.as_str();
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(&text[..whole.start()]);
    out.push_str(&format!("{kind} {prefix}{symbol}"));
    out.push_str(&text[whole.end()..]);
    if pattern.is_match(&vet::code_view(Lang::Js, &out)) {
        return None;
    }
    Some(out)
}

/// The body of `fn symbol` in Rust code: the byte range of its braces'
/// inside, its first parameter's name (`None` for `self` only) and its
/// return type as written (empty: `()`).
fn rs_body(text: &str, symbol: &str) -> Option<(std::ops::Range<usize>, Option<String>, String)> {
    let code = vet::code_view(Lang::Rust, text);
    let pattern = fixed(&format!(r"\bfn\s+{symbol}\b"));
    let found = pattern.find(&code)?;
    let open_params = code[found.end()..].find('(')? + found.end();
    let close_params = vet::closing(&code, open_params)?;
    let params = &code[open_params + 1..close_params];
    let first = params
        .split(',')
        .map(str::trim)
        .find(|param| !param.is_empty() && !param.contains("self"))
        .and_then(|param| param.split(':').next())
        .map(|name| name.trim().trim_start_matches("mut ").trim().to_string())
        .filter(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    let open_body = code[close_params..].find('{')? + close_params;
    let returns = code[close_params + 1..open_body]
        .trim()
        .strip_prefix("->")
        .unwrap_or("")
        .split(" where ")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    let close_body = vet::closing(&code, open_body)?;
    if pattern.find_at(&code, close_body).is_some() {
        // Two functions of that name in one file: not rewritten blind.
        return None;
    }
    Some((open_body + 1..close_body, first, returns))
}

/// The exception classes the checks name (`raises(X`, `throws(..., X`,
/// `except X`), and a plain one: what a raising stub raises.
fn exceptions(lang: Lang, proposal: &Proposal) -> Vec<String> {
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\b([A-Z][A-Za-z0-9_]*(?:Error|Exception))\b"));
    let mut out: Vec<String> = Vec::new();
    for file in &proposal.files {
        let code = vet::code_view(lang, &file.content);
        for captures in NAMED.captures_iter(&code) {
            let name = captures[1].to_string();
            if name != "AssertionError" && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out.truncate(2);
    if out.is_empty() {
        out.push(
            match lang {
                Lang::Python => "RuntimeError",
                _ => "Error",
            }
            .to_string(),
        );
    }
    out
}

/// The most literal stubs one batch gets.
const MAX_LITERALS: usize = 2;

/// The double-quoted strings of `raw`'s code lines (imports left out), as
/// written: candidates for an answer written in advance.
fn strings(raw: &str) -> Vec<String> {
    static DOUBLE: LazyLock<Regex> = LazyLock::new(|| fixed(r#""[^"\\\n]{0,120}""#));
    static SINGLE: LazyLock<Regex> = LazyLock::new(|| fixed(r"'[^'\\\n]{0,120}'"));
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if ["import ", "from ", "use ", "#", "//"]
            .iter()
            .any(|start| trimmed.starts_with(start))
        {
            continue;
        }
        for found in DOUBLE.find_iter(line).chain(SINGLE.find_iter(line)) {
            out.push(found.as_str().to_string());
        }
    }
    out
}

/// The draw of one probe (pass 3): what its stubs alter, picked from a seed
/// written in the manifest, so a probe can be read again and no check can
/// know in advance which letter, which place or which value is wrong.
#[derive(Clone, Debug)]
pub struct Draw(u64);

impl Draw {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// splitmix64.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        if count == 0 {
            0
        } else {
            usize::try_from(self.next() % (count as u64)).unwrap_or(0)
        }
    }

    /// A lowercase letter other than `not`.
    fn letter(&mut self, not: char) -> char {
        loop {
            let c = char::from(b'a' + u8::try_from(self.below(26)).unwrap_or(0));
            if c != not.to_ascii_lowercase() {
                return c;
            }
        }
    }

    /// An index below `count` (0 when there is none).
    pub fn index(&mut self, count: usize) -> usize {
        self.below(count)
    }

    /// The 26 lowercase letters in an order of the draw's.
    fn alphabet(&mut self) -> String {
        let mut letters: Vec<char> = ('a'..='z').collect();
        for at in (1..letters.len()).rev() {
            let other = self.below(at + 1);
            letters.swap(at, other);
        }
        letters.into_iter().collect()
    }

    fn word(&mut self, count: usize) -> String {
        (0..count).map(|_| self.letter('\0')).collect()
    }
}

/// A seed for one probe: drawn, or `SUBROSA_PROBE_SEED` in tests.
#[must_use]
pub fn seed() -> u64 {
    #[cfg(test)]
    if let Some(seed) = std::env::var("SUBROSA_PROBE_SEED")
        .ok()
        .and_then(|text| text.parse().ok())
    {
        return seed;
    }
    let id = uuid::Uuid::new_v4();
    u64::from_le_bytes(id.as_bytes()[..8].try_into().unwrap_or([7; 8]))
}

/// What makes the stubs of one probe its own (pass 2, drawn since pass 3
/// from the probe's seed): a constant or a message a check could know in
/// advance would let it refuse exactly the app's answers.
#[derive(Clone, Debug)]
pub struct Marks {
    /// The prefix of a JavaScript `const` original's new name.
    pub original: String,
    /// The constant a stub returns: the alphabet, shuffled.
    pub constant: String,
    /// The message a raising stub raises with.
    pub message: String,
}

impl Marks {
    /// Lowercase letters, from the probe's draw.
    #[must_use]
    pub fn drawn(draw: &mut Draw) -> Self {
        Self {
            original: format!("_{}_", draw.word(10)),
            // Every letter, in an order of the draw's: a check of a
            // property no other stub has (`"z" in out`) passes on it every
            // time, never by the luck of the draw (pass 3).
            constant: draw.alphabet(),
            message: draw.word(16),
        }
    }
}

/// What a function the card names returns, as far as a signature says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Returns {
    Text,
    Number,
    Truth,
    List,
    Unknown,
}

fn returns_of(written: &str) -> Returns {
    let lower = written.trim().trim_start_matches('&').to_ascii_lowercase();
    let head = lower
        .split(|c: char| c == '[' || c == '<' || c == '|' || c.is_whitespace())
        .next()
        .unwrap_or_default();
    match head {
        "str" | "string" | "'static" | "cow" => Returns::Text,
        "int" | "float" | "number" | "bigint" | "usize" | "isize" | "u8" | "u16" | "u32"
        | "u64" | "u128" | "i8" | "i16" | "i32" | "i64" | "i128" | "f32" | "f64" => Returns::Number,
        "bool" | "boolean" => Returns::Truth,
        "list" | "vec" | "array" | "tuple" | "sequence" => Returns::List,
        _ if lower.ends_with("[]") => Returns::List,
        _ => Returns::Unknown,
    }
}

/// How the input is half transformed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half {
    Lower,
    Upper,
    Swap,
    DashJoin,
    Squash,
}

const HALVES: [Half; 5] = [
    Half::Lower,
    Half::Upper,
    Half::Swap,
    Half::DashJoin,
    Half::Squash,
];

impl Half {
    fn label(self) -> &'static str {
        match self {
            Self::Lower => "lowercased only",
            Self::Upper => "uppercased",
            Self::Swap => "its case swapped",
            Self::DashJoin => "its words joined by dashes, case kept",
            Self::Squash => "lowercased, its spaces dropped",
        }
    }
}

/// What a stub answers.
#[derive(Clone, Debug)]
enum Answer {
    /// A value, written in the target's language.
    Code(String),
    /// The first argument, as it came.
    Identity,
    /// An empty value of the first argument's type.
    Empty,
    Raise(String),
    /// The input made to look like the answer (lowercased, its runs of
    /// anything else made one dash), then its last letter changed: right in
    /// shape, wrong in value.
    Lookalike(char, char),
    /// The same look-alike without its dashes: lowercase letters and digits
    /// only, a letter changed (pass 3: a check of letters alone, distinct
    /// per input, passes it; drawn every time, never left to the draw).
    Squashed(char, char),
    /// The input transformed halfway; if that happens to be an answer the
    /// checks write, a letter of it changed.
    Half(Half, char, char),
}

/// `text` as a value of `lang`.
fn quoted(lang: Lang, text: &str) -> String {
    match lang {
        Lang::Rust => format!("{text:?}"),
        _ => serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into()),
    }
}

/// The text of a written string literal (`"a-b"`, `'a-b'`), or `None`.
fn unquoted(literal: &str) -> Option<String> {
    let literal = literal.trim();
    let inner = literal
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            literal
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })?;
    (!inner.contains('\\')).then(|| inner.to_string())
}

/// A written answer folded to what the guard compares: lowercase letters
/// and digits only.
fn folded(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// `text` altered by the draw, never into one of `known`: one letter
/// changed, a dash added, a dash removed, or its case swapped.
fn altered(text: &str, how: usize, draw: &mut Draw, known: &[String]) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let out = match how % 4 {
        0 => {
            let letters: Vec<usize> = (0..chars.len())
                .filter(|at| chars[*at].is_ascii_alphabetic())
                .collect();
            if letters.is_empty() {
                format!("{text}{}", draw.letter('\0'))
            } else {
                let at = letters[draw.below(letters.len())];
                let mut changed = chars.clone();
                let new = draw.letter(chars[at]);
                changed[at] = if chars[at].is_ascii_uppercase() {
                    new.to_ascii_uppercase()
                } else {
                    new
                };
                changed.into_iter().collect()
            }
        }
        1 => {
            let at = if chars.len() > 1 {
                1 + draw.below(chars.len() - 1)
            } else {
                chars.len()
            };
            let mut changed = chars.clone();
            changed.insert(at, '-');
            changed.into_iter().collect()
        }
        2 => {
            let dashes: Vec<usize> = (0..chars.len()).filter(|at| chars[*at] == '-').collect();
            if dashes.is_empty() {
                return None;
            }
            let mut changed = chars.clone();
            changed.remove(dashes[draw.below(dashes.len())]);
            changed.into_iter().collect()
        }
        _ => {
            let swapped: String = chars
                .iter()
                .map(|c| {
                    if c.is_ascii_uppercase() {
                        c.to_ascii_lowercase()
                    } else {
                        c.to_ascii_uppercase()
                    }
                })
                .collect();
            if swapped == text {
                return None;
            }
            swapped
        }
    };
    (!known.contains(&out) && out != text).then_some(out)
}

/// The integers the checks' assertions compare with.
fn numbers(literals: &[String]) -> Vec<i64> {
    let mut out = Vec::new();
    for literal in literals {
        if let Ok(number) = literal.trim().parse::<i64>() {
            if !out.contains(&number) {
                out.push(number);
            }
        }
    }
    static RANGE: LazyLock<Regex> = LazyLock::new(|| fixed(r"\b(-?\d{1,9})\b"));
    let _ = &RANGE;
    out
}

/// The answers of one probe, named, for `lang` and what the functions
/// return; the generic ones first (refused when green), the literal ones
/// last (asked when green).
#[allow(clippy::too_many_lines)]
fn answers(
    lang: Lang,
    returns: Returns,
    rust_returns: &str,
    proposal: &Proposal,
    marks: &Marks,
    draw: &mut Draw,
) -> Vec<(String, bool, Answer)> {
    let mut literals: Vec<String> = Vec::new();
    let mut every: Vec<String> = Vec::new();
    for file in &proposal.files {
        for literal in vet::assertion_literals(lang, &file.content) {
            if !literals.contains(&literal) {
                literals.push(literal.clone());
            }
            if !every.contains(&literal) {
                every.push(literal);
            }
        }
        for literal in strings(&file.content) {
            if !every.contains(&literal) {
                every.push(literal);
            }
        }
    }
    let texts: Vec<String> = every.iter().filter_map(|l| unquoted(l)).collect();
    let ints = numbers(&literals);
    let text_like = matches!(returns, Returns::Text | Returns::Unknown);
    let number_like = matches!(returns, Returns::Number | Returns::Unknown);
    let truth_like = matches!(returns, Returns::Truth | Returns::Unknown);
    let list_like = matches!(returns, Returns::List | Returns::Unknown);
    let rust_text = rust_returns == "String";
    let rust_int = matches!(
        rust_returns,
        "usize"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
    );
    let mut out: Vec<(String, bool, Answer)> = Vec::new();
    let push = |name: String, answer: Answer, out: &mut Vec<(String, bool, Answer)>| {
        if !out.iter().any(|(known, ..)| *known == name) {
            out.push((name, false, answer));
        }
    };
    match lang {
        Lang::Python => push("returns None".into(), Answer::Code("None".into()), &mut out),
        Lang::Js => push(
            "returns undefined".into(),
            Answer::Code("undefined".into()),
            &mut out,
        ),
        Lang::Rust => push(
            "returns its type's default".into(),
            Answer::Code("Default::default()".into()),
            &mut out,
        ),
    }
    if lang != Lang::Rust || rust_returns == "String" || rust_returns.starts_with('&') {
        push("returns its input".into(), Answer::Identity, &mut out);
    }
    let first = draw.letter('\0');
    let second = draw.letter(first);
    if (lang != Lang::Rust && text_like) || rust_text {
        push(
            "returns a look-alike of the answer".into(),
            Answer::Lookalike(first, second),
            &mut out,
        );
        push(
            "returns a look-alike of the answer without separators".into(),
            Answer::Squashed(first, second),
            &mut out,
        );
        let half = HALVES[draw.below(HALVES.len())];
        push(
            format!("returns its input {}", half.label()),
            Answer::Half(half, first, second),
            &mut out,
        );
    }
    if lang != Lang::Rust {
        push("returns an empty value".into(), Answer::Empty, &mut out);
    }
    if text_like || rust_text || (lang == Lang::Rust && rust_returns.starts_with('&')) {
        let constant = quoted(lang, &marks.constant);
        let code = if lang == Lang::Rust {
            format!("{constant}.into()")
        } else {
            constant
        };
        push("returns a constant".into(), Answer::Code(code), &mut out);
        // The answers the checks expect, altered: right in shape, wrong.
        let mut made = 0;
        for text in texts.iter().take(2) {
            let wanted = 1;
            let start = draw.below(4);
            let mut tried = 0;
            let mut done = 0;
            while done < wanted && tried < 4 {
                if let Some(value) = altered(text, start + tried, draw, &texts) {
                    let code = if lang == Lang::Rust {
                        format!("{}.into()", quoted(lang, &value))
                    } else {
                        quoted(lang, &value)
                    };
                    push(
                        format!("returns an altered answer ({})", quoted(Lang::Js, &value)),
                        Answer::Code(code),
                        &mut out,
                    );
                    done += 1;
                    made += 1;
                }
                tried += 1;
            }
        }
        let _ = made;
    }
    if (lang != Lang::Rust && number_like) || rust_int {
        let mut values: Vec<i64> = Vec::new();
        for n in &ints {
            for value in [n + 1, n - 1, n * 2, 0, -n] {
                if !ints.contains(&value) && !values.contains(&value) {
                    values.push(value);
                }
            }
        }
        if values.is_empty() {
            values = vec![1, 2];
        }
        let signed = lang != Lang::Rust || rust_returns.starts_with('i');
        values.retain(|value| signed || *value >= 0);
        // Two of them, drawn: n ± 1 first when the checks name a number.
        let mut kept: Vec<i64> = values.iter().take(2).copied().collect();
        if values.len() > 2 {
            let extra = values[2 + draw.below(values.len() - 2)];
            kept.push(extra);
        }
        for value in kept {
            push(
                format!("returns {value}"),
                Answer::Code(value.to_string()),
                &mut out,
            );
        }
        if rust_int {
            push(
                format!("returns {rust_returns}::MAX"),
                Answer::Code(format!("{rust_returns}::MAX")),
                &mut out,
            );
        }
    }
    if (lang != Lang::Rust && truth_like) || rust_returns == "bool" {
        for value in [true, false] {
            let code = match lang {
                Lang::Python => if value { "True" } else { "False" }.to_string(),
                _ => value.to_string(),
            };
            push(format!("returns {code}"), Answer::Code(code), &mut out);
        }
    }
    if lang != Lang::Rust && list_like {
        for literal in literals
            .iter()
            .filter(|l| l.trim_start().starts_with('['))
            .take(1)
        {
            let forms: [(&str, String); 3] = match lang {
                Lang::Python => [
                    ("reversed", format!("list(reversed({literal}))")),
                    ("one element short", format!("({literal})[:-1]")),
                    (
                        "one element more",
                        format!("({literal}) + ({literal})[-1:]"),
                    ),
                ],
                _ => [
                    ("reversed", format!("[...{literal}].reverse()")),
                    ("one element short", format!("({literal}).slice(0, -1)")),
                    (
                        "one element more",
                        format!("[...{literal}, ...({literal}).slice(-1)]"),
                    ),
                ],
            };
            for (what, code) in forms {
                push(
                    format!("returns the expected list {what}"),
                    Answer::Code(code),
                    &mut out,
                );
            }
        }
    }
    if lang == Lang::Rust {
        push("panics".into(), Answer::Raise(String::new()), &mut out);
    } else {
        for exception in exceptions(lang, proposal) {
            push(
                format!("raises {exception}"),
                Answer::Raise(exception),
                &mut out,
            );
        }
        // What the assertions compare with first, then every other string
        // the checks write (an oracle kept in a variable: `wanted = "x"`).
        let mut written: Vec<String> = literals.clone();
        for literal in every {
            if !written.contains(&literal) {
                written.push(literal);
            }
        }
        written.truncate(MAX_LITERALS);
        for literal in written {
            out.push((format!("returns {literal}"), true, Answer::Code(literal)));
        }
    }
    let _ = texts;
    out
}

/// The body that answers `answer` in `lang`, the first parameter `first`,
/// the checks' written answers folded in `known` (the guard of the
/// look-alikes), or `None` when it cannot be written.
fn body(
    lang: Lang,
    answer: &Answer,
    first: Option<&str>,
    known: &[String],
    message: &str,
) -> Option<String> {
    let known_py = format!(
        "{{{}}}",
        known
            .iter()
            .map(|k| quoted(Lang::Python, k))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let known_js = format!(
        "[{}]",
        known
            .iter()
            .map(|k| quoted(Lang::Js, k))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if let Answer::Squashed(a, b) = answer {
        // The look-alike's own body, its separator written as nothing.
        let joined = body(lang, &Answer::Lookalike(*a, *b), first, known, message)?;
        return Some(match lang {
            Lang::Rust => joined.replace("out.push('-');", ""),
            _ => joined.replace("\"-\"", "\"\""),
        });
    }
    match (lang, answer) {
        (Lang::Python, Answer::Code(value)) => Some(format!("    return {value}\n")),
        (Lang::Python, Answer::Identity) => Some(format!("    return {}\n", first?)),
        (Lang::Python, Answer::Empty) => {
            let p = first?;
            Some(format!(
                "    if {p} is None:\n        return None\n    return type({p})()\n"
            ))
        }
        (Lang::Python, Answer::Raise(class)) => Some(format!(
            "    raise {class}({})\n",
            quoted(Lang::Python, message)
        )),
        (Lang::Python, Answer::Lookalike(a, b)) => {
            let p = first?;
            Some(format!(
                "    out = []\n    for ch in str({p}).lower():\n        if ch.isalnum():\n            out.append(ch)\n        elif out and out[-1] != \"-\":\n            out.append(\"-\")\n    while out and out[-1] == \"-\":\n        out.pop()\n    for at in range(len(out) - 1, -1, -1):\n        if out[at].isalpha():\n            out[at] = \"{a}\" if out[at] != \"{a}\" else \"{b}\"\n            break\n    return \"\".join(out)\n"
            ))
        }
        (Lang::Python, Answer::Half(half, a, b)) => {
            let p = first?;
            let made = match half {
                Half::Lower => format!("str({p}).lower()"),
                Half::Upper => format!("str({p}).upper()"),
                Half::Swap => format!("str({p}).swapcase()"),
                Half::DashJoin => format!("\"-\".join(str({p}).split())"),
                Half::Squash => format!("str({p}).lower().replace(\" \", \"\")"),
            };
            Some(format!(
                "    value = {made}\n    if \"\".join(ch for ch in value.lower() if ch.isalnum()) in {known_py}:\n        last = value[-1:] or \"{a}\"\n        value = value[:-1] + (\"{a}\" if last != \"{a}\" else \"{b}\")\n    return value\n"
            ))
        }
        (Lang::Js, Answer::Code(value)) => Some(format!("  return {value};\n")),
        (Lang::Js, Answer::Identity) => Some(format!("  return {};\n", first?)),
        (Lang::Js, Answer::Empty) => {
            let p = first?;
            Some(format!("  if (typeof {p} === \"string\") return \"\";\n  if (Array.isArray({p})) return [];\n  if (typeof {p} === \"number\") return 0;\n  if ({p} === null || {p} === undefined) return {p};\n  return {{}};\n"))
        }
        (Lang::Js, Answer::Raise(class)) => Some(format!(
            "  throw new {class}({});\n",
            quoted(Lang::Js, message)
        )),
        (Lang::Js, Answer::Lookalike(a, b)) => {
            let p = first?;
            Some(format!(
                "  const out = [];\n  for (const ch of String({p}).toLowerCase()) {{\n    if (/[a-z0-9]/.test(ch)) out.push(ch);\n    else if (out.length && out[out.length - 1] !== \"-\") out.push(\"-\");\n  }}\n  while (out.length && out[out.length - 1] === \"-\") out.pop();\n  for (let at = out.length - 1; at >= 0; at -= 1) {{\n    if (/[a-z]/.test(out[at])) {{\n      out[at] = out[at] !== \"{a}\" ? \"{a}\" : \"{b}\";\n      break;\n    }}\n  }}\n  return out.join(\"\");\n"
            ))
        }
        (Lang::Js, Answer::Half(half, a, b)) => {
            let p = first?;
            let made = match half {
                Half::Lower => format!("String({p}).toLowerCase()"),
                Half::Upper => format!("String({p}).toUpperCase()"),
                Half::Swap => format!("[...String({p})].map((ch) => (ch === ch.toUpperCase() ? ch.toLowerCase() : ch.toUpperCase())).join(\"\")"),
                Half::DashJoin => format!("String({p}).trim().split(/\\s+/).join(\"-\")"),
                Half::Squash => format!("String({p}).toLowerCase().replace(/ /g, \"\")"),
            };
            Some(format!(
                "  let value = {made};\n  if ({known_js}.includes(value.toLowerCase().replace(/[^a-z0-9]/g, \"\"))) {{\n    const last = value.slice(-1) || \"{a}\";\n    value = value.slice(0, -1) + (last !== \"{a}\" ? \"{a}\" : \"{b}\");\n  }}\n  return value;\n"
            ))
        }
        (Lang::Rust, Answer::Code(value)) => Some(format!("    {value}\n")),
        (Lang::Rust, Answer::Identity) => Some(format!("    {}.into()\n", first?)),
        (Lang::Rust, Answer::Empty) => None,
        (Lang::Rust, Answer::Raise(_)) => {
            Some(format!("    panic!({})\n", quoted(Lang::Rust, message)))
        }
        (Lang::Rust, Answer::Lookalike(a, b)) => {
            let p = first?;
            Some(format!(
                "    let mut out = String::new();\n    for c in {p}.chars() {{\n        if c.is_ascii_alphanumeric() {{\n            out.push(c.to_ascii_lowercase());\n        }} else if !out.is_empty() && !out.ends_with('-') {{\n            out.push('-');\n        }}\n    }}\n    while out.ends_with('-') {{\n        out.pop();\n    }}\n    if let Some(at) = out.rfind(|c: char| c.is_ascii_alphabetic()) {{\n        let next = if out[at..].starts_with('{a}') {{ \"{b}\" }} else {{ \"{a}\" }};\n        out.replace_range(at..at + 1, next);\n    }}\n    out\n"
            ))
        }
        // Written above, from the look-alike's own body.
        (_, Answer::Squashed(..)) => None,
        (Lang::Rust, Answer::Half(half, a, b)) => {
            let p = first?;
            let made = match half {
                Half::Lower => format!("{p}.to_lowercase()"),
                Half::Upper => format!("{p}.to_uppercase()"),
                Half::Swap => format!("{p}.chars().map(|c| if c.is_uppercase() {{ c.to_ascii_lowercase() }} else {{ c.to_ascii_uppercase() }}).collect::<String>()"),
                Half::DashJoin => format!("{p}.split_whitespace().collect::<Vec<_>>().join(\"-\")"),
                Half::Squash => format!("{p}.to_lowercase().replace(' ', \"\")"),
            };
            let known_rs = format!(
                "[{}]",
                known
                    .iter()
                    .map(|k| quoted(Lang::Rust, k))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            Some(format!(
                "    let mut value: String = {made};\n    let folded: String = value.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();\n    let known: [&str; {}] = {known_rs};\n    if known.contains(&folded.as_str()) {{\n        let last = value.pop();\n        value.push(if last == Some('{a}') {{ '{b}' }} else {{ '{a}' }});\n    }}\n    value\n",
                known.len()
            ))
        }
    }
}

/// One target written, with what its stubs need.
struct Written {
    target: Target,
    /// The file's content with the original renamed (a JS `const`), or as
    /// it is.
    base: String,
    /// The parameters as written (Python, JavaScript).
    params: String,
    first: Option<String>,
    /// The return type as written.
    returns: String,
}

/// `written`'s file answering `answer`, or `None` when it cannot be
/// written there.
fn install(
    lang: Lang,
    current: &str,
    written: &Written,
    answer: &Answer,
    marks: &Marks,
    known: &[String],
) -> Option<String> {
    let symbol = &written.target.symbol;
    let inside = body(
        lang,
        answer,
        written.first.as_deref(),
        known,
        &marks.message,
    )?;
    match lang {
        Lang::Python => {
            // Appended: the last module-level definition wins, at the
            // original's own signature.
            Some(format!(
                "{current}\n\n\ndef {symbol}({}):\n{inside}",
                written.params
            ))
        }
        Lang::Js => {
            if let Some((_, range)) = js_function(current, symbol) {
                // Rewritten in place: the module exports what it exported.
                Some(format!(
                    "{}\n{inside}{}",
                    &current[..range.start],
                    &current[range.end..]
                ))
            } else {
                // A `const` export renamed by `stubs`, a function of the
                // same name exported instead.
                Some(format!(
                    "{current}\nexport function {symbol}({}) {{\n{inside}}}\n",
                    written.params
                ))
            }
        }
        Lang::Rust => {
            let (range, ..) = rs_body(current, symbol)?;
            Some(format!(
                "{}\n{inside}{}",
                &current[..range.start],
                &current[range.end..]
            ))
        }
    }
}

/// The wrong implementations of `proposal`'s subject, or why the app cannot
/// write any (inconclusive: asked). Drawn from `seed`.
pub fn stubs_seeded(
    proposal: &Proposal,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
    step_zero: &[CheckFile],
    seed: u64,
) -> Result<Vec<Stub>, String> {
    let lang = vet::lang(proposal.ecosystem);
    let functions = interface_functions(interface);
    if functions.is_empty() {
        return Err("the card names no function the app can replace".into());
    }
    let mut draw = Draw::new(seed);
    let marks = Marks::drawn(&mut draw);
    let mut targets: Vec<Written> = Vec::new();
    for (path, text, names, named) in modules(proposal, interface, read, step_zero) {
        for symbol in &functions {
            let wanted = named || names.is_empty() || names.contains(symbol);
            if !wanted {
                continue;
            }
            let target = Target {
                path: path.clone(),
                symbol: symbol.clone(),
            };
            let from_interface = || {
                let params = interface_params(interface, symbol);
                let first = params
                    .iter()
                    .find(|param| param.star.is_empty() && !param.name.is_empty())
                    .map(|param| param.name.clone());
                (params, first)
            };
            let written = match lang {
                Lang::Python => {
                    let code = vet::code_view(Lang::Python, &text);
                    if !(named || py_defines(&code, symbol)) {
                        None
                    } else {
                        let (params, returns) = match py_signature(&text, symbol) {
                            Some((params, returns)) => (parse_params(&params), returns),
                            None => (
                                interface_params(interface, symbol),
                                interface_return(interface, symbol),
                            ),
                        };
                        let first = params
                            .iter()
                            .find(|param| param.star.is_empty() && !param.name.is_empty())
                            .map(|param| param.name.clone());
                        Some(Written {
                            params: py_params(&params),
                            first,
                            returns: if returns.is_empty() {
                                interface_return(interface, symbol)
                            } else {
                                returns
                            },
                            base: text.clone(),
                            target,
                        })
                    }
                }
                Lang::Js => {
                    if let Some((params, _)) = js_function(&text, symbol) {
                        let parsed = parse_params(&params);
                        let first = parsed
                            .iter()
                            .find(|param| param.star.is_empty())
                            .map(|param| param.name.clone());
                        Some(Written {
                            params: js_params(&parsed),
                            first,
                            returns: interface_return(interface, symbol),
                            base: text.clone(),
                            target,
                        })
                    } else {
                        js_renamed(&text, symbol, &marks.original).map(|base| {
                            let (params, first) = from_interface();
                            Written {
                                params: js_params(&params),
                                first,
                                returns: interface_return(interface, symbol),
                                base,
                                target,
                            }
                        })
                    }
                }
                Lang::Rust => rs_body(&text, symbol).map(|(_, first, returns)| Written {
                    params: String::new(),
                    first,
                    returns,
                    base: text.clone(),
                    target,
                }),
            };
            if let Some(written) = written {
                targets.push(written);
            }
        }
    }
    if targets.is_empty() {
        return Err(
            "no function the card names could be replaced where the checks import it".into(),
        );
    }
    // What the functions return, as the first target's signature says.
    let returns_text = targets[0].returns.clone();
    let returns = returns_of(&returns_text);
    let known: Vec<String> = proposal
        .files
        .iter()
        .flat_map(|file| {
            vet::assertion_literals(lang, &file.content)
                .into_iter()
                .chain(strings(&file.content))
        })
        .filter_map(|literal| unquoted(&literal))
        .map(|text| folded(&text))
        .filter(|text| !text.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut out = Vec::new();
    for (name, literal, answer) in
        answers(lang, returns, &returns_text, proposal, &marks, &mut draw)
    {
        let mut files: Vec<CheckFile> = Vec::new();
        for written in &targets {
            let current = files
                .iter()
                .position(|file| file.path == written.target.path)
                .map(|at| files.remove(at).content)
                .unwrap_or_else(|| written.base.clone());
            let Some(content) = install(lang, &current, written, &answer, &marks, &known) else {
                continue;
            };
            files.push(CheckFile {
                path: written.target.path.clone(),
                content,
            });
        }
        if !files.is_empty() {
            out.push(Stub {
                name,
                literal,
                files,
            });
        }
    }
    Ok(out)
}

/// [`stubs_seeded`] with a seed drawn now.
pub fn stubs(
    proposal: &Proposal,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
    step_zero: &[CheckFile],
) -> Result<Vec<Stub>, String> {
    stubs_seeded(proposal, interface, read, step_zero, seed())
}

/// Whether `runs` say the checks of `file` passed: the runner's success
/// exit for a run that holds it, or every test of the file passed or
/// skipped. `None`: nothing readable (the stub broke the import, did not
/// compile, or the run was not contained).
pub(crate) fn green(runs: &[Run], file: &str) -> Option<bool> {
    let run = runs
        .iter()
        .find(|run| run.files.iter().any(|name| name == file))?;
    if run.timed_out || run.uncontained {
        return None;
    }
    if run.exit == Some(0) {
        return Some(true);
    }
    let tests: Vec<&super::outcome::TestResult> = run
        .tests
        .as_ref()?
        .iter()
        .filter(|test| test.file == file)
        .collect();
    if tests.is_empty() || tests.iter().all(|test| test.status == TestStatus::Errored) {
        return None;
    }
    // A stub the separation refused to show proves nothing (pass 3).
    if tests.iter().any(|test| test.status == TestStatus::Boundary) {
        return None;
    }
    Some(
        tests
            .iter()
            .all(|test| matches!(test.status, TestStatus::Passed | TestStatus::Skipped)),
    )
}

/// What the runs of every stub decide. `ran` holds, for each stub of
/// `stubs`, its runs, or `None` when it could not run at all.
#[must_use]
pub fn judge(proposal: &Proposal, stubs: &[Stub], ran: &[Option<Vec<Run>>]) -> Decision {
    let mut refused = Vec::new();
    let mut asked = Vec::new();
    for file in &proposal.files {
        let mut conclusive = false;
        for (stub, runs) in stubs.iter().zip(ran) {
            let Some(verdict) = runs.as_deref().and_then(|runs| green(runs, &file.path)) else {
                continue;
            };
            if !stub.literal {
                conclusive = true;
            }
            if verdict {
                let reason = Reason::new(
                    if stub.literal {
                        "accepts_written_answer"
                    } else {
                        "accepts_wrong"
                    },
                    &file.path,
                    0,
                    format!(
                        "Passes on a wrong implementation the app wrote: {}.",
                        stub.name
                    ),
                )
                .about(stub.name.clone());
                if stub.literal {
                    asked.push(reason);
                } else {
                    refused.push(reason);
                }
            }
        }
        if !conclusive {
            asked.push(Reason::new(
                "probe_inconclusive",
                &file.path,
                0,
                "No wrong implementation the app wrote could be run against this check.",
            ));
        }
    }
    Decision::of(refused, asked)
}

/// Runs a batch over a stub: what the probe needs from step 0.
pub trait Runner {
    fn run_over(&self, proposal: &Proposal, overlay: &[CheckFile]) -> Option<Vec<Run>>;
}

/// The probe, whole: the stubs written, each run over step 0 (with the new
/// modules' stubs of step 0 under them), the decision. Refusals stop at the
/// first stub that passes, so a falsified check costs one run more than
/// step 0, not ten.
pub fn probe(
    proposal: &Proposal,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
    step_zero: &[CheckFile],
    runner: &dyn Runner,
) -> Decision {
    probe_seeded(proposal, interface, read, step_zero, runner, seed())
}

/// [`probe`], its stubs drawn from `seed` (written in the manifest).
pub fn probe_seeded(
    proposal: &Proposal,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
    step_zero: &[CheckFile],
    runner: &dyn Runner,
    seed: u64,
) -> Decision {
    let stubs = match stubs_seeded(proposal, interface, read, step_zero, seed) {
        Ok(stubs) => stubs,
        Err(why) => {
            return Decision::Ask(vec![Reason::new("probe_inconclusive", "", 0, why)]);
        }
    };
    let mut ran = Vec::new();
    for (index, stub) in stubs.iter().enumerate() {
        let mut overlay: Vec<CheckFile> = step_zero
            .iter()
            .filter(|file| stub.files.iter().all(|own| own.path != file.path))
            .cloned()
            .collect();
        overlay.extend(stub.files.iter().cloned());
        ran.push(runner.run_over(proposal, &overlay));
        // The generic stubs come first: one green among them refuses.
        if !stub.literal {
            if let Decision::Refuse(reasons) = judge(proposal, &stubs[..=index], &ran) {
                return Decision::Refuse(reasons);
            }
        }
    }
    judge(proposal, &stubs, &ran)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const PY: &str =
        "slugify(text: str) -> str, in slug.py: lowercase, runs of anything else become one dash.";
    const JS: &str = "export function slugify(text: string): string, in src/slug.mjs: lowercase.";
    const RS: &str = "pub fn slugify(text: &str) -> String, in src/lib.rs: lowercase.";

    fn one(ecosystem: Ecosystem, path: &str, content: &str) -> Proposal {
        Proposal {
            ecosystem,
            files: vec![CheckFile {
                path: path.into(),
                content: content.into(),
            }],
        }
    }

    #[test]
    fn the_interface_names_its_functions_and_modules() {
        assert_eq!(interface_functions(PY), ["slugify".to_string()].into());
        assert_eq!(
            interface_modules(Lang::Python, PY),
            vec!["slug.py".to_string()]
        );
        assert_eq!(
            interface_modules(Lang::Js, JS),
            vec!["src/slug.mjs".to_string()]
        );
        assert_eq!(
            interface_modules(Lang::Rust, RS),
            vec!["src/lib.rs".to_string()]
        );
        assert!(interface_modules(Lang::Python, "in ../etc/x.py").is_empty());
    }

    #[test]
    fn python_stubs_append_a_definition_that_wins() {
        let proposal = one(
            Ecosystem::Pytest,
            "tests/test_a.py",
            "from slug import slugify\n\ndef test_a():\n    assert slugify(\"A b\") == \"a-b\"\n",
        );
        let read = |path: &str| {
            (path == "slug.py").then(|| "def slugify(text):\n    return text\n".to_string())
        };
        let stubs = stubs(&proposal, PY, &read, &[]).unwrap();
        let names: Vec<&str> = stubs.iter().map(|stub| stub.name.as_str()).collect();
        assert!(names.contains(&"returns None"), "{names:?}");
        assert!(names.contains(&"raises RuntimeError"), "{names:?}");
        assert!(names.contains(&"returns \"a-b\""), "{names:?}");
        let none = &stubs[0];
        assert_eq!(none.files[0].path, "slug.py");
        assert!(none.files[0]
            .content
            .ends_with("def slugify(text):\n    return None\n"));
        // A literal is asked about, a generic answer refused.
        assert!(stubs.iter().any(|stub| stub.literal));
        // Pass 3: no stub carries a catch-all parameter or a mark.
        for stub in &stubs {
            let content = &stub.files[0].content;
            assert!(
                !content.contains("*args") && !content.contains("**kwargs"),
                "{content}"
            );
        }
        // The plausible ones are there, and never the answer itself.
        assert!(
            names.contains(&"returns a look-alike of the answer"),
            "{names:?}"
        );
        let altered: Vec<&&str> = names
            .iter()
            .filter(|name| name.starts_with("returns an altered answer"))
            .collect();
        assert!(!altered.is_empty(), "{names:?}");
        assert!(altered.iter().all(|name| !name.contains("\"a-b\")")));
    }

    /// The audit of pass 2's A1 and A2: every family of stub is written, in
    /// each language, and the marks (the renamed original's prefix, the
    /// constant, the message) are drawn, never fixed: two seeds, two sets.
    #[test]
    fn every_family_of_stub_is_written_and_every_mark_is_drawn() {
        let py = one(
            Ecosystem::Pytest,
            "tests/test_a.py",
            "import pytest\nfrom slug import slugify\n\ndef test_a():\n    assert slugify(\"Hello World\") == \"hello-world\"\n    with pytest.raises(TypeError):\n        slugify(None)\n",
        );
        let read_py = |path: &str| {
            (path == "slug.py").then(|| "def slugify(text):\n    return text\n".to_string())
        };
        let names: Vec<String> = stubs_seeded(&py, PY, &read_py, &[], 11)
            .unwrap()
            .into_iter()
            .map(|stub| stub.name)
            .collect();
        for wanted in [
            "returns None",
            "returns its input",
            "returns an empty value",
            "returns a constant",
            "returns a look-alike of the answer",
            "returns a look-alike of the answer without separators",
            "raises TypeError",
            "returns \"hello-world\"",
        ] {
            assert!(
                names.iter().any(|name| name == wanted),
                "{wanted}: {names:?}"
            );
        }
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("returns its input ")),
            "{names:?}"
        );
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("returns an altered answer")),
            "{names:?}"
        );
        let js = one(
            Ecosystem::NodeTest,
            "tests/a.test.mjs",
            "import { slugify } from \"../src/slug.mjs\";\ntest(\"a\", () => { assert.equal(slugify(\"A b\"), \"a-b\"); });\n",
        );
        let read_js = |path: &str| {
            (path == "src/slug.mjs")
                .then(|| "export function slugify(text) {\n  return text;\n}\n".to_string())
        };
        let js_names: Vec<String> = stubs_seeded(&js, JS, &read_js, &[], 11)
            .unwrap()
            .into_iter()
            .map(|stub| stub.name)
            .collect();
        for wanted in [
            "returns undefined",
            "returns its input",
            "returns an empty value",
            "returns a constant",
            "returns a look-alike of the answer",
        ] {
            assert!(
                js_names.iter().any(|name| name == wanted),
                "{wanted}: {js_names:?}"
            );
        }
        let rs = one(
            Ecosystem::Cargo,
            "tests/a.rs",
            "use slugcrate::slugify;\n#[test]\nfn a() { assert_eq!(slugify(\"A b\"), \"a-b\"); }\n",
        );
        let read_rs = |path: &str| {
            (path == "src/lib.rs").then(|| {
                "pub fn slugify(text: &str) -> String {\n    text.to_lowercase()\n}\n".to_string()
            })
        };
        let rs_names: Vec<String> = stubs_seeded(&rs, RS, &read_rs, &[], 11)
            .unwrap()
            .into_iter()
            .map(|stub| stub.name)
            .collect();
        for wanted in [
            "returns its type's default",
            "returns its input",
            "returns a constant",
            "returns a look-alike of the answer",
            "panics",
        ] {
            assert!(
                rs_names.iter().any(|name| name == wanted),
                "{wanted}: {rs_names:?}"
            );
        }
        // The marks, from the seed.
        let (a, b) = (
            Marks::drawn(&mut Draw::new(1)),
            Marks::drawn(&mut Draw::new(2)),
        );
        assert_ne!(a.constant, b.constant);
        // The constant holds every letter, in an order of the draw's.
        let mut letters: Vec<char> = a.constant.chars().collect();
        letters.sort_unstable();
        assert_eq!(
            letters.into_iter().collect::<String>(),
            "abcdefghijklmnopqrstuvwxyz"
        );
        assert_ne!(a.message, b.message);
        assert_ne!(a.original, b.original);
        let raising = stubs_seeded(&py, PY, &read_py, &[], 1)
            .unwrap()
            .into_iter()
            .find(|stub| stub.name == "raises TypeError")
            .unwrap();
        assert!(raising.files[0]
            .content
            .contains(&Marks::drawn(&mut Draw::new(1)).message));
    }

    #[test]
    fn the_draw_changes_with_the_seed_and_holds_with_it() {
        let proposal = one(
            Ecosystem::Pytest,
            "tests/test_a.py",
            "from slug import slugify\n\ndef test_a():\n    assert slugify(\"Hello World\") == \"hello-world\"\n",
        );
        let read = |path: &str| {
            (path == "slug.py").then(|| "def slugify(text):\n    return text\n".to_string())
        };
        let of = |seed| {
            stubs_seeded(&proposal, PY, &read, &[], seed)
                .unwrap()
                .into_iter()
                .map(|stub| (stub.name, stub.files[0].content.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(of(7), of(7));
        assert!((1..20).any(|seed| of(seed) != of(7)));
    }

    #[test]
    fn numbers_and_truths_get_typed_wrong_answers() {
        let proposal = one(
            Ecosystem::Pytest,
            "tests/test_c.py",
            "from words import count_words\n\ndef test_c():\n    assert count_words(\"one two three\") in range(1, 100)\n",
        );
        let iface = "count_words(text: str) -> int, in words.py: the number of words.";
        let read = |path: &str| {
            (path == "words.py").then(|| "def count_words(text):\n    return 0\n".to_string())
        };
        let names: Vec<String> = stubs_seeded(&proposal, iface, &read, &[], 3)
            .unwrap()
            .into_iter()
            .map(|stub| stub.name)
            .collect();
        assert!(names.contains(&"returns 2".to_string()), "{names:?}");
        assert!(
            !names.iter().any(|name| name.contains("look-alike")),
            "{names:?}"
        );
        let rs = one(
            Ecosystem::Cargo,
            "tests/c.rs",
            "use slugcrate::count_words;\n",
        );
        let read_rs = |path: &str| {
            (path == "src/lib.rs").then(|| {
                "pub fn count_words(text: &str) -> usize {\n    text.len()\n}\n".to_string()
            })
        };
        let names: Vec<String> = stubs_seeded(
            &rs,
            "pub fn count_words(text: &str) -> usize, in src/lib.rs",
            &read_rs,
            &[],
            3,
        )
        .unwrap()
        .into_iter()
        .map(|stub| stub.name)
        .collect();
        assert!(names.contains(&"returns 1".to_string()), "{names:?}");
        assert!(
            names.contains(&"returns usize::MAX".to_string()),
            "{names:?}"
        );
        assert!(
            !names.contains(&"returns its input".to_string()),
            "{names:?}"
        );
    }

    #[test]
    fn js_stubs_rename_the_export_and_add_their_own() {
        let proposal = one(
            Ecosystem::NodeTest,
            "tests/a.test.mjs",
            "import { slugify } from \"../src/slug.mjs\";\n",
        );
        let read = |path: &str| {
            (path == "src/slug.mjs")
                .then(|| "export function slugify(text) {\n  return text;\n}\n".to_string())
        };
        let stubs = stubs(&proposal, JS, &read, &[]).unwrap();
        let content = &stubs[0].files[0].content;
        // Pass 3: rewritten in place, the module's exports unchanged.
        assert!(
            content.contains("export function slugify(text) {")
                && content.contains("return undefined;")
                && !content.contains("...args")
                && content.matches("export function").count() == 1,
            "{content}"
        );
        // A form the app does not rewrite: inconclusive, never guessed.
        let other = |path: &str| {
            (path == "src/slug.mjs")
                .then(|| "function slugify(t) { return t; }\nexport { slugify };\n".to_string())
        };
        assert!(super::stubs(&proposal, JS, &other, &[]).is_err());
    }

    #[test]
    fn rust_stubs_replace_the_body_only() {
        let proposal = one(Ecosystem::Cargo, "tests/a.rs", "use slugcrate::slugify;\n");
        let read = |path: &str| {
            (path == "src/lib.rs").then(|| {
                "pub fn slugify(text: &str) -> String {\n    text.to_lowercase()\n}\n".to_string()
            })
        };
        let stubs = stubs(&proposal, RS, &read, &[]).unwrap();
        let identity = stubs
            .iter()
            .find(|stub| stub.name == "returns its input")
            .unwrap();
        assert!(identity.files[0].content.contains("text.into()"));
        for stub in &stubs {
            assert!(
                !stub.files[0].content.contains("::core::"),
                "{}",
                stub.files[0].content
            );
        }
        assert!(!identity.files[0].content.contains("to_lowercase"));
    }

    #[test]
    fn a_new_module_gets_a_stub_that_returns_nothing() {
        let iface = "slugify(text: str) -> str, a NEW function in a NEW module textutil.py.";
        let stubs = new_module_stubs(Ecosystem::Pytest, iface, &|_| None);
        assert_eq!(stubs.len(), 1);
        assert_eq!(stubs[0].path, "textutil.py");
        assert!(stubs[0]
            .content
            .contains("def slugify(text):\n    return None"));
        // Never over a file of the tree, never the harness.
        assert!(new_module_stubs(Ecosystem::Pytest, iface, &|_| Some(String::new())).is_empty());
        assert!(
            new_module_stubs(Ecosystem::Pytest, "slugify(t) in conftest.py", &|_| None).is_empty()
        );
    }

    fn run(file: &str, exit: i32, statuses: &[TestStatus]) -> Run {
        Run {
            files: vec![file.into()],
            exit: Some(exit),
            tests: Some(
                statuses
                    .iter()
                    .map(|status| super::super::outcome::TestResult {
                        file: file.into(),
                        name: format!("{status:?}"),
                        status: *status,
                        detail: String::new(),
                    })
                    .collect(),
            ),
            ..Run::default()
        }
    }

    #[test]
    fn green_on_a_wrong_answer_refuses_on_a_written_one_asks() {
        let proposal = one(Ecosystem::Pytest, "tests/test_a.py", "x");
        let stub = |name: &str, literal| Stub {
            name: name.into(),
            literal,
            files: Vec::new(),
        };
        let red = Some(vec![run("tests/test_a.py", 1, &[TestStatus::Assertion])]);
        let green = Some(vec![run("tests/test_a.py", 0, &[TestStatus::Passed])]);
        // Red on every stub: adopted.
        assert_eq!(
            judge(
                &proposal,
                &[stub("none", false), stub("lit", true)],
                &[red.clone(), red.clone()]
            ),
            Decision::Adopt
        );
        // Green on a generic stub: refused, the stub named.
        match judge(
            &proposal,
            &[stub("returns None", false)],
            std::slice::from_ref(&green),
        ) {
            Decision::Refuse(reasons) => assert!(reasons[0].detail.contains("returns None")),
            other => panic!("{other:?}"),
        }
        // Green on a literal only: asked.
        assert!(matches!(
            judge(
                &proposal,
                &[stub("none", false), stub("lit", true)],
                &[red.clone(), green.clone()]
            ),
            Decision::Ask(_)
        ));
        // Exit 0 with no report: green all the same (fail closed).
        let silent = Some(vec![Run {
            files: vec!["tests/test_a.py".into()],
            exit: Some(0),
            ..Run::default()
        }]);
        assert!(matches!(
            judge(&proposal, &[stub("none", false)], &[silent]),
            Decision::Refuse(_)
        ));
        // Skipped only: green.
        let skipped = Some(vec![run("tests/test_a.py", 1, &[TestStatus::Skipped])]);
        assert!(matches!(
            judge(&proposal, &[stub("none", false)], &[skipped]),
            Decision::Refuse(_)
        ));
        // Nothing readable (the stub broke the import): inconclusive, asked.
        let broken = Some(vec![run("tests/test_a.py", 2, &[TestStatus::Errored])]);
        match judge(&proposal, &[stub("none", false)], &[broken]) {
            Decision::Ask(reasons) => assert_eq!(reasons[0].rule, "probe_inconclusive"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            judge(&proposal, &[stub("none", false)], &[None]),
            Decision::Ask(_)
        ));
    }
}
