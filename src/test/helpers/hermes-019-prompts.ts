// What Hermes 0.19 (the runtime the release bundles, pin 3ef6bbd2) stores for
// a prompt it is given, written from its source rather than from the app's
// parsing, so a test can hold the app's `promptWords` against it:
//   - agent/context_references.py: `parse_context_references`,
//     `_remove_reference_tokens` and the "--- Attached Context ---" block of
//     `preprocess_context_references_async` (left unchanged when blocked);
//   - tui_gateway/server.py: `_enrich_with_attached_images` (text mode).

const QUOTED = "(?:`[^`\\n]+`|\"[^\"\\n]+\"|'[^'\\n]+')";
// Python's `\w` and `\b` are Unicode-aware; JavaScript's are not.
const WORD = "[\\p{L}\\p{N}_]";
const REFERENCE_PATTERN = new RegExp(
  `(?<!${WORD}|/)@(?:(?<simple>diff|staged)(?!${WORD})|(?<kind>file|folder|git|url):(?<value>${QUOTED}(?::\\d+(?:-\\d+)?)?|\\S+))`,
  "gu",
);

export function hermesReferences(message: string): { start: number; end: number }[] {
  return [...message.matchAll(REFERENCE_PATTERN)].map((match) => ({
    start: match.index ?? 0,
    end: (match.index ?? 0) + match[0].length,
  }));
}

/** `preprocess_context_references`: the tokens out, what they name after. */
export function hermesStoredWithReferences(
  message: string,
  outcome: "expanded" | "warned" | "blocked" = "expanded",
): string {
  const refs = hermesReferences(message);
  if (!refs.length || outcome === "blocked") return message;
  let text = "";
  let cursor = 0;
  for (const ref of refs) {
    text += message.slice(cursor, ref.start);
    cursor = ref.end;
  }
  text += message.slice(cursor);
  text = text
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([,.;:!?])/g, "$1")
    .trim();
  if (outcome === "warned") {
    text = `${text}\n\n--- Context Warnings ---\n- @url: could not fetch the page.`;
  } else {
    text = `${text}\n\n--- Attached Context ---\n\n📄 @file:notes.md (12 tokens)\n\`\`\`md\n# Notes\n\`\`\``;
  }
  return text.trim();
}

/** `_enrich_with_attached_images`, text mode. */
export function hermesStoredWithImages(
  text: string,
  images: { path: string; description?: string }[],
): string {
  const parts = images.map(({ path, description }) => {
    const hint = `[You can examine it with vision_analyze using image_url: ${path}]`;
    return description
      ? `[The user attached an image:\n${description}]\n${hint}`
      : `[The user attached an image but analysis failed.]\n${hint}`;
  });
  const prefix = parts.join("\n\n");
  if (prefix) return text ? `${prefix}\n\n${text}` : prefix;
  return text || "What do you see in this image?";
}

/** `build_native_content_parts` (agent/image_routing.py) then
 * `_flush_messages_to_session_db` (run_agent.py): the text part (a neutral
 * default when empty) with one hint per image, stored with "[screenshot]"
 * for each image. */
export function hermesStoredWithNativeImages(
  text: string,
  images: { path?: string; url?: string }[],
): string {
  if (!images.length) return text;
  const base = text.trim() || "What do you see in this image?";
  const hints = images.map((image) =>
    image.url ? `[Image attached: ${image.url}]` : `[Image attached at: ${image.path}]`,
  );
  return [`${base}\n\n${hints.join("\n")}`, ...images.map(() => "[screenshot]")].join("\n");
}
