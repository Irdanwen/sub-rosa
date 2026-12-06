/**
 * Every kind of block a person can ask for, once.
 *
 * The `/` palette lists them, the handle's "Turn into" offers the ones that
 * reshape text, and the word-processor bar reaches for a few. Each surface
 * reads this list rather than restating it, so a block cannot be insertable
 * from one place and missing from another.
 *
 * An entry is here only because the file can hold what it makes
 * (`spec/note-controls-must-serialize.md`). The blocks past CommonMark come
 * from `blocks.ts`, and they write themselves through `note-markdown.ts`.
 */

import type { ChainedCommands, Editor, Range } from "@tiptap/react";
import type { Node as ProseMirrorNode, Schema } from "@tiptap/pm/model";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import { insertPoint } from "@tiptap/pm/transform";
import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import { IconAddImage } from "central-icons/IconAddImage";
import { IconBlankPagePortrait } from "central-icons/IconBlankPagePortrait";
import { IconBulletList } from "central-icons/IconBulletList";
import { IconChecklist } from "central-icons/IconChecklist";
import { IconChevronRightSmall } from "central-icons/IconChevronRightSmall";
import { IconCodeLines } from "central-icons/IconCodeLines";
import { IconColumns3 } from "central-icons/IconColumns3";
import { IconColumnWideHalf } from "central-icons/IconColumnWideHalf";
import { IconDivider } from "central-icons/IconDivider";
import { IconGlobe } from "central-icons/IconGlobe";
import { IconH1 } from "central-icons/IconH1";
import { IconH2 } from "central-icons/IconH2";
import { IconH3 } from "central-icons/IconH3";
import { IconImageSparkle } from "central-icons/IconImageSparkle";
import { IconImages1 } from "central-icons/IconImages1";
import { IconListBullets } from "central-icons/IconListBullets";
import { IconNumberedList } from "central-icons/IconNumberedList";
import { IconOpenQuote1 } from "central-icons/IconOpenQuote1";
import { IconTable } from "central-icons/IconTable";
import { IconText1 } from "central-icons/IconText1";
import type { ComponentType } from "react";
import { t } from "../../lib/i18n";
import { CALLOUT_KINDS, type CalloutKind } from "../../lib/note-markdown";
import { CALLOUT_ICONS, calloutLabel } from "./blockViews";
import { insertImageFromFile, requestGalleryImage, requestIllustration } from "./noteImageInsert";

export type BlockGroup = "text" | "images" | "layout";

export type BlockEntry = {
  id: string;
  /** Sentence case: it is a label, not a heading. */
  label: string;
  /** What the block looks like when typed by hand, when typing it makes it.
   * Empty when only the palette makes it: a hint that does nothing when
   * typed would be teaching a lie. */
  hint: string;
  Icon: ComponentType<CentralIconBaseProps>;
  group: BlockGroup;
  /** Words that should also find this entry, beyond its label. */
  aliases: string[];
  /**
   * Reshape the text the selection is on. Present for the kinds a block of
   * text can be turned into; the palette runs it on the line being typed, the
   * handle on the whole block.
   */
  format?: (chain: ChainedCommands) => ChainedCommands;
  /** Put a new block in, for the kinds that are not a reshaping of text. */
  insert?: (editor: Editor) => void;
};

/** A group's heading in the palette. */
export function blockGroupLabel(group: BlockGroup): string {
  switch (group) {
    case "images":
      return t("Images and links");
    case "layout":
      return t("Layout");
    default:
      return t("Text");
  }
}

/**
 * Put `node` where the caret is: in place of the empty line the caret is on,
 * or under the block it is in. An atom (a page break, a table of contents, a
 * card) is followed by a line to keep typing on, so inserting one never
 * leaves the caret stranded on something it cannot type into.
 */
export function insertBlockNode(editor: Editor, build: (schema: Schema) => ProseMirrorNode) {
  return editor
    .chain()
    .focus()
    .command(({ tr }) => {
      const node = build(tr.doc.type.schema);
      const { $from } = tr.selection;
      const replaceable =
        $from.depth > 0 &&
        $from.parent.isTextblock &&
        $from.parent.content.size === 0 &&
        $from.node(-1).canReplaceWith($from.index(-1), $from.index(-1) + 1, node.type);
      let at: number;
      if (replaceable) {
        at = $from.before();
        tr.replaceWith(at, $from.after(), node);
      } else {
        const wanted = $from.depth > 0 ? $from.after() : $from.pos;
        const point = insertPoint(tr.doc, wanted, node.type);
        if (point === null) return false;
        tr.insert(point, node);
        at = point;
      }
      if (node.isAtom) {
        const after = at + node.nodeSize;
        if (!tr.doc.resolve(after).nodeAfter?.isTextblock) {
          tr.insert(after, tr.doc.type.schema.nodes.paragraph.create());
        }
        tr.setSelection(
          node.type.name === "linkCard"
            ? NodeSelection.create(tr.doc, at)
            : TextSelection.create(tr.doc, after + 1),
        );
      } else {
        tr.setSelection(TextSelection.near(tr.doc.resolve(at + 1)));
      }
      tr.scrollIntoView();
      return true;
    })
    .run();
}

/**
 * The caret to the end of its line when the line has text, so a block made
 * by a command of its own (a table, a divider) goes under the line instead of
 * cutting it in two where a thumb happened to land.
 */
function toLineEnd(chain: ChainedCommands) {
  return chain.command(({ tr }) => {
    const { $from, empty } = tr.selection;
    if (empty && $from.parent.isTextblock && $from.parent.content.size > 0) {
      tr.setSelection(TextSelection.create(tr.doc, $from.end()));
    }
    return true;
  });
}

function columnsNode(schema: Schema, count: number) {
  const { columns, column, paragraph } = schema.nodes;
  return columns.create(
    null,
    Array.from({ length: count }, () => column.create(null, paragraph.create())),
  );
}

function detailsNode(schema: Schema) {
  const { details, detailsSummary, paragraph } = schema.nodes;
  return details.create(null, [detailsSummary.create(), paragraph.create()]);
}

const TEXT: BlockEntry[] = [
  {
    id: "paragraph",
    label: t("Text"),
    hint: "",
    group: "text",
    aliases: ["paragraph", "body", "plain"],
    Icon: IconText1,
    format: (chain) => chain.setParagraph(),
  },
  ...([1, 2, 3] as const).map(
    (level): BlockEntry => ({
      id: `h${level}`,
      label: t("Heading {level}", { level }),
      hint: `${"#".repeat(level)} `,
      group: "text",
      aliases: ["title", "section"],
      Icon: [IconH1, IconH2, IconH3][level - 1],
      format: (chain) => chain.setHeading({ level }),
    }),
  ),
  {
    id: "bulletList",
    label: t("Bullet list"),
    hint: "- ",
    group: "text",
    aliases: ["unordered", "points"],
    Icon: IconBulletList,
    format: (chain) => chain.toggleBulletList(),
  },
  {
    id: "orderedList",
    label: t("Numbered list"),
    hint: "1. ",
    group: "text",
    aliases: ["ordered", "steps"],
    Icon: IconNumberedList,
    format: (chain) => chain.toggleOrderedList(),
  },
  {
    id: "taskList",
    label: t("Task list"),
    hint: "[] ",
    group: "text",
    aliases: ["todo", "checkbox", "checklist"],
    Icon: IconChecklist,
    format: (chain) => chain.toggleTaskList(),
  },
  {
    id: "blockquote",
    label: t("Quote"),
    hint: "> ",
    group: "text",
    aliases: ["citation"],
    Icon: IconOpenQuote1,
    format: (chain) => chain.toggleBlockquote(),
  },
  {
    id: "codeBlock",
    label: t("Code block"),
    hint: "```",
    group: "text",
    aliases: ["snippet", "pre"],
    Icon: IconCodeLines,
    format: (chain) => chain.toggleCodeBlock(),
  },
];

const IMAGES: BlockEntry[] = [
  {
    id: "image",
    label: t("Image"),
    hint: "",
    group: "images",
    aliases: ["picture", "photo", "file", "upload"],
    Icon: IconAddImage,
    insert: (editor) => {
      void insertImageFromFile(editor);
    },
  },
  {
    id: "galleryImage",
    label: t("Image from the gallery"),
    hint: "",
    group: "images",
    aliases: ["picture", "photo", "studio", "generated"],
    Icon: IconImages1,
    insert: (editor) => requestGalleryImage(editor),
  },
  {
    id: "generateImage",
    label: t("Generate an image"),
    hint: "",
    group: "images",
    aliases: ["ai", "illustrate", "illustration", "picture", "draw", "create"],
    Icon: IconImageSparkle,
    insert: (editor) =>
      requestIllustration(editor, { kind: "prompt", pos: editor.state.selection.from }),
  },
  {
    id: "linkCard",
    label: t("Link card"),
    hint: "",
    group: "images",
    aliases: ["bookmark", "url", "website", "embed"],
    Icon: IconGlobe,
    insert: (editor) => insertBlockNode(editor, (schema) => schema.nodes.linkCard.create()),
  },
];

/** The five GFM kinds, each its own entry so typing "warning" finds it. */
const CALLOUTS: BlockEntry[] = CALLOUT_KINDS.map(
  (kind: CalloutKind): BlockEntry => ({
    id: `callout-${kind}`,
    label: t("{kind} callout", { kind: calloutLabel(kind) }),
    hint: "",
    group: "layout",
    aliases: ["callout", "alert", "admonition", "box", kind],
    Icon: CALLOUT_ICONS[kind],
    format: (chain) => chain.wrapIn("callout", { kind }),
  }),
);

const LAYOUT: BlockEntry[] = [
  ...CALLOUTS,
  {
    id: "columns-2",
    label: t("Two columns"),
    hint: "",
    group: "layout",
    aliases: ["columns", "side by side", "split"],
    Icon: IconColumnWideHalf,
    insert: (editor) => insertBlockNode(editor, (schema) => columnsNode(schema, 2)),
  },
  {
    id: "columns-3",
    label: t("Three columns"),
    hint: "",
    group: "layout",
    aliases: ["columns", "side by side", "split"],
    Icon: IconColumns3,
    insert: (editor) => insertBlockNode(editor, (schema) => columnsNode(schema, 3)),
  },
  {
    id: "details",
    label: t("Collapsible"),
    hint: "",
    group: "layout",
    aliases: ["toggle", "details", "accordion", "fold", "spoiler"],
    Icon: IconChevronRightSmall,
    insert: (editor) => insertBlockNode(editor, detailsNode),
  },
  {
    // Three by three with a header row: markdown has no headerless table, so
    // the first row is the header from the start rather than by surprise.
    id: "table",
    label: t("Table"),
    hint: "| |",
    group: "layout",
    aliases: ["grid", "rows", "spreadsheet"],
    Icon: IconTable,
    insert: (editor) => {
      toLineEnd(editor.chain().focus())
        .insertTable({ rows: 3, cols: 3, withHeaderRow: true })
        .run();
    },
  },
  {
    id: "tableOfContents",
    label: t("Contents"),
    hint: "",
    group: "layout",
    aliases: ["toc", "table of contents", "outline", "summary"],
    Icon: IconListBullets,
    insert: (editor) => insertBlockNode(editor, (schema) => schema.nodes.tableOfContents.create()),
  },
  {
    id: "pageBreak",
    label: t("Page break"),
    hint: "",
    group: "layout",
    aliases: ["new page", "print"],
    Icon: IconBlankPagePortrait,
    insert: (editor) => insertBlockNode(editor, (schema) => schema.nodes.pageBreak.create()),
  },
  {
    id: "horizontalRule",
    label: t("Divider"),
    hint: "---",
    group: "layout",
    aliases: ["rule", "separator", "line"],
    Icon: IconDivider,
    insert: (editor) => {
      toLineEnd(editor.chain().focus()).setHorizontalRule().run();
    },
  },
];

export const BLOCK_ENTRIES: BlockEntry[] = [...TEXT, ...IMAGES, ...LAYOUT];

/** The kinds a block of text can be turned into, for the handle's menu. */
export const TURN_INTO_ENTRIES = BLOCK_ENTRIES.filter((entry) => entry.format !== undefined);

/** Run an entry where the caret is, `range` (the typed `/query`) removed
 * first. One chain for a reshaping, so a single undo takes it all back. */
export function applyBlockEntry(entry: BlockEntry, editor: Editor, range?: Range) {
  const chain = editor.chain().focus();
  if (range) chain.deleteRange(range);
  if (entry.format) {
    entry.format(chain).run();
    return;
  }
  chain.run();
  entry.insert?.(editor);
}

/* ---- Finding an entry ------------------------------------------------ */

/** Lower case, accents folded: "Écrire" is found by "ecrire". */
export function foldForSearch(value: string) {
  return value.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().trim();
}

function words(value: string) {
  return value.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
}

/**
 * How well `needle` finds `haystack`, from 0 (not at all) up. A prefix of the
 * whole beats a prefix of a word, which beats a substring, which beats the
 * letters in order. The last is the forgiving tier ("hd1" finds "Heading 1")
 * and it must start on a word, or every short query would match everything.
 */
export function matchScore(needle: string, haystack: string): number {
  const query = foldForSearch(needle);
  const text = foldForSearch(haystack);
  if (!query) return 1;
  if (text.startsWith(query)) return 100;
  if (words(text).some((word) => word.startsWith(query))) return 80;
  if (text.includes(query)) return 50;
  let index = -1;
  let gaps = 0;
  for (const char of query) {
    const next = text.indexOf(char, index + 1);
    if (next < 0) return 0;
    if (index >= 0) gaps += next - index - 1;
    else if (next > 0 && /[\p{L}\p{N}]/u.test(text[next - 1])) return 0;
    index = next;
  }
  return Math.max(1, 30 - gaps);
}

/** An entry's best score over its label and its aliases. Aliases weigh a
 * little less than the label the person can actually see. */
export function entryScore(entry: BlockEntry, query: string): number {
  const label = matchScore(query, entry.label);
  const alias = Math.max(0, ...entry.aliases.map((word) => matchScore(query, word) - 10));
  return Math.max(label, alias);
}

/** Entries found by `query`, best first, ties in catalog order. */
export function searchBlockEntries(query: string, entries = BLOCK_ENTRIES): BlockEntry[] {
  if (!foldForSearch(query)) return entries;
  return entries
    .map((entry, order) => ({ entry, order, score: entryScore(entry, query) }))
    .filter((found) => found.score > 0)
    .sort((a, b) => b.score - a.score || a.order - b.order)
    .map((found) => found.entry);
}
