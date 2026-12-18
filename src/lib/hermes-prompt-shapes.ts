// What Hermes 0.19 (the runtime the release bundles, pin 3ef6bbd2) does to a
// prompt it stores, as its source writes it. `promptWords`
// (agent-chat-runtime.ts) and the bubble undo it; nothing else here knows a
// turn or a session.

// Hermes 0.19's context references (`REFERENCE_PATTERN`,
// agent/context_references.py). When a prompt has any, Hermes takes the
// tokens out of the whole text, folds every run of blanks to one space, and
// puts what they name in an "Attached Context" block.
const HERMES_CONTEXT_REFERENCE =
  /(?<![\p{L}\p{N}_/])@(?:(?:diff|staged)(?![\p{L}\p{N}_])|(?:file|folder|git|url):(?:(?:`[^`\n]+`|"[^"\n]+"|'[^'\n]+')(?::\d+(?:-\d+)?)?|\S+))/gu;
// What Hermes 0.19 puts before a prompt it reads an image for in text mode
// (`_enrich_with_attached_images`, tui_gateway/server.py).
export const HERMES_ATTACHED_IMAGES =
  /^\s*(?:\[The user attached an image(?::[\s\S]*?| but analysis failed\.)\]\n\[You can examine it with vision_analyze using image_url: [^\n]*\]\s*)+/;
// What Hermes 0.19 stores after a prompt it sends with images in native mode
// (the mode this app sets for a model that sees): `build_native_content_parts`
// (agent/image_routing.py) adds one "[Image attached at: <path>]" (or
// "[Image attached: <url>]") line per image after a blank line, and
// `_flush_messages_to_session_db` (run_agent.py) stores the parts as their
// texts joined by a line break, "[screenshot]" for each image part.
const HERMES_NATIVE_IMAGE_HINTS =
  /\n\n((?:\[Image attached(?: at)?: [^\n]*\]\n)+)((?:\[screenshot\](?:\n|$))+)\s*$/;

/** A stored prompt without the image hints Hermes 0.19 adds in native mode.
 * Only a message that carries its images loses them: one "[screenshot]" per
 * hint, as Hermes stores it. Lines a person writes stay. */
export function withoutNativeImageHints(content: string): string {
  const match = HERMES_NATIVE_IMAGE_HINTS.exec(content);
  if (!match) return content;
  const hints = (match[1] ?? "").trim().split("\n").length;
  const images = (match[2] ?? "").trim().split("\n").length;
  return hints === images ? content.slice(0, match.index) : content;
}

/** `_remove_reference_tokens`, done to a text as Hermes does it, and again
 * until nothing is left to take out: a token Hermes took out can bring two
 * pieces together into one it did not see, and both sides must end alike. */
export function withoutContextReferences(content: string): string {
  let current = content;
  for (let pass = 0; pass < 8; pass += 1) {
    const text = current.replace(HERMES_CONTEXT_REFERENCE, "");
    if (text === current) return current;
    current = text
      .replace(/\s{2,}/g, " ")
      .replace(/\s+([,.;:!?])/g, "$1")
      .trim();
  }
  return current;
}
