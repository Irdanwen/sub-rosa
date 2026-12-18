import { promptWords, textFromHermesContent } from "./agent-chat-runtime";
import type { HermesSessionMessage } from "./tauri";

// Hermes may persist timestamps with second precision while pending entries
// carry millisecond ISO strings, so allow a little backward skew when deciding
// whether a persisted message is the stored copy of a pending one.
const PENDING_MATCH_SKEW_MS = 1500;

export function hermesMessageTimestampMs(message: HermesSessionMessage) {
  const raw = message.timestamp ?? message.created_at;
  if (raw === undefined || raw === null) return undefined;
  if (typeof raw === "number") {
    // Hermes sometimes reports epoch seconds rather than milliseconds.
    return raw > 1e12 ? raw : raw * 1000;
  }
  const parsed = Date.parse(String(raw));
  return Number.isNaN(parsed) ? undefined : parsed;
}

export function hermesMessageText(message: HermesSessionMessage) {
  return textFromHermesContent(message.content) ?? textFromHermesContent(message.text) ?? "";
}

/**
 * The prompts this app sent, and the copies Hermes stores of them. A bubble
 * shows what the person sent ("/review src"); what the app submits may be
 * more (a trusted folder's command expands to its template, ADR-0180), and
 * Hermes stores that. A sent bubble gives way to the stored copy of either,
 * compared through `promptWords`, and a copy of an expanded command shows,
 * like the bubble, what the person typed (kept for this run of the app).
 */
export function createSentPrompts() {
  // A sent bubble's id, and what was submitted for it, when its words differ.
  const submitted = new Map<string, string>();
  // A stored prompt's id, and the bubble it showed.
  const shown = new Map<string, string>();
  return {
    remember(pendingId: string, display: string, sent: string) {
      if (promptWords(display) !== promptWords(sent)) submitted.set(pendingId, sent);
    },
    /** The sent bubbles no stored copy holds yet, and the stored rows as
     * they show. */
    adopt(pending: HermesSessionMessage[], persisted: HermesSessionMessage[]) {
      const retained = pending.filter((bubble) => {
        const bubbleAt = hermesMessageTimestampMs(bubble);
        const words = promptWords(hermesMessageText(bubble));
        const sent = submitted.get(bubble.id);
        const sentWords = sent === undefined ? undefined : promptWords(sent);
        const copy = persisted.find((message) => {
          if (message.role !== bubble.role) return false;
          // The stored copy of what was sent, as Hermes 0.19 rewrites it:
          // the words guard's one comparison of a prompt.
          const stored = promptWords(hermesMessageText(message));
          if (stored !== words && stored !== sentWords) return false;
          if (bubbleAt === undefined) return true;
          // Only a message persisted at/after the pending send can be its stored
          // copy — an older identical message (e.g. a re-sent "continue") must
          // not swallow the new pending entry and fake a completed turn.
          const storedAt = hermesMessageTimestampMs(message);
          return storedAt === undefined || storedAt >= bubbleAt - PENDING_MATCH_SKEW_MS;
        });
        if (!copy) return true;
        if (sentWords !== undefined && promptWords(hermesMessageText(copy)) === sentWords) {
          shown.set(copy.id, hermesMessageText(bubble));
        }
        return false;
      });
      const messages = persisted.map((message) => {
        const text = shown.get(message.id);
        return text === undefined ? message : { ...message, content: text };
      });
      return { retained, messages };
    },
  };
}
