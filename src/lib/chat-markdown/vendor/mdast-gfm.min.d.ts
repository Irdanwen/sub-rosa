import type { Root } from "../mdast";

/** CommonMark and GFM, read into an mdast tree (scripts/vendor-chat-markdown.mjs). */
export function parseMarkdown(markdown: string): Root;
