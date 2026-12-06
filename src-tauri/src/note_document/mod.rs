//! A note as a document: read from its markdown, written as Word or PDF
//! (ADR-0176).
//!
//! The note's markdown is the file (ADR-0037); `read` turns it into the same
//! tree the editor builds from it, and two writers lay that tree out:
//!
//! - [`word`] writes a `.docx` with Word's own structure: named styles, real
//!   numbered lists, tables, embedded pictures, a table-of-contents field and
//!   page breaks. The deep research report and the assistant's documents go
//!   through it too (`crate::docx`), so one writer serves every Word file the
//!   app makes.
//! - [`pdf`] lays the pages out itself: A4 or Letter, margins, a running
//!   header with the title, page numbers, a contents list with the page each
//!   heading landed on, links a reader can click and an outline. Nothing
//!   renders it but this code, so the file is the same on every device.
//!
//! What a picture is ([`assets`]) and what the person reads in the file that
//! the note itself does not say (a callout's label, the word "Contents")
//! come from the caller, so the webview's translations stay the only ones.

pub mod assets;
pub mod export;
pub mod geometry;
pub mod pdf;
pub mod read;
#[cfg(test)]
pub(crate) mod sample;
pub mod word;

/// The marks on a run of text. A set, not a list: a run is bold or it is not,
/// however many times the markdown said so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub highlight: bool,
    /// The link target, as written.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String, Marks),
    /// A line break inside a block.
    Break,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellAlign {
    Default,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub align: CellAlign,
    pub content: Vec<Inline>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    pub const ALL: [CalloutKind; 5] = [
        CalloutKind::Note,
        CalloutKind::Tip,
        CalloutKind::Important,
        CalloutKind::Warning,
        CalloutKind::Caution,
    ];

    /// Any other spelling is a note, as in the editor.
    pub fn parse(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "tip" => CalloutKind::Tip,
            "important" => CalloutKind::Important,
            "warning" => CalloutKind::Warning,
            "caution" => CalloutKind::Caution,
            _ => CalloutKind::Note,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CalloutKind::Note => "note",
            CalloutKind::Tip => "tip",
            CalloutKind::Important => "important",
            CalloutKind::Warning => "warning",
            CalloutKind::Caution => "caution",
        }
    }

    /// The tint the note's light theme gives the kind (`note-blocks.css`:
    /// info, success, violet, warning, destructive), in sRGB.
    pub fn tint(self) -> [f32; 3] {
        match self {
            CalloutKind::Note => geometry::PAGE.colours.callouts.note,
            CalloutKind::Tip => geometry::PAGE.colours.callouts.tip,
            CalloutKind::Important => geometry::PAGE.colours.callouts.important,
            CalloutKind::Warning => geometry::PAGE.colours.callouts.warning,
            CalloutKind::Caution => geometry::PAGE.colours.callouts.caution,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    /// `Some` for a task, ticked or not.
    pub checked: Option<bool>,
    /// Opens on a paragraph, always.
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// Level 1 to 3.
    Heading(u8, Vec<Inline>),
    Code {
        language: Option<String>,
        text: String,
    },
    Rule,
    Quote(Vec<Block>),
    BulletList(Vec<ListItem>),
    OrderedList {
        start: u64,
        items: Vec<ListItem>,
    },
    TaskList(Vec<ListItem>),
    /// The first row is the header.
    Table(Vec<Vec<Cell>>),
    /// A picture of the note (ADR-0171), by id; a width in percent of the
    /// text column, or its own. A picture still being made (ADR-0177) has
    /// no asset yet, only the job that will become one.
    Image {
        asset: String,
        job: String,
        alt: String,
        width: Option<u32>,
    },
    Callout(CalloutKind, Vec<Block>),
    /// A collapsible: its summary, then its body. Printed open.
    Details(String, Vec<Block>),
    Columns(Vec<Vec<Block>>),
    PageBreak,
    Toc,
    LinkCard(String),
}

/// A run's text, without its marks.
pub fn plain(content: &[Inline]) -> String {
    let mut out = String::new();
    for inline in content {
        match inline {
            Inline::Text(text, _) => out.push_str(text),
            Inline::Break => out.push(' '),
        }
    }
    out
}

/// The headings a contents list shows, in order: level and text, the empty
/// ones left out (as the editor does), and those inside containers too.
pub fn headings(blocks: &[Block]) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    walk_headings(blocks, &mut out);
    out
}

fn walk_headings(blocks: &[Block], out: &mut Vec<(u8, String)>) {
    for block in blocks {
        match block {
            Block::Heading(level, content) => {
                let text = read::js_trim(&plain(content)).to_string();
                if !text.is_empty() {
                    out.push((*level, text));
                }
            }
            Block::Quote(children) | Block::Callout(_, children) | Block::Details(_, children) => {
                walk_headings(children, out);
            }
            Block::BulletList(items)
            | Block::TaskList(items)
            | Block::OrderedList { items, .. } => {
                for item in items {
                    walk_headings(&item.blocks, out);
                }
            }
            Block::Columns(columns) => {
                for column in columns {
                    walk_headings(column, out);
                }
            }
            _ => {}
        }
    }
}

/// Where a link may take the reader: the web and mail. Anything else is
/// printed as its text.
pub fn safe_link(href: &str) -> Option<&str> {
    let trimmed = href.trim();
    let lower = trimmed.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:"))
        .then_some(trimmed)
}

/// The paper the document is laid out on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    /// Width and height in points.
    pub fn points(self) -> (f32, f32) {
        match self {
            Paper::A4 => (geometry::PAGE.papers.a4[0], geometry::PAGE.papers.a4[1]),
            Paper::Letter => (
                geometry::PAGE.papers.letter[0],
                geometry::PAGE.papers.letter[1],
            ),
        }
    }

    /// Width and height in twentieths of a point (Word's unit).
    pub fn twips(self) -> (u32, u32) {
        match self {
            Paper::A4 => (11906, 16838),
            Paper::Letter => (12240, 15840),
        }
    }
}

/// The words the file prints that the note does not hold, in the reader's
/// language. The webview sends them through `t()`; these are the English
/// ones for a caller that has none.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Labels {
    pub contents: String,
    pub note: String,
    pub tip: String,
    pub important: String,
    pub warning: String,
    pub caution: String,
    /// "This image is not on this device yet"
    pub missing_image: String,
    /// "This image is still being made"
    pub pending_image: String,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            contents: "Contents".into(),
            note: "Info".into(),
            tip: "Tip".into(),
            important: "Important".into(),
            warning: "Warning".into(),
            caution: "Caution".into(),
            missing_image: "This image is not on this device yet".into(),
            pending_image: "This image is still being made".into(),
        }
    }
}

impl Labels {
    pub fn callout(&self, kind: CalloutKind) -> &str {
        match kind {
            CalloutKind::Note => &self.note,
            CalloutKind::Tip => &self.tip,
            CalloutKind::Important => &self.important,
            CalloutKind::Warning => &self.warning,
            CalloutKind::Caution => &self.caution,
        }
    }
}

/// How a document is written: its title, paper and words.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub title: String,
    pub paper: Paper,
    pub labels: Labels,
}
