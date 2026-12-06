/**
 * What a "block" is to the hand that moves it, and the four things done to one:
 * move it up or down, duplicate it, delete it.
 *
 * A block is a child of the note itself or of a column. Those are the two
 * places a person lays blocks out one under the other, so they are the two
 * places a handle can pick one up from. Everything else is part of a bigger
 * block: a list item belongs to its list, a cell to its table, a paragraph in
 * a callout to the callout, and the handle takes the whole thing.
 *
 * These are plain transactions over the document, with no view and no React,
 * so the suite can hold them directly. None of them changes what a node can
 * hold: a moved, copied or deleted block writes to the file exactly as it did
 * where it was (`spec/note-controls-must-serialize.md`).
 */

import { Fragment, type Node as ProseMirrorNode, Slice } from "@tiptap/pm/model";
import {
  type EditorState,
  NodeSelection,
  Selection,
  TextSelection,
  type Transaction,
} from "@tiptap/pm/state";

/** Where blocks are laid out one under the other. */
const BLOCK_PARENTS = new Set(["doc", "column"]);

export type BlockRange = {
  /** Position just before the block. */
  from: number;
  /** Position just after it. */
  to: number;
  node: ProseMirrorNode;
};

/**
 * The block holding `pos`: the node right after it when `pos` sits between
 * blocks, otherwise the innermost ancestor laid out in the note or a column.
 */
export function blockAt(doc: ProseMirrorNode, pos: number): BlockRange | null {
  if (pos < 0 || pos > doc.content.size) return null;
  const $pos = doc.resolve(pos);
  const after = $pos.nodeAfter;
  if (after?.isBlock && BLOCK_PARENTS.has($pos.parent.type.name)) {
    return { from: pos, to: pos + after.nodeSize, node: after };
  }
  for (let depth = $pos.depth; depth >= 1; depth -= 1) {
    if (BLOCK_PARENTS.has($pos.node(depth - 1).type.name)) {
      return { from: $pos.before(depth), to: $pos.after(depth), node: $pos.node(depth) };
    }
  }
  return null;
}

/** The block the selection is in, or the selected block itself. */
export function selectedBlock(state: EditorState): BlockRange | null {
  const { selection } = state;
  if (selection instanceof NodeSelection) {
    const block = blockAt(state.doc, selection.from);
    if (block && block.from === selection.from) return block;
  }
  return blockAt(state.doc, selection.from);
}

/**
 * Shift the selection by `delta` when it sat inside `block`, so a caret moved
 * along with its paragraph stays where it was in the words.
 */
function carrySelection(
  tr: Transaction,
  previous: Selection,
  block: BlockRange,
  delta: number,
): Transaction {
  const inside = previous.from >= block.from && previous.to <= block.to;
  if (!inside) return tr.setSelection(Selection.near(tr.doc.resolve(block.from + delta)));
  if (previous instanceof NodeSelection) {
    return tr.setSelection(NodeSelection.create(tr.doc, previous.from + delta));
  }
  if (previous instanceof TextSelection) {
    return tr.setSelection(
      TextSelection.create(tr.doc, previous.anchor + delta, previous.head + delta),
    );
  }
  return tr.setSelection(Selection.near(tr.doc.resolve(previous.from + delta)));
}

/**
 * Swap the block with its neighbour above (`-1`) or below (`1`), inside the
 * same parent. A block already first or last stays put, and the answer is
 * `null`, so a shortcut held down at the edge does nothing rather than
 * throwing the block out of its column.
 */
export function moveBlock(
  state: EditorState,
  block: BlockRange,
  direction: -1 | 1,
): Transaction | null {
  const $from = state.doc.resolve(block.from);
  const index = $from.index();
  const parent = $from.parent;
  const neighbourIndex = index + direction;
  if (neighbourIndex < 0 || neighbourIndex >= parent.childCount) return null;
  const neighbour = parent.child(neighbourIndex);
  const delta = direction < 0 ? -neighbour.nodeSize : neighbour.nodeSize;
  const tr = state.tr.delete(block.from, block.to).insert(block.from + delta, block.node);
  return carrySelection(tr, state.selection, block, delta).scrollIntoView();
}

/** Put a copy of the block right under it, and the caret in the copy. */
export function duplicateBlock(state: EditorState, block: BlockRange): Transaction {
  const tr = state.tr.insert(block.to, block.node.copy(block.node.content));
  return carrySelection(tr, state.selection, block, block.node.nodeSize).scrollIntoView();
}

/**
 * Remove the block. The last block of a note or a column leaves an empty
 * paragraph behind: neither may be empty, and a column that vanished because
 * its last line was deleted would take the layout with it.
 */
export function deleteBlock(state: EditorState, block: BlockRange): Transaction {
  const $from = state.doc.resolve(block.from);
  const paragraph = state.schema.nodes.paragraph;
  const tr =
    $from.parent.childCount === 1
      ? state.tr.replaceWith(block.from, block.to, paragraph.create())
      : state.tr.delete(block.from, block.to);
  const at = Math.min(block.from, tr.doc.content.size);
  return tr.setSelection(Selection.near(tr.doc.resolve(at))).scrollIntoView();
}

/** Select the whole block, as a node, so the next key acts on all of it. */
export function selectBlock(state: EditorState, block: BlockRange): Transaction | null {
  if (!NodeSelection.isSelectable(block.node)) return null;
  return state.tr.setSelection(NodeSelection.create(state.doc, block.from));
}

/** A selection spanning the block's text, which is what "turn into" commands
 * read to decide what they change. */
export function selectBlockText(state: EditorState, block: BlockRange): Transaction {
  const start = Selection.findFrom(state.doc.resolve(block.from), 1, true);
  const end = Selection.findFrom(state.doc.resolve(block.to), -1, true);
  if (!start || !end || end.to < start.from) {
    return state.tr.setSelection(Selection.near(state.doc.resolve(block.from + 1)));
  }
  return state.tr.setSelection(
    TextSelection.between(state.doc.resolve(start.from), state.doc.resolve(end.to)),
  );
}

/** The block as a slice, for a drag that starts from its handle. */
export function blockSlice(block: BlockRange): Slice {
  return new Slice(Fragment.from(block.node), 0, 0);
}
