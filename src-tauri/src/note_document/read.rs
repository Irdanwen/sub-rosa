//! The note's markdown read as a tree, the way `src/lib/note-markdown.ts`
//! reads it (`markdownToDoc`).
//!
//! This is a port, rule for rule, of that parser, and not a second dialect:
//! the export must see the note the editor shows. Every regular expression
//! below has its twin there under the same name, and the places where Rust
//! and JavaScript disagree by default are pinned to JavaScript:
//!
//! - `\s` is JavaScript's whitespace (`WS` below): Unicode white space plus
//!   U+FEFF, without U+0085;
//! - `\d` and `\w` are ASCII;
//! - `trim` is JavaScript's `trim`;
//! - text is read as characters, which differs from JavaScript's UTF-16
//!   units only past the Basic Multilingual Plane, where no rule looks.
//!
//! `src/test/note-document-conformance.test.ts` writes, for a corpus of
//! notes, the tree `markdownToDoc` returns; the tests at the end of this file
//! read the same corpus and demand the same tree. A change to one parser and
//! not the other fails one of the two suites.

use std::sync::LazyLock;

use regex::Regex;

use super::{Block, CalloutKind, Cell, CellAlign, Inline, ListItem, Marks};

/// JavaScript's `\s`, as a character class.
const WS: &str = r"[[\s\x{FEFF}]--\x{85}]";

// The patterns are constants of this file; one that did not compile would
// fail every test of the module, never a person's export.
#[allow(clippy::expect_used)]
fn re(pattern: &str) -> Regex {
    Regex::new(&pattern.replace("\\s", WS)).expect("a fixed pattern compiles")
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| re(r"^ {0,3}(#{1,6})\s+(.*)$"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"^ {0,3}(`{3,}|~{3,})\s*([^`]*)$"));
static RULE: LazyLock<Regex> = LazyLock::new(|| re(r"^ {0,3}(?:-{3,}|\*{3,}|_{3,})\s*$"));
static QUOTE: LazyLock<Regex> = LazyLock::new(|| re(r"^ {0,3}> ?(.*)$"));
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(\s*)(?:([-*+])|([0-9]{1,9})([.)]))(\s+)(.*)$"));
static TABLE_ROW: LazyLock<Regex> = LazyLock::new(|| re(r"^ {0,3}\|"));
static TABLE_DELIMITER_CELL: LazyLock<Regex> = LazyLock::new(|| re(r"^:?-+:?$"));
static NOTE_IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^ {0,3}!\[((?:\\.|[^\\\]])*)\]\(note-(asset|job):([A-Za-z0-9._-]+)\)(?:\{width=([0-9]{1,3})%\})?\s*$",
    )
});
static CALLOUT_MARKER: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\s*\[!(note|tip|important|warning|caution)\]\s*$"));
static DETAILS_OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}<details>\s*$"));
static DETAILS_SUMMARY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^ {0,3}<summary>(.*)</summary>\s*$"));
static DETAILS_CLOSE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}</details>\s*$"));
static COLUMNS_OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}:::\s*columns\s*$"));
static COLUMN_OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}:::\s*column\s*$"));
static CONTAINER_CLOSE: LazyLock<Regex> = LazyLock::new(|| re(r"^ {0,3}:::\s*$"));
static PAGE_BREAK: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}<!--\s*pagebreak\s*-->\s*$"));
static TOC: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}\[\[toc\]\]\s*$"));
static LINK_CARD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^ {0,3}<(https?://[^\s<>]+)>\s*$"));
static TASK_BOX: LazyLock<Regex> = LazyLock::new(|| re(r"^\[([ xX])\]\s+(.*)$"));

/// The headings the note styles define; deeper ones collapse onto the last.
pub const MAX_HEADING_LEVEL: u8 = 3;

pub(super) fn is_js_space(c: char) -> bool {
    c == '\u{FEFF}' || (c.is_whitespace() && c != '\u{85}')
}

pub(super) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn blank(line: &str) -> bool {
    js_trim(line).is_empty()
}

/// The note's markdown as blocks. An empty note is one empty paragraph, as
/// the editor's `doc` is never empty.
pub fn read(markdown: &str) -> Vec<Block> {
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let blocks = parse_block_range(&lines, 0, None).0;
    if blocks.is_empty() {
        vec![Block::Paragraph(Vec::new())]
    } else {
        blocks
    }
}

fn starts_extended_block(line: &str) -> bool {
    NOTE_IMAGE.is_match(line)
        || DETAILS_OPEN.is_match(line)
        || DETAILS_CLOSE.is_match(line)
        || COLUMNS_OPEN.is_match(line)
        || COLUMN_OPEN.is_match(line)
        || CONTAINER_CLOSE.is_match(line)
        || PAGE_BREAK.is_match(line)
        || TOC.is_match(line)
        || LINK_CARD.is_match(line)
}

struct ListMarker {
    indent: usize,
    ordered: bool,
    checked: Option<bool>,
    start: u64,
    content_indent: usize,
    rest: String,
}

fn match_list_marker(line: &str) -> Option<ListMarker> {
    let found = LIST_ITEM.captures(line)?;
    let indent = found.get(1).map_or(0, |m| m.as_str().chars().count());
    let bullet = found.get(2).is_some();
    let digits = found.get(3).map_or("", |m| m.as_str());
    let spacing = found.get(5).map_or(0, |m| m.as_str().chars().count());
    let rest = found.get(6).map_or("", |m| m.as_str());
    // Four spaces past the marker is a code block's indentation, not content.
    let marker_width = (if bullet { 1 } else { digits.len() + 1 }) + spacing.min(4);
    if bullet {
        if let Some(task) = TASK_BOX.captures(rest) {
            return Some(ListMarker {
                indent,
                ordered: false,
                checked: Some(&task[1] != " "),
                start: 1,
                content_indent: indent + marker_width,
                rest: task[2].to_string(),
            });
        }
    }
    Some(ListMarker {
        indent,
        ordered: !bullet,
        checked: None,
        start: if bullet {
            1
        } else {
            digits.parse().unwrap_or(1)
        },
        content_indent: indent + marker_width,
        rest: rest.to_string(),
    })
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|c| is_js_space(*c)).count()
}

fn starts_block(line: &str) -> bool {
    blank(line)
        || HEADING.is_match(line)
        || FENCE.is_match(line)
        || RULE.is_match(line)
        || QUOTE.is_match(line)
        || match_list_marker(line).is_some()
        || starts_extended_block(line)
}

/// A backtick run starting at `index`, and where its closing twin ends (or
/// the end of the run when there is none).
fn code_span_end(chars: &[char], index: usize) -> (usize, Option<usize>) {
    let run = chars[index..].iter().take_while(|c| **c == '`').count();
    let closing = find_run(chars, index + run, run, '`');
    (run, closing)
}

/// Where `width` copies of `ch` next appear from `from` (JavaScript's
/// `indexOf` of the run).
fn find_run(chars: &[char], from: usize, width: usize, ch: char) -> Option<usize> {
    if width == 0 || from > chars.len() {
        return None;
    }
    (from..=chars.len().saturating_sub(width))
        .find(|&at| chars[at..at + width].iter().all(|c| *c == ch))
}

fn split_table_row(line: &str) -> Vec<String> {
    let chars: Vec<char> = js_trim(line).chars().collect();
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut index = usize::from(chars.first() == Some(&'|'));
    let mut closed = index == 1;
    while index < chars.len() {
        let c = chars[index];
        if c == '|' {
            cells.push(js_trim(&cell).to_string());
            cell.clear();
            index += 1;
            closed = true;
            continue;
        }
        closed = false;
        if c == '\\' && index + 1 < chars.len() {
            cell.extend(&chars[index..index + 2]);
            index += 2;
            continue;
        }
        if c == '`' {
            let (run, closing) = code_span_end(&chars, index);
            let end = closing.map_or(index + run, |at| at + run);
            cell.extend(&chars[index..end]);
            index = end;
            continue;
        }
        cell.push(c);
        index += 1;
    }
    if !closed {
        cells.push(js_trim(&cell).to_string());
    }
    cells
}

fn table_delimiter(line: Option<&&str>, columns: usize) -> Option<Vec<CellAlign>> {
    let line = line?;
    if !TABLE_ROW.is_match(line) {
        return None;
    }
    let cells = split_table_row(line);
    if cells.len() != columns || !cells.iter().all(|cell| TABLE_DELIMITER_CELL.is_match(cell)) {
        return None;
    }
    Some(
        cells
            .iter()
            .map(|cell| match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => CellAlign::Center,
                (true, false) => CellAlign::Left,
                (false, true) => CellAlign::Right,
                (false, false) => CellAlign::Default,
            })
            .collect(),
    )
}

fn is_table_start(lines: &[&str], index: usize) -> bool {
    let line = lines[index];
    if !TABLE_ROW.is_match(line) {
        return false;
    }
    let header = split_table_row(line);
    !header.is_empty() && table_delimiter(lines.get(index + 1), header.len()).is_some()
}

fn parse_table(lines: &[&str], from: usize) -> (Block, usize) {
    let header = split_table_row(lines[from]);
    let aligns = table_delimiter(lines.get(from + 1), header.len()).unwrap_or_default();
    let mut body = Vec::new();
    let mut index = from + 2;
    while index < lines.len() && TABLE_ROW.is_match(lines[index]) {
        body.push(split_table_row(lines[index]));
        index += 1;
    }
    let columns = body.iter().map(Vec::len).fold(header.len(), usize::max);
    let row = |cells: &[String]| -> Vec<Cell> {
        (0..columns)
            .map(|column| Cell {
                align: aligns.get(column).copied().unwrap_or(CellAlign::Default),
                content: cells
                    .get(column)
                    .map(|text| parse_inline(text))
                    .unwrap_or_default(),
            })
            .collect()
    };
    let mut rows = vec![row(&header)];
    rows.extend(body.iter().map(|cells| row(cells)));
    (Block::Table(rows), index)
}

fn parse_list(lines: &[&str], from: usize) -> (Block, usize) {
    let Some(first) = match_list_marker(lines[from]) else {
        // Callers only start a list on a marker; read anything else as text.
        return (Block::Paragraph(parse_inline(lines[from].trim())), from + 1);
    };
    let mut items = Vec::new();
    let mut index = from;
    while index < lines.len() {
        let mut cursor = index;
        while cursor < lines.len() && blank(lines[cursor]) {
            cursor += 1;
        }
        let Some(marker) = match_list_marker(lines.get(cursor).copied().unwrap_or("")) else {
            break;
        };
        if marker.indent != first.indent
            || marker.ordered != first.ordered
            || marker.checked.is_none() != first.checked.is_none()
        {
            break;
        }
        index = cursor;
        let mut item_lines: Vec<String> = vec![marker.rest.clone()];
        index += 1;
        while index < lines.len() {
            let line = lines[index];
            if blank(line) {
                let mut ahead = index;
                while ahead < lines.len() && blank(lines[ahead]) {
                    ahead += 1;
                }
                if ahead < lines.len() && leading_spaces(lines[ahead]) >= marker.content_indent {
                    item_lines.extend(std::iter::repeat(String::new()).take(ahead - index));
                    index = ahead;
                    continue;
                }
                break;
            }
            if leading_spaces(line) >= marker.content_indent {
                item_lines.push(line.chars().skip(marker.content_indent).collect());
                index += 1;
                continue;
            }
            break;
        }
        let refs: Vec<&str> = item_lines.iter().map(String::as_str).collect();
        let mut blocks = parse_block_range(&refs, 0, None).0;
        if !matches!(blocks.first(), Some(Block::Paragraph(_))) {
            blocks.insert(0, Block::Paragraph(Vec::new()));
        }
        items.push(ListItem {
            checked: marker.checked,
            blocks,
        });
    }
    let block = if first.checked.is_some() {
        Block::TaskList(items)
    } else if first.ordered {
        Block::OrderedList {
            start: first.start,
            items,
        }
    } else {
        Block::BulletList(items)
    };
    (block, index)
}

fn container(blocks: Vec<Block>) -> Vec<Block> {
    if blocks.is_empty() {
        vec![Block::Paragraph(Vec::new())]
    } else {
        blocks
    }
}

type Stop = fn(&str) -> bool;

fn parse_block_range(lines: &[&str], from: usize, stop: Option<Stop>) -> (Vec<Block>, usize) {
    let mut blocks = Vec::new();
    let mut index = from;
    while index < lines.len() {
        let line = lines[index];
        if blank(line) {
            index += 1;
            continue;
        }
        if stop.is_some_and(|stop| stop(line)) {
            break;
        }
        if let Some((block, next)) = parse_extended_block(lines, index) {
            blocks.push(block);
            index = next;
            continue;
        }
        if let Some(fence) = FENCE.captures(line) {
            let marker = &fence[1];
            let language = js_trim(&fence[2]).to_string();
            let mut body: Vec<&str> = Vec::new();
            index += 1;
            while index < lines.len() {
                if let Some(closing) = FENCE.captures(lines[index]) {
                    if closing[1].starts_with(&marker[..1]) && closing[1].len() >= marker.len() {
                        index += 1;
                        break;
                    }
                }
                body.push(lines[index]);
                index += 1;
            }
            blocks.push(Block::Code {
                language: (!language.is_empty()).then_some(language),
                text: body.join("\n"),
            });
            continue;
        }
        if RULE.is_match(line) {
            blocks.push(Block::Rule);
            index += 1;
            continue;
        }
        if let Some(heading) = HEADING.captures(line) {
            let level = (heading[1].len() as u8).min(MAX_HEADING_LEVEL);
            blocks.push(Block::Heading(level, parse_inline(js_trim(&heading[2]))));
            index += 1;
            continue;
        }
        if QUOTE.is_match(line) {
            let mut inner: Vec<String> = Vec::new();
            while index < lines.len() {
                let Some(quoted) = QUOTE.captures(lines[index]) else {
                    break;
                };
                inner.push(quoted[1].to_string());
                index += 1;
            }
            let refs: Vec<&str> = inner.iter().map(String::as_str).collect();
            if let Some(marker) = refs
                .first()
                .and_then(|first| CALLOUT_MARKER.captures(first))
            {
                blocks.push(Block::Callout(
                    CalloutKind::parse(&marker[1]),
                    container(parse_block_range(&refs[1..], 0, None).0),
                ));
                continue;
            }
            blocks.push(Block::Quote(container(parse_block_range(&refs, 0, None).0)));
            continue;
        }
        if match_list_marker(line).is_some() {
            let (block, next) = parse_list(lines, index);
            blocks.push(block);
            index = next;
            continue;
        }
        if is_table_start(lines, index) {
            let (block, next) = parse_table(lines, index);
            blocks.push(block);
            index = next;
            continue;
        }
        let mut paragraph = vec![line];
        index += 1;
        while index < lines.len() && !starts_block(lines[index]) && !is_table_start(lines, index) {
            paragraph.push(lines[index]);
            index += 1;
        }
        blocks.push(Block::Paragraph(parse_inline(&paragraph.join("\n"))));
    }
    (blocks, index)
}

fn details_close(line: &str) -> bool {
    DETAILS_CLOSE.is_match(line)
}

fn container_close(line: &str) -> bool {
    CONTAINER_CLOSE.is_match(line)
}

fn parse_extended_block(lines: &[&str], index: usize) -> Option<(Block, usize)> {
    let line = lines[index];
    if let Some(image) = NOTE_IMAGE.captures(line) {
        let pending = &image[2] == "job";
        let width = image
            .get(4)
            .and_then(|width| width.as_str().parse::<f64>().ok())
            .map(|width| width.round().clamp(10.0, 100.0) as u32);
        return Some((
            Block::Image {
                // A picture being made is cited by its job (ADR-0177).
                asset: if pending {
                    String::new()
                } else {
                    image[3].to_string()
                },
                job: if pending {
                    image[3].to_string()
                } else {
                    String::new()
                },
                alt: unescape_caption(&image[1]),
                width,
            },
            index + 1,
        ));
    }
    if PAGE_BREAK.is_match(line) {
        return Some((Block::PageBreak, index + 1));
    }
    if TOC.is_match(line) {
        return Some((Block::Toc, index + 1));
    }
    if let Some(card) = LINK_CARD.captures(line) {
        return Some((Block::LinkCard(card[1].to_string()), index + 1));
    }
    if DETAILS_OPEN.is_match(line) {
        if let Some(summary) = lines
            .get(index + 1)
            .and_then(|next| DETAILS_SUMMARY.captures(next))
        {
            let text = decode_summary(&summary[1]);
            let (body, next) = parse_block_range(lines, index + 2, Some(details_close));
            return Some((
                Block::Details(text, container(body)),
                if next < lines.len() { next + 1 } else { next },
            ));
        }
    }
    if COLUMNS_OPEN.is_match(line) {
        let mut cursor = index + 1;
        while cursor < lines.len() && blank(lines[cursor]) {
            cursor += 1;
        }
        if cursor >= lines.len() || !COLUMN_OPEN.is_match(lines[cursor]) {
            return None;
        }
        let mut columns = Vec::new();
        while cursor < lines.len() {
            let current = lines[cursor];
            if blank(current) {
                cursor += 1;
                continue;
            }
            if COLUMN_OPEN.is_match(current) {
                let (blocks, next) = parse_block_range(lines, cursor + 1, Some(container_close));
                columns.push(container(blocks));
                cursor = if next < lines.len() { next + 1 } else { next };
                continue;
            }
            if CONTAINER_CLOSE.is_match(current) {
                cursor += 1;
            }
            break;
        }
        return Some((Block::Columns(columns), cursor));
    }
    None
}

fn unescape_caption(caption: &str) -> String {
    let mut out = String::with_capacity(caption.len());
    let mut chars = caption.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && matches!(chars.peek(), Some('\\' | '[' | ']')) {
            out.push(chars.next().unwrap_or('\\'));
        } else {
            out.push(c);
        }
    }
    out
}

fn decode_summary(summary: &str) -> String {
    summary
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/* ---- Inline ---------------------------------------------------------- */

const ESCAPABLE: &str = "\\`*~=[]_#>+-.)|<:";

/// Past a code span or an escape, or `None` to keep scanning one by one.
fn skip_opaque(chars: &[char], index: usize) -> Option<usize> {
    match chars[index] {
        '\\' => Some(index + 2),
        '`' => {
            let (run, closing) = code_span_end(chars, index);
            Some(closing.map_or(chars.len(), |at| at + run))
        }
        _ => None,
    }
}

fn find_closing(chars: &[char], from: usize, delimiter: char) -> Option<usize> {
    let mut index = from;
    while index < chars.len() {
        if let Some(next) = skip_opaque(chars, index) {
            index = next;
            continue;
        }
        if chars[index] == delimiter {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn find_closing_run(chars: &[char], from: usize, ch: char, width: usize) -> Option<usize> {
    let mut index = from;
    while index < chars.len() {
        if let Some(next) = skip_opaque(chars, index) {
            index = next;
            continue;
        }
        if chars[index] == ch {
            let mut end = index;
            while end < chars.len() && chars[end] == ch {
                end += 1;
            }
            let closes = ch != '_' || end >= chars.len() || !is_word(chars[end]);
            if end - index >= width && closes {
                return Some(index);
            }
            index = end;
            continue;
        }
        index += 1;
    }
    None
}

struct Emphasis {
    from: usize,
    to: usize,
    end: usize,
    marks: Marks,
}

fn match_emphasis(chars: &[char], index: usize, marks: &Marks) -> Option<Emphasis> {
    let ch = chars[index];
    if ch == '_' && index > 0 && is_word(chars[index - 1]) {
        return None;
    }
    let run = chars[index..].iter().take_while(|c| **c == ch).count();
    let paired = ch == '~' || ch == '=';
    let width = if paired { 2 } else { run.min(3) };
    if paired && run < 2 {
        return None;
    }
    let from = index + width;
    let closing = find_closing_run(chars, from, ch, width)?;
    if closing <= from {
        return None;
    }
    let mut marks = marks.clone();
    match (ch, width) {
        ('~', _) => marks.strike = true,
        ('=', _) => marks.highlight = true,
        (_, 1) => marks.italic = true,
        (_, 2) => marks.bold = true,
        _ => {
            marks.bold = true;
            marks.italic = true;
        }
    }
    Some(Emphasis {
        from,
        to: closing,
        end: closing + width,
        marks,
    })
}

fn read_link_destination(chars: &[char], from: usize) -> Option<(String, usize)> {
    if chars.get(from) == Some(&'<') {
        let closing = chars[from + 1..].iter().position(|c| *c == '>')? + from + 1;
        if chars.get(closing + 1) != Some(&')') {
            return None;
        }
        let href: String = chars[from + 1..closing].iter().collect();
        return Some((href.replace("\\<", "<").replace("\\>", ">"), closing + 2));
    }
    let mut index = from;
    let mut depth = 0usize;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\' {
            index += 2;
            continue;
        }
        if is_js_space(c) {
            return None;
        }
        if c == '(' {
            depth += 1;
        }
        if c == ')' {
            if depth == 0 {
                break;
            }
            depth -= 1;
        }
        index += 1;
    }
    if index >= chars.len() || chars[index] != ')' {
        return None;
    }
    Some((chars[from..index].iter().collect(), index + 1))
}

fn push_text(out: &mut Vec<Inline>, buffer: &mut String, marks: &Marks) {
    if !buffer.is_empty() {
        out.push(Inline::Text(std::mem::take(buffer), marks.clone()));
    }
}

fn parse_inline_within(chars: &[char], marks: &Marks, out: &mut Vec<Inline>) {
    let mut buffer = String::new();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\' && index + 1 < chars.len() && ESCAPABLE.contains(chars[index + 1]) {
            buffer.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if c == '\n' {
            push_text(out, &mut buffer, marks);
            out.push(Inline::Break);
            index += 1;
            continue;
        }
        if c == '`' {
            let (run, closing) = code_span_end(chars, index);
            if let Some(closing) = closing {
                push_text(out, &mut buffer, marks);
                let mut code: String = chars[index + run..closing].iter().collect();
                if code.starts_with(' ') && code.ends_with(' ') && !js_trim(&code).is_empty() {
                    code = code[1..code.len() - 1].to_string();
                }
                let mut code_marks = marks.clone();
                code_marks.code = true;
                out.push(Inline::Text(code, code_marks));
                index = closing + run;
                continue;
            }
        }
        if c == '[' {
            if let Some(bracket) = find_closing(chars, index + 1, ']') {
                if chars.get(bracket + 1) == Some(&'(') {
                    if let Some((href, end)) = read_link_destination(chars, bracket + 2) {
                        push_text(out, &mut buffer, marks);
                        let mut link_marks = marks.clone();
                        link_marks.link = Some(href);
                        parse_inline_within(&chars[index + 1..bracket], &link_marks, out);
                        index = end;
                        continue;
                    }
                }
            }
        }
        if matches!(c, '*' | '_' | '~' | '=') {
            if let Some(emphasis) = match_emphasis(chars, index, marks) {
                push_text(out, &mut buffer, marks);
                parse_inline_within(&chars[emphasis.from..emphasis.to], &emphasis.marks, out);
                index = emphasis.end;
                continue;
            }
            let run = chars[index..].iter().take_while(|x| **x == c).count();
            buffer.extend(&chars[index..index + run]);
            index += run;
            continue;
        }
        buffer.push(c);
        index += 1;
    }
    push_text(out, &mut buffer, marks);
}

/// A line of the note (or several, joined by `\n`) as styled runs.
pub fn parse_inline(source: &str) -> Vec<Inline> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    parse_inline_within(&chars, &Marks::default(), &mut out);
    out
}

#[cfg(test)]
mod tests;
