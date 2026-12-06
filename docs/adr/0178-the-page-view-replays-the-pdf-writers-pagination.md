---
status: accepted
date: 2026-12-04
---

# ADR-0178: The page view replays the PDF writer's pagination on the live editor

Builds on [ADR-0176](0176-a-note-is-printed-by-the-app-not-by-the-webview.md)
(the app writes a note's PDF itself: A4 or US Letter, Helvetica, its own
paginator; on its branch until the two merge) and keeps
[ADR-0037](0037-the-note-body-round-trips-through-a-document-not-the-dom.md)
(the note round-trips through a document): the page view adds nothing to the
note. No migration, no Rust.

## Context

People asked to see, while writing, where the pages of the exported file will
fall: the note on its paper, with its margins, title, running header, folio
and breaks, still editable. A view that announces a page the PDF does not
print is worse than none, so the view has to agree with the writer, break for
break, on any note.

## Decision

The page view is the live editor restyled in the writer's type, measured, and
paginated by a port of the writer's own paginator.

- Every length on the sheet is points times `--pt`. The note is set in
  Helvetica without kerning (Courier for code), at the writer's sizes, gaps,
  indents, table, list, callout and contents geometry, so a line wraps where
  the writer's does.
- `page/measure.ts` reads the laid-out editor back as the writer's items (a
  line, a table row, a picture, a gap, an explicit break, a contents entry),
  with the breaks already drawn taken out. `note-page/paginate.ts` is the
  writer's `paginate.rs`, rule for rule and test case for test case.
- Breaks are ProseMirror decorations, never nodes: nothing enters the
  markdown or the undo history. A contents list is an atom, so its breaks and
  each heading's page number are plugin state its own view draws.
- The measure loop ends: a plan equal to the one drawn stops it, and a run of
  measures without an edit is capped.
- The numbers both sides use live in one file,
  `src/lib/note-page/geometry.json`, which the Rust writer is to read with
  `include_str!` at the merge (FORK_NOTES, "La vue Page et le PDF"). Until
  then `note-page-geometry.test.ts` reads the writer's constants as soon as
  they are in the tree and fails on any that disagree.
- One preference for every note. The paper is the export's own preference
  (`os-june:note-export-paper`). There is no page view on a phone: a sheet at
  phone width sets the body near 5 pt.

## Alternatives rejected

- **Render the PDF and show it.** Exact, but not editable, and a render per
  keystroke on a long note. The page view would become a preview, which is
  not what was asked.
- **CSS paged media, or `break-*` in a print context.** Browsers paginate only
  when printing, with their own rules (widows, orphans, table headers) that
  differ from the writer's, and not inside an editable view.
- **Paginate in Rust from the markdown and send break positions back.** Exact
  for the writer's metrics, but every edit would need an IPC round trip and a
  mapping from markdown offsets back into the ProseMirror document, carried
  by every shell. The editor already knows where its lines are.
- **Per-note memory.** A view that changes nothing in the note is the
  person's habit, like the fixed formatting bar, not a property of the note.

## Consequences

- Two paginators must agree. A rule changed on one side changes on the
  other, with the shared test cases.
- Fidelity rests on the browser's line heights. Measured against the writer's
  own sample (38 pages, A4 and Letter, Chromium and WebKit, 100 % and fitted,
  editing and reading): same page count, every page opens on the same words,
  every heading and every contents number on the same page, lines within
  1.5 pt.
- Known gaps, written in FORK_NOTES: a split table's header is not repeated
  on the next sheet, columns taller than 90 % of a page are not restacked,
  and dot leaders are a dotted rule.

## Addendum 2026-12-06: the writer reads the page view's file

With ADR-0176's writer and this page view in one tree (release 1.97.5), the
writer no longer holds its own numbers. `src-tauri/src/note_document/geometry.rs`
compiles `src/lib/note-page/geometry.json` in (`include_str!` and serde,
parsed once) and every page number the writer used to state goes through it:
the papers, margins, running header and folio, body, title, headings, code,
lists, quotes, callouts, details, tables, pictures, columns, contents list,
link cards and colours. `note-page-geometry.test.ts` now holds the writer to
reading that file rather than comparing two copies. The sample PDFs the
writer prints (`export_sample`: the 38-page note on A4 and Letter, the
multilingual note, the pictures) are byte for byte the same before and after.
The paper preference is one: the page view's `setPaperPreference` writes
through the export's `setPreferredPaper` and reads `preferredPaper`, keeping
only the subscription the export has no need of. What the file does not name
(a link card's ground, the dashed frame's label baseline, the rule's stroke)
stays in the writer.
