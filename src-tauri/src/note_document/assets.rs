//! The pictures a note cites (ADR-0171), made ready for a Word file or a PDF.
//!
//! A picture is read by its id from the note-assets folder and nowhere else:
//! the id is checked by [`crate::note_assets::is_valid_id`] before it touches
//! a path, as every other reader of that folder does. A picture that is not
//! on the device, or that does not decode, is a gap the document says it has
//! (the label for it comes with the request), never a broken file.
//!
//! What each format can carry decides the rest:
//!
//! - **Word** takes PNG, JPEG and GIF as they are. A WebP is re-encoded as
//!   PNG, and a photo whose EXIF says to turn it is turned first, because the
//!   webview honours that tag and a reader of the file might not.
//! - **PDF** takes a JPEG as it is (`DCTDecode`), when its pixels need no
//!   turning and it is grey or RGB. Anything else is decoded, turned upright,
//!   brought down to [`PDF_MAX_SIDE`] pixels on its long side (plenty at
//!   print size), and written as a JPEG, or as deflated RGB plus an alpha
//!   mask when it has transparency.

use std::io::{Cursor, Write};
use std::path::PathBuf;

use image::{DynamicImage, ImageDecoder, ImageFormat};

/// The long side of a picture redrawn for a PDF: 300 dpi across a 17 cm
/// column is about 2,000 pixels.
pub const PDF_MAX_SIDE: u32 = 2000;

/// Where the bytes of a cited picture come from.
pub trait AssetSource {
    fn load(&self, id: &str) -> Option<Vec<u8>>;
}

/// The device's note-assets folder.
pub struct Folder(pub PathBuf);

impl AssetSource for Folder {
    fn load(&self, id: &str) -> Option<Vec<u8>> {
        if !crate::note_assets::is_valid_id(id) {
            return None;
        }
        let path = self.0.join(id);
        let size = std::fs::metadata(&path).ok()?.len();
        if size > crate::note_assets::MAX_BYTES {
            return None;
        }
        std::fs::read(path).ok()
    }
}

/// No pictures at all: a report, an assistant document.
pub struct NoAssets;

impl AssetSource for NoAssets {
    fn load(&self, _id: &str) -> Option<Vec<u8>> {
        None
    }
}

/// A picture as a Word file embeds it.
#[derive(Debug, Clone)]
pub struct WordPicture {
    pub bytes: Vec<u8>,
    /// `png`, `jpeg` or `gif`: the part's extension, and its content type's.
    pub extension: &'static str,
    pub width: u32,
    pub height: u32,
}

/// A picture as a PDF draws it.
#[derive(Debug, Clone)]
pub struct PdfPicture {
    pub width: u32,
    pub height: u32,
    pub data: PdfPixels,
}

#[derive(Debug, Clone)]
pub enum PdfPixels {
    /// JPEG bytes, and 1 (grey) or 3 (RGB) components.
    Jpeg(Vec<u8>, u8),
    /// Deflated RGB, and a deflated grey alpha mask.
    Flate { rgb: Vec<u8>, alpha: Vec<u8> },
}

struct Probe {
    format: ImageFormat,
    width: u32,
    height: u32,
    upright: bool,
    rgb_or_grey: Option<u8>,
}

fn probe(bytes: &[u8]) -> Option<Probe> {
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    let upright = decoder.orientation().map_or(true, |orientation| {
        orientation == image::metadata::Orientation::NoTransforms
    });
    let rgb_or_grey = match decoder.color_type() {
        image::ColorType::L8 => Some(1),
        image::ColorType::Rgb8 => Some(3),
        _ => None,
    };
    (width > 0 && height > 0).then_some(Probe {
        format,
        width,
        height,
        upright,
        rgb_or_grey,
    })
}

/// Decoded and turned the way the webview shows it.
fn upright(bytes: &[u8]) -> Option<DynamicImage> {
    let mut decoder = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    Some(picture)
}

fn encode(picture: &DynamicImage, format: ImageFormat) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    match format {
        ImageFormat::Jpeg => {
            let rgb = DynamicImage::ImageRgb8(picture.to_rgb8());
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 86);
            encoder.encode_image(&rgb).ok()?;
        }
        _ => picture.write_to(&mut out, format).ok()?,
    }
    Some(out.into_inner())
}

/// The picture for a Word file, or `None` when it does not decode.
pub fn for_word(bytes: &[u8]) -> Option<WordPicture> {
    let probe = probe(bytes)?;
    let extension = match probe.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        _ => "",
    };
    if !extension.is_empty() && probe.upright {
        return Some(WordPicture {
            bytes: bytes.to_vec(),
            extension,
            width: probe.width,
            height: probe.height,
        });
    }
    let picture = upright(bytes)?;
    let (format, extension) = if probe.format == ImageFormat::Jpeg {
        (ImageFormat::Jpeg, "jpeg")
    } else {
        (ImageFormat::Png, "png")
    };
    Some(WordPicture {
        bytes: encode(&picture, format)?,
        extension,
        width: picture.width(),
        height: picture.height(),
    })
}

fn deflate(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).ok()?;
    encoder.finish().ok()
}

/// The picture for a PDF, or `None` when it does not decode.
pub fn for_pdf(bytes: &[u8]) -> Option<PdfPicture> {
    let probe = probe(bytes)?;
    if probe.format == ImageFormat::Jpeg
        && probe.upright
        && probe.width.max(probe.height) <= PDF_MAX_SIDE * 3 / 2
    {
        if let Some(components) = probe.rgb_or_grey {
            return Some(PdfPicture {
                width: probe.width,
                height: probe.height,
                data: PdfPixels::Jpeg(bytes.to_vec(), components),
            });
        }
    }
    let mut picture = upright(bytes)?;
    if picture.width().max(picture.height()) > PDF_MAX_SIDE {
        picture = picture.resize(
            PDF_MAX_SIDE,
            PDF_MAX_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    let (width, height) = (picture.width(), picture.height());
    let rgba = picture.to_rgba8();
    let transparent = rgba.pixels().any(|pixel| pixel[3] < 255);
    if !transparent {
        return Some(PdfPicture {
            width,
            height,
            data: PdfPixels::Jpeg(encode(&picture, ImageFormat::Jpeg)?, 3),
        });
    }
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    let mut alpha = Vec::with_capacity(rgba.len() / 4);
    for pixel in rgba.pixels() {
        rgb.extend_from_slice(&pixel.0[..3]);
        alpha.push(pixel[3]);
    }
    Some(PdfPicture {
        width,
        height,
        data: PdfPixels::Flate {
            rgb: deflate(&rgb)?,
            alpha: deflate(&alpha)?,
        },
    })
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use std::collections::HashMap;

    /// Pictures held in memory, by id.
    #[derive(Default)]
    pub struct Memory(pub HashMap<String, Vec<u8>>);

    impl AssetSource for Memory {
        fn load(&self, id: &str) -> Option<Vec<u8>> {
            self.0.get(id).cloned()
        }
    }

    /// A small picture in `format`, `width` by `height`, half transparent
    /// when `alpha`.
    pub fn picture(format: ImageFormat, width: u32, height: u32, alpha: bool) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([
                (x * 255 / width.max(1)) as u8,
                (y * 255 / height.max(1)) as u8,
                160,
                if alpha && x < width / 2 { 96 } else { 255 },
            ])
        });
        let picture = DynamicImage::ImageRgba8(image);
        encode(&picture, format).expect("a test picture encodes")
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::picture;
    use super::*;

    #[test]
    fn word_keeps_what_it_reads_and_turns_webp_into_png() {
        let png = picture(ImageFormat::Png, 40, 20, true);
        let kept = for_word(&png).unwrap();
        assert_eq!((kept.extension, kept.width, kept.height), ("png", 40, 20));
        assert_eq!(kept.bytes, png);
        let webp = picture(ImageFormat::WebP, 30, 10, false);
        let turned = for_word(&webp).unwrap();
        assert_eq!(turned.extension, "png");
        assert!(turned.bytes.starts_with(b"\x89PNG"));
        assert!(for_word(b"not a picture").is_none());
    }

    #[test]
    fn a_pdf_takes_a_jpeg_as_it_is_and_masks_transparency() {
        let jpeg = picture(ImageFormat::Jpeg, 64, 48, false);
        let kept = for_pdf(&jpeg).unwrap();
        assert!(matches!(&kept.data, PdfPixels::Jpeg(bytes, 3) if *bytes == jpeg));
        let png = picture(ImageFormat::Png, 64, 48, true);
        let masked = for_pdf(&png).unwrap();
        assert!(matches!(masked.data, PdfPixels::Flate { .. }));
        let opaque = for_pdf(&picture(ImageFormat::Png, 64, 48, false)).unwrap();
        assert!(matches!(opaque.data, PdfPixels::Jpeg(_, 3)));
    }

    #[test]
    fn a_large_picture_is_brought_down_to_print_size() {
        let big = picture(ImageFormat::Png, PDF_MAX_SIDE * 2, 100, false);
        let small = for_pdf(&big).unwrap();
        assert_eq!(small.width, PDF_MAX_SIDE);
        assert_eq!(small.height, 50);
    }

    #[test]
    fn the_folder_reads_only_a_well_formed_id() {
        let dir = tempfile::tempdir().unwrap();
        let id = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png";
        std::fs::write(dir.path().join(id), b"bytes").unwrap();
        std::fs::write(dir.path().join("secret.txt"), b"no").unwrap();
        let folder = Folder(dir.path().to_path_buf());
        assert_eq!(folder.load(id).as_deref(), Some(&b"bytes"[..]));
        assert!(folder.load("secret.txt").is_none());
        assert!(folder.load("../secret.txt").is_none());
    }
}
