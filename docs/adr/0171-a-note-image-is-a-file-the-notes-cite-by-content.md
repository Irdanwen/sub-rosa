---
status: accepted
date: 2026-12-04
---

# ADR-0171: A note image is a file the notes cite by its content

Extends [ADR-0037](0037-the-note-body-round-trips-through-a-document-not-the-dom.md)
(the markdown seam) to pictures. Rides the encrypted file lane of
[ADR-0049](0049-accounts-synchronise-ciphertext-without-hosting-inference.md)
without changing the service. Migration 110.

## Context

A note's body is markdown, written and read back by `note-markdown.ts`, and
that file is what syncs, exports and is searched. Putting a picture in a note
asks three questions the markdown alone does not answer: where the bytes
live, how the webview reaches them, and when they may go.

What the app already knows rules out the easy answers:

- **No absolute path may be stored.** iOS moves the app's container on a
  reinstall; the Studio gallery learnt this already and re-derives every path.
- **The webview cannot read files directly on iOS.** The asset protocol does
  not resolve there; the `subrosa-media:` scheme
  (`carpe_diem/media_protocol.rs`) does, and the CSP already allows it.
- **A data URL in the markdown is not an option.** A phone photo is several
  megabytes; base64 in the body would make every save, every sync revision
  (capped at one MiB of ciphertext per operation) and every search scan carry
  it.
- **A reference count drifts.** Notes are edited on two devices, deleted to
  "Recently deleted", restored, merged line by line. A counter beside them
  would have to follow every one of those paths, and the first one it misses
  deletes a picture a note still shows.

## Decision

1. **The note cites a picture by an id, and the id is its content.**
   `![caption](note-asset:<id>){width=60%}`, where `<id>` is
   `uuid_v5(namespace, sha256(bytes))` and the format's extension. The same
   picture imported twice, in two notes or on two devices, is one file under
   one name. The namespace is fixed forever.
2. **The bytes are a file in `$APPDATA/note-assets/<id>`**, written atomically
   (`.part`, then rename), PNG, JPEG, WebP or GIF only, at most 25 MB. The id
   is resolved against the data folder every time it is read.
3. **The webview reads it through `subrosa-media://…/note-asset/<id>`.** The
   handler serves nothing but a well-formed id from that one folder; anything
   else is a 404, as for the gallery.
4. **The notes say what is in use.** A collection pass (in `background::sweep`,
   at most hourly) reads the markdown of every note on this device and marks
   a picture no note cites (`note_asset_orphans`). A picture still uncited
   31 days later is removed; citing it again clears the mark. The grace is
   one day longer than "Recently deleted" lists a note: a deleted note is no
   longer in `notes` (its last revision is sealed in the journal, which this
   pass cannot open), and its deletion is never later than the moment its
   pictures were found uncited, so whatever that list can restore finds its
   pictures in place. The constant is derived from the list's, and a test
   holds the inequality. Nothing is removed while a note conflict waits
   unresolved, because the parked revision is sealed and what it cites is
   unknown.
5. **Sync is a record plus the existing file lane.** A cited picture gets a
   `note_assets` row (kind `artifact`) the first time a bound device sees it,
   and its bytes leave as a manifest with `source_kind: note`, chunked and
   encrypted like a gallery file. The record's id is random (v4), per act of
   putting the picture in the account; the file name is the content id.
6. **A deletion that arrives never deletes the file.** Another device taking
   a record out of the account removes the record, its transfers and its
   staging here, not the picture: whether this device still needs it is a
   question for its own notes (point 4). A picture still cited here and no
   longer in the account is put back under a new record by the next pass.
7. **What is missing says so.** A cited picture that is not on the device yet
   shows "This image is not on this device yet", never a broken image.

Import comes from three places, each a command in both handler lists: a
file picker, pasted or dropped bytes, and a file of the Studio gallery
(copied by content, so removing it from the gallery does not touch the note).

## Consequences

- The service contract is unchanged: `artifact` objects and opaque chunks.
- **Older clients** do not know the `note_assets` table: they park its
  revisions as a sync issue (ADR-0108's savepoint) and ignore manifests whose
  source kind they do not list. Their notes show the image line as text. As
  for assistants, update every syncing client before relying on it.
- A picture removed on one device and still cited on another travels again,
  once, under a new record. Two devices that never share a note never fight
  over a file.
- The bytes a note holds are not yet in the storage breakdown of the account
  screen (they count in the quota as files). A follow-up.
- A picture referenced only by text outside a note (a chat message quoting
  the markdown, an export) is not protected by the collection pass. Exports
  that need the picture must copy it, not cite it.

- An uncited picture costs its bytes on the device for a month. That is the
  price of a restore that never finds a hole.

## Alternatives considered

- **Data URLs in the markdown.** Rejected: size of every revision, search
  and save cost, and the one-MiB operation cap.
- **The Studio gallery as the store.** Rejected: the gallery is a place a
  person tidies, and deleting a file there would break a note. Gallery
  pictures are copied in by content instead.
- **A reference-counted table.** Rejected for drift (see Context); reading
  the notes is slower but cannot disagree with them.
- **Opening the journal to read what "Recently deleted" notes cite.**
  Rejected: the pass would need the vault key in a background sweep, and an
  account-less device has no journal at all. A grace longer than the list
  gives the same guarantee with no key.
- **Random ids.** Rejected: the same picture imported on two devices would
  become two files and travel twice, and dedup would need a second index.
