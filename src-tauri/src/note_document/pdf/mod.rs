//! A note as a PDF, laid out here rather than printed by a webview
//! (ADR-0176).
//!
//! [`layout`] turns the blocks into items, [`paginate`] puts them on pages,
//! and this module writes the file: one content stream per page (deflated),
//! the base fonts, the pictures as image objects, a running header with the
//! title from the second page on, "page / pages" at the foot, a link
//! annotation for every link and contents entry, and an outline of the
//! headings that a reader shows as its sidebar.

pub mod fonts;
pub mod layout;
pub mod paginate;
pub mod text;

use std::collections::HashMap;
use std::io::Write;

use fonts::{Embedded, Fonts};
use layout::{compose, Draw, Layout, Target};
use text::{Font, Line, Style, BOX};

use super::assets::{AssetSource, PdfPixels};
use super::geometry::PAGE;
use super::{headings, plain, Block, Options};
use crate::conversation_export::pdf::{pdf_string, pdf_text_string};

/// The file, and how many characters its fonts could not hold.
pub struct Written {
    pub bytes: Vec<u8>,
    pub missing: usize,
    pub pages: usize,
    /// Each contents entry's text and the page (from 0) it landed on.
    pub headings: Vec<(String, usize)>,
}

fn colour(rgb: [f32; 3]) -> String {
    format!("{:.3} {:.3} {:.3}", rgb[0], rgb[1], rgb[2])
}

struct Objects {
    bodies: Vec<Vec<u8>>,
}

impl Objects {
    fn reserve(&mut self) -> usize {
        self.bodies.push(Vec::new());
        self.bodies.len()
    }

    fn set(&mut self, id: usize, body: impl Into<Vec<u8>>) {
        self.bodies[id - 1] = body.into();
    }

    fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    fn stream(dictionary: &str, data: &[u8]) -> Vec<u8> {
        let mut out = format!("<< {dictionary} /Length {} >>\nstream\n", data.len()).into_bytes();
        out.extend_from_slice(data);
        out.extend_from_slice(b"\nendstream");
        out
    }
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    // Writing to a Vec cannot fail.
    let _ = encoder.write_all(bytes);
    encoder.finish().unwrap_or_default()
}

/// What drawing a fallback piece needs: the faces embedded, by face id,
/// and the colour emoji.
struct Faces<'a> {
    embedded: HashMap<usize, &'a Embedded>,
    fonts: &'a Fonts,
}

/// Empty boxes, one per character no font holds, from `x`.
fn boxes(out: &mut String, x: f32, y: f32, count: usize, style: &Style) {
    let size = style.size;
    for index in 0..count {
        out.push_str(&format!(
            "{} RG 0.5 w {:.2} {:.2} {:.2} {:.2} re S\n",
            colour(style.colour),
            x + index as f32 * BOX * size + size * 0.08,
            y - size * 0.02,
            BOX * size - size * 0.16,
            size * 0.72
        ));
    }
}

/// A piece set in a fallback face: glyph ids through the embedded subset,
/// or a colour font's pictures, or boxes where neither can be drawn.
fn fallback_ops(out: &mut String, x: f32, y: f32, piece: &text::Piece, faces: &Faces) {
    let style = &piece.style;
    let size = style.size;
    let Some(face) = &style.face else {
        return;
    };
    let glyphs: Vec<u16> = piece
        .bytes
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    if face.0.bitmap {
        let mut cursor = x;
        for glyph in glyphs {
            match faces.fonts.emoji_of(face.0.id, glyph) {
                Some(index) => {
                    let emoji = &faces.fonts.emoji[index];
                    out.push_str(&format!(
                        "q {:.2} 0 0 {:.2} {:.2} {:.2} cm /Em{} Do Q\n",
                        emoji.w * size,
                        emoji.h * size,
                        cursor + emoji.x * size,
                        y + emoji.y * size,
                        index + 1
                    ));
                }
                None => boxes(out, cursor, y, 1, style),
            }
            cursor += face.0.advance(glyph) * size;
        }
        return;
    }
    let Some(embedded) = faces.embedded.get(&face.0.id) else {
        boxes(out, x, y, glyphs.len(), style);
        return;
    };
    let mut hex = String::with_capacity(glyphs.len() * 4 + 2);
    hex.push('<');
    for glyph in &glyphs {
        hex.push_str(&format!(
            "{:04X}",
            embedded.remap.get(glyph).copied().unwrap_or(0)
        ));
    }
    hex.push('>');
    // A fallback face has one weight and no slant: bold is drawn with a
    // thin outline, italic with a slant, as a word processor does.
    let bold = matches!(style.font, Font::Bold | Font::BoldItalic);
    let italic = matches!(style.font, Font::Italic | Font::BoldItalic);
    let weight = if bold {
        format!("2 Tr {} RG {:.2} w ", colour(style.colour), size * 0.035)
    } else {
        String::new()
    };
    let position = if italic {
        format!("1 0 0.2 1 {x:.2} {y:.2} Tm")
    } else {
        format!("{x:.2} {y:.2} Td")
    };
    out.push_str(&format!(
        // Saved and restored: the outline mode would outlive the text.
        "q BT /G{} {size:.2} Tf {} rg {weight}{position} {hex} Tj ET Q\n",
        face.0.id,
        colour(style.colour),
    ));
}

/// Draws a line of text: grounds first (highlights, code), then the runs,
/// then strikes. Answers the link areas it holds.
fn text_ops(
    out: &mut String,
    x: f32,
    baseline: f32,
    line: &Line,
    page_height: f32,
    faces: &Faces,
) -> Vec<(f32, f32, f32, f32, String)> {
    let y = page_height - baseline;
    let mut links: Vec<(f32, f32, f32, f32, String)> = Vec::new();
    for piece in &line.pieces {
        let size = piece.style.size;
        let width = piece.width();
        let ground = if piece.style.highlight {
            Some(PAGE.colours.highlight)
        } else if piece.style.code {
            Some(PAGE.colours.code_ground)
        } else {
            None
        };
        if let Some(ground) = ground {
            out.push_str(&format!(
                "{} rg {:.2} {:.2} {:.2} {:.2} re f\n",
                colour(ground),
                x + piece.x - 1.0,
                y - size * 0.28,
                width + 2.0,
                size * 1.18
            ));
        }
    }
    for piece in &line.pieces {
        if piece.bytes.is_empty() {
            continue;
        }
        let size = piece.style.size;
        if piece.style.missing {
            boxes(out, x + piece.x, y, piece.bytes.len(), &piece.style);
        } else if piece.style.face.is_some() {
            fallback_ops(out, x + piece.x, y, piece, faces);
        } else {
            out.push_str(&format!(
                "BT /{} {size:.2} Tf {} rg {:.2} {y:.2} Td {} Tj ET\n",
                piece.style.font.resource(),
                colour(piece.style.colour),
                x + piece.x,
                pdf_string(&piece.bytes)
            ));
        }
        let width = piece.width();
        if piece.style.strike {
            out.push_str(&format!(
                "{} RG 0.6 w {:.2} {:.2} m {:.2} {:.2} l S\n",
                colour(piece.style.colour),
                x + piece.x,
                y + size * 0.3,
                x + piece.x + width,
                y + size * 0.3
            ));
        }
        if let Some(url) = &piece.style.link {
            let rect = (
                x + piece.x,
                y - size * 0.25,
                x + piece.x + width,
                y + size * 0.85,
            );
            match links.last_mut() {
                Some(last) if last.4 == *url && (last.2 - rect.0).abs() < 4.0 => last.2 = rect.2,
                _ => links.push((rect.0, rect.1, rect.2, rect.3, url.clone())),
            }
        }
    }
    links
}

/// A subset's name prefix: six capitals, distinct per face.
fn subset_tag(id: usize) -> String {
    let mut n = id;
    let mut tag = String::from("SR");
    for _ in 0..4 {
        tag.push(char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    tag
}

/// The map a reader uses to copy and search a fallback face's text.
fn to_unicode(glyphs: &[(u16, f32, String)]) -> String {
    let entries: Vec<String> = glyphs
        .iter()
        .filter(|(_, _, text)| !text.is_empty())
        .map(|(glyph, _, text)| {
            let units: String = text
                .encode_utf16()
                .map(|unit| format!("{unit:04X}"))
                .collect();
            format!("<{glyph:04X}> <{units}>")
        })
        .collect();
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in entries.chunks(100) {
        out.push_str(&format!(
            "{} beginbfchar\n{}\nendbfchar\n",
            chunk.len(),
            chunk.join("\n")
        ));
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

/// A fallback face as a Type 0 font over its subset.
fn embed_font(objects: &mut Objects, face: &Embedded) -> usize {
    let base = format!("{}+{}", subset_tag(face.id), face.name);
    let file = if face.cff {
        objects.add(Objects::stream(
            "/Subtype /OpenType /Filter /FlateDecode",
            &deflate(&face.program),
        ))
    } else {
        objects.add(Objects::stream(
            &format!("/Length1 {} /Filter /FlateDecode", face.program.len()),
            &deflate(&face.program),
        ))
    };
    let descriptor = objects.add(format!(
        "<< /Type /FontDescriptor /FontName /{base} /Flags 4 /FontBBox [{:.0} {:.0} {:.0} {:.0}] /ItalicAngle 0 /Ascent {:.0} /Descent {:.0} /CapHeight {:.0} /StemV 80 /{} {file} 0 R >>",
        face.bbox[0],
        face.bbox[1],
        face.bbox[2],
        face.bbox[3],
        face.ascent,
        face.descent,
        face.cap_height,
        if face.cff { "FontFile3" } else { "FontFile2" }
    ));
    let mut glyphs = face.glyphs.clone();
    glyphs.sort_by_key(|(glyph, _, _)| *glyph);
    let widths: String = glyphs
        .iter()
        .map(|(glyph, width, _)| format!("{glyph} [{width:.0}]"))
        .collect::<Vec<_>>()
        .join(" ");
    let descendant = objects.add(format!(
        "<< /Type /Font /Subtype /{} /BaseFont /{base} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /DW 0 /W [{widths}]{} >>",
        if face.cff { "CIDFontType0" } else { "CIDFontType2" },
        if face.cff { "" } else { " /CIDToGIDMap /Identity" }
    ));
    let cmap = objects.add(Objects::stream(
        "/Filter /FlateDecode",
        &deflate(to_unicode(&glyphs).as_bytes()),
    ));
    objects.add(format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /{base} /Encoding /Identity-H /DescendantFonts [{descendant} 0 R] /ToUnicode {cmap} 0 R >>"
    ))
}

/// A picture as an image object (and its mask when it has one).
fn image_object(objects: &mut Objects, picture: &super::assets::PdfPicture) -> usize {
    let (w, h) = (picture.width, picture.height);
    match &picture.data {
        PdfPixels::Jpeg(data, components) => objects.add(Objects::stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /{} /BitsPerComponent 8 /Filter /DCTDecode",
                if *components == 1 { "DeviceGray" } else { "DeviceRGB" }
            ),
            data,
        )),
        PdfPixels::Flate { rgb, alpha } => {
            let mask = objects.add(Objects::stream(
                &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode"),
                alpha,
            ));
            objects.add(Objects::stream(
                &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /SMask {mask} 0 R"),
                rgb,
            ))
        }
    }
}

enum Annotation {
    Uri(f32, f32, f32, f32, String),
    Anchor(f32, f32, f32, f32, usize),
}

/// The blocks as a PDF, with the system's fonts for what the base fonts
/// cannot print.
pub fn write(blocks: &[Block], options: &Options, assets: &dyn AssetSource) -> Written {
    write_with(blocks, options, assets, Fonts::system())
}

/// The blocks as a PDF, with these fallback fonts.
pub fn write_with(
    blocks: &[Block],
    options: &Options,
    assets: &dyn AssetSource,
    fonts: Fonts,
) -> Written {
    let (page_width, page_height) = options.paper.points();
    let text_width = page_width - 2.0 * PAGE.margin.x;
    let text_height = page_height - PAGE.margin.top - PAGE.margin.bottom;
    let title = options.title.trim();

    // The title opens the first page, once: the note's own first heading
    // when it says the same.
    let rest = match blocks.split_first() {
        Some((Block::Heading(1, content), rest)) if plain(content).trim() == title => rest,
        _ => blocks,
    };
    let mut layout = Layout::new(options, assets, text_height, headings(rest), fonts);
    let mut items = Vec::new();
    if !title.is_empty() {
        layout.title(title, &mut items, PAGE.margin.x, text_width);
    }
    layout.blocks(rest, PAGE.margin.x, text_width, &mut items);
    let (pages, anchors) = paginate::paginate(items, text_height);
    let count = pages.len().max(1);
    let header = layout.header_line(title, text_width);
    let embedded = layout.fonts.embed();

    let mut objects = Objects { bodies: Vec::new() };
    let catalog = objects.reserve();
    let tree = objects.reserve();
    let resources = objects.reserve();
    let fonts: Vec<(Font, usize)> = Font::ALL
        .iter()
        .map(|font| {
            (
                *font,
                objects.add(format!(
                    "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>",
                    font.base_name()
                )),
            )
        })
        .collect();
    let info = objects.add(format!(
        "<< /Title {} /Producer {} /Creator {} >>",
        pdf_text_string(title),
        pdf_text_string("Sub Rosa"),
        pdf_text_string("Sub Rosa")
    ));
    let images: Vec<usize> = layout
        .pictures
        .iter()
        .map(|picture| image_object(&mut objects, picture))
        .collect();
    let emoji: Vec<usize> = layout
        .fonts
        .emoji
        .iter()
        .map(|emoji| image_object(&mut objects, &emoji.picture))
        .collect();
    let fallback: Vec<(usize, usize)> = embedded
        .iter()
        .map(|face| (face.id, embed_font(&mut objects, face)))
        .collect();
    let font_refs: String = fonts
        .iter()
        .map(|(font, id)| format!("/{} {id} 0 R", font.resource()))
        .chain(
            fallback
                .iter()
                .map(|(face, id)| format!("/G{face} {id} 0 R")),
        )
        .collect::<Vec<_>>()
        .join(" ");
    let image_refs: String = images
        .iter()
        .enumerate()
        .map(|(index, id)| format!("/Im{} {id} 0 R", index + 1))
        .chain(
            emoji
                .iter()
                .enumerate()
                .map(|(index, id)| format!("/Em{} {id} 0 R", index + 1)),
        )
        .collect::<Vec<_>>()
        .join(" ");
    let faces = Faces {
        embedded: embedded.iter().map(|face| (face.id, face)).collect(),
        fonts: &layout.fonts,
    };
    objects.set(
        resources,
        format!("<< /Font << {font_refs} >> /XObject << {image_refs} >> >>"),
    );
    let page_ids: Vec<usize> = (0..count).map(|_| objects.reserve()).collect();
    let anchor_dest = |anchor: usize| -> Option<String> {
        let (page, y) = anchors.get(&anchor)?;
        Some(format!(
            "[{} 0 R /XYZ {:.2} {:.2} null]",
            page_ids[*page],
            PAGE.margin.x,
            page_height - PAGE.margin.top - y + 6.0
        ))
    };

    for (number, page) in pages.iter().enumerate() {
        let placed: Vec<(&layout::Item, f32)> =
            page.items.iter().map(|(item, y)| (item, *y)).collect();
        let draws = compose(&placed, &layout.decors, &[]);
        let mut ops = String::new();
        let mut annotations = Vec::new();
        for draw in draws.iter().map(|draw| draw.shifted(0.0, PAGE.margin.top)) {
            match draw {
                Draw::Fill {
                    x,
                    y,
                    w,
                    h,
                    colour: c,
                } => ops.push_str(&format!(
                    "{} rg {x:.2} {:.2} {w:.2} {h:.2} re f\n",
                    colour(c),
                    page_height - y - h
                )),
                Draw::Stroke {
                    x1,
                    y1,
                    x2,
                    y2,
                    width,
                    colour: c,
                    dashed,
                } => ops.push_str(&format!(
                    "{} RG {width:.2} w {}{x1:.2} {:.2} m {x2:.2} {:.2} l S{}\n",
                    colour(c),
                    if dashed { "[3 2] 0 d " } else { "" },
                    page_height - y1,
                    page_height - y2,
                    if dashed { " [] 0 d" } else { "" }
                )),
                Draw::Text { x, baseline, line } => {
                    for (x1, y1, x2, y2, url) in
                        text_ops(&mut ops, x, baseline, &line, page_height, &faces)
                    {
                        annotations.push(Annotation::Uri(x1, y1, x2, y2, url));
                    }
                }
                Draw::Picture { x, y, w, h, index } => ops.push_str(&format!(
                    "q {w:.2} 0 0 {h:.2} {x:.2} {:.2} cm /Im{} Do Q\n",
                    page_height - y - h,
                    index + 1
                )),
                Draw::Check {
                    x,
                    y,
                    size,
                    checked,
                } => {
                    let bottom = page_height - y - size;
                    ops.push_str(&format!(
                        "{} RG 0.8 w {x:.2} {bottom:.2} {size:.2} {size:.2} re S\n",
                        colour(PAGE.colours.muted)
                    ));
                    if checked {
                        ops.push_str(&format!(
                            "{} RG 1.2 w {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S\n",
                            colour(PAGE.colours.text),
                            x + size * 0.2,
                            bottom + size * 0.5,
                            x + size * 0.42,
                            bottom + size * 0.22,
                            x + size * 0.82,
                            bottom + size * 0.8
                        ));
                    }
                }
                Draw::Link { x, y, w, h, target } => {
                    let (x1, y1, x2, y2) = (x, page_height - y - h, x + w, page_height - y);
                    annotations.push(match target {
                        Target::Uri(url) => Annotation::Uri(x1, y1, x2, y2, url),
                        Target::Anchor(anchor) => Annotation::Anchor(x1, y1, x2, y2, anchor),
                    });
                }
                Draw::PageOf {
                    from,
                    right,
                    baseline,
                    anchor,
                    style,
                } => {
                    let Some((page, _)) = anchors.get(&anchor) else {
                        continue;
                    };
                    let number = (page + 1).to_string().into_bytes();
                    let width = style.font.width(&number, style.size);
                    let dot = style.font.width(b".", style.size) + 1.6;
                    let room = right - width - 4.0 - from;
                    let dots = (room / dot).floor().max(0.0) as usize;
                    let y = page_height - baseline;
                    let mut leaders = String::new();
                    for index in 0..dots {
                        leaders.push_str(&format!(
                            "BT /{} {:.2} Tf {:.2} {y:.2} Td (.) Tj ET\n",
                            style.font.resource(),
                            style.size,
                            right - width - 4.0 - dot * (index + 1) as f32
                        ));
                    }
                    ops.push_str(&format!("{} rg\n{leaders}", colour(style.colour)));
                    ops.push_str(&format!(
                        "BT /{} {:.2} Tf {:.2} {y:.2} Td {} Tj ET\n",
                        style.font.resource(),
                        style.size,
                        right - width,
                        pdf_string(&number)
                    ));
                }
            }
        }
        // The running header from the second page, and the page number.
        if let Some(header) = header.as_ref().filter(|_| number > 0) {
            let x = if header.rtl() {
                page_width - PAGE.margin.x - header.width
            } else {
                PAGE.margin.x
            };
            text_ops(
                &mut ops,
                x,
                PAGE.margin.top - PAGE.header.baseline_above_text,
                header,
                page_height,
                &faces,
            );
            ops.push_str(&format!(
                "{} RG {} w {:.2} {:.2} m {:.2} {:.2} l S\n",
                colour(PAGE.colours.rule),
                PAGE.header.rule_width,
                PAGE.margin.x,
                page_height - PAGE.margin.top + PAGE.header.rule_above_text,
                page_width - PAGE.margin.x,
                page_height - PAGE.margin.top + PAGE.header.rule_above_text
            ));
        }
        let folio = format!("{} / {count}", number + 1).into_bytes();
        ops.push_str(&format!(
            "BT /F1 {} Tf {} rg {:.2} {:.2} Td {} Tj ET\n",
            PAGE.footer.size,
            colour(PAGE.colours.muted),
            (page_width - Font::Regular.width(&folio, PAGE.footer.size)) / 2.0,
            PAGE.footer.baseline_from_bottom,
            pdf_string(&folio)
        ));
        let content = objects.add(Objects::stream(
            "/Filter /FlateDecode",
            &deflate(ops.as_bytes()),
        ));
        let annotation_ids: Vec<usize> = annotations
            .into_iter()
            .filter_map(|annotation| {
                let (rect, action) = match annotation {
                    Annotation::Uri(x1, y1, x2, y2, url) => (
                        (x1, y1, x2, y2),
                        format!("/A << /S /URI /URI {} >>", pdf_string(url.as_bytes())),
                    ),
                    Annotation::Anchor(x1, y1, x2, y2, anchor) => {
                        ((x1, y1, x2, y2), format!("/Dest {}", anchor_dest(anchor)?))
                    }
                };
                Some(objects.add(format!(
                    "<< /Type /Annot /Subtype /Link /Rect [{:.2} {:.2} {:.2} {:.2}] /Border [0 0 0] {action} >>",
                    rect.0, rect.1, rect.2, rect.3
                )))
            })
            .collect();
        let annots = if annotation_ids.is_empty() {
            String::new()
        } else {
            format!(
                " /Annots [{}]",
                annotation_ids
                    .iter()
                    .map(|id| format!("{id} 0 R"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        objects.set(
            page_ids[number],
            format!(
                "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {page_width:.2} {page_height:.2}] /Resources {resources} 0 R /Contents {content} 0 R{annots} >>"
            ),
        );
    }
    // A note with no items still has its one page.
    for id in page_ids.iter().skip(pages.len()) {
        let content = objects.add(Objects::stream("", b""));
        objects.set(
            *id,
            format!("<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {page_width:.2} {page_height:.2}] /Resources {resources} 0 R /Contents {content} 0 R >>"),
        );
    }
    objects.set(
        tree,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {count} >>",
            page_ids
                .iter()
                .map(|id| format!("{id} 0 R"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    );
    let outline = outline(&mut objects, &layout.headings, &anchor_dest);
    objects.set(
        catalog,
        format!(
            "<< /Type /Catalog /Pages {tree} 0 R /ViewerPreferences << /DisplayDocTitle true >>{} >>",
            outline
                .map(|id| format!(" /Outlines {id} 0 R /PageMode /UseOutlines"))
                .unwrap_or_default()
        ),
    );

    let mut out: Vec<u8> = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.bodies.len());
    for (index, body) in objects.bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.bodies.len() + 1
        )
        .as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.bodies.len() + 1
        )
        .as_bytes(),
    );
    let headings = layout
        .headings
        .iter()
        .enumerate()
        .filter_map(|(index, (_, text))| Some((text.clone(), anchors.get(&index)?.0)))
        .collect();
    Written {
        bytes: out,
        missing: layout.missing,
        pages: count,
        headings,
    }
}

/// The headings as the reader's sidebar, nested by level. `None` when the
/// note has no heading.
fn outline(
    objects: &mut Objects,
    headings: &[(u8, String)],
    dest: &dyn Fn(usize) -> Option<String>,
) -> Option<usize> {
    let entries: Vec<(usize, u8, String)> = headings
        .iter()
        .enumerate()
        .filter(|(index, _)| dest(*index).is_some())
        .map(|(index, (level, text))| (index, *level, text.clone()))
        .collect();
    if entries.is_empty() {
        return None;
    }
    let root = objects.reserve();
    let ids: Vec<usize> = entries.iter().map(|_| objects.reserve()).collect();
    // Each entry's parent: the nearest earlier entry of a lower level.
    let parents: Vec<Option<usize>> = (0..entries.len())
        .map(|index| {
            (0..index)
                .rev()
                .find(|earlier| entries[*earlier].1 < entries[index].1)
        })
        .collect();
    let children = |parent: Option<usize>| -> Vec<usize> {
        (0..entries.len())
            .filter(|index| parents[*index] == parent)
            .collect()
    };
    let descendants = |index: usize| -> usize {
        (index + 1..entries.len())
            .take_while(|later| entries[*later].1 > entries[index].1)
            .count()
    };
    let mut bodies: HashMap<usize, String> = HashMap::new();
    for parent in std::iter::once(None).chain((0..entries.len()).map(Some)) {
        let kids = children(parent);
        for (position, index) in kids.iter().enumerate() {
            let (anchor, _, text) = &entries[*index];
            let mut body = format!(
                "<< /Title {} /Parent {} 0 R /Dest {}",
                pdf_text_string(text),
                parent.map_or(root, |parent| ids[parent]),
                dest(*anchor).unwrap_or_default()
            );
            if position > 0 {
                body.push_str(&format!(" /Prev {} 0 R", ids[kids[position - 1]]));
            }
            if let Some(next) = kids.get(position + 1) {
                body.push_str(&format!(" /Next {} 0 R", ids[*next]));
            }
            let own = children(Some(*index));
            if let (Some(first), Some(last)) = (own.first(), own.last()) {
                body.push_str(&format!(
                    " /First {} 0 R /Last {} 0 R /Count {}",
                    ids[*first],
                    ids[*last],
                    descendants(*index)
                ));
            }
            body.push_str(" >>");
            bodies.insert(ids[*index], body);
        }
    }
    for (id, body) in bodies {
        objects.set(id, body);
    }
    let top = children(None);
    objects.set(
        root,
        format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            ids[top[0]],
            ids[*top.last().unwrap_or(&top[0])],
            entries.len()
        ),
    );
    Some(root)
}

#[cfg(test)]
mod tests;
