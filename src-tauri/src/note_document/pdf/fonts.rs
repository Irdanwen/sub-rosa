//! The PDF's fallback type: every character the base fonts cannot print.
//!
//! The base fonts (Helvetica, Courier) print what WinAnsi holds, and a note
//! written in English or French never leaves them, so its file stays as
//! small as before. Anything else (Greek, Cyrillic, Hebrew, Arabic, Chinese,
//! Japanese, Korean, mathematical symbols, emoji) is set in one of the
//! system's own fonts, found where the system keeps them when the export
//! runs: nothing is downloaded and nothing is bundled (ADR-0176, addendum).
//!
//! - A font is read where it lies (mapped, not copied), so a 190 MB emoji
//!   font costs only the pages that are touched.
//! - Text is shaped (`rustybuzz`): Arabic letters join, an emoji sequence
//!   becomes its one glyph, a right-to-left run comes back in visual order.
//! - Only the glyphs the note uses are embedded (`subsetter`), as a CID font
//!   with a `ToUnicode` map, so the text can still be searched and copied.
//! - A colour emoji font holds pictures, not outlines: each emoji used is
//!   drawn as a small image. A font with outlines (a monochrome emoji font)
//!   is embedded like any other.
//! - A character no font holds is drawn as an empty box and counted; the
//!   export menu tells the person and offers the Word file.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use rustybuzz::ttf_parser;

use super::text::Style;
use crate::conversation_export::pdf::win_ansi;
use crate::note_document::assets::{for_pdf, PdfPicture};

/// The ppem asked of a colour emoji font: sharp at body size when printed.
const EMOJI_PPEM: u16 = 96;
/// At most this many fonts outside the named lists are opened to find a
/// character, so a rare one cannot make the export read every font.
const GENERIC_LIMIT: usize = 200;

/// Fonts for ordinary text, best first. File names, compared without case,
/// across macOS and iOS, Windows, Android and Linux.
const TEXT: &[&str] = &[
    "Helvetica.ttc",
    "HelveticaNeue.ttc",
    "Arial.ttf",
    "segoeui.ttf",
    "Roboto-Regular.ttf",
    "NotoSans-Regular.ttf",
    "DejaVuSans.ttf",
    "LiberationSans-Regular.ttf",
];
const HEBREW: &[&str] = &["ArialHB.ttc", "SFHebrew.ttf", "NotoSansHebrew-Regular.ttf"];
const ARABIC: &[&str] = &[
    "GeezaPro.ttc",
    "SFArabic.ttf",
    "NotoNaskhArabic-Regular.ttf",
    "NotoSansArabic-Regular.ttf",
];
const CHINESE: &[&str] = &[
    "PingFang.ttc",
    "Hiragino Sans GB.ttc",
    "STHeiti Light.ttc",
    "msyh.ttc",
    "NotoSansCJK-Regular.ttc",
    "NotoSansSC-Regular.otf",
    "DroidSansFallbackFull.ttf",
    "DroidSansFallback.ttf",
];
const JAPANESE: &[&str] = &[
    "ヒラギノ角ゴシック W3.ttc",
    "HiraginoSans-W3.ttc",
    "YuGothR.ttc",
    "YuGothM.ttc",
    "NotoSansCJKjp-Regular.otf",
];
const KOREAN: &[&str] = &[
    "AppleSDGothicNeo.ttc",
    "malgun.ttf",
    "NotoSansCJKkr-Regular.otf",
];
const SYMBOLS: &[&str] = &[
    "Apple Symbols.ttf",
    "STIXTwoMath.otf",
    "STIXTwoText.ttf",
    "seguisym.ttf",
    "cambria.ttc",
    "NotoSansMath-Regular.ttf",
    "NotoSansSymbols-Regular.ttf",
    "NotoSansSymbols2-Regular.ttf",
    "DejaVuSans.ttf",
    "Arial Unicode.ttf",
];
const EMOJI: &[&str] = &[
    "Apple Color Emoji.ttc",
    "AppleColorEmoji@2x.ttc",
    "AppleColorEmoji.ttc",
    "seguiemj.ttf",
    "NotoColorEmoji.ttf",
    "NotoColorEmoji-emojicompat.ttf",
    "NotoEmoji-Regular.ttf",
];

/// Where each platform keeps its fonts.
fn roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if cfg!(any(target_os = "macos", target_os = "ios")) {
        roots.push(PathBuf::from("/System/Library/Fonts"));
        roots.push(PathBuf::from("/Library/Fonts"));
    } else if cfg!(target_os = "windows") {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        roots.push(PathBuf::from(windows).join("Fonts"));
    } else if cfg!(target_os = "android") {
        roots.push(PathBuf::from("/system/fonts"));
        roots.push(PathBuf::from("/product/fonts"));
    } else {
        roots.push(PathBuf::from("/usr/share/fonts"));
        roots.push(PathBuf::from("/usr/local/share/fonts"));
    }
    roots
}

/// The font files under `roots`, by lower-case file name.
fn discover(roots: &[PathBuf]) -> HashMap<String, PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut HashMap<String, PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                if depth > 0 {
                    walk(&path, depth - 1, out);
                }
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let lower = name.to_lowercase();
            let font = [".ttf", ".ttc", ".otf", ".otc"]
                .iter()
                .any(|extension| lower.ends_with(extension));
            // The last-resort font maps every code point to a labelled box;
            // the file draws its own box instead, and counts it.
            if font && !lower.starts_with("lastresort") {
                out.entry(lower).or_insert(path);
            }
        }
    }
    let mut out = HashMap::new();
    for root in roots {
        walk(root, 3, &mut out);
    }
    out
}

fn system() -> &'static HashMap<String, PathBuf> {
    static SYSTEM: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    SYSTEM.get_or_init(|| discover(&roots()))
}

/// A font's bytes, mapped where the system keeps it.
struct Data(memmap2::Mmap);

impl std::ops::Deref for Data {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

fn map(path: &Path) -> Option<Data> {
    let file = File::open(path).ok()?;
    // SAFETY: a system font file, opened read-only. The map lives as long
    // as this export; the system does not rewrite its fonts in place, and a
    // font it replaces is unlinked, which leaves this map valid.
    #[allow(unsafe_code)]
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some(Data(map))
}

/// What the layout needs to know about a face: its widths, and whether its
/// glyphs are pictures.
pub struct FaceInfo {
    pub id: usize,
    units_per_em: f32,
    advances: Vec<u16>,
    pub bitmap: bool,
}

impl FaceInfo {
    /// A glyph's advance at size 1.
    pub fn advance(&self, glyph: u16) -> f32 {
        let units = self
            .advances
            .get(usize::from(glyph))
            .or(self.advances.last())
            .copied()
            .unwrap_or(0);
        f32::from(units) / self.units_per_em
    }
}

/// A fallback face, as a style names it. Two refer to the same face when
/// their ids are equal.
#[derive(Clone)]
pub struct FaceRef(pub Arc<FaceInfo>);

impl PartialEq for FaceRef {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl std::fmt::Debug for FaceRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Face#{}", self.0.id)
    }
}

/// An emoji drawn from a colour font: the picture and where it sits, in ems
/// from the glyph's origin on the baseline (y up).
pub struct Emoji {
    pub picture: PdfPicture,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

struct Loaded {
    data: Data,
    index: u32,
    name: String,
    info: Arc<FaceInfo>,
    /// Every glyph a page draws, and the text it stands for.
    used: BTreeMap<u16, String>,
    emoji: HashMap<u16, Option<usize>>,
}

/// An embedded face, cut to the glyphs used.
pub struct Embedded {
    pub id: usize,
    pub name: String,
    /// The subset font program, and whether it holds CFF outlines.
    pub program: Vec<u8>,
    pub cff: bool,
    /// Old glyph id to the id in the subset.
    pub remap: HashMap<u16, u16>,
    /// New glyph id, width in thousandths of an em, text.
    pub glyphs: Vec<(u16, f32, String)>,
    pub bbox: [f32; 4],
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
}

/// Which list to look in first for a character.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hint {
    Text,
    Japanese,
    Korean,
}

/// The fallback faces of one export.
pub struct Fonts {
    files: &'static HashMap<String, PathBuf>,
    loaded: Vec<Loaded>,
    by_name: HashMap<String, Option<usize>>,
    covers: HashMap<(usize, char), bool>,
    generic: Option<Vec<String>>,
    pub emoji: Vec<Emoji>,
}

fn empty() -> &'static HashMap<String, PathBuf> {
    static EMPTY: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    EMPTY.get_or_init(HashMap::new)
}

/// Can the base fonts print this character as itself?
pub fn base(c: char) -> bool {
    matches!(win_ansi(c), Some(byte) if byte != b'?' || c == '?')
}

fn is_emoji(c: char) -> bool {
    matches!(u32::from(c),
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0xFE0F)
}

/// Characters that belong to the cluster before them.
fn extends(c: char) -> bool {
    matches!(u32::from(c),
        0x200D
        | 0xFE00..=0xFE0F
        | 0xE0100..=0xE01EF
        | 0x1F3FB..=0x1F3FF
        | 0xE0020..=0xE007F
        | 0x20D0..=0x20FF
        | 0x0300..=0x036F
        | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF
        | 0xFE20..=0xFE2F
        | 0x0591..=0x05BD
        | 0x05BF
        | 0x05C1..=0x05C2
        | 0x05C4..=0x05C5
        | 0x05C7
        | 0x0610..=0x061A
        | 0x064B..=0x065F
        | 0x0670
        | 0x06D6..=0x06DC
        | 0x06DF..=0x06E4
        | 0x06E7..=0x06E8
        | 0x06EA..=0x06ED)
}

fn regional(c: char) -> bool {
    matches!(u32::from(c), 0x1F1E6..=0x1F1FF)
}

/// Scripts that break between any two characters.
fn breaks_anywhere(c: char) -> bool {
    matches!(u32::from(c),
        0x2E80..=0x2FFF | 0x3000..=0x303F | 0x3040..=0x30FF | 0x3100..=0x31FF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
        | 0x20000..=0x3FFFF)
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        other => other,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Base,
    Face(usize),
    Missing,
}

/// Text cut into the runs a line holds: base-font bytes, glyph ids of a
/// fallback face, or empty boxes.
pub struct Shaped {
    pub runs: Vec<(Vec<u8>, Style)>,
    pub missing: usize,
}

impl Fonts {
    /// The fonts of the system the export runs on.
    pub fn system() -> Self {
        Self::with(system())
    }

    /// No fallback at all: what the base fonts cannot print is a box.
    pub fn none() -> Self {
        Self::with(empty())
    }

    fn with(files: &'static HashMap<String, PathBuf>) -> Self {
        Self {
            files,
            loaded: Vec::new(),
            by_name: HashMap::new(),
            covers: HashMap::new(),
            generic: None,
            emoji: Vec::new(),
        }
    }

    pub fn face(&self, id: usize) -> Option<&FaceInfo> {
        self.loaded.get(id).map(|loaded| &*loaded.info)
    }

    fn load(&mut self, name: &str) -> Option<usize> {
        let key = name.to_lowercase();
        if let Some(known) = self.by_name.get(&key) {
            return *known;
        }
        let data = self.files.get(&key).and_then(|path| map(path));
        let loaded = data.and_then(|data| self.open(data, name));
        let id = loaded.map(|loaded| {
            self.loaded.push(loaded);
            self.loaded.len() - 1
        });
        self.by_name.insert(key, id);
        id
    }

    fn open(&self, data: Data, file: &str) -> Option<Loaded> {
        let face = ttf_parser::Face::parse(&data, 0).ok()?;
        let tables = face.tables();
        // A colour font may also carry empty outlines: its pictures win.
        let bitmap = tables.sbix.is_some() || tables.cbdt.is_some();
        let outlines = tables.glyf.is_some() || tables.cff.is_some();
        if !outlines && !bitmap {
            return None;
        }
        let advances = (0..face.number_of_glyphs())
            .map(|glyph| {
                face.glyph_hor_advance(ttf_parser::GlyphId(glyph))
                    .unwrap_or(0)
            })
            .collect();
        let name = face
            .names()
            .into_iter()
            .find(|name| name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
            .and_then(|name| name.to_string())
            .unwrap_or_else(|| file.split('.').next().unwrap_or("Font").to_string())
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(40)
            .collect();
        let units_per_em = f32::from(face.units_per_em().max(1));
        Some(Loaded {
            info: Arc::new(FaceInfo {
                id: self.loaded.len(),
                units_per_em,
                advances,
                bitmap,
            }),
            data,
            index: 0,
            name,
            used: BTreeMap::new(),
            emoji: HashMap::new(),
        })
    }

    fn covers(&mut self, id: usize, c: char) -> bool {
        if let Some(known) = self.covers.get(&(id, c)) {
            return *known;
        }
        let loaded = &self.loaded[id];
        // A colour font maps some characters only to be joined (a flag's
        // two letters): whether a picture comes out is known once shaped.
        let found = ttf_parser::Face::parse(&loaded.data, loaded.index)
            .is_ok_and(|face| face.glyph_index(c).is_some());
        self.covers.insert((id, c), found);
        found
    }

    fn lists(emoji: bool, hint: Hint) -> Vec<&'static [&'static str]> {
        let cjk: [&'static [&'static str]; 3] = match hint {
            Hint::Japanese => [JAPANESE, CHINESE, KOREAN],
            Hint::Korean => [KOREAN, CHINESE, JAPANESE],
            Hint::Text => [CHINESE, JAPANESE, KOREAN],
        };
        let mut lists = Vec::new();
        if emoji {
            lists.push(EMOJI);
        }
        lists.extend([TEXT, HEBREW, ARABIC]);
        lists.extend(cjk);
        lists.push(SYMBOLS);
        if !emoji {
            lists.push(EMOJI);
        }
        lists
    }

    /// The first face that holds `c`, in the order the lists give.
    fn find(&mut self, c: char, emoji: bool, hint: Hint) -> Option<usize> {
        for list in Self::lists(emoji, hint) {
            for name in list {
                if let Some(id) = self.load(name) {
                    if self.covers(id, c) {
                        return Some(id);
                    }
                }
            }
        }
        // Then the system's other Noto fonts, which cover the rarer scripts.
        let generic = self.generic.get_or_insert_with(|| {
            let mut names: Vec<String> = self
                .files
                .keys()
                .filter(|name| name.starts_with("noto") && name.contains("regular"))
                .cloned()
                .collect();
            names.sort();
            names.truncate(GENERIC_LIMIT);
            names
        });
        for name in generic.clone() {
            if let Some(id) = self.load(&name) {
                if self.covers(id, c) {
                    return Some(id);
                }
            }
        }
        None
    }

    /// One paragraph's text, each part in its style, as runs in the order
    /// they are read (a line puts them in visual order once it is cut).
    /// A part of exactly `\n` is a line break.
    pub fn paragraph(&mut self, parts: &[(String, Style)]) -> Shaped {
        let all_base = parts
            .iter()
            .all(|(text, _)| text.chars().all(|c| base(c) || c == '\n' || c == '\t'));
        if all_base {
            let runs = parts
                .iter()
                .map(|(text, style)| {
                    if text == "\n" {
                        return (b"\n".to_vec(), style.clone());
                    }
                    let bytes = text
                        .chars()
                        .map(|c| match c {
                            '\n' | '\t' if !style.keep_spaces => b' ',
                            c => win_ansi(c).unwrap_or(b'?'),
                        })
                        .collect();
                    (bytes, style.clone())
                })
                .collect();
            return Shaped { runs, missing: 0 };
        }
        let full: String = parts.iter().map(|(text, _)| text.as_str()).collect();
        let hint = if full
            .chars()
            .any(|c| matches!(u32::from(c), 0x3040..=0x30FF))
        {
            Hint::Japanese
        } else if full
            .chars()
            .any(|c| matches!(u32::from(c), 0xAC00..=0xD7AF | 0x1100..=0x11FF))
        {
            Hint::Korean
        } else {
            Hint::Text
        };
        let bidi = unicode_bidi::BidiInfo::new(&full, None);
        let mut runs = Vec::new();
        let mut missing = 0;
        let mut offset = 0;
        for (text, style) in parts {
            if text == "\n" {
                runs.push((b"\n".to_vec(), style.clone()));
                offset += text.len();
                continue;
            }
            // Clusters: a character with what extends it.
            let mut clusters: Vec<(usize, usize)> = Vec::new();
            let mut previous: Option<char> = None;
            for (index, c) in text.char_indices() {
                let joins = previous.is_some_and(|before| {
                    before == '\u{200D}'
                        || (regional(before) && regional(c) && {
                            clusters
                                .last()
                                .is_some_and(|(start, end)| text[*start..*end].chars().count() == 1)
                        })
                });
                match clusters.last_mut() {
                    Some((_, end)) if extends(c) || joins => *end = index + c.len_utf8(),
                    _ => clusters.push((index, index + c.len_utf8())),
                }
                previous = Some(c);
            }
            let mut segments: Vec<(Target, u8, usize, usize, usize)> = Vec::new();
            for (start, end) in clusters {
                let cluster = &text[start..end];
                let first = cluster.chars().next().unwrap_or(' ');
                let single = cluster.chars().nth(1).is_none();
                let target = if single && (base(first) || first == '\n' || first == '\t') {
                    Target::Base
                } else {
                    let emoji = cluster.chars().any(is_emoji) || regional(first);
                    match self.find(first, emoji, hint) {
                        Some(id) => Target::Face(id),
                        None if first.is_control() || first == '\u{200B}' => continue,
                        None => Target::Missing,
                    }
                };
                let level = bidi
                    .levels
                    .get(offset + start)
                    .map_or(0, |level| level.number());
                match segments.last_mut() {
                    Some((t, l, _, end_at, count))
                        if *t == target && *l == level && *end_at == start =>
                    {
                        *end_at = end;
                        *count += 1;
                    }
                    _ => segments.push((target, level, start, end, 1)),
                }
            }
            for (target, level, start, end, count) in segments {
                let piece = &text[start..end];
                let mut style = style.clone();
                style.level = level;
                match target {
                    Target::Base => {
                        let chars: Vec<char> = if level % 2 == 1 {
                            piece.chars().rev().map(mirror).collect()
                        } else {
                            piece.chars().collect()
                        };
                        let bytes = chars
                            .into_iter()
                            .map(|c| match c {
                                '\n' | '\t' if !style.keep_spaces => b' ',
                                c => win_ansi(c).unwrap_or(b'?'),
                            })
                            .collect();
                        runs.push((bytes, style));
                    }
                    Target::Missing => {
                        missing += count;
                        style.missing = true;
                        runs.push((vec![0; count], style));
                    }
                    Target::Face(id) => {
                        style.breakable = piece.chars().all(breaks_anywhere);
                        let glyphs = self.shape(id, piece, level % 2 == 1);
                        if self.loaded[id].info.bitmap {
                            // A glyph without a picture prints as a box.
                            missing += glyphs
                                .iter()
                                .filter(|glyph| self.emoji_of(id, **glyph).is_none())
                                .count();
                        }
                        style.face = Some(FaceRef(self.loaded[id].info.clone()));
                        let bytes = glyphs
                            .iter()
                            .flat_map(|glyph| glyph.to_be_bytes())
                            .collect();
                        runs.push((bytes, style));
                    }
                }
            }
            offset += text.len();
        }
        Shaped { runs, missing }
    }

    /// The glyphs of `text` in `face`, in visual order, each remembered with
    /// the text it stands for.
    fn shape(&mut self, id: usize, text: &str, rtl: bool) -> Vec<u16> {
        let loaded = &mut self.loaded[id];
        let Some(face) = rustybuzz::Face::from_slice(&loaded.data, loaded.index) else {
            return Vec::new();
        };
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            rustybuzz::Direction::RightToLeft
        } else {
            rustybuzz::Direction::LeftToRight
        });
        let shaped = rustybuzz::shape(&face, &[], buffer);
        let infos = shaped.glyph_infos();
        // Each cluster's text runs to the next cluster's start, in reading
        // order.
        let mut starts: Vec<usize> = infos.iter().map(|info| info.cluster as usize).collect();
        starts.sort_unstable();
        starts.dedup();
        let text_of = |cluster: usize| -> String {
            let end = starts
                .iter()
                .find(|start| **start > cluster)
                .copied()
                .unwrap_or(text.len());
            text.get(cluster..end).unwrap_or("").to_string()
        };
        let mut seen = std::collections::HashSet::new();
        let mut glyphs = Vec::with_capacity(infos.len());
        for info in infos {
            let glyph = u16::try_from(info.glyph_id).unwrap_or(0);
            let cluster = info.cluster as usize;
            let text = if seen.insert(cluster) {
                text_of(cluster)
            } else {
                String::new()
            };
            let entry = loaded.used.entry(glyph).or_default();
            if entry.is_empty() {
                *entry = text;
            }
            glyphs.push(glyph);
        }
        if loaded.info.bitmap {
            for glyph in &glyphs {
                self.emoji_for(id, *glyph);
            }
        }
        glyphs
    }

    /// The picture of a colour font's glyph, made once.
    pub fn emoji_for(&mut self, id: usize, glyph: u16) -> Option<usize> {
        let loaded = &mut self.loaded[id];
        if let Some(known) = loaded.emoji.get(&glyph) {
            return *known;
        }
        let face = ttf_parser::Face::parse(&loaded.data, loaded.index).ok();
        let made = face
            .as_ref()
            .and_then(|face| face.glyph_raster_image(ttf_parser::GlyphId(glyph), EMOJI_PPEM))
            .filter(|image| image.format == ttf_parser::RasterImageFormat::PNG)
            .and_then(|image| {
                let ppem = f32::from(image.pixels_per_em.max(1));
                let picture = for_pdf(image.data)?;
                Some(Emoji {
                    x: f32::from(image.x) / ppem,
                    y: f32::from(image.y) / ppem,
                    w: f32::from(image.width.max(1)) / ppem,
                    h: f32::from(image.height.max(1)) / ppem,
                    picture,
                })
            });
        let index = made.map(|emoji| {
            self.emoji.push(emoji);
            self.emoji.len() - 1
        });
        self.loaded[id].emoji.insert(glyph, index);
        index
    }

    /// Looks up the picture of a glyph already shaped.
    pub fn emoji_of(&self, id: usize, glyph: u16) -> Option<usize> {
        self.loaded.get(id)?.emoji.get(&glyph).copied().flatten()
    }

    /// Every outline face used, cut to its glyphs. A face that cannot be
    /// cut is left out, and its glyphs print as boxes.
    pub fn embed(&self) -> Vec<Embedded> {
        let mut out = Vec::new();
        for (id, loaded) in self.loaded.iter().enumerate() {
            if loaded.info.bitmap || loaded.used.is_empty() {
                continue;
            }
            let Ok(face) = ttf_parser::Face::parse(&loaded.data, loaded.index) else {
                continue;
            };
            let mut remapper = subsetter::GlyphRemapper::new();
            let mut remap = HashMap::new();
            for glyph in loaded.used.keys() {
                remap.insert(*glyph, remapper.remap(*glyph));
            }
            let Ok(program) = subsetter::subset(&loaded.data, loaded.index, &remapper) else {
                continue;
            };
            let scale = 1000.0 / loaded.info.units_per_em;
            let glyphs = loaded
                .used
                .iter()
                .map(|(old, text)| (remap[old], loaded.info.advance(*old) * 1000.0, text.clone()))
                .collect();
            let bbox = face.global_bounding_box();
            out.push(Embedded {
                id,
                name: loaded.name.clone(),
                cff: program.starts_with(b"OTTO"),
                program,
                remap,
                glyphs,
                bbox: [
                    f32::from(bbox.x_min) * scale,
                    f32::from(bbox.y_min) * scale,
                    f32::from(bbox.x_max) * scale,
                    f32::from(bbox.y_max) * scale,
                ],
                ascent: f32::from(face.ascender()) * scale,
                descent: f32::from(face.descender()) * scale,
                cap_height: f32::from(face.capital_height().unwrap_or(face.ascender())) * scale,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note_document::pdf::text::Font;

    fn style() -> Style {
        Style::plain(Font::Regular, 10.0, [0.0; 3])
    }

    #[test]
    fn western_text_never_leaves_the_base_fonts() {
        let shaped = Fonts::none().paragraph(&[("Café « crème » €5".into(), style())]);
        assert_eq!(shaped.missing, 0);
        assert_eq!(shaped.runs.len(), 1);
        assert!(shaped.runs[0].1.face.is_none());
    }

    #[test]
    fn without_a_font_a_character_is_a_counted_box_never_a_question_mark() {
        let shaped = Fonts::none().paragraph(&[("Ωμέγα 🙂 ok".into(), style())]);
        assert_eq!(shaped.missing, 6);
        assert!(shaped
            .runs
            .iter()
            .filter(|(_, style)| style.missing)
            .all(|(bytes, _)| bytes.iter().all(|byte| *byte == 0)));
        assert!(!shaped
            .runs
            .iter()
            .any(|(bytes, style)| !style.missing && bytes.contains(&b'?')));
    }

    #[test]
    fn an_emoji_sequence_is_one_cluster() {
        // A family (ZWJ), a flag (two regional indicators), a skin tone, a
        // keycap: four boxes, not eleven.
        let shaped = Fonts::none().paragraph(&[(
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{1F1EB}\u{1F1F7} \u{1F44B}\u{1F3FD} 1\u{FE0F}\u{20E3}"
                .into(),
            style(),
        )]);
        assert_eq!(shaped.missing, 4);
    }

    #[test]
    fn right_to_left_text_carries_its_level() {
        let shaped = Fonts::none().paragraph(&[("abc שלום, עולם".into(), style())]);
        let levels: Vec<u8> = shaped.runs.iter().map(|(_, style)| style.level).collect();
        assert_eq!(levels.first(), Some(&0));
        assert!(levels.iter().any(|level| level % 2 == 1));
    }
}
