import { cleanup, fireEvent, render, screen } from "@testing-library/react";
// @ts-expect-error node:fs is available in the Vitest runtime.
import { writeFileSync } from "node:fs";
import type { ReactElement } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const writeTextMock = vi.fn(async (_text: string) => undefined);
const openExternalUrlMock = vi.fn(async (_url: string) => undefined);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async () => undefined,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({
  writeText: (text: string) => writeTextMock(text),
}));
vi.mock("../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/tauri")>()),
  openExternalUrl: (url: string) => openExternalUrlMock(url),
}));

import { ChatMarkdown } from "../components/chat-markdown/ChatMarkdown";
import {
  fenceClosed,
  lenientJsonObject,
  parseDocumentBlock,
  resolveFence,
} from "../lib/chat-markdown/fences";
import type { Code } from "../lib/chat-markdown/mdast";
import { chatMarkdownParser, loadChatMarkdownParser } from "../lib/chat-markdown/parser";
import { isFilePath, splitPaths } from "../lib/chat-markdown/paths";
import { SimpleMarkdown } from "../lib/simple-markdown";
import { CORPUS, type CorpusCase } from "./fixtures/chat-markdown-corpus";
import { LegacyDesktopMarkdown } from "./fixtures/legacy-desktop-markdown";

beforeAll(async () => {
  await loadChatMarkdownParser();
});
afterEach(() => {
  cleanup();
  writeTextMock.mockClear();
  openExternalUrlMock.mockClear();
});

/**
 * What a reader gets from a rendered reply, in one line, whatever the
 * engine's markup: `p(…)`, `h3(…)`, `ul[li(…)]`, `ol@3[…]`, `>(…)`,
 * `pre:lang{…}`, `table(a^|b>;1|2)`, `hr`, `[label](href)`, `**`, `_`, `~~`,
 * a backtick for inline code, `path(…)`, `/` for a line break, `card(title)`,
 * `skeleton`, `doc(title){…}`, `img(…)`, `^n` for a footnote mark.
 */
function semantic(root: Element): string {
  return children(root).trim();
}

function children(node: Node): string {
  let out = "";
  for (const child of Array.from(node.childNodes)) out += piece(child);
  return out;
}

function inline(node: Node): string {
  return children(node).replace(/\s+/g, " ").trim();
}

function piece(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return (node.textContent ?? "").replace(/\n/g, "/");
  }
  if (!(node instanceof Element)) return "";
  const el = node;
  const tag = el.tagName.toLowerCase();
  const cls = el.getAttribute("class") ?? "";
  if (/\bchat-block-skeleton\b/.test(cls)) return " skeleton ";
  if (/\bchat-block\b/.test(cls)) return ` card(${el.getAttribute("aria-label") ?? ""}) `;
  if (/\bchat-md-document\b/.test(cls)) {
    const page = el.querySelector(".chat-md-document-page");
    return ` doc(${el.getAttribute("aria-label") ?? ""}){${page ? semantic(page) : ""}} `;
  }
  if (/(^|\s)[\w-]*-code(\s|$)/.test(cls)) {
    const label = el.querySelector("[class$='-code-lang']")?.textContent ?? "";
    const lang = /^code$/i.test(label) ? "" : label;
    return ` pre${lang ? `:${lang}` : ""}{${el.querySelector("pre")?.textContent ?? ""}} `;
  }
  if (/\bchat-md-footnotes\b/.test(cls)) return ` fn[${children(el).trim()}] `;
  if (/\bchat-md-path\b/.test(cls)) return `path(${el.textContent ?? ""})`;
  if (/\bchat-md-picture\b/.test(cls)) return `img(${el.textContent ?? ""})`;
  if (/\bsimple-markdown-heading\b/.test(cls)) {
    return ` h${el.getAttribute("data-level")}(${inline(el)}) `;
  }
  if (el.getAttribute("aria-hidden") === "true" && tag !== "span") return "";
  switch (tag) {
    case "button":
    case "svg":
    case "input":
      return "";
    case "p":
      return ` p(${inline(el)}) `;
    case "h1":
    case "h2":
    case "h3":
    case "h4":
    case "h5":
    case "h6":
      return ` h${el.getAttribute("data-depth") ?? tag[1]}(${inline(el)}) `;
    case "ul":
      return ` ul[${children(el).trim()}] `;
    case "ol": {
      const start = el.getAttribute("start");
      return ` ol${start && start !== "1" ? `@${start}` : ""}[${children(el).trim()}] `;
    }
    case "li": {
      const box = el.querySelector(":scope > input[type=checkbox]");
      const mark = box ? ((box as HTMLInputElement).checked ? "[x]" : "[ ]") : "";
      return ` li${mark}(${children(el).replace(/\s+/g, " ").trim()}) `;
    }
    case "blockquote":
      return ` >(${children(el).replace(/\s+/g, " ").trim()}) `;
    case "pre":
      return ` pre{${el.textContent ?? ""}} `;
    case "hr":
      return " hr ";
    case "table":
      return ` table(${Array.from(el.querySelectorAll("tr"))
        .map((row) =>
          Array.from(row.children)
            .map((cell) => inline(cell) + alignMark(cell))
            .join("|"),
        )
        .join(";")}) `;
    case "br":
      return "/";
    case "a":
      return `[${inline(el)}](${el.getAttribute("href") ?? ""})`;
    case "strong":
    case "b":
      return `**${inline(el)}**`;
    case "em":
    case "i":
      return `_${inline(el)}_`;
    case "del":
    case "s":
      return `~~${inline(el)}~~`;
    case "code":
      return `\`${el.textContent ?? ""}\``;
    case "sup":
      return `^${el.textContent ?? ""}`;
    default:
      return children(el);
  }
}

function alignMark(cell: Element): string {
  const align =
    cell.getAttribute("data-align") ??
    cell.getAttribute("align") ??
    (cell as HTMLElement).style?.textAlign ??
    "";
  // Left is every engine's default, written or not: only a centred or a
  // right-hand column reads differently.
  return align === "center" ? "^" : align === "right" ? ">" : "";
}

/** Collapses the spacing between blocks, so the reading compares. */
function tidy(text: string): string {
  return text
    .replace(/\s+/g, " ")
    .replace(/ ([)\]}])/g, "$1")
    .replace(/([([{]) /g, "$1")
    .trim();
}

function read(element: ReactElement): string {
  const { container } = render(element);
  const text = tidy(semantic(container.firstElementChild ?? container));
  cleanup();
  return text;
}

const engines = {
  next: (markdown: string) => read(<ChatMarkdown markdown={markdown} />),
  desktop: (markdown: string) => read(<LegacyDesktopMarkdown markdown={markdown} />),
  mobile: (markdown: string) => read(<SimpleMarkdown text={markdown} />),
};

describe("chat markdown corpus", () => {
  it("holds at least sixty cases, Morgan's three defects among them", () => {
    expect(CORPUS.length).toBeGreaterThanOrEqual(60);
    expect(new Set(CORPUS.map((entry) => entry.id)).size).toBe(CORPUS.length);
    for (const defect of ["code-letter", "raw-links", "numbering"] as const) {
      expect(CORPUS.some((entry) => entry.defect === defect)).toBe(true);
    }
  });

  it.each(CORPUS.map((entry) => [entry.id, entry] as [string, CorpusCase]))(
    "%s reads as expected",
    (_id, entry) => {
      expect(engines.next(entry.markdown)).toBe(entry.expect);
    },
  );

  // Where the former engines part from the expected reading, frozen: a case
  // that starts agreeing (or stops) must be looked at, not slip by.
  it("shows where the former desktop and mobile engines went wrong", () => {
    const report = CORPUS.map((entry) => ({
      id: entry.id,
      defect: entry.defect,
      markdown: entry.markdown,
      expect: entry.expect,
      next: engines.next(entry.markdown),
      desktop: engines.desktop(entry.markdown),
      mobile: engines.mobile(entry.markdown),
    }));
    const dump = import.meta.env.CHAT_MD_DUMP as string | undefined;
    if (dump) writeFileSync(dump, JSON.stringify(report, null, 2));
    const wrong = (engine: "desktop" | "mobile") =>
      report.filter((row) => row[engine] !== row.expect).map((row) => row.id);
    expect(wrong("desktop")).toEqual(DESKTOP_WRONG);
    expect(wrong("mobile")).toEqual(MOBILE_WRONG);
    for (const row of report.filter((entry) => entry.defect)) {
      expect(row.desktop === row.expect && row.mobile === row.expect).toBe(false);
    }
  });
});

const DESKTOP_WRONG: string[] = [
  "letter-inline-triple-backticks",
  "letter-opener-with-text",
  "letter-as-document",
  "links-json-on-fence-line",
  "links-without-version",
  "links-typographic-quotes",
  "links-json-split-over-fence-line",
  "ordered-start-three",
  "ordered-split-by-paragraph",
  "ordered-with-indented-paragraph",
  "ordered-with-nested-bullets",
  "bullets-star-plus",
  "ordered-paren",
  "ordered-start-zero",
  "nested-three-levels",
  "task-list",
  "loose-list",
  "list-item-with-code",
  "fence-backticks-lang",
  "fence-tildes",
  "fence-four-backticks",
  "indented-code",
  "inline-code-backticks",
  "fence-info-with-meta",
  "letter-fence-words",
  "quote-with-code",
  "atx-headings",
  "setext-heading",
  "heading-closing-hashes",
  "emphasis-forms",
  "strikethrough",
  "escapes",
  "entities",
  "hard-breaks",
  "autolink-angle",
  "autolink-literal",
  "reference-link",
  "unsafe-link",
  "image",
  "mailto",
  "quote-lazy",
  "table-align",
  "table-no-outer-pipes",
  "table-escaped-pipe",
  "table-br",
  "table-short-row",
  "table-long-row",
  "thematic-breaks",
  "footnote",
  "path-in-prose",
  "path-in-code",
  "block-unknown-kind",
  "block-wrong-version",
  "document-json-body",
  "document-tildes",
  "mixed-answer",
];
const MOBILE_WRONG: string[] = [
  "letter-inline-triple-backticks",
  "letter-opener-with-text",
  "letter-as-document",
  "links-json-on-fence-line",
  "links-without-version",
  "links-typographic-quotes",
  "links-json-split-over-fence-line",
  "ordered-start-three",
  "ordered-split-by-paragraph",
  "ordered-then-bullets",
  "ordered-with-indented-paragraph",
  "ordered-with-nested-bullets",
  "bullets-star-plus",
  "ordered-start-zero",
  "nested-three-levels",
  "task-list",
  "loose-list",
  "list-item-with-code",
  "fence-tildes",
  "fence-four-backticks",
  "fence-empty",
  "indented-code",
  "inline-code-backticks",
  "fence-info-with-meta",
  "letter-fence-words",
  "quote-with-code",
  "setext-heading",
  "heading-closing-hashes",
  "emphasis-forms",
  "strikethrough",
  "escapes",
  "entities",
  "hard-breaks",
  "soft-break",
  "autolink-angle",
  "autolink-literal",
  "reference-link",
  "unsafe-link",
  "image",
  "mailto",
  "quote-paragraphs",
  "quote-with-list",
  "quote-nested",
  "quote-lazy",
  "table-escaped-pipe",
  "table-br",
  "thematic-breaks",
  "footnote",
  "path-in-prose",
  "path-in-code",
  "document-json-body",
  "document-tildes",
  "mixed-answer",
];

function fence(markdown: string): { node: Code; source: string } {
  const parse = chatMarkdownParser();
  if (!parse) throw new Error("parser not loaded");
  const node = parse(markdown).children[0] as Code;
  return { node, source: markdown };
}

describe("fence tolerance", () => {
  it("reads JSON as written, then with typographic quotes and trailing commas mended", () => {
    expect(lenientJsonObject('{"a":1}')).toEqual({ a: 1 });
    expect(lenientJsonObject("{“a”: 1,}")).toEqual({ a: 1 });
    expect(lenientJsonObject('{"a":[1,2,],}')).toEqual({ a: [1, 2] });
    expect(lenientJsonObject("[1]")).toBeNull();
    expect(lenientJsonObject("not json")).toBeNull();
  });

  it("knows a closed fence from an open one, by its own character and length", () => {
    expect(fenceClosed(fence("```js\nx\n```").source, fence("```js\nx\n```").node)).toBe(true);
    const open = fence("```js\nx");
    expect(fenceClosed(open.source, open.node)).toBe(false);
    const tildes = fence("~~~\nx\n~~~");
    expect(fenceClosed(tildes.source, tildes.node)).toBe(true);
    const longer = fence("````\nx\n```\n");
    expect(fenceClosed(longer.source, longer.node)).toBe(false);
  });

  it("shows a skeleton for an open card while streaming, code once the reply is done", () => {
    const open = fence('```subrosa:links\n{"v":1,');
    expect(resolveFence(open.node, open.source, true)?.type).toBe("skeleton");
    expect(resolveFence(open.node, open.source, false)?.type).toBe("code");
    const plain = fence("```ts\nx\n```");
    expect(resolveFence(plain.node, plain.source, false)).toBeNull();
  });

  it("reads a document's title from its fence line or its JSON, and refuses an empty one", () => {
    expect(parseDocumentBlock("Lettre", "Bonjour")).toEqual({ title: "Lettre", text: "Bonjour" });
    expect(parseDocumentBlock('"Lettre"', "Bonjour")).toEqual({ title: "Lettre", text: "Bonjour" });
    expect(parseDocumentBlock('{"title":"Mot"}', "Texte")).toEqual({ title: "Mot", text: "Texte" });
    expect(parseDocumentBlock(null, '{"title":"Mot","body":"Texte"}')).toEqual({
      title: "Mot",
      text: "Texte",
    });
    expect(parseDocumentBlock("Vide", "  \n")).toBeNull();
  });
});

describe("paths", () => {
  it("marks absolute and home paths with an extension, and nothing else", () => {
    expect(isFilePath("/Users/me/a.md")).toBe(true);
    expect(isFilePath("~/notes/b.txt")).toBe(true);
    expect(isFilePath("https://example.com/a.md")).toBe(false);
    expect(isFilePath("et/ou")).toBe(false);
    expect(splitPaths("Voir ~/x/y.pdf, puis /tmp/z.txt.")).toEqual([
      { kind: "text", text: "Voir " },
      { kind: "path", text: "~/x/y.pdf" },
      { kind: "text", text: ", puis " },
      { kind: "path", text: "/tmp/z.txt" },
      { kind: "text", text: "." },
    ]);
    expect(splitPaths("90 km/h et/ou")).toEqual([{ kind: "text", text: "90 km/h et/ou" }]);
  });
});

describe("chat markdown behaviour", () => {
  it("copies a code block's text", async () => {
    render(<ChatMarkdown markdown={"```ts\nconst a = 1;\n```"} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy code" }));
    await vi.waitFor(() => expect(writeTextMock).toHaveBeenCalledWith("const a = 1;"));
    expect(await screen.findByText("Copied")).toBeTruthy();
  });

  it("opens a link through the app's gate, never by navigating the webview", () => {
    render(<ChatMarkdown markdown="[Sub Rosa](https://example.com/sr)" />);
    const anchor = screen.getByRole("link", { name: "Sub Rosa" });
    const event = new MouseEvent("click", { bubbles: true, cancelable: true });
    anchor.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(openExternalUrlMock).toHaveBeenCalledWith("https://example.com/sr");
  });

  it("offers to save a document only where a surface can, with its title and text", () => {
    const markdown = "```subrosa:document Lettre\nMadame,\n\nBien à vous.\n```";
    const { unmount } = render(<ChatMarkdown markdown={markdown} />);
    expect(screen.queryByRole("button", { name: "Save note" })).toBeNull();
    unmount();
    const onSave = vi.fn();
    render(<ChatMarkdown markdown={markdown} onSaveDocument={onSave} />);
    fireEvent.click(screen.getByRole("button", { name: "Save note" }));
    expect(onSave).toHaveBeenCalledWith({ title: "Lettre", text: "Madame,\n\nBien à vous." });
    fireEvent.click(screen.getByRole("button", { name: "Copy document" }));
    return vi.waitFor(() => expect(writeTextMock).toHaveBeenCalledWith("Madame,\n\nBien à vous."));
  });

  it("lets a surface take a fence first, and hands a path to the surface", () => {
    render(
      <ChatMarkdown
        markdown={"```mermaid\ngraph\n```\n\nVoir /Users/me/a.md"}
        renderFence={(node) => (node.lang === "mermaid" ? <figure>diagram</figure> : undefined)}
        renderPath={(path) => <mark>{`file ${path}`}</mark>}
      />,
    );
    expect(screen.getByText("diagram")).toBeTruthy();
    expect(screen.getByText("file /Users/me/a.md")).toBeTruthy();
  });

  it("lights search matches in prose and in code", () => {
    const { container } = render(
      <ChatMarkdown markdown={"Un chat.\n\n```\nchat()\n```"} highlight="chat" />,
    );
    expect(container.querySelectorAll("mark").length).toBe(2);
  });

  it("never lets HTML from a reply become markup", () => {
    const { container } = render(
      <ChatMarkdown markdown={'<img src=x onerror="alert(1)">\n\nun <b>gras</b>'} />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("b")).toBeNull();
    expect(container.textContent).toContain("<img src=x");
  });

  it("scopes footnote anchors to their reply, so two replies never share one", () => {
    const markdown = "Un fait[^1].\n\n[^1]: La source.";
    const { container } = render(
      <>
        <ChatMarkdown markdown={markdown} />
        <ChatMarkdown markdown={markdown} />
      </>,
    );
    const notes = Array.from(container.querySelectorAll(".chat-md-footnotes li"));
    const refs = Array.from(container.querySelectorAll(".chat-md-footnote-ref a"));
    expect(new Set(notes.map((note) => note.id)).size).toBe(2);
    expect(refs.map((ref) => ref.getAttribute("href"))).toEqual(notes.map((note) => `#${note.id}`));
  });

  it("shows sources as chips: title and site, the snippet in the tooltip", () => {
    const markdown =
      '```subrosa:links {"links":[{"title":"Alpha","url":"https://www.example.com/a","snippet":"First one."}]}\n```';
    const { container } = render(<ChatMarkdown markdown={markdown} />);
    const chip = screen.getByRole("button", { name: /Alpha/ });
    expect(chip.closest(".chat-source")).not.toBeNull();
    expect(container.querySelector(".chat-source-domain")?.textContent).toBe("example.com");
    expect(chip.getAttribute("title")).toBe("First one.\nhttps://www.example.com/a");
    fireEvent.click(chip);
    expect(openExternalUrlMock).toHaveBeenCalledWith("https://www.example.com/a");
  });

  it("puts a wide table in a region that scrolls and can take focus", () => {
    render(<ChatMarkdown markdown={"| a | b |\n|---|---|\n| 1 | 2 |"} />);
    const region = screen.getByRole("region", { name: "Table" });
    expect(region.getAttribute("tabindex")).toBe("0");
    expect(region.querySelector("th")?.getAttribute("scope")).toBe("col");
  });
});
