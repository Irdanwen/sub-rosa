//! The note's blocks as a column of items, each a strip of the page that
//! the paginator places whole: a line of text, a table row, a picture, a
//! gap. Containers (a callout, a quote, code) are decorations: every item
//! inside one carries its id, and the page draws the container's ground and
//! rule behind whatever share of it landed there, so a callout split by a
//! page break is tinted on both pages.
//!
//! Coordinates are points, `x` from the page's left edge and `y` down from
//! the item's top; the paginator adds where the item landed.

use std::collections::HashMap;

use super::fonts::Fonts;
use super::text::{wrap, Font, Line, Style};
use crate::note_document::assets::{for_pdf, AssetSource, PdfPicture};
use crate::note_document::{
    plain, read::js_trim, safe_link, Block, CalloutKind, Cell, CellAlign, Inline, ListItem, Options,
};

pub const BODY: f32 = 10.5;
pub const LEADING: f32 = 1.45;
pub const TEXT: [f32; 3] = [0.122, 0.137, 0.157];
pub const MUTED: [f32; 3] = [0.420, 0.447, 0.502];
pub const LINK: [f32; 3] = [0.122, 0.373, 0.678];
pub const RULE: [f32; 3] = [0.820, 0.835, 0.859];
pub const CODE_GROUND: [f32; 3] = [0.953, 0.957, 0.965];
pub const HIGHLIGHT: [f32; 3] = [0.996, 0.941, 0.541];
const TABLE_TEXT: f32 = 9.5;
const CELL_PAD: f32 = 5.0;
const LIST_INDENT: f32 = 18.0;

#[derive(Debug, Clone)]
pub enum Target {
    Uri(String),
    /// A heading, by its place in the contents list.
    Anchor(usize),
}

#[derive(Debug, Clone)]
pub enum Draw {
    Text {
        x: f32,
        baseline: f32,
        line: Line,
    },
    Fill {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        colour: [f32; 3],
    },
    Stroke {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        colour: [f32; 3],
        dashed: bool,
    },
    Picture {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        index: usize,
    },
    Check {
        x: f32,
        y: f32,
        size: f32,
        checked: bool,
    },
    Link {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        target: Target,
    },
    /// A contents entry's dot leaders and page number, filled in once the
    /// pages are known.
    PageOf {
        from: f32,
        right: f32,
        baseline: f32,
        anchor: usize,
        style: Style,
    },
}

impl Draw {
    pub fn shifted(&self, dx: f32, dy: f32) -> Draw {
        let mut draw = self.clone();
        match &mut draw {
            Draw::Text { x, baseline, .. } => {
                *x += dx;
                *baseline += dy;
            }
            Draw::Fill { x, y, .. }
            | Draw::Picture { x, y, .. }
            | Draw::Check { x, y, .. }
            | Draw::Link { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Draw::Stroke { x1, y1, x2, y2, .. } => {
                *x1 += dx;
                *x2 += dx;
                *y1 += dy;
                *y2 += dy;
            }
            Draw::PageOf {
                from,
                right,
                baseline,
                ..
            } => {
                *from += dx;
                *right += dx;
                *baseline += dy;
            }
        }
        draw
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Content,
    /// Space between blocks, dropped at the top of a page.
    Gap,
    PageBreak,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub height: f32,
    pub draws: Vec<Draw>,
    pub kind: Kind,
    pub keep_with_next: bool,
    /// The containers it is inside, outermost first.
    pub decor: Vec<usize>,
    /// Headings that start here: contents index and offset from the top.
    pub anchors: Vec<(usize, f32)>,
    /// A table's header row, repeated when a row opens a page.
    pub header: Option<Box<Item>>,
}

impl Item {
    fn new(height: f32, decor: &[usize]) -> Self {
        Self {
            height,
            draws: Vec::new(),
            kind: Kind::Content,
            keep_with_next: false,
            decor: decor.to_vec(),
            anchors: Vec::new(),
            header: None,
        }
    }
}

/// A container's look: its ground and the rule on its left.
#[derive(Debug, Clone)]
pub struct Decor {
    pub x: f32,
    pub w: f32,
    pub fill: Option<[f32; 3]>,
    pub bar: Option<([f32; 3], f32)>,
}

/// Where blocks are laid: from `x`, `width` wide, inside `decor`.
#[derive(Debug, Clone)]
struct Frame {
    x: f32,
    width: f32,
    decor: Vec<usize>,
    quoted: bool,
}

impl Frame {
    fn indent(&self, by: f32) -> Frame {
        Frame {
            x: self.x + by,
            width: (self.width - by).max(40.0),
            ..self.clone()
        }
    }

    fn inside(&self, decor: usize, left: f32, right: f32) -> Frame {
        let mut inner = self.indent(left);
        inner.width = (inner.width - right).max(40.0);
        inner.decor.push(decor);
        inner
    }
}

pub struct Layout<'a> {
    options: &'a Options,
    assets: &'a dyn AssetSource,
    /// The height of a page's text block, which nothing may exceed.
    page_height: f32,
    pub pictures: Vec<PdfPicture>,
    picture_ids: HashMap<String, Option<usize>>,
    pub decors: Vec<Decor>,
    /// The contents list: level and text of each heading, in order.
    pub headings: Vec<(u8, String)>,
    next_heading: usize,
    pub missing: usize,
    /// The fallback faces of this file.
    pub fonts: Fonts,
}

fn wash(colour: [f32; 3], share: f32) -> [f32; 3] {
    colour.map(|channel| 1.0 - share * (1.0 - channel))
}

fn gap(height: f32, decor: &[usize]) -> Item {
    let mut item = Item::new(height, decor);
    item.kind = Kind::Gap;
    item
}

/// A pad inside a container: kept at a page's top, so the ground has room.
fn pad(height: f32, decor: &[usize]) -> Item {
    Item::new(height, decor)
}

impl<'a> Layout<'a> {
    pub fn new(
        options: &'a Options,
        assets: &'a dyn AssetSource,
        page_height: f32,
        headings: Vec<(u8, String)>,
        fonts: Fonts,
    ) -> Self {
        Self {
            options,
            assets,
            page_height,
            pictures: Vec::new(),
            picture_ids: HashMap::new(),
            decors: Vec::new(),
            headings,
            next_heading: 0,
            missing: 0,
            fonts,
        }
    }

    /// One text in one style, as runs.
    pub fn text(&mut self, text: &str, style: &Style) -> Vec<(Vec<u8>, Style)> {
        let shaped = self.fonts.paragraph(&[(text.to_string(), style.clone())]);
        self.missing += shaped.missing;
        shaped.runs
    }

    /// The running header: the title on one line, cut at the column.
    /// Its missing characters were counted with the title.
    pub fn header_line(&mut self, title: &str, width: f32) -> Option<Line> {
        if title.is_empty() {
            return None;
        }
        let style = Style::plain(Font::Regular, 8.0, MUTED);
        let runs = self.fonts.paragraph(&[(title.to_string(), style)]).runs;
        wrap(&runs, width).into_iter().next()
    }

    /// The width a text takes in a style, without counting what is missing.
    fn measure(&mut self, text: &str, style: &Style) -> f32 {
        self.fonts
            .paragraph(&[(text.to_string(), style.clone())])
            .runs
            .iter()
            .map(|(bytes, style)| style.width(bytes))
            .sum()
    }

    fn runs(&mut self, content: &[Inline], base: &Style) -> Vec<(Vec<u8>, Style)> {
        let mut parts: Vec<(String, Style)> = Vec::new();
        for inline in content {
            match inline {
                Inline::Break => parts.push(("\n".to_string(), base.clone())),
                Inline::Text(text, marks) => {
                    let mut style = base.clone();
                    style.font = if marks.code {
                        Font::Mono
                    } else {
                        let bold = marks.bold || matches!(base.font, Font::Bold | Font::BoldItalic);
                        let italic =
                            marks.italic || matches!(base.font, Font::Italic | Font::BoldItalic);
                        Font::of(bold, italic)
                    };
                    if marks.code {
                        style.size = base.size * 0.9;
                        style.code = true;
                    }
                    style.strike = marks.strike;
                    style.highlight = marks.highlight;
                    if let Some(url) = marks.link.as_deref().and_then(safe_link) {
                        style.link = Some(url.to_string());
                        style.colour = LINK;
                    }
                    // A tab or a newline inside a run is a space on paper.
                    let text = text.replace(['\n', '\t'], " ");
                    parts.push((text, style));
                }
            }
        }
        let shaped = self.fonts.paragraph(&parts);
        self.missing += shaped.missing;
        shaped.runs
    }

    /// Lines of styled text as items, one per line.
    fn lines(
        &self,
        lines: Vec<Line>,
        x: f32,
        size: f32,
        frame: &Frame,
        centred: Option<f32>,
    ) -> Vec<Item> {
        let height = size * LEADING;
        lines
            .into_iter()
            .map(|line| {
                let mut item = Item::new(height, &frame.decor);
                let x = match centred {
                    Some(width) => x + (width - line.width).max(0.0) / 2.0,
                    // A right-to-left paragraph sits against the right edge.
                    None if line.rtl() => x + (frame.x + frame.width - x - line.width).max(0.0),
                    None => x,
                };
                item.draws.push(Draw::Text {
                    x,
                    baseline: height * 0.5 + size * 0.33,
                    line,
                });
                item
            })
            .collect()
    }

    /// A paragraph's lines, held so that one line is never left alone at
    /// the foot or the head of a page.
    fn paragraph(&mut self, content: &[Inline], base: &Style, frame: &Frame, out: &mut Vec<Item>) {
        let runs = self.runs(content, base);
        let lines = wrap(&runs, frame.width);
        let mut items = self.lines(lines, frame.x, base.size, frame, None);
        let count = items.len();
        if count >= 2 {
            items[0].keep_with_next = true;
            items[count - 2].keep_with_next = true;
        }
        out.extend(items);
    }

    fn body_style(frame: &Frame) -> Style {
        if frame.quoted {
            Style::plain(Font::Italic, BODY, MUTED)
        } else {
            Style::plain(Font::Regular, BODY, TEXT)
        }
    }

    pub fn title(&mut self, title: &str, out: &mut Vec<Item>, x: f32, width: f32) {
        let frame = Frame {
            x,
            width,
            decor: Vec::new(),
            quoted: false,
        };
        let style = Style::plain(Font::Bold, 22.0, [0.067, 0.094, 0.153]);
        let runs = self.text(title, &style);
        let lines = wrap(&runs, width);
        out.extend(self.lines(lines, x, 22.0, &frame, None));
        let mut rule = Item::new(14.0, &[]);
        rule.draws.push(Draw::Stroke {
            x1: x,
            y1: 6.0,
            x2: x + width,
            y2: 6.0,
            width: 0.75,
            colour: RULE,
            dashed: false,
        });
        out.push(rule);
        out.push(gap(8.0, &[]));
    }

    pub fn blocks(&mut self, blocks: &[Block], x: f32, width: f32, out: &mut Vec<Item>) {
        let frame = Frame {
            x,
            width,
            decor: Vec::new(),
            quoted: false,
        };
        self.flow(blocks, &frame, out);
    }

    fn flow(&mut self, blocks: &[Block], frame: &Frame, out: &mut Vec<Item>) {
        for block in blocks {
            self.block(block, frame, out);
        }
    }

    fn block(&mut self, block: &Block, frame: &Frame, out: &mut Vec<Item>) {
        let decor = frame.decor.clone();
        match block {
            Block::Paragraph(content) => {
                if content.is_empty() {
                    out.push(gap(BODY * LEADING, &decor));
                    return;
                }
                let base = Self::body_style(frame);
                self.paragraph(content, &base, frame, out);
                out.push(gap(6.0, &decor));
            }
            Block::Heading(level, content) => self.heading(*level, content, frame, out),
            Block::Code { text, .. } => self.code(text, frame, out),
            Block::Rule => {
                let mut item = Item::new(16.0, &decor);
                item.draws.push(Draw::Stroke {
                    x1: frame.x,
                    y1: 8.0,
                    x2: frame.x + frame.width,
                    y2: 8.0,
                    width: 0.75,
                    colour: RULE,
                    dashed: false,
                });
                out.push(item);
            }
            Block::Quote(children) => {
                let id = self.decor(frame.x, frame.width, None, Some((RULE, 2.5)));
                let mut inner = frame.inside(id, 12.0, 0.0);
                inner.quoted = true;
                out.push(pad(2.0, &inner.decor));
                self.flow(children, &inner, out);
                trim_gap(out);
                out.push(pad(2.0, &inner.decor));
                out.push(gap(8.0, &decor));
            }
            Block::BulletList(items) | Block::TaskList(items) => {
                self.list(items, None, frame, 0, out);
                out.push(gap(4.0, &decor));
            }
            Block::OrderedList { start, items } => {
                self.list(items, Some(*start), frame, 0, out);
                out.push(gap(4.0, &decor));
            }
            Block::Table(rows) => {
                self.table(rows, frame, out);
                out.push(gap(10.0, &decor));
            }
            Block::Image {
                asset,
                job,
                alt,
                width,
            } => {
                self.image(asset, !job.is_empty(), alt, *width, frame, out);
                out.push(gap(8.0, &decor));
            }
            Block::Callout(kind, children) => self.callout(*kind, children, frame, out),
            Block::Details(summary, children) => {
                let style = Style::plain(Font::Bold, BODY, TEXT);
                let runs = self.text(summary, &style);
                let mut lines = self.lines(wrap(&runs, frame.width), frame.x, BODY, frame, None);
                for line in &mut lines {
                    line.keep_with_next = true;
                }
                out.extend(lines);
                out.push(gap(3.0, &decor));
                let id = self.decor(frame.x + 1.0, frame.width, None, Some((RULE, 1.0)));
                let inner = frame.inside(id, 12.0, 0.0);
                self.flow(children, &inner, out);
                trim_gap(out);
                out.push(gap(8.0, &decor));
            }
            Block::Columns(columns) => self.columns(columns, frame, out),
            Block::PageBreak => {
                let mut item = Item::new(0.0, &decor);
                item.kind = Kind::PageBreak;
                out.push(item);
            }
            Block::Toc => self.toc(frame, out),
            Block::LinkCard(href) => {
                self.link_card(href, frame, out);
                out.push(gap(8.0, &decor));
            }
        }
    }

    fn decor(
        &mut self,
        x: f32,
        w: f32,
        fill: Option<[f32; 3]>,
        bar: Option<([f32; 3], f32)>,
    ) -> usize {
        self.decors.push(Decor { x, w, fill, bar });
        self.decors.len() - 1
    }

    fn heading(&mut self, level: u8, content: &[Inline], frame: &Frame, out: &mut Vec<Item>) {
        let size = match level {
            1 => 17.0,
            2 => 13.5,
            _ => 11.5,
        };
        out.push(gap(
            match level {
                1 => 14.0,
                2 => 10.0,
                _ => 7.0,
            },
            &frame.decor,
        ));
        let colour = match level {
            1 => [0.067, 0.094, 0.153],
            2 => [0.122, 0.161, 0.216],
            _ => [0.216, 0.255, 0.32],
        };
        let base = Style::plain(Font::Bold, size, colour);
        let runs = self.runs(content, &base);
        let mut items = self.lines(wrap(&runs, frame.width), frame.x, size, frame, None);
        for item in &mut items {
            item.keep_with_next = true;
        }
        if !js_trim(&plain(content)).is_empty() && self.next_heading < self.headings.len() {
            if let Some(first) = items.first_mut() {
                first.anchors.push((self.next_heading, 0.0));
            }
            self.next_heading += 1;
        }
        out.extend(items);
        let mut after = gap(4.0, &frame.decor);
        after.keep_with_next = true;
        out.push(after);
    }

    fn code(&mut self, text: &str, frame: &Frame, out: &mut Vec<Item>) {
        let id = self.decor(frame.x, frame.width, Some(CODE_GROUND), None);
        let inner = frame.inside(id, 8.0, 8.0);
        let size = 8.6;
        let mut style = Style::plain(Font::Mono, size, TEXT);
        style.keep_spaces = true;
        let mut opening = pad(6.0, &inner.decor);
        opening.keep_with_next = true;
        out.push(opening);
        let first = out.len();
        for source in text.split('\n') {
            // Kept spaces: indentation reads as written, and a line too long
            // for the column breaks where it must.
            let runs = self.text(&source.replace('\t', "    "), &style);
            let lines = wrap(&runs, inner.width);
            out.extend(
                self.lines(lines, inner.x, size, &inner, None)
                    .into_iter()
                    .map(|mut item| {
                        item.height = size * 1.4;
                        if let Some(Draw::Text { baseline, .. }) = item.draws.first_mut() {
                            *baseline = size * 1.4 * 0.5 + size * 0.3;
                        }
                        item
                    }),
            );
        }
        // A short block stays whole; a long one leaves at least two lines
        // on each side of a page break.
        let count = out.len() - first;
        for (index, line) in out[first..].iter_mut().enumerate() {
            line.keep_with_next = count <= 8 || index == 0 || index + 2 >= count;
        }
        out.push(pad(6.0, &inner.decor));
        out.push(gap(8.0, &frame.decor));
    }

    fn list(
        &mut self,
        items: &[ListItem],
        start: Option<u64>,
        frame: &Frame,
        depth: usize,
        out: &mut Vec<Item>,
    ) {
        let inner = frame.indent(LIST_INDENT);
        for (index, item) in items.iter().enumerate() {
            let (first, rest) = match item.blocks.split_first() {
                Some((Block::Paragraph(content), rest)) => (content.as_slice(), rest),
                _ => (&[][..], item.blocks.as_slice()),
            };
            let base = Self::body_style(frame);
            let before = out.len();
            if first.is_empty() {
                let mut empty = Item::new(BODY * LEADING, &frame.decor);
                empty.keep_with_next = !rest.is_empty();
                out.push(empty);
            } else {
                self.paragraph(first, &base, &inner, out);
            }
            let size = BODY;
            let baseline = size * LEADING * 0.5 + size * 0.33;
            let marker = &mut out[before];
            match (item.checked, start) {
                (Some(checked), _) => marker.draws.push(Draw::Check {
                    x: frame.x + 4.0,
                    y: baseline - size * 0.72,
                    size: size * 0.78,
                    checked,
                }),
                (None, Some(start)) => {
                    let number = format!("{}.", start.saturating_add(index as u64));
                    let bytes = number.into_bytes();
                    let style = Style::plain(Font::Regular, size, base.colour);
                    let width = style.font.width(&bytes, size);
                    marker.draws.push(Draw::Text {
                        x: frame.x + LIST_INDENT - 5.0 - width,
                        baseline,
                        line: Line {
                            width,
                            pieces: vec![super::text::Piece {
                                x: 0.0,
                                bytes,
                                style,
                            }],
                        },
                    });
                }
                (None, None) => {
                    let glyph = [0x95u8, 0x96, 0xB7][depth % 3];
                    let style = Style::plain(Font::Regular, size, base.colour);
                    marker.draws.push(Draw::Text {
                        x: frame.x + 6.0,
                        baseline,
                        line: Line {
                            width: style.font.width(&[glyph], size),
                            pieces: vec![super::text::Piece {
                                x: 0.0,
                                bytes: vec![glyph],
                                style,
                            }],
                        },
                    });
                }
            }
            out.push(gap(2.5, &frame.decor));
            for block in rest {
                match block {
                    Block::BulletList(nested) | Block::TaskList(nested) => {
                        self.list(nested, None, &inner, depth + 1, out);
                    }
                    Block::OrderedList { start, items } => {
                        self.list(items, Some(*start), &inner, depth + 1, out);
                    }
                    other => self.block(other, &inner, out),
                }
            }
        }
    }

    fn cell_lines(&mut self, cell: &Cell, header: bool, width: f32) -> Vec<Line> {
        let font = if header { Font::Bold } else { Font::Regular };
        let base = Style::plain(font, TABLE_TEXT, TEXT);
        let runs = self.runs(&cell.content, &base);
        wrap(&runs, width)
    }

    /// Column widths: each column's natural width, shared out across the
    /// frame, and never narrower than its longest word.
    fn column_widths(&mut self, rows: &[Vec<Cell>], columns: usize, width: f32) -> Vec<f32> {
        let mut natural = vec![24.0f32; columns];
        let mut least = vec![24.0f32; columns];
        for (index, row) in rows.iter().enumerate() {
            let font = if index == 0 {
                Font::Bold
            } else {
                Font::Regular
            };
            let style = Style::plain(font, TABLE_TEXT, TEXT);
            for (column, cell) in row.iter().enumerate().take(columns) {
                let text = plain(&cell.content);
                let full = self.measure(&text, &style) + 2.0 * CELL_PAD;
                let mut word = 0.0f32;
                for part in text.split(' ') {
                    word = word.max(self.measure(part, &style));
                }
                let word = word + 2.0 * CELL_PAD;
                natural[column] = natural[column].max(full.min(width));
                least[column] = least[column].max(word.min(width / columns as f32));
            }
        }
        let total: f32 = natural.iter().sum();
        let mut widths: Vec<f32> = natural.iter().map(|w| w / total * width).collect();
        // Give the narrowest their longest word, taken from the widest.
        for column in 0..columns {
            if widths[column] < least[column] {
                let short = least[column] - widths[column];
                widths[column] = least[column];
                let widest = (0..columns)
                    .max_by(|a, b| widths[*a].total_cmp(&widths[*b]))
                    .unwrap_or(column);
                if widest != column {
                    widths[widest] = (widths[widest] - short).max(least[widest]);
                }
            }
        }
        let sum: f32 = widths.iter().sum();
        widths.iter().map(|w| w * width / sum).collect()
    }

    fn table(&mut self, rows: &[Vec<Cell>], frame: &Frame, out: &mut Vec<Item>) {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let widths = self.column_widths(rows, columns, frame.width);
        let height_of = |lines: usize| lines.max(1) as f32 * TABLE_TEXT * LEADING + 2.0 * CELL_PAD;
        let mut header: Option<Box<Item>> = None;
        for (index, row) in rows.iter().enumerate() {
            let is_header = index == 0;
            let empty = Cell {
                align: CellAlign::Default,
                content: Vec::new(),
            };
            let mut cells = Vec::new();
            for (column, width) in widths.iter().enumerate() {
                let cell = row.get(column).unwrap_or(&empty);
                cells.push((
                    cell.align,
                    self.cell_lines(cell, is_header, width - 2.0 * CELL_PAD),
                ));
            }
            let height = cells
                .iter()
                .map(|(_, lines)| height_of(lines.len()))
                .fold(0.0, f32::max)
                .min(self.page_height);
            let mut item = Item::new(height, &frame.decor);
            if is_header {
                item.draws.push(Draw::Fill {
                    x: frame.x,
                    y: 0.0,
                    w: frame.width,
                    h: height,
                    colour: CODE_GROUND,
                });
            }
            let mut x = frame.x;
            for ((align, lines), width) in cells.into_iter().zip(&widths) {
                let leading = TABLE_TEXT * LEADING;
                for (row_line, line) in lines.into_iter().enumerate() {
                    let room = width - 2.0 * CELL_PAD;
                    let offset = match align {
                        CellAlign::Center => (room - line.width).max(0.0) / 2.0,
                        CellAlign::Right => (room - line.width).max(0.0),
                        _ => 0.0,
                    };
                    let baseline =
                        CELL_PAD + leading * row_line as f32 + leading * 0.5 + TABLE_TEXT * 0.33;
                    if baseline > height {
                        break;
                    }
                    item.draws.push(Draw::Text {
                        x: x + CELL_PAD + offset,
                        baseline,
                        line,
                    });
                }
                x += width;
            }
            // The row's edges: its top, its bottom and every column rule.
            let stroke = |x1, y1, x2, y2| Draw::Stroke {
                x1,
                y1,
                x2,
                y2,
                width: 0.5,
                colour: RULE,
                dashed: false,
            };
            item.draws
                .push(stroke(frame.x, 0.0, frame.x + frame.width, 0.0));
            item.draws
                .push(stroke(frame.x, height, frame.x + frame.width, height));
            let mut x = frame.x;
            item.draws.push(stroke(x, 0.0, x, height));
            for width in &widths {
                x += width;
                item.draws.push(stroke(x, 0.0, x, height));
            }
            if is_header {
                item.keep_with_next = rows.len() > 1;
                header = Some(Box::new(item.clone()));
            } else {
                item.header = header.clone();
            }
            out.push(item);
        }
    }

    fn picture(&mut self, asset: &str) -> Option<usize> {
        if let Some(known) = self.picture_ids.get(asset) {
            return *known;
        }
        let found = self
            .assets
            .load(asset)
            .and_then(|bytes| for_pdf(&bytes))
            .map(|picture| {
                self.pictures.push(picture);
                self.pictures.len() - 1
            });
        self.picture_ids.insert(asset.to_string(), found);
        found
    }

    fn caption(&mut self, text: &str, frame: &Frame, out: &mut Vec<Item>) {
        let style = Style::plain(Font::Italic, 9.0, MUTED);
        let runs = self.text(text, &style);
        let lines = wrap(&runs, frame.width);
        out.extend(self.lines(lines, frame.x, 9.0, frame, Some(frame.width)));
    }

    fn image(
        &mut self,
        asset: &str,
        pending: bool,
        alt: &str,
        width: Option<u32>,
        frame: &Frame,
        out: &mut Vec<Item>,
    ) {
        let alt = alt.trim();
        let Some(index) = self.picture(asset) else {
            let mut item = Item::new(56.0, &frame.decor);
            let dashed = |x1, y1, x2, y2| Draw::Stroke {
                x1,
                y1,
                x2,
                y2,
                width: 0.75,
                colour: RULE,
                dashed: true,
            };
            let (x, w) = (frame.x, frame.width);
            item.draws.extend([
                dashed(x, 2.0, x + w, 2.0),
                dashed(x, 54.0, x + w, 54.0),
                dashed(x, 2.0, x, 54.0),
                dashed(x + w, 2.0, x + w, 54.0),
            ]);
            let labels = &self.options.labels;
            let missing = if pending {
                &labels.pending_image
            } else {
                &labels.missing_image
            };
            let label = if alt.is_empty() {
                missing.clone()
            } else {
                format!("{alt} ({missing})")
            };
            let style = Style::plain(Font::Italic, 9.0, MUTED);
            let runs = self.text(&label, &style);
            if let Some(line) = wrap(&runs, w - 16.0).into_iter().next() {
                item.draws.push(Draw::Text {
                    x: x + (w - line.width).max(0.0) / 2.0,
                    baseline: 31.0,
                    line,
                });
            }
            out.push(item);
            return;
        };
        let picture = &self.pictures[index];
        let natural = picture.width as f32 * 0.75;
        let mut w = match width {
            Some(percent) => frame.width * percent as f32 / 100.0,
            None => natural.min(frame.width),
        };
        let mut h = w * picture.height as f32 / picture.width.max(1) as f32;
        let limit = self.page_height * 0.8;
        if h > limit {
            w *= limit / h;
            h = limit;
        }
        let mut item = Item::new(h + 4.0, &frame.decor);
        item.draws.push(Draw::Picture {
            x: frame.x + (frame.width - w) / 2.0,
            y: 2.0,
            w,
            h,
            index,
        });
        item.keep_with_next = !alt.is_empty();
        out.push(item);
        if !alt.is_empty() {
            out.push(pad(3.0, &frame.decor));
            self.caption(alt, frame, out);
        }
    }

    fn callout(
        &mut self,
        kind: CalloutKind,
        children: &[Block],
        frame: &Frame,
        out: &mut Vec<Item>,
    ) {
        let tint = kind.tint();
        let id = self.decor(
            frame.x,
            frame.width,
            Some(wash(tint, 0.09)),
            Some((tint, 3.0)),
        );
        let inner = frame.inside(id, 14.0, 10.0);
        out.push(pad(8.0, &inner.decor));
        let label = self.options.labels.callout(kind).to_string();
        let style = Style::plain(Font::Bold, 9.5, tint);
        let runs = self.text(&label, &style);
        let mut lines = self.lines(wrap(&runs, inner.width), inner.x, 9.5, &inner, None);
        for line in &mut lines {
            line.keep_with_next = true;
        }
        out.extend(lines);
        out.push(pad(2.0, &inner.decor));
        self.flow(children, &inner, out);
        trim_gap(out);
        out.push(pad(8.0, &inner.decor));
        out.push(gap(10.0, &frame.decor));
    }

    fn columns(&mut self, columns: &[Vec<Block>], frame: &Frame, out: &mut Vec<Item>) {
        if columns.is_empty() {
            return;
        }
        let gutter = 16.0;
        let count = columns.len() as f32;
        let width = ((frame.width - gutter * (count - 1.0)) / count).max(40.0);
        let (heading, missing) = (self.next_heading, self.missing);
        let mut laid: Vec<Vec<Item>> = Vec::new();
        for (index, column) in columns.iter().enumerate() {
            let mut inner = frame.clone();
            inner.x = frame.x + index as f32 * (width + gutter);
            inner.width = width;
            let mut items = Vec::new();
            self.flow(column, &inner, &mut items);
            trim_gap(&mut items);
            while items.first().is_some_and(|item| item.kind == Kind::Gap) {
                items.remove(0);
            }
            items.retain(|item| item.kind != Kind::PageBreak);
            laid.push(items);
        }
        let tallest = laid
            .iter()
            .map(|items| items.iter().map(|item| item.height).sum::<f32>())
            .fold(0.0, f32::max);
        if tallest > self.page_height * 0.9 {
            // Taller than a page: side by side cannot be printed, so the
            // columns follow one another at the full width.
            self.next_heading = heading;
            self.missing = missing;
            for (index, column) in columns.iter().enumerate() {
                if index > 0 {
                    out.push(gap(10.0, &frame.decor));
                }
                self.flow(column, frame, out);
            }
            return;
        }
        let mut item = Item::new(tallest, &frame.decor);
        for items in laid {
            let mut y = 0.0;
            let placed: Vec<(&Item, f32)> = items
                .iter()
                .map(|child| {
                    let at = y;
                    y += child.height;
                    (child, at)
                })
                .collect();
            item.draws
                .extend(compose(&placed, &self.decors, &frame.decor));
            for (child, at) in placed {
                for (anchor, offset) in &child.anchors {
                    item.anchors.push((*anchor, at + offset));
                }
            }
        }
        out.push(item);
        out.push(gap(8.0, &frame.decor));
    }

    fn toc(&mut self, frame: &Frame, out: &mut Vec<Item>) {
        let title = Style::plain(Font::Bold, 13.0, [0.067, 0.094, 0.153]);
        let label = self.options.labels.contents.clone();
        let runs = self.text(&label, &title);
        let mut lines = self.lines(wrap(&runs, frame.width), frame.x, 13.0, frame, None);
        for line in &mut lines {
            line.keep_with_next = true;
        }
        out.extend(lines);
        out.push(gap(4.0, &frame.decor));
        let number_room = 28.0;
        for (anchor, (level, text)) in self.headings.clone().into_iter().enumerate() {
            let indent = 14.0 * f32::from(level.saturating_sub(1));
            let font = if level == 1 {
                Font::Bold
            } else {
                Font::Regular
            };
            let style = Style::plain(font, BODY, TEXT);
            let runs = self.text(&text, &style);
            let width = frame.width - indent - number_room;
            let lines = wrap(&runs, width);
            let count = lines.len();
            let x = frame.x + indent;
            let mut items = self.lines(lines, x, BODY, frame, None);
            for (index, item) in items.iter_mut().enumerate() {
                item.draws.push(Draw::Link {
                    x,
                    y: 0.0,
                    w: frame.width - indent,
                    h: item.height,
                    target: Target::Anchor(anchor),
                });
                if index + 1 == count {
                    let end = match item.draws.first() {
                        Some(Draw::Text { line, .. }) => x + line.width,
                        _ => x,
                    };
                    item.draws.push(Draw::PageOf {
                        from: end + 4.0,
                        right: frame.x + frame.width,
                        baseline: item.height * 0.5 + BODY * 0.33,
                        anchor,
                        style: Style::plain(Font::Regular, BODY, MUTED),
                    });
                } else {
                    item.keep_with_next = true;
                }
            }
            out.extend(items);
            out.push(gap(if level == 1 { 3.0 } else { 1.0 }, &frame.decor));
        }
        out.push(gap(10.0, &frame.decor));
    }

    fn link_card(&mut self, href: &str, frame: &Frame, out: &mut Vec<Item>) {
        let host = href
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split(['/', '?', '#']).next())
            .unwrap_or(href)
            .to_string();
        let inner = frame.width - 20.0;
        let host_runs = self.text(&host, &Style::plain(Font::Bold, 10.0, TEXT));
        let mut link_style = Style::plain(Font::Regular, 8.5, LINK);
        link_style.link = Some(href.to_string());
        let url_runs = self.text(href, &link_style);
        let mut lines: Vec<(Line, f32)> = wrap(&host_runs, inner)
            .into_iter()
            .map(|line| (line, 10.0))
            .collect();
        lines.extend(wrap(&url_runs, inner).into_iter().map(|line| (line, 8.5)));
        let mut y = 9.0;
        let mut item = Item::new(0.0, &frame.decor);
        let mut texts = Vec::new();
        for (line, size) in lines {
            let height = size * LEADING;
            texts.push(Draw::Text {
                x: frame.x + 10.0,
                baseline: y + height * 0.5 + size * 0.33,
                line,
            });
            y += height;
        }
        let height = y + 9.0;
        item.height = height + 2.0;
        item.draws.push(Draw::Fill {
            x: frame.x,
            y: 1.0,
            w: frame.width,
            h: height,
            colour: [0.976, 0.980, 0.984],
        });
        for (x1, y1, x2, y2) in [
            (frame.x, 1.0, frame.x + frame.width, 1.0),
            (frame.x, 1.0 + height, frame.x + frame.width, 1.0 + height),
            (frame.x, 1.0, frame.x, 1.0 + height),
            (
                frame.x + frame.width,
                1.0,
                frame.x + frame.width,
                1.0 + height,
            ),
        ] {
            item.draws.push(Draw::Stroke {
                x1,
                y1,
                x2,
                y2,
                width: 0.75,
                colour: RULE,
                dashed: false,
            });
        }
        item.draws.extend(texts);
        if let Some(url) = safe_link(href) {
            item.draws.push(Draw::Link {
                x: frame.x,
                y: 1.0,
                w: frame.width,
                h: height,
                target: Target::Uri(url.to_string()),
            });
        }
        out.push(item);
    }
}

/// A trailing gap inside a container would widen its ground for nothing.
fn trim_gap(out: &mut Vec<Item>) {
    while out.last().is_some_and(|item| item.kind == Kind::Gap) {
        out.pop();
    }
}

/// Items placed at `y`, drawn: each container's ground and rule behind the
/// share of it these items hold, outermost first, then the items. `outer`
/// is the containers the caller draws itself.
pub fn compose(placed: &[(&Item, f32)], decors: &[Decor], outer: &[usize]) -> Vec<Draw> {
    let mut extents: std::collections::BTreeMap<usize, (f32, f32)> = Default::default();
    for (item, y) in placed {
        for id in &item.decor {
            if outer.contains(id) {
                continue;
            }
            let entry = extents.entry(*id).or_insert((*y, *y + item.height));
            entry.0 = entry.0.min(*y);
            entry.1 = entry.1.max(*y + item.height);
        }
    }
    let mut draws = Vec::new();
    for (id, (top, bottom)) in extents {
        let Some(decor) = decors.get(id) else {
            continue;
        };
        if let Some(colour) = decor.fill {
            draws.push(Draw::Fill {
                x: decor.x,
                y: top,
                w: decor.w,
                h: bottom - top,
                colour,
            });
        }
        if let Some((colour, width)) = decor.bar {
            draws.push(Draw::Fill {
                x: decor.x,
                y: top,
                w: width,
                h: bottom - top,
                colour,
            });
        }
    }
    for (item, y) in placed {
        draws.extend(item.draws.iter().map(|draw| draw.shifted(0.0, *y)));
    }
    draws
}
