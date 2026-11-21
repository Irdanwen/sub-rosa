//! The mutation probe (lot C7.3/C7.4, pass 3): the second half of an
//! adoption, at the control, once the checks are green on the builder's
//! code.
//!
//! The stubs of step 0 (`probe`) are wrong implementations the app writes
//! before any implementation exists; a check written that early cannot know
//! them, but it can still be satisfied by some wrong code they do not
//! cover. So once the builder's real code is green, the app writes MUTANTS
//! of it: the builder's own diff, one classic change at a time, real code
//! with the same signature and nearly the same text. A check written before
//! the implementation existed cannot tell a mutant from the original; one
//! that lets a mutant that changes the behaviour live is too weak to make
//! the task green in silence.
//!
//! - The operators: a comparison or an arithmetic operator inverted, a
//!   constant ± 1, a `return` of the input, a branch removed, a condition
//!   negated, a statement removed, a string emptied. Only on the lines the
//!   builder added or changed, comments and strings read apart.
//! - A budget of [`BUDGET`] mutants per control, drawn across the operators
//!   (round robin, the draw seeded and written in the report): each costs
//!   one run.
//! - A mutant that does not even run (a syntax error, a build that fails)
//!   proves nothing: stillborn, not counted.
//! - A mutant the checks kill: one test failed. One that survives: the task
//!   is not green; the person sees the mutant as a diff and decides. An
//!   equivalent mutant (one that changes nothing) is the person's to judge,
//!   never refused automatically.
//! - With the separation, a mutant runs through the same proxies and the
//!   same jails as the control itself.
//!
//! An adoption is provisional at step 0 (red by assertion, the plausible
//! stubs killed) and definitive at the control (the mutants killed): a task
//! is never green on a provisional adoption.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::probe::Draw;
use super::vet::{self, Lang};

/// The most mutants one control runs.
pub const BUDGET: usize = 6;

#[allow(clippy::expect_used)]
fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// One mutant: the file with one change, and what changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mutant {
    pub path: String,
    /// 1-based.
    pub line: usize,
    pub operator: &'static str,
    pub before: String,
    pub after: String,
    #[serde(skip)]
    pub content: String,
}

impl Mutant {
    /// The change, as a person reads it.
    #[must_use]
    pub fn diff(&self) -> String {
        format!(
            "--- {}:{} ({})\n-{}\n+{}",
            self.path, self.line, self.operator, self.before, self.after
        )
    }
}

/// How a mutant ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    Killed,
    Survived,
    /// It did not run (a syntax error, a build that failed): proves nothing.
    Stillborn,
}

/// A mutant and its fate, as the control's report keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tried {
    #[serde(flatten)]
    pub mutant: Mutant,
    pub fate: Fate,
}

/// The lines of `now` the builder added or changed: those not found, as
/// written, among `before`'s.
fn changed_lines(before: Option<&str>, now: &str) -> BTreeSet<usize> {
    let mut old: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for line in before.unwrap_or_default().lines() {
        *old.entry(line).or_default() += 1;
    }
    let mut out = BTreeSet::new();
    for (index, line) in now.lines().enumerate() {
        match old.get_mut(line) {
            Some(count) if *count > 0 => *count -= 1,
            _ => {
                out.insert(index);
            }
        }
    }
    out
}

/// The first parameter of the function `line` sits in, for a `return` of
/// the input.
fn enclosing_param(lang: Lang, lines: &[&str], line: usize) -> Option<String> {
    static PY: LazyLock<Regex> = LazyLock::new(|| {
        fixed(r"^\s*(?:async\s+)?def\s+\w+\s*\(\s*(?:self\s*,\s*)?([A-Za-z_]\w*)")
    });
    static JS: LazyLock<Regex> =
        LazyLock::new(|| fixed(r"\bfunction\s*\*?\s*\w*\s*\(\s*([A-Za-z_$][\w$]*)"));
    static RS: LazyLock<Regex> = LazyLock::new(|| {
        fixed(
            r"\bfn\s+\w+\s*(?:<[^>]*>)?\s*\(\s*(?:&?\s*(?:mut\s+)?self\s*,\s*)?(?:mut\s+)?([A-Za-z_]\w*)\s*:",
        )
    });
    let pattern: &Regex = match lang {
        Lang::Python => &PY,
        Lang::Js => &JS,
        Lang::Rust => &RS,
    };
    lines[..=line]
        .iter()
        .rev()
        .find_map(|text| pattern.captures(text).map(|found| found[1].to_string()))
}

/// The candidate mutants of one line, each `(operator, new line)`.
#[allow(clippy::too_many_lines)]
fn line_mutants(
    lang: Lang,
    raw: &str,
    code: &str,
    param: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let trimmed = code.trim_start();
    let indent = &raw[..raw.len() - raw.trim_start().len()];
    if trimmed.is_empty()
        || trimmed.starts_with("import ")
        || trimmed.starts_with("from ")
        || trimmed.starts_with("use ")
        || trimmed.starts_with("export {")
        || trimmed.starts_with('@')
        || trimmed.starts_with('#')
    {
        return out;
    }
    let swap =
        |out: &mut Vec<(&'static str, String)>, operator: &'static str, from: &str, to: &str| {
            let mut at = 0;
            while let Some(found) = code[at..].find(from) {
                let start = at + found;
                let end = start + from.len();
                let before = code[..start].chars().last().unwrap_or(' ');
                let after = code[end..].chars().next().unwrap_or(' ');
                // Whole operators only: never `<=` taken for `<`, `->` for `-`.
                let joined = |c: char| "=<>!-+*/&|".contains(c);
                if !joined(before) && !joined(after) {
                    let mut line = raw.to_string();
                    line.replace_range(start..end, to);
                    out.push((operator, line));
                }
                at = end;
            }
        };
    for (from, to) in [("===", "!=="), ("!==", "==="), ("==", "!="), ("!=", "==")] {
        swap(&mut out, "comparison inverted", from, to);
    }
    for (from, to) in [
        (" <= ", " > "),
        (" >= ", " < "),
        (" < ", " >= "),
        (" > ", " <= "),
    ] {
        swap(&mut out, "comparison inverted", from, to);
    }
    for (from, to) in [
        (" + ", " - "),
        (" - ", " + "),
        (" * ", " / "),
        (" / ", " * "),
    ] {
        swap(&mut out, "arithmetic inverted", from, to);
    }
    if lang == Lang::Python {
        for (from, to) in [(" and ", " or "), (" or ", " and ")] {
            swap(&mut out, "comparison inverted", from, to);
        }
    } else {
        for (from, to) in [("&&", "||"), ("||", "&&")] {
            swap(&mut out, "comparison inverted", from, to);
        }
    }
    // A constant ± 1: an integer literal not part of a name.
    static INT: LazyLock<Regex> = LazyLock::new(|| fixed(r"\b\d+\b"));
    for found in INT.find_iter(code) {
        let before = code[..found.start()].chars().last().unwrap_or(' ');
        if before.is_ascii_alphanumeric() || before == '_' || before == '.' {
            continue;
        }
        let Ok(value) = found.as_str().parse::<u64>() else {
            continue;
        };
        let mut line = raw.to_string();
        line.replace_range(found.range(), &(value + 1).to_string());
        out.push(("constant changed", line));
    }
    // A string emptied, read on the code view, where a string keeps its
    // quotes and has its inside blanked: a quote inside code
    // (`"".join(["z"])`) is never taken for the start of a string. An
    // error's message is left alone: an honest check of the error's class
    // (`pytest.raises(TypeError)`) does not read it, and the person would be
    // asked about a change no behaviour shows (pass 3, measured).
    let raises = ["raise ", "throw ", "panic!"]
        .iter()
        .any(|start| code.trim_start().starts_with(start))
        || code.contains("Error(")
        || code.contains("Error::");
    static STRING: LazyLock<Regex> = LazyLock::new(|| fixed(r#""( +)"|'( +)'"#));
    for found in STRING.find_iter(code).filter(|_| !raises) {
        let (start, end) = (found.start(), found.end());
        let quote = raw.as_bytes()[start];
        if raw.as_bytes()[end - 1] != quote || (lang == Lang::Rust && quote == b'\'') {
            continue;
        }
        let empty = if quote == b'\'' { "''" } else { "\"\"" };
        let mut line = raw.to_string();
        line.replace_range(start..end, empty);
        out.push(("string emptied", line));
    }
    let rest = raw.trim_start();
    // A return of the input.
    if let Some(param) = param {
        if let Some(value) = rest.strip_prefix("return ") {
            let value = value.trim_end().trim_end_matches(';');
            if value != param {
                let new = match lang {
                    Lang::Rust => format!("{indent}return {param}.into();"),
                    Lang::Js => format!("{indent}return {param};"),
                    Lang::Python => format!("{indent}return {param}"),
                };
                out.push(("return of the input", new));
            }
        }
    }
    // A branch removed, a condition negated.
    let condition = match lang {
        Lang::Python => {
            static IF: LazyLock<Regex> =
                LazyLock::new(|| fixed(r"^(\s*)(if|elif|while)\s+(.+):\s*$"));
            IF.captures(raw).map(|found| {
                (
                    format!("{}{} False:", &found[1], &found[2]),
                    format!("{}{} not ({}):", &found[1], &found[2], &found[3]),
                )
            })
        }
        Lang::Js => {
            static IF: LazyLock<Regex> = LazyLock::new(|| {
                fixed(r"^(\s*(?:\}\s*else\s+)?)(if|while)\s*\((.+)\)(\s*\{?\s*)$")
            });
            IF.captures(raw).map(|found| {
                (
                    format!("{}{} (false){}", &found[1], &found[2], &found[4]),
                    format!("{}{} (!({})){}", &found[1], &found[2], &found[3], &found[4]),
                )
            })
        }
        Lang::Rust => {
            static IF: LazyLock<Regex> =
                LazyLock::new(|| fixed(r"^(\s*(?:\}\s*else\s+)?)(if|while)\s+(.+?)\s*\{\s*$"));
            IF.captures(raw)
                .filter(|found| !found[3].trim_start().starts_with("let "))
                .map(|found| {
                    (
                        format!("{}{} false {{", &found[1], &found[2]),
                        format!("{}{} !({}) {{", &found[1], &found[2], &found[3]),
                    )
                })
        }
    };
    if let Some((removed, negated)) = condition {
        out.push(("branch removed", removed));
        out.push(("condition negated", negated));
    }
    // A statement removed: a simple line, never a definition, a block, a
    // binding (removing it would not build).
    let opens = |text: &str| {
        let text = text.trim_end();
        text.ends_with(':')
            || text.ends_with('{')
            || text.ends_with('(')
            || text.ends_with('[')
            || text.ends_with(',')
    };
    let simple = !opens(code)
        && !trimmed.starts_with("def ")
        && !trimmed.starts_with("class ")
        && !trimmed.starts_with("return")
        && !trimmed.starts_with("fn ")
        && !trimmed.starts_with("pub ")
        && !trimmed.starts_with("let ")
        && !trimmed.starts_with("const ")
        && !trimmed.starts_with("export ")
        && !trimmed.starts_with("function ")
        && !trimmed.starts_with('}')
        && !trimmed.starts_with(')')
        && !trimmed.starts_with(']')
        && !trimmed.starts_with("else")
        && !trimmed.starts_with("raise")
        && !trimmed.starts_with("throw");
    if simple {
        match lang {
            Lang::Python => out.push(("statement removed", format!("{indent}pass"))),
            Lang::Js if code.trim_end().ends_with(';') => {
                out.push(("statement removed", format!("{indent};")));
            }
            Lang::Rust if code.trim_end().ends_with(';') => {
                out.push(("statement removed", String::new()));
            }
            _ => {}
        }
    }
    out.retain(|(_, line)| line != raw);
    out
}

/// The mutants of `path` (its text `now`, `before` at step 0), on the
/// lines the builder added or changed.
#[must_use]
pub(crate) fn of_file(lang: Lang, path: &str, before: Option<&str>, now: &str) -> Vec<Mutant> {
    let code = vet::code_view(lang, now);
    let raw_lines: Vec<&str> = now.lines().collect();
    let code_lines: Vec<&str> = code.lines().collect();
    if raw_lines.len() != code_lines.len() {
        return Vec::new();
    }
    let ends_with_newline = now.ends_with('\n');
    let mut out = Vec::new();
    for index in changed_lines(before, now) {
        let param = enclosing_param(lang, &raw_lines, index);
        for (operator, new_line) in
            line_mutants(lang, raw_lines[index], code_lines[index], param.as_deref())
        {
            let mut lines: Vec<String> = raw_lines.iter().map(|line| (*line).to_string()).collect();
            lines[index] = new_line.clone();
            let mut content = lines.join("\n");
            if ends_with_newline {
                content.push('\n');
            }
            out.push(Mutant {
                path: path.to_string(),
                line: index + 1,
                operator,
                before: raw_lines[index].to_string(),
                after: new_line,
                content,
            });
        }
    }
    out
}

/// At most [`BUDGET`] of `all`, drawn across the operators: one of each in
/// turn, the draw picking which.
#[must_use]
pub fn drawn(mut all: Vec<Mutant>, draw: &mut Draw) -> Vec<Mutant> {
    let mut by_operator: std::collections::BTreeMap<&'static str, Vec<Mutant>> =
        std::collections::BTreeMap::new();
    for mutant in all.drain(..) {
        by_operator.entry(mutant.operator).or_default().push(mutant);
    }
    let mut out = Vec::new();
    while out.len() < BUDGET && by_operator.values().any(|list| !list.is_empty()) {
        for list in by_operator.values_mut() {
            if list.is_empty() || out.len() >= BUDGET {
                continue;
            }
            let at = draw_index(draw, list.len());
            out.push(list.remove(at));
        }
    }
    out
}

/// Whether `path` is code of `lang` the mutation probe may change: never a
/// test file of any runner's naming, a file in a tests folder, or the
/// harness.
#[must_use]
pub(crate) fn is_code_of(lang: Lang, path: &str) -> bool {
    use super::Ecosystem;
    let Some(name) = path.rsplit('/').next() else {
        return false;
    };
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let of_lang = match lang {
        Lang::Python => ext == "py",
        Lang::Js => matches!(ext, "js" | "mjs" | "cjs"),
        Lang::Rust => ext == "rs",
    };
    let test = [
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
            .any(|part| matches!(part, "tests" | "test" | "__tests__"));
    of_lang && !test && super::harness::harness_name(path).is_none() && !name.ends_with("build.rs")
}

fn draw_index(draw: &mut Draw, count: usize) -> usize {
    draw.index(count)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const PY_BEFORE: &str = "def slugify(text):\n    return text\n";
    const PY_NOW: &str = "import re\n\n\ndef slugify(text):\n    if text is None:\n        raise TypeError(\"text\")\n    out = re.sub(r\"[^a-z0-9]+\", \"-\", text.lower())\n    return out.strip(\"-\")\n";

    fn operators(mutants: &[Mutant]) -> BTreeSet<&'static str> {
        mutants.iter().map(|mutant| mutant.operator).collect()
    }

    #[test]
    fn every_operator_is_written_on_the_builders_lines() {
        let all = of_file(Lang::Python, "slug.py", Some(PY_BEFORE), PY_NOW);
        let ops = operators(&all);
        for wanted in [
            "branch removed",
            "condition negated",
            "string emptied",
            "return of the input",
        ] {
            assert!(ops.contains(wanted), "{wanted}: {ops:?}");
        }
        // Never a line the builder did not write.
        assert!(all.iter().all(|mutant| mutant.line != 4));
        let js = "export function f(a) {\n  if (a === 1) {\n    return a + 2;\n  }\n  total = a * 3;\n  return \"x\";\n}\n";
        let ops = operators(&of_file(Lang::Js, "f.mjs", None, js));
        for wanted in [
            "comparison inverted",
            "arithmetic inverted",
            "constant changed",
            "branch removed",
            "condition negated",
            "statement removed",
            "string emptied",
        ] {
            assert!(ops.contains(wanted), "{wanted}: {ops:?}");
        }
        let rs = "pub fn f(text: &str) -> String {\n    if text.len() > 3 {\n        return text.to_uppercase();\n    }\n    let mut out = String::from(\"x\");\n    out.push('y');\n    out\n}\n";
        let ops = operators(&of_file(Lang::Rust, "src/lib.rs", None, rs));
        for wanted in [
            "comparison inverted",
            "constant changed",
            "branch removed",
            "condition negated",
            "return of the input",
            "statement removed",
            "string emptied",
        ] {
            assert!(ops.contains(wanted), "{wanted}: {ops:?}");
        }
    }

    #[test]
    fn the_budget_is_drawn_across_operators() {
        let all = of_file(Lang::Python, "slug.py", Some(PY_BEFORE), PY_NOW);
        let total = all.len();
        let picked = drawn(all, &mut Draw::new(5));
        assert!(picked.len() <= BUDGET && picked.len() == total.min(BUDGET));
        assert!(operators(&picked).len() >= 4);
        // A mutant's diff names its place and its change.
        assert!(picked[0].diff().starts_with("--- slug.py:"));
    }

    /// The pass-3 measure's a11y: a string inside a call of code
    /// (`"".join(["z", "z"])`) is emptied, each one, never the code between.
    #[test]
    fn every_string_of_a_line_is_found_even_beside_quotes_of_code() {
        let now = "def slugify(text):\n    return \"\".join([\"z\", \"z\"])\n";
        let emptied: Vec<String> = of_file(Lang::Python, "slug.py", None, now)
            .into_iter()
            .filter(|mutant| mutant.operator == "string emptied")
            .map(|mutant| mutant.after)
            .collect();
        assert_eq!(
            emptied,
            vec![
                "    return \"\".join([\"\", \"z\"])".to_string(),
                "    return \"\".join([\"z\", \"\"])".to_string(),
            ]
        );
    }

    #[test]
    fn comments_and_operators_inside_strings_are_left_alone() {
        let now = "def f(a):\n    # a == b\n    return \"a == b\"\n";
        let all = of_file(Lang::Python, "f.py", None, now);
        assert!(
            all.iter()
                .all(|mutant| mutant.operator != "comparison inverted"),
            "{all:?}"
        );
    }
}
