//! Which lines of a changed file sit in a string literal that spans lines.
//!
//! The review by hunk may hide a change as "shape only" (a reindentation, a
//! space at the end of a line). That is true only when the change is
//! outside a string: inside a multi-line string literal (a Rust raw string,
//! a string cut by a backslash) the indentation, the trailing spaces and the
//! blank lines are the CONTENT of the string, and moving them changes what
//! the program says. A hunk carries a few lines of the file and cannot tell
//! whether its first line sits in a string that opened above it. The whole
//! file can, and Rust holds both sides when it writes the diff
//! (`review::describe`).
//!
//! **A closed list, not a lexer for everything.** Three reviews in a row
//! found a way to open or close a string that a home-made lexer for C, C++,
//! C#, Java or CSS did not see (the preprocessor, trigraphs, `$$"""`, `\u0022`,
//! a backslash then spaces then a line break). No such lexer will ever see all
//! of a language. So only a CLOSED list of languages can be "shape only", the
//! ones whose every way to open or close a string is modeled here:
//! [`LEXED_EXTENSIONS`]. Any other language is never shape only (the webview's
//! `LINE_LAYOUT_FREE` list is the same list, and a test holds the two equal).
//! Adding a language is adding a lexer, its tests and its mutants first.
//!
//! [`string_lines`] reads each side of a file in the list and returns, per
//! side, the line ranges (1-based, both ends included) of every string
//! literal that spans lines, from the line where it opens to the line where
//! it closes. The webview refuses "shape only" to any hunk whose changed
//! lines touch one.
//!
//! **It fails closed.** `None` means "this app does not know": the language
//! is not in the list, the file is too large, a side is not UTF-8, it holds a
//! character the lexer does not model (a control character, a space that is
//! not ASCII, a lone carriage return, a backslash outside a string), a string
//! prefix Rust does not define, or the lexer finished inside an open string or
//! comment (so it cannot be trusted about the rest of the file). The webview
//! then never shows a hunk of that file as shape only.

use serde::Serialize;

/// A side longer than this is not read: the answer is "unknown".
pub(super) const MAX_LEX_BYTES: usize = 2 * 1024 * 1024;

/// The line ranges, per side, of the strings that span lines.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StringLines {
    pub old: Vec<(usize, usize)>,
    pub new: Vec<(usize, usize)>,
}

/// THE closed list of extensions this lexer reads, and so the only
/// languages that can be shape only. `LINE_LAYOUT_FREE` in
/// `src/lib/code/hunks.ts` must hold exactly these (a test here reads it, and
/// one there freezes it).
pub(super) const LEXED_EXTENSIONS: &[&str] = &["rs"];

fn is_listed(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    let Some(dot) = base.rfind('.') else {
        return false;
    };
    dot > 0 && LEXED_EXTENSIONS.contains(&base[dot + 1..].to_ascii_lowercase().as_str())
}

/// The multi-line strings of both sides of a change to `path`, or `None`
/// when any part of that cannot be known (see the module comment).
pub(super) fn string_lines(path: &str, old: &[u8], new: &[u8]) -> Option<StringLines> {
    if !is_listed(path) {
        return None;
    }
    Some(StringLines {
        old: lex(old)?,
        new: lex(new)?,
    })
}

fn lex(bytes: &[u8]) -> Option<Vec<(usize, usize)>> {
    if bytes.len() > MAX_LEX_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !plain_text(text) {
        return None;
    }
    Lexer::new(bytes).run()
}

/// Only characters the lexer models: ASCII with tab and line feed (a
/// carriage return only before a line feed), and non-ASCII characters that
/// are neither white space nor invisible controls (U+200B to U+200F, the
/// bidirectional controls, the word joiner and the byte order mark).
fn plain_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.char_indices().all(|(at, c)| match c {
        '\n' | '\t' => true,
        '\r' => bytes.get(at + 1) == Some(&b'\n'),
        ' '..='~' => true,
        c if c.is_ascii() => false,
        c => {
            !c.is_whitespace()
                && !c.is_control()
                && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        }
    })
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

struct Lexer<'a> {
    b: &'a [u8],
    /// Where each newline is, to turn a position into a line.
    newlines: Vec<usize>,
    i: usize,
    out: Vec<(usize, usize)>,
}

impl<'a> Lexer<'a> {
    fn new(b: &'a [u8]) -> Self {
        let newlines = b
            .iter()
            .enumerate()
            .filter_map(|(at, byte)| (*byte == b'\n').then_some(at))
            .collect();
        Lexer {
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
            if c == b'/' && next == b'/' {
                self.line_comment();
            } else if c == b'/' && next == b'*' {
                self.block_comment()?;
            } else if c == b'"' {
                self.string_literal()?;
            } else if c == b'\'' {
                self.char_or_lifetime();
            } else if c == b'\\' {
                // Rust has no backslash outside a string or a comment.
                return None;
            } else {
                self.i += 1;
            }
        }
        Some(self.out)
    }

    /// To the end of the line.
    fn line_comment(&mut self) {
        while self.i < self.b.len() && self.b[self.i] != b'\n' {
            self.i += 1;
        }
    }

    /// To its end; Rust's nest. An unterminated one is "unknown".
    fn block_comment(&mut self) -> Option<()> {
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
            } else if self.starts_with(self.i, b"/*") {
                depth += 1;
                self.i += 2;
            } else {
                self.i += 1;
            }
        }
        None
    }

    /// An ordinary string: backslash escapes (one before a line break
    /// continues the string), ends at the quote.
    fn quoted(&mut self) -> Option<()> {
        let n = self.b.len();
        let start = self.i;
        let mut at = self.i + 1;
        while at < n {
            match self.b[at] {
                b'\\' => at += 2,
                b'"' => {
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

    /// A string, by its prefix. Rust defines exactly `"`, `b"`, `c"` and the
    /// raw `r"`, `br"`, `cr"` with any number of `#`; any other word glued to
    /// a quote is a prefix this lexer does not know (`f"`, `x"`, `bar"`):
    /// unknown.
    fn string_literal(&mut self) -> Option<()> {
        let quote = self.i;
        let mut hashes = 0;
        let mut j = quote;
        while j > 0 && self.b[j - 1] == b'#' {
            j -= 1;
            hashes += 1;
        }
        let mut word_start = j;
        while word_start > 0 && is_ident(self.b[word_start - 1]) {
            word_start -= 1;
        }
        let word = &self.b[word_start..j];
        match (word, hashes) {
            (b"", 0) | (b"b" | b"c", 0) => self.quoted(),
            (b"r" | b"br" | b"cr", _) => {
                let mut closing = vec![b'"'];
                closing.extend(std::iter::repeat_n(b'#', hashes));
                self.until(word_start, quote + 1, &closing)
            }
            _ => None,
        }
    }

    /// A character literal, or a lifetime (`'a`), which is not a string. A
    /// prefix `b` is a byte literal; any other word glued to the apostrophe
    /// is unknown.
    fn char_or_lifetime(&mut self) {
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
        // A string may hold a line break with no backslash.
        assert_eq!(lines("a.rs", "let a = \"x\n y\";\n"), Some(vec![(1, 2)]));
    }

    #[test]
    fn an_escaped_quote_does_not_close_a_string() {
        assert_eq!(
            lines("a.rs", "let s = \"a\\\"b\nc\";\n"),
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
        for opening in ["b\"", "c\""] {
            let text = format!("let s = {opening}a\n  body\";\n");
            assert_eq!(lines("a.rs", &text), Some(vec![(1, 2)]), "{opening}");
        }
    }

    #[test]
    fn a_rust_raw_string_holds_quotes_and_shorter_hash_runs() {
        let text = "let s = r##\"\n\"# not yet\n\"##;\nlet t = 1;\n";
        assert_eq!(lines("a.rs", text), Some(vec![(1, 3)]));
    }

    #[test]
    fn a_prefix_rust_does_not_define_is_unknown() {
        for text in [
            "let s = bar\"a\\\"b\";\n",
            "let s = f\"x\";\n",
            "let s = rb\"x\";\n",
            "let s = u8\"x\";\n",
            "let s = r#\"x\"#; let t = x#\"y\";\n",
            "let s = #\"x\"#;\n",
            "let s = b#\"x\"#;\n",
        ] {
            assert_eq!(lines("a.rs", text), None, "{text}");
        }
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
        // An escaped double quote in a char literal is not a string.
        assert_eq!(lines("a.rs", "let q = '\\\"';\nlet s = 1;\n"), Some(vec![]));
        // A byte char with a quote in it.
        assert_eq!(
            lines("a.rs", "let q = b'\"';\nlet s = \"a\nb\";\n"),
            Some(vec![(2, 3)])
        );
        // A multi-byte char literal.
        assert_eq!(
            lines("a.rs", "let q = '\u{e9}';\nlet s = \"a\nb\";\n"),
            Some(vec![(2, 3)])
        );
    }

    #[test]
    fn what_the_lexer_does_not_model_is_unknown_not_empty() {
        // A language outside the closed list, each family one by one.
        for path in [
            "a.c",
            "a.h",
            "a.cc",
            "a.cpp",
            "a.cxx",
            "a.hpp",
            "a.hh",
            "a.m",
            "a.mm",
            "A.java",
            "a.cs",
            "a.css",
            "a.json",
            "a.kt",
            "a.swift",
            "a.sh",
            "a.yaml",
            "a.yml",
            "a.py",
            "a.go",
            "a.js",
            "a.ts",
            "a.tsx",
            "Makefile",
            "a",
            ".rs",
            "a.rs.orig",
            "a.md",
        ] {
            assert_eq!(lines(path, "x = 1\n"), None, "{path}");
        }
        // A string or a comment that never closes.
        assert_eq!(lines("a.rs", "let s = r#\"never closed\n"), None);
        assert_eq!(lines("a.rs", "let s = \"never closed\n"), None);
        assert_eq!(lines("a.rs", "/* never closed\n"), None);
        // A backslash outside a string or a comment, with or without spaces
        // before its line break.
        assert_eq!(lines("a.rs", "let a = 1; \\\nlet b = \"x\ny\";\n"), None);
        assert_eq!(lines("a.rs", "let a = 1; \\  \nlet b = 2;\n"), None);
        // Characters it does not model: controls, a lone carriage return,
        // spaces that are not ASCII, invisible marks.
        for text in [
            "let a = 1;\u{c}let b = 2;\n",
            "let a = 1;\u{b}\n",
            "let a = 1;\u{0}\n",
            "let a = 1;\u{7f}\n",
            "// a\r\"b\nlet x = 1;\n",
            "let a = 1;\u{a0}\n",
            "let a = 1;\u{2028}\n",
            "let a = 1;\u{85}\n",
            "let a = 1;\u{80}\n",
            "let a = 1;\u{9f}\n",
            "let a = 1;\u{3000}\n",
            "let a = 1;\u{200b}\n",
            "let a = 1;\u{202e}\n",
            "\u{feff}let a = 1;\n",
        ] {
            assert_eq!(lines("a.rs", text), None, "{text:?}");
        }
        assert!(lines("a.rs", "let a = 1;\r\nlet b = \"é\";\r\n").is_some());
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
        // One side unknown makes the whole answer unknown.
        assert_eq!(
            string_lines("a.rs", b"let s = \"a\n", b"let s = 1;\n"),
            None
        );
    }

    #[test]
    fn the_closed_list_is_this_and_the_webviews_list_is_the_same() {
        assert_eq!(LEXED_EXTENSIONS, &["rs"]);
        // `LINE_LAYOUT_FREE` in `src/lib/code/hunks.ts`.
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
        assert_eq!(listed, LEXED_EXTENSIONS);
        for extension in LEXED_EXTENSIONS {
            assert!(is_listed(&format!("a.{extension}")), "{extension}");
            assert!(is_listed(&format!("a.{}", extension.to_uppercase())));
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
