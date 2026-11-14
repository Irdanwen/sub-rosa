/**
 * Going back in the conversation to a step of the run (lot C2.3): the
 * conversation goes back by whole exchanges (the runtime's `/undo` removes
 * user turns), so returning to a step keeps the exchange the step's call
 * belongs to and removes every later one.
 */

import { undoTurnsFor } from "../hermes-turn-rewrite";
import type { HermesSessionMessage } from "../tauri";

function callIds(message: HermesSessionMessage): string[] {
  const record = message as unknown as Record<string, unknown>;
  const ids: string[] = [];
  if (typeof record.tool_call_id === "string") ids.push(record.tool_call_id);
  let calls = record.tool_calls;
  if (typeof calls === "string") {
    try {
      calls = JSON.parse(calls);
    } catch {
      calls = [];
    }
  }
  if (Array.isArray(calls)) {
    for (const call of calls) {
      if (call && typeof call === "object" && typeof (call as { id?: unknown }).id === "string") {
        ids.push((call as { id: string }).id);
      }
    }
  }
  return ids;
}

/** How many user turns `/undo` removes for the conversation to end with
 * the exchange of the call `toolCallId`; `undefined` when the stored
 * conversation does not hold that call. */
export function turnsBackToCall(
  messages: readonly HermesSessionMessage[],
  toolCallId: string,
): number | undefined {
  let last = -1;
  messages.forEach((message, index) => {
    if (callIds(message).includes(toolCallId)) last = index;
  });
  if (last < 0) return undefined;
  return undoTurnsFor(messages, String(messages[last]?.id), "keep");
}
