//! A note as Markdown, and the file names its exports take.
//!
//! The note body already round-trips through Markdown (ADR-0037), so the
//! Markdown export is the stored text with the title on top. The command
//! that writes it, with the PDF and the Word file, is
//! `crate::note_document::export`.

use crate::domain::types::NoteDto;

/// The Markdown a note exports as: the title as a heading, then the edited
/// body when there is one, the generated one otherwise.
pub fn note_markdown(note: &NoteDto) -> String {
    let title = note.title.trim();
    let body = note
        .edited_content
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .or(note.generated_content.as_deref())
        .unwrap_or("")
        .trim();
    let mut out = String::new();
    if !title.is_empty() {
        out.push_str("# ");
        out.push_str(title);
        out.push_str("\n\n");
    }
    out.push_str(body);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// A file name the title can become on every desktop file system.
pub fn suggested_file_name(title: &str) -> String {
    format!("{}.md", safe_file_stem(title, "Note"))
}

/// The title as a file name stem, without the characters a file system
/// refuses; `fallback` when nothing is left.
pub fn safe_file_stem(title: &str, fallback: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned.chars().take(80).collect::<String>()
    }
}

#[cfg(test)]
mod tests {
    use super::{note_markdown, suggested_file_name};
    use crate::domain::types::NoteDto;

    fn note(title: &str, edited: Option<&str>, generated: Option<&str>) -> NoteDto {
        serde_json::from_value(serde_json::json!({
            "id": "n1",
            "title": title,
            "preview": "",
            "processingStatus": "ready",
            "folderIds": [],
            "createdAt": "2026-09-04T00:00:00Z",
            "updatedAt": "2026-09-04T00:00:00Z",
            "editedContent": edited,
            "generatedContent": generated,
        }))
        .expect("a note from its wire shape")
    }

    #[test]
    fn the_edited_body_wins_and_the_title_becomes_a_heading() {
        let md = note_markdown(&note(" Budget ", Some("- holds"), Some("old")));
        assert_eq!(md, "# Budget\n\n- holds\n");
        let md = note_markdown(&note("", Some("   "), Some("generated")));
        assert_eq!(md, "generated\n");
    }

    #[test]
    fn the_file_name_is_safe_on_every_desktop() {
        assert_eq!(
            suggested_file_name("Q3: budget / review?"),
            "Q3 budget review.md"
        );
        assert_eq!(suggested_file_name("   "), "Note.md");
    }
}
