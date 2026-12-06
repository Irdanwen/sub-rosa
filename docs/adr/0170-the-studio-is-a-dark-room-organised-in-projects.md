# ADR-0170: The Studio is a dark room organised in projects

Date: 2026-12-04. Status: accepted. Supersedes decision 1 of
[ADR-0111](0111-the-desktop-studio-renders-on-the-stage.md) and its addendum
of 2026-10-19; its decisions 2 to 4 (stage, veil, shared pieces) stand.
Builds on [ADR-0018](0018-ios-background-work-is-durable-rows.md),
[ADR-0059](0059-film-projects-are-local-versioned-documents.md),
[ADR-0061](0061-the-montage-document-is-independent-of-takes.md),
[ADR-0073](0073-the-gallery-is-organised-in-synchronised-marks-apart-from-its-files.md)
and [ADR-0119](0119-an-app-is-a-view-over-its-workflow.md).

## Context

ADR-0111 put a dark stage inside a light frame and gave the Studio six tabs,
one per kind of media plus Apps, Films and Gallery. Testing showed three
things. Nobody could say where a render went: it landed in the gallery, and a
film's project held only what had been filed into it by hand. The montage was
three levels down (Films, then Assemble, then a cut list), so a clip made on
the Video tab was never one click from being cut. And the black room in the
middle of a light page read as a hole rather than a place to work: a picture
is judged on dark, and everything around it was light, including every dialog
and menu the room opened.

## Decision

1. **The Studio is dark as a whole, whatever the app's theme.** Its view and
   every surface it portals (dialogs, popovers, tooltips) carry the
   `studio-scope` class, which joins the dark palette in `tokens.css` and then
   places the room's own tokens on top: three surfaces (`--studio-bg`,
   `--studio-surface`, `--studio-raised`), two lines, three text tones and
   the charter's display gold, fixed. Every text pair holds AA on every
   surface (`contrast.test.ts`). Tokens `:root` derives from a replaced base
   are re-derived in the scope (`chat-ambient-theme.test.ts` follows the
   derivation to its end). Portals find the scope through `PortalHost`, a
   context the three portal primitives read; outside a host they land on the
   body as before. The panel body that holds the Studio is in the scope too,
   so what the shell shows there in its stead (a recovery screen, a failure
   banner) reads on the room's ground.
2. **Four places: Home, Projects, Apps, Gallery,** under a thin bar with the
   breadcrumb and the balance. The bar's places are a `StudioPlace`; every
   value the Studio ever saved still opens where it did (`studio-place.ts`),
   and only a Studio never opened starts on the home.
3. **Every render belongs to a Studio project,** which is the film project
   document of ADR-0059 with no new schema: a project without a script or
   shots is a project of creation. An untitled project is born with the
   first render made outside one.
4. **A project has two spaces, Creation and Timeline;** script, shots, bible
   and music are its sections, shown when it has them.
5. **A file's membership lives in its native metadata**
   (`studio_artifact_metadata.project_ids`), written where the render lands
   natively, so a render finished while the webview sleeps still arrives in
   its project (ADR-0018). `media_jobs` gains a `project_id` (migration 111).

The change ships in six steps. B1 carries decisions 1 and 2: the room, the
bar, the four places, the home's tiles and the version label of Retouch
reduced to a pill. The desks Image, Video and Audio stay reachable from the
home's tiles and from the bar's breadcrumb until the project's creation panel
(B3) takes them over; the montage stays under Projects until the Timeline
(B4) absorbs it.

## Consequences

- An old saved tab resolves to its place: the six tabs of ADR-0111 and the
  eleven before it. The shell's `requestStudioTab`, the Retouch, Compose and
  workflow hand-overs all go through the same resolver.
- Within the room, `--primary` is the gold and the Appearance accent does not
  apply. The rest of the app is untouched.
- A dialog opened from the Studio is dark; the same dialog opened elsewhere is
  not. Any new portal primitive has to read `usePortalHost`. One exception
  stands on purpose: the add-credits dialog belongs to the shell, which
  mounts it once outside every view, and it opens in the app's theme even
  from the Studio's balance. A host's children wait for it to be in the
  document, so a surface open on the first render takes its focus.
- Projects is shown only inside the Studio, under its own breadcrumb, while
  the chat's projects keep that name in the sidebar (ADR-0085); anything
  outside the Studio that names one (⌘K, a search result) says "Studio
  project". The collision ends when the chat's projects are renamed.
- `AssembleStudio`, `GenerationLayout` and `Darkroom` leave with their last
  caller; the phone adopts the home and the media library in B6.

## Rejected

- **Follow the app's theme.** A light room judges a picture badly, and it is
  what made the dark stage look like a hole.
- **Keep one tab per kind of media.** The render still would not say where it
  went, and the montage would stay three levels down.
- **A new "creation project" type beside the film project.** Two documents
  for the same thing drift, and need a migration between them.
- **Follow the accent the person picked.** Six of the seven presets fall
  under AA on the room (`contrast.test.ts` keeps the measure).
- **Set `data-theme="dark"` on the view.** It would have done the same in one
  attribute, but the theme code owns that attribute on the root, and the
  room needs its own surfaces and gold on top of the dark palette anyway.

## Addendum 2026-12-04: the home files its first render before migration 111

B2 gives the home its request box, its covers and the mosaic of templates
and recipes, and with them the first render that decision 3 says is born
into "Untitled project". Decision 5 wants that membership written natively,
where the render lands, and that needs `media_jobs.project_id`, which is
B3's migration 111. B2 does not wait for it and does not fake it:

- The box files from the webview, after the file is saved, through the
  native transaction every other filing uses (`studio_artifact_organize`,
  which writes `project_ids` and the project's `artifactIds` together).
  The project is created only then, and deleted again if the filing itself
  fails, so a failed render or a failed filing leaves no empty project
  behind.
- What this does not cover, said plainly: the filing waits for the webview.
  A render on the native queue (the heavy models) that finishes while the
  webview is frozen is filed when it wakes and the queue reconciles; one
  whose webview never comes back (the app quit, the home closed in the
  meantime) is saved in the gallery and joins no project, because nothing
  natively knows which project asked for it. Migration 111 closes that gap;
  until then the gallery is the floor, as it was before.
- The project last made into becomes the last project, so the projects list
  opens on it and the box offers it next time. Choosing "New project" makes
  another.

The send button is the room's gold on every desktop desk, not the screen's
white: on the dark room a white disc was the loudest thing in sight. The
phone's stage keeps its own. The quality the box offers is the model's
published resolutions, which change what is made; the price shown is the
model's own estimate and does not follow them. `quality` itself is honoured
only on multi-edit by the operator and is not offered.

## Addendum 2026-12-04: migration 111 files a queued render where it lands

Decision 5, as built by B3a:

- `media_jobs.project_id` (migration 111) is written when a render is
  queued, by `media_job_queue` and `media_job_start`, from an optional
  `projectId`. A project id `studio_project` could not have is dropped, not
  refused: on `media_job_start` the upstream job is already paid for, and a
  bad id must only lose the filing.
- When the file lands, `deliver` files the generation and the membership in
  one transaction (`record_landed`). It writes the file's
  `studio_artifact_metadata.project_ids` only: no project revision is taken,
  so an editor open on the project cannot be put in conflict by a render
  landing behind it. A project deleted while the render was on its way is
  not resurrected; the file stays in the gallery alone. The project's
  `artifactIds` gains the file when a webview files it (the home does, from
  the membership already recorded), for the readers that look there.
- The same migration copies every project document's `artifactIds` into
  `project_ids`, once. It is a union, so it is idempotent, and it rewrites no
  project document. `list_artifacts` already read the union, so nothing a
  person sees changes; what changes is that the canonical copy is complete.
- The home asks for its project only when a picture is actually queued, so
  a render answered on the spot still makes "Untitled project" only once it
  lands, and a project made for a queued render that then fails is taken
  away again, only if no file is in it (`onlyIfEmpty` on
  `studio_project_delete`, checked in the deleting transaction): Rust files
  a landed render without taking a revision, so the revision cannot tell. A
  project that cannot be made costs the queued render its filing, not the
  render.
- What is left, knowingly: a queued render whose submission is uncertain and
  whose project was taken away lands in the gallery alone; a project made
  for a render whose webview was killed (not frozen) before the render
  failed stays, empty, in the list; and a crash between completing the job
  row and filing it loses the filing, as it already lost the prompt. Filing
  it again at the next sweep was refused: it would put back a file the
  person had taken out of the project since.
- The migration skips a document or a membership that does not parse as
  JSON, and its `ALTER` is tolerated when the column is already there (the
  runner now reads past a file's header comment): a migration that fails
  stops the app from opening.
- The bar's count of renders in flight lost a synchronous render when the
  home or the image desk was left mid-render. That was not this gap: a
  synchronous render writes no row, and its count lived in the surface's
  state. It now lives beside the job rows for as long as the request does.

## Addendum 2026-12-05: the creation space is a place, and the desks are its panel

B3 gives decision 4 its first space. What it settled:

- **A place of its own.** A project's creation space is the place
  `{ place: "project", projectId?, mode }`, saved as `project:<mode>[:<id>]`
  and read back by the same resolver as every other place. It sits under
  Projects in the bar. An id the resolver would not trust is not written;
  a saved one it cannot read opens the home.
- **The desks are the panel, not a copy of them.** `CreationContext` tells
  the Image, Video and Audio desks they are drawn as the creation panel: the
  same components and hooks lay out as a 320 px column, the prompt carries
  the wand, the settings are always shown under it, and Generate is portaled
  to the panel's foot, full width, with its price and a line saying what is
  missing. Outside the context a desk is what it was. A second set of
  creation components was rejected: it would drift from the desks at every
  fix.
- **Where a render goes.** In the space, a synchronous render is filed into
  the project as soon as it is saved; a queued one names the project to
  `media_job_start`, so it lands there natively. "Untitled project" is made
  by the first render that needs it, once, and never by opening the space:
  an empty space left behind leaves nothing. A project archived or gone
  reopens the space as an untitled one.
- **The media is the gallery, scoped.** The centre is `StudioGalleryDesktop`
  narrowed to the files whose `project_ids` hold the project (nothing, for a
  project not made yet). "Imported" is a file with neither a model nor an
  origin; "4K" is a measured long side of 3,840 pixels or more, and an
  unmeasured file is not 4K. Folders read "Collection" everywhere.
- **The project opens by its id.** Timeline, the film sections and the
  home's "Open the project" name the project and the section; nothing goes
  through the last project opened any more.
- **The send stays gold, and so does a switch that is on.** A white Generate
  was weighed and refused: on a dark room the brightest thing should be the
  picture, and the gold is already the room's one accent.
- The proof by real renders (an image and a short clip landing in their
  project) needs the app itself, which this lot does not drive; it is left to
  a real session.

## Addendum 2026-12-05: the timeline is a project's second space, and Assemble is gone

- **One montage editor.** A project's Timeline space is the montage editor of
  ADR-0061 laid out as a room: the project's media at the left (the creation
  space's own component, whose cards drag onto a track and carry an "Add to
  the timeline" button for the keyboard), the black monitor and its transport
  in the middle, the inspector at the right (the montage's format, resolution
  and frame rate, then the selected clip), the tools and the tracks under
  them. Create and Timeline switch in one click both ways and keep the
  creation panel's mode. The film's Montage section opens this space; the
  section itself, and the second editor it was, are gone.
- **Writes are queued, because filing takes a revision.** Organizing a file
  into a project bumps the project's revision (it still writes the legacy
  `artifactIds`), so a timeline that saved its cut while a file was being
  filed would conflict. `TimelineStore` puts both through one queue, re-reads
  the project after a filing, folds edits made meanwhile into the next save,
  and on a conflict from another writer keeps their document and the cut on
  screen, once. An untitled timeline is a project not made yet: its first
  edit makes "Untitled project", never the opening.
- **A frame rate change rescales the cut.** Every position in the document is
  a whole frame, so changing the rate rescales starts, lengths, source
  offsets, fades and keyframes, keeping the cut's timing in seconds; a clip
  rounding would push past its source is shortened by that frame. The
  formats offered are even-sided sizes the renderer accepts; a size made
  elsewhere reads as custom.
- **Assemble is absorbed, then deleted.** What it did that the timeline did
  not now lives there: subtitles of generated lines in the editable export,
  the project's name on exports, the frame rate, the real recording time,
  "Review the cut", reopening a film an app produced, and a chain of shots
  handed over by the video (appended to the project's timeline, each shot cut
  where its successor took over), and the offline loudness normalisation
  (ADR-0033): before recording, the montage is described to the offline mix
  (`planMix`, `renderMix`) with the buffers the export already decoded,
  measured to BS.1770, and the export's single output stage takes the gain
  that brings it to -14 LUFS, held so its loudest peak does not clip
  (`editor/level.ts`). The measurement reads each clip at its base level and
  speed; the monitor stays at unity. Measured on a real export in the bench:
  sources at -34.7 and -5.1 LUFS both export at -14.0. One input was not
  carried: a "film handed over from the Film tab" no caller ever set. `GalleryStrip` went with Assemble, its only caller;
  `GenerationLayout` (the Bible) and `Darkroom` (shots, Bible, music) stay.
- **Old values.** "assemble", saved or asked by the shell, opens the timeline
  of the last project, or an untitled one when there is none; the home's
  fourth tile is Timeline.

## Addendum 2026-12-06: the phone's Studio is the same places, stacked

B6 brings the phone into the room. What it settled:

- **Places are screens of the tab's stack, not tabs.** The Studio tab's root
  is the home (the desktop's request box, tiles and mosaic); Projects, Apps,
  Gallery, a project's screen and its media are routes pushed over it
  (`StudioRoute` in `app/mobile/nav.ts`), so Back and the edge swipe walk
  them back. The five flat tabs (Image, Video, Audio, Apps, Gallery) are
  gone; nothing is persisted beyond the stack, as for every phone tab.
- **A project's screen draws the phone's own panels in the creation
  context.** Image, Video and Audio keep their Scene and Dock (ADR-0111); the
  context only makes them file what they make. `CreationPlace.layout`
  (`"dock"`) is how the shared Dock knows it is on a phone: it keeps its
  round send and draws no wand, where the desktop's panel portals Generate
  to its foot. The project-in-creation logic is one hook for both shells
  (`useProjectCreation`); a second copy for the phone was refused, for the
  same reason the desks became the panel.
- **What starts from a picture left the image form.** Retouch, Compose and
  Try it on were sub-modes of the phone's image form; like the desktop, they
  now start from the home's "Go straight to", the viewer and, for Compose, a
  recipe of the mosaic. The form keeps Generate, Upscale and Cutout.
- **The mosaic offers what the phone can start.** A template opens as its
  app's form (ADR-0119), so only templates that are apps with a model for
  every step today are drawn; a recipe opens on the picture to compose from.
- **The timeline is said, not drawn.** The home's fourth tile and the
  project's screen say that a project's timeline is cut on the computer; no
  control leads there.
- **The send is gold on the phone too.** The earlier "the phone's stage keeps
  its own" was a lot that left the phone alone; in the room the white disc
  and the white chosen pill were the loudest things on screen, so the phone
  takes the room's gold send and its lifted, edged choice.
- **The arrival is one rule.** `useArrivalMarks` decides what arrived, marks
  it for the fade and chimes once, for the desktop's media, the phone's media
  grid and a project screen's strip.
