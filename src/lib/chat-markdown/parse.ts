// The chat's markdown reader (ADR-0179): CommonMark with GFM (tables, task
// lists, strikethrough, autolink literals, footnotes), as a syntax tree.
// Imported only through `parser.ts`, so it rides in its own chunk.
import { fromMarkdown } from "mdast-util-from-markdown";
import { gfmFromMarkdown } from "mdast-util-gfm";
import { gfm } from "micromark-extension-gfm";
import type { Root } from "./mdast";

export function parseMarkdown(markdown: string): Root {
  const tree = fromMarkdown(markdown, {
    extensions: [gfm()],
    mdastExtensions: [gfmFromMarkdown()],
  });
  // The packages type the tree with `@types/mdast`; `mdast.ts` restates the
  // part this renderer reads, so the renderer does not depend on those types.
  return tree as unknown as Root;
}
