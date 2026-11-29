//! What an asset of a code run becomes on disk (lot C8.9, ADR-0148): the
//! files one generated picture is turned into, at the sizes the place it
//! goes to wants, made by the app (never by the model, never by the agent).
//!
//! Two kinds, a closed list:
//!
//! - **An iOS app icon set**: a folder named `*.appiconset` (inside an
//!   asset catalog) holding `Contents.json` and every size an iPhone and an
//!   iPad app asks for, from 20 to 1024 pixels, opaque (the store refuses an
//!   icon with an alpha channel), square, cut from the centre of the
//!   picture. The iPad's 76-point icon at 1x is not in the set: it was
//!   for the non-retina iPads of iOS 9 and earlier, and Xcode's `actool`
//!   notes it as inapplicable from iOS 10 (the app's target is 15).
//! - **One image**: a `.png` file of the width and height asked for, the
//!   picture scaled to cover it and cut from its centre.

use std::io::Cursor;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

/// The most pixels a side of a single image may ask for.
pub const MAX_SIDE: u32 = 2048;
/// The fewest.
pub const MIN_SIDE: u32 = 16;
/// The side the picture is asked for at the operator.
pub const ASKED_SIDE: u32 = 1024;

/// What the run asked the Studio for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asset {
    IosAppIcon,
    Image { width: u32, height: u32 },
}

impl Asset {
    /// The name the window and the agent read.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::IosAppIcon => "ios_app_icon",
            Self::Image { .. } => "image",
        }
    }
}

/// Every image of an iOS app icon set: (idiom, size in points, scale,
/// pixels), as Xcode's asset catalog lists them for an iPhone and iPad app.
pub const IOS_ICONS: &[(&str, &str, &str, u32)] = &[
    ("iphone", "20x20", "2x", 40),
    ("iphone", "20x20", "3x", 60),
    ("iphone", "29x29", "2x", 58),
    ("iphone", "29x29", "3x", 87),
    ("iphone", "40x40", "2x", 80),
    ("iphone", "40x40", "3x", 120),
    ("iphone", "60x60", "2x", 120),
    ("iphone", "60x60", "3x", 180),
    ("ipad", "20x20", "1x", 20),
    ("ipad", "20x20", "2x", 40),
    ("ipad", "29x29", "1x", 29),
    ("ipad", "29x29", "2x", 58),
    ("ipad", "40x40", "1x", 40),
    ("ipad", "40x40", "2x", 80),
    ("ipad", "76x76", "2x", 152),
    ("ipad", "83.5x83.5", "2x", 167),
    ("ios-marketing", "1024x1024", "1x", 1024),
];

/// The file of an icon of `pixels`, shared by every entry of that size.
#[must_use]
pub fn icon_file(pixels: u32) -> String {
    format!("AppIcon-{pixels}.png")
}

/// The distinct sizes of the set, smallest first.
fn icon_sizes() -> Vec<u32> {
    let mut sizes: Vec<u32> = IOS_ICONS.iter().map(|(_, _, _, px)| *px).collect();
    sizes.sort_unstable();
    sizes.dedup();
    sizes
}

/// What a request becomes: its kind, the place it goes (relative to the
/// folder, `/`-separated) and the files it writes there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub asset: Asset,
    pub dest: String,
    pub files: Vec<String>,
}

/// The plan of `asset` at `dest` (already a plain relative path). The kind
/// decides what the place must look like.
pub fn plan(
    asset: &str,
    dest: &str,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<Plan, String> {
    let last = dest.rsplit('/').next().unwrap_or(dest).to_lowercase();
    match asset {
        "ios_app_icon" => {
            if !last.ends_with(".appiconset") || last == ".appiconset" {
                return Err("An iOS icon set goes in a folder named like AppIcon.appiconset, inside the app's asset catalog (for example ios/App/Assets.xcassets/AppIcon.appiconset).".into());
            }
            let mut files: Vec<String> = icon_sizes()
                .into_iter()
                .map(|px| format!("{dest}/{}", icon_file(px)))
                .collect();
            files.push(format!("{dest}/Contents.json"));
            Ok(Plan {
                asset: Asset::IosAppIcon,
                dest: dest.to_string(),
                files,
            })
        }
        "image" => {
            if !last.ends_with(".png") || last == ".png" {
                return Err(
                    "An image is written as a .png file: give a path ending in .png.".into(),
                );
            }
            let (Some(width), Some(height)) = (width, height) else {
                return Err("An image needs its width and height in pixels.".into());
            };
            if !(MIN_SIDE..=MAX_SIDE).contains(&width) || !(MIN_SIDE..=MAX_SIDE).contains(&height) {
                return Err(format!(
                    "An image's width and height are between {MIN_SIDE} and {MAX_SIDE} pixels."
                ));
            }
            Ok(Plan {
                asset: Asset::Image { width, height },
                dest: dest.to_string(),
                files: vec![dest.to_string()],
            })
        }
        _ => Err("asset is ios_app_icon or image.".into()),
    }
}

/// An opaque copy of `picture`: every pixel laid on white.
fn opaque(picture: &DynamicImage) -> RgbImage {
    let rgba = picture.to_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (x, y, pixel) in rgba.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        let alpha = u32::from(a);
        let over = |c: u8| ((u32::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        out.put_pixel(x, y, Rgb([over(r), over(g), over(b)]));
    }
    out
}

fn png(picture: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|error| format!("the picture could not be written as PNG ({error})"))?;
    Ok(bytes.into_inner())
}

/// The files of `plan`, made from the generated `bytes`: (relative name,
/// content), in the order of `plan.files`.
pub fn render(plan: &Plan, bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let picture = image::load_from_memory(bytes)
        .map_err(|error| format!("the Studio's answer is not a picture ({error})"))?;
    if picture.width() < MIN_SIDE || picture.height() < MIN_SIDE {
        return Err("the Studio's picture is too small to use".into());
    }
    match &plan.asset {
        Asset::IosAppIcon => {
            let square = DynamicImage::ImageRgb8(opaque(&picture));
            let mut out = Vec::new();
            for px in icon_sizes() {
                let sized = square.resize_to_fill(px, px, FilterType::Lanczos3);
                // Opaque at every size: the store refuses an alpha channel.
                let sized = DynamicImage::ImageRgb8(sized.to_rgb8());
                out.push((format!("{}/{}", plan.dest, icon_file(px)), png(&sized)?));
            }
            out.push((format!("{}/Contents.json", plan.dest), contents_json()));
            Ok(out)
        }
        Asset::Image { width, height } => {
            let sized = picture.resize_to_fill(*width, *height, FilterType::Lanczos3);
            Ok(vec![(plan.dest.clone(), png(&sized)?)])
        }
    }
}

/// The set's `Contents.json`, as Xcode writes it.
#[must_use]
pub fn contents_json() -> Vec<u8> {
    let images: Vec<serde_json::Value> = IOS_ICONS
        .iter()
        .map(|(idiom, size, scale, px)| {
            serde_json::json!({
                "filename": icon_file(*px),
                "idiom": idiom,
                "scale": scale,
                "size": size,
            })
        })
        .collect();
    let document = serde_json::json!({
        "images": images,
        "info": {"author": "xcode", "version": 1},
    });
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_default();
    text.push('\n');
    text.into_bytes()
}
