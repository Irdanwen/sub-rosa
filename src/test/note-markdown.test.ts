import { getSchema } from "@tiptap/react";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { describe, expect, it } from "vitest";
import { noteSchemaExtensions } from "../components/note-editor/extensions";
import { docToMarkdown, markdownToDoc } from "../lib/note-markdown";

/**
 * The gate for the note body's markdown seam.
 *
 * The property that matters is not "markdown normalizes" but **a document the
 * editor can hold survives being written to the file and read back**. Every
 * silent-loss bug this suite exists to prevent — flattened nesting, headings
 * collapsed to level 1, a paragraph reading `- x` coming back as a list — is a
 * violation of exactly that.
 */

const schema = getSchema(noteSchemaExtensions());

function docFrom(json: unknown): ProseMirrorNode {
  return schema.nodeFromJSON(json);
}

/** parse -> serialize -> parse, as JSON, for comparison against the original. */
function roundTripJson(json: unknown) {
  const markdown = docToMarkdown(docFrom(json));
  return { markdown, json: docFrom(markdownToDoc(markdown)).toJSON() };
}

function paragraph(...content: unknown[]) {
  return content.length ? { type: "paragraph", content } : { type: "paragraph" };
}
function text(value: string, ...marks: string[]) {
  return marks.length
    ? { type: "text", text: value, marks: marks.map((type) => ({ type })) }
    : { type: "text", text: value };
}
function doc(...content: unknown[]) {
  return { type: "doc", content };
}
function item(...content: unknown[]) {
  return { type: "listItem", content };
}
function cell(type: "tableHeader" | "tableCell", ...content: unknown[]) {
  return { type, content: [paragraph(...content)] };
}
/** Ids shaped as the app writes them: a UUID derived from the bytes, then
 * the extension. */
const ASSET_A = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png";
const ASSET_B = "a1b2c3d4-e5f6-5789-8abc-def012345678.jpg";
function image(asset: string, alt = "", width: number | null = null) {
  return { type: "noteImage", attrs: { asset, alt, width } };
}
function callout(kind: string, ...content: unknown[]) {
  return { type: "callout", attrs: { kind }, content };
}
function details(summary: string, ...content: unknown[]) {
  return {
    type: "details",
    content: [
      summary ? { type: "detailsSummary", content: [text(summary)] } : { type: "detailsSummary" },
      ...content,
    ],
  };
}
function columns(...cols: unknown[][]) {
  return { type: "columns", content: cols.map((content) => ({ type: "column", content })) };
}
function linkCard(href: string) {
  return { type: "linkCard", attrs: { href } };
}
function table(...rows: unknown[][]) {
  return {
    type: "table",
    content: rows.map((cells) => ({ type: "tableRow", content: cells })),
  };
}

/* ------------------------------------------------------------------ *
 * The regressions this replaces
 * ------------------------------------------------------------------ */

describe("what the previous converter destroyed", () => {
  it("keeps nested bullets nested", () => {
    const markdown = "- one\n  - nested\n    - deeper\n- two";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });

  it("keeps heading levels apart instead of flattening them to one", () => {
    const markdown = "# One\n\n## Two\n\n### Three";
    const parsed = markdownToDoc(markdown) as { content: { attrs: { level: number } }[] };
    expect(parsed.content.map((node) => node.attrs.level)).toEqual([1, 2, 3]);
    expect(docToMarkdown(docFrom(parsed))).toBe(markdown);
  });

  it("clamps a heading deeper than the note styles define", () => {
    const parsed = markdownToDoc("##### Deep") as { content: { attrs: { level: number } }[] };
    expect(parsed.content[0].attrs.level).toBe(3);
  });

  it("keeps an ordered list ordered", () => {
    const markdown = "1. first\n2. second\n3. third";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });

  it("keeps a paragraph that merely looks like a list a paragraph", () => {
    const { markdown, json } = roundTripJson(doc(paragraph(text("- not a list"))));
    expect(markdown).toBe("\\- not a list");
    expect(json).toEqual(doc(paragraph(text("- not a list"))));
  });

  it("keeps a paragraph that merely looks like a heading a paragraph", () => {
    const { json } = roundTripJson(doc(paragraph(text("# not a heading"))));
    expect(json).toEqual(doc(paragraph(text("# not a heading"))));
  });

  it("keeps a task list, with each box in the state it was in", () => {
    const markdown = "- [ ] not done\n- [x] done\n  - [ ] a nested one";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });

  it("keeps a highlight", () => {
    const markdown = "Some ==highlighted== text.";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });

  it("keeps a table, padded so its columns line up", () => {
    const markdown = "| Name | Role      |\n| ---- | --------- |\n| Ana  | **Owner** |";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });

  it("keeps a table's column alignment", () => {
    const markdown = "| a   | b   | c   |\n| :-- | :-: | --: |\n| 1   | 2   | 3   |";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });

  it("keeps quotes, rules, code blocks and strikes", () => {
    const markdown = "> quoted\n\n---\n\n```ts\nconst a = 1;\n```\n\ndone";
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });
});

describe("the blocks past CommonMark, as the file spells them", () => {
  const spelled: [string, string][] = [
    [
      "an image with a caption and a width",
      `![The site, from the north](note-asset:${ASSET_A}){width=60%}`,
    ],
    ["an image with neither", `![](note-asset:${ASSET_B})`],
    [
      "a picture still being made (ADR-0177)",
      "![A lighthouse at dusk](note-job:8d0f6c2a-4b1e-4c3d-9e8f-0a1b2c3d4e5f){width=50%}",
    ],
    ["a callout", "> [!WARNING]\n> The armoire is not ours to move.\n>\n> - ask first"],
    [
      "a collapsible",
      "<details>\n<summary>Minutes &amp; notes</summary>\n\nWhat was said.\n\n</details>",
    ],
    [
      "columns",
      ":::columns\n:::column\n### Left\n\nOne side.\n:::\n:::column\n- the other\n- side\n:::\n:::",
    ],
    ["a page break", "before\n\n<!-- pagebreak -->\n\nafter"],
    ["a table of contents", "[[toc]]\n\n# One\n\n## Two"],
    ["a link card", "<https://example.com/a/b?c=d>"],
  ];
  for (const [name, markdown] of spelled) {
    it(`writes ${name} back exactly as read`, () => {
      expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
    });
  }

  it("reads each spelling as its block, not as text", () => {
    const types = spelled.map(
      ([, markdown]) => (markdownToDoc(markdown).content ?? []).map((node) => node.type)[0],
    );
    expect(types).toEqual([
      "noteImage",
      "noteImage",
      "noteImage",
      "callout",
      "details",
      "columns",
      "paragraph",
      "tableOfContents",
      "linkCard",
    ]);
    expect((markdownToDoc("a\n\n<!-- pagebreak -->").content ?? [])[1].type).toBe("pageBreak");
  });

  it("leaves an image that is not the note's, and loose HTML, as text", () => {
    for (const markdown of [
      "![x](https://example.com/a.png)",
      "![x](x.png)",
      "<details><summary>one line</summary></details>",
      "<details>\nno summary\n</details>",
      ":::columns\nno column\n:::",
      "<http://>",
      "<!-- a comment -->",
      "[[toc]] and more",
    ]) {
      const types = (markdownToDoc(markdown).content ?? []).map((node) => node.type);
      expect(
        types.every((type) => type === "paragraph"),
        markdown,
      ).toBe(true);
    }
  });

  it("keeps a paragraph spelled like one of them a paragraph", () => {
    for (const literal of [
      "<!-- pagebreak -->",
      "[[toc]]",
      "<https://example.com>",
      ":::columns",
      ":::",
      "<details>",
      "</details>",
      `![x](note-asset:${ASSET_A})`,
    ]) {
      const json = doc(paragraph(text(literal)));
      expect(roundTripJson(json).json, literal).toEqual(json);
    }
    const quoted = doc({ type: "blockquote", content: [paragraph(text("[!NOTE]"))] });
    expect(roundTripJson(quoted).json).toEqual(quoted);
  });

  it("nests containers in containers", () => {
    const markdown = [
      ":::columns",
      ":::column",
      "> [!TIP]",
      "> :::columns",
      "> :::column",
      "> inner left",
      "> :::",
      "> :::column",
      "> <details>",
      "> <summary>deep</summary>",
      ">",
      "> ```",
      "> :::",
      "> </details>",
      "> ```",
      ">",
      "> </details>",
      "> :::",
      "> :::",
      ":::",
      ":::column",
      "- item",
      "",
      `  ![in a list](note-asset:${ASSET_A}){width=40%}`,
      ":::",
      ":::",
    ].join("\n");
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });
});

/* ------------------------------------------------------------------ *
 * P1 — a document survives serialization (the property that matters)
 * ------------------------------------------------------------------ */

const DOC_CORPUS: { name: string; json: ReturnType<typeof doc> }[] = [
  { name: "empty", json: doc(paragraph()) },
  { name: "plain paragraph", json: doc(paragraph(text("Hello there."))) },
  {
    name: "every mark",
    json: doc(
      paragraph(
        text("plain "),
        text("bold", "bold"),
        text(" "),
        text("italic", "italic"),
        text(" "),
        text("struck", "strike"),
        text(" "),
        text("code()", "code"),
      ),
    ),
  },
  {
    name: "bold and italic at once",
    json: doc(paragraph(text("a "), text("both", "bold", "italic"), text(" b"))),
  },
  {
    name: "adjacent runs with different marks",
    json: doc(paragraph(text("abc", "italic"), text("def", "bold", "italic"), text("ghi", "bold"))),
  },
  {
    name: "code containing backticks",
    json: doc(paragraph(text("use "), text("a `b` c", "code"))),
  },
  {
    name: "link",
    json: doc(
      paragraph(
        text("see "),
        {
          type: "text",
          text: "the docs",
          marks: [{ type: "link", attrs: { href: "https://example.com/a(b)" } }],
        },
        text(" now"),
      ),
    ),
  },
  {
    name: "link with a space in the target",
    json: doc(
      paragraph({
        type: "text",
        text: "x",
        marks: [{ type: "link", attrs: { href: "https://example.com/a b" } }],
      }),
    ),
  },
  {
    name: "bold link",
    json: doc(
      paragraph({
        type: "text",
        text: "strong link",
        marks: [{ type: "link", attrs: { href: "https://example.com/" } }, { type: "bold" }],
      }),
    ),
  },
  {
    name: "headings at every level",
    json: doc(
      { type: "heading", attrs: { level: 1 }, content: [text("One")] },
      { type: "heading", attrs: { level: 2 }, content: [text("Two")] },
      { type: "heading", attrs: { level: 3 }, content: [text("Three")] },
    ),
  },
  {
    name: "nested bullet lists",
    json: doc({
      type: "bulletList",
      content: [
        item(paragraph(text("one")), {
          type: "bulletList",
          content: [item(paragraph(text("nested")))],
        }),
        item(paragraph(text("two"))),
      ],
    }),
  },
  {
    name: "ordered list starting at three",
    json: doc({
      type: "orderedList",
      attrs: { start: 3 },
      content: [item(paragraph(text("third"))), item(paragraph(text("fourth")))],
    }),
  },
  {
    name: "ordered list inside a bullet",
    json: doc({
      type: "bulletList",
      content: [
        item(paragraph(text("outer")), {
          type: "orderedList",
          attrs: { start: 1 },
          content: [item(paragraph(text("inner")))],
        }),
      ],
    }),
  },
  {
    name: "task list, mixed states",
    json: doc({
      type: "taskList",
      content: [
        { type: "taskItem", attrs: { checked: false }, content: [paragraph(text("open"))] },
        { type: "taskItem", attrs: { checked: true }, content: [paragraph(text("done"))] },
      ],
    }),
  },
  {
    name: "task list nested in a task list",
    json: doc({
      type: "taskList",
      content: [
        {
          type: "taskItem",
          attrs: { checked: false },
          content: [
            paragraph(text("outer")),
            {
              type: "taskList",
              content: [
                {
                  type: "taskItem",
                  attrs: { checked: true },
                  content: [paragraph(text("inner"))],
                },
              ],
            },
          ],
        },
      ],
    }),
  },
  {
    name: "bullet list holding a task list",
    json: doc({
      type: "bulletList",
      content: [
        item(paragraph(text("plan")), {
          type: "taskList",
          content: [
            { type: "taskItem", attrs: { checked: false }, content: [paragraph(text("step"))] },
          ],
        }),
      ],
    }),
  },
  {
    name: "highlight, alone and with other marks",
    json: doc(
      paragraph(
        text("a "),
        text("marked", "highlight"),
        text(" "),
        text("both", "highlight", "bold"),
        text(" b"),
      ),
    ),
  },
  {
    name: "text containing equals signs",
    json: doc(paragraph(text("a = b and c == d and ===="))),
  },
  {
    name: "list item with two paragraphs",
    json: doc({
      type: "bulletList",
      content: [item(paragraph(text("first")), paragraph(text("second")))],
    }),
  },
  {
    name: "blockquote with a list",
    json: doc({
      type: "blockquote",
      content: [
        paragraph(text("quoted")),
        { type: "bulletList", content: [item(paragraph(text("point")))] },
      ],
    }),
  },
  {
    name: "code block with a language",
    json: doc({
      type: "codeBlock",
      attrs: { language: "rust" },
      content: [text('let x = "hi";\nlet y = 2;')],
    }),
  },
  {
    name: "code block containing a fence",
    json: doc({
      type: "codeBlock",
      attrs: { language: null },
      content: [text("```\nnested\n```")],
    }),
  },
  {
    name: "horizontal rule",
    json: doc(paragraph(text("a")), { type: "horizontalRule" }, paragraph(text("b"))),
  },
  {
    name: "hard break",
    json: doc(paragraph(text("first line"), { type: "hardBreak" }, text("second line"))),
  },
  {
    name: "hard break followed by a list marker",
    json: doc(paragraph(text("first"), { type: "hardBreak" }, text("- second"))),
  },
  {
    name: "text full of markdown specials",
    json: doc(paragraph(text("a*b_c`d~e[f]g\\h #i >j -k 1.l"))),
  },
  {
    name: "intra-word underscores",
    json: doc(paragraph(text("call snake_case_name twice"))),
  },
  {
    name: "unmatched delimiters",
    json: doc(paragraph(text("2 ** 3 and ~ and * alone"))),
  },
  {
    name: "a paragraph that merely looks like a table stays a paragraph",
    json: doc(paragraph(text("| a | b |"), { type: "hardBreak" }, text("| - | - |"))),
  },
  {
    name: "table with a header row",
    json: doc(
      table(
        [cell("tableHeader", text("Name")), cell("tableHeader", text("Role"))],
        [cell("tableCell", text("Ana")), cell("tableCell", text("Owner", "bold"))],
        [cell("tableCell"), cell("tableCell", text("empty name"))],
      ),
    ),
  },
  {
    name: "table cells holding pipes, code and links",
    json: doc(
      table(
        [cell("tableHeader", text("a | b")), cell("tableHeader", text("x|y", "code"))],
        [
          cell("tableCell", {
            type: "text",
            text: "docs",
            marks: [{ type: "link", attrs: { href: "https://example.com/a" } }],
          }),
          cell("tableCell", text("ends with a backslash \\")),
        ],
      ),
    ),
  },
  {
    name: "aligned columns",
    json: doc(
      table(
        [
          { type: "tableHeader", attrs: { align: "left" }, content: [paragraph(text("l"))] },
          { type: "tableHeader", attrs: { align: "center" }, content: [paragraph(text("c"))] },
          { type: "tableHeader", attrs: { align: "right" }, content: [paragraph(text("r"))] },
        ],
        [
          { type: "tableCell", attrs: { align: "left" }, content: [paragraph(text("1"))] },
          { type: "tableCell", attrs: { align: "center" }, content: [paragraph(text("2"))] },
          { type: "tableCell", attrs: { align: "right" }, content: [paragraph(text("3"))] },
        ],
      ),
    ),
  },
  {
    name: "table inside a list item, between paragraphs",
    json: doc(
      paragraph(text("before")),
      {
        type: "bulletList",
        content: [
          item(
            paragraph(text("item")),
            table([cell("tableHeader", text("h"))], [cell("tableCell", text("v"))]),
          ),
        ],
      },
      paragraph(text("| after")),
    ),
  },
  {
    name: "two tables in a row",
    json: doc(table([cell("tableHeader", text("one"))]), table([cell("tableHeader", text("two"))])),
  },
  {
    name: "image with a caption full of brackets and backslashes",
    json: doc(image(ASSET_A, "a ] b [ c \\ d *e* `f`", 55), paragraph(text("after"))),
  },
  { name: "image with no caption and no width", json: doc(image(ASSET_B)) },
  {
    name: "image in a list item and in a quote",
    json: doc(
      { type: "bulletList", content: [item(paragraph(text("see")), image(ASSET_A, "x", 30))] },
      { type: "blockquote", content: [image(ASSET_B, "quoted")] },
    ),
  },
  {
    name: "every callout kind",
    json: doc(
      ...["note", "tip", "important", "warning", "caution"].map((kind) =>
        callout(kind, paragraph(text(`${kind} body`))),
      ),
    ),
  },
  {
    name: "callout holding a list, code and a heading",
    json: doc(
      callout(
        "important",
        { type: "heading", attrs: { level: 2 }, content: [text("Heads up")] },
        { type: "bulletList", content: [item(paragraph(text("one")))] },
        { type: "codeBlock", attrs: { language: "sh" }, content: [text("> not a quote\n:::")] },
      ),
    ),
  },
  { name: "empty callout", json: doc(callout("tip", paragraph())) },
  {
    name: "a quote whose first line reads like a callout marker",
    json: doc({ type: "blockquote", content: [paragraph(text("[!TIP]")), paragraph(text("b"))] }),
  },
  {
    name: "collapsible with a summary full of markup",
    json: doc(details("a <b> & c </details> d", paragraph(text("body")))),
  },
  { name: "collapsible with an empty summary and body", json: doc(details("", paragraph())) },
  {
    name: "two columns",
    json: doc(
      columns(
        [paragraph(text("left")), { type: "bulletList", content: [item(paragraph(text("l")))] }],
        [image(ASSET_A, "right", 100)],
      ),
    ),
  },
  {
    name: "three columns, one empty",
    json: doc(columns([paragraph(text("a"))], [paragraph()], [paragraph(text("c"))])),
  },
  {
    name: "columns in a collapsible in a callout",
    json: doc(
      callout("note", details("more", columns([paragraph(text("x"))], [paragraph(text("y"))]))),
    ),
  },
  {
    name: "page breaks and a table of contents",
    json: doc(
      { type: "tableOfContents" },
      { type: "heading", attrs: { level: 1 }, content: [text("One")] },
      { type: "pageBreak" },
      { type: "pageBreak" },
      paragraph(text("two")),
    ),
  },
  {
    name: "link cards",
    json: doc(
      linkCard("https://example.com/"),
      linkCard("http://example.com/a?b=c&d=e#f"),
      paragraph(text("between")),
      linkCard("https://example.com/(paren)"),
    ),
  },
];

describe("a document survives being written and read back", () => {
  for (const entry of DOC_CORPUS) {
    it(entry.name, () => {
      const { json } = roundTripJson(entry.json);
      expect(json).toEqual(docFrom(entry.json).toJSON());
    });
  }
});

/* ------------------------------------------------------------------ *
 * P2 — one round trip normalizes, further ones change nothing
 * ------------------------------------------------------------------ */

const MARKDOWN_CORPUS = [
  "",
  "   ",
  "# Title\n\nA paragraph with **bold**, *italic* and `code`.",
  "* star bullet\n+ plus bullet",
  "1) paren ordered\n2) second",
  "- a\n\n- b",
  "> quote\n> continued\n\nafter",
  "Text with a [link](https://example.com) inside.",
  "| a | b |\n| - | - |\n| 1 | 2 |",
  "<div>raw html</div>",
  "Line one\nLine two\nLine three",
  "***both***",
  "~~struck~~ and ~single~",
  "  - indented start\n    - deeper",
  "#### too deep\n\n###### far too deep",
  "```\nplain fence\n```",
  "---\n\n***\n\n___",
  "Trailing spaces   \nnext line",
  "1. one\n   continued in the item\n2. two",
  "- item\n\n  second paragraph of the item\n\n- next item",
  "A line ending in a backslash \\\nand the next",
  "**unclosed bold and *unclosed italic",
  "[not a link](  )",
  "Footnote-ish [^1] and an ![image](x.png)",
  "- [ ] todo\n- [X] done\n- plain bullet",
  "- plain first\n- [ ] then a box",
  "==mark== and ==== and a = b",
  "1. [ ] a checkbox on an ordered item",
  "| no | delimiter |\n| row | here |",
  "| a | b |\n| --- |",
  "| a |\n| --- |\n| 1 | 2 | 3 |",
  "| `a|b` | c \\| d |\n| - | - |",
  "Paragraph text\n| x |\n| - |\n| 1 |",
  "![a](note-asset:abc.png){width=5%}\n![b](note-asset:abc.png){width=250%}",
  "![cap](note-asset:abc.png) and text after",
  "> [!note]\n> lower-case kind",
  "> [!NOTE]",
  "> [!UNKNOWN]\n> not a kind",
  "<details>\n<summary>unclosed</summary>\nbody runs to the end",
  "<DETAILS>\n<SUMMARY>upper</SUMMARY>\n\nx\n\n</DETAILS>",
  ":::columns\n:::column\nunclosed column",
  ":::columns\n:::column\na\n:::\nstray\n:::",
  "text\n:::\nmore",
  "a\n<!--  PAGEBREAK  -->\nb",
  "[[TOC]]",
  "<https://example.com>  \n<ftp://example.com>",
  "Paragraph\n<details>\n<summary>s</summary>\nb\n</details>",
];

describe("markdown normalizes once and then holds still", () => {
  for (const source of MARKDOWN_CORPUS) {
    it(JSON.stringify(source.slice(0, 40)), () => {
      const once = docToMarkdown(docFrom(markdownToDoc(source)));
      const twice = docToMarkdown(docFrom(markdownToDoc(once)));
      expect(twice).toBe(once);
    });
  }
});

describe("markdown keeps the user's characters", () => {
  for (const source of MARKDOWN_CORPUS) {
    it(JSON.stringify(source.slice(0, 40)), () => {
      const normalized = docToMarkdown(docFrom(markdownToDoc(source)));
      // Strip syntax, keep prose. The checkbox goes first and whole: its state
      // is a marker, and `[X]` normalizing to `[x]` is not a lost character.
      // So are the markers of the blocks past CommonMark: their case, a
      // closer written for an unclosed container and a clamped width are
      // syntax, not text.
      const visible = (value: string) =>
        value
          .replace(/\[[ xX]\]/g, "")
          .replace(/\[!(?:note|tip|important|warning|caution)\]/gi, "")
          .replace(
            /<\/?(?:details|summary)>|:::(?:columns?)?|<!--\s*pagebreak\s*-->|\[\[toc\]\]|\{width=\d+%\}/gi,
            "",
          )
          .replace(/[\s\\`*~=[\]_>#|(){}.+-]/g, "");
      expect(visible(normalized)).toBe(visible(source));
    });
  }
});

/* ------------------------------------------------------------------ *
 * What markdown cannot hold
 * ------------------------------------------------------------------ */

/**
 * The normalizations the module documents, reimplemented here from its prose
 * rather than shared with it.
 *
 * The point of writing them twice is that the property below then asserts
 * something real: that these rules are the *only* difference a round trip can
 * make. A helper exported from the module and reused here would agree with the
 * serializer by construction, including where both are wrong.
 */
/** ProseMirror JSON, loosely enough typed that the normalizer can take a
 * document apart and put it back together. */
type J = {
  type: string;
  text?: string;
  attrs?: Record<string, unknown>;
  marks?: { type: string; attrs?: Record<string, unknown> }[];
  content?: J[];
};

const TEXTBLOCK = new Set(["paragraph", "heading"]);
const CELL = new Set(["tableHeader", "tableCell"]);
const LIST = new Set(["bulletList", "orderedList", "taskList"]);

function isBreak(node: J) {
  return node.type === "hardBreak";
}

/** Bare text is the only inline node whose rendering can end a line in a
 * space: every mark closes with a delimiter of its own. */
function endsRenderedLineInSpace(node: J | undefined) {
  return node?.type === "text" && !node.marks?.length && /\s$/.test(node.text ?? "");
}

/** Apply the four documented rules to one textblock. Returns null when nothing
 * is left of it. `oneLine` is a heading's rule, which a table cell shares. */
function normalizeTextblock(node: J, oneLine = node.type === "heading"): J | null {
  let kids = [...(node.content ?? [])];

  while (kids.length && isBreak(kids[kids.length - 1])) kids.pop();
  while (kids.length && isBreak(kids[0])) kids.shift();
  kids = kids.filter((kid, index) => !(isBreak(kid) && isBreak(kids[index - 1] ?? { type: "" })));

  if (oneLine) {
    const flattened: J[] = [];
    for (const kid of kids) {
      if (!isBreak(kid)) {
        flattened.push(kid);
        continue;
      }
      if (!endsRenderedLineInSpace(flattened[flattened.length - 1])) {
        flattened.push({ type: "text", text: " " });
      }
    }
    kids = flattened;
  }

  kids = kids.map((kid, index) => {
    const atLineEnd = index === kids.length - 1 || isBreak(kids[index + 1]);
    if (!atLineEnd || kid.type !== "text" || kid.marks?.length) return kid;
    return { ...kid, text: (kid.text ?? "").replace(/[ \t]+$/, "") };
  });

  kids = kids.filter((kid) => kid.type !== "text" || (kid.text ?? "").length > 0);
  return kids.length ? { ...node, content: kids } : null;
}

/** A table cell's paragraph: one line, trimmed at both ends, and a pipe in a
 * link target spelled `%7C`. Never dropped: an empty cell is still a cell. */
function normalizeCellParagraph(paragraphNode: J): J {
  const withHrefs: J = {
    ...paragraphNode,
    content: paragraphNode.content?.map((kid) =>
      kid.marks?.some((mark) => mark.type === "link")
        ? {
            ...kid,
            marks: kid.marks.map((mark) =>
              mark.type === "link"
                ? {
                    ...mark,
                    attrs: {
                      ...mark.attrs,
                      href: String(mark.attrs?.href ?? "").replace(/\|/g, "%7C"),
                    },
                  }
                : mark,
            ),
          }
        : kid,
    ),
  };
  const normalized = normalizeTextblock(withHrefs, true);
  if (!normalized) return { type: "paragraph" };
  const kids = [...(normalized.content ?? [])];
  const first = kids[0];
  if (first?.type === "text" && !first.marks?.length) {
    kids[0] = { ...first, text: (first.text ?? "").replace(/^[ \t]+/, "") };
  }
  const content = kids.filter((kid) => kid.type !== "text" || (kid.text ?? "").length > 0);
  return content.length ? { ...normalized, content } : { type: "paragraph" };
}

/** The first row is the header, every column takes its header cell's
 * alignment, and each cell is one line. */
function normalizeTable(node: J): J {
  const rows = node.content ?? [];
  const aligns = (rows[0]?.content ?? []).map((first) => first.attrs?.align ?? null);
  return {
    ...node,
    content: rows.map((row, rowIndex) => ({
      ...row,
      content: (row.content ?? []).map((tableCell, column) => ({
        type: rowIndex === 0 ? "tableHeader" : "tableCell",
        attrs: { colspan: 1, rowspan: 1, colwidth: null, align: aligns[column] ?? null },
        content: [normalizeCellParagraph(tableCell.content?.[0] ?? { type: "paragraph" })],
      })),
    })),
  };
}

/** Two lists of the same kind with nothing between them read back as one. */
function mergeAdjacentLists(blocks: J[]): J[] {
  const merged: J[] = [];
  for (const block of blocks) {
    const previous = merged[merged.length - 1];
    if (previous && LIST.has(block.type) && previous.type === block.type) {
      merged[merged.length - 1] = {
        ...previous,
        content: [...(previous.content ?? []), ...(block.content ?? [])],
      };
      continue;
    }
    merged.push(block);
  }
  return merged;
}

const CALLOUT_KINDS = ["note", "tip", "important", "warning", "caution"];

function normalizeChildren(content: J[]): J[] {
  return mergeAdjacentLists(
    content.map(normalizeBlock).filter((child): child is J => child !== null),
  );
}

/** A container keeps its shape when emptied: one empty paragraph. */
function containerChildren(content: J[]): J[] {
  const children = normalizeChildren(content);
  return children.length ? children : [{ type: "paragraph" }];
}

/** A caption and a summary are one line. */
function singleLine(value: unknown) {
  return String(value ?? "").replace(/\r\n?|\n/g, " ");
}

/** The image rules: a clean id or no image, a whole width from 10 to 100. */
function normalizeImage(node: J): J | null {
  const clean = (value: unknown) => String(value ?? "").replace(/[^A-Za-z0-9._-]/g, "");
  // A file wins over a job; a node with neither is not written at all.
  const asset = clean(node.attrs?.asset);
  const job = asset ? "" : clean(node.attrs?.job);
  if (!asset && !job) return null;
  const raw = node.attrs?.width;
  const width =
    typeof raw === "number" && Number.isFinite(raw)
      ? Math.min(100, Math.max(10, Math.round(raw)))
      : null;
  return {
    ...node,
    attrs: { ...node.attrs, asset, job, alt: singleLine(node.attrs?.alt), width },
  };
}

/** A card's address, percent-encoded where it would end early; anything that
 * is not an http(s) address is a paragraph of its characters. */
function normalizeLinkCard(node: J): J | null {
  const href = String(node.attrs?.href ?? "");
  if (/^https?:\/\/\S/i.test(href)) {
    return {
      ...node,
      attrs: { href: href.replace(/[\s<>]/g, (char) => encodeURIComponent(char)) },
    };
  }
  return normalizeTextblock({
    type: "paragraph",
    content: href ? [{ type: "text", text: href }] : [],
  });
}

function normalizeBlock(node: J): J | null {
  if (node.type === "codeBlock") return node;
  if (node.type === "table") return normalizeTable(node);
  if (CELL.has(node.type)) return node;
  if (TEXTBLOCK.has(node.type)) return normalizeTextblock(node);
  if (node.type === "noteImage") return normalizeImage(node);
  if (node.type === "linkCard") return normalizeLinkCard(node);
  if (node.type === "callout") {
    const kind = String(node.attrs?.kind ?? "").toLowerCase();
    return {
      ...node,
      attrs: { kind: CALLOUT_KINDS.includes(kind) ? kind : "note" },
      content: containerChildren(node.content ?? []),
    };
  }
  if (node.type === "column") return { ...node, content: containerChildren(node.content ?? []) };
  if (node.type === "columns") {
    return { ...node, content: (node.content ?? []).map((column) => normalizeBlock(column) as J) };
  }
  if (node.type === "details") {
    const [summary, ...body] = node.content ?? [];
    const words = singleLine((summary?.content ?? []).map((kid) => kid.text ?? "").join(""));
    return {
      ...node,
      content: [
        words
          ? { type: "detailsSummary", content: [{ type: "text", text: words }] }
          : { type: "detailsSummary" },
        ...containerChildren(body),
      ],
    };
  }
  if (!node.content) return node;
  const content = normalizeChildren(node.content);
  return content.length ? { ...node, content } : null;
}

function normalizeDoc(json: J): J {
  return { type: "doc", content: containerChildren(json.content ?? []) };
}

describe("the states markdown cannot hold, one by one", () => {
  it("drops a hard break at the end of a block", () => {
    const { json } = roundTripJson(doc(paragraph(text("a"), { type: "hardBreak" })));
    expect(json).toEqual(doc(paragraph(text("a"))));
  });

  it("drops a hard break at the start of a block", () => {
    const { json } = roundTripJson(doc(paragraph({ type: "hardBreak" }, text("a"))));
    expect(json).toEqual(doc(paragraph(text("a"))));
  });

  it("collapses consecutive hard breaks, which would be a blank line", () => {
    const { json } = roundTripJson(
      doc(paragraph(text("a"), { type: "hardBreak" }, { type: "hardBreak" }, text("b"))),
    );
    expect(json).toEqual(doc(paragraph(text("a"), { type: "hardBreak" }, text("b"))));
  });

  it("turns a hard break in a heading into a space, outside the marks", () => {
    const { markdown, json } = roundTripJson(
      doc({
        type: "heading",
        attrs: { level: 2 },
        content: [text("one", "bold"), { type: "hardBreak" }, text("two")],
      }),
    );
    expect(markdown).toBe("## **one** two");
    expect(json).toEqual(
      doc({ type: "heading", attrs: { level: 2 }, content: [text("one", "bold"), text(" two")] }),
    );
  });

  it("does not double a space the heading already ends with", () => {
    const { markdown } = roundTripJson(
      doc({
        type: "heading",
        attrs: { level: 1 },
        content: [text("one "), { type: "hardBreak" }, text("two")],
      }),
    );
    expect(markdown).toBe("# one two");
  });

  it("trims trailing whitespace, but not inside a code block", () => {
    expect(roundTripJson(doc(paragraph(text("a   ")))).json).toEqual(doc(paragraph(text("a"))));
    const code = doc({
      type: "codeBlock",
      attrs: { language: null },
      content: [text("a   \n  b")],
    });
    expect(roundTripJson(code).json).toEqual(code);
  });

  it("keeps whitespace that a mark encloses", () => {
    const json = doc(paragraph(text("a   ", "bold")));
    expect(roundTripJson(json).json).toEqual(json);
  });

  it("drops a block left with nothing in it", () => {
    const { json } = roundTripJson(doc(paragraph(text("a")), paragraph(), paragraph(text("b"))));
    expect(json).toEqual(doc(paragraph(text("a")), paragraph(text("b"))));
  });

  it("does not escape a bracket that opens nothing", () => {
    const { markdown } = roundTripJson(doc(paragraph(text("see [t:12] and [1] and ~ here"))));
    expect(markdown).toBe("see [t:12] and [1] and ~ here");
  });

  it("escapes a bracket that would close a link, and a doubled tilde", () => {
    const literal = doc(paragraph(text("[a](b) and ~~x~~")));
    const { markdown, json } = roundTripJson(literal);
    expect(markdown).toBe("[a\\](b) and \\~~x\\~~");
    expect(json).toEqual(literal);
  });

  it("escapes a bracket inside a link's own text", () => {
    const json = doc(
      paragraph({
        type: "text",
        text: "a]b",
        marks: [{ type: "link", attrs: { href: "https://example.com/" } }],
      }),
    );
    expect(roundTripJson(json).json).toEqual(docFrom(json).toJSON());
  });

  it("reads two adjacent lists of the same kind back as one", () => {
    const { json } = roundTripJson(
      doc(
        { type: "bulletList", content: [item(paragraph(text("a")))] },
        { type: "bulletList", content: [item(paragraph(text("b")))] },
      ),
    );
    expect(json).toEqual(
      doc({
        type: "bulletList",
        content: [item(paragraph(text("a"))), item(paragraph(text("b")))],
      }),
    );
  });

  it("keeps an emptied callout, column and collapsible, each with one empty paragraph", () => {
    const json = doc(
      callout("warning", paragraph()),
      details("s", paragraph()),
      columns([paragraph()], [paragraph(text("b"))]),
    );
    expect(roundTripJson(json).json).toEqual(docFrom(json).toJSON());
  });

  it("reads a callout of an unknown kind as a note", () => {
    const { markdown, json } = roundTripJson(doc(callout("shout", paragraph(text("a")))));
    expect(markdown).toBe("> [!NOTE]\n> a");
    expect(json).toEqual(docFrom(doc(callout("note", paragraph(text("a"))))).toJSON());
  });

  it("puts a caption and a summary on one line", () => {
    const { json } = roundTripJson(
      doc(image(ASSET_A, "one\ntwo"), details("three\nfour", paragraph(text("x")))),
    );
    expect(json).toEqual(
      docFrom(doc(image(ASSET_A, "one two"), details("three four", paragraph(text("x"))))).toJSON(),
    );
  });

  it("keeps the file and drops the job when a picture has both", () => {
    const both = {
      type: "noteImage",
      attrs: { asset: ASSET_A, job: "8d0f6c2a-4b1e-4c3d-9e8f-0a1b2c3d4e5f", alt: "", width: null },
    };
    const { markdown } = roundTripJson(doc(both as ReturnType<typeof image>));
    expect(markdown).toBe(`![](note-asset:${ASSET_A})`);
  });

  it("rounds and clamps an image's width", () => {
    const { markdown } = roundTripJson(
      doc(image(ASSET_A, "", 4.4), image(ASSET_A, "", 62.5), image(ASSET_A, "", 300)),
    );
    expect(markdown).toBe(
      [10, 63, 100].map((width) => `![](note-asset:${ASSET_A}){width=${width}%}`).join("\n\n"),
    );
  });

  it("keeps only safe characters in an image id, and drops an image left with none", () => {
    const { markdown, json } = roundTripJson(
      doc(image("../../etc/pass wd.png"), image(" / "), paragraph(text("kept"))),
    );
    expect(markdown).toBe("![](note-asset:....etcpasswd.png)\n\nkept");
    expect(json).toEqual(
      docFrom(doc(image("....etcpasswd.png"), paragraph(text("kept")))).toJSON(),
    );
  });

  it("encodes what would end a card's address, and turns a card that is not http(s) into text", () => {
    const { markdown, json } = roundTripJson(
      doc(linkCard("https://example.com/a b<c>"), linkCard("javascript:alert(1)"), linkCard("")),
    );
    expect(markdown).toBe("<https://example.com/a%20b%3Cc%3E>\n\njavascript:alert(1)");
    expect(json).toEqual(
      docFrom(
        doc(linkCard("https://example.com/a%20b%3Cc%3E"), paragraph(text("javascript:alert(1)"))),
      ).toJSON(),
    );
  });

  it("keeps two adjacent lists of different kinds apart", () => {
    const json = doc(
      { type: "bulletList", content: [item(paragraph(text("a")))] },
      { type: "orderedList", attrs: { start: 1 }, content: [item(paragraph(text("b")))] },
    );
    expect(roundTripJson(json).json).toEqual(docFrom(json).toJSON());
  });
});

/* ------------------------------------------------------------------ *
 * The markdown this app actually produces
 * ------------------------------------------------------------------ */

/**
 * A synthetic corpus proves the converter is self-consistent. These are the
 * three shapes that really reach a note: `note_generate.md` writes `#`
 * headings and bullets, a long-form summary writes `##` headings carrying a
 * `[t:N]` marker (ADR-0027), and the assistant writes whatever it likes
 * through `crate::agent_notes`.
 */
const REAL_WORLD = {
  "a generated meeting note": [
    "# Pricing decision",
    "",
    "- Agreed to hold the current tier until the Q4 review.",
    "- **Marie** owns the migration plan, due Friday.",
    "",
    "# Open questions",
    "",
    "- Whether the enterprise SLA covers the EU region.",
  ].join("\n"),

  "a long-form summary with chapter markers": [
    "The recording is a two-hour conversation about distributed systems.",
    "",
    "## [t:12] The pricing question",
    "",
    'She pushes back: "the number is not the point, the commitment is".',
    "",
    "## [t:87] What they decided",
    "",
    "1. Ship the smaller change first.",
    "2. Revisit in November.",
  ].join("\n"),

  "a note the assistant wrote": [
    "# Recipe",
    "",
    "> From the podcast, roughly transcribed.",
    "",
    "1. Warm the pan.",
    "   - Cast iron works best.",
    "2. Add `2 tbsp` of oil.",
    "",
    "See [the original](https://example.com/ep/12) for the timings.",
    "",
    "---",
    "",
    "```sh",
    "curl -s https://example.com | jq .",
    "```",
  ].join("\n"),

  "a meeting note with things to do": [
    "# Séance du 31 août",
    "",
    "- [x] Envoyer les PDF via wetransfert",
    "- [ ] Prévenir Sébastien de la date d'intervention",
    "  - [ ] confirmer avec son électricien",
    "- [ ] Refaire le FIA quand les plans sont envoyés",
    "",
    "Le point ==bloquant== reste la facture de l'électricien.",
  ].join("\n"),

  "a note with a table in it": [
    "# Numbers",
    "",
    "| region | growth |",
    "| ------ | ------ |",
    "| EU     | 12%    |",
    "",
    "The table renders as a table, and every character is still here.",
  ].join("\n"),
};

describe("the markdown this app actually writes", () => {
  for (const [name, source] of Object.entries(REAL_WORLD)) {
    it(`${name} survives unchanged`, () => {
      expect(docToMarkdown(docFrom(markdownToDoc(source)))).toBe(source);
    });
  }
});

/* ------------------------------------------------------------------ *
 * P3 — generated documents, so the corpus cannot be the whole test
 * ------------------------------------------------------------------ */

/** A small deterministic PRNG: a seeded run reproduces exactly, so a failure
 * is a bug report and not a coin toss. */
function makeRandom(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}

const WORDS = [
  "alpha",
  "beta",
  "- gamma",
  "delta*",
  "_epsilon",
  "zeta`",
  "#eta",
  "> theta",
  "1. iota",
  "kappa]",
  "[lambda",
  "mu~nu",
  "xi\\omicron",
  "pi",
  "snake_case_word",
  "rho ** sigma",
  "tau",
  "***upsilon",
  "phi | chi",
  "psi",
  "omega   ",
  "| pipe",
];
const MARK_NAMES = ["bold", "italic", "strike", "code", "highlight"] as const;

function randomInline(random: () => number, depth: number): unknown[] {
  const count = 1 + Math.floor(random() * 3);
  const nodes: unknown[] = [];
  for (let index = 0; index < count; index += 1) {
    if (random() < 0.15 && nodes.length) {
      nodes.push({ type: "hardBreak" });
      continue;
    }
    const value = WORDS[Math.floor(random() * WORDS.length)];
    const marks: { type: string; attrs?: Record<string, unknown> }[] = [];
    if (random() < 0.4) {
      const name = MARK_NAMES[Math.floor(random() * MARK_NAMES.length)];
      marks.push({ type: name });
      // `code` is exclusive in practice: the serializer writes the span whole.
      if (name !== "code" && random() < 0.3) marks.push({ type: "bold" });
    } else if (random() < 0.15 && depth === 0) {
      marks.push({ type: "link", attrs: { href: "https://example.com/x" } });
    }
    const unique = marks.filter(
      (mark, position) => marks.findIndex((other) => other.type === mark.type) === position,
    );
    nodes.push(
      unique.length ? { type: "text", text: value, marks: unique } : { type: "text", text: value },
    );
  }
  return nodes;
}

const CAPTIONS = [
  "",
  "The site",
  "a ] b [ c",
  "back\\slash \\]",
  "*not* `marks`",
  "line\nbreak",
  "  spaced  ",
];
const ASSETS = [ASSET_A, ASSET_B, "../bad id/x.png", " / ", ""];
/** Pending generations (ADR-0177): an id, nothing, or one that cleans away. */
const JOBS = ["", "", "8d0f6c2a-4b1e-4c3d-9e8f-0a1b2c3d4e5f", "../job id"];
const WIDTHS = [null, 10, 33, 60, 100, 4.6, 250];
const SUMMARIES = ["", "More", "a <b> & c", "</details>", "&lt; already", "line\nbreak", "  pad  "];
const CARD_HREFS = [
  "https://example.com/",
  "http://example.com/a b<c>",
  "https://例え.jp/パス?q=1",
  "mailto:someone@example.com",
  "ftp://example.com/file",
  "",
];
const KINDS = ["note", "tip", "important", "warning", "caution", "NOTE", "shout"];

function pick<T>(random: () => number, values: readonly T[]): T {
  return values[Math.floor(random() * values.length)];
}

/** A container's blocks, sometimes with an empty paragraph among them, so the
 * rule that a container keeps its shape when emptied is exercised. */
function randomChildren(random: () => number, depth: number): unknown[] {
  const count = Math.floor(random() * 3);
  const children = Array.from({ length: count }, () => randomBlock(random, depth + 1));
  if (!children.length || random() < 0.2) children.push({ type: "paragraph" });
  return children;
}

/** One of the blocks past CommonMark. Containers only above depth 2, like the
 * lists, so a document stays a size a failure can be read from. */
function randomExtendedBlock(random: () => number, depth: number): unknown {
  const roll = Math.floor(random() * 7);
  if (depth < 2 && roll === 1) {
    return {
      type: "callout",
      attrs: { kind: pick(random, KINDS) },
      content: randomChildren(random, depth),
    };
  }
  if (depth < 2 && roll === 2) {
    const summary = pick(random, SUMMARIES);
    return {
      type: "details",
      content: [
        summary
          ? { type: "detailsSummary", content: [{ type: "text", text: summary }] }
          : { type: "detailsSummary" },
        ...randomChildren(random, depth),
      ],
    };
  }
  if (depth < 2 && roll === 3) {
    const count = 1 + Math.floor(random() * 3);
    return {
      type: "columns",
      content: Array.from({ length: count }, () => ({
        type: "column",
        content: randomChildren(random, depth),
      })),
    };
  }
  if (roll === 4) return { type: "pageBreak" };
  if (roll === 5) return { type: "tableOfContents" };
  if (roll === 6) return { type: "linkCard", attrs: { href: pick(random, CARD_HREFS) } };
  return {
    type: "noteImage",
    attrs: {
      asset: pick(random, ASSETS),
      job: pick(random, JOBS),
      alt: pick(random, CAPTIONS),
      width: pick(random, WIDTHS),
    },
  };
}

function randomBlock(random: () => number, depth: number): unknown {
  if (random() < 0.22) return randomExtendedBlock(random, depth);
  const roll = random();
  if (depth < 2 && roll < 0.18) {
    const kind = random();
    const items = 1 + Math.floor(random() * 3);
    const content = Array.from({ length: items }, () => {
      const blocks: unknown[] = [{ type: "paragraph", content: randomInline(random, depth + 1) }];
      if (random() < 0.35) blocks.push(randomBlock(random, depth + 1));
      return blocks;
    });
    if (kind < 0.33) {
      return {
        type: "taskList",
        content: content.map((blocks) => ({
          type: "taskItem",
          attrs: { checked: random() < 0.5 },
          content: blocks,
        })),
      };
    }
    const listItems = content.map((blocks) => ({ type: "listItem", content: blocks }));
    return kind < 0.66
      ? { type: "orderedList", attrs: { start: 1 + Math.floor(random() * 3) }, content: listItems }
      : { type: "bulletList", content: listItems };
  }
  if (depth < 2 && roll < 0.26) {
    return {
      type: "blockquote",
      content: [{ type: "paragraph", content: randomInline(random, depth + 1) }],
    };
  }
  if (depth < 2 && roll < 0.3) {
    const columns = 1 + Math.floor(random() * 3);
    const rows = 1 + Math.floor(random() * 3);
    const aligns = [null, "left", "center", "right"];
    return {
      type: "table",
      content: Array.from({ length: rows }, (_row, rowIndex) => ({
        type: "tableRow",
        content: Array.from({ length: columns }, () => ({
          // A body row of header cells, and per-cell alignment, are states the
          // file normalizes: generate them so the normalizer is exercised.
          type: rowIndex === 0 || random() < 0.1 ? "tableHeader" : "tableCell",
          attrs: { align: aligns[Math.floor(random() * aligns.length)] },
          content: [
            random() < 0.15
              ? { type: "paragraph" }
              : { type: "paragraph", content: randomInline(random, depth + 1) },
          ],
        })),
      })),
    };
  }
  if (roll < 0.32) return { type: "horizontalRule" };
  if (roll < 0.4) {
    return {
      type: "codeBlock",
      attrs: { language: random() < 0.5 ? "ts" : null },
      content: [{ type: "text", text: "a\n  b\n```\nc" }],
    };
  }
  if (roll < 0.55) {
    return {
      type: "heading",
      attrs: { level: 1 + Math.floor(random() * 3) },
      content: randomInline(random, depth + 1),
    };
  }
  return { type: "paragraph", content: randomInline(random, depth + 1) };
}

describe("a long document with every block survives", () => {
  it("thirty pages of notes come back as they went", () => {
    // Every corpus document, end to end, until the note is the size of a
    // thirty-page report: images, callouts, columns, tables and the rest.
    const blocks: unknown[] = [];
    let round = 0;
    while (blocks.length < 2000) {
      for (const entry of DOC_CORPUS) {
        blocks.push({
          type: "heading",
          attrs: { level: 1 + (round % 3) },
          content: [text(`Part ${round} ${entry.name}`)],
        });
        blocks.push(...(entry.json.content as unknown[]));
      }
      round += 1;
    }
    const original = docFrom({ type: "doc", content: blocks });
    const markdown = docToMarkdown(original);
    // About two thousand characters a page.
    expect(markdown.length).toBeGreaterThan(60_000);
    const expected = docFrom(normalizeDoc(original.toJSON())).toJSON();
    expect(docFrom(markdownToDoc(markdown)).toJSON()).toEqual(expected);
    // And the file is a fixed point: written again, it does not move.
    expect(docToMarkdown(docFrom(markdownToDoc(markdown)))).toBe(markdown);
  });
});

describe("generated documents survive being written and read back", () => {
  for (let seed = 1; seed <= 1000; seed += 1) {
    it(`seed ${seed}`, () => {
      const random = makeRandom(seed * 2654435761);
      const blocks = 1 + Math.floor(random() * 4);
      const json = {
        type: "doc",
        content: Array.from({ length: blocks }, () => randomBlock(random, 0)),
      };
      const original = docFrom(json);
      const markdown = docToMarkdown(original);
      const expected = docFrom(normalizeDoc(original.toJSON())).toJSON();
      expect(docFrom(markdownToDoc(markdown)).toJSON()).toEqual(expected);
    });
  }
});
