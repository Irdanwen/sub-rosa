//! A note (a meeting note, a deep research report, anything) as a file:
//! Markdown, PDF or Word.
//!
//! The note is read from the database, not from the webview, so what is
//! exported is what is saved. Its pictures are read from the note-assets
//! folder by id (ADR-0171). Delivery is the conversation export's: the
//! native save dialog on the desktop, opened in Rust so no path crosses IPC
//! (spec `no-write-paths-over-ipc`), and the share sheet on the phone. One
//! command for both shells.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::assets::{AssetSource, Folder, NoAssets};
use super::{read::read, Labels, Options, Paper};
use crate::domain::types::{AppError, NoteDto};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DocumentFormat {
    Markdown,
    Pdf,
    Docx,
}

impl DocumentFormat {
    fn extension(self) -> &'static str {
        match self {
            DocumentFormat::Markdown => "md",
            DocumentFormat::Pdf => "pdf",
            DocumentFormat::Docx => "docx",
        }
    }

    fn filter(self) -> &'static str {
        match self {
            DocumentFormat::Markdown => "Markdown",
            DocumentFormat::Pdf => "PDF",
            DocumentFormat::Docx => "Word",
        }
    }
}

/// The file's bytes, and how many characters the PDF's fonts could not hold
/// (always 0 for the other formats, which keep every character).
pub struct Rendered {
    pub bytes: Vec<u8>,
    pub missing: usize,
}

/// The note's body: the edited one when there is one, the generated one
/// otherwise.
pub fn note_body(note: &NoteDto) -> &str {
    note.edited_content
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .or(note.generated_content.as_deref())
        .unwrap_or("")
}

pub fn render(
    note: &NoteDto,
    format: DocumentFormat,
    options: &Options,
    assets: &dyn AssetSource,
) -> Result<Rendered, AppError> {
    match format {
        DocumentFormat::Markdown => {
            let mut text = crate::note_export::note_markdown(note)
                .trim_end()
                .to_string();
            text.push('\n');
            Ok(Rendered {
                bytes: text.into_bytes(),
                missing: 0,
            })
        }
        DocumentFormat::Pdf => {
            let written = super::pdf::write(&read(note_body(note)), options, assets);
            Ok(Rendered {
                bytes: written.bytes,
                missing: written.missing,
            })
        }
        DocumentFormat::Docx => Ok(Rendered {
            bytes: super::word::write(&read(note_body(note)), options, assets)?,
            missing: 0,
        }),
    }
}

pub fn file_name(title: &str, format: DocumentFormat) -> String {
    format!(
        "{}.{}",
        crate::note_export::safe_file_stem(title, "Note"),
        format.extension()
    )
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDocumentRequest {
    pub note_id: String,
    pub format: DocumentFormat,
    /// A4 when the caller does not say.
    #[serde(default)]
    pub paper: Paper,
    /// The words the file prints, in the reader's language; English when
    /// the caller sends none.
    #[serde(default)]
    pub labels: Labels,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExportDocumentResult {
    /// Where the desktop saved it; nothing when the dialog was dismissed,
    /// and nothing on the phone, where the share sheet takes it.
    pub path: Option<String>,
    pub bytes: u64,
    pub shared: bool,
    /// Characters no font on this device holds, printed as empty boxes.
    pub missing_characters: usize,
}

#[tauri::command]
pub async fn note_export_document(
    app: AppHandle,
    request: ExportDocumentRequest,
) -> Result<ExportDocumentResult, AppError> {
    let repos = crate::commands::repositories(&app).await?;
    let note = repos.get_note(request.note_id.trim()).await?;
    let options = Options {
        title: note.title.trim().to_string(),
        paper: request.paper,
        labels: request.labels,
    };
    let folder = crate::note_assets::dir(&app).ok().map(Folder);
    let format = request.format;
    // Decoding pictures and laying out pages is CPU work: off the runtime.
    let rendered = tauri::async_runtime::spawn_blocking(move || {
        let assets: &dyn AssetSource = match &folder {
            Some(folder) => folder,
            None => &NoAssets,
        };
        render(&note, format, &options, assets).map(|rendered| (rendered, note.title))
    })
    .await
    .map_err(|error| AppError::new("note_export_failed", error.to_string()))??;
    let (rendered, title) = rendered;
    let delivered = crate::conversation_export::deliver(
        &app,
        &file_name(&title, format),
        (format.filter(), format.extension()),
        rendered.bytes,
    )
    .await?;
    Ok(ExportDocumentResult {
        path: delivered.path,
        bytes: delivered.bytes,
        shared: delivered.shared,
        missing_characters: if delivered.bytes > 0 {
            rendered.missing
        } else {
            0
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, body: &str) -> NoteDto {
        serde_json::from_value(serde_json::json!({
            "id": "n1",
            "title": title,
            "preview": "",
            "processingStatus": "ready",
            "folderIds": [],
            "createdAt": "2026-12-04T00:00:00Z",
            "updatedAt": "2026-12-04T00:00:00Z",
            "editedContent": body,
        }))
        .expect("a note from its wire shape")
    }

    #[test]
    fn each_format_writes_what_it_says() {
        let report = note(
            "Report",
            "## Executive summary\n\nIt holds [1].\n\n## Sources\n\n1. [A](https://a.example)\n",
        );
        let options = Options {
            title: "Report".into(),
            ..Default::default()
        };
        let md = render(&report, DocumentFormat::Markdown, &options, &NoAssets).unwrap();
        assert!(String::from_utf8(md.bytes)
            .unwrap()
            .starts_with("# Report\n\n## Executive"));
        let pdf = render(&report, DocumentFormat::Pdf, &options, &NoAssets).unwrap();
        assert!(pdf.bytes.starts_with(b"%PDF-"));
        assert_eq!(pdf.missing, 0);
        let docx = render(&report, DocumentFormat::Docx, &options, &NoAssets).unwrap();
        assert!(docx.bytes.starts_with(b"PK"));
        assert_eq!(
            file_name("Heat: pumps?", DocumentFormat::Docx),
            "Heat pumps.docx"
        );
        assert_eq!(file_name(" ", DocumentFormat::Pdf), "Note.pdf");
    }

    #[test]
    fn the_request_reads_as_the_webview_sends_it() {
        let request: ExportDocumentRequest = serde_json::from_value(serde_json::json!({
            "noteId": "n",
            "format": "docx",
            "paper": "letter",
            "labels": { "contents": "Sommaire", "tip": "Astuce" },
        }))
        .unwrap();
        assert_eq!(request.format, DocumentFormat::Docx);
        assert_eq!(request.paper, Paper::Letter);
        assert_eq!(request.labels.contents, "Sommaire");
        assert_eq!(request.labels.caution, "Caution");
        // An older caller sends neither paper nor labels.
        let request: ExportDocumentRequest =
            serde_json::from_value(serde_json::json!({ "noteId": "n", "format": "pdf" })).unwrap();
        assert_eq!(request.paper, Paper::A4);
        assert_eq!(request.labels.contents, "Contents");
    }

    #[test]
    fn the_pdf_counts_what_its_fonts_cannot_hold() {
        let options = Options::default();
        // Two unassigned code points: no font anywhere holds them.
        let rendered = render(
            &note("", "\u{0378}\u{0379} and café"),
            DocumentFormat::Pdf,
            &options,
            &NoAssets,
        )
        .unwrap();
        assert_eq!(rendered.missing, 2);
    }
}
