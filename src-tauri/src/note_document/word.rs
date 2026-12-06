//! A note as a Word file (`.docx`), written by hand (ECMA-376).
//!
//! Structure, not styled text, so the file behaves like one written in a
//! word processor:
//!
//! - **Named styles.** Title, Heading 1 to 3 (with outline levels, so the
//!   navigation pane and a table of contents work), Normal, Quote, Code,
//!   Caption, List Paragraph, TOC 1 to 3, Header and Footer.
//! - **Real lists.** A numbering part: bullets share one definition, each
//!   numbered list has its own instance that starts where the note says, and
//!   nesting is the level, not an indent. A task is a box glyph and its text.
//! - **Real tables**, with a header row that repeats on every page.
//! - **Embedded pictures** (`word/media/`), sized as a share of the column
//!   they sit in, captioned.
//! - **Containers as one-cell tables.** A callout is tinted with a coloured
//!   rule on its left, a collapsible is printed open under its summary, and
//!   columns are a borderless table with one cell per column, so the split
//!   is the author's, in every reader, and containers nest.
//! - **A table of contents field** (`TOC \o "1-3" \h`) over bookmarked
//!   headings, its entries already written so it reads before the reader
//!   updates it, and a page break that is a page break.
//! - A running header with the title, page numbers in the footer, the paper
//!   the person chose, and Word's current compatibility mode, so it opens
//!   without a banner.
//!
//! Every run is escaped and stripped of what XML 1.0 refuses
//! ([`crate::docx::xml_text`]), so no note can break the file.

use std::collections::HashMap;
use std::io::{Cursor, Write};

use super::assets::{for_word, AssetSource, WordPicture};
use super::{
    plain, safe_link, Block, CalloutKind, Cell, CellAlign, Inline, ListItem, Marks, Options,
};
use crate::docx::xml_text;
use crate::domain::types::AppError;

/// Page margins: 2.5 cm on every side, header and footer 1.25 cm in.
const MARGIN: u32 = 1417;
const HEADER: u32 = 709;
/// Twips to EMU (English Metric Units, the unit of DrawingML).
const EMU_PER_TWIP: u64 = 635;
/// A picture with no width of its own is shown at 96 dpi.
const EMU_PER_PIXEL: u64 = 9525;
/// One level of list indentation.
const LIST_INDENT: u32 = 720;

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";

fn hex([r, g, b]: [f32; 3]) -> String {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

/// A tint laid on white at `share` (the editor's 9 %).
fn wash(colour: [f32; 3], share: f32) -> [f32; 3] {
    colour.map(|channel| 1.0 - share * (1.0 - channel))
}

/// Where a block is written: how wide the column is, how deep in lists, and
/// whether it is quoted.
#[derive(Clone, Copy)]
struct Place {
    width: u32,
    depth: u32,
    quoted: bool,
}

struct Writer<'a> {
    options: &'a Options,
    assets: &'a dyn AssetSource,
    links: Vec<String>,
    /// Ordered lists in order of appearance: (level, start).
    ordered: Vec<(u32, u64)>,
    pictures: Vec<WordPicture>,
    picture_ids: HashMap<String, Option<usize>>,
    drawings: u32,
    bookmarks: u32,
    /// The contents list's entries: level, bookmark, text.
    headings: Vec<(u8, String, String)>,
}

fn run(text: &str, marks: &Marks, extra: &str) -> String {
    let mut properties = String::new();
    if marks.link.is_some() && !extra.contains("rStyle") {
        properties.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
    }
    if marks.code {
        properties.push_str("<w:rStyle w:val=\"CodeChar\"/>");
    }
    properties.push_str(extra);
    if marks.bold {
        properties.push_str("<w:b/>");
    }
    if marks.italic {
        properties.push_str("<w:i/>");
    }
    if marks.strike {
        properties.push_str("<w:strike/>");
    }
    if marks.highlight {
        properties.push_str("<w:highlight w:val=\"yellow\"/>");
    }
    let properties = if properties.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{properties}</w:rPr>")
    };
    format!(
        "<w:r>{properties}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
        xml_text(text)
    )
}

fn paragraph(properties: &str, runs: &str) -> String {
    if properties.is_empty() {
        format!("<w:p>{runs}</w:p>")
    } else {
        format!("<w:p><w:pPr>{properties}</w:pPr>{runs}</w:p>")
    }
}

/// A small gap after a table, which Word also needs between two tables
/// and at the end of a cell.
const SPACER: &str = "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"160\" w:lineRule=\"exact\"/></w:pPr></w:p>";

impl Writer<'_> {
    fn runs(&mut self, content: &[Inline]) -> String {
        let mut out = String::new();
        for inline in content {
            match inline {
                Inline::Break => out.push_str("<w:r><w:br/></w:r>"),
                Inline::Text(text, marks) => match marks.link.as_deref().and_then(safe_link) {
                    Some(url) => {
                        self.links.push(url.to_string());
                        out.push_str(&format!(
                            "<w:hyperlink r:id=\"rLink{}\" w:history=\"1\">{}</w:hyperlink>",
                            self.links.len(),
                            run(text, marks, "")
                        ));
                    }
                    None => {
                        let mut marks = marks.clone();
                        marks.link = None;
                        out.push_str(&run(text, &marks, ""));
                    }
                },
            }
        }
        out
    }

    fn style(&self, place: Place, style: &str) -> String {
        let style = if place.quoted && style == "Normal" {
            "Quote"
        } else {
            style
        };
        let mut properties = String::new();
        if style != "Normal" {
            properties.push_str(&format!("<w:pStyle w:val=\"{style}\"/>"));
        }
        if place.depth > 0 {
            properties.push_str(&format!(
                "<w:ind w:left=\"{}\"/>",
                place.depth * LIST_INDENT
            ));
        }
        properties
    }

    fn blocks(&mut self, blocks: &[Block], place: Place, out: &mut String) {
        let mut after_table = false;
        for block in blocks {
            let starts_table = matches!(
                block,
                Block::Table(_) | Block::Callout(..) | Block::Details(..) | Block::Columns(_)
            );
            if after_table && starts_table {
                out.push_str(SPACER);
            }
            after_table = self.block(block, place, out);
        }
        if after_table {
            out.push_str(SPACER);
        }
    }

    /// Writes one block; answers whether it ended on a table.
    fn block(&mut self, block: &Block, place: Place, out: &mut String) -> bool {
        match block {
            Block::Paragraph(content) => {
                let runs = self.runs(content);
                out.push_str(&paragraph(&self.style(place, "Normal"), &runs));
            }
            Block::Heading(level, content) => {
                self.bookmarks += 1;
                let id = self.bookmarks;
                let runs = self.runs(content);
                let text = plain(content).trim().to_string();
                if !text.is_empty() {
                    self.headings.push((*level, format!("_Toc{id}"), text));
                }
                out.push_str(&paragraph(
                    &format!("<w:pStyle w:val=\"Heading{level}\"/>"),
                    &format!(
                        "<w:bookmarkStart w:id=\"{id}\" w:name=\"_Toc{id}\"/>{runs}<w:bookmarkEnd w:id=\"{id}\"/>"
                    ),
                ));
            }
            Block::Code { text, .. } => {
                let mut runs = String::new();
                for (index, line) in text.split('\n').enumerate() {
                    if index > 0 {
                        runs.push_str("<w:r><w:br/></w:r>");
                    }
                    runs.push_str(&run(line, &Marks::default(), ""));
                }
                out.push_str(&paragraph(&self.style(place, "Code"), &runs));
            }
            Block::Rule => out.push_str(&paragraph(
                "<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"D1D5DB\"/></w:pBdr><w:spacing w:after=\"240\"/>",
                "",
            )),
            Block::Quote(children) => self.blocks(
                children,
                Place {
                    quoted: true,
                    ..place
                },
                out,
            ),
            Block::BulletList(items) => self.list(items, None, place, out),
            Block::TaskList(items) => self.list(items, None, place, out),
            Block::OrderedList { start, items } => {
                self.ordered.push((place.depth, *start));
                // numId 1 is the bullets; ordered list n is numId n + 1.
                let num = self.ordered.len() + 1;
                self.list(items, Some(num), place, out);
            }
            Block::Table(rows) => {
                self.table(rows, place, out);
                return true;
            }
            Block::Image {
                asset,
                job,
                alt,
                width,
            } => self.image(asset, !job.is_empty(), alt, *width, place, out),
            Block::Callout(kind, children) => {
                self.callout(*kind, children, place, out);
                return true;
            }
            Block::Details(summary, children) => {
                let mut inner = paragraph(
                    "<w:keepNext/>",
                    &run(summary, &Marks { bold: true, ..Marks::default() }, ""),
                );
                self.blocks(children, Self::inside(place, 360), &mut inner);
                out.push_str(&box_table(
                    place.width,
                    "<w:left w:val=\"single\" w:sz=\"12\" w:space=\"0\" w:color=\"D1D5DB\"/>",
                    None,
                    &[inner],
                ));
                return true;
            }
            Block::Columns(columns) => {
                self.columns(columns, place, out);
                return true;
            }
            Block::PageBreak => out.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>"),
            Block::Toc => out.push_str("<!--TOC-->"),
            Block::LinkCard(href) => {
                let host = href
                    .split("://")
                    .nth(1)
                    .and_then(|rest| rest.split(['/', '?', '#']).next())
                    .unwrap_or(href);
                let mut runs = run(host, &Marks { bold: true, ..Marks::default() }, "");
                runs.push_str("<w:r><w:br/></w:r>");
                runs.push_str(&self.runs(&[Inline::Text(
                    href.clone(),
                    Marks {
                        link: Some(href.clone()),
                        ..Marks::default()
                    },
                )]));
                out.push_str(&paragraph(
                    "<w:pStyle w:val=\"LinkCard\"/>",
                    &runs,
                ));
            }
        }
        false
    }

    /// The place inside a container whose cell margins take `inset` twips.
    fn inside(place: Place, inset: u32) -> Place {
        Place {
            width: place
                .width
                .saturating_sub(place.depth * LIST_INDENT + inset)
                .max(1440),
            depth: 0,
            quoted: false,
        }
    }

    fn list(&mut self, items: &[ListItem], num: Option<usize>, place: Place, out: &mut String) {
        for item in items {
            let (first, rest) = match item.blocks.split_first() {
                Some((Block::Paragraph(content), rest)) => (content.as_slice(), rest),
                _ => (&[][..], item.blocks.as_slice()),
            };
            let mut runs = String::new();
            if let Some(checked) = item.checked {
                runs.push_str(&run(
                    if checked { "\u{2611} " } else { "\u{2610} " },
                    &Marks::default(),
                    "",
                ));
            }
            runs.push_str(&self.runs(first));
            let style = if place.quoted {
                "Quote"
            } else {
                "ListParagraph"
            };
            let properties = match (item.checked, num) {
                (Some(_), _) => format!(
                    "<w:pStyle w:val=\"{style}\"/><w:ind w:left=\"{}\" w:hanging=\"360\"/>",
                    (place.depth + 1) * LIST_INDENT
                ),
                (None, Some(num)) => format!(
                    "<w:pStyle w:val=\"{style}\"/><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{num}\"/></w:numPr>",
                    place.depth.min(8)
                ),
                (None, None) => format!(
                    "<w:pStyle w:val=\"{style}\"/><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"1\"/></w:numPr>",
                    place.depth.min(8)
                ),
            };
            out.push_str(&paragraph(&properties, &runs));
            self.blocks(
                rest,
                Place {
                    depth: place.depth + 1,
                    ..place
                },
                out,
            );
        }
    }

    fn cell_runs(&mut self, cell: &Cell, header: bool) -> String {
        if header {
            let content: Vec<Inline> = cell
                .content
                .iter()
                .map(|inline| match inline {
                    Inline::Text(text, marks) => Inline::Text(
                        text.clone(),
                        Marks {
                            bold: true,
                            ..marks.clone()
                        },
                    ),
                    Inline::Break => Inline::Break,
                })
                .collect();
            self.runs(&content)
        } else {
            self.runs(&cell.content)
        }
    }

    fn table(&mut self, rows: &[Vec<Cell>], place: Place, out: &mut String) {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let width = place.width.saturating_sub(place.depth * LIST_INDENT);
        let column = width / columns as u32;
        let mut xml = format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"{width}\" w:type=\"dxa\"/>{}<w:tblLayout w:type=\"fixed\"/><w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>",
            if place.depth > 0 {
                format!("<w:tblInd w:w=\"{}\" w:type=\"dxa\"/>", place.depth * LIST_INDENT)
            } else {
                String::new()
            }
        );
        for _ in 0..columns {
            xml.push_str(&format!("<w:gridCol w:w=\"{column}\"/>"));
        }
        xml.push_str("</w:tblGrid>");
        for (index, row) in rows.iter().enumerate() {
            let header = index == 0;
            xml.push_str(if header {
                "<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>"
            } else {
                "<w:tr><w:trPr><w:cantSplit/></w:trPr>"
            });
            for position in 0..columns {
                let empty = Cell {
                    align: CellAlign::Default,
                    content: Vec::new(),
                };
                let cell = row.get(position).unwrap_or(&empty);
                let runs = self.cell_runs(cell, header);
                let jc = match cell.align {
                    CellAlign::Center => "<w:jc w:val=\"center\"/>",
                    CellAlign::Right => "<w:jc w:val=\"right\"/>",
                    _ => "",
                };
                let shading = if header {
                    "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F4F6\"/>"
                } else {
                    ""
                };
                xml.push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:w=\"{column}\" w:type=\"dxa\"/>{shading}</w:tcPr>{}</w:tc>",
                    paragraph(&format!("<w:spacing w:before=\"40\" w:after=\"40\"/>{jc}"), &runs)
                ));
            }
            xml.push_str("</w:tr>");
        }
        xml.push_str("</w:tbl>");
        out.push_str(&xml);
    }

    fn callout(&mut self, kind: CalloutKind, children: &[Block], place: Place, out: &mut String) {
        let tint = kind.tint();
        let mut inner = paragraph(
            "<w:keepNext/><w:spacing w:after=\"60\"/>",
            &run(
                self.options.labels.callout(kind),
                &Marks {
                    bold: true,
                    ..Marks::default()
                },
                &format!("<w:color w:val=\"{}\"/>", hex(tint)),
            ),
        );
        self.blocks(children, Self::inside(place, 400), &mut inner);
        out.push_str(&box_table(
            place.width.saturating_sub(place.depth * LIST_INDENT),
            &format!(
                "<w:left w:val=\"single\" w:sz=\"24\" w:space=\"0\" w:color=\"{}\"/>",
                hex(tint)
            ),
            Some(&hex(wash(tint, 0.09))),
            &[inner],
        ));
    }

    fn columns(&mut self, columns: &[Vec<Block>], place: Place, out: &mut String) {
        if columns.is_empty() {
            return;
        }
        let width = place.width.saturating_sub(place.depth * LIST_INDENT);
        let each = width / columns.len() as u32;
        let cells: Vec<String> = columns
            .iter()
            .map(|blocks| {
                let mut inner = String::new();
                self.blocks(
                    blocks,
                    Place {
                        width: each.saturating_sub(240).max(720),
                        depth: 0,
                        quoted: false,
                    },
                    &mut inner,
                );
                inner
            })
            .collect();
        let mut xml = format!(
            "<w:tbl><w:tblPr><w:tblW w:w=\"{width}\" w:type=\"dxa\"/><w:tblBorders><w:top w:val=\"nil\"/><w:left w:val=\"nil\"/><w:bottom w:val=\"nil\"/><w:right w:val=\"nil\"/><w:insideH w:val=\"nil\"/><w:insideV w:val=\"nil\"/></w:tblBorders><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:left w:w=\"120\" w:type=\"dxa\"/><w:right w:w=\"120\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>"
        );
        for _ in &cells {
            xml.push_str(&format!("<w:gridCol w:w=\"{each}\"/>"));
        }
        xml.push_str("</w:tblGrid><w:tr>");
        for inner in cells {
            xml.push_str(&format!(
                "<w:tc><w:tcPr><w:tcW w:w=\"{each}\" w:type=\"dxa\"/></w:tcPr>{}</w:tc>",
                cell_body(inner)
            ));
        }
        xml.push_str("</w:tr></w:tbl>");
        out.push_str(&xml);
    }

    fn picture(&mut self, asset: &str) -> Option<usize> {
        if let Some(known) = self.picture_ids.get(asset) {
            return *known;
        }
        let found = self
            .assets
            .load(asset)
            .and_then(|bytes| for_word(&bytes))
            .map(|picture| {
                self.pictures.push(picture);
                self.pictures.len() - 1
            });
        self.picture_ids.insert(asset.to_string(), found);
        found
    }

    fn image(
        &mut self,
        asset: &str,
        pending: bool,
        alt: &str,
        width: Option<u32>,
        place: Place,
        out: &mut String,
    ) {
        let Some(index) = self.picture(asset) else {
            let labels = &self.options.labels;
            let mut text = if pending {
                labels.pending_image.clone()
            } else {
                labels.missing_image.clone()
            };
            if !alt.trim().is_empty() {
                text = format!("{} ({})", alt.trim(), text);
            }
            out.push_str(&paragraph(
                "<w:pStyle w:val=\"Caption\"/>",
                &run(&text, &Marks::default(), ""),
            ));
            return;
        };
        let picture = &self.pictures[index];
        let column =
            u64::from(place.width.saturating_sub(place.depth * LIST_INDENT)) * EMU_PER_TWIP;
        let natural = u64::from(picture.width) * EMU_PER_PIXEL;
        let cx = match width {
            Some(percent) => column * u64::from(percent) / 100,
            None => natural.min(column),
        }
        .max(1);
        let cy = (cx * u64::from(picture.height) / u64::from(picture.width.max(1))).max(1);
        self.drawings += 1;
        let id = self.drawings;
        let name = format!("Picture {id}");
        let descr = xml_text(alt.trim());
        let drawing = format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:docPr id=\"{id}\" name=\"{name}\" descr=\"{descr}\"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"{name}\" descr=\"{descr}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rImg{}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
            index + 1
        );
        let caption = !alt.trim().is_empty();
        out.push_str(&paragraph(
            &format!(
                "{}<w:spacing w:before=\"120\" w:after=\"{}\"/><w:jc w:val=\"center\"/>",
                if caption { "<w:keepNext/>" } else { "" },
                if caption { 60 } else { 200 }
            ),
            &drawing,
        ));
        if caption {
            out.push_str(&paragraph(
                "<w:pStyle w:val=\"Caption\"/><w:jc w:val=\"center\"/>",
                &run(alt.trim(), &Marks::default(), ""),
            ));
        }
    }

    /// The contents list: a TOC field whose entries are already written, so
    /// it reads before the reader updates it (Word does on opening).
    fn toc(&self, text_width: u32) -> String {
        let mut xml = String::from(
            "<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val=\"Table of Contents\"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>",
        );
        xml.push_str(&paragraph(
            "<w:pStyle w:val=\"TOCHeading\"/>",
            &run(&self.options.labels.contents, &Marks::default(), ""),
        ));
        let field_start = "<w:r><w:fldChar w:fldCharType=\"begin\" w:dirty=\"true\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> TOC \\o \"1-3\" \\h \\z \\u </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>";
        let tabs = format!(
            "<w:tabs><w:tab w:val=\"right\" w:leader=\"dot\" w:pos=\"{text_width}\"/></w:tabs>"
        );
        if self.headings.is_empty() {
            xml.push_str(&paragraph(
                &format!("<w:pStyle w:val=\"TOC1\"/>{tabs}"),
                &format!("{field_start}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"),
            ));
        }
        for (index, (level, bookmark, text)) in self.headings.iter().enumerate() {
            let mut runs = String::new();
            if index == 0 {
                runs.push_str(field_start);
            }
            runs.push_str(&format!(
                "<w:hyperlink w:anchor=\"{bookmark}\" w:history=\"1\">{}</w:hyperlink>",
                run(text, &Marks::default(), "")
            ));
            if index + 1 == self.headings.len() {
                runs.push_str("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
            }
            xml.push_str(&paragraph(
                &format!("<w:pStyle w:val=\"TOC{level}\"/>{tabs}"),
                &runs,
            ));
        }
        xml.push_str("</w:sdtContent></w:sdt>");
        xml
    }
}

/// A cell's blocks, ending on a paragraph as a cell must.
fn cell_body(inner: String) -> String {
    if inner.is_empty() {
        "<w:p/>".into()
    } else if inner.ends_with("</w:tbl>") {
        format!("{inner}<w:p/>")
    } else {
        inner
    }
}

/// A one-cell table: a callout or a collapsible.
fn box_table(width: u32, left: &str, fill: Option<&str>, cells: &[String]) -> String {
    let shading = fill
        .map(|fill| format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{fill}\"/>"))
        .unwrap_or_default();
    let mut xml = format!(
        "<w:tbl><w:tblPr><w:tblW w:w=\"{width}\" w:type=\"dxa\"/><w:tblBorders><w:top w:val=\"nil\"/>{left}<w:bottom w:val=\"nil\"/><w:right w:val=\"nil\"/><w:insideH w:val=\"nil\"/><w:insideV w:val=\"nil\"/></w:tblBorders><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:top w:w=\"100\" w:type=\"dxa\"/><w:left w:w=\"220\" w:type=\"dxa\"/><w:bottom w:w=\"40\" w:type=\"dxa\"/><w:right w:w=\"180\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w=\"{width}\"/></w:tblGrid>"
    );
    for inner in cells {
        xml.push_str(&format!(
            "<w:tr><w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/>{shading}</w:tcPr>{}</w:tc></w:tr>",
            cell_body(inner.clone())
        ));
    }
    xml.push_str("</w:tbl>");
    xml
}

fn numbering_xml(ordered: &[(u32, u64)]) -> String {
    const BULLETS: [&str; 3] = ["\u{2022}", "\u{25E6}", "\u{25AA}"];
    let mut bullets = String::new();
    let mut decimals = String::new();
    for level in 0..9u32 {
        let indent = (level + 1) * LIST_INDENT;
        bullets.push_str(&format!(
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{indent}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            BULLETS[level as usize % 3]
        ));
        decimals.push_str(&format!(
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%{}.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{indent}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            level + 1
        ));
    }
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering {NS}>\
<w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>{bullets}</w:abstractNum>\
<w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>{decimals}</w:abstractNum>\
<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>"
    );
    for (index, (level, start)) in ordered.iter().enumerate() {
        xml.push_str(&format!(
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"{}\"><w:startOverride w:val=\"{}\"/></w:lvlOverride></w:num>",
            index + 2,
            level.min(&8),
            start.clamp(&0, &32767)
        ));
    }
    xml.push_str("</w:numbering>");
    xml
}

fn styles_xml(text_width: u32) -> String {
    let heading = |id: u32, size: u32, before: u32, after: u32, colour: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{id}\"><w:name w:val=\"heading {id}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"9\"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{before}\" w:after=\"{after}\"/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Calibri\"/><w:b/><w:color w:val=\"{colour}\"/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            id - 1
        )
    };
    let toc = |level: u32| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"TOC{level}\"><w:name w:val=\"toc {level}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"39\"/><w:pPr><w:tabs><w:tab w:val=\"right\" w:leader=\"dot\" w:pos=\"{text_width}\"/></w:tabs><w:spacing w:after=\"60\"/><w:ind w:left=\"{}\"/></w:pPr></w:style>",
            (level - 1) * 360
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/><w:color w:val=\"1F2328\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"en-US\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"288\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\
<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Title\"><w:name w:val=\"Title\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"10\"/><w:qFormat/><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"6\" w:color=\"D1D5DB\"/></w:pBdr><w:spacing w:after=\"360\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:rPr><w:b/><w:color w:val=\"111827\"/><w:sz w:val=\"52\"/><w:szCs w:val=\"52\"/></w:rPr></w:style>\
{}{}{}\
<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:uiPriority w:val=\"34\"/><w:qFormat/><w:pPr><w:spacing w:after=\"60\"/><w:ind w:left=\"720\"/><w:contextualSpacing/></w:pPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"29\"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"D1D5DB\"/></w:pBdr><w:ind w:left=\"284\"/></w:pPr><w:rPr><w:i/><w:color w:val=\"4B5563\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F4F6\"/><w:spacing w:after=\"200\" w:line=\"252\" w:lineRule=\"auto\"/><w:ind w:left=\"113\" w:right=\"113\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:cs=\"Courier New\"/><w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Caption\"><w:name w:val=\"caption\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"35\"/><w:qFormat/><w:pPr><w:spacing w:after=\"240\"/></w:pPr><w:rPr><w:i/><w:color w:val=\"6B7280\"/><w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"LinkCard\"><w:name w:val=\"Link Card\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:pBdr><w:top w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D1D5DB\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D1D5DB\"/><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D1D5DB\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D1D5DB\"/></w:pBdr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F9FAFB\"/><w:spacing w:before=\"120\" w:after=\"240\"/><w:ind w:left=\"113\" w:right=\"113\"/></w:pPr><w:rPr><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"TOCHeading\"><w:name w:val=\"TOC Heading\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"39\"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/></w:pPr><w:rPr><w:b/><w:color w:val=\"111827\"/><w:sz w:val=\"28\"/><w:szCs w:val=\"28\"/></w:rPr></w:style>\
{}{}{}\
<w:style w:type=\"paragraph\" w:styleId=\"Header\"><w:name w:val=\"header\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:rPr><w:color w:val=\"6B7280\"/><w:sz w:val=\"17\"/><w:szCs w:val=\"17\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Footer\"><w:name w:val=\"footer\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:rPr><w:color w:val=\"6B7280\"/><w:sz w:val=\"17\"/><w:szCs w:val=\"17\"/></w:rPr></w:style>\
<w:style w:type=\"character\" w:styleId=\"CodeChar\"><w:name w:val=\"Code Char\"/><w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:cs=\"Courier New\"/><w:sz w:val=\"20\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F4F6\"/></w:rPr></w:style>\
<w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:uiPriority w:val=\"99\"/><w:rPr><w:color w:val=\"1F5FAD\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\
<w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D1D5DB\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D1D5DB\"/><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D1D5DB\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D1D5DB\"/><w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D1D5DB\"/><w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D1D5DB\"/></w:tblBorders><w:tblCellMar><w:left w:w=\"113\" w:type=\"dxa\"/><w:right w:w=\"113\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\
</w:styles>",
        heading(1, 34, 400, 140, "111827"),
        heading(2, 28, 320, 100, "1F2937"),
        heading(3, 24, 260, 80, "374151"),
        toc(1),
        toc(2),
        toc(3),
    )
}

fn field(code: &str, shown: &str) -> String {
    format!(
        "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>{shown}</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>"
    )
}

fn header_xml(title: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:hdr {NS}>{}</w:hdr>",
        paragraph(
            "<w:pStyle w:val=\"Header\"/><w:jc w:val=\"right\"/>",
            &run(title, &Marks::default(), "")
        )
    )
}

fn footer_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:ftr {NS}>{}</w:ftr>",
        paragraph(
            "<w:pStyle w:val=\"Footer\"/><w:jc w:val=\"center\"/>",
            &format!(
                "{}<w:r><w:t xml:space=\"preserve\"> / </w:t></w:r>{}",
                field("PAGE", "1"),
                field("NUMPAGES", "1")
            )
        )
    )
}

const SETTINGS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:defaultTabStop w:val=\"720\"/><w:characterSpacingControl w:val=\"doNotCompress\"/><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>";

const ROOT_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>";

fn content_types_xml() -> String {
    let wml = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/><Default Extension=\"gif\" ContentType=\"image/gif\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"{wml}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{wml}.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"{wml}.numbering+xml\"/><Override PartName=\"/word/settings.xml\" ContentType=\"{wml}.settings+xml\"/><Override PartName=\"/word/header1.xml\" ContentType=\"{wml}.header+xml\"/><Override PartName=\"/word/footer1.xml\" ContentType=\"{wml}.footer+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>"
    )
}

fn document_rels_xml(links: &[String], pictures: &[WordPicture]) -> String {
    let base = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{base}/styles\" Target=\"styles.xml\"/><Relationship Id=\"rId2\" Type=\"{base}/numbering\" Target=\"numbering.xml\"/><Relationship Id=\"rId3\" Type=\"{base}/settings\" Target=\"settings.xml\"/><Relationship Id=\"rHeader\" Type=\"{base}/header\" Target=\"header1.xml\"/><Relationship Id=\"rFooter\" Type=\"{base}/footer\" Target=\"footer1.xml\"/>"
    );
    for (index, url) in links.iter().enumerate() {
        xml.push_str(&format!(
            "<Relationship Id=\"rLink{}\" Type=\"{base}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
            index + 1,
            xml_text(url)
        ));
    }
    for (index, picture) in pictures.iter().enumerate() {
        xml.push_str(&format!(
            "<Relationship Id=\"rImg{n}\" Type=\"{base}/image\" Target=\"media/image{n}.{}\"/>",
            picture.extension,
            n = index + 1
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

/// The `.docx` bytes for a note's blocks.
pub fn write(
    blocks: &[Block],
    options: &Options,
    assets: &dyn AssetSource,
) -> Result<Vec<u8>, AppError> {
    let (page_width, page_height) = options.paper.twips();
    let text_width = page_width - 2 * MARGIN;
    let title = options.title.trim();
    let mut writer = Writer {
        options,
        assets,
        links: Vec::new(),
        ordered: Vec::new(),
        pictures: Vec::new(),
        picture_ids: HashMap::new(),
        drawings: 0,
        bookmarks: 0,
        headings: Vec::new(),
    };
    let place = Place {
        width: text_width,
        depth: 0,
        quoted: false,
    };
    let mut body = String::new();
    // The title is the document's Title, once: the note's own opening
    // heading when it says the same, a Title paragraph otherwise.
    let rest = match blocks.split_first() {
        Some((Block::Heading(1, content), rest)) if plain(content).trim() == title => {
            let runs = writer.runs(content);
            body.push_str(&paragraph("<w:pStyle w:val=\"Title\"/>", &runs));
            rest
        }
        _ => {
            if !title.is_empty() {
                body.push_str(&paragraph(
                    "<w:pStyle w:val=\"Title\"/>",
                    &run(title, &Marks::default(), ""),
                ));
            }
            blocks
        }
    };
    writer.blocks(rest, place, &mut body);
    if body.contains("<!--TOC-->") {
        body = body.replace("<!--TOC-->", &writer.toc(text_width));
    }
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document {NS}><w:body>{body}<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rHeader\"/><w:footerReference w:type=\"default\" r:id=\"rFooter\"/><w:footerReference w:type=\"first\" r:id=\"rFooter\"/><w:pgSz w:w=\"{page_width}\" w:h=\"{page_height}\"/><w:pgMar w:top=\"{MARGIN}\" w:right=\"{MARGIN}\" w:bottom=\"{MARGIN}\" w:left=\"{MARGIN}\" w:header=\"{HEADER}\" w:footer=\"{HEADER}\" w:gutter=\"0\"/><w:titlePg/></w:sectPr></w:body></w:document>"
    );

    let mut parts: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".into(),
            content_types_xml().into_bytes(),
        ),
        ("_rels/.rels".into(), ROOT_RELS_XML.as_bytes().to_vec()),
        (
            "docProps/core.xml".into(),
            crate::docx::core_xml(title).into_bytes(),
        ),
        ("word/document.xml".into(), document.into_bytes()),
        (
            "word/styles.xml".into(),
            styles_xml(text_width).into_bytes(),
        ),
        (
            "word/numbering.xml".into(),
            numbering_xml(&writer.ordered).into_bytes(),
        ),
        ("word/settings.xml".into(), SETTINGS_XML.as_bytes().to_vec()),
        ("word/header1.xml".into(), header_xml(title).into_bytes()),
        ("word/footer1.xml".into(), footer_xml().into_bytes()),
        (
            "word/_rels/document.xml.rels".into(),
            document_rels_xml(&writer.links, &writer.pictures).into_bytes(),
        ),
    ];
    for (index, picture) in writer.pictures.iter().enumerate() {
        parts.push((
            format!("word/media/image{}.{}", index + 1, picture.extension),
            picture.bytes.clone(),
        ));
    }

    let failed = |error: &dyn std::fmt::Display| AppError::new("docx_failed", error.to_string());
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, content) in parts {
        // Pictures are compressed already.
        let options = if name.starts_with("word/media/") {
            stored
        } else {
            deflated
        };
        zip.start_file(name, options).map_err(|e| failed(&e))?;
        zip.write_all(&content).map_err(|e| failed(&e))?;
    }
    let cursor = zip.finish().map_err(|e| failed(&e))?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests;
