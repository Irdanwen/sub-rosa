---
status: accepted
date: 2026-12-04
---

# ADR-0177: A picture being made for a note is written in the note

Extends [ADR-0171](0171-a-note-image-is-a-file-the-notes-cite-by-content.md)
(a note image is a file cited by its content) and applies
[ADR-0018](0018-ios-background-work-is-durable-rows.md) (background work is
durable rows) and [ADR-0038](0038-a-note-rewrite-is-proposed-never-applied.md)
(a rewrite is proposed, never applied) to a picture generated for a note. No
migration: the render is an ordinary `media_jobs` row.

## Context

A person can ask for a picture from inside a note: from `/`, from a selected
passage, from a block's handle, or from the phone's keyboard bar. The render
takes from a few seconds to a few minutes, and costs credits. Meanwhile the
note may be closed, the app quit, the phone locked (iOS freezes the webview
and suspends the process), and the note may be opened on another device.

Three things have to survive all of that: the render itself, the place in the
note where the picture goes, and the link between them. The first is solved
already: a `media_jobs` row is written before the paid call, Rust polls it,
downloads the file into the gallery and notifies, and `background::sweep`
re-drives it on launch. The other two are the question.

## Decision

**The wait is written in the note's own file**, as an image that has no file
yet: `![caption](note-job:<id>){width=N%}`, the id the job's. The converter
reads it as the same `noteImage` node with a `job` attribute instead of an
`asset`, and writes it back the same way; a node that has both keeps the file
and drops the job. The property test generates both forms.

**The job is queued under the note** (`source: note:<noteId>`), with the
format it asked for in `clientContext`, on the queue path
(`/image/generate/queue`) for every model, light or heavy: one gesture, one
row, one payment, never repeated on its own.

**One observer per window settles it**, whichever screen is showing
(`observeNoteIllustrations`, started in `main.tsx` for both shells): on
`june://media-job` events and on a snapshot at start and on every return to
the foreground, never on a timer. A finished render is copied into the
note's assets (C1's storage, content-addressed, so repeating the step names
it the same), filed in the gallery with its prompt and price, and then:

- if an editor is open on the note, the waiting node takes the file in place
  (`addToHistory: false`: arriving is not something the person did, so one
  undo still takes the whole picture away), and the note is written at once
  unless it is being typed in;
- otherwise the stored body is rewritten (`note-job:<id>` becomes
  `note-asset:<file>`);
- either way a small ledger (job → file, last 200) remembers the swap, so an
  editor that opens on an older copy of the note lands the picture at once;
- the row is dismissed last. Each step is safe to repeat.

A failure stays in the note as what it is, with the next thing to do (add
credits, try again, change the prompt or model, remove), and its row stays
until the person acts. A wait whose row is not on this device says so: it
is being made on another device, or it was stopped there.

**Replacing a picture is a proposal.** The render is queued with the file it
would replace; when it lands it is offered beside that picture, in memory,
and the note changes only when the person picks it. The new picture is in
the gallery whatever they decide.

**The prompt is the person's.** From a passage, a short call to a private
text model (Carpe Diem's `private` policy; never an anonymized one, never an
end-to-end encrypted one this plain call cannot reach) writes a draft that is
shown, editable, beside the model, the format and the price, before anything
is spent. Without such a model, or if the call fails, the passage itself is
the draft and the window says why.

## Alternatives considered

- **Keep the wait in memory or in the editor only, insert the picture when it
  lands.** A note closed during the render, or a phone frozen, would leave a
  paid picture in the gallery and nothing in the note. Rejected: the place
  in the note is part of what the person asked for.
- **A side table linking jobs to notes and positions.** Positions do not
  survive edits, and the link would not sync: the other device would show
  nothing where the picture will go. The file already syncs and already maps
  through every edit.
- **Insert a placeholder file and overwrite it later.** Content-addressed ids
  (ADR-0171) make an overwrite a different file, and a placeholder image is a
  lie in an export.
- **The synchronous image path for light models.** It returns base64 into the
  webview, which iOS can freeze mid-call; the trial (2026-12-04) showed a light
  model (`z-image-turbo`) goes through the queue as well.

## Consequences

- The file format has a seventh spelling past CommonMark. Another editor reads
  it as an image link to an unknown scheme; an export of a note still waiting
  shows its caption. `note-markdown.ts`, its property test and CONTEXT.md
  ("Pending image") carry it.
- A note synced mid-render shows the wait on every device; only the device
  that holds the row can land it. The others land it when the rewritten note
  syncs.
- Undoing the insertion does not cancel the render: it lands in the gallery.
- A proposal does not outlive the session that received it once the row is
  dismissed; the picture stays in the gallery. That is ADR-0038's transience,
  on purpose.
- Notifications for a note's render open the note (`subrosa://note/<id>`).
