# ADR-0179: Chat replies are read by a proven markdown parser

Date: 2026-12-05. Status: accepted. Builds on
[ADR-0024](0024-chat-blocks-are-in-band-fenced-json.md) (chat blocks)
and [ADR-0037](0037-the-note-body-round-trips-through-a-document-not-the-dom.md)
(the note's markdown seam). No migration.

## Context

A reply was drawn by two markdown readers written by hand: the desktop's
`renderMarkdownBlocks` in `AgentWorkspace.tsx` and the phone's
`simple-markdown.tsx`. Morgan saw a letter shown as code, a `subrosa:links`
block shown as raw JSON, and lists numbered from 1 again after a paragraph.
A corpus of 76 replies (`src/test/fixtures/chat-markdown-corpus.ts`) puts
numbers on it: the desktop reader misreads 56 of them, the phone's 53, and
both agree with CommonMark on 14. Among the misreadings: a fence opened by
any line starting with three backticks (the words of `` ```Madame``` ``
vanish), no `~~~` (read as strikethrough), `<ol>` without `start`, nested
lists flattened, bullets numbered on the phone, no setext heading, no
reference link, no footnote, entities left encoded, and a chat block refused
for JSON written on its fence line, a missing `v` or typographic quotes.

Fixing the two readers case by case is the road that produced them. Markdown
is a grammar with a specification and a test suite; the right reader is one
that passes it.

The plan Code (release 1.98.0) was still open on `feat/code-plan` when this
was written. The reader lands in new files only, unwired; its dependencies
go into `package.json` and `pnpm-lock.yaml` now, and the lockfile is
regenerated if the two branches meet at merge.

## Decision

1. **One reader for both shells**: `src/components/chat-markdown/ChatMarkdown.tsx`
   over `src/lib/chat-markdown/`, parsing with micromark and
   mdast-util-from-markdown with GFM (tables, task lists, strikethrough,
   autolink literals, footnotes), drawing React elements from the tree.
   No HTML from a reply reaches the page: raw HTML shows as the text it is
   (`<br>` alone becomes a break), links open only through
   `safeExternalHref` and `openExternalUrl`, a picture is a link under its
   description and is never fetched. Nothing writes a `style` attribute.
2. **Real dependencies, pinned.** `mdast-util-from-markdown` 2.1.0,
   `micromark-extension-gfm` 3.0.0 and `mdast-util-gfm` 3.1.0, at exact
   versions in `package.json`, so Dependabot and the audit see them and the
   lockfile carries their provenance. They are imported in one file,
   `src/lib/chat-markdown/parse.ts`; the renderer reads the tree through the
   minimal types in `mdast.ts`, not through `@types/mdast`.
3. **Loaded on demand.** The parser is 83 KB minified, 22.8 KB gzip in a
   Vite build, in its own chunk behind a dynamic `import()` (`parser.ts`),
   like `code-highlight`. Until it arrives a reply shows as plain
   paragraphs. The renderer itself is 4 KB gzip and its stylesheet 1.3 KB.
   In a browser build, `decode-named-character-reference` decodes a named
   entity by setting `innerHTML` on a detached `<i>`; micromark only hands
   it a name of 1 to 31 ASCII letters and digits, so nothing else can reach
   that element, and the app sets no Trusted Types policy it would break.
4. **Chat blocks through one seam.** A fenced block goes first to the
   surface's `renderFence` (it may decline), then to `resolveFence`, which
   reads `subrosa:*` fences leniently: JSON on the fence line (alone or
   continued in the body), `v` absent (read as 1), typographic double quotes
   and trailing commas mended. What still does not validate shows as code
   once the reply is done, and as the card's skeleton while it streams.
5. **`subrosa:document`** carries text meant to be copied or kept: a letter,
   an email, a post. Its title is the rest of the fence line (or `title` in a
   JSON body), its body is markdown, rendered as a page with Copy and, where
   the surface passes `onSaveDocument`, Save note. A document never holds
   cards. The prompt rule that sends prose there instead of into a code
   block is written with the wiring, in SOUL and agent-lite.
6. **Words never vanish.** A fence whose info string is not a language
   (`` ```Madame, ``) keeps those words at the head of the block; a table row
   is cut or padded to the header's width; an unknown or invalid block shows
   as its text.
7. **A single line break is a break.** Replies are messages, not wrapped
   source: paragraphs keep their line breaks (`white-space: pre-line`), as
   both former readers did.

## Consequences

- The corpus test is the gate: every case has a written reading, and the
  list of cases where each former reader differs is frozen, so the
  comparison is replayed rather than asserted once.
- Wiring is a separate change after 1.98.0: `MarkdownContent` in
  `AgentWorkspace.tsx` renders `ChatMarkdown` and loses `renderMarkdownBlocks`
  (about 270 lines); `SimpleMarkdown` becomes a wrapper; the catalogs gain
  "Save as a note"; CONTEXT.md gains "document (chat)"; `docs/index.md`
  gains this ADR. The frozen copy of the desktop reader in
  `src/test/fixtures/legacy-desktop-markdown.tsx` goes with it.
- The sources card (`subrosa:links`) shows its links as chips, title and
  site, the snippet and date in the tooltip, already in both current
  readers: a reply cites several sources, and a row each pushed the answer
  down.
- The app turns font synthesis off and its text face has no italic, so
  emphasis did not show anywhere. A reply allows the slanted form
  (`font-synthesis: style` on `em`); the rest of the app is unchanged.

## Alternatives rejected

- **Fix the two readers.** Each fix was a regex against a grammar with
  nesting, laziness and precedence rules; that is how 56 and 53 misreadings
  accumulated.
- **markdown-it, marked or remark-rehype with HTML output.** They produce
  HTML strings, which then need `innerHTML` and a sanitizer, and a CSP that
  allows it. The tree is drawn as React elements here; no string of markup
  is ever made.
- **Vendor a bundle until 1.98.0 lands**, to stay out of `package.json`.
  Tried first and dropped: copied third-party code hides its licence and
  provenance, escapes Dependabot and the audit, and fills the repository
  with generated code, all to avoid a lockfile conflict that regenerating
  the lockfile settles.
