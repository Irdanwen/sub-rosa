# ADR-0179: Chat replies are read by a proven parser, vendored until 1.98.0 lands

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
was written, and it modifies `package.json`, `pnpm-lock.yaml`, the six
catalogs, `AgentWorkspace.tsx`, `CONTEXT.md` and `docs/index.md`. The new
reader had to land without touching any of them.

## Decision

1. **One reader for both shells**: `src/components/chat-markdown/ChatMarkdown.tsx`
   over `src/lib/chat-markdown/`, parsing with micromark and
   mdast-util-from-markdown with GFM (tables, task lists, strikethrough,
   autolink literals, footnotes), drawing React elements from the tree.
   No HTML from a reply reaches the page: raw HTML shows as the text it is
   (`<br>` alone becomes a break), links open only through
   `safeExternalHref` and `openExternalUrl`, a picture is a link under its
   description and is never fetched. Nothing writes a `style` attribute.
2. **Vendored for now, a dependency later.** Until 1.98.0 is in main the
   parser is a reproducible bundle,
   `src/lib/chat-markdown/vendor/mdast-gfm.min.js`, written by
   `scripts/vendor-chat-markdown.mjs` from pinned versions (49 MIT packages,
   listed in `vendor/LICENSES.md`; the build is byte-identical when re-run).
   When the reader is wired in, the bundle is deleted and the same packages
   go into `package.json`; `parser.ts` is the only file that changes.
3. **Loaded on demand.** The parser weighs 121 KB minified, 36.5 KB gzip
   (most of it the named character references), so it rides in its own chunk
   behind a dynamic `import()`, like `code-highlight`. Until it arrives a
   reply shows as plain paragraphs. The renderer itself is 4 KB gzip and
   its stylesheet 1.3 KB.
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
  gains this ADR; the bundle becomes dependencies. The frozen copy of the
  desktop reader in `src/test/fixtures/legacy-desktop-markdown.tsx` goes
  with it.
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
- **Add the dependency now.** It edits `package.json` and the lockfile that
  1.98.0 also edits, for no gain before the reader is wired.
