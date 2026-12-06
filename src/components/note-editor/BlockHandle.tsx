/**
 * The handle beside a block: "+" to add a block under it, and a grip to drag
 * it somewhere else or open what can be done to it.
 *
 * It follows the pointer, not the caret: it is how a mouse finds a block, and
 * the keyboard has its own way to the same actions (⌥⇧↑/↓ to move, Escape to
 * select the block, `/` to insert). Typing puts it away until the pointer
 * moves again, so it never sits beside the words being written.
 *
 * A drag is ProseMirror's own: the grip hands the block to `view.dragging` as
 * a node selection, the editor's drop cursor marks where it will land, and
 * the drop moves it. Nothing is reimplemented, so a block dragged out of a
 * column or into a callout follows the same schema checks as a paste.
 *
 * Desktop only. A phone has no hover to reveal it, and its own docked bar.
 */

import type { Editor } from "@tiptap/react";
import { NodeSelection } from "@tiptap/pm/state";
import { IconDotGrid2x3 } from "central-icons/IconDotGrid2x3";
import { IconImageSparkle } from "central-icons/IconImageSparkle";
import { IconPlusSmall } from "central-icons/IconPlusSmall";
import { IconSquareBehindSquare1 } from "central-icons/IconSquareBehindSquare1";
import { IconTrashCan } from "central-icons/IconTrashCan";
import { type RefObject, useCallback, useEffect, useRef, useState } from "react";
import { t } from "../../lib/i18n";
import { TURN_INTO_ENTRIES } from "./blockCatalog";
import { type BlockRange, blockAt, deleteBlock, duplicateBlock, selectBlockText } from "./blockOps";
import { requestIllustration } from "./noteImageInsert";
import { NoteMenu, type NoteMenuEntry } from "./NoteMenu";
import { TABLE_ACTIONS } from "./tableActions";

/** The kinds of block "Turn into" reshapes. A table, an image or a row of
 * columns is not text to reshape, and their menu says only what fits. */
const TEXT_BLOCKS = new Set([
  "paragraph",
  "heading",
  "bulletList",
  "orderedList",
  "taskList",
  "blockquote",
  "codeBlock",
  "callout",
]);

/** Width of the gutter the handle sits in, left of the block. It is also a
 * bridge: the pointer crosses it to reach the grip without leaving. */
const GUTTER = 52;
/** The grip alone, when the window leaves less margin than that. */
const NARROW_GUTTER = 24;
const HANDLE_HEIGHT = 24;

type Hovered = { block: BlockRange; top: number; left: number; narrow: boolean };

const CLIPS = new Set(["auto", "scroll", "hidden", "clip"]);

/** How much room there is left of `x` before the nearest box that clips. */
function roomLeftOf(element: HTMLElement, x: number) {
  for (let node = element.parentElement; node; node = node.parentElement) {
    const style = window.getComputedStyle(node);
    if (CLIPS.has(style.overflowX) || CLIPS.has(style.overflowY)) {
      return x - node.getBoundingClientRect().left;
    }
  }
  return Number.POSITIVE_INFINITY;
}

/** Which entry of "Turn into" the block already is. */
function currentKind(block: BlockRange): string {
  const { node } = block;
  if (node.type.name === "heading") return `h${node.attrs.level}`;
  if (node.type.name === "callout") return `callout-${node.attrs.kind}`;
  return node.type.name;
}

function firstLineOffset(element: HTMLElement) {
  const style = window.getComputedStyle(element);
  const line = Number.parseFloat(style.lineHeight);
  const padding = Number.parseFloat(style.paddingTop) || 0;
  if (!Number.isFinite(line)) return padding;
  return padding + Math.max(0, (line - HANDLE_HEIGHT) / 2);
}

export function BlockHandle({
  editor,
  containerRef,
}: {
  editor: Editor;
  containerRef: RefObject<HTMLDivElement | null>;
}) {
  const [hovered, setHovered] = useState<Hovered | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const [dragging, setDragging] = useState(false);
  const gripRef = useRef<HTMLButtonElement>(null);
  const handleRef = useRef<HTMLDivElement>(null);
  const menuOpenRef = useRef(false);
  menuOpenRef.current = menuOpen;

  const measure = useCallback(
    (clientX: number, clientY: number) => {
      const container = containerRef.current;
      if (!container || editor.isDestroyed || !editor.isEditable) return null;
      const view = editor.view;
      const content = view.dom.getBoundingClientRect();
      // In the gutter, read the line the pointer is level with.
      const x = Math.min(Math.max(clientX, content.left + 8), content.right - 8);
      const found = view.posAtCoords({ left: x, top: clientY });
      if (!found) return null;
      const block = blockAt(view.state.doc, found.inside >= 0 ? found.inside : found.pos);
      if (!block) return null;
      const element = view.nodeDOM(block.from);
      if (!(element instanceof HTMLElement)) return null;
      const rect = element.getBoundingClientRect();
      const box = container.getBoundingClientRect();
      // A narrow window leaves the note little margin; the scroller would
      // clip a full gutter, so the "+" steps into the grip's menu instead.
      const narrow = roomLeftOf(container, rect.left) < GUTTER;
      const gutter = narrow ? NARROW_GUTTER : GUTTER;
      return {
        block,
        top: rect.top - box.top + firstLineOffset(element),
        left: rect.left - box.left - gutter,
        narrow,
      };
    },
    [containerRef, editor],
  );

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const onMove = (event: MouseEvent) => {
      if (menuOpenRef.current) return;
      // Over the handle itself, keep the block it belongs to.
      if (handleRef.current?.contains(event.target as Node)) return;
      setHovered(measure(event.clientX, event.clientY));
    };
    const onLeave = () => {
      if (!menuOpenRef.current) setHovered(null);
    };
    const onType = () => {
      if (!menuOpenRef.current) setHovered(null);
    };
    container.addEventListener("mousemove", onMove);
    container.addEventListener("mouseleave", onLeave);
    editor.on("update", onType);
    return () => {
      container.removeEventListener("mousemove", onMove);
      container.removeEventListener("mouseleave", onLeave);
      editor.off("update", onType);
    };
  }, [containerRef, editor, measure]);

  if (!hovered || !editor.isEditable) return null;
  const { block } = hovered;

  const addBelow = () => {
    const { node } = block;
    const empty = node.type.name === "paragraph" && node.content.size === 0;
    const chain = editor.chain().focus();
    if (empty) chain.setTextSelection(block.from + 1);
    else chain.insertContentAt(block.to, { type: "paragraph" }).setTextSelection(block.to + 1);
    // The palette opens on a `/` typed at the start of a line.
    chain.insertContent("/").run();
    setHovered(null);
  };

  const startDrag = (event: React.DragEvent<HTMLButtonElement>) => {
    const view = editor.view;
    const selection = NodeSelection.create(view.state.doc, block.from);
    view.dispatch(view.state.tr.setSelection(selection));
    const slice = selection.content();
    const { dom, text } = view.serializeForClipboard(slice);
    event.dataTransfer.clearData();
    event.dataTransfer.setData("text/html", dom.innerHTML);
    event.dataTransfer.setData("text/plain", text);
    event.dataTransfer.effectAllowed = "copyMove";
    const element = view.nodeDOM(block.from);
    if (element instanceof HTMLElement) event.dataTransfer.setDragImage(element, 0, 0);
    (view as unknown as { dragging: unknown }).dragging = { slice, move: true, node: selection };
    setDragging(true);
  };

  const endDrag = () => {
    const view = editor.view;
    const ours = (view as unknown as { dragging: unknown }).dragging;
    window.setTimeout(() => {
      const holder = view as unknown as { dragging: unknown };
      if (holder.dragging === ours) holder.dragging = null;
    }, 50);
    setDragging(false);
    setHovered(null);
  };

  const run = (make: (state: typeof editor.state) => ReturnType<typeof deleteBlock>) => {
    if (editor.isDestroyed) return;
    editor.view.dispatch(make(editor.state));
    editor.commands.focus();
  };

  const entries: NoteMenuEntry[] = [];
  if (TEXT_BLOCKS.has(block.node.type.name)) {
    const kind = currentKind(block);
    entries.push({ kind: "heading", id: "turn-into", label: t("Turn into") });
    for (const entry of TURN_INTO_ENTRIES) {
      entries.push({
        id: `turn-${entry.id}`,
        label: entry.label,
        Icon: entry.Icon,
        active: entry.id === kind,
        run: () => {
          const format = entry.format;
          if (!format || editor.isDestroyed) return;
          editor.view.dispatch(selectBlockText(editor.state, block));
          format(editor.chain().focus().clearNodes()).run();
        },
      });
    }
    entries.push({ kind: "separator", id: "after-turn-into" });
  }
  if (block.node.type.name === "table") {
    entries.push({ kind: "heading", id: "table", label: t("Table") });
    for (const action of TABLE_ACTIONS) {
      entries.push({
        id: `table-${action.id}`,
        label: action.label,
        Icon: action.Icon,
        danger: action.id === "deleteTable",
        run: () => {
          if (editor.isDestroyed) return;
          // From the caret's cell when the caret is in this table, from the
          // last cell otherwise: "below" and "right" then mean "at the end".
          const { from } = editor.state.selection;
          const inside = from > block.from && from < block.to;
          const chain = editor.chain().focus();
          if (!inside) chain.setTextSelection(block.to - 4);
          action.apply(chain).run();
        },
      });
    }
    entries.push({ kind: "separator", id: "after-table" });
  }
  // A picture made from the block (ADR-0177): after a passage, or offered in
  // place of a picture, never swapped in without the person choosing it.
  if (TEXT_BLOCKS.has(block.node.type.name) && block.node.textContent.trim()) {
    entries.push({
      id: "illustrate",
      label: t("Illustrate this passage"),
      Icon: IconImageSparkle,
      run: () =>
        requestIllustration(editor, {
          kind: "passage",
          passage: block.node.textContent,
          pos: block.to,
        }),
    });
  }
  if (block.node.type.name === "noteImage" && block.node.attrs.asset) {
    entries.push({
      id: "replace-generated",
      label: t("Replace with a generated image"),
      Icon: IconImageSparkle,
      run: () =>
        requestIllustration(editor, {
          kind: "replace",
          pos: block.from,
          prompt: String(block.node.attrs.alt ?? ""),
          replace: String(block.node.attrs.asset),
        }),
    });
  }
  if (hovered.narrow) {
    entries.push({
      id: "add-below",
      label: t("Add a block below"),
      Icon: IconPlusSmall,
      run: addBelow,
    });
  }
  entries.push(
    {
      id: "duplicate",
      label: t("Duplicate"),
      Icon: IconSquareBehindSquare1,
      run: () => run((state) => duplicateBlock(state, block)),
    },
    {
      id: "delete",
      label: t("Delete"),
      Icon: IconTrashCan,
      danger: true,
      run: () => run((state) => deleteBlock(state, block)),
    },
  );

  return (
    <div
      ref={handleRef}
      className="note-block-handle"
      data-dragging={dragging || undefined}
      data-narrow={hovered.narrow || undefined}
      style={{
        top: hovered.top,
        left: hovered.left,
        width: hovered.narrow ? NARROW_GUTTER : GUTTER,
      }}
      contentEditable={false}
    >
      {hovered.narrow ? null : (
        <button
          type="button"
          className="note-block-handle-button"
          aria-label={t("Add a block below")}
          title={t("Add a block below")}
          onMouseDown={(event) => event.preventDefault()}
          onClick={addBelow}
        >
          <IconPlusSmall size={16} aria-hidden="true" />
        </button>
      )}
      <button
        ref={gripRef}
        type="button"
        className="note-block-handle-button note-block-grip"
        draggable
        aria-label={t("Drag to move, click for more")}
        title={t("Drag to move, click for more")}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onDragStart={startDrag}
        onDragEnd={endDrag}
        onClick={() => setMenuOpen((open) => !open)}
      >
        <IconDotGrid2x3 size={16} aria-hidden="true" />
      </button>
      <NoteMenu
        anchorRef={gripRef}
        open={menuOpen}
        onClose={() => {
          setMenuOpen(false);
          setHovered(null);
        }}
        label={t("Block actions")}
        entries={entries}
      />
    </div>
  );
}
