use super::fonts::Fonts;
use super::*;
use crate::note_document::assets::NoAssets;
use crate::note_document::read::read;
use crate::note_document::{sample, Labels, Paper};

fn options(paper: Paper) -> Options {
    Options {
        title: "Quarterly review".into(),
        paper,
        labels: Labels {
            contents: "Sommaire".into(),
            ..Labels::default()
        },
    }
}

fn long_note(paper: Paper) -> Written {
    write(
        &read(&sample::long_note()),
        &options(paper),
        &sample::assets(),
    )
}

fn load(bytes: &[u8]) -> pdf_extract::Document {
    pdf_extract::Document::load_mem(bytes).expect("a reader opens the file")
}

fn media_box(document: &pdf_extract::Document) -> Vec<f32> {
    let (_, page) = document.get_pages().into_iter().next().expect("a page");
    let page = document.get_dictionary(page).unwrap();
    page.get(b"MediaBox")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_float().unwrap_or(0.0))
        .collect()
}

#[test]
fn a_long_note_is_thirty_pages_a_reader_opens() {
    let written = long_note(Paper::A4);
    assert!(written.pages >= 30, "{} pages", written.pages);
    assert_eq!(written.missing, 0);
    let document = load(&written.bytes);
    assert_eq!(document.get_pages().len(), written.pages);
    let pages = pdf_extract::extract_text_from_mem_by_pages(&written.bytes).unwrap();
    assert_eq!(pages.len(), written.pages);
    let first = &pages[0];
    assert!(first.contains("Quarterly review"), "{first}");
    assert!(first.contains("Sommaire"), "{first}");
    // The folio is "page / pages" on every page, the running header from
    // the second.
    let count = written.pages;
    for (index, text) in pages.iter().enumerate() {
        assert!(
            text.contains(&format!("{} / {count}", index + 1)),
            "page {}",
            index + 1
        );
    }
    assert!(pages[1].contains("Quarterly review"));
    // Accents and the euro come through.
    assert!(pages.iter().any(|text| text.contains("Café, crème brûlée")));
    assert!(pages.iter().any(|text| text.contains("€")));
}

#[test]
fn the_contents_list_gives_the_page_each_heading_landed_on() {
    let written = long_note(Paper::A4);
    let pages = pdf_extract::extract_text_from_mem_by_pages(&written.bytes).unwrap();
    let chapters: Vec<&(String, usize)> = written
        .headings
        .iter()
        .filter(|(text, _)| text.starts_with("Chapter "))
        .collect();
    assert_eq!(chapters.len(), 12);
    for (text, page) in chapters {
        assert!(
            pages[*page].contains(text.as_str()),
            "{text} is not on page {}",
            page + 1
        );
    }
    // Every chapter opens a page (each ends on a page break), in order.
    let starts: Vec<usize> = written
        .headings
        .iter()
        .filter(|(text, _)| text.starts_with("Chapter "))
        .map(|(_, page)| *page)
        .collect();
    assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn the_paper_is_the_one_asked_for() {
    let a4 = media_box(&load(&long_note(Paper::A4).bytes));
    assert!(
        (a4[2] - 595.28).abs() < 0.1 && (a4[3] - 841.89).abs() < 0.1,
        "{a4:?}"
    );
    let letter = long_note(Paper::Letter);
    let size = media_box(&load(&letter.bytes));
    assert_eq!(size, vec![0.0, 0.0, 612.0, 792.0]);
}

#[test]
fn pictures_links_and_the_outline_are_in_the_file() {
    let written = long_note(Paper::A4);
    let document = load(&written.bytes);
    let mut images = 0;
    let mut masks = 0;
    let mut jpegs = 0;
    let mut uris = Vec::new();
    let mut internal = 0;
    for object in document.objects.values() {
        let dictionary = match object {
            pdf_extract::Object::Stream(stream) => &stream.dict,
            pdf_extract::Object::Dictionary(dictionary) => dictionary,
            _ => continue,
        };
        if dictionary.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(&b"Image"[..]) {
            images += 1;
            if dictionary.get(b"SMask").is_ok() {
                masks += 1;
            }
            if dictionary.get(b"Filter").and_then(|v| v.as_name()).ok() == Some(&b"DCTDecode"[..]) {
                jpegs += 1;
            }
        }
        if dictionary.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(&b"Link"[..]) {
            if let Ok(action) = dictionary.get(b"A").and_then(|v| v.as_dict()) {
                if let Ok(uri) = action.get(b"URI").and_then(|v| v.as_str()) {
                    uris.push(String::from_utf8_lossy(uri).into_owned());
                }
            }
            if dictionary.get(b"Dest").is_ok() {
                internal += 1;
            }
        }
    }
    // The photo, the diagram (and its mask), the sticker; once each.
    assert_eq!(images, 4);
    assert_eq!(masks, 1);
    assert!(jpegs >= 2);
    assert!(
        uris.contains(&"https://example.com/dashboard?q=1".to_string()),
        "{uris:?}"
    );
    assert!(uris.contains(&"mailto:team@example.com".to_string()));
    assert!(uris.contains(&"https://example.com/reports/q4-12".to_string()));
    // One per contents entry at least.
    assert!(internal >= written.headings.len(), "{internal}");
    let catalog = document.catalog().unwrap();
    let outlines = document
        .get_dictionary(catalog.get(b"Outlines").unwrap().as_reference().unwrap())
        .unwrap();
    assert_eq!(
        outlines.get(b"Count").unwrap().as_i64().unwrap() as usize,
        written.headings.len()
    );
}

#[test]
fn every_note_of_the_conformance_corpus_makes_a_file_a_reader_opens() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/note-markdown-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let markdown = case["markdown"].as_str().unwrap();
        let blocks = read(markdown);
        let written = write(&blocks, &Options::default(), &NoAssets);
        assert!(
            pdf_extract::Document::load_mem(&written.bytes).is_ok(),
            "{markdown:?}"
        );
        let word =
            crate::note_document::word::write(&blocks, &Options::default(), &NoAssets).unwrap();
        crate::deliverables::tests_support::assert_valid_package(&word);
    }
}

#[test]
fn an_empty_note_is_one_page() {
    let written = write(&read(""), &Options::default(), &NoAssets);
    assert_eq!(written.pages, 1);
    assert_eq!(load(&written.bytes).get_pages().len(), 1);
}

#[test]
fn without_fallback_fonts_every_character_outside_the_base_fonts_is_a_box() {
    let blocks = read(&sample::multilingual());
    let written = write_with(&blocks, &options(Paper::A4), &NoAssets, Fonts::none());
    assert!(written.missing > 100, "{}", written.missing);
    let document = load(&written.bytes);
    assert_eq!(document.get_pages().len(), written.pages);
}

/// The system's own fonts print every script of the sample, its emoji as
/// pictures, and the text can still be found in the file.
#[cfg(target_os = "macos")]
#[test]
fn the_system_fonts_print_every_script_and_emoji() {
    let blocks = read(&sample::multilingual());
    let written = write(&blocks, &options(Paper::A4), &NoAssets);
    assert_eq!(written.missing, 0);
    let document = load(&written.bytes);
    let mut type0 = 0;
    let mut emoji = 0;
    for object in document.objects.values() {
        let dictionary = match object {
            pdf_extract::Object::Stream(stream) => &stream.dict,
            pdf_extract::Object::Dictionary(dictionary) => dictionary,
            _ => continue,
        };
        let subtype = dictionary.get(b"Subtype").and_then(|v| v.as_name()).ok();
        if subtype == Some(&b"Type0"[..]) {
            type0 += 1;
        }
        if subtype == Some(&b"Image"[..]) && dictionary.get(b"SMask").is_ok() {
            emoji += 1;
        }
    }
    assert!(type0 >= 4, "{type0} embedded faces");
    assert!(emoji >= 8, "{emoji} emoji pictures");
    let text = pdf_extract::extract_text_from_mem(&written.bytes).unwrap();
    for word in [
        "Καλημέρα",
        "Привет",
        "你好",
        "안녕하세요",
        "こんにちは",
        "∀x",
    ] {
        assert!(text.contains(word), "{word} is not in the text: {text}");
    }
}

/// Writes the long note as PDF and Word, A4 and Letter, into
/// `SUBROSA_EXPORT_SAMPLE_DIR`, for a person (or a word processor) to open.
#[test]
#[ignore = "writes files for the export proof"]
fn export_sample() {
    let Ok(dir) = std::env::var("SUBROSA_EXPORT_SAMPLE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let blocks = read(&sample::long_note());
    for (paper, name) in [(Paper::A4, "a4"), (Paper::Letter, "letter")] {
        let written = write(&blocks, &options(paper), &sample::assets());
        std::fs::write(dir.join(format!("note-{name}.pdf")), &written.bytes).unwrap();
        let word =
            crate::note_document::word::write(&blocks, &options(paper), &sample::assets()).unwrap();
        std::fs::write(dir.join(format!("note-{name}.docx")), word).unwrap();
    }
    let multilingual = read(&sample::multilingual());
    let written = write(&multilingual, &options(Paper::A4), &NoAssets);
    std::fs::write(dir.join("multilingual-a4.pdf"), &written.bytes).unwrap();
    let word =
        crate::note_document::word::write(&multilingual, &options(Paper::A4), &NoAssets).unwrap();
    std::fs::write(dir.join("multilingual-a4.docx"), word).unwrap();
    // The pictures of a note as the editor inserts them (a photo, a
    // diagram), one made from a passage (WebP, its prompt as caption) and
    // one still being made.
    let pictures = read(&format!(
        "# Pictures\n\nInserted in the editor:\n\n![The team at the offsite](note-asset:{}){{width=70%}}\n\n\
![Funnel](note-asset:{})\n\nMade from a passage:\n\n![A sticker of a lighthouse](note-asset:{}){{width=40%}}\n\n\
Still being made:\n\n![A lighthouse at dusk, wide shot](note-job:4c1d2e3f-5a6b-4c7d-8e9f-0a1b2c3d4e5f){{width=60%}}\n\nAfter the pictures.",
        sample::PHOTO,
        sample::DIAGRAM,
        sample::STICKER
    ));
    let written = write(&pictures, &options(Paper::A4), &sample::assets());
    std::fs::write(dir.join("pictures-a4.pdf"), &written.bytes).unwrap();
    let word = crate::note_document::word::write(&pictures, &options(Paper::A4), &sample::assets())
        .unwrap();
    std::fs::write(dir.join("pictures-a4.docx"), word).unwrap();
    // Size and time, base fonts only (the first pass) against the system's
    // fallback fonts.
    let mut report = String::new();
    let assets = sample::assets();
    for (name, blocks) in [("long", &blocks), ("multilingual", &multilingual)] {
        for (fonts, label) in [(false, "base fonts only"), (true, "system fallback")] {
            let runs = 5;
            let start = std::time::Instant::now();
            let mut size = 0;
            let mut missing = 0;
            let mut pages = 0;
            for _ in 0..runs {
                let fallback = if fonts {
                    Fonts::system()
                } else {
                    Fonts::none()
                };
                let written = write_with(blocks, &options(Paper::A4), &assets, fallback);
                size = written.bytes.len();
                missing = written.missing;
                pages = written.pages;
            }
            let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
            report.push_str(&format!(
                "{name} ({pages} pages): {label}: {size} bytes, {missing} missing, {each:.0} ms\n"
            ));
        }
    }
    std::fs::write(dir.join("measures.txt"), report).unwrap();
}

#[test]
fn a_picture_still_being_made_prints_its_prompt_and_says_so() {
    let note = "Before\n\n![A lighthouse at dusk](note-job:4c1d2e3f-5a6b-4c7d-8e9f-0a1b2c3d4e5f){width=60%}\n\nAfter";
    let written = write(&read(note), &Options::default(), &NoAssets);
    let text = pdf_extract::extract_text_from_mem(&written.bytes).unwrap();
    assert!(text.contains("A lighthouse at dusk (This image is still being made)"));
    assert!(!text.contains("not on this device"));
    assert_eq!(written.missing, 0);
}
