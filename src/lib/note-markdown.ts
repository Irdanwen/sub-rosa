/**
 * Markdown <-> ProseMirror for the note body.
 *
 * A note is stored as markdown and edited as a ProseMirror document, so every
 * blur crosses this seam. What came before it converted markdown to an HTML
 * *string* and converted back by walking the rendered DOM, and it understood
 * five things: `#` headings (all flattened to level 1), flat bullets,
 * paragraphs, `**bold**` and `*italic*`. Everything else the schema can hold —
 * every list nesting, every ordered list, every quote, code block, rule, link
 * and strike — was silently deleted the moment the caret left the editor. The
 * bug was invisible only because the toolbar could not produce any of it.
 *
 * Three things make this version different, and they are the whole point:
 *
 * - **It serializes the document, not the DOM.** `htmlToMarkdown` walked
 *   `editor.view.dom` and collected every `<li>` with one flat
 *   `querySelectorAll`, which is why nesting could never survive. A document
 *   is a tree; walking it is recursive by construction, and decorations,
 *   placeholders and widgets are not in it at all.
 * - **It escapes.** A paragraph reading `- not a list` used to serialize
 *   verbatim and come back as a bullet. Text is escaped on the way out and
 *   unescaped on the way in, so the round trip is a fixed point.
 * - **It tracks open marks across text nodes** rather than wrapping each node
 *   independently, so `bold` followed by `bold+italic` cannot emit a run of
 *   asterisks that parses back as something else.
 *
 * ## The vocabulary, and why it stops where it does
 *
 * Headings 1 to 3, paragraphs, nested bullet, ordered and **task** lists,
 * blockquotes, fenced code, horizontal rules, hard breaks, **tables**; `bold`,
 * `italic`, `strike`, `code`, `link` and `highlight`. A task list is written
 * the way every other tool writes it (`- [ ]` / `- [x]`), a highlight as
 * `==text==` and a table as a GFM pipe table — none is CommonMark, all are
 * what a person pasting a note elsewhere expects. **`underline` is deliberately absent** — markdown has no underline,
 * so a mark the editor accepts and the file cannot hold is the exact bug this
 * module exists to remove. `NotePreview` disables it in StarterKit for the
 * same reason; highlight (which does have a representation) takes its place.
 *
 * Seven blocks go past CommonMark, each spelled the way a person reading the
 * file in another editor can still make out (ADR-0171 for the image files):
 *
 * - an **image of the note** (`noteImage`), on a line of its own:
 *   `![caption](note-asset:<id>){width=60%}`. The id names a file the app
 *   keeps, never a path; the width is optional. An image pointing anywhere
 *   else (`x.png`, `https://…`) is not an image of the note and stays text.
 *   A picture still being made is `![prompt](note-job:<id>)`, the id naming
 *   the durable generation that will become its file (ADR-0177); a node with
 *   both keeps the file and drops the job;
 * - a **callout**, as a GFM alert: a quote whose first line is `[!NOTE]`,
 *   `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` or `[!CAUTION]`;
 * - a **collapsible** (`details`), in exactly this shape and no other:
 *   `<details>` on its own line, `<summary>…</summary>` on the next, the
 *   body, then `</details>` on its own line. The summary is plain text, its
 *   `&`, `<` and `>` written as entities. No other HTML is read;
 * - **columns**: `:::columns`, then each column as `:::column` … `:::`, then
 *   a closing `:::`;
 * - a **page break**: `<!-- pagebreak -->`;
 * - a **table of contents**: `[[toc]]`. It holds nothing; the headings are
 *   read off the note when it is shown;
 * - a **link card**: a line holding only `<https://…>`.
 *
 * Each opens on a line that starts it, so a paragraph line spelled like one
 * is escaped in the first column, as `- not a list` is: `\<`, `\:::`,
 * `\[!NOTE]`, `\[[toc]]`.
 *
 * Anything else in the markdown — an HTML block, a footnote — is kept as
 * literal paragraph text rather than parsed or dropped. It is not rendered,
 * but the user's characters survive, which is the property that matters.
 *
 * ## Tables
 *
 * A table is written as a pipe table, every column padded to its widest cell
 * so the file reads as a grid in a plain editor too. It opens on a line that
 * starts with `|` followed by a delimiter row with as many cells, and runs
 * until the first line that does not start with `|`. A paragraph line that
 * starts with a pipe is escaped (`\|`) for the same reason `- not a list` is.
 * Inside a cell a pipe is escaped, and a code span is read whole, so a pipe in
 * code needs no escape. A body row longer than the header widens the table
 * rather than losing its last cells.
 *
 * ## Line breaks
 *
 * A single newline inside a block is a `hardBreak`, and a `hardBreak`
 * serializes back to a single newline. CommonMark would call that a soft break
 * and render it as a space; we render it as a break, so treating it as one
 * keeps what the user sees and what the file says in agreement, with no
 * trailing-backslash noise in a file the agent also reads.
 *
 * ## What markdown cannot hold, and what happens to it
 *
 * Some editor states have no spelling in a file, so they are normalized on the
 * way out rather than written and lost on the way back in. Each one drops
 * nothing a reader could see:
 *
 * - **A hard break at the edge of a block** — leading or trailing — is the
 *   block's own boundary, not a line break, and a blank first or last line
 *   ends the block instead of living inside it. Dropped.
 * - **Consecutive hard breaks** are a blank line, which likewise ends a block.
 *   Collapsed to one.
 * - **A hard break in a heading** becomes a space: a heading is one line.
 * - **Trailing whitespace on a line** is invisible, means "hard break" to
 *   CommonMark, and a line of nothing but spaces would read back as a blank
 *   line and split the block. Trimmed, except inside a code block, where
 *   spacing is content.
 * - **A block with nothing left in it** is dropped: a blank line is how
 *   markdown separates blocks, so it cannot also be one.
 * - **Two adjacent lists of the same kind** read back as one. Nothing between
 *   them survives to say otherwise, in this format or in CommonMark, and a
 *   renumbered `1.` after a `3.` does not split a list.
 * - **A table cell is one line**: a hard break in it becomes a space, as in a
 *   heading, and whitespace at either end of the cell is trimmed. The cell
 *   schema already holds one paragraph only, so nothing else can be lost.
 * - **A table's first row is its header** and every other row is its body:
 *   markdown has no header column and no headerless table. A column's
 *   alignment is its header cell's, and a `|` in a cell's link target is
 *   written `%7C`, the same address.
 * - **A container keeps its shape when it is empty.** A callout, a column and
 *   a collapsible's body are never dropped: emptied, each holds one empty
 *   paragraph, because the block itself is what the reader sees. A callout's
 *   kind is one of the five GFM kinds, `note` when it is anything else.
 * - **A caption and a summary are one line**: a line break in either becomes
 *   a space.
 * - **An image's width is a whole percentage from 10 to 100**, rounded and
 *   clamped; no width means the image's own. Its id keeps only letters,
 *   digits, `.`, `_` and `-`, and an image whose id is left empty is dropped:
 *   it names no file.
 * - **A link card's address** has its whitespace and angle brackets
 *   percent-encoded, the same address. One that is not `http:` or `https:` is
 *   not a card the file can hold, and becomes a paragraph holding the address.
 *
 * `src/test/note-markdown.test.ts` reimplements these rules independently and
 * asserts that they are the *only* difference a round trip can make.
 */

import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import type { JSONContent } from "@tiptap/react";

/** Headings deeper than this collapse onto it: the note styles define three. */
export const MAX_HEADING_LEVEL = 3;

/* ------------------------------------------------------------------ *
 * Escaping
 * ------------------------------------------------------------------ */

/**
 * Characters that always carry meaning inline, wherever they appear.
 *
 * Deliberately short. `~`, `[` and `]` are *conditionally* special and are
 * handled below instead: escaping them unconditionally would put a backslash
 * in front of every `[t:12]` chapter marker, every `[1]` reference and every
 * stray tilde in every note, to defend against a construction that needs a
 * closing delimiter to exist at all.
 */
const INLINE_SPECIALS = /[\\`*_]/;

/** A run of one or more backticks, used to size a code span's fence. */
const BACKTICK_RUN = /`+/g;

/**
 * Escape text so it survives a parse unchanged.
 *
 * Three tiers, because a backslash the reader can see is a cost:
 *
 * - **Always**: `\`, a backtick, `*`, and `_` outside a word. Each of these
 *   opens something on its own. Intra-word underscores are left alone —
 *   escaping `snake_case` would also mean a search of the note for
 *   `snake_case` no longer finds it — and the parser will not open emphasis
 *   on a `_` that follows a word character.
 * - **Conditionally**: `~` and `=` only when doubled (a lone tilde is a tilde
 *   and a lone equals sign is an equals sign), and `]` only where it would
 *   close a link, which is before a `(` or anywhere inside a link's own text.
 *   `[` is never escaped: without a closing `](` it means nothing, so
 *   `[t:12]` and `[1]` stay readable.
 * - **In the first column**: the block markers, which is why a paragraph
 *   reading `- not a list` comes back as a paragraph.
 */
function escapeMarkdownText(
  text: string,
  atLineStart: boolean,
  insideLink: boolean,
  inCell = false,
): string {
  let escaped = "";
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (char === "|" && inCell) {
      escaped += "\\|";
      continue;
    }
    if (INLINE_SPECIALS.test(char)) {
      const intraWord =
        char === "_" &&
        index > 0 &&
        index + 1 < text.length &&
        /\w/.test(text[index - 1]) &&
        /\w/.test(text[index + 1]);
      escaped += intraWord ? char : `\\${char}`;
      continue;
    }
    if ((char === "~" || char === "=") && text[index + 1] === char) {
      escaped += `\\${char}`;
      continue;
    }
    if (char === "]" && (insideLink || text[index + 1] === "(")) {
      escaped += "\\]";
      continue;
    }
    escaped += char;
  }
  if (atLineStart) {
    escaped = escaped
      .replace(/^([#>+|<-])/, "\\$1")
      .replace(/^(\d+)([.)])/, "$1\\$2")
      // The openers of the blocks past CommonMark, and only those: a line
      // reading `[1]` or `:` is left alone.
      .replace(/^:(?=::)/, "\\:")
      .replace(LINE_START_BRACKET, "\\[");
  }
  return escaped;
}

/** A `[` that would open a callout marker or a table of contents. */
const LINE_START_BRACKET = /^\[(?=!(?:note|tip|important|warning|caution)\]|\[toc\]\])/i;

/* ------------------------------------------------------------------ *
 * Serialize: ProseMirror -> markdown
 * ------------------------------------------------------------------ */

/** Marks in the order they nest, outermost first. `code` is not here: it has
 * no plain delimiter pair (the fence is sized from the content) so it is
 * emitted whole, innermost, by {@link renderInline}. */
const MARK_ORDER = ["link", "highlight", "bold", "italic", "strike"] as const;

type OrderedMark = { type: string; attrs?: Record<string, unknown> };

/** An open mark, plus the delimiter character actually chosen for it, so the
 * closer cannot disagree with the opener. */
type ActiveMark = OrderedMark & { char: string };

function orderedMarks(
  marks: readonly { type: { name: string }; attrs: Record<string, unknown> }[],
) {
  const ordered: OrderedMark[] = [];
  for (const name of MARK_ORDER) {
    const found = marks.find((mark) => mark.type.name === name);
    if (found) ordered.push({ type: name, attrs: found.attrs });
  }
  return ordered;
}

function sameMark(a: OrderedMark, b: OrderedMark) {
  if (a.type !== b.type) return false;
  if (a.type !== "link") return true;
  return a.attrs?.href === b.attrs?.href;
}

/** How wide the delimiter run for a mark is. `link` is bracketed, not run-based. */
function delimiterWidth(type: string) {
  return type === "italic" ? 1 : 2;
}

/** The delimiter character a mark writes with. Strike and highlight have one
 * spelling each, and neither shares an alphabet with anything else. */
function markChar(type: string) {
  if (type === "strike") return "~";
  if (type === "highlight") return "=";
  return EMPHASIS_CHAR;
}

/**
 * The delimiter character every emphasis mark writes with.
 *
 * Always an asterisk, and that is a decision rather than an oversight.
 * Markdown offers `_`/`__` as a second spelling, and reaching for it to keep a
 * closing run from touching an opening one looks necessary until you follow
 * the runs through: because no emphasis run is shared between two text nodes
 * (see {@link renderInline}), every run the serializer writes is closed by a
 * run of its own width, and a parser that consumes runs greedily from the left
 * splits a merged `*****` back into the `***` and the `**` that made it.
 * Underscore would buy nothing, cannot be used next to a word character
 * anyway, and would put `__bold__` in a file that a person and a model both
 * read.
 */
const EMPHASIS_CHAR = "*";

function openMark(mark: ActiveMark) {
  if (mark.type === "link") return "[";
  return mark.char.repeat(delimiterWidth(mark.type));
}

function closeMark(mark: ActiveMark, inCell = false) {
  if (mark.type !== "link") return mark.char.repeat(delimiterWidth(mark.type));
  const href = typeof mark.attrs?.href === "string" ? mark.attrs.href : "";
  // A pipe would end the cell, wherever it sits; `%7C` is the same address.
  return `](${encodeLinkTarget(inCell ? href.replace(/\|/g, "%7C") : href)})`;
}

/** Wrap a URL that would otherwise end the link destination early. */
function encodeLinkTarget(href: string) {
  if (!href) return "";
  return /[\s()<>]/.test(href) ? `<${href.replace(/([<>])/g, "\\$1")}>` : href;
}

/** A code span, fenced with one more backtick than its longest inner run, and
 * padded when the content would otherwise touch the fence. */
function renderCodeSpan(text: string) {
  let longest = 0;
  for (const run of text.match(BACKTICK_RUN) ?? []) longest = Math.max(longest, run.length);
  const fence = "`".repeat(longest + 1);
  const pad = text.startsWith("`") || text.endsWith("`") || text.trim() !== text ? " " : "";
  return `${fence}${pad}${text}${pad}${fence}`;
}

/**
 * Serialize a block node's inline content.
 *
 * `allowBreaks` is false for a block markdown writes on one line — a heading,
 * a table cell. A hard break there becomes a space: the characters survive,
 * which is the promise, and a heading spanning two lines is not something the
 * file can say. `inCell` additionally escapes pipes, and skips the first-column
 * escapes: a cell is read as inline text, never as a block.
 */
function renderInline(parent: ProseMirrorNode, allowBreaks = true, inCell = false): string {
  let out = "";
  let lineHasContent = false;
  const active: ActiveMark[] = [];

  function closeDownTo(depth: number) {
    for (let index = active.length - 1; index >= depth; index -= 1) {
      out += closeMark(active[index], inCell);
    }
    active.length = depth;
  }

  // A break is only a line break when it has content on both sides: at either
  // edge of the block it is the block's own boundary, and markdown has no way
  // to say otherwise.
  const children: ProseMirrorNode[] = [];
  parent.forEach((child) => {
    children.push(child);
  });
  const isBreak = (node: ProseMirrorNode) => node.type.name === "hardBreak";
  const firstContent = children.findIndex((child) => !isBreak(child));
  const lastContent = children.reduce(
    (found, child, index) => (isBreak(child) ? found : index),
    -1,
  );

  children.forEach((child, index) => {
    if (isBreak(child)) {
      if (index < firstContent || index > lastContent) return;
      // Consecutive breaks are a blank line, which ends a block.
      if (isBreak(children[index - 1])) return;
      if (!allowBreaks) {
        // Close first: a space written while `bold` is still open lands
        // inside the delimiters and comes back as part of the bold text.
        closeDownTo(0);
        if (out && !out.endsWith(" ")) out += " ";
        lineHasContent = true;
        return;
      }
      closeDownTo(0);
      out += "\n";
      lineHasContent = false;
      return;
    }

    const text = child.isText ? (child.text ?? "") : (child.textContent ?? "");
    if (!text) return;

    const target = orderedMarks(child.marks);
    // Only the link is carried across a text-node boundary. Sharing an
    // emphasis run with the next node is what produces an asymmetric
    // sequence — `**` opened, `*` then `**` closed — and reading those back
    // takes the full CommonMark delimiter stack. Closing the group and
    // reopening it costs a few characters in a note nobody writes by hand,
    // and makes every run the serializer emits its own mirror.
    const common =
      active.length > 0 &&
      target.length > 0 &&
      active[0].type === "link" &&
      sameMark(active[0], target[0])
        ? 1
        : 0;
    closeDownTo(common);
    for (let index = common; index < target.length; index += 1) {
      const type = target[index].type;
      const opened: ActiveMark = { ...target[index], char: markChar(type) };
      out += openMark(opened);
      active.push(opened);
      lineHasContent = true;
    }

    if (child.marks.some((mark) => mark.type.name === "code")) {
      out += renderCodeSpan(text);
    } else {
      out += escapeMarkdownText(
        text,
        !lineHasContent && !inCell,
        active.some((mark) => mark.type === "link"),
        inCell,
      );
    }
    lineHasContent = true;
  });

  closeDownTo(0);
  // Whitespace at the end of a line is invisible, means "hard break" in
  // CommonMark, and a line of only spaces would read back as a blank line.
  return out.replace(/[ \t]+(?=\n|$)/g, "");
}

/** Prefix every line of a rendered block, including the blank ones. */
function prefixLines(block: string, first: string, rest: string) {
  return block
    .split("\n")
    .map((line, index) => {
      const prefix = index === 0 ? first : rest;
      return line ? `${prefix}${line}` : prefix.trimEnd();
    })
    .join("\n");
}

const LIST_NODES = new Set(["bulletList", "orderedList", "taskList"]);

function isListNode(node: ProseMirrorNode) {
  return LIST_NODES.has(node.type.name);
}

/** Render each child of `parent` to its own markdown block. */
function renderBlocks(parent: ProseMirrorNode): string[] {
  const blocks: string[] = [];
  parent.forEach((child) => {
    blocks.push(renderBlock(child));
  });
  return blocks;
}

/** Join a list item's blocks: a nested list hugs the line above it, so a tight
 * list stays tight; anything else takes the usual blank line. */
function joinItemBlocks(item: ProseMirrorNode) {
  let out = "";
  item.forEach((child, _offset, index) => {
    if (index > 0) out += isListNode(child) ? "\n" : "\n\n";
    out += renderBlock(child);
  });
  return out;
}

function renderBlock(node: ProseMirrorNode): string {
  switch (node.type.name) {
    case "paragraph":
      return renderInline(node);

    case "heading": {
      const level = Math.min(Number(node.attrs.level) || 1, MAX_HEADING_LEVEL);
      const text = renderInline(node, false);
      return `${"#".repeat(level)} ${text}`.trimEnd();
    }

    case "horizontalRule":
      return "---";

    case "codeBlock": {
      const language = typeof node.attrs.language === "string" ? node.attrs.language : "";
      const body = node.textContent;
      let longest = 2;
      for (const run of body.match(/^`{3,}/gm) ?? []) longest = Math.max(longest, run.length);
      const fence = "`".repeat(longest + 1);
      return `${fence}${language}\n${body}\n${fence}`;
    }

    case "blockquote": {
      const inner = renderBlocks(node).join("\n\n");
      return prefixLines(inner, "> ", "> ");
    }

    case "bulletList": {
      const items: string[] = [];
      node.forEach((item) => {
        items.push(prefixLines(joinItemBlocks(item), "- ", "  "));
      });
      return items.join("\n");
    }

    case "taskList": {
      const items: string[] = [];
      node.forEach((item) => {
        const box = item.attrs.checked ? "- [x] " : "- [ ] ";
        // Continuations indent by the bullet, not by the box: see the note in
        // `matchListMarker`.
        items.push(prefixLines(joinItemBlocks(item), box, "  "));
      });
      return items.join("\n");
    }

    case "orderedList": {
      const start = Number(node.attrs.start) || 1;
      const items: string[] = [];
      node.forEach((item, _offset, index) => {
        const marker = `${start + index}. `;
        items.push(prefixLines(joinItemBlocks(item), marker, " ".repeat(marker.length)));
      });
      return items.join("\n");
    }

    case "table":
      return renderTable(node);

    case "noteImage":
      return renderNoteImage(node);

    case "callout": {
      const marker = `[!${calloutKind(node.attrs.kind).toUpperCase()}]`;
      const inner = renderContainer(node);
      return prefixLines(inner ? `${marker}\n${inner}` : marker, "> ", "> ");
    }

    case "details": {
      let summary = "";
      const body: ProseMirrorNode[] = [];
      node.forEach((child) => {
        if (child.type.name === "detailsSummary") summary = child.textContent;
        else body.push(child);
      });
      const inner = body
        .map(renderBlock)
        .filter((block) => block.length > 0)
        .join("\n\n");
      return [
        "<details>",
        `<summary>${encodeSummary(summary)}</summary>`,
        ...(inner ? ["", inner] : []),
        "",
        "</details>",
      ].join("\n");
    }

    case "columns": {
      const columns: string[] = [];
      node.forEach((column) => {
        const inner = renderContainer(column);
        columns.push(inner ? `:::column\n${inner}\n:::` : ":::column\n:::");
      });
      return [":::columns", ...columns, ":::"].join("\n");
    }

    case "pageBreak":
      return PAGE_BREAK_LINE;

    case "tableOfContents":
      return TOC_LINE;

    case "linkCard": {
      const href = typeof node.attrs.href === "string" ? node.attrs.href : "";
      if (isCardAddress(href)) return `<${encodeCardAddress(href)}>`;
      // Not an address a card can hold: the characters survive as text.
      return escapeMarkdownText(href, true, false).replace(/[ \t]+$/, "");
    }

    default:
      // A node this module does not know how to write is still the user's
      // text: keep the characters rather than dropping the block.
      return node.isTextblock ? renderInline(node) : node.textContent;
  }
}

/** A container's blocks, the empty ones left out: a blank line is how the
 * file separates blocks, so it cannot also be one. */
function renderContainer(node: ProseMirrorNode) {
  return renderBlocks(node)
    .filter((block) => block.length > 0)
    .join("\n\n");
}

/* ---- Blocks past CommonMark --------------------------------------- */

/** The five GFM alert kinds, in the order GitHub lists them. */
export const CALLOUT_KINDS = ["note", "tip", "important", "warning", "caution"] as const;
export type CalloutKind = (typeof CALLOUT_KINDS)[number];

export function calloutKind(value: unknown): CalloutKind {
  const kind = typeof value === "string" ? value.toLowerCase() : "";
  return (CALLOUT_KINDS as readonly string[]).includes(kind) ? (kind as CalloutKind) : "note";
}

/** How a note names one of its images in the file. */
export const NOTE_ASSET_SCHEME = "note-asset:";

/** How a note names a picture still being made (ADR-0177). */
export const NOTE_JOB_SCHEME = "note-job:";

/** The characters an image id may hold: what the app writes is a UUID and an
 * extension, and nothing that could leave the folder it names. */
const ASSET_ID_CHARS = /[^A-Za-z0-9._-]/g;

export function cleanAssetId(value: unknown) {
  return typeof value === "string" ? value.replace(ASSET_ID_CHARS, "") : "";
}

/** A width the file can hold: a whole percentage from 10 to 100, or none. */
export function imageWidth(value: unknown): number | null {
  const width = typeof value === "number" ? value : Number.NaN;
  if (!Number.isFinite(width)) return null;
  return Math.min(100, Math.max(10, Math.round(width)));
}

function oneLine(text: string) {
  return text.replace(/\r\n?|\n/g, " ");
}

/** A caption between `![` and `]`: a bracket or a backslash is escaped, and
 * nothing else, so the caption reads as itself in any editor. */
function escapeCaption(caption: string) {
  return oneLine(caption).replace(/([\\[\]])/g, "\\$1");
}

function unescapeCaption(caption: string) {
  return caption.replace(/\\([\\[\]])/g, "$1");
}

function renderNoteImage(node: ProseMirrorNode) {
  const asset = cleanAssetId(node.attrs.asset);
  const job = asset ? "" : cleanAssetId(node.attrs.job);
  if (!asset && !job) return "";
  const target = asset ? `${NOTE_ASSET_SCHEME}${asset}` : `${NOTE_JOB_SCHEME}${job}`;
  const alt = typeof node.attrs.alt === "string" ? node.attrs.alt : "";
  const width = imageWidth(node.attrs.width);
  return `![${escapeCaption(alt)}](${target})${width === null ? "" : `{width=${width}%}`}`;
}

/** A summary is the text of an HTML element, so it is written with entities. */
function encodeSummary(summary: string) {
  return oneLine(summary).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function decodeSummary(summary: string) {
  return summary.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
}

export function isCardAddress(href: string) {
  return /^https?:\/\/\S/i.test(href);
}

/** Whitespace and angle brackets would end the address early; percent-encoded
 * they are the same address. */
function encodeCardAddress(href: string) {
  return href.replace(/[\s<>]/g, (char) => encodeURIComponent(char));
}

const PAGE_BREAK_LINE = "<!-- pagebreak -->";
const TOC_LINE = "[[toc]]";

type CellAlign = "left" | "center" | "right" | null;

function cellAlign(cell: ProseMirrorNode | undefined): CellAlign {
  const align = cell?.attrs.align;
  return align === "left" || align === "center" || align === "right" ? align : null;
}

/** One cell's text: its blocks on one line. The schema holds one paragraph per
 * cell, so the join only matters to a document built against another one. */
function renderCell(cell: ProseMirrorNode) {
  const parts: string[] = [];
  cell.forEach((child) => {
    parts.push(child.isTextblock ? renderInline(child, false, true) : child.textContent);
  });
  return parts
    .map((part) => part.trim())
    .filter(Boolean)
    .join(" ");
}

function delimiterCell(width: number, align: CellAlign) {
  if (align === "left") return `:${"-".repeat(width - 1)}`;
  if (align === "right") return `${"-".repeat(width - 1)}:`;
  if (align === "center") return `:${"-".repeat(width - 2)}:`;
  return "-".repeat(width);
}

/** A pipe table, padded so its columns line up in a plain editor too. */
function renderTable(table: ProseMirrorNode): string {
  const rows: string[][] = [];
  const aligns: CellAlign[] = [];
  table.forEach((row, _offset, rowIndex) => {
    const cells: string[] = [];
    row.forEach((cell) => {
      if (rowIndex === 0) aligns.push(cellAlign(cell));
      cells.push(renderCell(cell));
    });
    rows.push(cells);
  });
  const columns = Math.max(1, ...rows.map((cells) => cells.length));
  const widths = Array.from({ length: columns }, (_unused, column) =>
    Math.max(3, ...rows.map((cells) => (cells[column] ?? "").length)),
  );
  const line = (cells: string[]) =>
    `| ${widths.map((width, column) => (cells[column] ?? "").padEnd(width)).join(" | ")} |`;
  const [header = [], ...body] = rows;
  return [
    line(header),
    `| ${widths.map((width, column) => delimiterCell(width, aligns[column] ?? null)).join(" | ")} |`,
    ...body.map(line),
  ].join("\n");
}

/** The note body as markdown. The only writer of a note's stored content. */
export function docToMarkdown(doc: ProseMirrorNode): string {
  return renderContainer(doc).trim();
}

/* ------------------------------------------------------------------ *
 * Parse: markdown -> ProseMirror
 * ------------------------------------------------------------------ */

const HEADING = /^ {0,3}(#{1,6})\s+(.*)$/;
const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`]*)$/;
const RULE = /^ {0,3}(?:-{3,}|\*{3,}|_{3,})\s*$/;
const QUOTE = /^ {0,3}> ?(.*)$/;
const LIST_ITEM = /^(\s*)(?:([-*+])|(\d{1,9})([.)]))(\s+)(.*)$/;
const TABLE_ROW = /^ {0,3}\|/;
const TABLE_DELIMITER_CELL = /^:?-+:?$/;
const NOTE_IMAGE =
  /^ {0,3}!\[((?:\\.|[^\\\]])*)\]\(note-(asset|job):([A-Za-z0-9._-]+)\)(?:\{width=(\d{1,3})%\})?\s*$/;
const CALLOUT_MARKER = /^\s*\[!(note|tip|important|warning|caution)\]\s*$/i;
const DETAILS_OPEN = /^ {0,3}<details>\s*$/i;
const DETAILS_SUMMARY = /^ {0,3}<summary>(.*)<\/summary>\s*$/i;
const DETAILS_CLOSE = /^ {0,3}<\/details>\s*$/i;
const COLUMNS_OPEN = /^ {0,3}:::\s*columns\s*$/i;
const COLUMN_OPEN = /^ {0,3}:::\s*column\s*$/i;
const CONTAINER_CLOSE = /^ {0,3}:::\s*$/;
const PAGE_BREAK = /^ {0,3}<!--\s*pagebreak\s*-->\s*$/i;
const TOC = /^ {0,3}\[\[toc\]\]\s*$/i;
const LINK_CARD = /^ {0,3}<(https?:\/\/[^\s<>]+)>\s*$/i;

/** A line that is one whole block past CommonMark, or opens or closes one. */
function startsExtendedBlock(line: string) {
  return (
    NOTE_IMAGE.test(line) ||
    DETAILS_OPEN.test(line) ||
    DETAILS_CLOSE.test(line) ||
    COLUMNS_OPEN.test(line) ||
    COLUMN_OPEN.test(line) ||
    CONTAINER_CLOSE.test(line) ||
    PAGE_BREAK.test(line) ||
    TOC.test(line) ||
    LINK_CARD.test(line)
  );
}

type ListMarker = {
  indent: number;
  ordered: boolean;
  /** A bullet whose text opens with a checkbox. `null` for every other item. */
  checked: boolean | null;
  start: number;
  contentIndent: number;
  rest: string;
};

/** `- [ ] ` and `- [x] `, the spelling every other tool uses. */
const TASK_BOX = /^\[([ xX])\]\s+(.*)$/;

function matchListMarker(line: string): ListMarker | null {
  const match = LIST_ITEM.exec(line);
  if (!match) return null;
  const [, indentText, bullet, digits, , spacing, rest] = match;
  const indent = indentText.length;
  // Four spaces past the marker is a code block's indentation, not content.
  const spacingWidth = Math.min(spacing.length, 4);
  const markerWidth = (bullet ? 1 : digits.length + 1) + spacingWidth;

  const box = bullet ? TASK_BOX.exec(rest) : null;
  if (box) {
    // The checkbox is content, not part of the marker, so an item's
    // continuation is indented by the bullet alone. That is what GFM does, and
    // it is what a checklist pasted from anywhere else looks like: two spaces
    // under the dash, not six under the text.
    return {
      indent,
      ordered: false,
      checked: box[1] !== " ",
      start: 1,
      contentIndent: indent + markerWidth,
      rest: box[2],
    };
  }

  return {
    indent,
    ordered: !bullet,
    checked: null,
    start: bullet ? 1 : Number(digits),
    contentIndent: indent + markerWidth,
    rest,
  };
}

function leadingSpaces(line: string) {
  const match = /^\s*/.exec(line);
  return match ? match[0].length : 0;
}

/** True when this line opens a block and therefore ends a paragraph. */
function startsBlock(line: string) {
  if (!line.trim()) return true;
  return (
    HEADING.test(line) ||
    FENCE.test(line) ||
    RULE.test(line) ||
    QUOTE.test(line) ||
    matchListMarker(line) !== null ||
    startsExtendedBlock(line)
  );
}

/**
 * A table row's cells, trimmed. A backslash escape and a code span are read
 * whole, so neither an escaped pipe nor a pipe in code ends a cell; the escape
 * itself is left for the inline parser, which reads the cell next.
 */
function splitTableRow(line: string): string[] {
  const source = line.trim();
  const cells: string[] = [];
  let cell = "";
  let index = source.startsWith("|") ? 1 : 0;
  // Whether the last thing read was a pipe: a row's closing pipe opens no cell.
  let closed = index === 1;
  while (index < source.length) {
    const char = source[index];
    if (char === "|") {
      cells.push(cell.trim());
      cell = "";
      index += 1;
      closed = true;
      continue;
    }
    closed = false;
    if (char === "\\" && index + 1 < source.length) {
      cell += source.slice(index, index + 2);
      index += 2;
      continue;
    }
    if (char === "`") {
      const run = /^`+/.exec(source.slice(index))?.[0] ?? "`";
      const closing = source.indexOf(run, index + run.length);
      const end = closing === -1 ? index + run.length : closing + run.length;
      cell += source.slice(index, end);
      index = end;
      continue;
    }
    cell += char;
    index += 1;
  }
  if (!closed) cells.push(cell.trim());
  return cells;
}

/** The column alignments a delimiter row declares, or null when the line is
 * not one for a header of `columns` cells. */
function tableDelimiter(line: string | undefined, columns: number): CellAlign[] | null {
  if (line === undefined || !TABLE_ROW.test(line)) return null;
  const cells = splitTableRow(line);
  if (cells.length !== columns || !cells.every((cell) => TABLE_DELIMITER_CELL.test(cell))) {
    return null;
  }
  return cells.map((cell) => {
    const left = cell.startsWith(":");
    const right = cell.endsWith(":");
    if (left && right) return "center";
    if (left) return "left";
    return right ? "right" : null;
  });
}

/** True when a table opens here: a pipe row, then a delimiter row as wide. */
function isTableStart(lines: string[], index: number) {
  const line = lines[index];
  if (!TABLE_ROW.test(line)) return false;
  const header = splitTableRow(line);
  return header.length > 0 && tableDelimiter(lines[index + 1], header.length) !== null;
}

function parseTable(lines: string[], from: number): { node: JSONContent; next: number } {
  const header = splitTableRow(lines[from]);
  const aligns = tableDelimiter(lines[from + 1], header.length) ?? [];
  const body: string[][] = [];
  let index = from + 2;
  while (index < lines.length && TABLE_ROW.test(lines[index])) {
    body.push(splitTableRow(lines[index]));
    index += 1;
  }
  const columns = Math.max(header.length, ...body.map((cells) => cells.length));
  const row = (cells: string[], type: "tableHeader" | "tableCell"): JSONContent => ({
    type: "tableRow",
    content: Array.from({ length: columns }, (_unused, column) => {
      const text = cells[column] ?? "";
      const align = aligns[column] ?? null;
      return {
        type,
        ...(align ? { attrs: { align } } : {}),
        content: [text ? { type: "paragraph", content: parseInline(text) } : { type: "paragraph" }],
      };
    }),
  });
  return {
    node: {
      type: "table",
      content: [row(header, "tableHeader"), ...body.map((cells) => row(cells, "tableCell"))],
    },
    next: index,
  };
}

function parseList(lines: string[], from: number): { node: JSONContent; next: number } {
  const first = matchListMarker(lines[from]);
  if (!first) throw new Error("parseList called off a list line");
  const items: JSONContent[] = [];
  let index = from;

  while (index < lines.length) {
    // Look past the blank lines a loose list puts between its items: stopping
    // at the first one would split one list into several, which is what the
    // note generator's own output looks like.
    let cursor = index;
    while (cursor < lines.length && !lines[cursor].trim()) cursor += 1;
    const marker = matchListMarker(lines[cursor] ?? "");
    if (
      !marker ||
      marker.indent !== first.indent ||
      marker.ordered !== first.ordered ||
      (marker.checked === null) !== (first.checked === null)
    ) {
      break;
    }
    index = cursor;

    const itemLines: string[] = [marker.rest];
    index += 1;

    while (index < lines.length) {
      const line = lines[index];
      if (!line.trim()) {
        // A blank line continues the item only when indented content follows.
        let ahead = index;
        while (ahead < lines.length && !lines[ahead].trim()) ahead += 1;
        if (ahead < lines.length && leadingSpaces(lines[ahead]) >= marker.contentIndent) {
          for (let blank = index; blank < ahead; blank += 1) itemLines.push("");
          index = ahead;
          continue;
        }
        break;
      }
      if (leadingSpaces(line) >= marker.contentIndent) {
        itemLines.push(line.slice(marker.contentIndent));
        index += 1;
        continue;
      }
      break;
    }

    let content = parseBlocks(itemLines);
    // Both `listItem` and a nested `taskItem` open on a paragraph: an item
    // that starts with a nested list still needs that slot filled.
    if (content.length === 0 || content[0].type !== "paragraph") {
      content = [{ type: "paragraph" }, ...content];
    }
    items.push(
      marker.checked === null
        ? { type: "listItem", content }
        : { type: "taskItem", attrs: { checked: marker.checked }, content },
    );
  }

  if (first.checked !== null) {
    return { node: { type: "taskList", content: items }, next: index };
  }
  const node: JSONContent = first.ordered
    ? { type: "orderedList", attrs: { start: first.start }, content: items }
    : { type: "bulletList", content: items };
  return { node, next: index };
}

function parseBlocks(lines: string[]): JSONContent[] {
  return parseBlockRange(lines, 0).blocks;
}

/** A container's blocks, never none: an emptied callout, column or collapsible
 * is still there, holding one empty paragraph. */
function containerContent(blocks: JSONContent[]): JSONContent[] {
  return blocks.length ? blocks : [{ type: "paragraph" }];
}

/**
 * The blocks from `from` on, up to the first line `stop` accepts at this
 * level, or the end. The stop line is not consumed: the container that asked
 * for it reads its own closer.
 *
 * Recursive descent is what lets containers nest. A column holding columns
 * reads the inner `:::column` and `:::` lines itself, so the outer one only
 * ever sees its own closer, and a closer inside a fenced code block is code.
 */
function parseBlockRange(
  lines: string[],
  from: number,
  stop?: (line: string) => boolean,
): { blocks: JSONContent[]; next: number } {
  const blocks: JSONContent[] = [];
  let index = from;

  while (index < lines.length) {
    const line = lines[index];

    if (!line.trim()) {
      index += 1;
      continue;
    }

    if (stop?.(line)) break;

    const extended = parseExtendedBlock(lines, index);
    if (extended) {
      blocks.push(extended.node);
      index = extended.next;
      continue;
    }

    const fence = FENCE.exec(line);
    if (fence) {
      const marker = fence[1][0];
      const language = fence[2].trim();
      const body: string[] = [];
      index += 1;
      while (index < lines.length) {
        const closing = FENCE.exec(lines[index]);
        if (closing && closing[1][0] === marker && closing[1].length >= fence[1].length) {
          index += 1;
          break;
        }
        body.push(lines[index]);
        index += 1;
      }
      blocks.push({
        type: "codeBlock",
        attrs: { language: language || null },
        content: body.length ? [{ type: "text", text: body.join("\n") }] : undefined,
      });
      continue;
    }

    if (RULE.test(line)) {
      blocks.push({ type: "horizontalRule" });
      index += 1;
      continue;
    }

    const heading = HEADING.exec(line);
    if (heading) {
      const level = Math.min(heading[1].length, MAX_HEADING_LEVEL);
      blocks.push({
        type: "heading",
        attrs: { level },
        content: parseInline(heading[2].trim()),
      });
      index += 1;
      continue;
    }

    if (QUOTE.test(line)) {
      const inner: string[] = [];
      while (index < lines.length) {
        const quoted = QUOTE.exec(lines[index]);
        if (!quoted) break;
        inner.push(quoted[1]);
        index += 1;
      }
      // A GFM alert: the quote's first line names its kind, alone.
      const marker = CALLOUT_MARKER.exec(inner[0] ?? "");
      if (marker) {
        blocks.push({
          type: "callout",
          attrs: { kind: calloutKind(marker[1]) },
          content: containerContent(parseBlocks(inner.slice(1))),
        });
        continue;
      }
      const content = parseBlocks(inner);
      blocks.push({
        type: "blockquote",
        content: content.length ? content : [{ type: "paragraph" }],
      });
      continue;
    }

    if (matchListMarker(line)) {
      const { node, next } = parseList(lines, index);
      blocks.push(node);
      index = next;
      continue;
    }

    if (isTableStart(lines, index)) {
      const { node, next } = parseTable(lines, index);
      blocks.push(node);
      index = next;
      continue;
    }

    // Paragraph: every following line until one that opens a block.
    const paragraph: string[] = [line];
    index += 1;
    while (index < lines.length && !startsBlock(lines[index]) && !isTableStart(lines, index)) {
      paragraph.push(lines[index]);
      index += 1;
    }
    blocks.push({ type: "paragraph", content: parseInline(paragraph.join("\n")) });
  }

  return { blocks, next: index };
}

/** The block past CommonMark that opens at `index`, or null when the line is
 * not one, in which case it is read as whatever else it is (text, mostly). */
function parseExtendedBlock(
  lines: string[],
  index: number,
): { node: JSONContent; next: number } | null {
  const line = lines[index];

  const image = NOTE_IMAGE.exec(line);
  if (image) {
    const width = image[4] === undefined ? null : imageWidth(Number(image[4]));
    const pending = image[2] === "job";
    return {
      node: {
        type: "noteImage",
        attrs: {
          asset: pending ? "" : image[3],
          job: pending ? image[3] : "",
          alt: unescapeCaption(image[1]),
          width,
        },
      },
      next: index + 1,
    };
  }

  if (PAGE_BREAK.test(line)) return { node: { type: "pageBreak" }, next: index + 1 };
  if (TOC.test(line)) return { node: { type: "tableOfContents" }, next: index + 1 };

  const card = LINK_CARD.exec(line);
  if (card) return { node: { type: "linkCard", attrs: { href: card[1] } }, next: index + 1 };

  const summary = DETAILS_OPEN.test(line) ? DETAILS_SUMMARY.exec(lines[index + 1] ?? "") : null;
  if (summary) {
    const text = decodeSummary(summary[1]);
    const body = parseBlockRange(lines, index + 2, (candidate) => DETAILS_CLOSE.test(candidate));
    return {
      node: {
        type: "details",
        content: [
          text
            ? { type: "detailsSummary", content: [{ type: "text", text }] }
            : { type: "detailsSummary" },
          ...containerContent(body.blocks),
        ],
      },
      // An unclosed collapsible runs to the end of the note.
      next: body.next < lines.length ? body.next + 1 : body.next,
    };
  }

  if (COLUMNS_OPEN.test(line)) {
    let cursor = index + 1;
    while (cursor < lines.length && !lines[cursor].trim()) cursor += 1;
    // `:::columns` with no column under it is not a layout: it stays text.
    if (cursor >= lines.length || !COLUMN_OPEN.test(lines[cursor])) return null;
    const columns: JSONContent[] = [];
    while (cursor < lines.length) {
      const current = lines[cursor];
      if (!current.trim()) {
        cursor += 1;
        continue;
      }
      if (COLUMN_OPEN.test(current)) {
        const column = parseBlockRange(lines, cursor + 1, (candidate) =>
          CONTAINER_CLOSE.test(candidate),
        );
        columns.push({ type: "column", content: containerContent(column.blocks) });
        cursor = column.next < lines.length ? column.next + 1 : column.next;
        continue;
      }
      // The closer of the whole layout, or something stray after the last
      // column, which ends it and is read as whatever it is.
      if (CONTAINER_CLOSE.test(current)) cursor += 1;
      break;
    }
    return { node: { type: "columns", content: columns }, next: cursor };
  }

  return null;
}

/** The note's markdown as a ProseMirror document. */
export function markdownToDoc(markdown: string): JSONContent {
  const content = parseBlocks((markdown ?? "").replace(/\r\n?/g, "\n").split("\n"));
  // `doc` is `block+`: an empty note still needs somewhere to type.
  return { type: "doc", content: content.length ? content : [{ type: "paragraph" }] };
}

/* ------------------------------------------------------------------ *
 * Inline parsing
 * ------------------------------------------------------------------ */

/** What a backslash may legally hide. Mirrors what {@link escapeMarkdownText}
 * writes, plus the block markers it escapes in the first column. */
const ESCAPABLE = /[\\`*~=[\]_#>+\-.)|<:]/;

type InlineMarkJson = { type: string; attrs?: Record<string, unknown> };

function textNode(text: string, marks: InlineMarkJson[]): JSONContent {
  if (!marks.length) return { type: "text", text };
  return { type: "text", text, marks: marks.map((mark) => ({ ...mark })) };
}

/** Advance past a code span or an escape, so a delimiter hidden inside one is
 * never mistaken for a closer. Returns the next index, or -1 to keep scanning
 * one character at a time. */
function skipOpaque(source: string, index: number): number {
  const char = source[index];
  if (char === "\\") return index + 2;
  if (char === "`") {
    const run = /^`+/.exec(source.slice(index))?.[0] ?? "`";
    const closing = source.indexOf(run, index + run.length);
    return closing === -1 ? source.length : closing + run.length;
  }
  return -1;
}

/** Position of the closing single-character delimiter, or -1. */
function findClosing(source: string, from: number, delimiter: string): number {
  let index = from;
  while (index < source.length) {
    const skipped = skipOpaque(source, index);
    if (skipped !== -1) {
      index = skipped;
      continue;
    }
    if (source.startsWith(delimiter, index)) return index;
    index += 1;
  }
  return -1;
}

/**
 * Position of a closing run of `char` at least `width` long, or -1.
 *
 * An underscore run additionally has to be a legal closer: CommonMark will not
 * close emphasis on an underscore followed by a word character, and neither
 * will we. That single rule is what lets `_` be used as a delimiter at all
 * around a word like `snake_case_word`, whose own underscores are left
 * unescaped so that searching the note for `snake_case_word` still finds it.
 */
function findClosingRun(source: string, from: number, char: string, width: number): number {
  let index = from;
  while (index < source.length) {
    const skipped = skipOpaque(source, index);
    if (skipped !== -1) {
      index = skipped;
      continue;
    }
    if (source[index] === char) {
      let end = index;
      while (end < source.length && source[end] === char) end += 1;
      const closes = char !== "_" || end >= source.length || !/\w/.test(source[end]);
      if (end - index >= width && closes) return index;
      index = end;
      continue;
    }
    index += 1;
  }
  return -1;
}

type EmphasisMatch = { content: string; end: number; marks: InlineMarkJson[] };

/**
 * Emphasis, matched by delimiter *run length* rather than by a fixed pair.
 *
 * Matching `**` and `*` as two separate rules is what makes `***both***` come
 * back as bold text starting with a stray asterisk, which the serializer emits
 * for any text carrying bold and italic at once. Reading the whole run and
 * looking for a closing run of the same width is the only version where a
 * document survives its own serialization.
 */
function matchEmphasis(source: string, index: number): EmphasisMatch | null {
  const char = source[index];
  if (char !== "*" && char !== "_" && char !== "~" && char !== "=") return null;
  // `snake_case` is a word, not emphasis.
  if (char === "_" && index > 0 && /\w/.test(source[index - 1])) return null;

  let runEnd = index;
  while (runEnd < source.length && source[runEnd] === char) runEnd += 1;
  const runLength = runEnd - index;

  const paired = char === "~" || char === "=";
  const width = paired ? 2 : Math.min(runLength, 3);
  // A lone `~` is a tilde and a lone `=` is an equals sign.
  if (paired && runLength < 2) return null;

  const contentFrom = index + width;
  const closing = findClosingRun(source, contentFrom, char, width);
  if (closing <= contentFrom) return null;

  const marks: InlineMarkJson[] =
    char === "~"
      ? [{ type: "strike" }]
      : char === "="
        ? [{ type: "highlight" }]
        : width === 1
          ? [{ type: "italic" }]
          : width === 2
            ? [{ type: "bold" }]
            : [{ type: "bold" }, { type: "italic" }];

  return { content: source.slice(contentFrom, closing), end: closing + width, marks };
}

function readLinkDestination(source: string, from: number): { href: string; end: number } | null {
  if (source[from] === "<") {
    const closing = source.indexOf(">", from + 1);
    if (closing === -1 || source[closing + 1] !== ")") return null;
    return { href: source.slice(from + 1, closing).replace(/\\([<>])/g, "$1"), end: closing + 2 };
  }
  let index = from;
  let depth = 0;
  while (index < source.length) {
    const char = source[index];
    if (char === "\\") {
      index += 2;
      continue;
    }
    if (/\s/.test(char)) return null;
    if (char === "(") depth += 1;
    if (char === ")") {
      if (depth === 0) break;
      depth -= 1;
    }
    index += 1;
  }
  if (index >= source.length || source[index] !== ")") return null;
  return { href: source.slice(from, index), end: index + 1 };
}

function parseInlineWithin(source: string, marks: InlineMarkJson[]): JSONContent[] {
  const out: JSONContent[] = [];
  let buffer = "";
  let index = 0;

  function flush() {
    if (!buffer) return;
    out.push(textNode(buffer, marks));
    buffer = "";
  }

  while (index < source.length) {
    const char = source[index];

    if (char === "\\" && index + 1 < source.length && ESCAPABLE.test(source[index + 1])) {
      buffer += source[index + 1];
      index += 2;
      continue;
    }

    if (char === "\n") {
      flush();
      out.push({ type: "hardBreak" });
      index += 1;
      continue;
    }

    if (char === "`") {
      const run = /^`+/.exec(source.slice(index))?.[0] ?? "`";
      const closing = source.indexOf(run, index + run.length);
      if (closing !== -1) {
        flush();
        let code = source.slice(index + run.length, closing);
        if (code.startsWith(" ") && code.endsWith(" ") && code.trim()) code = code.slice(1, -1);
        out.push(textNode(code, [...marks, { type: "code" }]));
        index = closing + run.length;
        continue;
      }
    }

    if (char === "[") {
      const closingBracket = findClosing(source, index + 1, "]");
      if (closingBracket !== -1 && source[closingBracket + 1] === "(") {
        const destination = readLinkDestination(source, closingBracket + 2);
        if (destination) {
          flush();
          out.push(
            ...parseInlineWithin(source.slice(index + 1, closingBracket), [
              ...marks,
              { type: "link", attrs: { href: destination.href } },
            ]),
          );
          index = destination.end;
          continue;
        }
      }
    }

    if (char === "*" || char === "_" || char === "~" || char === "=") {
      const emphasis = matchEmphasis(source, index);
      if (emphasis) {
        flush();
        out.push(...parseInlineWithin(emphasis.content, [...marks, ...emphasis.marks]));
        index = emphasis.end;
        continue;
      }
      // No closing run: the whole run is literal. Consuming it in one step is
      // what keeps `**` from being re-tested and re-failing character by
      // character, and keeps the output a single text node.
      let runEnd = index;
      while (runEnd < source.length && source[runEnd] === char) runEnd += 1;
      buffer += source.slice(index, runEnd);
      index = runEnd;
      continue;
    }

    buffer += char;
    index += 1;
  }

  flush();
  return out;
}

function parseInline(source: string): JSONContent[] {
  return parseInlineWithin(source, []);
}
