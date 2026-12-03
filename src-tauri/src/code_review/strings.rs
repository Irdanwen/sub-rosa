//! Which lines of a changed file sit in a string literal that spans lines.
//!
//! The review by hunk may hide a change as "shape only" (a reindentation, a
//! space at the end of a line). That is true only when the change is
//! outside a string: inside a multi-line string literal (a Rust raw string,
//! a C++ raw string, a Java text block, a C# verbatim string) the
//! indentation, the trailing spaces and the blank lines are the CONTENT of
//! the string, and moving them changes what the program says. A hunk carries
//! a few lines of the file and cannot tell whether its first line sits in a
//! string that opened above it. The whole file can, and Rust holds both
//! sides when it writes the diff (`review::describe`).
//!
//! [`string_lines`] reads each side with a small lexer, by language family,
//! and returns, per side, the line ranges (1-based, both ends included) of
//! every string literal that spans lines, from the line where it opens to
//! the line where it closes. The webview refuses "shape only" to any hunk
//! whose changed lines touch one.
//!
//! **It fails closed.** `None` means "this app does not know": the language
//! has no lexer here, the file is too large, a side is not UTF-8, or the
//! lexer finished inside an open string or comment or met a quote it could
//! not close (so it cannot be trusted about the rest of the file). The
//! webview then never shows a hunk of that file as shape only.

use serde::Serialize;

/// A side longer than this is not read: the answer is "unknown".
pub(super) const MAX_LEX_BYTES: usize = 2 * 1024 * 1024;

/// The line ranges, per side, of the strings that span lines.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StringLines {
    pub old: Vec<(usize, usize)>,
    pub new: Vec<(usize, usize)>,
}

/// The language families this lexer reads, by the extensions the review
/// lets hide a reindentation (`LINE_LAYOUT_FREE` in `hunks.ts`). A language
/// that is not here is never shape only, which is the safe side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Rust,
    /// C and C++ (raw strings, backslash continuations).
    C,
    /// Java (text blocks).
    Java,
    /// C# (verbatim, interpolated and raw strings).
    CSharp,
    Css,
    /// JSON, comments allowed (`tsconfig.json`).
    Json,
}

/// Every extension this lexer reads. The webview's own list of languages
/// where layout is free must stay inside it (a test here, and one there).
pub(super) const LEXED_EXTENSIONS: &[&str] = &[
    "rs", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "java", "cs", "css", "json",
];

fn family_of(path: &str) -> Option<Family> {
    let base = path.rsplit('/').next().unwrap_or(path);
    let dot = base.rfind('.')?;
    if dot == 0 {
        return None;
    }
    Some(match base[dot + 1..].to_ascii_lowercase().as_str() {
        "rs" => Family::Rust,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => Family::C,
        "java" => Family::Java,
        "cs" => Family::CSharp,
        "css" => Family::Css,
        "json" => Family::Json,
        _ => return None,
    })
}

/// The multi-line strings of both sides of a change to `path`, or `None`
/// when any part of that cannot be known (see the module comment).
pub(super) fn string_lines(path: &str, old: &[u8], new: &[u8]) -> Option<StringLines> {
    let family = family_of(path)?;
    Some(StringLines {
        old: lex(family, old)?,
        new: lex(family, new)?,
    })
}

fn lex(family: Family, bytes: &[u8]) -> Option<Vec<(usize, usize)>> {
    if bytes.len() > MAX_LEX_BYTES || std::str::from_utf8(bytes).is_err() {
        return None;
    }
    if unmodeled(family, bytes) {
        return None;
    }
    Lexer::new(family, bytes).run()
}

/// A construct the lexer does not model, in a place that decides where a
/// string or a comment ends, makes the whole file unknown (fail closed).
/// Each family, by what its real lexer does that this one does not:
/// - all: a lone carriage return is a line break for some languages and
///   not for this lexer;
/// - Java: `\u0022` is decoded into a quote BEFORE lexing, so a file can
///   open or close a string with no visible quote; `\{` opens an embedded
///   expression of a string template, which may hold quotes;
/// - C and C++: the trigraph `??/` is a backslash; a backslash-newline
///   inside a token (not next to a blank) splices it (`/\<nl>/`, `R\<nl>"`);
///   an `#include <...>` header name is not lexed as code and may hold
///   `//`, `/*` or a quote;
/// - C#: the directives `#if`, `#elif` and `#else` skip code without
///   lexing it, so this lexer would read what the compiler never does;
///   NEL, LS and PS (U+0085, U+2028, U+2029) end a line comment;
/// - CSS: an unquoted `url(...)` is one token that may hold `/*`, and a
///   backslash outside a string escapes the next character, a quote too;
/// - Rust, JSON: nothing beyond the lexer's model.
fn unmodeled(family: Family, bytes: &[u8]) -> bool {
    let lone_cr = bytes
        .iter()
        .enumerate()
        .any(|(at, byte)| *byte == b'\r' && bytes.get(at + 1) != Some(&b'\n'));
    if lone_cr {
        return true;
    }
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
    match family {
        Family::Java => has(b"\\u") || has(b"\\{"),
        Family::C => has(b"??/") || splices_a_token(bytes) || odd_header_name(bytes),
        Family::CSharp => {
            has("\u{85}".as_bytes())
                || has("\u{2028}".as_bytes())
                || has("\u{2029}".as_bytes())
                || skips_code(bytes)
        }
        Family::Css => odd_url(bytes),
        Family::Rust | Family::Json => false,
    }
}

/// A backslash and a line break with a character that is not blank on both
/// sides of the break: the splice joins the two halves of one token.
fn splices_a_token(bytes: &[u8]) -> bool {
    bytes.iter().enumerate().any(|(at, byte)| {
        if *byte != b'\\' {
            return false;
        }
        let after = match (bytes.get(at + 1), bytes.get(at + 2)) {
            (Some(b'\n'), _) => at + 2,
            (Some(b'\r'), Some(b'\n')) => at + 3,
            _ => return false,
        };
        let before_blank = at == 0 || bytes[at - 1].is_ascii_whitespace();
        let after_blank = bytes
            .get(after)
            .is_none_or(|next| next.is_ascii_whitespace());
        !before_blank && !after_blank
    })
}

/// The lines of the text, with their first non-blank character on.
fn directives<'a>(bytes: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    bytes.split(|byte| *byte == b'\n').filter_map(|line| {
        let start = line.iter().position(|b| !matches!(b, b' ' | b'\t'))?;
        (line[start] == b'#').then(|| &line[start + 1..])
    })
}

fn directive_is(rest: &[u8], word: &[u8]) -> bool {
    let rest = rest.trim_ascii_start();
    rest.starts_with(word) && !rest.get(word.len()).is_some_and(|b| is_ident(*b))
}

/// An `#include <...>` (or `#import`) whose header name holds `//`, `/*` or
/// a quote.
fn odd_header_name(bytes: &[u8]) -> bool {
    directives(bytes).any(|rest| {
        let include = directive_is(rest, b"include")
            || directive_is(rest, b"include_next")
            || directive_is(rest, b"import");
        include
            && rest.iter().position(|b| *b == b'<').is_some_and(|open| {
                let name = &rest[open..];
                [&b"//"[..], b"/*", b"\"", b"'"]
                    .iter()
                    .any(|odd| name.windows(odd.len()).any(|w| w == *odd))
            })
    })
}

/// A C# conditional directive: code in a branch not taken is never lexed.
fn skips_code(bytes: &[u8]) -> bool {
    directives(bytes).any(|rest| {
        directive_is(rest, b"if") || directive_is(rest, b"elif") || directive_is(rest, b"else")
    })
}

/// A CSS `url(` whose content is not a quoted string and holds `/*`, or a
/// quote (an unquoted url is one token, whatever is inside).
fn odd_url(bytes: &[u8]) -> bool {
    let lower = bytes.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].windows(4).position(|w| w == b"url(") {
        let open = from + found + 4;
        let body = &bytes[open..];
        let start = body
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .unwrap_or(body.len());
        if !matches!(body.get(start), Some(b'"' | b'\'')) {
            let end = body.iter().position(|b| *b == b')').unwrap_or(body.len());
            let inside = &body[..end];
            if inside.windows(2).any(|w| w == b"/*")
                || inside.iter().any(|b| matches!(b, b'"' | b'\''))
            {
                return true;
            }
        }
        from = open;
    }
    false
}

/// Whether an interpolated string's text has a `{` that is not half of `{{`.
fn has_hole(text: &[u8]) -> bool {
    let mut at = 0;
    while at < text.len() {
        if text[at] == b'{' {
            if text.get(at + 1) == Some(&b'{') {
                at += 2;
                continue;
            }
            return true;
        }
        at += 1;
    }
    false
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

struct Lexer<'a> {
    family: Family,
    b: &'a [u8],
    /// Where each newline is, to turn a position into a line.
    newlines: Vec<usize>,
    i: usize,
    out: Vec<(usize, usize)>,
}

impl<'a> Lexer<'a> {
    fn new(family: Family, b: &'a [u8]) -> Self {
        let newlines = b
            .iter()
            .enumerate()
            .filter_map(|(at, byte)| (*byte == b'\n').then_some(at))
            .collect();
        Lexer {
            family,
            b,
            newlines,
            i: 0,
            out: Vec::new(),
        }
    }

    fn line_at(&self, position: usize) -> usize {
        self.newlines.partition_point(|&at| at < position) + 1
    }

    fn at(&self, position: usize) -> u8 {
        self.b.get(position).copied().unwrap_or(0)
    }

    fn starts_with(&self, position: usize, text: &[u8]) -> bool {
        self.b
            .get(position..)
            .is_some_and(|rest| rest.starts_with(text))
    }

    /// Notes a string from `start` to the byte before `end`.
    fn string(&mut self, start: usize, end: usize) {
        let (from, to) = (self.line_at(start), self.line_at(end.saturating_sub(1)));
        if to > from {
            self.out.push((from, to));
        }
    }

    fn run(mut self) -> Option<Vec<(usize, usize)>> {
        let n = self.b.len();
        while self.i < n {
            let c = self.b[self.i];
            let next = self.at(self.i + 1);
            let line_comments = self.family != Family::Css;
            if c == b'/' && next == b'/' && line_comments {
                self.line_comment();
            } else if c == b'/' && next == b'*' {
                self.block_comment()?;
            } else if c == b'"' {
                self.double_quote()?;
            } else if c == b'\'' {
                self.single_quote()?;
            } else if c == b'\\' && self.family == Family::Css {
                // An escape outside a string: the next character is no quote.
                return None;
            } else {
                self.i += 1;
            }
        }
        Some(self.out)
    }

    /// To the end of the line; in C a backslash before the break goes on.
    fn line_comment(&mut self) {
        let n = self.b.len();
        while self.i < n {
            if self.b[self.i] == b'\n' {
                let continued = self.family == Family::C
                    && self.i > 0
                    && (self.b[self.i - 1] == b'\\'
                        || (self.b[self.i - 1] == b'\r'
                            && self.at(self.i.wrapping_sub(2)) == b'\\'));
                if !continued {
                    return;
                }
            }
            self.i += 1;
        }
    }

    /// To its end; Rust's nest. An unterminated one is "unknown".
    fn block_comment(&mut self) -> Option<()> {
        let nests = self.family == Family::Rust;
        let n = self.b.len();
        let mut depth = 1;
        self.i += 2;
        while self.i < n {
            if self.starts_with(self.i, b"*/") {
                depth -= 1;
                self.i += 2;
                if depth == 0 {
                    return Some(());
                }
            } else if nests && self.starts_with(self.i, b"/*") {
                depth += 1;
                self.i += 2;
            } else {
                self.i += 1;
            }
        }
        None
    }

    /// An ordinary quoted string: backslash escapes, ends at the quote. A
    /// line break not escaped ends the line without a string: "unknown",
    /// except where the language allows strings across lines.
    fn quoted(&mut self, quote: u8, across_lines: bool) -> Option<()> {
        let n = self.b.len();
        let start = self.i;
        let mut at = self.i + 1;
        while at < n {
            match self.b[at] {
                b'\\' => at += 2,
                b'\n' if !across_lines => return None,
                c if c == quote => {
                    self.string(start, at + 1);
                    self.i = at + 1;
                    return Some(());
                }
                _ => at += 1,
            }
        }
        None
    }

    /// A string that ends at `closing` (found from `from`) with no escape.
    fn until(&mut self, start: usize, from: usize, closing: &[u8]) -> Option<()> {
        let found = self
            .b
            .get(from..)?
            .windows(closing.len())
            .position(|window| window == closing)?;
        let end = from + found + closing.len();
        self.string(start, end);
        self.i = end;
        Some(())
    }

    fn double_quote(&mut self) -> Option<()> {
        match self.family {
            Family::Rust => self.rust_string(),
            Family::C => self.c_string(),
            Family::Java => self.java_string(),
            Family::CSharp => self.csharp_string(),
            // A CSS string may continue on the next line after a backslash.
            Family::Css => self.quoted(b'"', false),
            Family::Json => self.quoted(b'"', false),
        }
    }

    fn single_quote(&mut self) -> Option<()> {
        match self.family {
            Family::Rust => {
                self.rust_char();
                Some(())
            }
            Family::C | Family::Java | Family::CSharp => {
                self.c_char();
                Some(())
            }
            Family::Css => self.quoted(b'\'', false),
            // JSON has no single-quoted string: an apostrophe is not one.
            Family::Json => {
                self.i += 1;
                Some(())
            }
        }
    }

    // ---- Rust

    fn rust_string(&mut self) -> Option<()> {
        let quote = self.i;
        // A raw string: `r"`, `r#"`, `br##"`, `cr#"`, the prefix a whole word.
        let mut hashes = 0;
        let mut j = quote;
        while j > 0 && self.b[j - 1] == b'#' {
            j -= 1;
            hashes += 1;
        }
        if j > 0 && self.b[j - 1] == b'r' {
            let mut start = j - 1;
            if start > 0 && matches!(self.b[start - 1], b'b' | b'c') {
                start -= 1;
            }
            if start == 0 || !is_ident(self.b[start - 1]) {
                let mut closing = vec![b'"'];
                closing.extend(std::iter::repeat_n(b'#', hashes));
                return self.until(start, quote + 1, &closing);
            }
        }
        self.quoted(b'"', true)
    }

    /// A character literal, or a lifetime (`'a`), which is not a string.
    fn rust_char(&mut self) {
        let n = self.b.len();
        let at = self.i + 1;
        if at >= n {
            self.i = n;
            return;
        }
        if self.b[at] == b'\\' {
            // `'\n'`, `'\''`, `'\u{1F600}'`: to the closing quote, on a line.
            let mut j = at + 2;
            while j < n && self.b[j] != b'\'' && self.b[j] != b'\n' {
                j += 1;
            }
            self.i = (j + 1).min(n);
            return;
        }
        let width = match self.b[at] {
            0xF0..=0xF7 => 4,
            0xE0..=0xEF => 3,
            0xC0..=0xDF => 2,
            _ => 1,
        };
        if self.at(at + width) == b'\'' && self.b[at] != b'\'' {
            self.i = at + width + 1;
        } else {
            // A lifetime or a label: only the apostrophe is consumed.
            self.i += 1;
        }
    }

    // ---- C and C++

    fn c_string(&mut self) -> Option<()> {
        let quote = self.i;
        // A raw string: `R"delim(` with an optional `u8`, `u`, `U` or `L`.
        if quote > 0 && self.b[quote - 1] == b'R' {
            let mut start = quote - 1;
            for prefix in [&b"u8"[..], b"u", b"U", b"L"] {
                if start >= prefix.len() && self.b[start - prefix.len()..start] == *prefix {
                    start -= prefix.len();
                    break;
                }
            }
            if start == 0 || !is_ident(self.b[start - 1]) {
                let open = self.b[quote + 1..]
                    .iter()
                    .take(17)
                    .position(|byte| *byte == b'(');
                if let Some(open) = open {
                    let delimiter = &self.b[quote + 1..quote + 1 + open];
                    let sane = delimiter
                        .iter()
                        .all(|byte| !matches!(byte, b' ' | b')' | b'\\' | b'\t' | b'\n' | b'"'));
                    if sane {
                        let mut closing = vec![b')'];
                        closing.extend_from_slice(delimiter);
                        closing.push(b'"');
                        return self.until(start, quote + 2 + open, &closing);
                    }
                }
            }
        }
        // An ordinary string: a backslash before the break continues it.
        self.quoted(b'"', false)
    }

    /// A character literal ends on its line. A quote inside a number
    /// (`1'000'000`) is a digit separator, and opens nothing.
    fn c_char(&mut self) {
        let n = self.b.len();
        if self.family == Family::C && self.is_digit_separator() {
            self.i += 1;
            return;
        }
        let mut at = self.i + 1;
        while at < n {
            match self.b[at] {
                b'\\' => at += 2,
                b'\n' => break,
                b'\'' => {
                    at += 1;
                    break;
                }
                _ => at += 1,
            }
        }
        self.i = at.min(n);
    }

    fn is_digit_separator(&self) -> bool {
        let mut start = self.i;
        while start > 0 && (is_ident(self.b[start - 1]) || self.b[start - 1] == b'.') {
            start -= 1;
        }
        start < self.i && self.b[start].is_ascii_digit() && is_ident(self.at(self.i + 1))
    }

    // ---- Java

    fn java_string(&mut self) -> Option<()> {
        if self.starts_with(self.i, b"\"\"\"") {
            // A text block: to the first `"""` that is not escaped.
            let n = self.b.len();
            let start = self.i;
            let mut at = self.i + 3;
            while at < n {
                if self.b[at] == b'\\' {
                    at += 2;
                } else if self.starts_with(at, b"\"\"\"") {
                    self.string(start, at + 3);
                    self.i = at + 3;
                    return Some(());
                } else {
                    at += 1;
                }
            }
            return None;
        }
        self.quoted(b'"', false)
    }

    // ---- C#

    /// A C# string, and unknown when it is interpolated and has a hole: an
    /// expression in `{ }` may hold quotes of its own, strings included, and
    /// this lexer does not follow them (`{{` is a brace, not a hole).
    fn csharp_string(&mut self) -> Option<()> {
        let quote = self.i;
        let interpolated = self.b[..quote]
            .iter()
            .rev()
            .take_while(|byte| matches!(byte, b'$' | b'@'))
            .any(|byte| *byte == b'$');
        let raw = self.starts_with(quote, b"\"\"\"");
        self.csharp_literal()?;
        let text = &self.b[quote..self.i];
        // A raw interpolated string opens a hole with as many braces as it
        // has `$` signs, so `{{` is no escape there: any brace is unknown.
        let hole = if raw {
            text.contains(&b'{')
        } else {
            has_hole(text)
        };
        if interpolated && hole {
            return None;
        }
        Some(())
    }

    fn csharp_literal(&mut self) -> Option<()> {
        let quote = self.i;
        // The prefix: `$`, `@`, `@$`, `$@`, or `$$`..: one word with the quote.
        let mut start = quote;
        let mut verbatim = false;
        while start > 0 && matches!(self.b[start - 1], b'$' | b'@') {
            start -= 1;
            verbatim |= self.b[start] == b'@';
        }
        // A raw string literal: three quotes or more, closed by as many.
        let mut run = 0;
        while self.at(quote + run) == b'"' {
            run += 1;
        }
        if run >= 3 {
            let closing = vec![b'"'; run];
            return self.until(start, quote + run, &closing);
        }
        if verbatim {
            // `""` is a quote inside it; a lone `"` ends it.
            let n = self.b.len();
            let mut at = quote + 1;
            while at < n {
                if self.b[at] == b'"' {
                    if self.at(at + 1) == b'"' {
                        at += 2;
                        continue;
                    }
                    self.string(start, at + 1);
                    self.i = at + 1;
                    return Some(());
                }
                at += 1;
            }
            return None;
        }
        self.quoted(b'"', false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(path: &str, text: &str) -> Option<Vec<(usize, usize)>> {
        string_lines(path, text.as_bytes(), text.as_bytes()).map(|both| both.new)
    }

    #[test]
    fn a_rust_raw_string_is_its_lines_from_opening_to_closing() {
        let text = "fn a() {\n    let s = r#\"\nx\n  y\n\"#;\n    f();\n}\n";
        assert_eq!(lines("a.rs", text), Some(vec![(2, 5)]));
    }

    #[test]
    fn a_rust_string_cut_by_a_backslash_spans_lines_and_a_plain_one_does_not() {
        assert_eq!(
            lines("a.rs", "let a = \"x\\\n  y\";\nlet b = \"z\";\n"),
            Some(vec![(1, 2)])
        );
    }

    #[test]
    fn rust_raw_strings_by_any_prefix_and_hash_count() {
        for opening in ["r\"", "br\"", "cr\"", "r##\"", "br#\""] {
            let hashes = opening.matches('#').count();
            let closing = format!("\"{}", "#".repeat(hashes));
            let text = format!("let s = {opening}\n  body\n{closing};\n");
            assert_eq!(lines("a.rs", &text), Some(vec![(1, 3)]), "{opening}");
        }
    }

    #[test]
    fn a_rust_raw_string_holds_quotes_and_shorter_hash_runs() {
        let text = "let s = r##\"\n\"# not yet\n\"##;\nlet t = 1;\n";
        assert_eq!(lines("a.rs", text), Some(vec![(1, 3)]));
    }

    #[test]
    fn a_word_ending_in_r_is_not_a_raw_string_prefix() {
        // `bar"..."` is not valid Rust; it must not read as `r"` either way.
        assert_eq!(lines("a.rs", "let s = bar\"x\ny\";\n"), Some(vec![(1, 2)]));
    }

    #[test]
    fn comments_and_chars_and_lifetimes_open_no_string() {
        let text = "// say \"hi\nfn f<'a>(x: &'a str) -> char {\n    /* \" /* nested \" */ \" */\n    '\"'\n}\n";
        assert_eq!(lines("a.rs", text), Some(vec![]));
        // The lifetime did not swallow the quote of a string after it.
        let text = "fn f<'a>(x: &'a str) { g(\"a\nb\"); }\n";
        assert_eq!(lines("a.rs", text), Some(vec![(1, 2)]));
        let text = "let a = '\\'';\nlet b = '\\u{1F600}';\nlet c = \"x\ny\";\n";
        assert_eq!(lines("a.rs", text), Some(vec![(3, 4)]));
    }

    #[test]
    fn a_cpp_raw_string_with_a_delimiter() {
        let text = "auto s = R\"py(\n    run(x)\n)py\";\nint x = 1;\n";
        assert_eq!(lines("a.cpp", text), Some(vec![(1, 3)]));
        let text = "auto s = u8R\"(\n  a\n)\";\n";
        assert_eq!(lines("a.cc", text), Some(vec![(1, 3)]));
    }

    #[test]
    fn c_strings_char_literals_and_digit_separators() {
        let text = "int a = 1'000'000;\nchar q = '\"';\nconst char* s = \"x\\\n  y\";\n";
        assert_eq!(lines("a.c", text), Some(vec![(3, 4)]));
        // A line comment continued by a backslash holds the next line too.
        let text = "// note \\\n  \"never a string\nint x;\n";
        assert_eq!(lines("a.h", text), Some(vec![]));
    }

    #[test]
    fn a_java_text_block() {
        let text = "class A {\n  String s = \"\"\"\n      {\n        \"k\": 1\n      }\n      \"\"\";\n}\n";
        assert_eq!(lines("A.java", text), Some(vec![(2, 6)]));
    }

    #[test]
    fn csharp_verbatim_interpolated_and_raw_strings() {
        let text = "var a = @\"x\n  \"\"q\"\"\n  y\";\nvar b = $@\"p\nq\";\nvar c = \"\"\"\n  raw \"quoted\"\n  \"\"\";\nvar d = \"one\";\n";
        assert_eq!(lines("a.cs", text), Some(vec![(1, 3), (4, 5), (6, 8)]));
    }

    #[test]
    fn css_and_json_have_no_string_across_lines_unless_cut_by_a_backslash() {
        assert_eq!(
            lines("a.css", "a::after { content: \"x\\\n y\"; }\n/* ' */\n"),
            Some(vec![(1, 2)])
        );
        assert_eq!(
            lines("a.json", "{\n  \"k\": \"v\", // it's\n  \"w\": 1\n}\n"),
            Some(vec![])
        );
    }

    #[test]
    fn mutation_survivors_of_the_first_campaign_are_pinned() {
        // A word ending in `r` is not a raw string prefix: its backslash-quote
        // is an escape, so the string closes at the last quote.
        assert_eq!(lines("a.rs", "let s = bar\"a\\\"b\";\n"), Some(vec![]));
        // A string cut at a line break reads as unknown, even when a later
        // quote would close it.
        assert_eq!(lines("a.c", "char* s = \"cut\nint x; g(\");\n"), None);
        // CSS has no line comments: `//` in a url opens nothing.
        assert_eq!(
            lines("a.css", "a { x: url(//h/a); y: \"p\\\n q\"; }\n"),
            Some(vec![(1, 2)])
        );
        // An escaped double quote in a char literal is not a string.
        assert_eq!(lines("a.rs", "let q = '\\\"';\nlet s = 1;\n"), Some(vec![]));
        // A digit separator does not swallow the string after it.
        assert_eq!(
            lines("a.c", "int a = 1'000; const char* s = \"a\\\n b\";\n"),
            Some(vec![(1, 2)])
        );
        assert_eq!(
            lines("a.cpp", "char c = L'a'; const char* s = \"p\\\n q\";\n"),
            Some(vec![(1, 2)])
        );
        // An escaped `"""` does not close a Java text block.
        assert_eq!(
            lines(
                "A.java",
                "String s = \"\"\"\n  a \\\"\"\" b\n  \"\"\";\nint x;\n"
            ),
            Some(vec![(1, 3)])
        );
        // An apostrophe outside a string is not one in JSON.
        assert_eq!(lines("a.json", "{ it's: 1 }\n"), Some(vec![]));
    }

    #[test]
    fn what_decides_where_a_string_ends_and_is_not_modeled_is_unknown() {
        // C#: an interpolated string with a hole may hold quotes of its own.
        assert_eq!(lines("a.cs", "var a = $\"x {f(\"q\")} y\";\n"), None);
        assert_eq!(lines("a.cs", "var a = $@\"x\n {g(\"\"q\"\")}\";\n"), None);
        assert_eq!(
            lines("a.cs", "var a = $\"\"\"\n x {f(\"q\")}\n \"\"\";\n"),
            None
        );
        // Doubled braces are text, and a plain string may hold a brace.
        assert_eq!(
            lines("a.cs", "var a = $@\"x\n {{y}}\";\n"),
            Some(vec![(1, 2)])
        );
        assert_eq!(
            lines("a.cs", "var a = @\"x\n {y}\";\nvar b = \"{z}\";\n"),
            Some(vec![(1, 2)])
        );
        assert_eq!(lines("a.cs", "var a = $\"{{{x}}}\";\n"), None);
        // Java: `\u0022` is a quote before the lexer runs.
        assert_eq!(
            lines("A.java", "String s = \"a\\u0022 + \\u0022b\";\n"),
            None
        );
        assert_eq!(lines("A.java", "String s = \"caf\\u00e9\";\n"), None);
        assert_eq!(lines("A.java", "String s = \"a\\\\b\";\n"), Some(vec![]));
        // C: the trigraph `??/` is a backslash.
        assert_eq!(lines("a.c", "// note ??/\n\"x\" is code\nint y;\n"), None);
        assert_eq!(lines("a.c", "int y = 1; // what??\n"), Some(vec![]));
        // The same bytes are fine in other languages.
        assert_eq!(
            lines("a.rs", "let s = \"a\\u{22}\"; // ??/\n"),
            Some(vec![])
        );
    }

    #[test]
    fn every_family_answers_unknown_for_what_it_does_not_model() {
        // C#: a raw interpolated string with `$$` opens a hole with `{{`.
        assert_eq!(
            lines(
                "a.cs",
                "var a = $$\"\"\"\n {{f(\"\"\"q\"\"\")}}\n \"\"\";\n"
            ),
            None
        );
        assert_eq!(lines("a.cs", "var a = $\"\"\"\n {{x}}\n \"\"\";\n"), None);
        assert_eq!(
            lines("a.cs", "var a = \"\"\"\n {x}\n \"\"\";\n"),
            Some(vec![(1, 3)])
        );
        // C#: code in a branch not taken is not lexed by the compiler.
        assert_eq!(
            lines(
                "a.cs",
                "#if DEBUG\nvar a = \"\"\"x\n#else\nvar a = 1;\n#endif\n"
            ),
            None
        );
        assert_eq!(lines("a.cs", "  # elif X\n"), None);
        assert_eq!(
            lines("a.cs", "#region iffy\nvar a = 1;\n#endregion\n"),
            Some(vec![])
        );
        assert_eq!(lines("a.cs", "// a\u{2028}\"x\"\n"), None);
        // A lone carriage return is a line break for some languages.
        for path in ["a.rs", "a.c", "A.java", "a.cs", "a.css", "a.json"] {
            assert_eq!(lines(path, "// a\r\"b\nint x;\n"), None, "{path}");
            assert!(lines(path, "int x;\r\nint y;\r\n").is_some(), "{path}");
        }
        // Java: a string template holds an embedded expression.
        assert_eq!(
            lines("A.java", "String s = STR.\"a \\{f(\"q\")}\";\n"),
            None
        );
        // C and C++: a splice inside a token, a header name with `/*`.
        assert_eq!(lines("a.c", "int a; /\\\n/ \"x\ny\"\n"), None);
        assert_eq!(lines("a.c", "int a = 1; \\\n  int b;\n"), Some(vec![]));
        assert_eq!(lines("a.c", "#define A(x) x + \\\n x\n"), Some(vec![]));
        assert_eq!(lines("a.c", "#include <a/*b>\n\"x\ny\"\n"), None);
        assert_eq!(
            lines("a.c", "#  include <sys/types.h>\n#include \"a.h\"\n"),
            Some(vec![])
        );
        assert_eq!(lines("a.c", "#include_next <a'b>\n"), None);
        assert_eq!(lines("a.c", "int x = a +\\\n  b;\n"), Some(vec![]));
        assert_eq!(lines("a.c", "int x = a \\\nb;\n"), Some(vec![]));
        assert_eq!(lines("a.c", "#import <a\"b>\n"), None);
        assert_eq!(lines("a.cs", "// a\u{85}\"x\"\n"), None);
        assert_eq!(lines("a.cs", "// a\u{2029}\"x\"\n"), None);
        assert_eq!(lines("a.cs", "#if X\n"), None);
        assert_eq!(lines("a.cs", "#else\n"), None);
        assert_eq!(lines("a.cs", "#iffy\n#elsewhere\n"), Some(vec![]));
        assert_eq!(lines("a.css", "a { b: URL(x/*y) }\n"), None);
        assert_eq!(lines("a.c", "int a; /\\\n/ \"x\\\n y\";\n"), None);
        assert_eq!(lines("a.c", "#import <a/*b>\nint x; /* c */\n"), None);
        assert_eq!(lines("a.css", "a { b: URL(x/*y) } /* c */\n"), None);
        assert_eq!(lines("a.css", ".a\\\" { x: 1 } /* \" */\n"), None);
        // CSS: an unquoted url is one token, and a backslash escapes.
        assert_eq!(lines("a.css", "a { b: url(x/*y) } /* c */\n"), None);
        assert_eq!(
            lines("a.css", "a { b: url( \"x\" ) ; c: URL(x/y.png) }\n"),
            Some(vec![])
        );
        assert_eq!(lines("a.css", ".a\\\"b { c: d }\n\"x\"\n"), None);
        assert_eq!(lines("a.css", "a { b: url(it's) }\n"), None);
    }

    #[test]
    fn what_cannot_be_read_is_unknown_not_empty() {
        // A language without a lexer here.
        for path in [
            "a.py", "a.ts", "a.sh", "a.yaml", "a.go", "Makefile", "a", ".rs",
        ] {
            assert_eq!(lines(path, "x = 1\n"), None, "{path}");
        }
        // A string or a comment that never closes.
        assert_eq!(lines("a.rs", "let s = r#\"never closed\n"), None);
        assert_eq!(lines("a.rs", "let s = \"never closed\n"), None);
        assert_eq!(lines("a.c", "/* never closed\n"), None);
        assert_eq!(lines("a.c", "char* s = \"cut\nint x;\n"), None);
        assert_eq!(lines("a.java", "String s = \"\"\"\nnever\n"), None);
        assert_eq!(lines("a.cs", "var s = @\"never\n"), None);
        // Not UTF-8, and too large.
        assert_eq!(
            string_lines("a.rs", b"fn a() {}\n", &[0xff, 0xfe, b'\n']),
            None
        );
        let big = vec![b'\n'; MAX_LEX_BYTES + 1];
        assert_eq!(string_lines("a.rs", b"", &big), None);
        assert!(string_lines("a.rs", b"", &big[..MAX_LEX_BYTES]).is_some());
    }

    #[test]
    fn each_side_is_read_on_its_own_and_an_empty_side_has_no_string() {
        let both = string_lines("a.rs", b"", b"let s = \"a\nb\";\n").unwrap();
        assert_eq!(both.old, vec![]);
        assert_eq!(both.new, vec![(1, 2)]);
    }

    #[test]
    fn every_language_the_review_lets_reindent_has_a_lexer() {
        // `LINE_LAYOUT_FREE` in `src/lib/code/hunks.ts`: rs c h cc cpp cxx
        // hpp hh java cs css json. A language added there without a lexer
        // here is never shape only (it comes back `None`), but this list
        // is how the two stay the same.
        let ts = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../src/lib/code/hunks.ts"
        ))
        .expect("the review's source is in the repository");
        let start = ts.find("const LINE_LAYOUT_FREE").expect("the free list");
        let block = &ts[start..ts[start..].find("};").map(|end| start + end).unwrap()];
        let mut listed: Vec<&str> = block
            .lines()
            .skip(1)
            .filter_map(|line| line.trim().split(':').next())
            .filter(|key| !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric()))
            .collect();
        listed.sort_unstable();
        let mut lexed = LEXED_EXTENSIONS.to_vec();
        lexed.sort_unstable();
        assert_eq!(listed, lexed);
        for extension in LEXED_EXTENSIONS {
            assert!(
                family_of(&format!("a.{extension}")).is_some(),
                "{extension} has no family"
            );
        }
    }
}

#[cfg(test)]
mod change_tests {
    use super::super::review::{describe, ChangeStatus};

    /// The three cases of the review of 2026-12-02 (point 4), each a real
    /// file with a string opened above the changed line.
    #[test]
    fn a_change_inside_a_string_carries_the_string_to_the_review() {
        let cases: [(&str, &str, &str); 3] = [
            (
                "src/embed.rs",
                "const PY: &str = r#\"\nimport os\nif ok:\n        run(x)\nprint(1)\n\"#;\nfn f() {}\n",
                "const PY: &str = r#\"\nimport os\nif ok:\n    run(x)\nprint(1)\n\"#;\nfn f() {}\n",
            ),
            (
                "src/embed.rs",
                "const J: &str = r#\"\n{\n    \"k\": \"v\",\n    \"w\": 1\n}\n\"#;\n",
                "const J: &str = r#\"\n{\n  \"k\": \"v\",\n    \"w\": 1\n}\n\"#;\n",
            ),
            (
                "src/embed.rs",
                "fn a() {}\nlet s = \"abc;\ndef\";\n",
                "fn a() {}\nlet s = \"abc;  \ndef\";\n",
            ),
        ];
        for (path, old, new) in cases {
            let change = describe(
                path,
                ChangeStatus::Modified,
                old.as_bytes(),
                new.as_bytes(),
                true,
            );
            let strings = change.multiline_strings.expect("a Rust file is read");
            let changed = old
                .lines()
                .zip(new.lines())
                .position(|(a, b)| a != b)
                .map(|at| at + 1)
                .unwrap();
            let inside = |ranges: &[(usize, usize)]| {
                ranges
                    .iter()
                    .any(|(from, to)| (*from..=*to).contains(&changed))
            };
            assert!(inside(&strings.old) && inside(&strings.new), "{old}");
        }
    }

    #[test]
    fn a_change_the_app_cannot_read_carries_no_answer() {
        let change = describe(
            "a.py",
            ChangeStatus::Modified,
            b"x = 1\n",
            b"x  = 1\n",
            true,
        );
        assert!(change.multiline_strings.is_none());
        let json = serde_json::to_value(&change).unwrap();
        assert!(json.get("multilineStrings").is_none());
        let change = describe(
            "a.rs",
            ChangeStatus::Modified,
            b"fn a() {}\n",
            b"fn  a() {}\n",
            true,
        );
        let json = serde_json::to_value(&change).unwrap();
        assert_eq!(json["multilineStrings"]["new"], serde_json::json!([]));
    }

    #[test]
    fn a_binary_or_sensitive_change_has_no_diff_and_no_reading() {
        let change = describe(
            "a.rs",
            ChangeStatus::Modified,
            b"\0\x01",
            b"fn a() {}\n",
            true,
        );
        assert!(change.binary && change.multiline_strings.is_none());
        let change = describe(".env", ChangeStatus::Modified, b"A=1\n", b"A=2\n", true);
        assert!(change.sensitive && change.multiline_strings.is_none());
    }
}
