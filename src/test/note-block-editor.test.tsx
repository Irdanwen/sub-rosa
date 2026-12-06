import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Slice } from "@tiptap/pm/model";
import { NodeSelection, TextSelection } from "@tiptap/pm/state";
import { Editor, EditorContent, useEditor } from "@tiptap/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  blockAt,
  deleteBlock,
  duplicateBlock,
  moveBlock,
  selectedBlock,
} from "../components/note-editor/blockOps";
import { foldForSearch, searchBlockEntries } from "../components/note-editor/blockCatalog";
import { blockPaletteItems } from "../components/note-editor/blockPalette";
import { noteEditorExtensions } from "../components/note-editor/extensions";
import {
  holdPosition,
  insertNoteImage,
  pendingImageCount,
  setNoteMediaHost,
} from "../components/note-editor/noteImageInsert";
import { NotePreview } from "../components/note-editor/NotePreview";
import { WordProcessorToggle } from "../components/note-editor/WordProcessorToggle";
import { docToMarkdown, markdownToDoc } from "../lib/note-markdown";
import { setWordProcessor } from "../lib/note-word-processor";

/**
 * The note as a block editor: moving, copying, deleting and reshaping blocks,
 * the `/` palette, pictures, the fixed formatting bar and the keys that make
 * callouts, collapsibles and columns behave like part of the page.
 *
 * Every case ends by reading the file back, because a gesture is only real if
 * the markdown holds it (`spec/note-controls-must-serialize.md`).
 */

const assets = vi.hoisted(() => ({
  importNoteAssetBytes: vi.fn(),
  importNoteAssetFromPicker: vi.fn(),
  importNoteAssetFromGallery: vi.fn(),
}));

vi.mock("../lib/note-assets", async (original) => ({
  ...(await original<typeof import("../lib/note-assets")>()),
  ...assets,
}));

vi.mock("../lib/studio/artifacts", async (original) => ({
  ...(await original<typeof import("../lib/studio/artifacts")>()),
  artifactSrc: () => "blob:gallery",
  listArtifacts: vi.fn(async () => [
    {
      id: "art-1",
      kind: "image",
      path: "/gallery/sunset.png",
      fileName: "sunset.png",
      bytes: 10,
      model: "m",
      prompt: "A sunset over the gate",
      createdAt: 0,
    },
  ]),
}));

const PICTURE = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png";

beforeEach(() => {
  for (const mock of Object.values(assets)) mock.mockReset();
});

afterEach(() => {
  setWordProcessor(false);
  vi.restoreAllMocks();
});

/** The value, or a failed test saying it was missing. */
function must<T>(value: T | null | undefined): T {
  if (value === null || value === undefined) throw new Error("expected a value");
  return value;
}

function headless(markdown: string) {
  return new Editor({
    extensions: noteEditorExtensions({ palette: true }),
    content: markdownToDoc(markdown),
  });
}

function md(editor: Editor) {
  return docToMarkdown(editor.state.doc);
}

/** Caret at the end of the first text containing `text`. */
function caretAfter(editor: Editor, text: string) {
  let at = -1;
  editor.state.doc.descendants((node, pos) => {
    if (at < 0 && node.isText && node.text?.includes(text)) {
      at = pos + (node.text?.indexOf(text) ?? 0) + text.length;
    }
  });
  if (at < 0) throw new Error(`no "${text}" in the note`);
  editor.view.dispatch(editor.state.tr.setSelection(TextSelection.create(editor.state.doc, at)));
}

function caretBefore(editor: Editor, text: string) {
  caretAfter(editor, text);
  const { from } = editor.state.selection;
  editor.view.dispatch(
    editor.state.tr.setSelection(TextSelection.create(editor.state.doc, from - text.length)),
  );
}

/** A key as the view receives it: through every keymap, in order. */
function press(editor: Editor, shortcut: string) {
  const parts = shortcut.split("-");
  const key = parts[parts.length - 1];
  const event = new KeyboardEvent("keydown", {
    key,
    altKey: parts.includes("Alt"),
    shiftKey: parts.includes("Shift"),
    bubbles: true,
    cancelable: true,
  });
  return editor.view.someProp("handleKeyDown", (handler) => handler(editor.view, event)) ?? false;
}

/* ------------------------------------------------------------------ */

describe("a block, picked up and put down", () => {
  it("moves a paragraph past its neighbour and keeps the caret in its words", () => {
    const editor = headless("One\n\nTwo\n\nThree");
    caretAfter(editor, "Tw");
    const tr = must(moveBlock(editor.state, must(selectedBlock(editor.state)), -1));
    editor.view.dispatch(tr);
    expect(md(editor)).toBe("Two\n\nOne\n\nThree");
    editor.commands.insertContent("X");
    expect(md(editor)).toBe("TwXo\n\nOne\n\nThree");
    editor.destroy();
  });

  it("stays put at the edge rather than leaving its column", () => {
    const editor = headless(":::columns\n:::column\nLeft\n:::\n:::column\nRight\n:::\n:::");
    caretAfter(editor, "Left");
    const block = must(selectedBlock(editor.state));
    expect(block.node.type.name).toBe("paragraph");
    expect(moveBlock(editor.state, block, -1)).toBeNull();
    expect(moveBlock(editor.state, block, 1)).toBeNull();
    editor.destroy();
  });

  it("moves a whole list, table or callout, never a piece of one", () => {
    const editor = headless("Intro\n\n- a\n- b\n\n> [!TIP]\n> Hint");
    caretAfter(editor, "b");
    expect(selectedBlock(editor.state)?.node.type.name).toBe("bulletList");
    caretAfter(editor, "Hint");
    expect(selectedBlock(editor.state)?.node.type.name).toBe("callout");
    editor.destroy();
  });

  it("moves with ⌥⇧↑ and ⌥⇧↓, and holds the key at the edge", () => {
    const editor = headless("One\n\nTwo\n\nThree");
    caretAfter(editor, "One");
    expect(press(editor, "Alt-Shift-ArrowDown")).toBe(true);
    expect(md(editor)).toBe("Two\n\nOne\n\nThree");
    press(editor, "Alt-Shift-ArrowDown");
    expect(md(editor)).toBe("Two\n\nThree\n\nOne");
    press(editor, "Alt-Shift-ArrowDown");
    expect(md(editor)).toBe("Two\n\nThree\n\nOne");
    press(editor, "Alt-Shift-ArrowUp");
    expect(md(editor)).toBe("Two\n\nOne\n\nThree");
    editor.destroy();
  });

  it("selects the whole block on Escape", () => {
    const editor = headless("Alpha\n\n- one\n- two");
    caretAfter(editor, "two");
    expect(press(editor, "Escape")).toBe(true);
    const { selection } = editor.state;
    expect(selection).toBeInstanceOf(NodeSelection);
    expect((selection as NodeSelection).node.type.name).toBe("bulletList");
    editor.destroy();
  });

  it("duplicates a block under itself", () => {
    const editor = headless("> [!WARNING]\n> Careful\n\nAfter");
    caretAfter(editor, "Careful");
    editor.view.dispatch(duplicateBlock(editor.state, must(selectedBlock(editor.state))));
    expect(md(editor)).toBe("> [!WARNING]\n> Careful\n\n> [!WARNING]\n> Careful\n\nAfter");
    editor.destroy();
  });

  it("deletes a block, and leaves a line where the last one of a column was", () => {
    const editor = headless(":::columns\n:::column\nLeft\n:::\n:::column\nRight\n:::\n:::\n\nEnd");
    caretAfter(editor, "Right");
    editor.view.dispatch(deleteBlock(editor.state, must(selectedBlock(editor.state))));
    expect(md(editor)).toBe(":::columns\n:::column\nLeft\n:::\n:::column\n:::\n:::\n\nEnd");
    caretAfter(editor, "End");
    editor.view.dispatch(deleteBlock(editor.state, must(selectedBlock(editor.state))));
    expect(md(editor)).toBe(":::columns\n:::column\nLeft\n:::\n:::column\n:::\n:::");
    editor.destroy();
  });

  it("finds the block between blocks too, which is where a drop lands", () => {
    const editor = headless("One\n\nTwo");
    const first = must(editor.state.doc.firstChild);
    expect(blockAt(editor.state.doc, first.nodeSize)?.node.textContent).toBe("Two");
    editor.destroy();
  });
});

/* ------------------------------------------------------------------ */

describe("the keys inside callouts, collapsibles and columns", () => {
  it("leaves a callout on Enter from an empty last line", () => {
    const editor = headless("> [!TIP]\n> One");
    caretAfter(editor, "One");
    press(editor, "Enter");
    press(editor, "Enter");
    editor.commands.insertContent("Outside");
    expect(md(editor)).toBe("> [!TIP]\n> One\n\nOutside");
    editor.destroy();
  });

  it("unwraps a callout on Backspace at its very start, keeping the words", () => {
    const editor = headless("Before\n\n> [!NOTE]\n> Kept **bold**\n> \n> Second");
    caretBefore(editor, "Kept");
    press(editor, "Backspace");
    expect(md(editor)).toBe("Before\n\nKept **bold**\n\nSecond");
    editor.destroy();
  });

  it("goes from a summary to its body on Enter, and unwraps it on Backspace", () => {
    const editor = headless("<details>\n<summary>Minutes</summary>\n\nBody\n\n</details>");
    caretAfter(editor, "Minutes");
    press(editor, "Enter");
    editor.commands.insertContent("New ");
    expect(md(editor)).toBe("<details>\n<summary>Minutes</summary>\n\nNew Body\n\n</details>");
    caretBefore(editor, "Minutes");
    press(editor, "Backspace");
    expect(md(editor)).toBe("Minutes\n\nNew Body");
    editor.destroy();
  });

  it("leaves a row of columns on Enter from an empty last line of a column", () => {
    const editor = headless(":::columns\n:::column\nLeft\n:::\n:::column\nRight\n:::\n:::");
    caretAfter(editor, "Left");
    press(editor, "Enter");
    press(editor, "Enter");
    editor.commands.insertContent("Below");
    expect(md(editor)).toBe(
      ":::columns\n:::column\nLeft\n:::\n:::column\nRight\n:::\n:::\n\nBelow",
    );
    editor.destroy();
  });

  it("removes an emptied column on Backspace, and the last one gives its words back", () => {
    const editor = headless(
      ":::columns\n:::column\nA\n:::\n:::column\n\n:::\n:::column\nC\n:::\n:::",
    );
    // The empty middle column.
    const columns = must(editor.state.doc.firstChild);
    const middleStart = 1 + columns.child(0).nodeSize + 2;
    editor.view.dispatch(
      editor.state.tr.setSelection(TextSelection.create(editor.state.doc, middleStart)),
    );
    press(editor, "Backspace");
    expect(md(editor)).toBe(":::columns\n:::column\nA\n:::\n:::column\nC\n:::\n:::");
    editor.destroy();

    const two = headless(":::columns\n:::column\nKept\n:::\n:::column\n\n:::\n:::");
    const row = must(two.state.doc.firstChild);
    two.view.dispatch(
      two.state.tr.setSelection(TextSelection.create(two.state.doc, 1 + row.child(0).nodeSize + 2)),
    );
    press(two, "Backspace");
    expect(md(two)).toBe("Kept");
    two.destroy();
  });
});

/* ------------------------------------------------------------------ */

describe("the / palette", () => {
  it("finds the best match first, accents folded, letters in order", () => {
    expect(searchBlockEntries("warn")[0].id).toBe("callout-warning");
    expect(
      searchBlockEntries("colum")
        .map((entry) => entry.id)
        .slice(0, 2),
    ).toEqual(["columns-2", "columns-3"]);
    expect(searchBlockEntries("hd2")[0].id).toBe("h2");
    expect(searchBlockEntries("pict").map((entry) => entry.id)).toEqual([
      "image",
      "galleryImage",
      "generateImage",
    ]);
    expect(foldForSearch("  Écrire ")).toBe("ecrire");
    // Grouped only while nothing is typed: Enter takes the first, best match.
    expect(blockPaletteItems("warn")[0].section).toBeUndefined();
  });

  it.each([
    ["callout-tip", "> [!TIP]\n> Body"],
    ["columns-2", ":::columns\n:::column\nBody\n:::\n:::column\n:::\n:::"],
    ["columns-3", ":::columns\n:::column\nBody\n:::\n:::column\n:::\n:::column\n:::\n:::"],
    ["details", "<details>\n<summary>Body</summary>\n\n</details>"],
    ["tableOfContents", "[[toc]]\n\nBody"],
    ["pageBreak", "<!-- pagebreak -->\n\nBody"],
  ])("inserts %s where the / was, in a shape the file holds", (id, expected) => {
    const editor = headless("/");
    const entry = must(blockPaletteItems("").find((item) => item.id === id));
    entry.run(editor, { from: 1, to: 2 });
    editor.commands.insertContent("Body");
    expect(md(editor)).toBe(expected);
    editor.destroy();
  });

  it("opens the gallery for an image from it, at the line the / was on", () => {
    const editor = headless("Above\n\n/");
    const openGallery = vi.fn();
    setNoteMediaHost(editor, { onError: vi.fn(), openGallery });
    const entry = blockPaletteItems("gallery")[0];
    expect(entry.id).toBe("galleryImage");
    caretAfter(editor, "/");
    const slash = editor.state.doc.content.size - 2;
    entry.run(editor, { from: slash, to: slash + 1 });
    expect(openGallery).toHaveBeenCalledWith(slash);
    editor.destroy();
  });
});

/* ------------------------------------------------------------------ */

describe("a picture going into a note", () => {
  it("holds a spot while it is kept, follows the edits above it, then lands there", async () => {
    const editor = headless("Top\n\nBottom");
    caretAfter(editor, "Top");
    let resolve!: (value: { id: string; width: null; height: null }) => void;
    const done = insertNoteImage(
      editor,
      () =>
        new Promise((settle) => {
          resolve = settle;
        }),
    );
    expect(pendingImageCount(editor.state)).toBe(1);
    // Typed above while the picture is on its way: the spot moves with it.
    editor.view.dispatch(editor.state.tr.insertText("New line. ", 1));
    // A blur meanwhile writes nothing for the picture.
    expect(md(editor)).toBe("New line. Top\n\nBottom");
    resolve({ id: PICTURE, width: null, height: null });
    expect(await done).toBe(true);
    expect(pendingImageCount(editor.state)).toBe(0);
    expect(md(editor)).toBe(`New line. Top\n\n![](note-asset:${PICTURE})\n\nBottom`);
    editor.destroy();
  });

  it("holds the spot beside a line of text, never inside it", () => {
    const editor = headless("Top line\n\nBottom");
    // Dropped in the middle of "Top line": the spot is after the paragraph.
    expect(holdPosition(editor.state, 4)).toBe(10);
    // At its very start: before it.
    expect(holdPosition(editor.state, 1)).toBe(0);
    editor.destroy();
  });

  it("replaces the empty line it was asked for on", async () => {
    const editor = headless("Top\n\n/");
    caretAfter(editor, "/");
    editor.commands.deleteRange({
      from: editor.state.selection.from - 1,
      to: editor.state.selection.from,
    });
    await insertNoteImage(editor, async () => ({ id: PICTURE, width: null, height: null }));
    expect(md(editor)).toBe(`Top\n\n![](note-asset:${PICTURE})`);
    expect(editor.state.selection).toBeInstanceOf(NodeSelection);
    editor.destroy();
  });

  it("leaves nothing when the picker is closed, and says why when keeping fails", async () => {
    const editor = headless("Top");
    const onError = vi.fn();
    setNoteMediaHost(editor, { onError, openGallery: vi.fn() });
    expect(await insertNoteImage(editor, async () => null)).toBe(false);
    expect(md(editor)).toBe("Top");
    expect(
      await insertNoteImage(editor, async () => {
        throw {
          code: "note_asset_too_large",
          message: "This picture is larger than 25 MB. Use a smaller one.",
        };
      }),
    ).toBe(false);
    expect(md(editor)).toBe("Top");
    expect(pendingImageCount(editor.state)).toBe(0);
    expect(onError).toHaveBeenCalledWith("This picture is larger than 25 MB. Use a smaller one.");
    editor.destroy();
  });

  it("keeps a pasted picture file, and refuses a format the note cannot hold", async () => {
    const editor = headless("Top");
    const onError = vi.fn();
    setNoteMediaHost(editor, { onError, openGallery: vi.fn() });
    assets.importNoteAssetBytes.mockResolvedValue({ id: PICTURE, width: 1, height: 1 });
    caretAfter(editor, "Top");
    const paste = (file: File) =>
      editor.view.someProp("handlePaste", (handler) =>
        handler(
          editor.view,
          { clipboardData: { files: [file], getData: () => "" } } as unknown as ClipboardEvent,
          Slice.empty,
        ),
      );
    expect(paste(new File([new Uint8Array([1, 2, 3])], "shot.png", { type: "image/png" }))).toBe(
      true,
    );
    await waitFor(() => expect(md(editor)).toBe(`Top\n\n![](note-asset:${PICTURE})`));
    expect(assets.importNoteAssetBytes.mock.calls[0][0]).toMatch(/^data:image\/png;base64,/);

    paste(new File([new Uint8Array([1])], "photo.heic", { type: "image/heic" }));
    expect(onError).toHaveBeenCalledWith(
      "This picture cannot go in a note. Use a PNG, JPEG, WebP or GIF image.",
    );
    expect(assets.importNoteAssetBytes).toHaveBeenCalledTimes(1);
    editor.destroy();
  });

  it("does not take a block moved by its handle for a dropped file", () => {
    const editor = headless("Top");
    const handled = editor.view.someProp("handleDrop", (handler) =>
      handler(
        editor.view,
        { dataTransfer: { files: [] }, clientX: 0, clientY: 0 } as unknown as DragEvent,
        Slice.empty,
        true,
      ),
    );
    expect(handled).toBeFalsy();
    editor.destroy();
  });
});

/* ------------------------------------------------------------------ */

/** The real editor with its React views, and a handle on it. */
function Harness({ markdown, onEditor }: { markdown: string; onEditor: (editor: Editor) => void }) {
  const editor = useEditor({
    extensions: noteEditorExtensions({ palette: true }),
    content: markdownToDoc(markdown),
  });
  if (editor) onEditor(editor);
  return <EditorContent editor={editor} className="note-preview-wrap" />;
}

async function mountHarness(markdown: string) {
  let editor: Editor | null = null;
  const view = render(
    <Harness
      markdown={markdown}
      onEditor={(value) => {
        editor = value;
      }}
    />,
  );
  await waitFor(() => expect(editor).not.toBeNull());
  return { view, editor: editor as unknown as Editor };
}

describe("a picture's width and its viewer", () => {
  const NOTE = `![Gate](note-asset:${PICTURE}){width=60%}`;

  it("offers 25, 50, 75 and 100 % once selected, and writes each", async () => {
    const { editor } = await mountHarness(NOTE);
    await screen.findByAltText("Gate");
    act(() => {
      editor.commands.setNodeSelection(0);
    });
    const tools = await screen.findByRole("toolbar", { name: "Image width" });
    const labels = within(tools)
      .getAllByRole("button")
      .map((button) => button.textContent || button.getAttribute("aria-label"));
    expect(labels).toEqual(["25 %", "50 %", "75 %", "100 %", "View the image"]);
    fireEvent.click(within(tools).getByText("25 %"));
    expect(md(editor)).toBe(`![Gate](note-asset:${PICTURE}){width=25%}`);
    fireEvent.click(within(tools).getByText("100 %"));
    // The picture's own width is no width at all in the file.
    expect(md(editor)).toBe(`![Gate](note-asset:${PICTURE})`);
  });

  it("writes the width an edge is dragged to, once, on release", async () => {
    const { view, editor } = await mountHarness(NOTE);
    await screen.findByAltText("Gate");
    const row = view.container.querySelector(".note-image-row") as HTMLElement;
    vi.spyOn(row, "getBoundingClientRect").mockReturnValue({
      left: 0,
      width: 400,
      top: 0,
      right: 400,
      bottom: 200,
      height: 200,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    const edge = view.container.querySelector('.note-image-edge[data-side="right"]') as HTMLElement;
    // jsdom has no PointerEvent: mouse events of the pointer types carry the
    // coordinates the same way.
    fireEvent(edge, new MouseEvent("pointerdown", { clientX: 320, bubbles: true }));
    fireEvent(window, new MouseEvent("pointermove", { clientX: 340 }));
    expect(md(editor)).toBe(NOTE);
    expect(await screen.findByText("70 %")).toBeTruthy();
    fireEvent(window, new MouseEvent("pointerup", { clientX: 300 }));
    expect(md(editor)).toBe(`![Gate](note-asset:${PICTURE}){width=50%}`);
  });

  it("opens the picture full window on a double click, and Escape closes it", async () => {
    await mountHarness(NOTE);
    fireEvent.doubleClick(await screen.findByAltText("Gate"));
    const dialog = await screen.findByRole("dialog", { name: "Gate" });
    expect(dialog).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Gate" })).toBeNull());
  });

  it("asks a new link card for its address, and refuses what is not a web address", async () => {
    const { editor } = await mountHarness("/");
    act(() => {
      blockPaletteItems("link card")[0].run(editor, { from: 1, to: 2 });
    });
    const field = (await screen.findByLabelText("Link card address")) as HTMLInputElement;
    fireEvent.change(field, { target: { value: "ftp://example.com" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await screen.findByRole("alert")).toBeTruthy();
    fireEvent.change(field, { target: { value: "example.com/works" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(md(editor)).toBe("<https://example.com/works>");
  });
});

/* ------------------------------------------------------------------ */

function mountPreview(markdown: string) {
  const onChange = vi.fn();
  const view = render(<NotePreview noteId="n1" markdown={markdown} onChange={onChange} />);
  const editable = view.container.querySelector(".note-preview") as HTMLElement;
  return { view, editable, onChange };
}

function selectFirstBlock(editable: HTMLElement) {
  editable.focus();
  fireEvent.focus(editable);
  const range = document.createRange();
  range.selectNodeContents(editable.firstElementChild as HTMLElement);
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
  document.dispatchEvent(new Event("selectionchange"));
}

function savedMarkdown(editable: HTMLElement, onChange: ReturnType<typeof vi.fn>) {
  fireEvent.blur(editable);
  return onChange.mock.calls.at(-1)?.[1] as string;
}

describe("word processor mode", () => {
  it("is a remembered switch in the note's header", () => {
    render(<WordProcessorToggle reading={false} />);
    const toggle = screen.getByRole("button", { name: "Show the formatting bar" });
    fireEvent.click(toggle);
    expect(screen.getByRole("button", { name: "Hide the formatting bar" })).toBeTruthy();
    expect(window.localStorage.getItem("os-june:note-word-processor")).toBe("on");
  });

  it("shows a fixed bar whose every control writes the file", async () => {
    setWordProcessor(true);
    const { editable, onChange } = mountPreview("hello world");
    const bar = await screen.findByRole("toolbar", { name: "Formatting" });
    selectFirstBlock(editable);
    fireEvent.click(within(bar).getByRole("button", { name: "Bold" }));
    fireEvent.change(within(bar).getByLabelText("Paragraph style"), { target: { value: "h2" } });
    expect(savedMarkdown(editable, onChange)).toBe("## **hello world**");
    expect(within(bar).queryByRole("button", { name: "Underline" })).toBeNull();
  });

  it("leaves the floating toolbar only what the bar has not got", async () => {
    setWordProcessor(true);
    const { view, editable } = mountPreview("hello world");
    selectFirstBlock(editable);
    const floating = (await waitFor(() => {
      const found = view.container.querySelector(
        '.selection-toolbar[aria-label="Format selection"]',
      );
      expect(found).not.toBeNull();
      return found;
    })) as HTMLElement;
    const labels = within(floating)
      .getAllByRole("button")
      .map((button) => button.getAttribute("aria-label"));
    expect(labels).toEqual(["Rewrite", "Ask Sub Rosa"]);
  });

  it("does not float the formatting toolbar over a picture selected whole", async () => {
    const { view, editable } = mountPreview(`Top\n\n![Gate](note-asset:${PICTURE})`);
    const editor = (editable as unknown as { editor: Editor }).editor;
    editable.focus();
    fireEvent.focus(editable);
    act(() => {
      editor.commands.setNodeSelection(5);
    });
    await screen.findByRole("toolbar", { name: "Image width" });
    expect(
      view.container.querySelector('.selection-toolbar[aria-label="Format selection"]'),
    ).toBeNull();
  });

  it("adds and removes rows and columns when the caret is in a table", async () => {
    setWordProcessor(true);
    const table = ["| A | B |", "| - | - |", "| 1 | 2 |"].join("\n");
    const { editable, onChange } = mountPreview(table);
    const bar = await screen.findByRole("toolbar", { name: "Formatting" });
    const cell = editable.querySelector("td p") as HTMLElement;
    editable.focus();
    fireEvent.focus(editable);
    const range = document.createRange();
    range.selectNodeContents(cell);
    range.collapse(false);
    window.getSelection()?.removeAllRanges();
    window.getSelection()?.addRange(range);
    document.dispatchEvent(new Event("selectionchange"));
    const group = await within(bar).findByRole("group", { name: "Table" });
    fireEvent.click(within(group).getByRole("button", { name: "Add a row below" }));
    fireEvent.click(within(group).getByRole("button", { name: "Add a column to the right" }));
    expect(savedMarkdown(editable, onChange)).toBe(
      // The caret was in the cell holding 1: the column opens to its right.
      [
        "| A   |     | B   |",
        "| --- | --- | --- |",
        "| 1   |     | 2   |",
        "|     |     |     |",
      ].join("\n"),
    );
    // No header switch: the file's first row is always the header.
    expect(within(group).queryByRole("button", { name: /header/i })).toBeNull();
  });
});

describe("the block handle", () => {
  function hoverFirstBlock(view: ReturnType<typeof render>) {
    const wrap = view.container.querySelector(".note-preview-wrap") as HTMLElement;
    const editable = view.container.querySelector(".note-preview") as HTMLElement;
    // jsdom has no layout: say where the pointer is in the document instead.
    const pm = (editable as unknown as { editor: Editor }).editor.view;
    vi.spyOn(pm, "posAtCoords").mockReturnValue({ pos: 1, inside: 0 });
    fireEvent.mouseMove(wrap, { clientX: 40, clientY: 10 });
    return wrap;
  }

  it("appears beside the hovered block and turns it into another kind", async () => {
    const { view, editable, onChange } = mountPreview("Plan\n\nNext");
    await screen.findByText("Plan");
    hoverFirstBlock(view);
    fireEvent.click(await screen.findByRole("button", { name: "Drag to move, click for more" }));
    const menu = await screen.findByRole("menu", { name: "Block actions" });
    expect(within(menu).getByText("Turn into")).toBeTruthy();
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Heading 2" }));
    await waitFor(() => expect(savedMarkdown(editable, onChange)).toBe("## Plan\n\nNext"));
  });

  it("duplicates and deletes the hovered block from its menu", async () => {
    const { view, editable, onChange } = mountPreview("Plan\n\nNext");
    await screen.findByText("Plan");
    hoverFirstBlock(view);
    fireEvent.click(await screen.findByRole("button", { name: "Drag to move, click for more" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Duplicate" }));
    await waitFor(() => expect(savedMarkdown(editable, onChange)).toBe("Plan\n\nPlan\n\nNext"));

    hoverFirstBlock(view);
    fireEvent.click(await screen.findByRole("button", { name: "Drag to move, click for more" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    await waitFor(() => expect(savedMarkdown(editable, onChange)).toBe("Plan\n\nNext"));
  });

  it("opens the palette under the block from its +", async () => {
    const { view } = mountPreview("Plan");
    await screen.findByText("Plan");
    hoverFirstBlock(view);
    fireEvent.click(await screen.findByRole("button", { name: "Add a block below" }));
    expect(await screen.findByRole("listbox", { name: "Insert block" })).toBeTruthy();
  });

  it("hands the block to the editor's own drag as a node, to be moved", async () => {
    const { view } = mountPreview("Plan\n\nNext");
    await screen.findByText("Plan");
    hoverFirstBlock(view);
    const grip = await screen.findByRole("button", { name: "Drag to move, click for more" });
    const data = new Map<string, string>();
    const dataTransfer = {
      clearData: () => data.clear(),
      setData: (type: string, value: string) => data.set(type, value),
      setDragImage: vi.fn(),
      effectAllowed: "",
    };
    fireEvent.dragStart(grip, { dataTransfer });
    const editable = view.container.querySelector(".note-preview") as HTMLElement;
    const pm = (editable as unknown as { editor: Editor }).editor.view;
    const dragging = (pm as unknown as { dragging: { move: boolean; node: NodeSelection } })
      .dragging;
    expect(dragging.move).toBe(true);
    expect(dragging.node.node.textContent).toBe("Plan");
    expect(data.get("text/plain")).toBe("Plan");
  });

  it("inserts a gallery picture as the note's own copy", async () => {
    assets.importNoteAssetFromGallery.mockResolvedValue({ id: PICTURE, width: 1, height: 1 });
    const { view, editable, onChange } = mountPreview("Plan");
    await screen.findByText("Plan");
    hoverFirstBlock(view);
    fireEvent.click(await screen.findByRole("button", { name: "Add a block below" }));
    const option = await screen.findByRole("option", { name: /Image from the gallery/ });
    fireEvent.click(option);
    const dialog = await screen.findByRole("dialog", { name: "Insert an image" });
    fireEvent.click(await within(dialog).findByRole("button", { name: /A sunset over the gate/ }));
    await waitFor(() =>
      expect(assets.importNoteAssetFromGallery).toHaveBeenCalledWith("sunset.png"),
    );
    await waitFor(() =>
      expect(savedMarkdown(editable, onChange)).toBe(`Plan\n\n![](note-asset:${PICTURE})`),
    );
  });
});
