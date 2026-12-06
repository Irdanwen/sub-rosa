/**
 * Getting a picture into a note: pasted, dropped, picked from a file or from
 * the gallery.
 *
 * Every route ends the same way. The bytes go to Rust, which keeps them as a
 * file of the note and answers with its id (ADR-0171); only then does the note
 * gain an image node, and the node holds that id and nothing else. Nothing is
 * inlined as a data URL, so the file the note is written to stays readable.
 *
 * Keeping a large picture takes a moment, and the person goes on typing. The
 * spot the picture will land on is therefore a placeholder decoration, mapped
 * through every edit that lands meanwhile, rather than a position remembered
 * at the start: a remembered position would put the picture in the middle of
 * whatever was typed above it. The placeholder is a decoration, never a node,
 * so a note blurred while a picture is on its way writes nothing for it.
 */

import { Extension, type Editor } from "@tiptap/react";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { NodeSelection, Plugin, PluginKey, type EditorState } from "@tiptap/pm/state";
import { insertPoint } from "@tiptap/pm/transform";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import { friendlyErrorMessage } from "../../lib/errors";
import { t } from "../../lib/i18n";
import {
  importNoteAssetBytes,
  importNoteAssetFromGallery,
  importNoteAssetFromPicker,
  type NoteAsset,
} from "../../lib/note-assets";

/** The formats Rust keeps (`note_assets::FORMATS`); anything else is refused
 * here, before a large file is read and encoded for nothing. */
export const NOTE_IMAGE_TYPES = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/** `note_assets::MAX_BYTES`. */
export const NOTE_IMAGE_MAX_BYTES = 25 * 1024 * 1024;

/** What the editor asks of whoever hosts it: where to say that a picture did
 * not make it, and how to open the gallery. */
export type NoteMediaHost = {
  onError: (message: string) => void;
  openGallery: (pos: number) => void;
  /** The note this editor shows, for the pictures made for it. */
  noteId?: string;
  /** Open the window that makes a picture for the note (ADR-0177). */
  openIllustrate?: (request: IllustrateRequest) => void;
  /** The phone's own pickers: its photo library, or its camera. */
  pickPhoto?: (source: PhotoSource, pos: number) => void;
};

/** Where a phone takes a picture from, beside Files and the gallery. */
export type PhotoSource = "library" | "camera";

/**
 * What the person asked a picture for. `prompt` opens on an empty field,
 * `passage` on a prompt written from the passage, `replace` beside a picture
 * already in the note, `again` on a waiting picture whose render failed.
 */
export type IllustrateRequest = {
  kind: "prompt" | "passage" | "replace" | "again";
  /** Where the picture goes, for `prompt` and `passage`. */
  pos: number;
  passage?: string;
  /** What the field opens with. */
  prompt?: string;
  /** The file of the picture a replacement would take the place of. */
  replace?: string;
  /** The waiting picture that names the new job instead of a new one. */
  swapJob?: string;
  model?: string;
  aspectRatio?: string;
};

const hosts = new WeakMap<Editor, NoteMediaHost>();

export function setNoteMediaHost(editor: Editor, host: NoteMediaHost | null) {
  if (host) hosts.set(editor, host);
  else hosts.delete(editor);
}

function reportError(editor: Editor, message: string) {
  hosts.get(editor)?.onError(message);
}

/* ---- The placeholder ------------------------------------------------- */

type UploadMeta = { add: { id: string; pos: number } } | { remove: { id: string } };

export const noteImageUploadKey = new PluginKey<DecorationSet>("noteImageUploads");

let nextUploadId = 0;

function placeholderElement() {
  const element = document.createElement("span");
  element.className = "note-image-pending";
  element.setAttribute("role", "status");
  element.setAttribute("aria-live", "polite");
  element.setAttribute("contenteditable", "false");
  element.textContent = t("Adding the image…");
  return element;
}

const uploadPlugin = new Plugin<DecorationSet>({
  key: noteImageUploadKey,
  state: {
    init: () => DecorationSet.empty,
    apply(tr, set) {
      let next = set.map(tr.mapping, tr.doc);
      const meta = tr.getMeta(noteImageUploadKey) as UploadMeta | undefined;
      if (meta && "add" in meta) {
        const widget = Decoration.widget(meta.add.pos, placeholderElement, {
          id: meta.add.id,
          side: -1,
        });
        next = next.add(tr.doc, [widget]);
      } else if (meta && "remove" in meta) {
        next = next.remove(next.find(undefined, undefined, (spec) => spec.id === meta.remove.id));
      }
      return next;
    },
  },
  props: {
    decorations(state) {
      return noteImageUploadKey.getState(state);
    },
  },
});

/** Where the placeholder with this id sits now, or null once it is gone. */
export function placeholderPosition(state: EditorState, id: string): number | null {
  const set = noteImageUploadKey.getState(state);
  const found = set?.find(undefined, undefined, (spec) => spec.id === id) ?? [];
  return found.length ? found[0].from : null;
}

/** The pictures on their way into this note. */
export function pendingImageCount(state: EditorState): number {
  return noteImageUploadKey.getState(state)?.find().length ?? 0;
}

/**
 * Put `node` where the placeholder was. An empty paragraph is replaced (the
 * line the person opened for the picture); otherwise the picture goes as near
 * as the schema allows, which is after the paragraph rather than splitting it,
 * and outside a table cell, which holds one line of text only.
 */
function placeImage(state: EditorState, pos: number, node: ProseMirrorNode) {
  const tr = state.tr;
  const $pos = state.doc.resolve(pos);
  const parent = $pos.parent;
  let at: number | null = null;
  const emptyLine =
    parent.type.name === "paragraph" &&
    parent.content.size === 0 &&
    $pos.depth > 0 &&
    $pos.node(-1).canReplaceWith($pos.index(-1), $pos.index(-1) + 1, node.type);
  if (emptyLine) {
    tr.replaceWith($pos.before(), $pos.after(), node);
    at = $pos.before();
  } else {
    const after = $pos.depth > 0 && parent.isTextblock && $pos.parentOffset > 0;
    const wanted = after
      ? $pos.after()
      : $pos.depth > 0 && parent.isTextblock
        ? $pos.before()
        : pos;
    const point = insertPoint(state.doc, wanted, node.type);
    if (point === null) return null;
    tr.insert(point, node);
    at = point;
  }
  if (tr.doc.nodeAt(at)?.type === node.type) tr.setSelection(NodeSelection.create(tr.doc, at));
  return tr;
}

/**
 * Where the spot is held, so the placeholder stands where the picture will:
 * a line of text is never split around it. Inside an empty line it stays in
 * the line (the picture replaces it); in a line of text it moves to the edge
 * the picture will go to.
 */
export function holdPosition(state: EditorState, pos: number): number {
  const $pos = state.doc.resolve(pos);
  const parent = $pos.parent;
  if ($pos.depth === 0 || !parent.isTextblock || parent.content.size === 0) return pos;
  return $pos.parentOffset > 0 ? $pos.after() : $pos.before();
}

/**
 * Hold a spot at `pos` (the caret when omitted), keep the picture `load`
 * brings back, and put it on that spot. A picker closed without choosing
 * leaves nothing behind; a failure leaves nothing behind either, and says why.
 */
export async function insertNoteImage(
  editor: Editor,
  load: () => Promise<NoteAsset | null>,
  pos?: number,
): Promise<boolean> {
  if (editor.isDestroyed) return false;
  const id = `upload-${++nextUploadId}`;
  const at = holdPosition(
    editor.state,
    Math.min(Math.max(pos ?? editor.state.selection.from, 0), editor.state.doc.content.size),
  );
  editor.view.dispatch(editor.state.tr.setMeta(noteImageUploadKey, { add: { id, pos: at } }));
  const clear = () => {
    if (!editor.isDestroyed) {
      editor.view.dispatch(editor.state.tr.setMeta(noteImageUploadKey, { remove: { id } }));
    }
  };
  let asset: NoteAsset | null;
  try {
    asset = await load();
  } catch (error) {
    clear();
    reportError(
      editor,
      friendlyErrorMessage(error, t("The picture could not be read. Try again.")),
    );
    return false;
  }
  if (editor.isDestroyed) return false;
  const where = placeholderPosition(editor.state, id);
  if (!asset || where === null) {
    clear();
    return false;
  }
  const image = editor.schema.nodes.noteImage.create({ asset: asset.id, alt: "", width: null });
  const tr = placeImage(editor.state, where, image);
  if (!tr) {
    clear();
    return false;
  }
  editor.view.dispatch(tr.setMeta(noteImageUploadKey, { remove: { id } }).scrollIntoView());
  return true;
}

/* ---- Where the pictures come from ------------------------------------ */

function readAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

/** The image files a paste or a drop carries. */
export function imageFilesOf(data: DataTransfer | null): File[] {
  if (!data) return [];
  return Array.from(data.files ?? []).filter((file) => file.type.startsWith("image/"));
}

/** Keep each picture, in order, at `pos` (the caret when omitted). A file in
 * a format Rust would refuse is refused here, with the same sentence. */
export function insertImageFiles(editor: Editor, files: File[], pos?: number) {
  for (const file of files) {
    if (!NOTE_IMAGE_TYPES.includes(file.type)) {
      reportError(
        editor,
        t("This picture cannot go in a note. Use a PNG, JPEG, WebP or GIF image."),
      );
      continue;
    }
    if (file.size > NOTE_IMAGE_MAX_BYTES) {
      reportError(editor, t("This picture is larger than 25 MB. Use a smaller one."));
      continue;
    }
    void insertNoteImage(editor, async () => importNoteAssetBytes(await readAsDataUrl(file)), pos);
  }
}

/** The system picker, then the picture chosen. */
export function insertImageFromFile(editor: Editor, pos?: number) {
  return insertNoteImage(editor, importNoteAssetFromPicker, pos);
}

/** A copy of a gallery picture, named by its file. */
export function insertImageFromGallery(editor: Editor, fileName: string, pos?: number) {
  return insertNoteImage(editor, () => importNoteAssetFromGallery(fileName), pos);
}

/* ---- Pictures made for the note (ADR-0177) ---------------------------- */

/** The note an editor shows, once its host has said. */
export function noteIdOf(editor: Editor): string | undefined {
  return hosts.get(editor)?.noteId;
}

/** Marks a transaction that placed, landed, re-pointed or removed a picture
 * made for the note: the host writes the note at once when it is not being
 * typed in, because the wait has to be in the file to survive. */
export const ILLUSTRATION_META = "noteIllustration";

/** Ask the host to open the window that makes a picture. */
export function requestIllustration(editor: Editor, request: IllustrateRequest) {
  hosts.get(editor)?.openIllustrate?.(request);
}

/** The selection's text, or the line the caret is on, and where a picture of
 * it goes: after the passage, never inside it. */
export function passageAtSelection(editor: Editor): { passage: string; pos: number } {
  const { from, to, $from } = editor.state.selection;
  const passage =
    from === to
      ? $from.parent.textContent
      : editor.state.doc.textBetween(from, to, "\n", " ").trim();
  return { passage, pos: to };
}

/** A waiting picture where the person asked for one; undo takes it away. */
export function insertPendingImage(editor: Editor, pos: number, job: string) {
  if (editor.isDestroyed) return false;
  const at = holdPosition(editor.state, Math.min(Math.max(pos, 0), editor.state.doc.content.size));
  const node = editor.schema.nodes.noteImage.create({ asset: "", job, alt: "", width: null });
  const tr = placeImage(editor.state, at, node);
  if (!tr) return false;
  editor.view.dispatch(tr.scrollIntoView().setMeta(ILLUSTRATION_META, true));
  return true;
}

/** Every picture waiting on `job`, with `attrs` applied, kept out of undo:
 * the picture arriving is not something the person did. */
function rewritePending(editor: Editor, job: string, attrs: Record<string, unknown>) {
  if (editor.isDestroyed || !job) return 0;
  const tr = editor.state.tr;
  let count = 0;
  tr.doc.descendants((node, pos) => {
    if (node.type.name !== "noteImage" || node.attrs.job !== job) return;
    tr.setNodeMarkup(pos, undefined, { ...node.attrs, ...attrs });
    count += 1;
  });
  if (count) {
    editor.view.dispatch(tr.setMeta("addToHistory", false).setMeta(ILLUSTRATION_META, true));
  }
  return count;
}

/** The render landed: its file takes the place of the wait. */
export function landPendingImages(editor: Editor, job: string, asset: string) {
  return rewritePending(editor, job, { asset, job: "" });
}

/** Asked again: the wait now names the new job. */
export function swapPendingJob(editor: Editor, from: string, to: string) {
  return rewritePending(editor, from, { job: to });
}

/** The person chose the offered picture: one step of undo, written at once
 * (the press was on the offer, not in the text, so no blur will write it). */
export function acceptReplacement(editor: Editor, pos: number | undefined, asset: string) {
  if (editor.isDestroyed || pos === undefined) return false;
  const node = editor.state.doc.nodeAt(pos);
  if (node?.type.name !== "noteImage") return false;
  editor.view.dispatch(
    editor.state.tr
      .setNodeMarkup(pos, undefined, { ...node.attrs, asset, job: "" })
      .setMeta(ILLUSTRATION_META, true),
  );
  return true;
}

/** Removed by the person, from the failure's own button. */
export function removePendingImages(editor: Editor, job: string) {
  if (editor.isDestroyed || !job) return 0;
  const tr = editor.state.tr;
  const found: { pos: number; size: number }[] = [];
  tr.doc.descendants((node, pos) => {
    if (node.type.name === "noteImage" && node.attrs.job === job) {
      found.push({ pos, size: node.nodeSize });
    }
  });
  for (const { pos, size } of found.reverse()) tr.delete(pos, pos + size);
  if (found.length) editor.view.dispatch(tr.setMeta(ILLUSTRATION_META, true));
  return found.length;
}

/** Ask the host to open the phone's photo library or camera for the caret. */
export function requestPhoto(editor: Editor, source: PhotoSource, pos?: number) {
  hosts.get(editor)?.pickPhoto?.(source, pos ?? editor.state.selection.from);
}

/** Ask the host to open the gallery for the spot at `pos`. */
export function requestGalleryImage(editor: Editor, pos?: number) {
  hosts.get(editor)?.openGallery(pos ?? editor.state.selection.from);
}

/**
 * Pasting and dropping a picture file, plus the placeholder.
 *
 * A drop that is the editor moving its own content (`view.dragging`) is left
 * to ProseMirror: that is a block being moved by its handle, not a file.
 */
export const NoteImageInsert = Extension.create({
  name: "noteImageInsert",

  addProseMirrorPlugins() {
    const editor = this.editor;
    return [
      uploadPlugin,
      new Plugin({
        key: new PluginKey("noteImageFiles"),
        props: {
          handlePaste(_view, event) {
            if (!editor.isEditable) return false;
            const files = imageFilesOf(event.clipboardData);
            if (!files.length) return false;
            insertImageFiles(editor, files);
            return true;
          },
          handleDrop(view, event, _slice, moved) {
            if (!editor.isEditable || moved || view.dragging) return false;
            const files = imageFilesOf(event.dataTransfer);
            if (!files.length) return false;
            const at = view.posAtCoords({ left: event.clientX, top: event.clientY });
            insertImageFiles(editor, files, at?.pos);
            return true;
          },
        },
      }),
    ];
  },
});
