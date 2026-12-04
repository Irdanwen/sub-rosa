//! Type for the PDF: the base fonts, their widths, and lines cut to a column.
//!
//! The base fonts (Helvetica in four faces, Courier) print what WinAnsi
//! holds, which every reader ships, so nothing is embedded for a note in a
//! Western European language. A run outside it carries a fallback face from
//! [`super::fonts`] and holds that face's glyph ids, two bytes each; a run
//! of characters no font holds holds one byte per empty box. A line is cut
//! in reading order and then put in visual order, so a right-to-left run
//! reads right to left (ADR-0176).

use super::fonts::FaceRef;
use crate::conversation_export::pdf::{HELVETICA, HELVETICA_BOLD};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Font {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

impl Font {
    pub const ALL: [Font; 5] = [
        Font::Regular,
        Font::Bold,
        Font::Italic,
        Font::BoldItalic,
        Font::Mono,
    ];

    pub fn resource(self) -> &'static str {
        match self {
            Font::Regular => "F1",
            Font::Bold => "F2",
            Font::Italic => "F3",
            Font::BoldItalic => "F4",
            Font::Mono => "F5",
        }
    }

    pub fn base_name(self) -> &'static str {
        match self {
            Font::Regular => "Helvetica",
            Font::Bold => "Helvetica-Bold",
            Font::Italic => "Helvetica-Oblique",
            Font::BoldItalic => "Helvetica-BoldOblique",
            Font::Mono => "Courier",
        }
    }

    pub fn of(bold: bool, italic: bool) -> Font {
        match (bold, italic) {
            (false, false) => Font::Regular,
            (true, false) => Font::Bold,
            (false, true) => Font::Italic,
            (true, true) => Font::BoldItalic,
        }
    }

    pub fn bold(self) -> Font {
        match self {
            Font::Regular => Font::Bold,
            Font::Italic => Font::BoldItalic,
            other => other,
        }
    }

    /// Width of one encoded byte at size 1. The oblique faces share their
    /// upright face's widths.
    pub fn advance(self, byte: u8) -> f32 {
        let index = usize::from(byte.saturating_sub(32));
        let units = match self {
            Font::Mono => 600,
            Font::Bold | Font::BoldItalic => HELVETICA_BOLD.get(index).copied().unwrap_or(556),
            Font::Regular | Font::Italic => HELVETICA.get(index).copied().unwrap_or(556),
        };
        f32::from(units) / 1000.0
    }

    pub fn width(self, bytes: &[u8], size: f32) -> f32 {
        bytes.iter().map(|byte| self.advance(*byte)).sum::<f32>() * size
    }
}

/// What a run of text looks like.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub font: Font,
    pub size: f32,
    pub colour: [f32; 3],
    pub highlight: bool,
    pub strike: bool,
    /// A code span: a grey ground behind it.
    pub code: bool,
    pub link: Option<String>,
    /// A fallback face: the bytes are its glyph ids, two each.
    pub face: Option<FaceRef>,
    /// Characters no font holds: one byte per empty box.
    pub missing: bool,
    /// The bidirectional embedding level; odd reads right to left.
    pub level: u8,
    /// Code: spaces are kept as they are, and a line breaks anywhere.
    pub keep_spaces: bool,
    /// A script that breaks between any two characters (Chinese, Japanese).
    pub breakable: bool,
}

impl Style {
    pub fn plain(font: Font, size: f32, colour: [f32; 3]) -> Self {
        Self {
            font,
            size,
            colour,
            highlight: false,
            strike: false,
            code: false,
            link: None,
            face: None,
            missing: false,
            level: 0,
            keep_spaces: false,
            breakable: false,
        }
    }

    /// Bytes per character unit: a glyph id is two.
    pub fn unit(&self) -> usize {
        if self.face.is_some() {
            2
        } else {
            1
        }
    }

    /// The width of `bytes` in this style.
    pub fn width(&self, bytes: &[u8]) -> f32 {
        if self.missing {
            return bytes.len() as f32 * BOX * self.size;
        }
        match &self.face {
            Some(face) => {
                bytes
                    .chunks_exact(2)
                    .map(|pair| face.0.advance(u16::from_be_bytes([pair[0], pair[1]])))
                    .sum::<f32>()
                    * self.size
            }
            None => self.font.width(bytes, self.size),
        }
    }
}

/// The width of an empty box, at size 1.
pub const BOX: f32 = 0.6;

/// A piece of a line: encoded text in one style, at `x` from the line start.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub x: f32,
    pub bytes: Vec<u8>,
    pub style: Style,
}

impl Piece {
    pub fn width(&self) -> f32 {
        self.style.width(&self.bytes)
    }
}

/// One laid line: its pieces and its width.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub pieces: Vec<Piece>,
    pub width: f32,
}

/// A token for the line breaker: text that must stay together, or a space,
/// or a forced break.
enum Token {
    Word(Vec<(Vec<u8>, Style)>),
    Space(Style),
    Break,
}

fn tokens(runs: &[(Vec<u8>, Style)]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut word: Vec<(Vec<u8>, Style)> = Vec::new();
    for (bytes, style) in runs {
        if bytes == b"\n" {
            if !word.is_empty() {
                out.push(Token::Word(std::mem::take(&mut word)));
            }
            out.push(Token::Break);
            continue;
        }
        if style.face.is_some() || style.missing || style.keep_spaces {
            if style.breakable {
                // Each glyph may start a line.
                for glyph in bytes.chunks(style.unit()) {
                    word.push((glyph.to_vec(), style.clone()));
                    out.push(Token::Word(std::mem::take(&mut word)));
                }
            } else {
                word.push((bytes.clone(), style.clone()));
            }
            continue;
        }
        let mut current: Vec<u8> = Vec::new();
        for byte in bytes {
            if *byte == b' ' {
                if !current.is_empty() {
                    word.push((std::mem::take(&mut current), style.clone()));
                }
                if !word.is_empty() {
                    out.push(Token::Word(std::mem::take(&mut word)));
                }
                out.push(Token::Space(style.clone()));
            } else {
                current.push(*byte);
            }
        }
        if !current.is_empty() {
            word.push((current, style.clone()));
        }
    }
    if !word.is_empty() {
        out.push(Token::Word(word));
    }
    out
}

fn word_width(parts: &[(Vec<u8>, Style)]) -> f32 {
    parts.iter().map(|(bytes, style)| style.width(bytes)).sum()
}

impl Line {
    fn push(&mut self, bytes: &[u8], style: &Style) {
        if bytes.is_empty() {
            return;
        }
        let width = style.width(bytes);
        match self.pieces.last_mut() {
            Some(last)
                if last.style == *style && (last.x + last.width() - self.width).abs() < 0.01 =>
            {
                last.bytes.extend_from_slice(bytes);
            }
            _ => self.pieces.push(Piece {
                x: self.width,
                bytes: bytes.to_vec(),
                style: style.clone(),
            }),
        }
        self.width += width;
    }

    fn trim_end(&mut self) {
        while let Some(last) = self.pieces.last_mut() {
            while last.style.face.is_none()
                && !last.style.missing
                && last.bytes.last() == Some(&b' ')
            {
                last.bytes.pop();
            }
            if last.bytes.is_empty() {
                self.pieces.pop();
            } else {
                break;
            }
        }
        self.width = self.pieces.last().map_or(0.0, |last| last.x + last.width());
    }
}

/// Styled runs cut into lines no wider than `width`, at spaces when it can,
/// inside a word only when the word alone is wider than the line. A run of
/// exactly `\n` is a line break.
pub fn wrap(runs: &[(Vec<u8>, Style)], width: f32) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut pending_space: Option<Style> = None;
    for token in tokens(runs) {
        match token {
            Token::Break => {
                line.trim_end();
                lines.push(std::mem::take(&mut line));
                pending_space = None;
            }
            Token::Space(style) => {
                if !line.pieces.is_empty() {
                    pending_space = Some(style);
                }
            }
            Token::Word(parts) => {
                let space = pending_space
                    .as_ref()
                    .map_or(0.0, |style| style.width(b" "));
                let needed = word_width(&parts);
                if !line.pieces.is_empty() && line.width + space + needed > width {
                    line.trim_end();
                    lines.push(std::mem::take(&mut line));
                    pending_space = None;
                }
                if let Some(style) = pending_space.take() {
                    line.push(b" ", &style);
                }
                for (bytes, style) in parts {
                    // A word wider than the line (an address) is cut where it must.
                    let mut rest: &[u8] = &bytes;
                    while !rest.is_empty() {
                        let room = width - line.width;
                        let unit = style.unit();
                        let mut take = 0;
                        while take < rest.len() && style.width(&rest[..take + unit]) <= room {
                            take += unit;
                        }
                        if take == rest.len() {
                            line.push(rest, &style);
                            break;
                        }
                        if take == 0 && line.pieces.is_empty() {
                            take = unit;
                        }
                        line.push(&rest[..take], &style);
                        rest = &rest[take..];
                        line.trim_end();
                        lines.push(std::mem::take(&mut line));
                    }
                }
            }
        }
    }
    line.trim_end();
    if !line.pieces.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    for line in &mut lines {
        line.reorder();
    }
    lines
}

impl Line {
    /// Whether the line belongs to a right-to-left paragraph: its lowest
    /// level is odd.
    pub fn rtl(&self) -> bool {
        self.pieces
            .iter()
            .map(|piece| piece.style.level)
            .min()
            .is_some_and(|level| level % 2 == 1)
    }

    /// Pieces from reading order to visual order (rule L2 of the
    /// bidirectional algorithm): from the highest level down to the lowest
    /// odd one, every run at that level or above is reversed. A piece is
    /// already in visual order inside.
    fn reorder(&mut self) {
        let Some(highest) = self.pieces.iter().map(|piece| piece.style.level).max() else {
            return;
        };
        if highest == 0 {
            return;
        }
        let lowest_odd = self
            .pieces
            .iter()
            .map(|piece| piece.style.level)
            .filter(|level| level % 2 == 1)
            .min()
            .unwrap_or(highest);
        let mut level = highest;
        while level >= lowest_odd && level > 0 {
            let mut index = 0;
            while index < self.pieces.len() {
                if self.pieces[index].style.level >= level {
                    let start = index;
                    while index < self.pieces.len() && self.pieces[index].style.level >= level {
                        index += 1;
                    }
                    self.pieces[start..index].reverse();
                } else {
                    index += 1;
                }
            }
            level -= 1;
        }
        let mut x = 0.0;
        for piece in &mut self.pieces {
            piece.x = x;
            x += piece.width();
        }
        self.width = x;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> Style {
        Style::plain(Font::Regular, 10.0, [0.0; 3])
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.pieces
                    .iter()
                    .map(|piece| String::from_utf8_lossy(&piece.bytes).into_owned())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn lines_break_at_spaces_and_never_run_past_the_column() {
        let text = b"The quick brown fox jumps over the lazy dog again and again".to_vec();
        let lines = wrap(&[(text, style())], 100.0);
        assert!(lines.len() > 2);
        for line in &lines {
            assert!(line.width <= 100.0 + 0.01, "{}", line.width);
        }
        assert_eq!(
            texts(&lines).join(" "),
            "The quick brown fox jumps over the lazy dog again and again"
        );
    }

    #[test]
    fn a_word_wider_than_the_line_is_cut_and_a_break_is_kept() {
        let long = vec![b'x'; 80];
        let lines = wrap(&[(long, style())], 50.0);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|line| line.width <= 50.01));
        let lines = wrap(
            &[
                (b"one".to_vec(), style()),
                (b"\n".to_vec(), style()),
                (b"two".to_vec(), style()),
            ],
            500.0,
        );
        assert_eq!(texts(&lines), vec!["one", "two"]);
    }

    #[test]
    fn marks_inside_a_word_keep_the_word_together() {
        let bold = Style::plain(Font::Bold, 10.0, [0.0; 3]);
        let lines = wrap(
            &[
                (b"aaaa bo".to_vec(), style()),
                (b"ld".to_vec(), bold.clone()),
            ],
            32.0,
        );
        assert_eq!(texts(&lines), vec!["aaaa", "bold"]);
        assert_eq!(lines[1].pieces[1].style, bold);
    }
}
