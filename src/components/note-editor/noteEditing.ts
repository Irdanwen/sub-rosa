/**
 * The keys that make the blocks past CommonMark feel like part of the page.
 *
 * - **⌥⇧↑ / ⌥⇧↓** move the block the caret is in past its neighbour.
 * - **Escape** selects that whole block, so the next key (Delete, ⌘C, a
 *   shortcut to move it) acts on all of it.
 * - **Enter on an empty last line** of a callout, a collapsible or a column
 *   leaves it, the way it leaves a list: the empty line goes and a new one
 *   opens under the block. Without it, a callout at the end of a note is a
 *   room with no door.
 * - **Enter in a collapsible's summary** goes to its body; a summary is one
 *   line, so there is nothing to split.
 * - **Backspace at the very start** of a callout, or of a collapsible's
 *   summary, unwraps it: the text stays, the frame goes. In a column, the same
 *   key on an empty column removes the column, and the last column standing
 *   gives its content back to the page.
 *
 * None of this adds anything the file cannot hold: each key rearranges nodes
 * the converter already writes (`spec/note-controls-must-serialize.md`).
 */

import { type Editor, Extension } from "@tiptap/react";
import { Fragment, type ResolvedPos } from "@tiptap/pm/model";
import { type EditorState, TextSelection, type Transaction } from "@tiptap/pm/state";
import { moveBlock, selectBlock, selectedBlock } from "./blockOps";
import { BLOCK_PALETTE_KEY } from "./blockPalette";

type Dispatch = ((tr: Transaction) => void) | undefined;

/** The depth of the nearest ancestor of `$pos` with one of these names. */
function containerDepth($pos: ResolvedPos, names: string[]) {
  for (let depth = $pos.depth; depth > 0; depth -= 1) {
    if (names.includes($pos.node(depth).type.name)) return depth;
  }
  return -1;
}

function caretOnly(state: EditorState) {
  const { selection } = state;
  return selection instanceof TextSelection && selection.empty ? selection.$from : null;
}

/** Enter on an empty last paragraph of a callout, collapsible or column. */
export function leaveContainer(state: EditorState, dispatch: Dispatch): boolean {
  const $from = caretOnly(state);
  if (!$from) return false;
  if ($from.parent.type.name !== "paragraph" || $from.parent.content.size) return false;
  const depth = $from.depth - 1;
  if (depth < 1) return false;
  const container = $from.node(depth);
  const name = container.type.name;
  if (name !== "callout" && name !== "details" && name !== "column") return false;
  const index = $from.index(depth);
  const minimum = name === "details" ? 2 : 1;
  if (index !== container.childCount - 1 || container.childCount <= minimum) return false;
  // A column is left by the side of the whole row of columns.
  const outer = name === "column" ? depth - 1 : depth;
  if (!dispatch) return true;
  const tr = state.tr.delete($from.before(), $from.after());
  const after = tr.mapping.map($from.after(outer));
  tr.insert(after, state.schema.nodes.paragraph.create());
  tr.setSelection(TextSelection.create(tr.doc, after + 1));
  dispatch(tr.scrollIntoView());
  return true;
}

/** Enter in a summary: to the first line of the body. */
function summaryToBody(state: EditorState, dispatch: Dispatch): boolean {
  const $from = caretOnly(state);
  if (!$from) return false;
  if ($from.parent.type.name !== "detailsSummary") return false;
  if (dispatch) {
    const bodyStart = $from.after();
    dispatch(state.tr.setSelection(TextSelection.near(state.doc.resolve(bodyStart + 1))));
  }
  return true;
}

/** Backspace at the start of a callout's first line, or of a summary. */
export function unwrapAtStart(state: EditorState, dispatch: Dispatch): boolean {
  const $from = caretOnly(state);
  if (!$from) return false;
  if ($from.parentOffset !== 0) return false;

  if ($from.parent.type.name === "detailsSummary") {
    const depth = $from.depth - 1;
    const details = $from.node(depth);
    if (!dispatch) return true;
    const children: ReturnType<typeof Fragment.from>[] = [];
    const paragraph = state.schema.nodes.paragraph.create(null, $from.parent.content);
    children.push(Fragment.from(paragraph));
    details.forEach((child, _offset, index) => {
      if (index > 0) children.push(Fragment.from(child));
    });
    const content = children.reduce((all, part) => all.append(part), Fragment.empty);
    const start = $from.before(depth);
    const tr = state.tr.replaceWith(start, $from.after(depth), content);
    dispatch(tr.setSelection(TextSelection.create(tr.doc, start + 1)).scrollIntoView());
    return true;
  }

  const depth = $from.depth - 1;
  if (depth < 1 || $from.index(depth) !== 0) return false;
  const container = $from.node(depth);
  if (container.type.name === "callout") {
    if (!dispatch) return true;
    const start = $from.before(depth);
    const tr = state.tr.replaceWith(start, $from.after(depth), container.content);
    dispatch(tr.setSelection(TextSelection.create(tr.doc, $from.pos - 1)).scrollIntoView());
    return true;
  }
  if (container.type.name === "column") {
    const empty = container.childCount === 1 && container.firstChild?.content.size === 0;
    if (!empty) return false;
    if (!dispatch) return true;
    const columns = $from.node(depth - 1);
    const columnsStart = $from.before(depth - 1);
    const index = $from.index(depth - 1);
    if (columns.childCount > 2) {
      // The caret lands at the end of the column before, or at the start of
      // the one after when the first column went.
      const tr = state.tr.delete($from.before(depth), $from.after(depth));
      const seam = tr.doc.resolve(tr.mapping.map($from.before(depth)));
      dispatch(tr.setSelection(TextSelection.near(seam, index > 0 ? -1 : 1)).scrollIntoView());
      return true;
    }
    // Two columns, one going: what is left is not columns any more.
    const kept = columns.child(index === 0 ? 1 : 0);
    const tr = state.tr.replaceWith(columnsStart, $from.after(depth - 1), kept.content);
    dispatch(
      tr.setSelection(TextSelection.near(tr.doc.resolve(columnsStart + 1))).scrollIntoView(),
    );
    return true;
  }
  return false;
}

/** Backspace at the start of a collapsible's body: to the end of the summary,
 * rather than merging a formatted line into a line that holds plain text. */
function bodyToSummary(state: EditorState, dispatch: Dispatch): boolean {
  const $from = caretOnly(state);
  if (!$from) return false;
  if ($from.parentOffset !== 0) return false;
  const depth = containerDepth($from, ["details"]);
  if (depth < 1 || $from.depth !== depth + 1 || $from.index(depth) !== 1) return false;
  if ($from.parent.content.size === 0 && $from.node(depth).childCount > 2) return false;
  if (dispatch) {
    const summaryEnd = $from.before(depth + 1) - 1;
    dispatch(state.tr.setSelection(TextSelection.create(state.doc, summaryEnd)));
  }
  return true;
}

export const NoteEditing = Extension.create({
  name: "noteEditing",

  addKeyboardShortcuts() {
    const run =
      (command: (state: EditorState, dispatch: Dispatch) => boolean) =>
      ({ editor }: { editor: Editor }) =>
        command(editor.state, (tr) => editor.view.dispatch(tr));

    const move = (direction: -1 | 1) =>
      run((state, dispatch) => {
        const block = selectedBlock(state);
        const tr = block ? moveBlock(state, block, direction) : null;
        // Held at the edge, the shortcut is still ours: the caret does not
        // fall through to a text selection the person did not ask for.
        if (tr) dispatch?.(tr);
        return block !== null;
      });

    return {
      "Alt-Shift-ArrowUp": move(-1),
      "Alt-Shift-ArrowDown": move(1),
      Escape: run((state, dispatch) => {
        // The `/` palette closes on Escape first.
        if (BLOCK_PALETTE_KEY.getState(state)?.active) return false;
        const block = selectedBlock(state);
        if (!block) return false;
        const tr = selectBlock(state, block);
        if (!tr || state.selection.eq(tr.selection)) return false;
        dispatch?.(tr);
        return true;
      }),
      Enter: run(
        (state, dispatch) => summaryToBody(state, dispatch) || leaveContainer(state, dispatch),
      ),
      Backspace: run(
        (state, dispatch) => unwrapAtStart(state, dispatch) || bodyToSummary(state, dispatch),
      ),
    };
  },
});
