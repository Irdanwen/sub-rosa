import { Extension, type Range } from "@tiptap/react";
import { PluginKey } from "@tiptap/pm/state";
import Suggestion from "@tiptap/suggestion";
import type { Editor } from "@tiptap/react";
import { createSuggestionPopover } from "../agent/composer/suggestionPopover";
import {
  applyBlockEntry,
  type BlockEntry,
  blockGroupLabel,
  foldForSearch,
  searchBlockEntries,
} from "./blockCatalog";
import {
  BlockPaletteList,
  type BlockPaletteItem,
  type BlockPaletteListHandle,
  type BlockPaletteListProps,
} from "./BlockPaletteList";

/**
 * The `/` palette: every block a note can hold, from the line being typed
 * (the entries themselves live in `blockCatalog.ts`).
 *
 * The toolbar acts on text you have already written; this acts where the caret
 * is, on a line you have not written yet. That split is why a quote, a rule
 * and a code block live here and not up there — you do not select something in
 * order to turn it into a horizontal rule.
 *
 * It reuses the composer's popover rather than growing a second one. That
 * module is written to be shared ("shared by every palette the editor offers")
 * and its only composer-specific behavior, anchoring to `.agent-composer-box`,
 * already falls back to the caret when there is no composer to find.
 */

/** Exported so the editor's own Escape can tell the palette is open and let
 * it close first. */
export const BLOCK_PALETTE_KEY = new PluginKey("noteBlockPalette");

export type BlockPaletteEntry = BlockEntry &
  BlockPaletteItem & {
    run: (editor: Editor, range: Range) => void;
  };

/**
 * The palette's entries for `query`. With nothing typed they come in their
 * groups, each with its heading; once something is typed they come best
 * match first, because Enter takes the first one and the best match is the
 * one meant.
 */
export function blockPaletteItems(query: string): BlockPaletteEntry[] {
  const searching = foldForSearch(query) !== "";
  return searchBlockEntries(query).map((entry) => ({
    ...entry,
    section: searching ? undefined : blockGroupLabel(entry.group),
    run: (editor: Editor, range: Range) => applyBlockEntry(entry, editor, range),
  }));
}

export const BlockPalette = Extension.create({
  name: "noteBlockPalette",

  addProseMirrorPlugins() {
    return [
      Suggestion({
        editor: this.editor,
        char: "/",
        pluginKey: BLOCK_PALETTE_KEY,
        // Only at the start of an empty-ish line: a slash inside a sentence or
        // a path like `src/lib` must not open a menu.
        startOfLine: true,
        allowSpaces: false,
        items: ({ query }) => blockPaletteItems(query),
        command: ({ editor, range, props }) => {
          (props as unknown as BlockPaletteEntry).run(editor, range);
        },
        // The list renders `BlockPaletteItem`, which is the visible half of an
        // entry: it has no business knowing how a block is applied.
        render: createSuggestionPopover<
          BlockPaletteItem,
          BlockPaletteListHandle,
          BlockPaletteListProps
        >({
          listComponent: BlockPaletteList,
          pluginKey: BLOCK_PALETTE_KEY,
          hostClassName: "note-block-menu-host",
        }),
      }),
    ];
  },
});
