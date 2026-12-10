// The chat's markdown parser, loaded once and on demand (ADR-0179).
//
// micromark, mdast-util-from-markdown and GFM weigh about 23 KB gzip, so
// they ride in their own chunk: the first chat surface asks for them, the
// reply shows as plain paragraphs for the moment it takes, then
// renders. The same pattern as `code-highlight`.
import type { Root } from "./mdast";

type Parse = (markdown: string) => Root;

let parse: Parse | null = null;
let loading: Promise<Parse> | null = null;
const listeners = new Set<() => void>();

/** The parser if it has loaded, or null. */
export function chatMarkdownParser(): Parse | null {
  return parse;
}

/** Loads the parser (once) and resolves with it. */
export function loadChatMarkdownParser(): Promise<Parse> {
  if (parse) return Promise.resolve(parse);
  if (!loading) {
    loading = import("./parse")
      .then((module) => {
        parse = module.parseMarkdown;
        for (const listener of listeners) listener();
        listeners.clear();
        return module.parseMarkdown;
      })
      .catch((error: unknown) => {
        // A failed chunk load may succeed on the next surface that asks.
        loading = null;
        throw error;
      });
  }
  return loading;
}

/** Calls `listener` once the parser has loaded; returns an unsubscribe. */
export function onChatMarkdownParserLoaded(listener: () => void): () => void {
  if (parse) {
    listener();
    return () => undefined;
  }
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
