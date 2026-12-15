import type { AgentChatPart, AgentChatTextPart } from "./agent-chat-runtime";

// How a live turn's text parts grow and end: a streamed delta, a sealed
// commentary, a final text (agent-chat-runtime.ts builds the turns; these
// keep what was streamed word for word).

/** A streamed text runs on in the text it continues, even past a subagent's
 * row: a subagent reports whenever it likes (a background one, after its
 * turn), and its row must not cut the reply in two. */
export function appendStreamedText(parts: AgentChatPart[], delta: string) {
  let at = parts.length - 1;
  while (at >= 0 && isSubagentPart(parts[at] as AgentChatPart)) at -= 1;
  const text = parts[at];
  if (at < parts.length - 1 && text?.type === "text" && text.status === "running" && delta) {
    text.text += delta;
    return;
  }
  appendAssistantTextPart(parts, delta, "running");
}

export function isSubagentPart(part: AgentChatPart) {
  return part.type === "tool" && part.id.startsWith("subagent:");
}

export function appendAssistantTextPart(
  parts: AgentChatPart[],
  delta: string,
  status: "running" | "complete",
) {
  if (!delta) return;
  const last = parts.at(-1);
  if (last?.type === "text") {
    last.text += delta;
    last.status = status;
    return;
  }
  parts.push({ type: "text", text: delta, status });
}

export function completeAssistantTextPart(parts: AgentChatPart[], text: string) {
  if (!text.trim()) return;
  const textParts = parts.filter((part): part is AgentChatTextPart => part.type === "text");
  if (textParts.length === 0) {
    parts.push({ type: "text", text, status: "complete" });
    return;
  }
  const last = textParts[textParts.length - 1] as AgentChatTextPart;
  const earlier = textParts.slice(0, -1);
  const earlierText = earlier.map((part) => part.text).join("");
  const streamed = earlierText + last.text;
  // The gateway builds the authoritative complete text by concatenating its
  // internal chunks, which can trim each chunk (dropping a boundary space the
  // live stream delivered correctly — "explore it." -> "exploreit.") or lag
  // behind the stream. The streamed deltas are appended verbatim, so when
  // `text` equals the stream with whitespace *removed* — the signature of
  // joining trimmed chunks — or is just a shorter prefix of it, keep the
  // verbatim stream instead of overwriting it with the lossy/truncated
  // payload. Whitespace that was *changed* (a streamed newline arriving as a
  // space, say) is a genuine correction and falls through to reconciliation.
  if (whitespaceLossyCopyOf(streamed, text) || streamed.startsWith(text)) {
    for (const part of textParts) part.status = "complete";
    return;
  }
  if (!earlier.length) {
    last.text = text;
  } else if (text.startsWith(earlierText)) {
    last.text = text.slice(earlierText.length);
  } else {
    // The streamed parts cannot be reconciled with the complete text; replace
    // the text parts wholesale, keeping tool parts in position.
    for (const part of earlier) {
      const index = parts.indexOf(part);
      if (index >= 0) parts.splice(index, 1);
    }
    last.text = text;
  }
  last.status = "complete";
  for (const part of earlier) {
    part.status = "complete";
  }
}

// True when `complete` can be derived from `streamed` purely by deleting
// whitespace characters. Deliberately rejects whitespace substitutions:
// deletions are the only damage joining trimmed chunks can do, so anything
// else is a real edit the caller should honor.
function whitespaceLossyCopyOf(streamed: string, complete: string) {
  let from = 0;
  for (let to = 0; to < complete.length; to += 1) {
    while (from < streamed.length && streamed[from] !== complete[to]) {
      if (!/\s/.test(streamed[from] as string)) return false;
      from += 1;
    }
    if (from >= streamed.length) return false;
    from += 1;
  }
  return !streamed.slice(from).trim();
}

/**
 * A sealed or final text of a turn that went on across a dropped socket is
 * the text of its current step: the texts since its last tool row that it
 * holds, back from the latest one (a text it does not hold is an earlier
 * step's, whose tool frames went with the socket). Split where the socket
 * dropped or where a paragraph break opened a new text, it is made whole.
 */
export function completeStepText(parts: AgentChatPart[], sealed: string): AgentChatPart[] {
  let toolAt = parts.length - 1;
  while (toolAt >= 0) {
    const part = parts[toolAt] as AgentChatPart;
    if (part.type === "tool" && !isSubagentPart(part)) break;
    toolAt -= 1;
  }
  const whole = sealed.replace(/\s+/g, "");
  let at = toolAt;
  let earliest: number | undefined;
  for (let index = parts.length - 1; index > toolAt; index -= 1) {
    const part = parts[index] as AgentChatPart;
    if (part.type !== "text") continue;
    const text = part.text.replace(/\s+/g, "");
    if (text && !whole.includes(text)) break;
    earliest = index;
  }
  if (earliest !== undefined) at = earliest - 1;
  let since = parts.slice(at + 1);
  const texts = since.filter((part) => part.type === "text");
  if (texts.length > 1) {
    const first = since.indexOf(texts[0] as AgentChatPart);
    since = since.filter((part) => part.type !== "text");
    since.splice(first, 0, { type: "text", text: sealed, status: "complete" });
  } else {
    completeAssistantTextPart(since, sealed);
  }
  return [...parts.slice(0, at + 1), ...since];
}
