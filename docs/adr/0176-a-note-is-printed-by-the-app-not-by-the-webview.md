---
status: accepted
date: 2026-12-04
---

# ADR-0176: A note is printed by the app, not by the webview

Extends [ADR-0037](0037-the-note-body-round-trips-through-a-document-not-the-dom.md)
(the markdown seam) to the files a note exports as, and
[ADR-0171](0171-a-note-image-is-a-file-the-notes-cite-by-content.md) (note
pictures) to those files. Narrows [ADR-0089](0089-deep-research-is-one-rust-engine-of-durable-steps-and-study-mode-rides-the-prompt-seams.md):
the research report exports through the same writers as any note. No
migration.

## Context

A note's body now holds pictures, callouts, columns, collapsible sections,
page breaks, a contents list, tables, tasks, code and link cards. Exporting
it had two paths, both short of that:

- **PDF was `window.print()`** on the desktop webview, with print CSS. The
  layout was the browser's: no running header, no page numbers the app
  controls, a contents list without pages, no bookmarks, and the result
  depended on the print dialog the person filled in. On the phone there was
  no PDF at all: WKWebView and the Android WebView do not print to a file
  the app can share.
- **Word was `crate::docx`**, written for the assistant's `make_document`
  tool and the research report: headings, lists, tables and links from
  Markdown. It knew none of the note's own blocks. It also cannot grow: the
  browser writes the same files with a TypeScript port held to it part by
  part ([ADR-0090](0090-office-files-are-written-by-the-app-and-code-mode-reviews-from-a-recorded-start.md),
  `documents-fixtures.json`).

## Decision

**The app writes both files itself, in Rust, from the note's markdown, on
every shell** (`src-tauri/src/note_document/`).

1. **One reader.** `note_document::read` turns the markdown into the
   editor's tree. It is a rule-for-rule port of `markdownToDoc`
   (`src/lib/note-markdown.ts`), held to it by a conformance fixture: the
   TypeScript test (`note-document-conformance.test.ts`) writes what the
   editor builds for a hand corpus and 300 generated documents into
   `src-tauri/tests/fixtures/note-markdown-v1.json`, and the Rust test
   compares its own tree, normalized the same way, case by case. A change
   to the vocabulary fails one side until the fixture is rewritten
   (`SUBROSA_WRITE_NOTE_FIXTURE=1`).
2. **PDF is laid out natively** (`note_document::pdf`): A4 or Letter, the
   running title from page two, "page / pages" on every page, headings kept
   with what follows, a table's header repeated on each page, short code
   blocks kept whole, pictures that never split, a contents list with the
   page each heading landed on and links to it, the outline (bookmarks),
   clickable links, and the note's pictures (JPEG passed through, other
   formats re-encoded, transparency as a soft mask). Fonts are the
   standard Helvetica and Courier, in WinAnsi, not embedded.
3. **Word is Word's own structure** (`note_document::word`): named styles
   (Title, Heading 1 to 3, Quote, Code, Caption), real numbered and bulleted
   lists through the numbering part, tables with a repeating header row,
   pictures embedded once, a callout as a tinted one-cell table with its
   label, columns as a borderless table, a collapsible section as a ruled
   box, a real page break, a contents field (`TOC \o "1-3" \h \z \u`,
   marked dirty so the word processor fills in the pages), header and
   footer with the page fields, A4 or Letter.
4. **`crate::docx` stays the assistant's writer** for `make_document`, small
   enough for its TypeScript port. The research report, a note, uses
   `note_document`.
5. **One command, `note_export_document`, on both shells.** The webview sends
   the note id, the format, the paper and the words the file prints in the
   reader's language (the contents heading, the callout labels, the missing
   picture caption); Rust reads the note and its pictures and delivers
   through the conversation export's path (the save dialog opened in Rust on
   the desktop, the share sheet on the phone). No path crosses IPC.

## Why not the webview's print

- **The phone.** No webview the app ships can print to a file it can share.
  A native layout is the only way the phone exports a PDF at all.
- **The pages are the app's to know.** A contents list with page numbers,
  links to them and an outline need the page each heading lands on. Print
  CSS cannot say it; a layout the app runs can.
- **The same file everywhere.** The print path depended on the engine, the
  dialog and the paper the person picked there. The native file is the
  same on macOS, Windows, iOS and Android, and a test can open it.

## Consequences

- **Characters outside Western European scripts** (CJK, Arabic, Cyrillic,
  Greek, emoji) are not in the standard fonts. The PDF prints them as `?`
  (or leaves out a pictograph), and the command returns how many; the menu
  says so and offers the Word file, which keeps every character. Embedding
  and subsetting a Unicode font is the way out, deferred: it means shipping
  a font of several megabytes and a TrueType subsetter.
- **The Word contents list has no page numbers until the word processor
  updates the field.** Word offers to on opening; a reader that never
  updates fields shows the entries without numbers.
- **The reader is a second implementation of the markdown seam.** The
  fixture keeps it honest; it does not make it free. A new block means a
  converter row and a corpus entry in TypeScript (ADR-0037), then the Rust
  reader, then both writers.
- `export_note_markdown` (desktop only) is gone: Markdown is the third
  format of the same command.

## Addendum 2026-12-04: the PDF prints what the base fonts cannot in the system's fonts

The first consequence above (`?` for anything outside WinAnsi, the way out
deferred) did not hold: emoji, Greek, Cyrillic, Arabic and CJK are in
everyone's notes. It is superseded as follows.

- **Western text is unchanged.** A paragraph the base fonts can print takes
  the same path as before and writes the same bytes; the 38-page sample is
  258,417 bytes before and after.
- **Everything else is printed in the system's own fonts**, found at run
  time and never downloaded: Helvetica, Arial Hebrew or SF Hebrew, Geeza Pro
  or SF Arabic, PingFang, Hiragino, Apple SD Gothic Neo, Apple Symbols and
  Apple Color Emoji on macOS and iOS; Segoe UI, Segoe UI Emoji, Yu Gothic,
  Microsoft YaHei, Malgun Gothic on Windows; Noto on Android and Linux. A curated chain per script is tried
  first, then any Noto face installed. Shipping a font was the rejected
  alternative: several megabytes per script in every installer, for a file
  the system already has.
- **Only the glyphs used are embedded** (`subsetter`), as a Type 0 font with
  Identity-H, its widths and a ToUnicode map, so the text stays selectable
  and searchable. Shaping is `rustybuzz` (Arabic joining, Indic and Hangul
  clusters, emoji sequences); the multilingual sample grows from 6,863 to
  175,445 bytes, most of it the emoji pictures.
- **Right to left reads right.** Each paragraph's levels come from
  `unicode-bidi`; each line is reordered visually (rule L2) after wrapping,
  mirrored brackets included, and a line whose base direction is right to
  left is right-aligned. Full bidirectional justification is not attempted.
- **Colour emoji are pictures.** A bitmap colour font (sbix, CBDT) gives each
  glyph's PNG at 96 pixels per em, placed as an image at the glyph's box.
  A colour font without bitmaps (COLR, SVG only) is used for its outlines,
  in one colour.
- **A character no font holds prints as an empty box**, 0.6 em wide, never a
  `?`. The command still counts them and the menu says so and offers Word.
- Bold and italic in a fallback face are drawn (outline stroke, slant) rather
  than looked up, so a face need not exist in four weights.


## Addendum 2026-12-04: a picture still being made

A note may cite a picture that is still being made as
`![prompt](note-job:<id>)` ([ADR-0177](0177-a-picture-being-made-is-written-in-the-note.md)).
The reader keeps it as an image with a job and no asset, as the editor does,
and both writers print its place as they print a missing picture: a dashed
frame in the PDF, a caption in Word, with the prompt and "This image is
still being made" in the reader's language. The export never waits for the
render and never spends anything: what the file holds is what the note held
when it was exported.
