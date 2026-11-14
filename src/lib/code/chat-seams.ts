/**
 * The chat a Code mode surface belongs to (lots C2.2 and C2.3).
 *
 * "Ask for a fix" sends a message in the chat, and the timeline rail's
 * "rewind the conversation" backs the chat up: both need the workspace's
 * own seams (its live session, its send, its composer, its copy of the
 * transcript). The workspace hands them over when it builds them, through
 * `turnRewrites.seams` (`hermes-turn-rewrite-actions.ts`), so it does not
 * grow by a line. One workspace is mounted at a time; the latest seams win.
 */

import type { TurnRewriteDeps } from "../hermes-turn-rewrite-actions";

let chatSeams: TurnRewriteDeps | null = null;

export function rememberChatSeams(seams: TurnRewriteDeps): void {
  chatSeams = seams;
}

export function currentChatSeams(): TurnRewriteDeps | null {
  return chatSeams;
}
