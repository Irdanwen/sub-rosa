use super::*;
use crate::deliverables::tests_support::{assert_valid_package, part, part_names};
use crate::note_document::assets::NoAssets;
use crate::note_document::read::read;
use crate::note_document::{sample, Labels, Paper};

fn options(paper: Paper) -> Options {
    Options {
        title: "Quarterly review".into(),
        paper,
        labels: Labels {
            contents: "Sommaire".into(),
            tip: "Astuce".into(),
            ..Labels::default()
        },
    }
}

fn long_note(paper: Paper) -> Vec<u8> {
    write(
        &read(&sample::long_note()),
        &options(paper),
        &sample::assets(),
    )
    .unwrap()
}

#[test]
fn a_note_with_every_block_is_a_valid_word_package() {
    let bytes = long_note(Paper::A4);
    assert_valid_package(&bytes);
    let names = part_names(&bytes);
    for name in [
        "word/styles.xml",
        "word/numbering.xml",
        "word/settings.xml",
        "word/header1.xml",
        "word/footer1.xml",
    ] {
        assert!(names.contains(&name.to_string()), "{name}");
    }
    // Three pictures, each stored once however often it is cited; the WebP
    // became a PNG.
    let media: Vec<&String> = names
        .iter()
        .filter(|name| name.starts_with("word/media/"))
        .collect();
    assert_eq!(media.len(), 3, "{media:?}");
    assert!(media
        .iter()
        .all(|name| name.ends_with(".jpeg") || name.ends_with(".png")));
}

#[test]
fn the_structure_is_word_s_own() {
    let bytes = long_note(Paper::A4);
    let document = part(&bytes, "word/document.xml");
    // Named styles.
    assert_eq!(document.matches("<w:pStyle w:val=\"Title\"/>").count(), 1);
    assert_eq!(
        document.matches("<w:pStyle w:val=\"Heading1\"/>").count(),
        12
    );
    assert!(document.contains("<w:pStyle w:val=\"Heading2\"/>"));
    assert!(document.contains("<w:pStyle w:val=\"Heading3\"/>"));
    assert!(document.contains("<w:pStyle w:val=\"Quote\"/>"));
    assert!(document.contains("<w:pStyle w:val=\"Code\"/>"));
    assert!(document.contains("<w:pStyle w:val=\"Caption\"/>"));
    // Real lists: bullets and numbers through the numbering part, nested by
    // level, each numbered list its own instance.
    assert!(document.contains("<w:ilvl w:val=\"1\"/><w:numId w:val=\"1\"/>"));
    assert!(document.contains("<w:ilvl w:val=\"2\"/><w:numId w:val=\"1\"/>"));
    let numbering = part(&bytes, "word/numbering.xml");
    assert!(numbering.contains("<w:lvlOverride w:ilvl=\"1\"><w:startOverride w:val=\"1\"/>"));
    assert_eq!(numbering.matches("<w:num w:numId=").count(), 1 + 24);
    // Tasks are boxes.
    assert!(document.contains("\u{2611} "));
    assert!(document.contains("\u{2610} "));
    // Tables with a header row that repeats, aligned cells.
    assert!(document.contains("<w:tblHeader/>"));
    assert!(document.contains("<w:jc w:val=\"right\"/>"));
    // Pictures, sized from the column, with their alt text.
    assert!(document.contains("descr=\"The team at the offsite, by the lake\""));
    assert!(document.contains("<a:blip r:embed=\"rImg1\"/>"));
    // A picture not on the device says so.
    assert!(document.contains("Missing chart (This image is not on this device yet)"));
    // Callouts tinted with their label, in the reader's language.
    assert!(document.contains(">Astuce</w:t>"));
    assert!(document.contains("w:fill=\"EBF2EE\""));
    // A real page break and a contents field over bookmarked headings.
    assert!(document.contains("<w:br w:type=\"page\"/>"));
    assert!(document.contains("TOC \\o \"1-3\" \\h \\z \\u"));
    assert!(document.contains(">Sommaire</w:t>"));
    assert!(document.contains("<w:hyperlink w:anchor=\"_Toc1\""));
    assert!(document.contains("<w:bookmarkStart w:id=\"1\" w:name=\"_Toc1\"/>"));
    assert!(!document.contains("<!--TOC-->"));
    // Links a reader can click, mail included.
    let rels = part(&bytes, "word/_rels/document.xml.rels");
    assert!(rels.contains("Target=\"https://example.com/dashboard?q=1\""));
    assert!(rels.contains("Target=\"mailto:team@example.com\""));
    // The running header, the page numbers, no compatibility banner.
    assert!(part(&bytes, "word/header1.xml").contains(">Quarterly review</w:t>"));
    let footer = part(&bytes, "word/footer1.xml");
    assert!(footer.contains(" PAGE ") && footer.contains(" NUMPAGES "));
    assert!(part(&bytes, "word/settings.xml").contains("w:val=\"15\""));
}

#[test]
fn the_paper_is_the_one_asked_for() {
    let a4 = part(&long_note(Paper::A4), "word/document.xml");
    assert!(a4.contains("<w:pgSz w:w=\"11906\" w:h=\"16838\"/>"));
    let letter = part(&long_note(Paper::Letter), "word/document.xml");
    assert!(letter.contains("<w:pgSz w:w=\"12240\" w:h=\"15840\"/>"));
}

#[test]
fn containers_nest_and_every_cell_ends_on_a_paragraph() {
    let markdown = ":::columns\n:::column\n> [!NOTE]\n> | a | b |\n> | - | - |\n> | 1 | 2 |\n:::\n:::column\n<details>\n<summary>More</summary>\n\n| x |\n| - |\n| y |\n\n</details>\n:::\n:::\n";
    let bytes = write(&read(markdown), &options(Paper::A4), &NoAssets).unwrap();
    assert_valid_package(&bytes);
    let document = part(&bytes, "word/document.xml");
    assert!(
        !document.contains("</w:tbl></w:tc>"),
        "a cell ends on a table"
    );
    assert_eq!(document.matches("<w:tbl>").count(), 5);
}

#[test]
fn nothing_the_note_holds_breaks_the_file() {
    let markdown = "# <tag> & \u{1}\n\n[x](javascript:alert(1)) and `a & b` and ==\u{8}==\n\n![\"quoted\" <alt>](note-asset:3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png)\n";
    let bytes = write(&read(markdown), &Options::default(), &NoAssets).unwrap();
    assert_valid_package(&bytes);
    let document = part(&bytes, "word/document.xml");
    assert!(!document.contains("javascript:"));
    assert!(document.contains("&lt;tag&gt; &amp;"));
}

#[test]
fn a_picture_still_being_made_says_so_in_the_word_file() {
    let note = "![A lighthouse at dusk](note-job:4c1d2e3f-5a6b-4c7d-8e9f-0a1b2c3d4e5f)";
    let bytes = write(&read(note), &Options::default(), &NoAssets).unwrap();
    assert_valid_package(&bytes);
    let document = part(&bytes, "word/document.xml");
    assert!(document.contains("A lighthouse at dusk (This image is still being made)"));
    assert!(!document.contains("<a:blip"));
}
