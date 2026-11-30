//! What a type checker reads, and the files whose types are not verified (P4, passes 6 and 7).
//! A part of [`super`] (`clean.rs`), apart for its size.

use super::*;

/// What may tell a type checker to look away (pass 5, P4, the pilot's
/// decision after three security reviews): the directives are not analysed,
/// neither their place, nor what they cover, nor their reach. A file's raw
/// text, folded to lower case with every blank taken out, that holds one of
/// these anywhere, comment or not, is a file whose types are not verified.
/// An over-approximation that fails closed: a `pyright:` in a string counts,
/// and so does Sphinx's `:copyright:` (a false positive, accepted: it only
/// takes a green of the types away, never asks anything). Pass 8: and
/// `no_type_check` (`@typing.no_type_check`, a directive by its function,
/// which mypy obeys whatever its syntax), any line that holds it.
pub(super) const TYPE_DIRECTIVE_MARKS: &[&str] =
    &["@ts-", "type:ignore", "mypy:", "pyright:", "no_type_check"];

/// A text folded as the marks are written: lower case, no blank.
pub(super) fn folded(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Whether `text` holds a mark of [`TYPE_DIRECTIVE_MARKS`] anywhere.
pub(super) fn carries_a_type_directive(text: &str) -> bool {
    let text = folded(text);
    TYPE_DIRECTIVE_MARKS.iter().any(|mark| text.contains(mark))
}

/// The UTF-8 byte order mark, the only one admitted.
pub(super) const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The lines a Python file's first two lines may be when they say anything
/// of a `coding` (pass 7, the pilot's decision: whole lines compared to a
/// closed list, no reader's expression imitated). Any other line holding
/// `coding`, in any case (two cookies, a `vim:` mode line, a `\r`, a tab),
/// is "encoding not admitted".
pub(super) const ADMITTED_CODING_LINES: &[&str] = &[
    "# -*- coding: utf-8 -*-",
    "# coding: utf-8",
    "# coding=utf-8",
    "# -*- coding: utf8 -*-",
    "# coding: utf8",
    "# coding=utf8",
    // Pass 8: the common forms the real mypy reads as the ones above (a
    // test runs it on each): the name in capitals, and `encoding`.
    "# -*- coding: UTF-8 -*-",
    "# coding: UTF-8",
    "# coding=UTF-8",
    "# -*- encoding: utf-8 -*-",
    "# encoding: utf-8",
    "# encoding=utf-8",
    "# -*- encoding: UTF-8 -*-",
    "# encoding: UTF-8",
];

/// A file's text when its bytes are in a form the rule admits (passes 6 and
/// 7, P4, the pilot's decisions: a closed list, never a race of decoders):
/// strict UTF-8, no NUL byte, no byte order mark or the UTF-8 one alone; for
/// Python, each of its first two lines that holds `coding` is exactly one
/// of [`ADMITTED_CODING_LINES`] (only the line's `\n` taken off). Anything
/// else (UTF-16 or UTF-32 with or without a mark, `utf-7`, `latin-1`, an
/// invalid byte, a second cookie on the line) is `None`.
pub(super) fn admitted_text(bytes: &[u8], name: &str) -> Option<String> {
    let body = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    if body.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    if name.ends_with(".py") || name.ends_with(".pyi") {
        for line in text.split('\n').take(2) {
            if line.to_lowercase().contains("coding") && !ADMITTED_CODING_LINES.contains(&line) {
                return None;
            }
        }
    }
    Some(text.to_string())
}

/// Whether the type checkers read `name` (pass 7): sources and type
/// declarations, never a binary the run changed (an image, a database).
pub(super) fn read_by_a_type_checker(name: &str) -> bool {
    matches!(
        name.rsplit('.').next().unwrap_or_default(),
        "py" | "pyi" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
    ) && name.contains('.')
}

/// Why a file the run changed or created is not verified by the type
/// check, if it is not: its base or its run text in an encoding not
/// admitted, or the run's text holding a directive's mark. The base's text
/// is read for its encoding alone: a directive of the base the run keeps is
/// in the run's text, and one it removes leaves a file the checker judges
/// without it (the audit's mutant B5, equivalent: the clause only brought
/// false positives).
pub(super) fn not_verified_reason(
    was: Option<&[u8]>,
    now: Option<&[u8]>,
    name: &str,
) -> Option<NotVerifiedReason> {
    let read = |bytes: Option<&[u8]>| bytes.map(|bytes| admitted_text(bytes, name));
    let (was, now) = (read(was), read(now));
    if matches!(was, Some(None)) || matches!(now, Some(None)) {
        return Some(NotVerifiedReason::Encoding);
    }
    now.flatten()
        .is_some_and(|text| carries_a_type_directive(&text))
        .then_some(NotVerifiedReason::Directive)
}

/// The type configurations of the base a file may be named in (pass 8).
const TYPE_CONFIGS: &[&str] = &[
    "mypy.ini",
    ".mypy.ini",
    "setup.cfg",
    "pyproject.toml",
    "pyrightconfig.json",
    "tsconfig.json",
];

/// The text of the base's type configurations, joined (pass 8): a file the
/// base names there is read by its checker whatever its extension.
pub(super) fn base_type_configs(inputs: &Inputs<'_>) -> String {
    TYPE_CONFIGS
        .iter()
        .filter_map(|name| inputs.store.file_at(inputs.start, name).ok().flatten())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a type checker of the base reads `name` (pass 8): a source or a
/// type declaration, or a file the base's type configuration names, an
/// over-approximation (its path anywhere in the text).
pub(super) fn read_by_the_bases_checker(name: &str, configs: &str) -> bool {
    read_by_a_type_checker(name) || configs.contains(name) || covered_by_a_glob(name, configs)
}

/// Whether a glob of the base's type configuration covers `name` (pass 9,
/// the pilot's decision 6: `files = src, bin/*`), matched as Python's
/// `fnmatch` does, the checker's own: `*` and `?` across `/` too, `[...]`
/// a class. Every word of the configurations that holds a glob character
/// is one; an over-approximation.
pub(super) fn covered_by_a_glob(name: &str, configs: &str) -> bool {
    configs
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '=' | '"' | '\'' | ':'))
        .map(|word| word.trim_start_matches("./"))
        .filter(|word| word.contains(['*', '?', '[']))
        .any(|pattern| fnmatch(pattern.as_bytes(), name.as_bytes()))
}

/// Python's `fnmatch.fnmatchcase`: `*`, `?`, `[seq]` and `[!seq]`.
fn fnmatch(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some(b'*') => (0..=name.len()).any(|at| fnmatch(&pattern[1..], &name[at..])),
        Some(b'?') => !name.is_empty() && fnmatch(&pattern[1..], &name[1..]),
        Some(b'[') => {
            let Some(end) = pattern
                .iter()
                .skip(2)
                .position(|&c| c == b']')
                .map(|at| at + 2)
            else {
                return name.first() == Some(&b'[') && fnmatch(&pattern[1..], &name[1..]);
            };
            let Some(&c) = name.first() else { return false };
            let (negate, class) = match pattern[1] {
                b'!' => (true, &pattern[2..end]),
                _ => (false, &pattern[1..end]),
            };
            let mut hit = false;
            let mut at = 0;
            while at < class.len() {
                if at + 2 < class.len() && class[at + 1] == b'-' {
                    hit |= class[at] <= c && c <= class[at + 2];
                    at += 3;
                } else {
                    hit |= class[at] == c;
                    at += 1;
                }
            }
            hit != negate && fnmatch(&pattern[end + 1..], &name[1..])
        }
        Some(&p) => name.first() == Some(&p) && fnmatch(&pattern[1..], &name[1..]),
    }
}

/// The files the run changed or created whose types are not verified.
pub(super) fn types_not_verified(inputs: &Inputs<'_>, changed: &[String]) -> Vec<NotVerifiedFile> {
    let bytes_at = |tree: &str, name: &str| inputs.store.file_at(tree, name).ok().flatten();
    let configs = base_type_configs(inputs);
    let mut out: Vec<NotVerifiedFile> = changed
        .iter()
        .filter(|name| read_by_the_bases_checker(name, &configs))
        .filter_map(|name| {
            let (was, now) = (bytes_at(inputs.start, name), bytes_at(inputs.now, name));
            // Pass 8: with the run's files, a stub it added or changed
            // decides what the checker reads of its module.
            if inputs.with_run_files && name.ends_with(".pyi") && was != now {
                return Some(NotVerifiedFile {
                    file: name.clone(),
                    reason: NotVerifiedReason::Stub,
                });
            }
            not_verified_reason(was.as_deref(), now.as_deref(), name).map(|reason| {
                NotVerifiedFile {
                    file: name.clone(),
                    reason,
                }
            })
        })
        .collect();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out.dedup_by(|a, b| a.file == b.file);
    out
}

/// The diff of `files` since the run's start, bounded (the card shows it).
pub(super) fn diff_of(inputs: &Inputs<'_>, files: &[String]) -> Option<String> {
    let whole = inputs
        .store
        .diff_text(inputs.start, inputs.now, false, 4 * 1024 * 1024)
        .ok()??;
    let mut out = String::new();
    let mut keep = false;
    for line in whole.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            keep = files
                .iter()
                .any(|file| rest.starts_with(&format!("{file} b/")));
        }
        if keep {
            out.push_str(line);
            out.push('\n');
            if out.len() > 32 * 1024 {
                out.push_str("[...]\n");
                break;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
