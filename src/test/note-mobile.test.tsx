import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { NodeSelection } from "@tiptap/pm/state";
import type { Editor } from "@tiptap/react";
// @ts-expect-error node:fs is available in the Vitest runtime.
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BLOCK_ENTRIES } from "../components/note-editor/blockCatalog";
import {
  dockedEntries,
  dockedMenuBottom,
  IMAGE_SOURCES,
  SOURCE_COVERS,
} from "../components/note-editor/DockedInsert";
import { NotePreview } from "../components/note-editor/NotePreview";
import { TABLE_ACTIONS } from "../components/note-editor/tableActions";

/**
 * The note on a phone (lot C5): no `/` palette and no block handle, so the
 * bar docked above the keyboard is the only way in. It must reach every block
 * the desktop palette offers, read from the same catalog; a photo from the
 * phone takes the pasted picture's road, refusals included; and nothing in
 * the note's sheets keeps a hover a finger left behind.
 */

const mobile = vi.hoisted(() => ({ value: true }));
vi.mock("../lib/mobile", () => ({ isMobilePlatform: () => mobile.value }));

const assets = vi.hoisted(() => ({
  importNoteAssetBytes: vi.fn(),
  importNoteAssetFromPicker: vi.fn(),
  importNoteAssetFromGallery: vi.fn(),
}));
vi.mock("../lib/note-assets", async (original) => ({
  ...(await original<typeof import("../lib/note-assets")>()),
  ...assets,
}));

const PICTURE = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png";

beforeEach(() => {
  mobile.value = true;
  for (const mock of Object.values(assets)) mock.mockReset();
});

afterEach(() => {
  vi.restoreAllMocks();
});

function mount(markdown: string) {
  const onChange = vi.fn();
  const view = render(<NotePreview noteId="n1" markdown={markdown} onChange={onChange} />);
  const editable = view.container.querySelector(".note-preview") as HTMLElement;
  const editor = (editable as unknown as { editor: Editor }).editor;
  editable.focus();
  fireEvent.focus(editable);
  editor.commands.focus("end");
  const bar = () => view.container.querySelector(".note-toolbar-docked") as HTMLElement;
  const saved = () => {
    fireEvent.blur(editable);
    return onChange.mock.calls.at(-1)?.[1] as string;
  };
  return { view, editable, editor, bar, saved };
}

describe("the phone's docked bar", () => {
  it("reaches every block of the catalog, the pictures through their sources", () => {
    const listed = dockedEntries().flatMap((entry) => (entry === "image" ? [] : [entry.id]));
    const covered = new Set([...listed, ...Object.values(SOURCE_COVERS)]);
    expect(BLOCK_ENTRIES.map((entry) => entry.id).filter((id) => !covered.has(id))).toEqual([]);
    // Each source the cover table names exists, and the order is the thumb's:
    // the phone's own pictures first, a paid one last.
    expect(IMAGE_SOURCES.map((source) => source.id)).toEqual([
      "library",
      "camera",
      "files",
      "gallery",
      "generate",
    ]);
    for (const source of Object.keys(SOURCE_COVERS)) {
      expect(IMAGE_SOURCES.some((entry) => entry.id === source)).toBe(true);
    }
  });

  it("lists the catalog in its order, with one Image row, and inserts from it", () => {
    const { bar, saved } = mount("Plan");
    fireEvent.click(within(bar()).getByLabelText("Insert block"));
    const menu = screen.getByRole("menu", { name: "Insert block" });
    const rows = within(menu)
      .getAllByRole("menuitem")
      .map((row) => row.textContent);
    expect(rows.filter((row) => row === "Image")).toHaveLength(1);
    expect(rows).toContain("Two columns");
    expect(rows).toContain("Page break");
    expect(rows).toHaveLength(dockedEntries().length);

    fireEvent.click(within(menu).getByRole("menuitem", { name: "Divider" }));
    expect(screen.queryByRole("menu", { name: "Insert block" })).toBeNull();
    // The block goes under the line the caret is on, never through it.
    expect(saved()).toBe("Plan\n\n---");
  });

  it("puts a table under the line, then offers its rows and columns", () => {
    const { bar, editor, saved } = mount("Plan");
    editor.commands.setTextSelection(3);
    fireEvent.click(within(bar()).getByLabelText("Insert block"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Table" }));
    expect(editor.isActive("table")).toBe(true);
    for (const action of TABLE_ACTIONS) {
      expect(within(bar()).getByLabelText(action.label)).toBeTruthy();
    }
    fireEvent.click(within(bar()).getByLabelText("Add a column to the right"));
    const markdown = saved();
    expect(markdown.startsWith("Plan\n\n|")).toBe(true);
    expect(markdown.split("\n")[2].split("|").length - 2).toBe(4);
  });

  it("takes a photo from the library the pasted picture's road, and refuses what a note cannot hold", async () => {
    assets.importNoteAssetBytes.mockResolvedValue({ id: PICTURE, width: 1, height: 1 });
    const { view, bar, saved } = mount("Plan");
    const library = view.container.querySelector(
      'input[data-photo-source="library"]',
    ) as HTMLInputElement;
    const camera = view.container.querySelector(
      'input[data-photo-source="camera"]',
    ) as HTMLInputElement;
    expect(library.accept).toBe("image/png,image/jpeg,image/webp,image/gif");
    expect(camera.getAttribute("capture")).toBe("environment");
    const opened = vi.spyOn(library, "click").mockImplementation(() => undefined);

    fireEvent.click(within(bar()).getByLabelText("Insert an image"));
    const sources = screen.getByRole("menu", { name: "Insert an image" });
    fireEvent.click(within(sources).getByRole("menuitem", { name: "Photo library" }));
    expect(opened).toHaveBeenCalledTimes(1);

    fireEvent.change(library, {
      target: {
        files: [new File([new Uint8Array([1, 2, 3])], "IMG_1.png", { type: "image/png" })],
      },
    });
    await waitFor(() => expect(saved()).toBe(`Plan\n\n![](note-asset:${PICTURE})`));
    expect(assets.importNoteAssetBytes.mock.calls[0][0]).toMatch(/^data:image\/png;base64,/);

    fireEvent.change(library, {
      target: { files: [new File([new Uint8Array([1])], "IMG_2.heic", { type: "image/heic" })] },
    });
    expect(
      await screen.findByText(
        "This picture cannot go in a note. Use a PNG, JPEG, WebP or GIF image.",
      ),
    ).toBeTruthy();
    const big = new File([new Uint8Array([1])], "IMG_3.jpg", { type: "image/jpeg" });
    Object.defineProperty(big, "size", { value: 26 * 1024 * 1024 });
    fireEvent.change(library, { target: { files: [big] } });
    expect(
      await screen.findByText("This picture is larger than 25 MB. Use a smaller one."),
    ).toBeTruthy();
    expect(assets.importNoteAssetBytes).toHaveBeenCalledTimes(1);
  });

  it("offers a chosen picture its generated replacement, as the handle does", () => {
    const { bar, editor } = mount(`Plan\n\n![Le carrefour](note-asset:${PICTURE})`);
    let at = -1;
    editor.state.doc.descendants((node, pos) => {
      if (node.type.name === "noteImage") at = pos;
    });
    act(() => {
      editor.view.dispatch(
        editor.state.tr.setSelection(NodeSelection.create(editor.state.doc, at)),
      );
    });

    expect(within(bar()).getByLabelText("Replace with a generated image")).toBeTruthy();
  });

  it("stands its menus on the keyboard, or on the home indicator without one", () => {
    expect(dockedMenuBottom(300, 50)).toBe("350px");
    expect(dockedMenuBottom(0, 50)).toBe("calc(50px + env(safe-area-inset-bottom, 0px))");
  });
});

/** Every rule of a sheet with the at-rules it sits in. */
function rules(css: string) {
  const out: { selector: string; within: string[]; body: string }[] = [];
  const stack: string[] = [];
  let buffer = "";
  for (const char of css.replace(/\/\*[\s\S]*?\*\//g, "")) {
    if (char === "{") {
      stack.push(buffer.trim());
      buffer = "";
    } else if (char === "}") {
      const head = stack.pop() ?? "";
      if (!head.startsWith("@")) out.push({ selector: head, within: [...stack], body: buffer });
      buffer = "";
    } else if (char === ";" && stack.length === 0) {
      // A statement at the top (`@import`), not a declaration.
      buffer = "";
    } else {
      buffer += char;
    }
  }
  return out;
}

/** Desktop-only surfaces: the handle needs a hover to exist, the fixed bar is
 * never mounted on a phone. */
const DESKTOP_ONLY = [".note-block-handle", ".note-format-bar"];

describe("the note's sheets on a finger", () => {
  const sheets = ["note-blocks", "note-editing", "note-illustrate"].map((name) => ({
    name,
    css: readFileSync(`src/styles/${name}.css`, "utf8") as string,
  }));
  const app = readFileSync("src/styles/app.css", "utf8") as string;

  it("keeps every hover for a real pointer", () => {
    const loose: string[] = [];
    const check = (name: string, css: string, scope?: RegExp) => {
      for (const rule of rules(css)) {
        if (!rule.selector.includes(":hover")) continue;
        if (scope && !scope.test(rule.selector)) continue;
        if (DESKTOP_ONLY.some((part) => rule.selector.includes(part))) continue;
        // Reduced motion only takes a hover's movement back: nothing to latch.
        if (rule.within.some((at) => at.includes("prefers-reduced-motion"))) continue;
        const gated = rule.within.some(
          (at) => at.includes("(hover: hover)") && at.includes("(pointer: fine)"),
        );
        if (!gated) loose.push(`${name}: ${rule.selector}`);
      }
    };
    for (const sheet of sheets) check(sheet.name, sheet.css);
    check(
      "app",
      app,
      /\.selection-toolbar|\.rewrite-(menu|panel)|\.note-(preview|image|details|toc|link)/,
    );
    expect(loose).toEqual([]);
  });

  it("gives the phone's menus a thumb's rows, a bounded height and their own scroll", () => {
    const editing = sheets.find((sheet) => sheet.name === "note-editing")?.css ?? "";
    const menu = rules(editing).find((rule) => rule.selector === ".note-docked-menu");
    expect(menu?.body).toMatch(/100dvh/);
    expect(menu?.body).toMatch(/overscroll-behavior:\s*contain/);
    const row = rules(editing).find((rule) => rule.selector === ".note-docked-menu button");
    expect(row?.body).toMatch(/min-height:\s*44px/);
    expect(row?.body).toMatch(/touch-action:\s*manipulation/);
    expect(row?.body).toMatch(/user-select:\s*none/);
  });

  it("sets every field the note opens at 16 px or more on a coarse pointer", () => {
    const phone = readFileSync("src/styles/mobile.css", "utf8") as string;
    const coarse = rules(phone).filter((rule) =>
      rule.within.some((at) => at.includes("(pointer: coarse)")),
    );
    const fields = coarse.filter((rule) =>
      /\binput\b|textarea|contenteditable/.test(rule.selector),
    );
    expect(fields.length).toBeGreaterThan(0);
    for (const rule of fields) expect(rule.body).toMatch(/max\(16px/);
    // The note's own fields, smaller and more specific than the shell's rule.
    const editing = sheets.find((sheet) => sheet.name === "note-editing")?.css ?? "";
    const own = rules(editing).find(
      (rule) =>
        rule.within.some((at) => at.includes("(pointer: coarse)")) &&
        rule.selector.includes(".note-image-caption-input"),
    );
    for (const field of [
      ".note-image-caption-input",
      ".note-link-card-text input",
      ".selection-toolbar input",
      ":is(td, th)",
    ]) {
      expect(own?.selector).toContain(field);
    }
    expect(own?.body).toMatch(/max\(16px/);
  });
});
