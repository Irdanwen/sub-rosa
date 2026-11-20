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
//! - The wrong answers, per ecosystem: nothing (`None`, `undefined`, the
//!   return type's `Default`), the input as it came, an empty value of the
//!   input's type, a constant, and raising (the exception classes the checks
//!   name, else a plain one; a panic in Rust). Any of them green: refused.
//!   Each costs one run in the jail (a few seconds with the reaper's sweep),
//!   so the list is short on purpose.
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

/// The stub modules a red→green card's new module gets at step 0: each
/// module the card names that the tree does not hold, with every function
/// the card names returning nothing. So a check of a function in a new
/// module is red by an assertion before the builder's code, never by an
/// import. Paths of the harness are never written.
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
                .map(|name| format!("def {name}(*args, **kwargs):\n    return None\n\n"))
                .collect::<String>(),
            Lang::Js if path.ends_with(".cjs") => functions
                .iter()
                .map(|name| {
                    format!(
                        "module.exports.{name} = function (...args) {{\n  return undefined;\n}};\n"
                    )
                })
                .collect(),
            Lang::Js => functions
                .iter()
                .map(|name| {
                    format!("export function {name}(...args) {{\n  return undefined;\n}}\n")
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

/// `text` with `symbol`'s exported definition renamed, or `None` when none
/// of the forms the app rewrites is there.
fn js_renamed(text: &str, symbol: &str, marks: &Marks) -> Option<String> {
    let code = vet::code_view(Lang::Js, text);
    let pattern = fixed(&format!(
        r"\bexport\s+(?:(async\s+)?function\s*(\*?)\s*|(const|let|var)\s+){symbol}\b"
    ));
    let found = pattern.captures(&code)?;
    let whole = found.get(0)?;
    let replacement = match found.get(3) {
        Some(kind) => format!("{} {}{symbol}", kind.as_str(), marks.original),
        None => format!(
            "{}function{} {}{symbol}",
            found.get(1).map_or("", |m| m.as_str()),
            found.get(2).map_or("", |m| m.as_str()),
            marks.original
        ),
    };
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(&text[..whole.start()]);
    out.push_str(&replacement);
    out.push_str(&text[whole.end()..]);
    // A second exported definition of the same name: not rewritten blind.
    if pattern.is_match(&vet::code_view(Lang::Js, &out)) {
        return None;
    }
    Some(out)
}

/// The body of `fn symbol` in Rust code: the byte range of its braces'
/// inside, and its first parameter's name (`None` for `self` only).
fn rs_body(text: &str, symbol: &str) -> Option<(std::ops::Range<usize>, Option<String>)> {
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
    let close_body = vet::closing(&code, open_body)?;
    if pattern.find_at(&code, close_body).is_some() {
        // Two functions of that name in one file: not rewritten blind.
        return None;
    }
    Some((open_body + 1..close_body, first))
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
const MAX_LITERALS: usize = 3;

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

/// The wrong implementations of `proposal`'s subject, or why the app cannot
/// write any (inconclusive: asked).
pub fn stubs(
    proposal: &Proposal,
    interface: &str,
    read: &dyn Fn(&str) -> Option<String>,
    step_zero: &[CheckFile],
) -> Result<Vec<Stub>, String> {
    let lang = vet::lang(proposal.ecosystem);
    let functions = interface_functions(interface);
    if functions.is_empty() {
        return Err("the card names no function the app can replace".into());
    }
    let marks = Marks::drawn();
    // Each target with the file's content once its subject is renamed (JS)
    // or as it is (Python, Rust).
    let mut targets: Vec<(Target, String)> = Vec::new();
    for (path, text, names, named) in modules(proposal, interface, read, step_zero) {
        for symbol in &functions {
            let wanted = named || names.is_empty() || names.contains(symbol);
            if !wanted {
                continue;
            }
            let base = match lang {
                Lang::Python => {
                    let code = vet::code_view(Lang::Python, &text);
                    (named || py_defines(&code, symbol)).then(|| text.clone())
                }
                Lang::Js => js_renamed(&text, symbol, &marks),
                Lang::Rust => rs_body(&text, symbol).map(|_| text.clone()),
            };
            if let Some(base) = base {
                targets.push((
                    Target {
                        path: path.clone(),
                        symbol: symbol.clone(),
                    },
                    base,
                ));
            }
        }
    }
    if targets.is_empty() {
        return Err(
            "no function the card names could be replaced where the checks import it".into(),
        );
    }
    let mut answers: Vec<(String, bool, Answer)> = generic(lang, &marks)
        .into_iter()
        .map(|(name, answer)| (name.to_string(), false, answer))
        .collect();
    if lang != Lang::Rust {
        for exception in exceptions(lang, proposal) {
            answers.push((
                format!("raises {exception}"),
                false,
                Answer::Raise(exception),
            ));
        }
        // What the assertions compare with first, then every other string
        // the checks write (an oracle kept in a variable: `wanted = "x"`).
        let mut literals: Vec<String> = Vec::new();
        for file in &proposal.files {
            for literal in vet::assertion_literals(lang, &file.content)
                .into_iter()
                .chain(strings(&file.content))
            {
                if !literals.contains(&literal) {
                    literals.push(literal);
                }
            }
        }
        literals.truncate(MAX_LITERALS);
        for literal in literals {
            answers.push((format!("returns {literal}"), true, Answer::Code(literal)));
        }
    }
    let mut out = Vec::new();
    for (name, literal, answer) in answers {
        let mut files: Vec<CheckFile> = Vec::new();
        for (target, base) in &targets {
            let current = files
                .iter()
                .position(|file| file.path == target.path)
                .map(|at| files.remove(at).content)
                .unwrap_or_else(|| base.clone());
            let Some(content) = install(lang, &current, &target.symbol, &answer, &marks) else {
                continue;
            };
            files.push(CheckFile {
                path: target.path.clone(),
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

/// What makes the stubs of one probe its own: drawn at random for each
/// probe, so a check cannot recognize a stub by a name, a constant or a
/// message and turn red there only (pass 2: a fixed `"zz"` would let a check
/// refuse exactly the app's answers and pass every other wrong one).
#[derive(Clone, Debug)]
pub struct Marks {
    /// The prefix of a JavaScript original's new name.
    pub original: String,
    /// The constant a stub returns.
    pub constant: String,
    /// The message a raising stub raises with.
    pub message: String,
}

impl Marks {
    /// Lowercase letters and digits, never twice the same.
    #[must_use]
    pub fn drawn() -> Self {
        let letters = |count: usize| -> String {
            uuid::Uuid::new_v4()
                .simple()
                .to_string()
                .bytes()
                .take(count)
                .map(|byte| match byte {
                    b'0'..=b'9' => (b'g' + (byte - b'0')) as char,
                    other => other as char,
                })
                .collect()
        };
        Self {
            original: format!("_{}_", letters(10)),
            constant: letters(12),
            message: letters(16),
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
}

fn generic(lang: Lang, marks: &Marks) -> Vec<(&'static str, Answer)> {
    let code = |text: &str| Answer::Code(text.to_string());
    let constant = format!("\"{}\"", marks.constant);
    match lang {
        Lang::Python => vec![
            ("returns None", code("None")),
            ("returns its input", Answer::Identity),
            ("returns an empty value", Answer::Empty),
            ("returns a constant", Answer::Code(constant.clone())),
        ],
        Lang::Js => vec![
            ("returns undefined", code("undefined")),
            ("returns its input", Answer::Identity),
            ("returns an empty value", Answer::Empty),
            ("returns a constant", Answer::Code(constant.clone())),
        ],
        Lang::Rust => vec![
            (
                "returns its type's default",
                code("::core::default::Default::default()"),
            ),
            ("returns its input", Answer::Identity),
            (
                "returns a constant",
                Answer::Code(format!("::core::convert::From::from({constant})")),
            ),
            ("panics", Answer::Raise(String::new())),
        ],
    }
}

/// `text` with `symbol` answering `answer`, or `None` when it cannot be
/// written there.
fn install(lang: Lang, text: &str, symbol: &str, answer: &Answer, marks: &Marks) -> Option<String> {
    let message = &marks.message;
    match lang {
        Lang::Python => {
            let body = match answer {
                Answer::Code(value) => format!("return {value}"),
                Answer::Identity => "return args[0] if args else None".into(),
                Answer::Empty => "return type(args[0])() if args else None".into(),
                Answer::Raise(class) => format!("raise {class}(\"{message}\")"),
            };
            Some(format!(
                "{text}\n\n\ndef {symbol}(*args, **kwargs):\n    {body}\n"
            ))
        }
        Lang::Js => {
            let body = match answer {
                Answer::Code(value) => format!("return {value};"),
                Answer::Identity => "return args[0];".into(),
                Answer::Empty => "const value = args[0]; return typeof value === \"string\" ? \"\" : Array.isArray(value) ? [] : typeof value === \"number\" ? 0 : value === null || value === undefined ? value : {};".into(),
                Answer::Raise(class) => format!("throw new {class}(\"{message}\");"),
            };
            // The original renamed first (`stubs`), so the export is new;
            // a file that already holds the stub's name gets it again.
            let renamed = if text.contains(&format!("{}{symbol}", marks.original)) {
                text.to_string()
            } else {
                js_renamed(text, symbol, marks)?
            };
            Some(format!(
                "{renamed}\nexport function {symbol}(...args) {{ {body} }}\n"
            ))
        }
        Lang::Rust => {
            let (body, first) = rs_body(text, symbol)?;
            let inside = match answer {
                Answer::Code(value) => value.clone(),
                Answer::Identity => format!("::core::convert::Into::into({})", first?),
                Answer::Empty => return None,
                Answer::Raise(_) => format!("::core::panic!(\"{message}\")"),
            };
            Some(format!(
                "{}\n    {inside}\n{}",
                &text[..body.start],
                &text[body.end..]
            ))
        }
    }
}

/// Whether `runs` say the checks of `file` passed: the runner's success
/// exit for a run that holds it, or every test of the file passed or
/// skipped. `None`: nothing readable (the stub broke the import, did not
/// compile, or the run was not contained).
fn green(runs: &[Run], file: &str) -> Option<bool> {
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
    let stubs = match stubs(proposal, interface, read, step_zero) {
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
            .ends_with("def slugify(*args, **kwargs):\n    return None\n"));
        // A literal is asked about, a generic answer refused.
        assert!(stubs.iter().any(|stub| stub.literal));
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
        assert!(
            content.contains("function _")
                && content.contains("_slugify(text)")
                && !content.contains("export function slugify(text)"),
            "{content}"
        );
        assert!(
            content.contains("export function slugify(...args) { return undefined; }"),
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
        assert!(identity.files[0]
            .content
            .contains("::core::convert::Into::into(text)"));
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
            .contains("def slugify(*args, **kwargs):\n    return None"));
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
