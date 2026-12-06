import { act, fireEvent, render, screen } from "@testing-library/react";
import type { Editor } from "@tiptap/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NotePreview } from "../components/note-editor/NotePreview";
import { showPageBreaks } from "../components/note-editor/page/pageBreaks";
import { PageViewToggle } from "../components/note-editor/WordProcessorToggle";
import { docToMarkdown } from "../lib/note-markdown";
import {
  pageSettings,
  regionPaper,
  setPageView,
  setPaperPreference,
} from "../lib/note-page/preference";

/**
 * The page view: the note on the export's paper, still a note. What jsdom
 * cannot lay out (where the lines fall) is the paginator's, tested on its own;
 * here, what the view adds and what it must never change.
 */

const mobile = vi.hoisted(() => ({ value: false }));
vi.mock("../lib/mobile", () => ({ isMobilePlatform: () => mobile.value }));

afterEach(() => {
  act(() => setPageView(false));
  mobile.value = false;
  window.localStorage.clear();
});

function mount(markdown: string, options: { pageTitle?: string } = { pageTitle: "Site visit" }) {
  const { pageTitle } = options;
  const onChange = vi.fn();
  const view = render(
    <NotePreview noteId="n1" markdown={markdown} onChange={onChange} pageTitle={pageTitle} />,
  );
  const editable = view.container.querySelector(".note-preview") as HTMLElement & {
    editor: Editor;
  };
  return { view, editable, editor: editable.editor, onChange };
}

describe("the page view", () => {
  it("sets the note on the export's paper, with its title, when it is on", () => {
    act(() => setPageView(true));
    const { view } = mount("The lighthouse.");
    const sheet = view.container.querySelector(".note-page[data-on] .note-page-sheet");
    expect(sheet?.getAttribute("data-paper")).toBe(pageSettings().paper);
    expect(view.container.querySelector(".note-page-title")?.textContent).toBe("Site visit");
    expect(screen.getByRole("group", { name: "Paper size" })).toBeTruthy();
    expect(screen.getByRole("group", { name: "Zoom" })).toBeTruthy();
    expect(screen.getByText("1 page")).toBeTruthy();
  });

  it("leaves the title out when the note opens with it", () => {
    act(() => setPageView(true));
    const { view } = mount("# Site visit\n\nThe lighthouse.");
    expect(view.container.querySelector(".note-page-title")).toBeNull();
  });

  it("is a plain note when off, and wherever no title is offered", () => {
    const off = mount("The lighthouse.");
    expect(off.view.container.querySelector(".note-page[data-on]")).toBeNull();
    off.view.unmount();
    act(() => setPageView(true));
    const elsewhere = mount("The lighthouse.", { pageTitle: undefined });
    expect(elsewhere.view.container.querySelector(".note-page[data-on]")).toBeNull();
  });

  it("draws a break as a decoration: the markdown and the history never see it", () => {
    act(() => setPageView(true));
    const markdown = "First page.\n\nSecond page.";
    const { view, editor } = mount(markdown);
    const second = editor.state.doc.child(0).nodeSize;
    act(() =>
      showPageBreaks(editor.view, [
        {
          pos: second,
          context: "block",
          height: 120,
          inset: 62,
          page: 1,
          pages: 2,
          header: "Site visit",
        },
      ]),
    );
    const gap = view.container.querySelector(".note-page-gap");
    expect(gap?.textContent).toContain("1 / 2");
    expect(gap?.textContent).toContain("Site visit");
    expect(gap?.getAttribute("contenteditable")).toBe("false");
    expect(docToMarkdown(editor.state.doc).trim()).toBe(markdown);
    expect(editor.can().undo()).toBe(false);
  });

  it("numbers a contents list and breaks it between entries, only in the page view", () => {
    act(() => setPageView(true));
    const { view, editor } = mount("[[toc]]\n\n# One\n\nText.\n\n## Two\n\nMore.");
    const headings: { pos: number; page: number }[] = [];
    editor.state.doc.descendants((node, pos) => {
      if (node.type.name === "heading") headings.push({ pos, page: headings.length + 1 });
    });
    act(() =>
      showPageBreaks(
        editor.view,
        [
          {
            pos: 0,
            context: "entry",
            entry: 1,
            height: 90,
            inset: 62,
            page: 1,
            pages: 2,
            header: "Site visit",
          },
        ],
        headings,
      ),
    );
    const list = view.container.querySelector(".note-toc-list") as HTMLElement;
    expect(
      Array.from(list.querySelectorAll(".note-toc-page")).map((page) => page.textContent),
    ).toEqual(["1", "2"]);
    const items = Array.from(list.children);
    expect(items[1].classList.contains("note-page-gap-entry")).toBe(true);
    expect(items[1].textContent).toContain("1 / 2");
    expect(docToMarkdown(editor.state.doc)).toContain("[[toc]]");
    act(() => setPageView(false));
    expect(list.querySelector(".note-toc-page")).toBeNull();
    expect(list.querySelector(".note-page-gap-entry")).toBeNull();
  });

  it("takes its breaks away when it is turned off", () => {
    act(() => setPageView(true));
    const { view, editor } = mount("One.\n\nTwo.");
    act(() =>
      showPageBreaks(editor.view, [
        { pos: 5, context: "block", height: 80, inset: 62, page: 1, pages: 2, header: "" },
      ]),
    );
    expect(view.container.querySelector(".note-page-gap")).not.toBeNull();
    act(() => setPageView(false));
    expect(view.container.querySelector(".note-page-gap")).toBeNull();
  });

  it("chooses the export's paper: one preference for the view and the file", () => {
    act(() => setPageView(true));
    const { view } = mount("The lighthouse.");
    act(() => setPaperPreference("letter"));
    expect(window.localStorage.getItem("os-june:note-export-paper")).toBe("letter");
    expect(view.container.querySelector(".note-page-sheet")?.getAttribute("data-paper")).toBe(
      "letter",
    );
    fireEvent.click(screen.getByRole("button", { name: "A4" }));
    expect(window.localStorage.getItem("os-june:note-export-paper")).toBe("a4");
  });

  it("takes the region's paper until one is chosen", () => {
    expect(regionPaper("en-US")).toBe("letter");
    expect(regionPaper("fr-CA")).toBe("letter");
    expect(regionPaper("fr-FR")).toBe("a4");
    expect(regionPaper("not a locale")).toBe("a4");
  });

  it("is switched from the note's header, and remembered for every note", () => {
    render(<PageViewToggle />);
    fireEvent.click(screen.getByRole("button", { name: "Show as pages" }));
    expect(pageSettings().on).toBe(true);
    expect(window.localStorage.getItem("os-june:note-page-view")).toBe("on");
    expect(
      screen.getByRole("button", { name: "Leave the page view" }).getAttribute("aria-pressed"),
    ).toBe("true");
  });

  it("is not offered on a phone, where a sheet is too small to read", () => {
    mobile.value = true;
    const { container } = render(<PageViewToggle />);
    expect(container.querySelector("button")).toBeNull();
    act(() => setPageView(true));
    const { view } = mount("The lighthouse.");
    expect(view.container.querySelector(".note-page[data-on]")).toBeNull();
  });
});
