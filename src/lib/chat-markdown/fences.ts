// What a fenced block in a reply becomes: a chat block card (ADR-0024), a
// document, or code. The parser recognises the fence; this decides.
//
// A model does not always write a chat block the way ADR-0024 says. Three
// slips are common enough to be read as meant (plan Finition, D2): the JSON
// on the fence's own line, a payload without `"v": 1`, and the typographic
// quotes a keyboard or a model substitutes for straight ones. Anything else
// still degrades to the code it is.
import { type ChatBlock, chatBlockKindOf, parseChatBlock } from "../chat-blocks";
import type { Code } from "./mdast";

/** A document the reply hands over: a letter, a text to copy. */
export type ChatDocument = { title: string; text: string };

export type FenceRender =
  | { type: "card"; block: ChatBlock }
  | { type: "document"; document: ChatDocument }
  | { type: "skeleton" }
  | { type: "code" };

export const DOCUMENT_KIND = "document";

/** Straight quotes for the curly ones a JSON payload cannot hold. */
const TYPOGRAPHIC_QUOTES = /[“”„‟″]/g;

/**
 * The JSON object a fence carries, read as leniently as is safe: as written
 * first, then with typographic double quotes made straight and trailing
 * commas dropped. Never a guess beyond that.
 */
export function lenientJsonObject(text: string): Record<string, unknown> | null {
  const attempts = [text, text.replace(TYPOGRAPHIC_QUOTES, '"').replace(/,(\s*[}\]])/g, "$1")];
  for (const attempt of attempts) {
    try {
      const value: unknown = JSON.parse(attempt);
      if (value && typeof value === "object" && !Array.isArray(value)) {
        return value as Record<string, unknown>;
      }
      return null;
    } catch {
      // Try the next, more forgiving reading.
    }
  }
  return null;
}

/** The text a fence's payload is in: its body, or its own line when the JSON
 * started there (and may run on into the body). */
function payloadText(meta: string | null | undefined, body: string): string {
  const onFenceLine = meta?.trim() ?? "";
  if (onFenceLine.startsWith("{")) return body.trim() ? `${onFenceLine}\n${body}` : onFenceLine;
  return body;
}

/**
 * `parseChatBlock` with the three tolerated slips: the payload may sit on the
 * fence line, `v` may be missing (a missing version is version 1; another
 * version is still refused), and its quotes may be typographic.
 */
export function parseChatBlockLeniently(
  lang: string,
  meta: string | null | undefined,
  body: string,
): ChatBlock | null {
  if (!chatBlockKindOf(lang)) return null;
  const payload = lenientJsonObject(payloadText(meta, body));
  if (!payload) return null;
  const versioned = payload.v === undefined ? { ...payload, v: 1 } : payload;
  return parseChatBlock(lang, JSON.stringify(versioned));
}

const DOCUMENT_TEXT_FIELDS = ["text", "body", "content", "markdown"] as const;

/**
 * A `subrosa:document` fence: the document's text is the fence body, as is
 * (no JSON to escape a letter into). Its title is the rest of the fence line,
 * plain or as `{"title": …}`. A JSON body with `title` and `text` is read too,
 * for a model that writes every block the ADR-0024 way.
 */
export function parseDocumentBlock(
  meta: string | null | undefined,
  body: string,
): ChatDocument | null {
  let title = "";
  let text = body;
  const line = meta?.trim() ?? "";
  if (line) {
    const object = line.startsWith("{") ? lenientJsonObject(line) : null;
    title = object
      ? typeof object.title === "string"
        ? object.title
        : ""
      : line.replace(/^["'“«]\s*|\s*["'”»]$/g, "");
  }
  if (body.trim().startsWith("{")) {
    const object = lenientJsonObject(body);
    const field = object
      ? DOCUMENT_TEXT_FIELDS.map((name) => object[name]).find((value) => typeof value === "string")
      : undefined;
    if (object && typeof field === "string") {
      text = field;
      if (!title && typeof object.title === "string") title = object.title;
    }
  }
  text = text.replace(/^\n+|\s+$/g, "");
  if (!text) return null;
  return { title: title.trim(), text };
}

/**
 * Whether the fence of `node` was closed in `source`. mdast does not say, and
 * a reply still streaming ends on an open fence: its card holds a skeleton
 * rather than flashing half-written JSON.
 */
export function fenceClosed(source: string, node: Code): boolean {
  const start = node.position?.start.offset;
  const end = node.position?.end.offset;
  if (start === undefined || end === undefined) return true;
  const lines = source.slice(start, end).split("\n");
  if (lines.length < 2) return false;
  const opener = /^\s*(`{3,}|~{3,})/.exec(lines[0])?.[1];
  const closer = /^\s*(`{3,}|~{3,})\s*$/.exec(lines[lines.length - 1])?.[1];
  return Boolean(opener && closer && closer[0] === opener[0] && closer.length >= opener.length);
}

/** The one decision for a fenced block, shared by every chat surface. */
export function resolveFence(node: Code, source: string, streaming: boolean): FenceRender | null {
  const lang = node.lang ?? "";
  const kind = chatBlockKindOf(lang);
  if (!kind) return null;
  const closed = fenceClosed(source, node);
  if (kind === DOCUMENT_KIND) {
    // A document is its text, so it shows as it streams in.
    const document = parseDocumentBlock(node.meta, node.value);
    if (document) return { type: "document", document };
    return !closed && streaming ? { type: "skeleton" } : { type: "code" };
  }
  const block = parseChatBlockLeniently(lang, node.meta, node.value);
  if (block) return { type: "card", block };
  if (!closed && streaming) return { type: "skeleton" };
  return { type: "code" };
}

/**
 * A plain code block's language label and its text. An info string that is
 * not a language (a model that opens a fence on the first words of a letter:
 * "```Madame,") is words of the reply, so it goes back at the head of the
 * text rather than vanish into a label. A language is one token of letters,
 * digits and `+#.:-`; what follows it counts as words unless it reads as
 * attributes (`title="a.js"`, `{1,3}`).
 */
export function codeOf(node: Code): { language: string; text: string } {
  const lang = node.lang?.trim() ?? "";
  const meta = node.meta?.trim() ?? "";
  const isLanguage = /^[\w+#.:-]{1,32}$/.test(lang);
  const metaIsWords = meta !== "" && !/[={}]/.test(meta);
  if (lang === "" || (isLanguage && !metaIsWords)) return { language: lang, text: node.value };
  const head = meta ? `${lang} ${meta}` : lang;
  return { language: "", text: node.value ? `${head}\n${node.value}` : head };
}
