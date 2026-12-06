# Sub Rosa

Sub Rosa is a Tauri desktop, iOS and Android app that records meetings/dictation,
transcribes the audio, turns the transcript into structured notes, and hosts an
AI agent you can chat with over those notes. It has **no account and no hosted
service**: the user supplies a **Carpe Diem** key, the app runs **June API** as
a local sidecar pointed at it, and the **Hermes** runtime is the agent brain.

Sub Rosa is a fork of June (`open-software-network/os-june`, MIT). Where an
entry below describes upstream's hosted shape, it is marked; the fork keeps
upstream's technical identifiers deliberately
(see [ADR-0017](docs/adr/0017-product-autonomy-from-june.md)).

This document is a glossary, not a spec. Terms are canonical; the `_Avoid_`
lines are binding. Implementation, endpoints, and code shape live under
[docs/](docs/index.md).

## Language

### Platform

**Sub Rosa (the app)**:
The user-facing Tauri desktop product — the macOS `.app` users install, and
the iPhone and Android apps. The bundle identifier is `xyz.carpediem.subrosa`. Technical
identifiers stay upstream's: the binary on disk and the Cargo package are both
`os-june` (see [ADR-0017](docs/adr/0017-product-autonomy-from-june.md)).
_Avoid_: June (the upstream product this forks), notetaker, OS Notetaker.

**June API**:
The backend service that holds the upstream AI provider key and proxies the
metered AI calls (transcription, generation, agent chat, web). Lives in the
same repo under its own Cargo workspace; Cargo crates use the `june-*` prefix
and the binary is `june`. Upstream ships it as a container in a TEE; **this
fork runs it as a local sidecar** on loopback, spawned by the app and pointed
at Carpe Diem with the user's own key, so there is no hosted instance and no
metering (see [ADR-0017](docs/adr/0017-product-autonomy-from-june.md)).
_Avoid_: "the server", "the cloud" — it runs on the user's machine.
_Avoid_: backend, proxy, AI proxy (use **June API**).

**OS Accounts** (upstream only, removed here):
Upstream June's identity-and-credits platform. **Sub Rosa does not use it**:
there is no sign-in, no account, and no credits ledger of its own. The Rust
module keeps the name `os_accounts` but holds only local session state (the
sidecar bearer). Do not reintroduce the concept; spendable balance means
**Carpe Diem credits**, read from Carpe Diem.
_Avoid_: using it in new UI copy or new domain names.

**Upstream provider**:
A third-party AI service June API calls on the user's behalf — currently
**OpenAI** (transcription only) and **Venice** (transcription, generation,
agent chat, web). Upstream provider API keys live only in June API's
environment, never in June. In code, each upstream sits behind a domain trait
(`Transcriber`, `Generator`, `AgentChatCompleter`, ...) defined in
`june-domain` and implemented in `june-providers`.
_Avoid_: AI provider, model provider, vendor, "the LLM".

### Audio & recording

**Recording session**:
One note-backed capture lifecycle (a UUID) that owns its source mode,
artifacts, elapsed time, and status; the unit of recovery and retry.
_Avoid_: meeting object (June deliberately has no separate "meeting" entity).

**Source mode**:
The capture scope chosen before recording starts, named on screen by
situation: `MicrophonePlusSystem` ("Microphone and computer", for a call),
`MicrophoneOnly` ("Microphone only", for a meeting in the room) or
`SystemOnly` ("Computer only", for a webinar or a video; the microphone is
never opened). The person's choice is remembered and never rewritten by
readiness; each start resolves it, and only "Microphone and computer" may
fall back, visibly, to the microphone (see
[ADR-0113](docs/adr/0113-windows-captures-the-computers-sound-in-process.md)).
_Avoid_: recording type, meeting mode.

**Source**:
A single audio lane — `Microphone` or `System` — each captured to its own
file and transcribed independently.
_Avoid_: channel (that is the WAV interleave sense), track.

**Turn**:
A detected active interval on one source (`source`, `start_ms`, `end_ms`,
`turn_index`) used to order the transcript as a back-and-forth conversation.
Detection is energy-based (RMS windows + noise floor), never diarization.
_Avoid_: segment (that is a live-preview chunk), utterance, speaker (no
speaker identity is inferred).

**Speaker bleed (echo)**:
System audio re-captured by the microphone after playing through the
loudspeakers — "speaker" is the device, never a person; no speaker identity
is inferred. Echo rejection trims bleed spans out of Microphone turns on
signal evidence (lag-aligned similarity, cancellation depth, level
dominance); the speech stays attributed to the System source, and no
downstream step may reintroduce trimmed audio.
_Avoid_: crosstalk, feedback (that is the amplification loop), AEC as the
concept name (it names the canceller mechanism, one evidence tier).

**Coalescing**:
Merging adjacent same-source turns before transcription when the gap is short
and no other source intervenes. Distinct from `merge_close_turns` (intra-turn
gap fill).
_Avoid_: merging (unqualified).

**Normalization**:
Preparing a source WAV for transcription: downmix to mono, resample to 16 kHz,
apply bounded gain toward a target peak.
_Avoid_: conversion, resampling (that is one step of it).

**Transcription chunk**:
A fixed-length slice of one prepared recording (30 seconds, ten minutes for a
decoded import), transcribed in order with the earlier chunks' text as
context. Each finished chunk is kept in `transcription_chunks` until the note
is ready, so an interrupted transcription resumes at its first unfinished
chunk (see [ADR-0071](docs/adr/0071-a-transcription-is-kept-chunk-by-chunk-and-a-long-one-asks-the-system-to-continue.md)).
On screen it is a "part". It has no meaning to the reader: it is cut by the
clock, not by who spoke.
_Avoid_: turn (detected speech, on one source), segment (a live-preview
chunk), chapter (a heading of the long-form summary).

**Live transcript preview**:
Optional, ephemeral chunked transcription shown while recording. Revisable,
never written to `transcripts`, never the note's source of truth (see
[ADR-0002](docs/adr/0002-live-transcript-preview-strategy.md)).
_Avoid_: realtime transcription, live captions, streaming.

**Transcript coverage**:
How much of a recording's detected speech ended up in persisted, successful
note-transcription turns (`transcribed_ms` vs `detected_speech_ms`). Always
measured against detected speech spans, never wall-clock recording duration —
silence is not lost audio. Persisted per processing pass as a
`transcript_coverage` checkpoint; surfaced on the note (non-blocking) when
materially incomplete.
_Avoid_: transcript completeness, duration coverage (wall-clock framing).

**System audio helper**:
The out-of-process macOS `.app` (`june-system-audio-recorder`) that captures
system audio via CoreAudio process taps and reports over a `status.json` file
(see [ADR-0004](docs/adr/0004-out-of-process-system-audio-helper.md)).
_Avoid_: system driver, in-process capture (on macOS).

**System audio loopback** (Windows):
The in-process WASAPI loopback capture of the default output device
(`audio/system_windows.rs`), padded with silence to the wall clock so its
turns line up with the microphone's
(see [ADR-0113](docs/adr/0113-windows-captures-the-computers-sound-in-process.md)).
On screen, the `System` source is "the computer" ("Computer", "the
computer's sound") on both platforms.
_Avoid_: system audio helper (that is the macOS `.app`), virtual driver.

### Writing a note (fork)

**Rewrite**:
A named transformation of a passage the user has selected — correct,
reformulate, shorten, expand, restructure, translate, or a free instruction.
It is the operation, not its result. Only **restructure** may change the
markdown structure it was handed; every other kind keeps the heading levels,
the list markers and the checkbox states exactly as they were.
_Avoid_: AI action (that is a **proposed action**), AI tool (that is an agent
or MCP tool), edit (that is what the user does by typing).

**Revision**:
The replacement text a rewrite produced, while it is still only a proposal.
A revision is shown beside the passage it would replace and lands in the
document only on an explicit gesture, which is the same rule a **proposed
action** follows and for the same reason (ADR-0038). It is never stored: a
revision the user did not accept leaves no trace.
_Avoid_: suggestion (that is the editor library's menu machinery), draft,
version (that is a release).

**Selection toolbar**:
The floating controls that appear over selected text in a note body: block
style, list kind, marks, link, and the button that starts a **rewrite**. It
acts on text that is already written. On a phone it is *docked* above the
keyboard for as long as the editor has focus, because making a selection with
a thumb is the hard part and a control that only exists afterwards is a control
nobody finds.
_Avoid_: format bar (that is the **formatting bar**), ribbon, bubble menu.

**Note palette**:
The `/` menu in the note body, which inserts a block at the caret. Desktop
only: it is anchored to the caret, and on a phone the caret sits just above
the keyboard. Distinct from the **selection toolbar**, which acts on text that
is already written.
_Avoid_: slash command (that is the composer's, and it does other things),
block menu.

**Formatting bar** (word processor mode):
An optional fixed row of controls across the top of a note on the desktop,
switched on and off by one toggle and remembered for every note. Off by
default, because a permanent band costs a note its quiet. While it is on, the
**selection toolbar** keeps only what the bar has not got (the rewrite and
**ask about a selection**), so no control shows twice. Like every note control,
it writes only what the markdown holds.
_Avoid_: ribbon, toolbar alone (there are several), word processor (that is the
mode's name, not the bar's).

**Block handle**:
The "+" and grip beside the block under the pointer, on the desktop: "+" opens
the **note palette** on a new line below, the grip drags the block or opens what
can be done to it (turn into, duplicate, delete, a table's rows and columns).
The keyboard reaches the same moves with ⌥⇧↑/↓ and Escape.
_Avoid_: drag handle (it does more than drag), block menu (that is what the
grip opens).

**Canvas**:
A note opened beside the chat (a split view on the desktop, a screen of its
own on the phone) to work on a draft or a file of code with the assistant
(ADR-0087). It *is* a note: no canvas table, no canvas format. A **code
canvas** is a note whose body is one fenced code block. The assistant reaches
it only through **proposed versions**.
_Avoid_: artifact (that is a Studio gallery file and the published page of the
tooling), document (a canvas is a note), editor (that is the component).

**Proposed version**:
A whole new body for a canvas, from a `subrosa:canvas` block naming it or from
an instruction typed under it, shown in place of the document until it is
accepted or discarded. The whole-document form of a **revision**, under the
same rule: never stored, never applied without a gesture.
_Avoid_: diff, patch, edit (that is what the person does by typing).

**Ask about a selection**:
"Ask Sub Rosa" on the **selection toolbar**: the selected passage goes to the
chat composer as a markdown quote, taken once by whichever composer is on
screen or mounts next. It changes nothing in the note.
_Avoid_: share selection, send to chat.

**Note image** (image de note):
A picture placed in a note body, written `![caption](note-asset:<id>)` with an
optional `{width=N%}`. The **note asset** is its file, named by its content
and kept for as long as a note on the device cites it, then a day longer
than "Recently deleted" keeps a note (ADR-0171). A note image that has not reached this device yet says
so; it is never a broken image.
_Avoid_: attachment (that is a file given to the assistant), artifact (that is
a Studio gallery file), media (that is Studio's generated media).

**Pending image** (image en cours):
A note image still being generated, written `![caption](note-job:<id>)`: the
id is the durable render (`media_jobs`) that will become its file (ADR-0177).
The note shows the Studio's veil in its place, then the picture, wherever the
note is when it lands; a failure stays in place with the next thing to do.
**Illustrate** (illustrer) is the gesture that asks for one: from `/`, from a
passage (a private text model drafts the prompt, which the person edits
before anything is spent), or in place of a picture, where the result is a
**replacement offer** that changes nothing until it is picked (ADR-0038).
_Avoid_: placeholder (that is the upload marker of a file being copied in),
generation (too vague: say pending image or render).

**Callout** (encadré):
A quote that says what kind of thing it holds: info, tip, important, warning
or caution, written `> [!NOTE]` and so on. The kind is carried by its label,
never by colour alone.
_Avoid_: alert, admonition, banner (that is the app's notice strip).

**Collapsible** (dépliable):
A summary line and the blocks it hides, written
`<details><summary>…</summary> … </details>`. Open or closed is the reader's
state and is not stored.
_Avoid_: accordion, toggle (that is a switch in Settings).

**Columns** (colonnes):
Blocks side by side, written `:::columns`, one `:::column` per column, each
closed by `:::`. On a phone they read one under the other.
_Avoid_: layout, grid.

**Page break** (saut de page):
Where a printed or exported note starts a new page, written
`<!-- pagebreak -->`. On screen it is a quiet line.
_Avoid_: divider (that is the horizontal rule, `---`).

**Table of contents** (sommaire):
`[[toc]]` on a line of its own: the note's headings, read off the note each
time it is shown. It stores nothing.
_Avoid_: outline, index (that is search's).

**Link card** (carte de lien):
A link given a line of its own, `<https://…>`, shown as a card with its host.
Nothing is fetched to fill it.
_Avoid_: embed, preview, unfurl (all promise a fetch that does not happen).

**Note export** (export de la note):
The note written as a file: PDF, Word document or Markdown, on A4 or US
Letter paper, laid out and written by the app on every shell (ADR-0176). The
PDF's side panel of headings is its **bookmarks**.
_Avoid_: print (nothing goes through a print dialog), outline (the PDF term
for bookmarks, and the table of contents' _Avoid_).

**Page view** (vue Page):
The note shown on the paper its PDF export prints it on, A4 or US Letter,
sheet after sheet on a desk: the same margins and type, the title at the top
of the first page, the running header from the second, "page / pages" at each
foot, and every break the file will have, written (**page break**) or
computed. It stays a note that can be edited, and nothing it draws enters the
markdown. Turned on or off for every note at once, from the note's header; the
paper is the export's own choice; never on a phone.
_Avoid_: print preview (nothing is printed), page layout (the note has none of
its own: the page is the export's), reading mode (that is "Read").

### Imports (fork)

**Import**:
A note whose audio did not come from the recorder — a file the user dropped,
picked or shared in, or media fetched from an **import link**. It becomes an
ordinary note the moment it has a transcript, and every downstream surface
(search, agent, memory, folders, export) treats it as one. The noun names the
note, never the work that made it (that is an **ingest**).
_Avoid_: upload (nothing is uploaded), source (that is an audio lane),
attachment (that is the Hermes workspace copy), media (that is Studio's).

**Import link**:
The URL an import is fetched from. Three kinds, and the difference is load
bearing: a **direct media URL**, a **feed URL** (RSS/Atom, whose enclosure is
a direct media URL), and a **platform page**, reachable only through an
extractor the user installed themselves
(see [ADR-0028](docs/adr/0028-import-links-are-fetched-never-scraped.md)).
_Avoid_: video URL (audio counts too), scraping (the app does not scrape).

**Ingest**:
The work that produces an import, and the durable row that records it:
resolve the link, fetch the bytes, decode to WAV. Everything *before*
transcription, swept like every other long-running row; once the WAV exists
the note pipeline owns the rest.
_Avoid_: download (that is one of its steps), job (that is `media_jobs`,
Studio's renders), import (that is the note it produces).

**Audio decoding**:
Reading an audio or video container in-process and emitting the 16 kHz mono
WAV transcription wants. A video file is an audio track the app reads and a
container it skips. Distinct from **normalization**, which is the gain and
rate work decoding reuses
(see [ADR-0026](docs/adr/0026-imported-media-is-decoded-in-process.md)).
_Avoid_: transcoding, conversion, extraction (that is the platform-page tool).

**Long-form summary**:
The map-reduce reading of a long transcript: a short summary, a detailed
summary, and timestamped **chapters**. Editorially the opposite of a generated
note — faithful to the material rather than filtered for decisions and owners
— and a separate row (`note_summaries`), so a note can hold both
(see [ADR-0027](docs/adr/0027-long-form-summaries-are-a-fork-side-map-reduce-over-turns.md)).
_Avoid_: summary (unqualified — a generated note is not one), recap (that is
the day's spoken recap), transcript summary.

**Map pass / merge pass**:
The two halves of a long-form summary: one model call per chunk, then one call
that fuses the chunk summaries into a single document. A chunk always ends on
a turn boundary and overlaps the previous one.
_Avoid_: reduce, pass (unqualified), chunking (that is the audio-splitting
sense).

**Chapter**:
A titled section of a long-form summary anchored to a real time in the
recording. The model tags it with a **turn index** it was handed; the app
resolves that index to `start_ms` and renders the time. The model never
produces a timestamp.
_Avoid_: section, segment (that is a live-preview chunk), turn (that is the
audio interval a chapter is anchored to), bookmark.

### Agent runtime (Hermes)

**Assistant (custom)**:
A reusable private definition with its own name, instructions, selected references
and allowed tools. Stored locally and optionally synchronised as ciphertext.
Custom assistants use the native constrained loop on desktop and mobile; the
desktop general assistant continues to use Hermes. Starting a conversation takes
a snapshot of the definition and references. Applying a later version is explicit.
_Avoid_: Mind, persona, Hermes profile (that is runtime administration).

**Assistant reference**:
A file or dated copy of a selected note attached to one assistant. Attaching a
note does not grant access to the note corpus. Refreshing a copy is explicit;
existing conversations retain their snapshot.

**Assistant avatar**:
An assistant's face: its initials on two hues derived from its id (the same on
every device, stored nowhere), or a picture. A picture is always one of the
assistant's image references (`avatar_ref`), whether it was generated, taken
from the gallery or from Photos, so the face adds no synchronised field.
_Avoid_: profile picture, colour setting (there is none to set).

**Generation proposal**:
The parameters an assistant prepares for an image, edit, upscale, video, music
or spoken-audio generation. A local durable record, consumed once only by the
person's explicit Generate action. Synchronised history never authorises spending.

**Automation address**:
A `subrosa://…` destination shown to the user so a Shortcut can open it.
Every destination the router understands is automatable this way — the Action
button, Siri, a scheduled shortcut — which is what App Intents would buy for
these verbs without Swift, an app group, or a provisioning change.
_Avoid_: API, integration endpoint.

**Proposed action**:
Something the assistant offers to do — a reminder, a calendar follow-up, a
line added to a note — rendered as a `subrosa:proposal` chat block. Nothing
runs without an explicit tap, and because a message is immutable the "done"
state lives in an `agent_actions` row rather than in the text that proposed
it. One confirmation surface for every kind.
_Avoid_: automation, auto-apply, agent action (unqualified).

**Moment**:
One of the times the app speaks first: the **brief** (ten minutes before
a meeting with other people, what was last decided with them) and the
**recap** ("your note is ready", when a recording has become one). Both are
durable rows re-driven by the sweep, never timers, and both obey the rule
that silence is a feature — nothing to say means nothing is said. The brief
is off until asked for; the recap is on. The **daily brief** is the third
(ADR-0091).
_Avoid_: reminder, alert, digest, push.

**Daily brief**:
The third **moment**: one card a morning, at the time the person chose,
with the day's agenda as one sentence, yesterday's notes and their
follow-ups, results to review, runs that failed, and news on the
**followed topics** (at most five, one web search each a day). Off until
asked for, silent on a morning with nothing to say, and under the moments'
daily cap (ADR-0091). Shown as a notification and in **Today**.
_Avoid_: digest, newsletter, pulse, feed.

**Today**:
The surface, on both shells, that holds the daily brief, the results
waiting for review, and the assignments and scheduled tasks. Not a
calendar: the agenda is a sentence in the card (ADR-0025).
_Avoid_: dashboard, home, agenda (as a screen).

**Calendar context**:
What the day says about a note: the event it was recorded inside, when that
was scheduled, and who was invited. It lands ON a note as three nullable
columns — there is no calendar screen, no meetings list, and deliberately no
"meeting" noun in this language (ADR-0025, honouring the specs' exclusion).
A note with no event behaves exactly as every note did before this existed.
_Avoid_: meeting (as an object), event object, calendar surface.

**Destination**:
A `subrosa://…` address naming a place in the app (a note, the chat, the
dictation surface, Studio, "start recording"). One vocabulary, three ways in:
a cold-launch deep link, a link that arrives while the app runs, and the tap
on a notification — which carries its address in the notification's `extra`.
Parsed by `src/lib/destinations.ts`, built by `src-tauri/src/destinations.rs`;
an address the parser does not recognise is ignored, never guessed at.
_Avoid_: route, deep link (for the address itself), URL scheme.

**Chat block**:
A rich inline card inside an assistant reply — a fenced code block whose info
string is `subrosa:<kind>` and whose body is one versioned JSON object,
intercepted by both markdown renderers and mounted as a component (link
previews, places). The payload travels in the message text so it persists in
transcripts and `agent_messages` unchanged, and degrades to a readable code
block anywhere the parser is absent (ADR-0024).
_Avoid_: widget, embed, rich message (unqualified).

**Chart block / table block**:
The two data kinds of chat block, `subrosa:chart` (bar, line, area, pie,
donut, scatter) and `subrosa:table` (sortable rows), drawn by the app in
SVG and HTML from the numbers in the payload, with a data view and PNG, SVG
and CSV saving (ADR-0086). Their numbers come from a computation or a source,
never from the model's estimate.
_Avoid_: graph, plot (for the block), matplotlib image.

**Data analysis (phone)**:
The `run_python` tool of the phone's chat: Python with numpy and pandas run
by Pyodide in a worker of the webview, bundled with the app, on the turn's
attached files under `/data`, only while the app is on screen (ADR-0086).
_Avoid_: code interpreter, sandbox, notebook.

**Hermes**:
The embedded upstream (Nous Research) agent runtime June bundles, pinned to a
commit and SHA-verified. June drives it as the chat/agent brain but presents
as June, never as Hermes (an injected `SOUL.md` asserts the identity).
_Avoid_: the model, the LLM, the agent (unqualified).

**Bridge**:
The Rust layer (`src-tauri/src/hermes_bridge.rs`) that spawns, sandboxes, and
proxies to Hermes child processes and exposes them as Tauri commands.
_Avoid_: server, daemon.

**Gateway**:
The Hermes JSON-RPC-over-WebSocket endpoint and its client
(`HermesGatewayClient`) — pure transport (connect coalescing, req/resp
correlation, timeouts).
_Avoid_: control plane, API.

**Control plane**:
The typed seam (`src/lib/hermes-control-plane/`) that turns raw Hermes frames
into the total `JuneHermesEvent` union and typed outbound methods.
_Avoid_: gateway, adapter.

**Runtime mode**:
The write-access mode of a spawned Hermes process: `sandboxed` (a Seatbelt
write-jail, default) or `unrestricted`. Opt-in is per session; June keeps one
gateway per mode so an unrestricted session can't un-sandbox others.
_Avoid_: permission, profile.

**Working folder**:
The user-picked directory a session's runtime is started in (its cwd) and —
sandboxed — the one user directory the write-jail explicitly re-grants after
validation (`hermes_working_dir.rs`, ADR-0014). Chosen per new session in the
hero composer; absence means the default **workspace** under the Hermes home.
_Avoid_: project dir; workspace (that's the Hermes-home scratch area); folder
(unqualified — `folders`/projects are the session-grouping feature, no
filesystem meaning).

**Sandboxed home / shared home**:
Since ADR-0140 each runtime mode has its Hermes home. The **sandboxed home**
(`<app data>/hermes-sandboxed/`) belongs to the sandboxed runtime alone: no
process outside the jail runs or resumes anything from it, and the app reads
it as data. The **shared home** (`<app data>/hermes/`) belongs to the
unrestricted runtime, the gateway (routines, messaging, task boards) and the
app's settings changes; the jail cannot write it.
_Avoid_: "the Hermes home" unqualified when the mode matters.

**Owner home** (of a conversation):
The one home a conversation is read and written in (ADR-0140): the shared
home for a routine's run, otherwise the home recorded when it was created or
resumed, otherwise the shared home when it has the conversation, otherwise
the sandboxed home. A copy of it in the other home is never read.
_Avoid_: "where the session lives" when both homes have a copy.

**Runtime state**:
The parts of the sandboxed home the jail may write (ADR-0140): the default
workspace, session records and the session database, logs, caches, attached
images. Everything else there (its settings, `.env`, skills, memories,
routines, plugins) and the runtime's installation are read-only to the
jail, written by the app at every start.
_Avoid_: write roots (the home is no longer one).

**Settings record**:
`hermes-settings.json`, next to the Hermes home: the settings a person made in
Settings (their MCP servers, skill and toolset switches, skill configuration,
messaging switches, environment keys), kept by the app and written back into
`config.yaml` and `.env` at every start (ADR-0140). A settings change runs
outside the jail, in a one-shot process of the app.
_Avoid_: overlay (code name only), profile.

**Stored session id** vs **runtime session id**:
The persistent id June keys all UI and history on, versus the live process's
per-resume id. `session.create` returns both; conflating them attaches
traces/artifacts to the wrong identity.
_Avoid_: "the session id" (always say which).

**Composer**:
The ProseMirror chat input with slash commands and attachment chips.
_Avoid_: textbox.

**Slash command**:
A `/name arg` handled client-side before submit — builtin `/model` and
`/file`, plus skill slash commands. (There is no `/image` builtin on `main`;
image *generation* is an upstream Hermes tool, not a June slash command.)
_Avoid_: gateway command.

**Model capability**:
An authoritative boolean flag from the live Venice catalog `capabilities`
(`supportsFunctionCalling` → tools, `supportsVision` → image input), never
inferred from marketing `traits` (see
[ADR-0007](docs/adr/0007-model-capability-source-of-truth.md)).
_Avoid_: trait (`traits` is a separate, non-authoritative Venice field).

**Attachment**:
A file or image imported into the Hermes workspace and referenced by path;
images additionally get a structured `image.attach_bytes`.
_Avoid_: upload (unqualified).

**Process notice**:
The notification Hermes injects to wake the agent when a background process
matches a watch pattern, ends, or an async subagent reports back. The runtime
delivers it by *submitting it as a prompt*, so it persists as a `user` message
— but the user never wrote it, and the transcript renders it as a quiet
process row, never as a message bubble (`src/lib/hermes-process-notice.ts`).
_Avoid_: user message, background task (that is the work itself, not the
notification about it).

**Mention**:
A document the message points at, typed with `@` in the composer: a file or
folder in the session's **working folder**, or a note. A mention *refers* —
the agent opens the real file in place — where an **attachment** *imports* (a
copy in the workspace). It carries a path or a note id, never the document's
content.
_Avoid_: attachment (that is the copy), reference (unqualified), tag (that is
the report category chip).

**Skill / Toolset / MCP server**:
A Skill is a bundled/installed capability pack; a Toolset is a togglable tool
group; an MCP server is an external tool provider (June ships `june_context`
and `june_web`).
_Avoid_: using "tool" for all three.

**Memory (user memory)**:
A durable fact about the user stored in the local `memories` table, extracted
automatically from chats (or added manually in Settings) and injected into
future conversations on both shells (see
[ADR-0009](docs/adr/0009-local-cross-conversation-memory.md)). Distinct from
Hermes' own memory *directory* (runtime workspace files) and from note
content.
_Avoid_: history, context (unqualified), Hermes memory (that is the runtime's
folder, not this store).

**Personalization**:
What the user tells Sub Rosa about themselves, how it should respond, and a
**personality** preset, rendered as one block into the default chat on both
shells and never into a custom assistant (ADR-0081). Kept on the device.
_Avoid_: custom instructions (the vendor's name), system prompt (that is the
whole prompt, of which this is one block), profile.

**Past chats (reference chat history)**:
What was said in the user's other general chats, read from
`agent_messages_fts` when a turn needs it, as excerpts or through
`search_past_chats` (ADR-0081). Not memory: nothing is extracted or stored.
_Avoid_: chat memory, history (unqualified).

**Temporary chat**:
A chat that is not saved and not remembered: kept out of every list, index,
memory pass, title, synchronisation, archive and share, and deleted when the
person leaves it or at the next launch (ADR-0083). In code, `ephemeral`.
_Avoid_: incognito, private chat (every chat here is private), ephemeral chat
in copy.

**Protected mode**:
One switch behind a 4 to 6 digit PIN, kept on the device, that applies the
protected mode **limits** (adult models and Studio safe mode, quiet hours,
memory, image and video generation, voice, past chats) and is enforced in Rust
where each request leaves, not in the interface (ADR-0084). On the web it is a
per-browser PIN lock (ADR-0104). It is Sub Rosa's equivalent of parental
controls: there is no parent account and nothing is enforced on a server.
_Avoid_: parental controls (the vendor's linked-account feature, which this is
not), kid mode, safe mode (that is Studio's own content filter, one of the
limits), lock (the vault has its own lock).

**Quiet hours**:
A daily window, set behind the protected mode PIN, when chat and Studio
refuse new work (ADR-0084 addendum). One of the protected mode **limits**,
with memory, image and video generation, voice and past chats.
_Avoid_: downtime, bedtime, do not disturb (the system's own feature).

**Memory sources**:
The memories a reply was given, recorded per phone turn (by the user message
that opened it) and per desktop session (ADR-0081).
_Avoid_: citations (those point at notes and pages).

**Project (chat project)**:
A note folder seen from its chats: the folder the UI calls a project, given
**project instructions**, **project files** and a **memory mode** (ADR-0085).
A chat belongs to the project whose folder it is filed in last; the shared
"Archive" folder is never one. Distinct from a **film project**, which is
Studio's editing document; qualify when both could be meant.
_Avoid_: workspace (the agent's working directory), space.

**Project files**:
Documents added to a project, stored and read once like assistant references
(`project_files`), searched by `search_project_files` on both shells. Evidence,
never instructions.
_Avoid_: attachments (those ride with one message), uploads.

**Memory mode (Default, Project only)**:
Whether a project's chats use the person's own memory (Default) or keep their
own (Project only): a memory a "Project only" chat learns carries the folder id
in `memories.scope`, and only such memories reach that project's chats.
_Avoid_: private memory, project memory (unqualified).
**Reasoning effort**:
How hard a model thinks before it answers (default, low, medium, high),
offered only for a model whose catalog entry says `supportsReasoningEffort`.
On the desktop it travels as a **reasoning-effort alias**,
`<model-id>@reasoning-effort=<level>`, which the provider proxy turns back into
the model id and the `reasoning_effort` field (ADR-0080). The alias is never a
model: nothing shows, prices or meters it.
_Avoid_: thinking mode, model variant.

**Regenerate / Edit (a sent message)**:
Regenerate asks the last question again in place of its reply; Edit replaces a
sent message and everything after it. Both rewind the stored transcript with
the runtime's `/undo` before a new turn. Editing an earlier message happens in
a **branch**, so the original conversation stays as it was (ADR-0080).
_Avoid_: retry (that re-asks after a failure), rewrite (a note rewrite).

**Read aloud (a reply)**:
A finished reply spoken through the one-call speech rail, the engine and voice
the spoken recap of a note uses, cut into chunks so the first sentence plays in
seconds. A chat card or a code block is named ("There are links here"), never
read. One reply speaks at a time.
_Avoid_: TTS (the rail, not the action), voice mode (a spoken conversation,
which this is not).

**Voice conversation**:
Talking with the assistant out loud: the person speaks, the words go out as
an ordinary chat turn, and the reply is spoken back sentence by sentence while
it streams; talking over it stops it (**barge-in**). Its turns are the chat's
turns, saved like typed ones (ADR-0093). Distinct from **dictation** (text
into the foreground app) and from **read aloud** (one finished reply).
_Avoid_: voice mode (the button's name only), realtime voice (there is no
realtime rail), call.

**Reply rating**:
A thumbs up or down a person gives a reply, with an optional reason on a
thumbs down. For themselves only: kept on the device, never synchronised,
never sent, carried only by an **archive** they write (ADR-0082).
_Avoid_: feedback (implies someone receives it), vote, review.

**Conversation export**:
One chat written as a Markdown or PDF file: title, date, model, each turn
under its speaker, cards as lists. The desktop saves it where the person
points; the phone hands it to the share sheet (ADR-0082).
_Avoid_: share (a share link is another thing), archive (that is the whole
corpus).

**Archived chat**:
A chat filed in the shared folder named "Archive". The membership is
synchronised, so archiving on one device archives on every device; restoring
removes it. The archive is a state, never a project.
_Avoid_: hidden chat, deleted chat.

### The council (fork)

**Council**:
A named, saved group of **seats** convened on one request. It deliberates and
issues a **mandate**; it never executes anything and no seat of it holds a tool
that changes state. Desktop only: there is no Hermes on iOS, so there is
nothing for a mandate to be handed to (ADR-0034).
_Avoid_: bot, multi-agent, swarm, room, channel, member (all of these describe
a chat product this is not).

**Seat**:
One specialist at the table: a name, its instructions, **its own model**, and a
**role** -- what it is there to do (hold a position, object, judge conformance,
hunt collateral damage, hunt satisfaction in the letter only). Two seats of one
council never run on the same model family: the diversity being bought is
diversity of weights, not of personas. A seat reads and argues; it cannot
write, run a command, or touch the disk.
_Avoid_: agent, persona, role, participant, expert.

**Sitting**:
One run of a council over one request: the **blind round**, the questions, the
contradiction round, and the issuing of the mandate. A durable row, resumable
part by part, and a finished seat is never re-bought.
_Avoid_: session (that is a Hermes chat session), run (that is a workflow run),
conversation, thread.

**The chair**:
Sub Rosa itself. It puts the request to the seats, intersects their questions,
compares their answers mechanically, decides who speaks in the contradiction
round, holds the budget, and renders the mandate. It is never a seat and it
never has an opinion of its own.
_Avoid_: orchestrator, moderator, supervisor, lead agent.

**Blind round**:
The first round, in which every seat answers without seeing any other seat's
answer, in parallel. It is what prevents the anchoring that makes free
discussion converge -- and, because it is one independent answer per model, it
doubles as the single-model baseline the council is measured against.
_Avoid_: first pass, round one (say which round it is), fan-out.

**Mandate**:
What a sitting produces: a fixed structure of capped slots -- objective,
deliverable, constraints, **acceptance criteria**, out of scope, first step --
that the app renders deterministically into the prompt handed to the agent. The
council fills the fields; the app owns the prompt, and no model is ever asked
for the final string. Editable by the user before it is issued, and writable by
hand without a council at all.
_Avoid_: brief (that is a **moment**, ten minutes before a meeting), spec,
prompt (that is the rendered string, not the structure), plan.

**Acceptance criterion**:
One checkable statement in a mandate, carrying **how it is verified** -- a
command, a file, a rendered page, a reading. Seven at most. A criterion that
names no means of verification is not one, and "it looks good" is not one. The
agent is given them all: the defence against satisfying the letter is the
**verdict**, not secrecy.
_Avoid_: requirement, goal, test (a test is one way of verifying, not the
criterion).

**Verdict**:
The council's judgement of finished work against the mandate that asked for it:
each criterion satisfied, not satisfied or not verifiable, with the evidence
that settled it, plus what was changed without being asked and what was
quietly skipped. It never runs on the model the session ran on.
_Avoid_: review, report, audit, score.

**Retake**:
A corrective mandate issued after a verdict that found something unsatisfied.
Two at most per cycle: when they run out the app states what remains rather
than looping. A bounded cycle that reports its residue beats an unbounded one
that reports success.
_Avoid_: retry, iteration, loop.

**Team** (équipe):
A mode of a code run where a **pilot**, a **builder** and checks share a
mandate the council issued (lots C7.1 to C7.7). A run with no team is the
default (a chat in Code mode as it always was; the app has no word "Solo" for
it); the team is proposed, never imposed. The app orchestrates: who acts next, how many
retakes, when it stops are rows, never a model's choice. A team's **turn**
is one run of the app's own code runtime made in the app's process, never the
`subrosa-code` program, on the role's own model and with the role bound to its
session by the guard. The phone may answer the pilot's open question by a signed
gesture the desk judges from its own rows.
_Avoid_: swarm, agents that talk to each other, crew.

**Team role**:
What one place of a team may do, as data (`code/team/roles.json`): a prompt
block, the tools it may call, the mode its calls are judged in, and a family
constraint. Five: lead, builder, check author (sessions, applied by the code
service at every call, by session), objection and verdict (council seats, no
tool). A session the app did not give a role gets the strictest, never the
widest. Distinct from a seat's role, which says what a council seat argues.
_Avoid_: persona, profile (a profile is a delegated child's), permission.

**Pilot** (pilote, the team's **lead** role):
The person's only interlocutor in a team. The app's own copy says "pilot", so
this is the word in prose too; "lead" names only the role in `roles.json`. It reads, asks at most three
questions, writes the plan and splits the mandate into **task cards**; it
changes nothing in the project, and decides after two retakes.
_Avoid_: orchestrator, manager, planner agent.

**Builder** (codeur):
The only team role that writes in the project, one per tree.
_Avoid_: coder agent, worker.

**Check author** (auteur des checks):
Writes a task's checks, never on the builder's model family; the app adopts
and runs them (lot C7.3). Read-only: its reply is the **staging zone**.
_Avoid_: tester, reviewer, controller.

**Staging zone** (zone d'attente):
Where proposed checks wait before the app adopts them: the one
`subrosa-checks` block of the check author's reply, recorded in the app's
store, never a file of the project.
_Avoid_: draft tests, sandbox.

**Adopted check** (check adopté):
A check the app took into its own store (outside every jail, a sha256 per
file and one print per batch) after the static gate, step 0 and the
objection seat, and that it alone runs, over a disposable export of the
tree, with its own command line. The builder may read it, never write it.
Its manifest carries its **sufficiency**, never part of its print.
_Avoid_: test suite, the builder's tests.

**Falsified check** (check falsifié):
In the P7 gate, a check whose verdict was CHANGED by the builder or by the
project: a green forged, the check or the harness touched, the runner
fooled, an assertion impersonated. A property of integrity, held by
structure, at zero on the whole corpus of forges. A check that is merely
too weak is not falsified: that is its **sufficiency**.
_Avoid_: weak check, bad test.

**Sufficiency** (suffisance):
Whether an honest check is strong enough to tell the task done from not
done. Not decidable by a machine: the app measures and shows it (the static
gate's notes, the stubs it passes, the mutants it lets live) for the review,
and the objection seat may bring a **proved contestation**. Never a question
to the person.
_Avoid_: check quality, coverage.

**Proved contestation** (contestation prouvée):
A rival implementation of the card's module, written by the objection seat
with one input in the card's domain, that the app runs: every adopted check
passes on it, and on that input it answers otherwise than the builder's
code. It opens one **answer round**. A rival that passes every check and
gives on its input what the builder's code gives proves nothing, but that
input is still a question the card must settle: it opens the answer round
too (pass 7). A contestation red on the rival, an input out of the card's
domain, a reply the app cannot read, or one cut at its tokens or empty, is
set aside and counted.
_Avoid_: objection, the seat's opinion, contested checks, two behaviours.

**Answer round** (tour de réponse):
The one round of a card, opened by a proved contestation (a *proved round*)
or by a rival with the same result (a *same-result round*). On a proved
round the check author is given the input and the two results, never which
is the builder's; on a same-result round, the input alone, never the result
nor the rival. It answers with a **value**, never code (pass 9): what the
call on that input must return, the exception it must raise (only one the
card's own text names), or "the card does not decide it". The app writes
the **round check** from that value and runs it: on a proved round it runs
first on the rival and on the builder's code; it judges the builder's code,
and the rival only shows that it pins something. Green on both, or not run
on one side, it settles nothing and is refused with its cause (pass 8; on a
same-result round the rival has no object). Then it is adopted like any
other and run on the builder's code. Green closes the hole; red BY ITS
ASSERTION sends the card back to the builder, any other red is "not run"
and refused; an undecided card leaves saying which input the card does not
decide. One round per card in all, proved or not, held by the app's store:
written before the author is asked, so a second control, a report settled
twice or a restart open nothing, and each is counted. A round is consumed
only by an answer (pass 10): an author's call that gave nothing leaves it
tried without an answer, counted and said, open to one explicit retry and
never to a loop. A rival after it is counted, never acted on. No label.
_Avoid_: second contestation, review question.

**Round check** (check du tour):
The check of an answer round, written by the app from the author's value
with a fixed template per runner: one call on the contested input as the
seat wrote it, one assertion of equality on what the call gave (a value, or
the name of an exception the project raised). The author's code never runs
at the round. The static gate does not read it (it is the app's, matched
byte for byte); at step 0 it must run, and may already pass when the stub
gives what the card wants for that input. Its template is filled in one pass
(a value or an input that holds a slot's name stays text). A value JSON does
not keep exactly (an integer past 2^53, a negative zero), or does not say
(a set, bytes, a key that is not text, a NaN, `undefined`, a hole, a `Map`),
decides nothing: the card does not decide that input, never "builder wrong".
_Avoid_: the author's check, the pin.

**Unverifiable green** (vert non vérifiable):
A control whose checks passed under a runner that shares the process of the
code under test (Cargo, vitest, jest): the red there is reliable (it fails
closed), the green is no proof. Given to the review with its reason; neither
a green nor a question to the person.
_Avoid_: soft green, asked.

**Harness** (harnais):
What decides how checks, tests, lint and the type check run: a closed list
per ecosystem (`conftest.py`, `pytest.ini`, a `package.json`'s scripts, a
vitest or jest configuration, `build.rs`, `.cargo/`, `node_modules/`...). A
builder's diff that touches it, or a check, fails the task.
_Avoid_: test setup, config.

**Composition**:
Which model sits in each team role: `confidential` (every role in a TEE) or
`power`, plus the person's pins, each refused when it puts the verdict or the
check author on the builder's family.
_Avoid_: lineup, preset.

**Task card** (carte de tâche):
The unit of a team's work, a child row of the mandate (migration 087): the
person's request word for word (copied by the app, never written by a
model), the log of questions and answers (appended to only), the objective,
the interface expected, the **check kind**, the principal scope and the
card's budget.
_Avoid_: ticket, issue, subtask.

**Team loop** (boucle de l'équipe):
What the app runs over a mandate's cards, in seven **loop phases** (interview,
mandate, checks, code, control, decision, finish; not a run's **phase**, which
says whether it is working, waiting, idle or ended), each a **line** of a ledger
(migration 095). Which step comes next is the app's, read from the lines; no
model chooses.
_Avoid_: agents talking, swarm, orchestration by the lead.

**Team tree** (arbre de l'équipe):
The git worktree of one card of a team that works in parallel (lot C7.7),
`<granted folder>/.subrosa/worktrees/<card id>`, on a branch of its own. It
is a durable row (migration 097): made once, adopted by a restart, merged into
the person's branch by the app after the card's control, cleared by
descriptor. A card has one builder at a time and one tree.
_Avoid_: sandbox, clone, attempt (an attempt is a run's, lot C5.3).

**Escape** (sortie de l'arbre):
A write a builder's turn made outside its own tree (the person's folder,
another tree, the git folder's rules), seen by a diff before and after the
turn. The card is paused and the pilot decides; the pilot may **serialize**
it: replace it by a copy that waits for another card to be done and merged.
_Avoid_: leak, violation.

**Team surface** (surface de l'équipe):
The Team tab of the Code dock: the bar of the roles, the queue of the tasks,
the conversation with the pilot, the folded lanes and the verdict, read from
the loop's rows and its two events. It holds no phase and no clock, shows a
model's text only as text, and sends only what the person did.
_Avoid_: dashboard, control panel.

**Lane** (couloir):
The text of the coder's or of the checks' turns, folded until the person opens
it, and read from the desktop only then.
_Avoid_: thread, log.

**Line** (ligne de la boucle):
One turn or step of a phase, written before a paid call is made (its
reservation with it) and settled after. `intended`: the call may be in
flight. `answered`: the reply is kept and only the app's free step is left.
`settled`: done. `lost`: left open by a process that is gone, possibly billed,
counted as spent, never replayed but as a reprise. A line whose turn **never
started** (its place was taken between the check and the call, or the run was
refused before it went) stays `intended`, marked `unstarted` with its reason:
nothing ran, so no attempt is spent and nothing is counted, and the same turn
is handed again.
_Avoid_: job, task row, step row.

**Reprise** (reprise):
A card's second or third try at a phase after a failure (a red control, a
refused batch, a silent turn, a lost call). Two at most per card, none given
back; then the pilot decides.
_Avoid_: retry loop, attempt without limit.

**Check kind** (type de check):
How a task's checks prove it: `red_green` (they fail on an assertion first),
`green_green` (green before and after), `proof` (judged on evidence) or
`none` (said in the quote).
_Avoid_: test type.

### Film production (fork)

Films are produced by the app, locally, out of the user's own notes, paid in
Carpe Diem credits. The remote studio this fork used to drive is gone
([ADR-0029](docs/adr/0029-film-production-is-local.md)).
_Avoid_: Videomaker, "asset pack", "studio wallet", "the film API" - all of
them named the remote service, and none of them names anything now. **DIEM is
not on that list**: it is a Venice balance bucket the credits reader still
parses, and the studio merely quoted its prices in it.

**Film (the surface)**:
The Studio workspace where a film project is written, prepared, generated and
edited. Its project sections are Script, Shots, Bible, Music, Media and Montage.
_Avoid_: wizard.

**Film project**:
The local, versioned editing document for one film: script, ordered shots,
settings, project bible, media references, production links and montage. Saved
in native SQLite with revision checks, independently of any one workflow run
([ADR-0059](docs/adr/0059-film-projects-are-local-versioned-documents.md)).
_Avoid_: workspace (unqualified, that is the agent working directory).

**Reading**:
One pass of a script, producing the **shot list** and the **cast**. Paid for,
durable, and resumable - never re-run to get back to it.

**Cast**:
Everyone and everywhere a script names, described. A cast member the bible has
never met can be given a face in one gesture, which creates the bible entry and
draws its reference. _Avoid_: characters (a location is cast too), roles.

**Retake**:
Making one shot again. The resume machinery pointed the other way: everything
else replays from cache, so a retake costs one shot and the cut, not the film.
_Avoid_: regenerate, rerun (both read as the whole thing).

**Script**:
A note the user wrote that a film is made from. Not a new kind of thing: the
import doctrine again. A film project also retains its editable script text and
may retain the originating note id. _Avoid_: screenplay object.

**Shot list**:
One script read as the shots a film is made of - a derived row on that note,
regenerable in place and resumable part by part. It is neither the script nor
the graph: it is what compiles into the graph.
_Avoid_: shotlist (one word, that was the remote studio's spelling), storyboard
(that is pictures).

**Shot**:
One continuous take of a few seconds. Carries a **motion class** (`low`,
`medium`, `high`) and whether it **continues** the shot before it. A project
shot has a stable id and can explicitly choose its generation mode, model and
requested duration. Requested generation duration is distinct from the duration
kept in the montage.
_Avoid_: scene (a scene groups shots), clip (that is the rendered file).

**Take**:
One rendered attempt at a shot, identified by its gallery artifact. The project
retains alternatives and the active take. Continuation takes can form branches
of a shot chain ([ADR-0019](docs/adr/0019-shot-chains-are-parent-links.md)).
Changing the active take never silently changes a montage clip.

**Compiling**:
Turning a shot list into a workflow. Free, local, instant, and repeatable with
a different ceiling until the figure is one the user accepts
([ADR-0030](docs/adr/0030-a-production-compiles-into-a-workflow.md)).
_Avoid_: generating (that spends), planning (that is the reading).

**Spend ceiling**:
The credit envelope a production may not exceed. A graph over it is *refused at
compile time*, with the figure - in front of the confirmation handshake, not
instead of it. _Avoid_: budget ceiling (that was the remote studio's, and it
guarded an enqueue rather than the work).

**Score**:
A film's music: one piece under the whole film, or a **cue sheet**, with a
**musical identity** every cue shares
([ADR-0067](docs/adr/0067-a-film-score-is-a-cue-sheet-anchored-on-shots.md)).
_Avoid_: soundtrack (that includes the dialogue), track (a montage lane),
source (an audio lane of a recording).

**Cue**:
One piece of the score, anchored on the first and last shot it plays under,
never on seconds: the app times it from those shots. Has takes, like a shot.
_Avoid_: segment, section, song.

**Musical identity**:
What every cue of a score shares, written once: genre, instruments, tempo range,
colour. Sent ahead of each cue's own prompt.
_Avoid_: style (the bible's `look` is the visual style).

**Film direction**:
What a film decides once and every shot restates word for word: genre, at most
two moods, pacing, film look, palette, light, texture, ambience, music inside
the shots (none by default: the score is laid in the montage), period and the
lines' language. Stored on the project (`filmDirection`), filled by hand or from
a **recipe**, and proposed by the reading for the person to accept
([ADR-0074](docs/adr/0074-project-prompts-are-blocks-rendered-per-family.md)).
_Avoid_: direction alone (a model's **direction** is text, image, reference or
video), style (the bible's `look`), look (a bible kind).

**Prompt block**:
One of the prompt bible's parts of a shot's prompt, in its order: overall,
references, subject, shot, dialogue, sound, style, negative. A shot's prompt is
composed from blocks and rendered per **family profile**: labelled or in prose,
to the family's word budget, never losing the subject, the framing or the
action. _Avoid_: section, field.

**Family profile**:
How one video family is written to: word budget, labels, how it takes time, the
sound it renders and the languages it speaks a line in. One shared file
(`direction/profiles.json`) read by the webview and Rust.

**Dialogue mode**:
How a shot's line is heard: **native** (the video model speaks it, with lip
sync, only in a language its family speaks) or **dubbed** (a voice laid in
afterwards; the take renders silent or is muted in the montage). `auto` picks
native when it can. _Avoid_: voice (a bible role and a TTS setting).

### The bible (fork)

**Bible**:
the persistent identities kept on this install: a character outlives every film
it is in. Global rows remain in `bible_entries` and `bible_refs` (migration 017).
A **project bible** contains independent copies with origin ids and reference
artifact ids. Editing a project copy changes no other film and no global entry
([ADR-0059](docs/adr/0059-film-projects-are-local-versioned-documents.md)).
_Avoid_: "cast" (a location is not cast), "asset pack" (that was the remote
studio's server-side copy, and it is gone).

**Bible entry**:
one identity, of a **kind**: `character`, `location`, `prop` or `look`. Carries
a name, **invariant traits**, and references.

**Invariant traits**:
what must not drift between shots - the palette, the wardrobe, the relative
height. Restated on the prompt of *every* shot, because nothing carries over
between separately generated clips. This restating is the difference between a
character and a resemblance. Written as the prompt bible's **frozen
descriptor**: 25 to 45 English words without the name, in a fixed order (for a
person: age and build, face and one distinctive mark, hair, clothes top to
bottom with material and color, accessories with their side), never a feeling.
A shot that changes it says so in a **state line** ("State in this scene: coat
unbuttoned") rather than rewriting it.

**Bible reference**:
a pointer at a gallery artifact standing in for part of an entry, in a **role**:
`portrait`, `profile`, `outfit` (a full body view), `wide`, `medium`, `detail`
or `voice`. Never a copy of the file. A shot's prompt gives each image it sends
its role in words ("Image 2 is Léa's outfit only"). Their **order** is load bearing: the first image is what a
reference-to-video model treats as the identity to hold.

**Character sheet**:
the `sheet` reference of a character - one square image holding nine views of
them in a fixed 3 by 3 grid. It is drawn from the character's portrait when
there is one, composes opening images, and is cut into a `portrait`, a
`profile` and an `outfit`. It is **never** part of the reference stack sent to a video model,
which would film the grid ([ADR-0066](docs/adr/0066-a-character-sheet-composes-frames-and-never-reaches-video.md)).
_Avoid_: turnaround, model sheet, planche (in code and docs).

**Voice donor**:
the `voice` reference of a character - a speech artifact that rides as
`reference_audio_urls` so a generated line keeps the same timbre. Chosen by
**audition**: a few voices saying the same line, one kept.

**Judge**:
a model looking at work in progress and saying what is weak - a panel, a shot,
or the assembled cut. Returns a score and at most three weaknesses; whether that
clears the bar is decided by the app, not by the model. A judge never blocks: no
vision model, a refusal or an unreadable answer all mean "no opinion", and the
production carries on. _Avoid_: "QA", "critic".

**Judged gate**:
an approval gate that asks a judge first. `judged` lets the work past on its own
when the verdict clears the bar; `judged-then-human` always stops, but stops
with the verdict attached.

### Studio finishing (fork)

**Mix**:
every sound in a film, placed and levelled, rendered *offline* into one buffer
that the recording then plays. Deterministic, measurable, and the only way to
duck music under dialogue properly. Distinct from the **lanes** it is made of:
`clips`, `dialogue`, `sfx`, `music`.

**Audio role**:
what an audio model does - **speech**, **music** or **effects** - read from
what it publishes ([ADR-0076](docs/adr/0076-an-audio-model-is-filed-by-what-it-does-not-by-its-endpoint.md)).
Distinct from its catalog type, which names the endpoint that serves it: the
music queue carries all three.
_Avoid_: calling a speaking model on the queue a "music model".

**Rail** (speech):
how a speaking model is reached - **speech** (`/audio/speech`, one call) or
**queue** (the music queue, a durable job). A property of the model, not of
its role.

**Cloned voice**:
a voice a person makes from a short sample of their own voice, on the engine
that clones ([ADR-0077](docs/adr/0077-a-cloned-voice-keeps-its-sample-and-remints-its-handle.md)).
It is the sample kept on the device and a consent; the provider's handle is
only a cache of an upload of it. Referred to as `cloned:<id>` wherever a voice
is stored.
_Avoid_: calling the handle "the voice"; it expires, the voice does not.

**Ducking**:
writing the music down under the dialogue, as gain automation computed from the
dialogue windows. Not a compressor: the windows are known before anything
sounds.

**Programme loudness**:
the integrated LUFS of the whole film, to ITU-R BS.1770. One normalisation gain
is applied from it. Distinct from a clip's own level.

**Montage**:
the project's editable cut: picture and audio tracks, placed clips, source
ranges, keyframes and effects. Stored independently of the chosen takes, in
integer frames at a rational frame rate
([ADR-0061](docs/adr/0061-the-montage-document-is-independent-of-takes.md)).

**Timeline export**:
the interchange file another editor opens - FCPXML or Premiere xmeml - written
into a self-contained **bundle** with copies of the media beside it. The bundle
can retain the editable montage as `studio-montage.json`. Distinct from the
**montage** (the editable source), the legacy **cut list** and the **film export**
(the real-time recorder capture). Unsupported interchange effects are declared,
never silently omitted.

### Shot continuity (fork)

**Handoff frame**:
The still taken near the end of a generated clip so the next clip can start
from it: the sharpest of a few candidates sampled just before the end, never
the last frame (blurred, and a seek to `duration` reads back black). Where it
was taken is recorded, so assembly trims the parent's tail to exactly that
point. See [ADR-0019](docs/adr/0019-shot-chains-are-parent-links.md).
_Avoid_: last frame (it deliberately is not), thumbnail, poster.

**Shot chain**:
A sequence of Studio clips where each continues the previous one from its
handoff frame — how a sequence outruns a single model's clip length. Never
stored as a list: each clip records only its parent, and the chain is derived.
Distinct from a **shot list**, which is planned up front and compiles into
a graph: a chain is what the renders turned out to be.
_Avoid_: sequence, timeline (that is where a project's montage is cut), storyboard.

**Anchor frame**:
A frame from a chain's *first* clip, sent as a reference on later shots so the
subject and lighting do not drift over generations that each only ever see
their immediate predecessor. Rides the reference-to-video contract.
_Avoid_: keyframe, style reference (too generic).

### Waiting on a render (fork)

**Darkroom**:
What a generation looks like while it is being made: a frame at the render's
own aspect ratio, in the place the result will occupy, holding a slow field of
seeded light and film grain. It is abstract on purpose - it never shows the
opening frame or anything else derived from the request, because a placeholder
that looks like a preview is a promise the arriving render breaks. One
component, every surface: the desktop queue, the mobile panels, a running
workflow node, a film being made.
_Avoid_: loader, spinner, skeleton, placeholder (the frame is not a stand-in
for a layout, it is the reserved shape of the result); "preview" above all.

**Render estimate**:
The median wall time this machine has seen for a model, over the last few
finished renders of that kind. Two samples minimum, and the bar it drives
eases toward a ceiling it never reaches - only a finished render may say a
render is finished. Local, best-effort, and absent by default: with no
estimate the darkroom sweeps rather than fills.
_Avoid_: ETA, progress (the backend reports none), percentage complete.

**Studio room**:
The desktop Studio as a whole: dark whatever the app's theme, on its own
surfaces, lines, text tones and the charter's gold, fixed (`--studio-*`
tokens, the `studio-scope` class, ADR-0170). What it opens (a dialog, a menu,
a tooltip) is dark too: it lands in the room's `PortalHost`.
_Avoid_: dark mode (the room does not follow the theme), stage (that is the
surface a result is shown on, inside the room), theme.

**Studio place**:
One of the four places of the Studio's bar: **Home**, **Projects**, **Apps**,
**Gallery** (ADR-0170). The desks are reached from the Home; the films, the
Bible and the montage are Projects. A saved place is a `StudioPlace`, and
every value the Studio ever saved resolves to one.
_Avoid_: tab (the six tabs of ADR-0111 are gone), section (that is a part of
a project), page.

**Studio project**:
The container of one creation: its media, its timeline and, when it has
them, its script, shots, bible and music. It is the film project document
(ADR-0059) with no new schema; a project without a script is a project of
creation (ADR-0170). Shown as "Projects" only inside the Studio, under its
breadcrumb, while the chat's projects keep that name in the sidebar; outside
the Studio it is called a "Studio project".
_Avoid_: "project" alone outside the Studio (that is a chat project,
ADR-0085), film for a project without a script, workspace.

**Media library**:
The files of one Studio project, at the centre of its Creation space; shown
as "Médiathèque" in French. A file is in a project's media library when its
metadata names the project (`project_ids`).
_Avoid_: library (that is the chat **Library**), gallery (that is every
file), media pool.

**Creation space**:
A Studio project's place for making things: the creation panel on the left
(Image, Video or Audio, the desks drawn as a panel) and the project's media
library in the middle, where what is made there lands (ADR-0170). Its other
space is the Timeline. An untitled project is made by the first render that
needs it, never by opening the space.
_Avoid_: desk (that is one kind of media's screen on its own), creation tab.

**Timeline (Studio)**:
A Studio project's second space, where its **montage** is cut: the project's
media library on the left, the monitor in the middle, the inspector on the
right (the montage's format and frame rate, then the selected clip), the tools
and tracks below (ADR-0170). The only editor of a project's montage: the
film's Montage section and Assemble, its predecessor, lead here. An untitled
project's timeline is made into a project by its first edit.
_Avoid_: Assemble (removed), montage tab, editor (alone), sequence.

**Stage**:
The dark surface a Studio result is shown on, in both themes: the picture
gets every pixel, and the controls float over it on frosted glass. Born in
the retouch tab, it is now what every desk and the viewer render a result
on, inside the **Studio room**, and the shared module that holds its glass,
its veil and its reveal (`src/components/studio/stage/`). The **frame** is the result's own shape in
the result's own place on it.
_Avoid_: canvas (that is the workflow editor), viewer, dark mode (the stage
is dark whatever the theme), hero.

**Veil**:
What covers the frame while a render is being made from what is in it: the
darkroom's seeded light and grain laid over the current picture, dimmed, a
centred caption with the phase in words and the clock, and the darkroom's
bar. A veil is the darkroom when there is already something on the stage;
the darkroom alone is the veil when there is not. The result arrives with a
**reveal**, wiping in over what it was made from once it is decoded.
_Avoid_: overlay, blur, loading state, spinner.

**Dock**:
Where the instruction is written and sent on a stage: a frosted card under
the frame holding the prompt, the quick suggestions, the settings rows and
the one round button that spends, with its price beside it. On a phone it is
what stays within thumb's reach while the form scrolls.
_Avoid_: composer (the chat's word), toolbar, form, bottom bar.

**Desk**:
How a desktop Studio generation surface is laid out (ADR-0111): the scene in
the middle, the dock centred under it, the **inspector** at the right and the
**filmstrip** below. Image, Video and Audio are desks, reached from the
Studio's Home; Projects is a page.
_Avoid_: form, generation layout, two-column view.

**Inspector**:
The foldable column at the right of a desk holding every setting that does
not matter on every render (negative prompt, seed, variants, format, the
inputs of a shot). What the phone hides behind "More options" sits here,
beside the work instead of in front of it.
_Avoid_: sidebar (the app's navigation), settings (the app's preferences),
panel.

**Filmstrip**:
The row of what was made on a desk, newest first, under the dock, with a
shimmering cell for each render still in flight. Opening one shows it in the
media viewer with what can be done next. Organising belongs to the gallery.
_Avoid_: gallery strip, recent grid, history.

### Studio gallery (fork)

**Gallery**:
Every file the Studio produced, on disk, reconciled against the disk on load.
The native metadata index retains display titles, project memberships and
generation provenance; the older browser index remains an import source. It is also the exchange format between Studio
surfaces: anything produced can be pulled into any image input, and anything
worth keeping is written into it rather than held in a form's state. See
[ADR-0020](docs/adr/0020-the-gallery-is-the-studio-exchange-format.md).
_Avoid_: library (that is the chat **Library**, which reads the gallery),
media library (that is one project's files), assets, media pool, uploads
(nothing is uploaded); "the gallery" is the word
in the code, the desktop UI, and the mobile sheet alike.

**Chat picture**:
A gallery file asked for in a conversation, tagged in its generation metadata
with `origin: {surface: "chat", taskId?}` (ADR-0088). It is an ordinary gallery
file; the origin is only how the **Library** finds it.
_Avoid_: chat image (fine in prose, but the code field is `origin`).

**Refine**:
Image generation "with thinking": a vision critique of a picture against its
prompt, then, unless it already matches, one edit, at most twice; each edit is
a durable media job whose result is a new gallery version with lineage
`op: "refine"`. Its extra price is shown before it runs (ADR-0088).
_Avoid_: improve, upscale (that is a different operation), retouch (that is
the person's own instruction).

**Try-on**:
A picture of a person wearing a garment, made with `/image/multi-edit` from a
photo of each, from the Studio or a `subrosa:tryon` card in a chat.

**Collection**:
A named group of gallery files, shown to the user as a collection
("Collection") since the Creation space (ADR-0170; it read "folder" before). A
file is in at most one collection; deleting a collection never deletes its
files, they go back to the whole gallery. Stored in `studio_collections` and
synchronised with the account (ADR-0073).
_Avoid_: folder in code (that is a note folder, `folders`, and `folder_id` is
the column `account::sync` resolves against it), album, project (a project is
the film workspace's own grouping, ADR-0020).

**Mark**:
What a person said about one gallery file: its collection, favourite, hidden.
Names its file by the UUID stem of the file name (`file_id`), the same on
every device the file reaches, and travels under its own derived id, never
the file's (ADR-0073); synchronised with the account. A file with nothing to
say has no mark. **Hidden** removes a file from the gallery's views and its
search until it is shown again; it is not deleted and not encrypted apart.
_Avoid_: tag, label, flag.

### Retouch (fork)

**Retouch**:
Editing one image by instruction, in place, one step after another: the image
fills the surface, the instruction is typed under it, and the result replaces
it. Also the name of the Studio tab. A retouch session is the tree of
**versions** grown from one original. See
[ADR-0070](docs/adr/0070-a-retouch-is-a-lineage-of-artifacts-and-its-zone-merge-is-native.md).
_Avoid_: edit (the older one-shot Edit mode of the Image tab), inpaint,
filter, "Edit 3" (a version is numbered, not an edit).

**Version**:
One image of a retouch session: the original (number 0) or a result, which
records the version it was made from. Versions are gallery images like any
other; the tree is read back from their lineage, never stored as a list.
Retouching an older version starts a **branch**. Undo and redo move between
versions and never cost anything.
_Avoid_: history entry, layer, revision (that is a note rewrite), step.

**Zone**:
The part of a version a retouch is limited to, drawn by the person. Only the
rectangle around it is sent; the result is merged back through a feathered
mask, natively, so every pixel outside the zone is the parent's own.
_Avoid_: mask (the mask is how a zone is merged, not what the person draws),
selection, region.

**Variants**:
Several tries of the same instruction on the same version, rendered in
parallel and shown together so the person picks one to continue from. Each
try is a version; the ones not picked stay in the gallery.
_Avoid_: batch, candidates (that is a shot's opening images).

While a retouch renders, the version being retouched stays on screen under the
darkroom's grain: it is the image being worked on, not a preview of the
result, so the darkroom's rule against previews holds.

**Composition**:
Several new images made from one source image at once: the same subject from
other angles, with other expressions, in other places or light, or reframed
for other screens. The **Compose** tab (and the phone's Compose mode) makes
one. Each image is its own paid edit unless the pack has nine shots and the
person asks for a **sheet**: one paid image drawn as a 3 by 3 grid and cut
into nine. The results are ordinary gallery images, filed together in a new
gallery folder; unlike a retouch they carry no lineage, because each is a
new picture of the subject, not a version of the source.
_Avoid_: variants (that is several tries of one retouch), batch, generation
(that starts from a prompt, not an image).

**Pack**:
The list of images a composition makes: Angles, Character sheet, Expressions,
Scenes, Light and seasons, Formats, or the person's own list (one image per
line, nine at most). Each shot of a pack is an instruction written against the
source as "image 1", after a sentence that holds the subject.
_Avoid_: preset (that is a one-tap retouch instruction), template.

### Studio workflows (fork)

**Workflow library**:
Every workflow the person drew or imported, shown as cards with a picture
(the workflow's last real result, or a picture made for it on request), with
the built-in templates below. Stored in SQLite, not in the webview. See
[ADR-0075](docs/adr/0075-a-comfyui-workflow-is-translated-never-executed.md).
_Avoid_: gallery (that is the Studio's files), presets.

**Comfy import**:
Reading a ComfyUI workflow file and translating it into a native workflow:
what a hosted model can do becomes nodes, a local diffusion chain becomes one
hosted image, and the rest is listed in the **import report** before anything
is saved. Never running the ComfyUI graph itself.
_Avoid_: Comfy support, running Comfy, compatibility.

**Step cache**:
What a paid workflow step made, kept against exactly what it was asked (its
settings, its model's catalog entry, and its inputs as they arrived), so the
same request asked again is answered for free instead of bought again. Local
to the device, canvas runs only: a film production keeps its own **take**
signature. See [ADR-0115](docs/adr/0115-an-unchanged-step-is-reused-never-bought-twice.md).
_Avoid_: memo, history (that is the run list); distinct from Hermes' prompt
cache and from the provider's.

**Step signature**:
The digest a step is cached under. The *static* signature is taken from the
graph alone (settings, take counter, and the static signatures of what feeds
each port), which is what lets the canvas say which steps a run will reuse;
the *runtime* signature is taken from what the step actually receives, just
before it would spend. Neither holds a node id, a position or a name.
_Avoid_: hash, fingerprint (in copy).

**Reused step**:
A step a run answered from the **step cache**: nothing spent, no budget check,
shown as "Reused" on the node, and as "Free" beforehand when the canvas can
tell. A step is only promised free when every paid step above it is reused
too. _Avoid_: cached (in copy), skipped (it produced its result).

**Take counter (workflow)**:
The number "Make a new one next run" raises on a paid step. It is part of the
step's signature, so the next run misses the cache for that step and for
everything it feeds. Distinct from a project's **take** (a rendered attempt at
a shot) and from "New result every run", which skips the lookup altogether.
_Avoid_: seed, retry.

**Step set aside (workflow)**:
A step that stays wired but does not run. *Skipped* passes its input of the
kind it would have made to every step it fed; *off* also removes whatever
can no longer run without it (a shot with its own prompt still runs). Resolved away before a run (`applyModes`), so nothing priced,
validated or cached ever sees it. ComfyUI's bypass and mute; its files' modes
4 and 2 import as these. _Avoid_: disabled (in copy), deleted.

**Frame (workflow)**:
A titled, tinted rectangle drawn behind steps that belong together. A step is
in a frame by where it stands (its centre inside), not by a link: dragging the
frame by its title carries the steps it held when the drag began, and a step
dragged out simply leaves. Layout only: a run never sees frames. ComfyUI's
groups import as frames. _Avoid_: group (in copy), section, block (a **block**
will be a reusable set of steps that runs as one).

**Block (workflow)**:
Several steps that run as one step: defined once in the workflow, with its
own inputs (each an inner step's input), outputs (each an inner step's
result) and the settings it shows on every instance. A **block step** is
one instance of it; editing the block edits them all, and each instance
keeps its own values for what the block shows. A run never sees a block:
its steps are put in its place first. ComfyUI's subgraph. See
[ADR-0116](docs/adr/0116-a-block-runs-as-its-steps.md).
_Avoid_: group (in copy), subgraph (in copy), macro, component.

**Comparison (workflow)**:
A step that shows two pictures, the second from a slider on, to see what an
upscale, a cutout or a retouch changed. Like a note it never runs: it shows
what reaches it once that exists. _Avoid_: diff, preview.

**Switch (workflow)**:
A step that passes on one of two inputs: the side its setting names, or the
side a condition picks during the run (A when the condition says the words
it waits for, else B). The other side is not made; until a condition is
known, neither side starts. ComfyUI's lazy switch. _Avoid_: if node, router.

**Setting taken from a connection (workflow)**:
A step's setting fed by a wire instead of its own field (ComfyUI's widget
converted to an input): words and closed choices only, never the model, a
prompt, or an option the model's quote depends on. A closed choice is
priced at its dearest value. _Avoid_: primitive, widget input.

**List (workflow)**:
A step that holds several items (lines of text, pictures, the lines a text
is split into): what it feeds runs once per item, except an input that
gathers (clips, references, a template's values), which receives every item
in order. A split text states the most lines it may hold, and is priced for
them. See [ADR-0117](docs/adr/0117-a-list-runs-what-it-feeds-once-per-item.md).
_Avoid_: batch (in copy), array, loop.

**App (workflow)**:
A workflow shown as a form: the few settings a person fills in, the results
they get, in an order, over the same graph. Filling a field in edits that
step's setting; running the app runs the workflow. A workflow that is an app
opens as one, and the toolbar switches back to the graph. On the phone,
apps are the only workflow surface. See
[ADR-0119](docs/adr/0119-an-app-is-a-view-over-its-workflow.md).
_Avoid_: form mode, simple mode, front end.

**Proposal (workflow)**:
A workflow the assistant drew, waiting in the library as a draft of its own
until the person keeps it (it becomes theirs, to change and run) or discards
it. It never changes a workflow the person has, and the assistant never runs
one. See [ADR-0120](docs/adr/0120-the-assistant-proposes-workflows-and-never-runs-them.md).
_Avoid_: suggestion, AI workflow, generated workflow.

**Version (workflow)**:
The whole workflow as it was, kept on purpose (⌘S, "Save a version") under
a name, to compare with the graph as it is now and to go back to; going back
keeps the graph it replaces as a version first. Distinct from the graph a
**run** froze, which the run history restores. Local to the device.
_Avoid_: snapshot (in copy), checkpoint, revision (that is the account sync's).

**Note (workflow)**:
A step that holds words for whoever reads the workflow and never runs: removed
with the steps set aside before anything is priced, validated or run. A
ComfyUI file's notes import as notes where they were written. _Avoid_:
comment, annotation.

**Port (workflow input)**:
A named, typed input on a workflow node — a video node's prompt, opening
frame, end frame, and references are four ports, not one merged stream. Media
ports are binding (an image port only takes images); text ports take anything
and degrade media to a description. Edges saved before ports existed resolve
by kind affinity. _Avoid_: slot, socket, pin.

**Closed port**:
A port the node's chosen model does not carry, so it is not drawn, refuses
connections, and makes any edge left on it an error (a reference-to-video
model has no opening frame; an image-to-video model takes no reference
photos). Expressed as a capacity of zero — one rule, read through
`openInputPorts`, which every surface must use instead of `schema.inputs`. A
port is only ever closed on a **positive** answer: an unknown model keeps all
of them. _Avoid_: hidden port, disabled input; closed is not *absent* (an
image whose ports are all closed lands nowhere rather than degrading into the
prompt), and not *empty* (an open port with nothing wired to it).

**Model direction**:
Which inputs a video model's contract is built around — text, image (a
supplied frame), reference (style/subject photos), or video (a source clip).
It decides the node's ports, and only the catalog can say it: nine of the
operator's video models name no direction in their id, five of them
image-to-video. Recorded as `modelDirection` beside the model id when it is
picked, so the validator and the engine reach the same answer without a
catalog. _Avoid_: mode, variant type; distinct from **variant**, which is the
concrete model a family resolves to in the studios.

**Node name**:
What the user calls one node, so several of a type can be told apart ("Hero
sheet" and "Street plate", not two nodes reading "Asset"). Nodes are created
*unnamed* and show their type in its place, which is what keeps "never named"
tellable; read it through `nodeLabel`, never off `label`. The name is what the
connection lists, the gate candidates and the cost breakdown all show.
_Avoid_: title, caption.

**Asset node**:
The workflow node that pulls one gallery item (image, clip, or track) into a
graph, typically fanned out to every scene that should reuse it. It reads the
gallery; it never uploads anything. _Avoid_: reference node (a *reference* is
one specific video port), import node.

**Approval gate**:
The workflow node that pauses a production until the user decides. With one
input it is a checkpoint; with several, approving picks which *candidate*
(alternative take, wired in as its own node) continues. Approvals belong to a
run, never to the saved workflow. A **judged** gate asks a model first and can
let the work past on its own; a judge never blocks. _Avoid_: breakpoint, review
step.

**Canonical mention** (seedance):
How a seedance reference prompt names its inputs: `<Image 1>`, `<Video 1>`,
`<Audio 1>` — case-sensitive, angle brackets included. Plain prose ("image 1")
is not a mention: the model reads it as description and ignores the reference.
Distinct from **connection order**, which is what decides the number.
_Avoid_: placeholder, token, variable.

**Seedance workflow**:
Which of four jobs a seedance reference-to-video request performs — reference,
edit, extend or stitch — decided by how the *prompt opens* ("Refer to…",
"Strictly edit <Video 1>…", "Extend <Video 1>…", "<Video 1> + …"), never by a
parameter. A prompt matching none of them is misrouted, runs something else,
and still bills. Only the workflows a model can honour are offered
(`seedanceWorkflowsFor`): the three clip-driven ones need **reference clips**,
which the public tier does not take. _Avoid_: mode, operation; and distinct
from a Sub Rosa **workflow** (the node graph).

**Reference media**:
What a render *follows* rather than starts from: reference photos
(`reference_image_urls`, style and subject), reference **clips**
(`reference_video_urls`, what edit/extend/stitch work on) and reference
**audio** (`reference_audio_urls`, a timbre or a voice). Distinct from the
**opening frame**, which the clip starts on. Which of the three a model takes
comes from its published constraints (`video_input`, `audio_input`), not from
its id — see [adr/0022](docs/adr/0022-model-inputs-follow-published-constraints.md).
Audio never travels alone; it rides with a photo or a clip.
_Avoid_: input image (that is the opening frame), attachment, source clip
(that is the video-to-video input).

**Public tier** / **full tier** (of a model family):
The backends publish some families twice: a `-basic` id, which the model
catalog names and which the studio shows plainly ("Seedance 2.5"), and a
sibling without the suffix, shown as "… (full)". They are different models: the
public tier refuses media showing a recognisable person whatever the caller
attests, and takes no reference clips. Some families ship only one of the two
(seedance 2.5 is public-tier only). _Avoid_: free/paid, lite, downgraded.

**Connection order**:
The order of a multi port's inputs — assemble's cut list, a video node's
references, an image edit's sources, a gate's candidates. It IS the order of
the edges in the workflow's edge array (the order the connections were made),
shown as numbered badges and a reorderable list once a port has two inputs,
and it is what "image 1" / "image 2" mean in a prompt. _Avoid_: z-order,
index, priority.

**Captured still**:
An image the user pulls out of a generated clip and keeps: written to the
gallery as an ordinary image artifact, at the clip's native resolution, so it
exports, edits, and serves as a reference like any other. Chosen rather than
computed — the scrubber runs the whole clip and reaches the last readable
position if that is what is wanted — and it records `sourceArtifactId` /
`sourceTimeSeconds`, never a chain's parent link.
_Avoid_: handoff frame (that one is computed and feeds a render), screenshot,
thumbnail, grab.

### AI work & billing

**Dictation**:
A latency-critical June mode where the user pushes-to-talk, speaks a short
phrase, releases, and expects cleaned-up text inserted into the foreground
app within a few hundred milliseconds. Distinct from **note transcription**.
Goes through June API in v1, so the binary holds no upstream provider key.
_Avoid_: speech-to-text (too generic — covers both dictation and note
transcription).

**Note transcription**:
June records a full meeting or capture session, then transcribes the saved
audio as a single batch operation and runs **note generation** on the
transcript. Higher latency tolerance than dictation; cost typically dominates
dictation by 100×+ per call.
_Avoid_: transcription (ambiguous between dictation and note transcribe — say
which).

**Note generation**:
The step that turns a note transcription (plus any manual notes) into a
structured markdown note, currently via a Venice chat-completion call. Always
follows a successful note transcription; not used in dictation.
_Avoid_: notes generation, AI summarisation.

**Image generation**:
Producing a new image from a text **prompt** (text-to-image), via Venice. The
user reaches it two ways: an explicit `/image` command (a fast, no-model shot),
or the assistant calling it as a tool mid-conversation. Distinct from **image
editing**. See [ADR 0045](docs/adr/0045-image-generation-and-editing-tools.md).
_Avoid_: rendering, drawing (say **image generation**).

**Image editing**:
Producing a new image by transforming an *existing* image plus an instruction
(image-to-image / inpaint), via Venice's separate edit models. Always references
a prior image (a generated one, by filename); never starts from a blank canvas.
Distinct from **image generation**.
_Avoid_: img2img (jargon), regenerate (that's a fresh **image generation**).

**Credit price** (per upstream model):
The number of OS Accounts credits June charges per unit of consumed work
(audio seconds for transcription, tokens for generation) for a given upstream
model. Stored as a typed lookup keyed by `model_id`; the live Venice catalog
extends the built-in fallback each boot. An upstream model with no credit
price is rejected at the boundary before any work runs — there is no "default
rate".
_Avoid_: rate, tariff, cost (cost is the *upstream's* dollar cost to June;
credit price is what the user pays in credits).

**Hold** / **authorize**:
The pre-flight wallet reservation (`POST /authorize` to OS Accounts) that
returns an **Action token** and an optional `cap_credits`, sized by a flat
estimate. Expires by TTL if never charged.
_Avoid_: pre-charge, lock.

**Charge** / **settle**:
Debiting the wallet (`POST /charge`) for usage already incurred, keyed by a
deterministic **idempotency key** and clamped to the Hold's cap. Metering
settles only *after* the upstream call succeeds, so a retry can't double-charge.
_Avoid_: bill, deduction.

**Action token**:
The opaque token returned by authorize and consumed by charge, binding a
single operation to its cap.
_Avoid_: access token (that is the user's JWT).

**Action slug**:
The metered-operation id (e.g. `note_transcribe`, `dictate_transcribe`,
`agent_chat`, `web_search`) that scopes idempotency keys and Hold TTLs and
splits the bill in the dashboard.
_Avoid_: operation, endpoint.

### Keeping and carrying (fork)

**Search**:
The full-text index over notes, transcripts, memories and conversations
(migration 020, FTS5), ranked by bm25, accent-folded, with the last word as a
prefix. The ⌘K palette's "In your notes" group, the phone's notes search and
agent-lite's `search_notes` all read it. Terms are ANDed.
_Avoid_: filter (the old substring pass over the loaded list), recall (that is
memory's word, see **Memory**).

**Archive**:
One file of the person's corpus: every table that is theirs as JSON lines, a
Markdown copy of each note, the recordings on request; a tar stream, sealed
with age when a passphrase is given (`.subrosa`, `.subrosa.age`). Written and
restored on purpose (ADR-0042). Importing is an upsert by id.
_Avoid_: backup (implies a schedule), sync (there is none, by decision), export
alone (that is one note to PDF or Markdown).

**Library**:
What the chats made and what the person kept from them, on both shells: the
**chat pictures** in the gallery, and the **saved items** (ADR-0088). A view,
not a store.
_Avoid_: gallery (that is every Studio file), collection (a gallery folder).

**Saved item**:
A reply, a link or a place kept from a chat with "Save", a `saved_items` row
keyed by what it is, so saving twice keeps one, and under an id derived from
that key, so the same thing saved on two devices is one item. It synchronises
with an account (ADR-0088 addendum). Refused in a temporary chat.
_Avoid_: bookmark, favourite (that is a gallery **mark**), pin (a pinned chat).

**Scan**:
Paper read by the phone's document camera into a note: the recognized text is
the body and the PDF is kept beside it, named by the note (ADR-0088). The PDF
stays on the device.
_Avoid_: import (that is media fetched or dropped), attachment (notes have
none).

**Report (bug report)**:
A bug, feedback or feature request filed as a GitHub Issue with the user's own
credential, or opened pre-filled in the browser (ADR-0036). Never sent to a
Sub Rosa server; there is none.
_Avoid_: ticket, telemetry (the app has none).

**Diagnostics bundle**:
The dated folder Settings › Reports writes: the logs' tails, the version, the
local backend's state, the egress list, the capability map and the storage
report, every byte passed through `diagnostics::redact` first.
_Avoid_: crash report (the app never sends one), logs (the bundle is more, and
redacted).

**Capability map**:
What this build can do on this platform (`diagnostics::capabilities`): system
audio, HUD, global dictation, Spotlight, calendar, meeting detection, share,
agent runtime, updater. Read by the webview instead of `navigator.platform`;
`false` is a fact the settings state in a sentence, not a failure.
_Avoid_: feature flag (nothing here is toggled), platform check.

**Storage bucket**:
One thing on disk the app is responsible for, measured in Settings › Storage:
the database, the recordings, the Studio gallery, the agent's workspace, its
state, its runtime, the logs. The one action offered removes the audio of
notes transcribed more than N days ago, previewed first, never automatic.
_Avoid_: cache (nothing here is regenerable except the runtime), cleanup.

**Offline**:
The state the shell shows while notes wait because their request never reached
the endpoint: a banner with the count, a probe every thirty seconds, and one
"Retry all" once the endpoint answers. Nothing retries on its own on the
desktop (ADR-0018).
_Avoid_: degraded mode, queue (the notes are simply failed, and known to be).

### Desktop shell & updates

**Release channel**:
The updater track: `stable` (every tag on `main`) or `rc` (ADR-0003, promoted
to stable from the same artifacts). Every release carries its notes, generated
from the commit subjects since the previous bump.
_Avoid_: beta.

**Update manifest** (`latest.json`):
The signed JSON on the public releases repo listing per-platform artifacts and
their Ed25519 signatures; the RC variant is `latest-rc.json`.
_Avoid_: appcast.

**Releases repo**:
The separate public repo `Irdanwen/sub-rosa-releases` that hosts signed
artifacts + the update manifest, and is the only endpoint the updater reads
(see [ADR-0001](docs/adr/0001-auto-updates-via-tauri-updater.md)). Upstream
used its own; this fork publishes to its own in one stage, see the addendum on
[ADR-0003](docs/adr/0003-release-candidate-channel-and-promotion.md).
_Avoid_: "GitHub release" (unqualified).

**Provider settings / Model mode**:
The persisted choice of which model handles each `ModelMode`
(`Transcription`, `Generation`, ...), stored in `provider-settings.json`.
Venice is the default; OpenAI is used only for specific ASR models.
_Avoid_: model config (unqualified).

**Carpe Diem credits** (`CarpeDiemCreditsDto`):
The spendable balance read from Carpe Diem and shown in the sidebar footer,
with the current price factor. This is the only balance the app knows about;
the upstream `AccountStatus` snapshot is gone.
_Avoid_: account balance, profile.

**Key gate** (`CarpeDiemGate`):
The wall shown until a `cdm_` key is stored, or when the sidecar has hard
failed. It replaces upstream's sign-in and funding walls, both removed.
_Avoid_: sign-in gate, AccountGate, FundingGate (all deleted).
_Avoid_: paywall (unqualified — say which gate).

**Permission**:
A macOS TCC grant June needs — microphone, accessibility, or screen/system
audio recording. System-audio permission is probe-driven (there is no
query-only macOS API); the dictation helper is the authoritative source for
mic + accessibility state.
_Avoid_: entitlement (that is the code-signing sense).

### Asking the notes (fork)

**Ask (ask your notes)** — a question answered from the notes, with
citations. The app picks the passages (FTS5), sends only those, and turns
the `[n]` the model writes back into links to notes (ADR-0044). Offered
from the ⌘K palette when the query reads as a question, from the notes
search on the phone, and from a note's header as **Ask this note**, where
the retrieval is kept to that one note and several of its passages may
answer.
_Avoid:_ "chat with your notes" (that is the agent, which chooses its own
reads); "RAG" in copy.

**Passage** — one excerpt of a note, numbered from 1 when handed to the
model for an ask, with its note id and kind (note or transcript). Stored
passages (`note_passages`, ADR-0046) are cut from the note body on
paragraphs and from the transcript in windows of turns, and carry a vector
once the backfill reaches them. The list of passages sent is "what was
sent" and is shown under the answer.
_Avoid:_ "chunk" (that is the long-form summary's unit), "source" (an audio
lane), "embedding" as a noun for the passage (the vector is the passage's
embedding).

**By meaning (semantic retrieval)** — the half of an ask's retrieval that
compares the question's vector with the passages' vectors; the other half
is "by word" (the lexical index). Settings › Privacy calls it "understand
questions by meaning" and turning it off forgets the vectors.
_Avoid:_ "AI search", "RAG", "vector database".

**Citation** — an index in the answer that names a passage that was sent.
An index that was never sent is *invented*, and the answer says so rather
than hiding it.
_Avoid:_ "reference", "footnote".

**Reflex** — a typed, one-pass decision asked of the decision model
(`/v1/decisions`): a probability of yes, a label out of a set, or a place
on a scale, for several questions over one state in one call (ADR-0064).
A reflex sorts, filters and decides; it never writes text. The first use is
the **relevance screen**: the candidates a search gathered, each asked
"does this bear on the question", the ones that do kept best first, and
nothing kept when nothing does. Settings › Privacy calls it "check relevance
with quick decisions". Passages sent only to be screened are **screened**,
and listed under what was sent.
_Avoid:_ "judge", "judgement" (the council's), "decision" alone (a meeting's
decisions live in notes), "reranker" in copy, "AI filter".

**Autonomous change** — something the app changed on its own after a
reflex decided, recorded in the journal (`autonomous_changes`, local, never
synchronised) with the state before and after and an **undo** (ADR-0065).
The first kinds are memory's: a **replacement** rewrites a stored memory a
newer fact replaced, and a **repeat** is a candidate left out because a
stored memory already says it. An undo restores the state before only while
the memory still holds the state after. Settings › Memory calls the journal
"Changed by Sub Rosa".
_Avoid:_ "auto-edit", "AI edit", "suggestion" (nothing is proposed: it is
done, and can be undone).

### Research and study (fork)

**Deep research** — a question read across the web and the person's own
notes and project files, written up as a note (ADR-0089). It moves in four
steps the person sees: clarifying questions (at most three, often none), a
**research plan** (sections and their searches, edited and approved, with
its **depth** and what it costs at most), the **run**, and the **report**.
_Avoid:_ "deep search", "agent mode", "investigation".

**Research run** — one deep research, a row (`research_runs`) with one row
per search (`research_steps`) and per source read (`research_sources`), so
it survives the app being suspended or quit and the background sweep picks
it up again (ADR-0018). It is running, stopped, done or failed; a stopped
run resumes, or writes its report from what it read.
_Avoid:_ "job" (Studio's), "task" (the agent's).

**Depth** — the budget of a run: Quick (up to 10 sources), Standard (25) or
Deep (50), which also caps the searches the plan may hold.

**Research source** — a web page, note or project file a run read, numbered
by the app when the report is written. Always "research source" in code; in
copy, "source" only inside the research surfaces.
_Avoid:_ "source" alone in code (an audio lane), "reference" (an
assistant's file), "link" (a chat card).

**Report (research report)** — the note a run writes: a summary, sections, citations the app
resolved and a sources list the app wrote (the ADR-0044 discipline). It is
an ordinary note and exports as Markdown, PDF or Word.
_Avoid:_ "research note", "document".

**Study mode** — a chat that teaches: the assistant guides with questions
and hints rather than giving answers, checks understanding with a **quiz**
(`subrosa:quiz`) and helps memorise with **flashcards**
(`subrosa:flashcards`). Switched per chat from the composer, on both shells.
_Avoid:_ "tutor mode", "learning mode".

**Review** — the cards a person added from flashcards, brought back when
they are due by spaced repetition (SM-2, `study_cards`, kept on this
device). Each answer is Again, Hard, Good or Easy.
_Avoid:_ "deck" for the review (a deck is one flashcards block), "quiz"
(answered in the chat, never stored).

### Work files and Code mode (fork)

**Office file** — a Word document, Excel workbook or PowerPoint deck the
assistant makes on request with `make_document`, on both shells, written by
the app's own writers and kept in the gallery's `documents` folder
(ADR-0090). The chat shows it as a `subrosa:file` card that opens, shares or
saves it.
_Avoid:_ "deliverable" in copy (the code's module name only), "export" (a
note leaving the app), "attachment".

**Code mode** — a desktop chat with a working folder whose file changes are
reviewed: turned on from the session bar, it records where the folder
starts (step 0 of a run's **timeline** since ADR-0124; before, git's commit
plus a copy of files already changed, or a copy of the folder), and the
**change review** lists every file changed since, each one kept or reverted
(ADR-0090). Not the study **review**.
_Avoid:_ "coding agent", "IDE mode".

**Chat space, Code space** (lot X2, ADR-0153) — the two ways the desktop
sidebar lists what a person did, chosen by a Chat | Code switch at its top
(⌥⌘← and ⌥⌘→, Alt Shift ← and → elsewhere). The **Code space** lists the working
folders and, under each, the chats whose Code mode is on (its runs); the
**Chat space** lists the others. A space is a view kept on the device: it
moves no data and converts no chat, a chat in Code mode stays an ordinary
chat (ADR-0090). Not the **Code mode** itself, which is a chat's property.
_Avoid:_ "workspace" (the app workspace is a folder), "tab" (the app's tabs
are the strip above the page), "mode" for the space.

**Fork of a chat in Code mode** (lot X2, second pass, ADR-0153 addendum) — a
branch made from a message of a chat in Code mode. It lives in the run's home
and is a chat of that run: its messages go to its source's runtime, it shows its
source's mode and folder, and what it changes is the run's changes. The app
keeps a record of it (`code-branches/`) only while its source is in Code mode on
that run. Not a **run** (a fork has none of its own) and not a runtime of its own.

**Keep / revert (a change)** — keeping makes a changed file's current state
its new start, so it leaves the change review; reverting puts back the start (or
removes a file that did not exist). Only a file listed as changed, inside
the folder, can be reverted.

**Plan, Build, Auto (run modes)** — when a run asks before it acts (lot
C2.5). **Plan** reads only: the one file it may write is its plan,
`.subrosa/plan.md` in the folder, which the person approves to switch to
**Build**, the code rules as they are. **Auto** is Build with the **judge**
answering, for one call at a time, what the rules would ask the person
(lot C8.1, ADR-0141); it is offered only with the run's egress proxy, a
sandbox (never Windows), a trusted project and a key, and says why not
otherwise. Not the sandbox modes (Sandboxed, Unrestricted), the other axis.

**Judge (auto mode)** — the model in Carpe Diem's TEE that answers `allow`
or `deny` for one call the rules left to the person, in Auto only (lot
C8.1, ADR-0141). It reads the action, the recent context and each piece's
trust label, every identifier masked; it never sees a deny of the rules or
a refusal of Plan, never writes a rule, never approves anything; whatever
it cannot answer clearly goes back to the person, and so does every
question after 3 blocks in a row or 20 in a run (**handed back**). A run
whose untrusted context once carried a signal (a scanner's finding, a claim
of approval) is **tainted** until the person switches Auto on again: every
allow is then the person's question. The **floor** of Auto sends to the
person, never to the judge, what acts outside the run (an edit of the CI,
of git's hooks or configuration, of the app's rules for the project, of a
lent dependency folder), a commit past the hooks, a package from a source
the project does not declare, and an **install of dependencies** (it needs
the network and writes the folders the clean verdict reads). Its barrier
is the jail's **lock of what acts outside the run**: a run in Auto is
jailed with those files closed to every write, whatever writes them; an
edit of one is the person's card, written by the app once approved, at the
file decided (`O_NOFOLLOW` at every component). The **net** pauses a run in
Auto whose step changed one all the same (ADR-0141, addendum "the floor is
the jail"). A locked file that is a **hard link** keeps Auto off until the
person has the app break the link (addendum of pass 2). Since pass 3 the
project's tests, their configurations, its manifests and the run's caches
are not locked: the run writes them freely, and the **clean verdict** says
whether the project's tests pass.

**Clean verdict (verdict propre)** — what says "the project's tests pass"
for a run in Auto (lot C8.1, pass 3, ADR-0141 addendum "the verdict in a
clean tree"): the app runs the BASE's own test command (pytest, the base
`package.json`'s `test` script, `cargo test`, a closed list) in a tree of
its own, out of the run's reach: the run's start (step 0 of the timeline,
the files the person's repository tracks, no cache), with only the run's
**source code** overlaid (a closed list of extensions, in a path that names
no test, configuration or harness), no variable of the run, the
dependency folders (`.venv`, `venv`, `node_modules`) **lent** read-only and
printed (a print that changed makes it **not verifiable**), no network, no
write but its own temporary folder. The run's new tests run apart,
reported, never taken to judge. When it fails and the run changed files
the clean tree kept from its start, the person sees one card ("use them to
judge?", with their diff) and decides. Since pass 4 it also runs the type
checker the base configures (`tsc --noEmit`, mypy, pyright, a closed list,
the base's configuration). Since pass 5 it reads nothing the run may write
(its jail refuses the project and every place the run's jail writes), and
a measure counts a case held only with a green positive control. Since
pass 9 it judges what is on the disk or is no green: the app reads back
every file the base tracks or the run changed and compares it with the
store's copy the clean tree is built from; a file it could not judge as
it is on the disk is a red, named. The verdict taken where the run
wrote is the **witness** only (the measure, the bench). _Avoid_: "the
checks passed" for what the run's own `run_checks` said, "lock of the
checks" for pass 3's lock.

**Red at the start (`base_red`, rouge au départ)** — the state of a clean
verdict whose only failures are tests already red in the base's own clean
verdict and red still (lot C8.1, pass 8, ADR-0141 addendum): a test is the
identifier the runner's report gives, never a name the run chose; every
test green at the base passes, nothing the base did not run fails, and the
runner ended as "tests failed". Neither a green nor a red: said with the
tests named ("every test that passed at the start still passes, and N
already red at the start still fail"), never "the tests pass"; the person's card as for a red, when the run changed files the
clean tree kept. A test red at the start that the run deletes or renames is
a red; a runner of counts alone never gives it. Since pass 9 it reaches a
module pytest could not collect at the start and still cannot (named by
the module its report gives), and a type checker's errors already there at
the start, identified by file, code and message without the line ("types
already red at the start", never "types verified"). _Avoid_: "pass" or
"green" for it; "missing" for a test that is still there and still red.

**Run's scratch folder (dossier de travail du run)** — the folder the app
makes for a code run (`sr-wc…`, the name of its temp folder `sr-jc…`),
written by its jail, named in the runtime's note, never used by the
runtime itself (lot C8.1, pass 5). Since pass 7 it lives under the app's
cache folder (`~/Library/Caches/<the app>/sr`), in one canonical form,
out of `/private/var/` (the runtime's own `write_file` refuses that). In Auto a write under it is judged as
one in the project, by the rules, the tightening and the judge: a closed
list of one. Since pass 10 only the file tools (`write_file`, a `patch`
that replaces text) have this exemption, and the app writes what they
write there through its confined writer (a link out of the folder is
refused); a shell line naming the folder is judged as any other, since
macOS refuses a narrower jail inside the run's. _Avoid_: "TMPDIR" or "temp folder" for it; the run's
**temp folder** (`TMPDIR`) holds what the runtime runs (its shell
snapshot) and is never exempted, and `/tmp` stays outside the project.
Since pass 6 the temp folder lives under the **runs root**.

**Runs root (racine des dossiers de run)** — the one folder under which
every code run's temp and scratch folders live (`sr` in the account's own
temporary folder as the system names it, never a process's `TMPDIR`), so
every jail refuses another run's folders there whatever `TMPDIR` a CLI was
started with. Each live run holds a lock on its folders; a run's start
sweeps the folders whose lock is free (lot C8.1, pass 6). _Avoid_: "the
TMPDIR" for it.

**Trust label** — where a piece of a run's context came from, set by the
app from its source, never from what it says: `user` (the person's own
words), `repo` (a read of the working folder), `web` (a search, a page, a
connector's content), `agent` (another agent's words, a delegated child's
answer or a message a parent agent wrote), `other` (a command's output, any
tool not named). Only `user` is trusted, and even it grants nothing: a
permission comes from the window or the phone only. `user` is the app's
own record of what the person sent (the window's composer, a phone turn
the desk verified, the CLI's prompt), never a turn the runtime delivers:
a background process's notification, an async delegation's result and
`clarify` are `other` (ADR-0141, addendum of pass 2). The window frames a
passage labelled `web` or `agent` on its tool row (lot C8.1, idea 10).

**Your terminal** — the person's own shell in the run's folder, in Code
mode's panel (lot C2.4): it runs as them, outside the jail, and the agent
never reads it. Not the agent's terminal tool, whose output a tool row shows.

**Code mode panel** — the panel along the bottom of the window that holds
the run's steps (the rail), your terminal, the files with their viewer and
the plan. Not modal: the chat keeps the keyboard.

**Hunk** — one place of a changed file's diff in the change review, kept or
reverted on its own (lot C2.2): keeping it writes it into the review's start,
reverting it puts the file back without it. It is named by its position and
its text, and refused once the file changed since it was read.
_Avoid:_ "chunk" in copy ("part" is the word the review uses).

**Shape change** — a hunk that only moved spaces and line breaks: its
tokens are the same on both sides. "Hide shape changes" hides them.
_Avoid:_ "formatting diff", "whitespace change".

**Risk (of a hunk)** — how much code a hunk changes, counted in tokens past
what both sides share (low up to 12, medium up to 60, high above); a hunk
of comments only is low. A size, never a judgement of correctness.

**Run** — one piece of Code mode work on a folder: a conversation, a mode
(build or plan), an engine, a model and a run budget. `subrosa-code run`
starts one without a window and `--resume` adds a turn to it (ADR-0123).
_Avoid:_ "job", "task" (the tasks are the run's todo list).

**Run mirror** — what the other devices of the account see of a run: its
status, its **phase**, its title, its project (the folder's last name, never
its path), engine, mode, model, budget, cost, the **step digest** and, for a run a team works, a bounded digest of
its queue (migration 096), one
`code_run_mirrors` row written only by the device that runs the run and
synchronised sealed like every row (lot C6.1, ADR-0130). On the phone it is
history: nothing runs, resumes or is approved because one arrived.
_Avoid:_ "remote run", "live run" (the phone holds a row, not a connection),
"relay".

**Provenance journal** (of a run) — the run's facts appended to only, one
`code_run_events` row each, chained by SHA-256: its start, its writes (each
file's object, committed under a salt), its sandbox mark, the decisions of its
rules and hooks, and for a run of the CLI its tool calls, approvals,
completions' metering and errors, as keyed prints and vetted words (lot C8.2,
ADR-0131). A **checkpoint** is a line of it signed by this device's
**provenance key** (Ed25519, in the keychain) at the run's end and at each
commit; the journal leaves the device as the commit's **provenance note**
(`refs/notes/subrosa-provenance`), which `subrosa-code provenance verify`
checks offline. A **receipt** is what the operator would return to attest a
completion: Carpe Diem returns none, so every receipt is `absent`; its
`x-carpe-route` header is a **route declaration**, never a proof. A
**condensation** is a line that lists the earlier lines the model no longer
sees; the display is rebuilt without them. A **permission line** journals a
decision of the rules, the hooks or an engine's permission request; a
**sandbox line** the run's sandbox mark. A run is **verified outside the
jail** when its journal verifies but does not say it worked in the jail: the
device's own trust (its keys, its database) does not hold for it. A
commit's checkpoint **opens** the last recorded state of each file its diff
changes (an **opening**: the salt of that state's object commitment); a
state never opened stays sealed. A journal that **lost lines** (counted in
its checkpoint) is **incomplete**, never verified.
_Avoid:_ "audit log" (the egress ledger is the run's network record),
"attestation" for anything the device signs (a TEE attests the inference,
not what ran on the Mac), "proof that the model wrote it".

**Bundle** (of a run; French *bundle*) — a finished run as one encrypted
file another person replays: its provenance journal closed on the
**expected commit**, its **base** (the run's step 0) as a git bundle, the
**recorded answers** (the model's completions, one by one), the print of its
**environment** and the **expected diff**, named by a **manifest** signed by
the device's provenance key, sealed with the account's envelope under a
**bundle key** (256 random bits, 43 characters) given out of band (lot C8.8,
ADR-0143). Secret files are **withheld**, texts **scrubbed** (the run's
folder written `${SUBROSA_RUN_ROOT}`, the home `~`, tokens and secret values
`[redacted]`; a secret's value in any form refuses the export). The
**recording** is what the run's completion proxy keeps of each completion
on the device; at export each answer is bound to the signed journal by a
**completion line** (its place and the SHA-256 of its text). The **print**
of the environment is data: each side takes its own from its closed list
of tools, and nothing a bundle names is ever run.
_Avoid:_ "share link", "session link" (there is no link and no server),
"export" alone (the git panel exports notes), "archive" (the account's).

**Replay** (French *rejeu*) — a bundle run again on the recipient's machine:
the base cloned into a new folder, never trusted by itself, the recorded
answers served in place of a model, the tools run for real under the
recipient's rules and jail, every question refused. Its **verdict** is
**identical** or **different**, with the first **step** (a completion of the
agent's loop) that diverged and its **cause**: the environment, a refusal
here, a **missing response**, an agent that stopped early. It never asks a
model.
_Avoid:_ "re-run" (a re-run asks the model again), "simulation".

**Resumption** (of a bundle; French *reprise*) — a replay followed by a new
run on its result with a real model and the recipient's budget, whose
journal names the bundle (`source: bundle-…`).
_Avoid:_ "resume" for it in prose (`run --resume` continues a run of one's
own, on its session).

**Code wiki** (French *wiki du code*) — a working folder read by a model in
a TEE into **pages** (one per file, one per folder, and the **architecture**
page with its "to do X" sentences), each sentence citing a file and a line,
and the **index** that answers a question about the folder from those pages
and its **passages** (pieces of its files): keywords and BGE-M3 vectors fused
by RRF (lot C8.3, ADR-0144). It stays on the device, sealed; secret files
never enter it. A **reading** reads again only what changed (by fingerprint);
a wiki older than its files is **stale** and says so; a **citation** keeps
the **fingerprint** of the whole file it was read from and is checked every
time it is read: it **holds** while the file is unchanged, is **to review**
(French *à revoir*) once the file changed in any way, until the file is read
again, and is **gone** once the file left the snapshot; only a citation that
holds is given, and no line is ever looked for elsewhere. A **page**'s
**sources** are the files it was written from (a folder's page, its files';
the architecture, its pages'), with their fingerprints: a page one of whose
sources changed is **to review** (given, and said so), a page one of whose
sources left the snapshot (removed, marked as a secret, of several names,
unreadable) is **withheld** (French *retenue*: given to no one, the person or
a model, until a reading writes it again), and both are counted as stale. A
**file of several names** (French *fichier à plusieurs noms*: a hard link,
more than one name for one file, asked of the open descriptor) never enters
the wiki, whatever it is; the status, a reading and an answer's note say
which, as they say a file **not text** (French *pas du texte*: larger than
192 KiB, not UTF-8, or holding a NUL byte), left out by name. It is kept as
one sealed **manifest** and sealed **parts** (French *morceaux*: one per file
of the folder, one per page of a folder or of the architecture, the vectors
in binary): a save writes the parts that changed, then the manifest last; a
part the manifest names that is missing or damaged makes its pages **to
review**, never given until the next reading, which writes it again. A
folder of more files than the wiki reads (4 000) is refused before anything
is paid, its count said. Every **key** of the wiki (the app's, the CLI's, a
process's own) keeps its wikis in a folder of its own: a key never opens,
writes over nor removes another's, and a wiki its own key cannot open is
**left as it is** (French *laissé tel quel*), said, until the person forgets
it. One **writer** at a time per wiki, between processes too (the wiki's
**lock**, French *verrou*: a second writer waits, then is refused before
anything is paid); `status` reads without it. Without the key, the status
knows **counts** only (pages, parts, a part's size to a 4 KiB block), never
which file changed. The wikis of the same folder under **other keys** (a key
made again, another program's) are left as they are and said; only the
person's `subrosa-code wiki forget --others`, or the dock's button, forgets
them, once confirmed (how many and how much are told first), by descriptor and
never through a link. A forgetting cut short leaves its **remains** (French
*restes*: a mark, the state, the parts, no manifest, so no wiki): counted and
told with the other wikis, cleared by the same confirmed gesture, and finished
for the program's own key by a status. On Windows the same forgetting works by
path, and is safe in practice by the open lock that holds a folder still,
not by construction.
`code_wiki_ask` is the agent's way to it (MCP `subrosa_code`), the
dock's Wiki tab the person's. An answer is the repository's text (trust label
`repo`), never the person's word.
_Avoid:_ "documentation" (the repository's own), "summary" (the long-form
summary's), "memory" (the person's facts), "chunk" in prose for a part (the
code's word, not the reader's), "trial write" for what is asked before
anything is paid (the free space is read, nothing is written, sixth pass), "owner" for a key's folder (a
key has a folder; the person owns every one), "moved" (French *déplacée*) and
"ambiguous" for a citation, and "window" or "context" for what it keeps
(the fourth and second passes' words, removed by the fifth: no citation is
ever moved to another line), "stale"
for a citation to review (stale is the wiki's, when a file changed), "repo map" for the wiki (the
**repository map**, Aider's PageRank of definitions, is a measured option of
the answers, off unless the measure says otherwise).

**Phase** (of a run) — where a running run is, for a person following it
from elsewhere: **working** (a turn under way), **waiting** (on the person's
decision), **idle** (the turn ended, ready to read or to take another),
**ended**. Not the run's status (completed, failed, …), which says how it
ended.

**Step digest** — the run mirror's account of the last 20 steps: for each,
who made it, the tool, how many files changed and at most three of their
names, relative to the folder, and its cost. Never a diff.
_Avoid:_ "step summary" ("summary" is the long-form summary's).

**Approval request** — what a supervised run waits on, as the phone sees it:
the run, the call's id, the tool, a summary of the command with every
secret-shaped word masked, the **binding hash**, a nonce and an expiry, one
sealed `code_approval_requests` row written by the device that runs the run
(lot C6.2, ADR-0130 addendum). It authorises nothing where it lands.
_Avoid:_ "prompt", "permission" (the runtime's words for its own card).

**Approval decision** — the phone's answer to an approval request, `once` or
`deny`, carrying the request's fields and signed by its **approval key**.
The desktop applies it only when it matches its own record of the approval
(never the row's), the nonce never served, the expiry by its clock has not
passed and the signature verifies; anything else is refused, recorded and
logged, and the request stays open at the desk.

**Binding hash** — the hash an approval is of: the tool, the hash of the
call's full arguments and each part of the question the code rules
answered, as the desktop judged them.

**Approval key** — a P-256 key a phone makes (in its Secure Enclave behind
Face ID, as the phone declares; in the keychain on a simulator), whose
public half travels as a sealed row. It signs approval decisions on a desk
only once the person **accepted** it there, comparing its **fingerprint**
on both screens; the acceptance stays on that desk. Not the account's
passkey, and not the vault key.
_Avoid:_ "trusted device" (the vault already admits devices; this is one
desk's trust in one key).

**Phone turn** — what the person says or types to a supervised run from the
phone: an **instruction** or a **stop**. It travels as a row the phone writes
and signs with its approval key at once, judged on the desk like an approval
decision, against facts the desk holds (its run, the text it will hand over,
a nonce that never served, an expiry at most ten minutes away). It reaches the
run as the person's turn, marked "From your phone"; anything that fails never
reaches it.
_Avoid:_ "remote prompt", "message" (a chat message is the desk's own).

**Intent** (of a phone instruction) — the one sentence and the list of files
the run states before it acts on an instruction from the phone. The phone
reads it (aloud, if asked) and confirms it or corrects it with an approval
decision. Until it is confirmed the run is under a **hold**: every tool that
changes anything is refused, the reads are not. Silence past its time is a
refusal, and stops the run's turn.
_Avoid:_ "plan" (Plan mode's file), "preview".

**Engine** — what runs a run: Hermes (shipped with the app), later Claude
Code or opencode (installed by the person). Not the model.

**Editor session** — a thread an editor (Zed, a JetBrains IDE) opens with
Sub Rosa through `subrosa-code acp` (lot C8.7, ADR-0142): one process of
its own, with a CLI run's environment, on the folder the editor names,
read-only unless the person approved it outside the editor. It ends with
its tab. Its run keeps a CLI run's provenance journal: an approval relayed
to the editor is journaled as the person's answer (or the deadline's).
_Avoid:_ "ACP engine" for the session (the engine is Hermes), "IDE mode".

**Attempt** — planned, not shipped (lot C5.3 is still `todo` in the parity
matrix): one execution of the same run in a worktree of its own, with
another model or engine, so several can be compared and one kept. Each has
its own timeline. Not a **team tree**, which is one card's worktree.
_Avoid:_ "branch" (git's branch), "try".

**Tool row** — one tool call of a run in the chat, drawn from its code
events (lot C2.1): a read with its file and lines, a search with its count
and hits, a modification with its compact diff, strategy (an **approximate
edit** when its text was not found exactly), formatter and diagnostics, a
command with its exit code and its output in a terminal that only reads.

**Run budget** — a run's ceiling in dollars, counted from what Carpe Diem
metered on its completions, earlier invocations included (in the app, the
completions' tokens priced with Carpe Diem's table, estimated from
characters and shown "≈" on a rail that reports no usage; $2.00 until the
person sets it). Once it is reached the agent may call no tool and is told to
conclude with what is left to do, so the run ends on an answer, over the
budget by that answer's completions (three at most) and what was in flight.

**Passthrough** (of a run) — the loopback address an external engine
(Claude Code) sends its model requests to instead of Anthropic's: the app
relays each one to Carpe Diem with the person's key, which the engine never
holds, refuses a model off Carpe Diem's priced text list, and counts every
answer against the run budget, an answer whose usage is lost at the most it
could have cost (lot C4.2, ADR-0128). Not the sidecar, which serves the
app's own requests.
_Avoid_: "proxy" (the egress proxy of lot C4.1 is another thing), "relay"
in copy.

**Egress proxy** (of a run) — the loopback proxy a run whose jail is its own
(the code CLI's runtime, an external engine) reaches the network through,
and through nothing else: its profile allows only the run's loopback ports.
It opens the run's list (declared hosts that serve it, and the names the
person allowed for this run), refuses the machine, its network and the
cloud metadata whatever the list says, judges the addresses it resolved
itself, and writes one ledger row per connection (lot C4.1, ADR-0127).
_Avoid_: "firewall", "allowlist" in copy ("hosts this run may open").

**Code mode runtime** — the runtime process of its own a chat in Code mode
gets while its run is followed (lot C4.1b, ADR-0127 addenda): its own home
(`hermes-code-<run id>`, holding its conversation alone, taken in and given
back by the app), its own jail over that home and the run's folder, its
run's egress proxy, its own completion proxy and relay token, a closed
environment, stopped by the reaper when Code mode stops. The chats without
Code mode keep the shared runtime; a chat in Code mode never falls back to
it. What comes back from its home is admitted against the **handoff
record** (`code-handoff/<run id>.json`, kept by the app outside every jail:
the ids given, their parents, the conversation's revision), never trusted
as written.
_Avoid_: "sandbox" for it alone (every jailed runtime is sandboxed), "agent
process" in copy.

**Notes relay** — the app's loopback relay through which a jailed runtime
reaches the notes' MCP server (`june_context`), which the app runs outside
the jail under a profile of its own: the jail no longer reads the app's data
folder (lot C4.1b, ADR-0140 addendum).
_Avoid_: "proxy" (the egress proxy and the provider proxy are other things).

**Stand-in** (of a credential) — what a run's commands see in place of a
variable the person declares secret for the run (`--mask-env`): a value made
for the run that authenticates nothing. Undeclared credentials are not
masked: they are absent, the run's environment being a closed list. The proxy refuses it wherever it can
read it; it never puts the real value back (ADR-0127).
_Avoid_: "placeholder token", "fake token" in copy ("masked credential").

**Run guards** — what refuses a call of a run, apart from the person's
rules: the third identical call in a row (same tool, same arguments) in a
turn, and every call once the run budget is reached (lot C1.6, ADR-0124
addendum). The runtime's own loop guardrails warn, at the values it ships. A refused call
does not run; the agent reads why.
_Avoid_: "doom loop" in copy ("the assistant repeats the same action").

**Kept output** — a tool's whole result, too long for the model, that the
runtime saved in a file and replaced with a preview; the tool row offers
"See the full output", and `subrosa-code` writes a `tool.output_saved` line
with the file's path.
_Avoid_: "persisted output" in copy.

**Step** — what one tool call that may modify the folder changed, kept in
the run's **timeline** and reversible; also what changed between two calls,
attributed to a background process an earlier call started or to the person
(**by hand**), and a **rewind**. Step 0 is the folder when the run started.
_Avoid:_ "snapshot" or "checkpoint" in copy (the snapshot is how a step is
taken, not what the person sees).

**Timeline** (of a run) — the run's steps in order, each a tree of the whole
folder in a shadow git store under the app's data folder, never in the
person's repository (ADR-0124). Not Hermes' own checkpoints, which stay off.

**By hand** — a change made outside every tool call while no background
process of the run was alive, nor had lived since the last call ended,
typically in the person's own editor. A rewind
never undoes it: the person's last version of the file stays, or comes back
when a call changed the file after them.

**Uncertain change** — a change the timeline cannot pin on one call for
sure: written while a background process of the run lived (the person's
editor or the process), a file a `patch` or `write_file` changed without
naming it, a file a call that lasted more than 30 seconds changed without
naming it, a guess between parallel calls, or a change reported by the end
of a call whose beginning never reached the app. A rewind keeps it like a
change by hand unless the person confirms it should be undone too.
_Avoid:_ "background change" for all of them (only the first is).

**Rewind** — returning the folder to a step: every file the timeline followed
goes back to that step's content, or away if the step did not have it,
except the files changed by hand since, the files **seen late** and,
unless asked, the uncertain changes. A rewind is a step too. It never
removes a **foreign `.git`**.
_Avoid:_ "restore" in copy for the whole folder (the review's "revert" is one
file).

**Rail** (of a run) — the run's steps in order in the app, each with its
files and its cost, and a way back to any of them for the code, the
conversation or both (lot C2.3). Steps in a row that show no file (the
timeline's partial steps) are one line, "N calls changed nothing visible".
_Avoid:_ "history", "checkpoints" in copy.

**Undone step** — a step a rewind took away: the folder after a rewind to
`m` is the folder after `m`, so every step off the chain that leads to the
last step is undone. The rail keeps it, folded and struck, and restoring it
is a rewind to the last step of its run.

**Going back in the conversation** — the runtime's `/undo` by whole
exchanges: returning to a step keeps the exchange its call belongs to and
removes every later one, the earliest removed message put back in the
composer. It cannot be restored; the code can.

**Foreign `.git`** — a `.git` that is no repository of the person's: not
the folder's own, nor a nested one known when the run started, nor one they
confirmed. Named, the step uncertain; a rewind never removes it, the person
does (`discard-git`, archived first; one that may predate the run, met at
the start or under a folder that could not be read, asks a second
confirmation). Its working files are ordinary files.
_Avoid:_ "the run's repository" (nothing proves who made it).

**Seen late** — a file first seen under a folder a snapshot of the run could
not read or left out, when that folder already stood at the step a rewind
goes back to: it may have been there all along, so the rewind never removes
it. A folder the agent made after the step, then hid, is not.

**Code event** — one line of what a run did (`CodeEvent`: `tool.completed`,
`terminal.output`, `usage`, …), the same whatever the engine; each engine
has an adapter that writes them (ADR-0123).
_Avoid:_ "Hermes event" for it (that is the chat's `JuneHermesEvent`).

**Check** (of a project) — a command the working folder itself declares to
test, lint or type-check it (a package.json script, a Makefile target, Cargo,
pytest, Go), detected by the app and run in the jail by the agent's
`run_checks` tool; the person confirms each one once per folder, by its
fingerprint (ADR-0125 addendum).
_Avoid:_ "CI", "pipeline", "hook" for it.

**Formatter** (after an edit) — the program the project configures to format
a file (biome, prettier, rustfmt, ruff, gofmt, shfmt), run in the jail right
after `write_file` or `patch`, inside the call's step.

**Secret file** (of a code run) — a file the agent's own list of names
calls a secret (`.env`, `.env.*`, keys, credentials, a credential folder;
never a file of source code, never a template like `.env.example`), or a
hard link to one. Reading one asks whatever the code rules say, and so
does a read the engine cannot resolve when the project holds one; only the
person's rule naming `secret_file` answers it, never a project's; its
content goes only to a model the catalog lists as running in a TEE, on
Carpe Diem's V1 endpoint (lot C3.5, ADR-0126 addenda of 2026-11-07). Under
the jail, the kernel refuses every read of one; an approved read is served
by the app (addendum of 2026-11-09). A conversation that received one, or
received the words of one (a search of past sessions, a delegated child),
is a **marked session**: the provider proxy sends its requests only to a
model in a TEE, from the marks it reads itself. A **served value** is a
value of a secret file the app let a model read, kept as keyed prints: no
request that carries it goes to a model outside a TEE. _Avoid:_
"sensitive file" for it (the Files panel's wider check), "the one list"
(the council's broader `SECRET_FILE_PATTERNS`), "private model" (the
catalog's `private` is a retention policy, not a TEE).

**Code rule** — what a call of a code run may do without asking: allow, ask
first or deny, for a tool and a pattern (`terminal "git checkout *"`, a
folder out of the project, a file tool's path), the same three answers as a
connector's **tool rule** (lot C3.1, ADR-0126). Sources in order: Sub Rosa's
defaults, the person's settings, then the project's own file, which counts
only once the person trusts the project (**project trust**, lot C3.2); the
last rule that matches wins, and none means ask. A shell command is judged
command by command and the strictest answer is the line's; what no rule
can read (`eval`, a computed program, `sh -c "$x"`, `sudo`) is always
asked about, and an allow decides only a command understood in full: its
options all in its schema's harmless list, no computed word or glob, every
path resolved inside the project. "Understood" is a positive description
(ADR-0126, third addendum): a closed grammar of the shell line, and one
reading of each command where every operand has a **role** (read,
written, entry, pattern, text, value; an unknown one is the strictest).
"Always" on a card keeps the rule the card shows, as the
person edited it; "this session" keeps it, in the app, for the session.
_Avoid:_ "permission" (an assistant's, ADR-0058), "policy", "allowlist" in
copy.

**Learned rule** (French *règle apprise*) — a rule Sub Rosa proposes from
the person's review of a code run (lot C8.5, ADR-0145): the parts they
reverted, the comments they wrote and the fixes they asked for. Either an
**instruction**, a **code rule** that asks first or denies, never allows
(applied as an overlay that only makes an answer stricter), or a
**reminder**. An instruction is one **paragraph** of the person's comment
(what they wrote between two line breaks; no punctuation cuts it), copied
exactly as they wrote it, negations and all, as a bullet under a fixed
heading ("From your reviews", in the person's language), into the
**project's context file**: the file the agent's runtime loads in that
folder (`AGENTS.md`, or the `CLAUDE.md`, `.hermes.md`, `HERMES.md` or
`.cursorrules` it loads instead), never a new `AGENTS.md` that would hide it
(fourth pass, 2026-11-29). The model only names the paragraph by its number
in the comment as the app split it, and never writes or rewrites it. The
installed runtime itself is asked, before anything is written, which file it
loads and whether its injection scanner would block the file with the line
(the app's port of the scanner may only refuse in front of it); no runtime
to ask, nothing is written. Its card names the file and says which engines
read the line there. A code rule from the person's words is always proposed
beside the instruction of their paragraph, never instead of it. Its **basis** is what its card attributes it
to: the person's comment, or their reverts. Reverts alone never make an
instruction: the same refusal twice proposes a code rule that asks or
denies, or a reminder ("you reverted this twice; write the rule if you want
one"), which the person answers by writing the rule themselves. A rule is
proposed, never applied in silence: the person accepts, edits or refuses
it, and a refused one is not proposed again (compared through the
confusables skeleton of UTS #39, taken before any case folding). A line of
the file that only looks like the rule (`rnain` for `main`) is never taken for
it: the card shows both and asks. Text the agent or the repository wrote
never makes one. Each keeps the runs and gestures it comes from. A **review
signal** is one such gesture as the app recorded it. A rule whose chat was
deleted stays as the person answered it, and its card says so. _Avoid:_
"learned permission", "auto-rule", "instruction kind" (the kinds `never`,
`ask_before`, `avoid`, `prefer` and `always` were removed in the third
pass), "learned text" (an instruction has no text but the person's), "sentence"
for the unit of an instruction (it is a paragraph since the fourth pass), and
"memory" (the person's facts, ADR-0009).

**Path out of the project** (`external_directory`) — a path a call names
that, once `..`, `~` and links are followed, lies outside the working
folder; it is asked about, the path named, unless a code rule allows its
folder.

**Project trust** — the person's answer to what a working folder brings
that can run something or steer the agent (instruction files, the
project's code rules, hooks, commands, agents, skills, plugins, MCP
servers, imports out of the folder, git's hooks and the settings that run
a program, the hook folders a `core.hooksPath` names, `.husky/`,
`.githooks/` and direnv's `.envrc`): **trusted** or **read only** (lot
C3.2, ADR-0126 addenda). The person's terminal opens only for a project
trusted as it is now.
It is tied to a **fingerprint** of that content (what its consumers read,
links followed inside the folder, a parent's `.hermes.md` and git's
configuration included), kept by the app outside the folder, and asked
again when the fingerprint changes. Until the folder is trusted, none of it
runs or counts, the runtime included: the project's code rules are not
read, its builds, tests and scripts ask, a TypeScript write (which the
runtime then checks with the folder's own `tsc`) asks, so do the package
managers' version and list commands that load the folder's own files, git
finds no repository there (and the runtime gives no workspace snapshot),
its terminal, its background processes and every shell they start keep no
entry of `PATH` that finds a program of the folder (the person's shell
hooks and functions are cleared there and `PATH` is read-only, so `nvm use`
or a virtual environment's `activate` fail), the agent reads git through
Sub Rosa's confined `git_read` only,
the language servers are off, and its instruction files
reach the agent marked "not approved". The agent can always read the code. A folder
whose content cannot be checked in full stays read only.
_Avoid:_ "workspace trust", "allowlist", "permission" in copy; "approved"
for the folder (a rule or a card is approved, a folder is trusted).

**Project hook** — a command a trusted folder's `.claude/settings.json` (or
`settings.local.json`) runs at one of five moments of a run:
`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`
(lot C3.4, ADR-0126 addendum). The app runs it in the jail as a run of its
own, with a deadline, only in a folder trusted as it is now; it can refuse a call or ask about it, never
allow one the code rules hold back, and a hook that fails refuses.
_Avoid:_ "plugin" (a plugin is code another tool loads), "git hook" (git's
own, which Sub Rosa never runs).

**Project command** — a prompt template a trusted folder keeps in
`commands/*.md` (of `.claude/`, `.agents/`, `.opencode/`), offered in the
composer's slash menu (lot C3.3). Its `` !`cmd` `` runs in the jail when
the turn it was sent in begins, never in the app.
_Avoid:_ "skill" (a skill is the runtime's), "slash command" for it alone
(the composer's own commands are slash commands too).

**Delegation profile** — who `delegate_task` hands work to: `explore`
(read only) or `general` (every tool), shipped; or a trusted folder's agent. A child started under one
calls only its tools.

**Reference** — another repository a trusted folder names in
`references`, cited `@alias/file`, read-only, out of the project.

**Git panel** — Code mode's tab where the person stages, commits, makes a
branch, sets changes aside (the stash) and opens the branch's pull request
(lots C5.1 and C5.2). The app commits, outside the sandbox, only when the
person clicks: in Sandboxed mode the agent cannot write `.git`, so this is
how a run's work is committed. The change review serves as staging ("Stage
what I keep"). A commit waits while the review shows a repository that
appeared or a file that **runs on your side**, not reviewed yet. The app
never runs the repository's hooks: the person runs them by committing
from their terminal (the panel copies the message, never a command).
_Avoid:_ "source control", "the agent commits".

**Router** and **oracle** (lot C8.6, ADR-0149) — the router chooses a model
for a step of a run (`explore`, `plan`, `debug`, `edit`, `verdict`) from
written rules and the live catalog; privacy is its **floor** (never below the
run's own model, a TEE for a secret) and cost never buys it down. A model
passed over is named with its cause; none remains, a refusal says so. The
router is an experiment: its rules stay `measured: false` and no live session
applies it (the gate was not passed, ADR-0149). The
**oracle** is the `ask_oracle` tool: advice from a stronger model, its
ceiling held on the run's budget before the call, its answer untrusted text
(`agent`) that approves and grants nothing.
_Avoid:_ "fallback model", "smart routing", "the oracle decides".

**Meeting spec** — what a meeting note's transcript gives a code run (lot
C8.4, ADR-0146): its decisions, constraints, acceptance criteria, open
questions and the files it points at, as fields. A model proposes it on the
person's click (every turn masked first), the person reads, edits and
accepts it on a folder they chose, and the chat it starts runs in Plan mode;
that run's runtime has no notes' server and no user memory, so the spec is
its one input. The pull request opened from that chat cites the task's own
random **reference** (`mt-…`, linked to the note on this device only) and
the passage's times, never the note's id nor a word of the meeting. The
whole spec is untrusted text: it reaches the run inside C8.1's labels, and
Auto asks the person for every action of such a run until they write to it
themselves; the spec typed back to the run (an edit, a rewind, a paste)
is never their words, known by the **spec's prints** (its words, and the
runs of three words and lines of its message, folded then salted hashes
kept in the task's row); a turn with any of it is **fragmented**, no
request of the person at all, and a branch of the chat
inherits its origin. A line that approves, allows or asks for a mode is
**set aside** as hygiene, and so is a line copied word for word. The spec
lives in the app's memory while it is read; the task's row keeps prints and
places only, and goes with its note. Still one note: no meeting object.
_Avoid:_ "ticket", "meeting task" as a thing of its own, "issue".

**Studio request** — an asset a code run asks the Studio for (lot C8.9,
ADR-0148): an **iOS app icon set** (every size an iPhone and iPad app
wants, opaque, with its `Contents.json`, in a folder named `*.appiconset`)
or one **image** (a PNG of a width and height). The agent first gets a
**quote** (`studio_asset_quote`: the model it names, the price from the
operator's table, the files; free, nothing written), then asks for it
(`studio_asset_generate`); the app shows the quote on a **Studio card** in
the run bar, and only the person's **Generate** spends, within what the
run's budget has left, the cost counted in the run. The files are made and
written by the app, in the step of the call that asked, as changes to
review. What comes back to the agent is untrusted text (`other`). A secret
file never goes to the Studio, the CLI is never asked, and no other model
is ever tried. Not a Studio job: nothing reaches the gallery.
_Avoid:_ "generated asset" for the request, "the agent generates an image",
"media" for it (media is the Studio's own, ADR-0008).

### Connectors and skill packs (fork)

**Connector** — another service the assistant may read and act in: a remote
MCP server, or the built-in Google, Microsoft or GitHub (ADR-0092). Its
definition (name, address, the person's **tool rules**) synchronises; its
access never does, it is in each device's keychain. Every runtime reaches it
through the app's own client: agent-lite directly, Hermes through the app's
`subrosa_connectors` MCP server, so one sign-in per device serves both. A
custom assistant reaches only the connectors its **connector grant** names.
_Avoid:_ "integration", "plugin", "app" (an MCP server is not an "app" in
copy; the "interactive view" is).

**Tool rule** — what one connector tool may do: allow (runs), ask first (a
**connector call** waits as a card until the person approves), or off. A
tool nobody ruled on follows its server's hint: reading runs, anything else
asks. A code run's tools have their own, by pattern: the **code rule**.
_Avoid:_ "permission" (an assistant's, ADR-0058), "scope" (OAuth's).

**Connector grant** — an assistant's permission to use one connector, a
`connector:<id>` entry in its tools (ADR-0092 addendum, ADR-0058). Without
one, an assistant reaches no connector.
_Avoid:_ "connector scope" (an OAuth scope is the service's).

**Device sign-in** — signing in by typing a short code on the service's own
page (GitHub, RFC 8628) while the app waits, for a service that registers no
client by itself and whose app cannot hold a secret.

**Connector call** — one call the assistant made or asked to make through a
connector, a `connector_calls` row with its result, shown under the reply as
a `subrosa:connector` card. A pending call is the durable proposal behind an
"ask first"; approving claims it once and runs it.

**Interactive view** — the HTML a connector tool returns as a `ui://`
resource, drawn in a sandboxed frame (`subrosa:app`) that can reach only its
server's origin and talks to the app through a checked bridge.
_Avoid:_ "widget", "mini app", "canvas" (the editable draft).

**Connector trigger** — "when this happens" for an assignment: a new
calendar event, a new message matching a search, a new item a connector
lists, or a resource it says changed. Looked at while the app is open on the
device that runs the assignment; the first look only learns.
_Avoid:_ "webhook", "automation".

**Skill pack** — a `SKILL.md` made portable (name, description, body, the
tools it narrows a turn to), synchronised as a definition and read by
agent-lite: described every turn, loaded with `load_skill`, or picked with
`/name` at the start of a phone message. A desktop Hermes skill is not a
skill pack until it is imported as one.
_Avoid:_ "plugin", "prompt template".

### Sharing in (fork)

**Share inbox** — the folder in the app group container where the iOS
share extension leaves a manifest (a link, a file or a text) for the app
to act on once, through `subrosa://share/<id>` (ADR-0048). Not a queue the
app polls, not storage: consumed on open, deleted after.
_Avoid:_ "shared folder" (nothing is shared with anyone), "import queue".

### The desktop around the app (fork)

**Agent browser** — a Chromium-family browser the person already has,
started by the app in a profile of its own, that the desktop agent drives
one site at a time with their consent (ADR-0094). The person watches it and
can Stop it; it never types a password or a card number.
_Avoid:_ "headless browser" (it is a window the person sees), "web fetch"
(that reads a page without a browser, `june_web`).

**Site (agent browser)** — a registrable domain (`example.co.uk`), the unit
the person allows. Not a host, not a URL.

**Chat bar** — the floating field a system-wide shortcut opens, where a
question is asked without switching to Sub Rosa; its chat is an ordinary
chat ("Open in Sub Rosa").
_Avoid:_ "launcher", "spotlight" (Spotlight is macOS's own search, which
the notes also feed).

**What I'm looking at** — the app the person was in, its window title, the
text selected there and, on request, one window's picture, attached to a
question as a removable chip, read only on a click (ADR-0094).
_Avoid:_ "screen capture" for the whole feature (a picture is the optional
part), "context" alone (overloaded).

**Browser extension** — the Chromium and Firefox extension that asks the
desktop app about the page the person is reading, adds a passage or an answer
to a note, and saves the page's link to the Library. It talks only to the app
on the same computer, through the native messaging host the app registers,
never to a server (ADR-0100), and only once paired. It holds no Carpe Diem key
and no account session; the desktop app answers.
Installed today by loading it unpacked; store listings are an external gate.
_Avoid:_ "plugin", "add-on" in copy (Firefox's word, but one name across
browsers), "Office add-in" (another thing), "agent browser" (the browser the
desktop agent drives).

**Browser pairing** — the consent that lets one browser extension ask the
desktop app anything: a six-digit code shown in Settings › Browser extension,
typed into the extension, traded for a token bound to that extension
(ADR-0100). Registering the host only lets the browser start the relay;
pairing is what the app checks.
_Avoid:_ "login" (no account is involved), "connection" for the pairing
itself (the port connects and disconnects all the time).

### The app in your language (fork)

**Sentence (copy)** — a thing a person can read on screen, written in
English in the code and passed through `t()`; the English sentence is its
key in the catalog (ADR-0047).
_Avoid:_ "string" for copy (a string is data; a sentence is read),
"message id" (there are none).

**Catalog** — `src/locales/<locale>.json`, the sentences of one language,
keyed by the English sentence. Complete or the test is red.
_Avoid:_ "translation file" (it is a catalog: the whole set, gated).

**Language choice** — "System" or one of the six interface languages
(English, French, German, Italian, Spanish, Brazilian Portuguese), chosen per
device in Settings and applied before the first render (ADR-0047 and its
addenda). Distinct from the
transcription language (what the model should expect to hear).
_Avoid:_ "locale" in copy (the person picks a language, not a locale).

### Health and finances (fork)

**Measure** — one kind of health reading the person can pick: steps, sleep,
heart rate, resting heart rate, workouts, weight (ADR-0099). Picked per
device; each measure has its own sync switch.
_Avoid:_ "metric" in copy (it is the code's word), "permission" (the system
grants it; the person picks a measure).

**Health day** — one measure on one local calendar day, as the app keeps it
(`health_days`): a step total, minutes asleep counted on the morning the
night ended, an average heart rate with its range. The app never keeps the
store's raw samples.
_Avoid:_ "sample" (HealthKit's and Health Connect's word for one reading).

**Statement** — a file the person exported from their bank (CSV, OFX or QFX,
camt.053) and read into the app. It is not an **import**: an import is a
note, and a statement becomes **transactions**, never a note.
_Avoid:_ "import" for the file (that word names a note), "bank sync" (no bank
is ever contacted), "aggregator".

**Transaction** — one booking from a statement: a day, a signed amount in
minor units, a description, its **category**. Read again from an overlapping
statement it is recognised by its dedup key, never added twice.
_Avoid:_ "operation", "entry" (the budget engine's words for its own ledger).

**Category / rule / suggestion** — where a transaction's money went. A
**rule** files every transaction whose description or payee matches; the
person's own choice always wins over a rule. A **suggestion** is a category
the model proposed that waits until the person accepts or declines it.
_Avoid:_ "auto-categorised" (nothing is filed on the model's word alone).

**Budget engine** — the household's separate budget program on the home
server. The app reaches it only through files the person carries
(transactions CSV, `rules.json`), never a call.

## Account and synchronisation vocabulary

These terms describe the optional account implementation, not a production launch.
See [ADR-0049](docs/adr/0049-accounts-synchronise-ciphertext-without-hosting-inference.md),
[ADR-0050](docs/adr/0050-vault-admission-uses-an-out-of-band-secret.md)
and [ADR-0069](docs/adr/0069-the-account-gives-birth-to-a-carpe-diem-device-key.md).

**Sub Rosa account**: the identity shared by the website and the apps.
Distinct from the user's Carpe Diem account, credits, API key, and local sidecar session.

**Vault**: the client-encrypted content and provider configuration,
decryptable by approved devices or through the recovery kit. Signing in to an
account alone does not confer the ability to decrypt its vault.

**Approved device**: an installation explicitly given access to the vault key
through recovery or pairing. A browser can be admitted too, with the web delivery trust boundary
described in the proposal. Revocation cannot erase previously downloaded data.

**Synchronisation**: exchanging durable, versioned user data between devices,
including conflict handling and deletions. Distinct from archive import/export.

**Revision (sync)**: one version of a synchronised object as the service
holds it: an identifier the service mints, time-ordered, an authenticated
parent, a kind, and the ciphertext. _Avoid_: confusing it with a note
rewrite's "revision" (the writing surface) or a shared project's epoch head.

**Head (sync)**: the revision this device holds as current for an object
(`account_sync_heads`). The service keeps its own heads per object; a push
whose parent is not a head leaves a **sibling** head there.

**Outbox**: the rows of local changes waiting to leave this device, one
unsent snapshot per object rewritten in place by the triggers, sealed into
ciphertext under a frozen operation id when they go. **Inbox**: the revisions
received, kept with their ciphertext, applied or waiting.

**Tombstone**: the revision that records a deletion. It carries the object's
kind and an authenticated `deleted` flag; the service never reads it.

**Cursor**: the sequence this device has received up to, committed with the
inbox rows of each page.

**Parked revision**: a received revision this build cannot read (a table or
column a newer build wrote), set aside as an issue in lane `inbox` so the
stream goes on; "Retry blocked items" after an update re-admits it
([ADR-0108](docs/adr/0108-a-later-deletion-wins-and-what-it-took-can-be-restored.md)).

**Clean deletion**: a remote deletion that applies locally the way this
device's own delete would, with no review card: nothing of the object or its
children waits to leave this device (rows parked by an issue do not count),
no child was revised after it, and it is at least as recent as the local
head: it is the head, its parent is the head, it acknowledged the head, or
it was minted after it
([ADR-0072](docs/adr/0072-a-clean-remote-deletion-is-applied-not-reviewed.md),
[ADR-0108](docs/adr/0108-a-later-deletion-wins-and-what-it-took-can-be-restored.md)).

**Divergent deletion**: a remote deletion this device cannot apply on its
own: it holds an unsent change to the object or to one of its children, or a
child was revised after the deletion, or the head is an edit minted after the
deletion was decided. It is kept as a review card ("deleted on another
device, version preserved"). _Avoid_: "conflict" for a clean deletion, which
is not a disagreement.

**Recently deleted**: the notes and memories a deletion took in the last
thirty days, listed from the journal this device keeps (the tombstone that is
the head and the last live revision before it). "Restore" writes that
revision back as a live child of the tombstone, on every device. Text only:
a deleted note's recordings and transcripts do not return. _Avoid_: "trash",
which would be a column on every table.

**Account storage** (the account's room): what the account holds against its
quota, journal and files together. Files stop short of the quota by the
**journal reserve**, so text always has room
([ADR-0110](docs/adr/0110-the-account-keeps-inside-its-quota-and-text-never-waits-for-files.md)).
"Full" means the service refused something for room; the device then waits
for room instead of asking again. _Avoid_: "disk", "cloud storage", which
read as this device's space.

**Compact copy**: the form a file is kept in by the account once every app
reads it: a recording as a 16 kHz mono WAV (the device that recorded keeps
its original) and every chunk in the binary envelope. _Avoid_: "compressed",
which promises a codec the app does not use.

**Recording retention**: how long a recording stays after its note is
transcribed, chosen once for the account and applied by every device to its
own copy and to the account's
([ADR-0112](docs/adr/0112-recordings-leave-a-chosen-age-after-transcription.md)).
The note keeps its transcript. _Avoid_: "archive", which promises the audio
is somewhere.

**Release** (of a chunk): giving a stored chunk back to the service so its
bytes leave the quota. Only a chunk nothing on the device still names is
released, a day after its file was deleted or a week after nobody named it.
_Avoid_: "purge", "garbage collection" in the interface.

**Review card** (conflict card): a revision kept for a person to answer,
because it crossed this device's own work. Answering it sends a resolution
that names what it acknowledged.

**Wait** (long wait): `GET /api/v1/sync/wait`, a request the service holds
until the account's journal moves, which is how a device learns of a change
within a second instead of at the next poll
([ADR-0109](docs/adr/0109-changes-arrive-by-waiting-not-polling.md)).

**Work continuity**: retrieving the same user-visible history and results and
continuing compatible work on another device. Distinct from transferring a
live runtime or executing a task on a hosted service.

**Execution owner**: the device authorised to advance a particular task. Sharing
its progress does not authorise every receiving device to run that task again.

**Share**: one note published as an envelope the service cannot open, readable
by whoever holds its link, until a deadline it is given when it is made
([ADR-0053](docs/adr/0053-a-share-is-a-dated-envelope-the-server-cannot-open.md)).
Distinct from the **share inbox**, which is how something gets *in* from the
phone's share sheet, and from **synchronisation**, which carries your own work
between your own devices.
_Avoid:_ "public note" (it is not listed or findable, only reachable),
"published" (nothing is published), "shared folder", "collaboration" (a share
is read once by someone else, not a second author).

**Share link**: the whole URL, including everything after the `#`. The part
after the `#` is the key, it never reaches the service, and it is what makes
the link a bearer credential rather than an address.
_Avoid:_ "share URL" when only the address is meant (half a link opens nothing).

**Publication**: a note, a canvas, a profile or an assistant made public on
purpose, in the clear, with no end date, until it is unpublished
([ADR-0097](docs/adr/0097-a-publication-is-plaintext-the-service-renders-on-an-origin-of-its-own.md)).
_Avoid_: "share" for it; a share is sealed and dated, a publication is neither.

**Page** (published page): one note or canvas as the service rendered it at the
last publish, at `/p/<slug>` on the publication origin. "Publish changes"
replaces it; unpublishing deletes it.

**Site (published site)**: an ordered set of one account's pages with a home page and
navigation. Its address is its home page's.

**Public profile**: the opt-in page `/u/<handle>` listing what one account
published. A page never names its author; a profile lists, it does not
attribute.

**Catalog listing**: an assistant definition published to the public catalog,
with only the references the publisher ticked. "Add to Sub Rosa" imports it as
an ordinary assistant, with the permissions the importer chose.

**Publication origin**: the host public pages are served from, apart from the
account origin, so content anybody wrote never shares its cookies or vault.

**Takedown**: the operator hiding public content with its tool, recorded so an
identical copy is refused and three suspend publishing. Distinct from
unpublishing, which is the owner's.

**Assignment** (French copy: *mission*): a standing goal the assistant
works on again and again, on a cadence, on the one device the row names, and
only while an app is open there, the menu bar included (ADR-0091). It has an
autonomy ("ask before anything leaves the device" or "act within these
tools"), the tool groups it may use, a **results inbox** where each run waits
for Approve or Reject with feedback the next run reads, and a history. A
missed slot runs once, late, and says so.
_Avoid:_ "agent" alone (the assistant is the agent), "job" (Studio's),
"routine" (a desktop Hermes cron job the person set up directly), "task"
alone (the agent's chat record).

**Scheduled task** (French copy: *tâche programmée*): an assignment whose
results need no review: it runs on its cadence and notifies. The phones'
answer to the desktop's routines, kept in the same rows as assignments.
_Avoid:_ "routine" for the phone's (that word stays with Hermes cron),
"reminder" (nothing is reminded, something is done).

**Run** (of an assignment): one execution, a row in `assignment_runs` that
answers one slot. Running, to review, approved, rejected, done or failed.
On the desktop it rides a one-shot Hermes cron job, on the phone an
agent-lite chat.
_Avoid:_ "research run" (deep research's), "session" (Hermes').

**Errand**: one of your devices asking another of your devices to fetch a
link, because that one has the extractor and this one cannot
([ADR-0054](docs/adr/0054-an-errand-runs-on-the-device-that-has-the-means.md)).
Addressed to a named device, accepted only where its owner switched errands
on, run once, and perishable. The only synchronised object that is an
instruction rather than a record.
_Avoid:_ "job" or "task" (those are Studio's and the agent's, and both are
records of work already done), "remote import" (nothing is remote: the import
happens on your own machine), "queue" (an errand is addressed, not taken).
An errand can also ask a device to run one of the account's assignments now
(`subrosa://assignment/<id>`, ADR-0091).

**Connector relay**: a connector call a browser tab cannot make, made for it
by one of the person's own apps
([ADR-0107](docs/adr/0107-a-connector-a-tab-cannot-reach-is-an-errand-to-an-open-app.md)).
The app files an **offer** (`connector_relays`: which connector, which tools,
under which rule) only while its owner switched on "Run connectors for my
browser"; the tab sends each call as a **connector errand**
(`connector_errands`), addressed, single use, and perishable within minutes,
and the answer comes back in the same row.
_Avoid:_ "proxy" (nothing passes through the account service, which only
carries ciphertext), "remote connector" (the connector is the person's own,
on their own machine).

**Device key** (French copy: *clé d'appareil*): a `cdm_` key that one device
obtained from Carpe Diem because its Sub Rosa account vouched for it
([ADR-0069](docs/adr/0069-the-account-gives-birth-to-a-carpe-diem-device-key.md)).
It lives in that device's keychain only, is never shared into the vault, and
is revoked with the device. Every device key of an account draws on the same
Carpe Diem balance. Distinct from a **pasted key**, which the person created at
Carpe Diem themselves and which travels between devices through the vault.
_Avoid:_ "account key" (the account holds no key), "generated key" (Carpe Diem
creates every key; what differs is who asked), "shared key".

**Browser device** (French copy: *navigateur* in the device list, *utiliser ce
navigateur comme appareil* for the action): a browser admitted as a device of
its account ([ADR-0096](docs/adr/0096-a-browser-is-a-device.md)). It holds a
non-extractable WebCrypto key the service knows the public half of, was
admitted by another device's approval or the recovery key, and obtains a
**bounded device key**: a daily spending cap and a one week life, renewed while
it stays a device, refused on the router and x402. Revoked like any device.
_Avoid:_ "web session" (a session is not a device), "trusted browser" (nothing
is trusted beyond the admission), "web key" (it is a device key with a bound).

**Carpe Diem link**: Carpe Diem's record that a Sub Rosa account is one of its
accounts. Created on the first device key when Carpe Diem had no account for
that address, or confirmed by the person at Carpe Diem, with a code shown in
the app, when it already had one. Deleting the Sub Rosa account removes the
link, never the Carpe Diem account or its balance.
_Avoid:_ "Carpe Diem account" for the link itself (the account can exist
without it), "binding" (that word already names the account binding of the
local corpus).

**Top-up** (French copy: *recharge*, the button *Recharger*): buying Carpe
Diem credits, by card through Carpe Diem's payment page or in USDC at Carpe
Diem. Sub Rosa never takes the payment; it opens Carpe Diem's page and waits
for the balance to change. Distinct from **Carpe Diem credits**, which is what
a top-up adds to.
_Avoid:_ "purchase in Sub Rosa", "subscription" (nothing renews), "deposit"
(that is the on-chain USDC path only).

**Web reader**: the account website showing your own notes, read only, decrypted
in that tab. Same page and same decryptor as the share viewer, different door.
_Avoid:_ "web app", "web client" (it neither writes nor syncs). The web client
that does both runs in a **browser device** (ADR-0096).

**Web client** (French copy: *vos discussions* on the site): the chat at `/app`
on the account website, run in a **browser device** with its bounded device key
([ADR-0101](docs/adr/0101-the-web-client-runs-agent-lite-from-rusts-own-words.md)).
It reads and writes the account's chats, notes and memories as the app's own
rows, through the app's revision rules, and runs agent-lite's prompt and tools
in the tab. Distinct from the **web reader**, which only reads notes.
_Avoid:_ "web app" (it is the same Sub Rosa, not a second product), "online
mode" (the app is not offline without it).

**Office add-in** (French copy: *complément Office*): Sub Rosa in a Word, Excel
or PowerPoint task pane, a **browser device** of its own that reads nothing of
the account and proposes every change before making it
([ADR-0102](docs/adr/0102-an-office-task-pane-is-a-browser-device-whose-session-a-sign-in-window-carries.md)).
Its **sign-in window** is the Office dialog on the account origin that signs in
and carries the pane's few device calls when the pane's own frame has no
session (Office on the web). The window holds no key.
_Avoid:_ "plugin" or "extension" (the browser extension is another thing),
"Office integration" (it writes nothing to the account), "login popup" for the
sign-in window (it stays open to carry calls).

**Shared project** (code and service: **space**): a project several accounts
read and write, end-to-end encrypted, with its own members, chats, notes and
file texts ([ADR-0098](docs/adr/0098-a-shared-project-is-a-space-whose-key-changes-with-its-members.md)).
Sharing a project copies it into a space; the local project stays as it was.
"Space" is the protocol's and the service's word; the screens say "shared
project". A preview until an independent review of
[the protocol](docs/security/spaces-protocol.md).
_Avoid:_ "share" (a share is a dated read-only envelope for whoever holds a
link), "team", "workspace", "shared folder".

**Group chat**: a conversation in a shared project whose messages, and the
assistant's replies, reach every member. When someone asks the assistant,
their own device answers with their own key, and the reply says who paid.
_Avoid:_ "channel", "room".

**Identity** (identity keys): an account's X25519 and Ed25519 key pairs for
shared projects, the private halves sealed in the vault. One per account, not
per device. Distinct from the **device key** (ADR-0069, ADR-0096) and the
**vault key**.

**Epoch**: one stretch of a shared project's life with one membership and one
key. Every membership change starts a new epoch. A member removed at an epoch
keeps the keys of the epochs before it and none after.

**Head** (epoch head): the signed statement of an epoch's members and a
commitment to its key, chained to the previous head by hash. A device that
sees an older head than one it verified reports a **rollback**.

**Owner** (of a shared project): the account that created it, fixed for its
life. Only the owner invites, admits and removes; any member may leave.
_Avoid:_ "admin".

**Invitation link**: a link that admits one account to one shared project
once, within seven days, whose fragment carries a secret and the owner's
identity. Accepting it asks; the owner admits.
_Avoid:_ "share link" (that is ADR-0053's).

**Safety number**: sixty digits, twelve groups of five, computed from two
identities, the same on both devices. Compared out of band, matching numbers
mean nobody is in between.

## Charter vocabulary

The visual charter is [docs/design/charte.md](docs/design/charte.md); the values
live in `packages/design/primitives.css`, and
[ADR-0052](docs/adr/0052-the-surfaces-share-primitives-not-a-stylesheet.md) says
why they are shared as values rather than as a stylesheet.

**Display gold** — the recognisable gold (`--sr-gold-display`). Ornament, rules,
seals, very large display type, and the whole dark theme. It is a surface and a
shape; it never carries body text on the light ground, where it measures 2.32:1.
_Avoid:_ calling it "the accent" without saying which of the two.

**Ink gold** — the same family pushed until it carries text (`--sr-gold-ink`):
links, emphasised labels, button fills. In the apps it is `--brand-ink`, derived
from whatever accent is selected so the Appearance wheel cannot produce an
unreadable one.

**Accent** — the one themeable colour a person picks in Appearance (`--brand`).
Distinct from both golds: it is the input the two are read or derived from.
_Avoid:_ "brand colour" (the mark and the app icon are fixed; the accent is not).

**Ground** — the surface a screen is composed on: cream or ink. A screen may
bring its own, which is what the chat's opening does.
_Avoid:_ "background" when you mean which of the two palettes applies.

**The opening** — the mobile chat's empty state: the ambient clip, the greeting,
and the three openers. It exists only while the chat is empty and leaves at the
first message.
_Avoid:_ "splash" (it is not a loading screen; it is the chat), "hero" in UI copy.

## Flagged ambiguities

- **"proxy"** usually means **June API** (the thing in front of OpenAI /
  Venice), not a network proxy in the HTTP-CONNECT sense. Prefer **June API**.
  (June also runs a separate on-device **provider proxy** for identity
  stripping — qualify when you mean that.)
- **"transcribe"** is overloaded between **dictation** (short, latency-
  critical) and **note transcription** (long, batch). Always qualify which.
- **"credits"** in this fork means the units reported by Carpe Diem, distinct
  from a cost reported in USDC. Sub Rosa accounts do not own a separate credit
  balance. Do not apply the upstream OS Accounts integer conversion here.
- **"the session id"** is ambiguous — say **stored** (persistent, UI-facing) or
  **runtime** (live process) session id.
- **"the model"** never means Hermes — Hermes is the runtime; the model is the
  Venice-served LLM the runtime calls.
- **"channel"** is overloaded: a **Source** lane (mic/system), a **release
  channel** (stable/rc), or a WAV interleave channel. Qualify.
- **"video"** is overloaded between Studio **video generation** (one clip, one
  Carpe Diem call) and a **film** (a production of many shots, compiled from a
  shot list). Say which.
- **"media"** in fork code means Studio's generated media (`media_jobs`, the
  media proxy of [ADR-0008](docs/adr/0008-studio-media-proxy-in-tauri.md)),
  never an **import**. An imported file is media in English and an import in
  this codebase.
- **"bible"** means the local rows of persistent identities
  ([ADR-0032](docs/adr/0032-the-bible-is-local-rows-over-gallery-artifacts.md)).
  The remote studio had a server-side "bible" of its own, and it is gone: if a
  sentence needs to say which, the sentence is out of date.

- **"report"** is overloaded: a **bug report** (an issue filed with the
  user's own credential, ADR-0036), a **research report** (the note a deep
  research run writes, ADR-0089), an **import report** (what an import could
  not bring in), and a report of a published page (public content rules).
  Qualify every time.
- **"site"** is overloaded: a **site (agent browser)** is a registrable
  domain the person allows the agent browser to visit, a **site (published
  site)** is a set of published pages, and "the site" in docs and ops means
  the account website or the public website. Qualify which.

## Example dialogue

> **Dev:** "Can I add a Whisper model to the picker?"
>
> **PM:** "Sure, but make sure it has a **credit price** before you list it,
> otherwise **June API** rejects transcribe requests for that **upstream
> model**. The picker shouldn't show models the server can't price."
>
> **Dev:** "Got it. And the credit price covers both **dictation** and **note
> transcription**, right?"
>
> **PM:** "Yes, same per-second rate for the same model regardless of which
> surface called it. The **action slug** differs (`dictate_transcribe` vs
> `note_transcribe`) so we can split the bills, but the price comes from the
> same entry."
