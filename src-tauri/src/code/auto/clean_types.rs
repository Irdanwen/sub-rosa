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
/// takes a green of the types away, never asks anything).
pub(super) const TYPE_DIRECTIVE_MARKS: &[&str] = &["@ts-", "type:ignore", "mypy:", "pyright:"];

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

/// The files the run changed or created whose types are not verified.
pub(super) fn types_not_verified(inputs: &Inputs<'_>, changed: &[String]) -> Vec<NotVerifiedFile> {
    let bytes_at = |tree: &str, name: &str| inputs.store.file_at(tree, name).ok().flatten();
    let mut out: Vec<NotVerifiedFile> = changed
        .iter()
        .filter(|name| read_by_a_type_checker(name))
        .filter_map(|name| {
            let (was, now) = (bytes_at(inputs.start, name), bytes_at(inputs.now, name));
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
