//! The printed page in points, read from the page view's own file
//! (`src/lib/note-page/geometry.json`, ADR-0178): the page view and the PDF
//! writer print one page because they read one set of numbers. Only what
//! the writer uses is named here; serde leaves the rest (the page view's
//! desk gap, its derived marker sizes) alone.

use std::sync::LazyLock;

use serde::Deserialize;

type Rgb = [f32; 3];

#[derive(Debug, Deserialize)]
pub struct Geometry {
    pub papers: Papers,
    pub margin: Margin,
    pub header: Header,
    pub footer: Footer,
    pub title: Title,
    pub body: Body,
    pub headings: Headings,
    pub code: Code,
    pub list: List,
    pub quote: Quote,
    pub callout: Callout,
    pub details: Details,
    pub table: Table,
    pub image: Image,
    pub columns: Columns,
    pub rule: Rule,
    pub toc: Toc,
    #[serde(rename = "linkCard")]
    pub link_card: LinkCard,
    pub colours: Colours,
}

#[derive(Debug, Deserialize)]
pub struct Papers {
    pub a4: [f32; 2],
    pub letter: [f32; 2],
}

#[derive(Debug, Deserialize)]
pub struct Margin {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub size: f32,
    pub baseline_above_text: f32,
    pub rule_above_text: f32,
    pub rule_width: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Footer {
    pub size: f32,
    pub baseline_from_bottom: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Title {
    pub size: f32,
    pub rule: f32,
    pub rule_at: f32,
    pub rule_width: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Body {
    pub size: f32,
    pub leading: f32,
    pub paragraph_gap: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Headings {
    pub sizes: [f32; 3],
    pub gaps_before: [f32; 3],
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Code {
    pub size: f32,
    pub line_height: f32,
    pub inset: f32,
    pub pad: f32,
    pub gap_after: f32,
    pub kept_whole_up_to: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct List {
    pub indent: f32,
    pub bullet: f32,
    pub check: f32,
    pub item_gap: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub inset: f32,
    pub bar: f32,
    pub pad: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Callout {
    pub inset_left: f32,
    pub inset_right: f32,
    pub pad: f32,
    pub bar: f32,
    pub label_size: f32,
    pub label_gap: f32,
    pub gap_after: f32,
    pub wash: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub inset: f32,
    pub bar: f32,
    pub gap_after_summary: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub size: f32,
    pub cell_pad: f32,
    pub cell_min: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub page_share: f32,
    pub points_per_pixel: f32,
    pub pad: f32,
    pub missing_height: f32,
    pub caption_size: f32,
    pub caption_pad: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Columns {
    pub gutter: f32,
    pub stacked_above: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
pub struct Rule {
    pub height: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Toc {
    pub title_size: f32,
    pub title_gap: f32,
    pub indent: f32,
    pub entry_gap: [f32; 2],
    pub number_room: f32,
    pub leader_gap: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkCard {
    pub pad_y: f32,
    pub pad_x: f32,
    pub title_size: f32,
    pub gap_after: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Colours {
    pub text: Rgb,
    pub muted: Rgb,
    pub link: Rgb,
    pub rule: Rgb,
    pub code_ground: Rgb,
    pub highlight: Rgb,
    pub headings: [Rgb; 3],
    pub callouts: Callouts,
}

#[derive(Debug, Deserialize)]
pub struct Callouts {
    pub note: Rgb,
    pub tip: Rgb,
    pub important: Rgb,
    pub warning: Rgb,
    pub caution: Rgb,
}

/// The page, parsed once. The file is compiled in and its shape is held by
/// the page view's tests and by `the_page_is_the_page_views_file` below, so
/// a parse failure is a build that never passed its tests.
#[allow(clippy::expect_used)]
pub static PAGE: LazyLock<Geometry> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/lib/note-page/geometry.json"))
        .expect("geometry.json is the page view's own file, parsed by its tests")
});

#[cfg(test)]
mod tests {
    use super::PAGE;

    #[test]
    fn the_page_is_the_page_views_file() {
        assert_eq!(PAGE.papers.a4, [595.28, 841.89]);
        assert_eq!(PAGE.papers.letter, [612.0, 792.0]);
        assert_eq!(
            (PAGE.margin.x, PAGE.margin.top, PAGE.margin.bottom),
            (62.0, 72.0, 68.0)
        );
        assert_eq!((PAGE.body.size, PAGE.body.leading), (10.5, 1.45));
        assert_eq!(PAGE.headings.sizes, [17.0, 13.5, 11.5]);
        // The folio sits half the bottom margin up, as the page view draws it.
        assert_eq!(PAGE.footer.baseline_from_bottom, PAGE.margin.bottom / 2.0);
    }
}
