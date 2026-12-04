// The export reads a note's markdown in Rust (`src-tauri/src/note_document/
// read.rs`), and must read it the way the editor does, or a PDF would show a
// list the note does not have. This suite writes, for a corpus of notes, the
// tree `markdownToDoc` returns, into a fixture the Rust suite reads back and
// must reproduce exactly. It fails when the fixture is stale: regenerate it
// with `SUBROSA_WRITE_NOTE_FIXTURE=1 pnpm vitest run
// src/test/note-document-conformance.test.ts`, then run the Rust side
// (`cargo test note_document::read`).

// @ts-expect-error node:fs is available in the Vitest runtime.
import { readFileSync, writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { markdownToDoc } from "../lib/note-markdown";

const FIXTURE = "src-tauri/tests/fixtures/note-markdown-v1.json";

/** Markdown a person, a model or the editor writes, edge cases first. */
const HAND = [
  "",
  "   ",
  "# Title\n\nA paragraph with **bold**, *italic* and `code`.",
  "* star bullet\n+ plus bullet",
  "1) paren ordered\n2) second",
  "7. starts at seven\n8. eight",
  "- a\n\n- b",
  "> quote\n> continued\n\nafter",
  "Text with a [link](https://example.com/a_(b)) inside, and [mail](mailto:a@b.c).",
  "| a | b |\n| - | - |\n| 1 | 2 |",
  "| left | centre | right |\n|:--|:-:|--:|\n| 1 | 2 | 3 |",
  "<div>raw html</div>",
  "Line one\nLine two\nLine three",
  "***both*** and ___both___",
  "~~struck~~ and ~single~ and ==mark== and ==== and a = b",
  "  - indented start\n    - deeper",
  "#### too deep\n\n###### far too deep\n\n#nospace",
  "```\nplain fence\n```",
  "~~~rust\nfn main() {}\n~~~",
  "```\nunclosed fence\nruns on",
  "---\n\n***\n\n___",
  "Trailing spaces   \nnext line",
  "1. one\n   continued in the item\n2. two",
  "- item\n\n  second paragraph of the item\n\n- next item",
  "- a\n  - b\n    - c\n  - d\n- e",
  "1. a\n   1. nested ordered\n   2. again\n2. b",
  "A line ending in a backslash \\\nand the next",
  "**unclosed bold and *unclosed italic",
  "[not a link](  )",
  "Footnote-ish [^1] and an ![image](x.png)",
  "- [ ] todo\n- [X] done\n- plain bullet",
  "- plain first\n- [ ] then a box",
  "1. [ ] a checkbox on an ordered item",
  "| no | delimiter |\n| row | here |",
  "| a | b |\n| --- |",
  "| a |\n| --- |\n| 1 | 2 | 3 |",
  "| `a|b` | c \\| d |\n| - | - |",
  "Paragraph text\n| x |\n| - |\n| 1 |",
  "![a](note-asset:abc.png){width=5%}\n![b](note-asset:abc.png){width=250%}",
  "![cap \\[x\\]](note-asset:3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.png){width=60%}",
  "![cap](note-asset:abc.png) and text after",
  "![a lighthouse at dusk](note-job:4c1d2e3f-5a6b-4c7d-8e9f-0a1b2c3d4e5f){width=60%}",
  "![bad](note-job:../x)",
  "> [!note]\n> lower-case kind",
  "> [!NOTE]",
  "> [!WARNING]\n> - a list\n> - in a callout\n>\n> | t | u |\n> | - | - |\n> | 1 | 2 |",
  "> [!UNKNOWN]\n> not a kind",
  "<details>\n<summary>unclosed</summary>\nbody runs to the end",
  "<details>\n<summary>A &amp; B &lt;c&gt;</summary>\n\nx\n\n</details>",
  "<DETAILS>\n<SUMMARY>upper</SUMMARY>\n\nx\n\n</DETAILS>",
  "<details>\nno summary\n</details>",
  ":::columns\n:::column\nunclosed column",
  ":::columns\n:::column\na\n:::\nstray\n:::",
  ":::columns\n:::column\nleft\n:::\n:::column\n:::columns\n:::column\ninner\n:::\n:::\n:::\n:::",
  ":::columns\nno column",
  "text\n:::\nmore",
  "a\n<!--  PAGEBREAK  -->\nb",
  "[[TOC]]",
  "<https://example.com>  \n<ftp://example.com>",
  "Paragraph\n<details>\n<summary>s</summary>\nb\n</details>",
  "\\- not a list\n\\# not a heading\n\\> not a quote\n\\| not a table",
  "\\[[toc]] and \\[!NOTE] and \\:::columns",
  "snake_case_word and _real italic_ and a_b_",
  "`` code with ` inside `` and ` padded `",
  "[**bold link**](https://x.y) and [`code link`](https://x.y)",
  "Unicode: café, naïve, Œuvre, “quotes”, €5, 日本語, 🙂",
  "\r\nWindows\r\nline endings\r\n",
  "    indented four\n    still",
  "- [x] done\n  - [ ] nested task",
  "> > nested quote\n> outer",
];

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
  "gamma*",
  "_delta",
  "eps`",
  "zeta]",
  "[eta",
  "theta~iota",
  "kappa\\lambda",
  "snake_case",
  "mu ** nu",
  "xi | pi",
  "rho==",
  "sigma:",
  "tau<",
  "café",
];

function pick<T>(random: () => number, values: readonly T[]): T {
  return values[Math.floor(random() * values.length)];
}

function inline(random: () => number): string {
  const parts: string[] = [];
  const count = 1 + Math.floor(random() * 5);
  for (let index = 0; index < count; index += 1) {
    const word = pick(random, WORDS);
    const wrap = Math.floor(random() * 12);
    if (wrap === 0) parts.push(`**${word}**`);
    else if (wrap === 1) parts.push(`*${word}*`);
    else if (wrap === 2) parts.push(`_${word}_`);
    else if (wrap === 3) parts.push(`~~${word}~~`);
    else if (wrap === 4) parts.push(`==${word}==`);
    else if (wrap === 5) parts.push(`\`${word}\``);
    else if (wrap === 6) parts.push(`[${word}](https://example.com/${word.length})`);
    else if (wrap === 7)
      parts.push(`\\${pick(random, ["*", "_", "[", "|", "#", "-", "<"])}${word}`);
    else parts.push(word);
  }
  return parts.join(" ");
}

function block(random: () => number, depth: number): string {
  const choice = Math.floor(random() * (depth > 1 ? 9 : 17));
  const lines = (prefix: string, text: string) =>
    text
      .split("\n")
      .map((line) => (line ? `${prefix}${line}` : prefix.trimEnd()))
      .join("\n");
  switch (choice) {
    case 0:
      return `${"#".repeat(1 + Math.floor(random() * 6))} ${inline(random)}`;
    case 1:
      return `${inline(random)}\n${inline(random)}`;
    case 2:
    case 3: {
      const ordered = choice === 3;
      const task = !ordered && random() < 0.3;
      const items: string[] = [];
      const count = 1 + Math.floor(random() * 3);
      for (let index = 0; index < count; index += 1) {
        const marker = ordered
          ? `${index + 1}. `
          : task
            ? `- [${random() < 0.5 ? " " : "x"}] `
            : "- ";
        let item = `${marker}${inline(random)}`;
        if (random() < 0.3)
          item += `\n${lines(" ".repeat(marker.length), block(random, depth + 1))}`;
        items.push(item);
      }
      return items.join(random() < 0.3 ? "\n\n" : "\n");
    }
    case 4:
      return `\`\`\`\n${inline(random)}\n  ${inline(random)}\n\`\`\``;
    case 5: {
      const columns = 1 + Math.floor(random() * 3);
      const row = () => `| ${Array.from({ length: columns }, () => inline(random)).join(" | ")} |`;
      const delimiter = `| ${Array.from({ length: columns }, () => pick(random, ["---", ":--", "--:", ":-:"])).join(" | ")} |`;
      return [row(), delimiter, row(), row()].join("\n");
    }
    case 6:
      return "---";
    case 7:
      return `![${pick(random, WORDS)}](note-${pick(random, ["asset", "asset", "job"])}:${pick(random, ["a1.png", "b-2.jpg", "c_3.webp"])})${random() < 0.5 ? `{width=${Math.floor(random() * 120)}%}` : ""}`;
    case 8:
      return pick(random, [
        "<!-- pagebreak -->",
        "[[toc]]",
        "<https://example.com/x?y=1>",
        ":::",
        "| stray",
      ]);
    case 9:
    case 10: {
      const kind =
        choice === 9
          ? `[!${pick(random, ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"])}]\n`
          : "";
      return lines("> ", `${kind}${block(random, depth + 1)}`);
    }
    case 11:
    case 12:
      return `<details>\n<summary>${pick(random, WORDS)}</summary>\n\n${block(random, depth + 1)}\n\n</details>`;
    case 13:
    case 14: {
      const count = 1 + Math.floor(random() * 3);
      const columns = Array.from(
        { length: count },
        () => `:::column\n${block(random, depth + 1)}\n:::`,
      );
      return `:::columns\n${columns.join("\n")}\n:::`;
    }
    default:
      return inline(random);
  }
}

function generated(seed: number): string {
  const random = makeRandom(seed * 2654435761);
  const count = 1 + Math.floor(random() * 5);
  return Array.from({ length: count }, () => block(random, 0)).join(random() < 0.2 ? "\n" : "\n\n");
}

const SEEDS = 300;

function corpus() {
  const sources = [...HAND];
  for (let seed = 1; seed <= SEEDS; seed += 1) sources.push(generated(seed));
  return sources.map((markdown) => ({ markdown, doc: markdownToDoc(markdown) }));
}

function serialize(cases: ReturnType<typeof corpus>) {
  return `{"version":1,"cases":[\n${cases.map((entry) => JSON.stringify(entry)).join(",\n")}\n]}\n`;
}

describe("the export reads a note as the editor does", () => {
  it("matches the committed fixture the Rust reader is held to", () => {
    const cases = corpus();
    // @ts-expect-error process is available in the Vitest runtime.
    if (process.env.SUBROSA_WRITE_NOTE_FIXTURE) {
      writeFileSync(FIXTURE, serialize(cases));
      return;
    }
    const committed = readFileSync(FIXTURE, "utf8") as string;
    expect(committed).toBe(serialize(cases));
  });

  it("covers every block the note can hold", () => {
    const seen = new Set<string>();
    const walk = (node: { type?: string; content?: unknown[] }) => {
      if (node.type) seen.add(node.type);
      for (const child of node.content ?? []) walk(child as typeof node);
    };
    for (const entry of corpus()) walk(entry.doc);
    for (const type of [
      "heading",
      "paragraph",
      "bulletList",
      "orderedList",
      "taskList",
      "blockquote",
      "codeBlock",
      "horizontalRule",
      "table",
      "noteImage",
      "callout",
      "details",
      "columns",
      "pageBreak",
      "tableOfContents",
      "linkCard",
      "hardBreak",
    ]) {
      expect(seen.has(type), type).toBe(true);
    }
  });
});
