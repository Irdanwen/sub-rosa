import type { AgentChatPart, LiveHermesEvent } from "./agent-chat-runtime";
import type { HermesSessionMessage } from "./tauri";

// The live frames and the stored transcript of a turn overlap: Hermes persists
// each step of its loop (the commentary row with its tool calls, the tool
// results) while the frames that showed it are still in the buffer, and the
// buffer is dropped only once the stored copy covers it (`settleLiveFrames` in
// post-turn-refresh.ts). Until then the stored rows the frames already show are
// left out of the render, so nothing is drawn twice and nothing streamed is
// erased. Both sides are lined up in order (a model numbers its tool calls per
// call, so one id can come back in a later step), from the latest prompt or
// one or two prompts earlier: a prompt sent during a running turn, and a
// continuation Hermes stores mid-turn, both come after frames still live.

/** One thing the live frames show: a text (compared with its whitespace removed,
 * since the gateway may trim chunk boundaries) or a tool row keyed by its
 * call's own id. */
export type LivePiece = { text?: string; verbatim?: string; toolId?: string };
type StoredPiece = { row: number; text?: string; verbatim?: string; toolId?: string };
type Alignment = { start: number; pairs: Map<number, StoredPiece> };

/** The chat runtime's own reading of each side, so the overlap sees exactly
 * what the render shows. */
export type LiveTurnOverlapDeps = {
  liveParts: (events: LiveHermesEvent[]) => AgentChatPart[];
  storedText: (message: HermesSessionMessage) => string;
  /** A row's tool calls as the runtime parses them (a shape it reads back). */
  toolCalls: (message: HermesSessionMessage) => { id: string }[];
  completedTurn: (messages: HermesSessionMessage[]) => boolean;
};

function squashed(text: string) {
  return text.replace(/\s+/g, "");
}

function collapsed(text: string) {
  return text.replace(/\s+/g, " ").trim();
}

export function createLiveTurnOverlap(deps: LiveTurnOverlapDeps) {
  const piecesByEvents = new WeakMap<LiveHermesEvent[], LivePiece[]>();

  function liveReplyPieces(events: LiveHermesEvent[]): LivePiece[] {
    const cached = piecesByEvents.get(events);
    if (cached) return cached;
    const pieces: LivePiece[] = [];
    if (events.length) {
      // Only a row keyed by the call's own id can be stored: `tool.generating`
      // names its tool before the call has an id, and subagent and error rows
      // are never stored at all.
      const callIds = new Set(
        events.flatMap((event) => {
          const payload = event.payload as Record<string, unknown> | undefined;
          const id =
            event.type.startsWith("tool.") &&
            (payload?.tool_id ?? payload?.id ?? payload?.call_id ?? payload?.tool_call_id);
          return typeof id === "string" && id ? [id] : [];
        }),
      );
      for (const part of deps.liveParts(events)) {
        if (part.type === "text" && part.text.trim()) {
          pieces.push({ text: squashed(part.text), verbatim: part.text });
        } else if (part.type === "tool" && callIds.has(part.id)) {
          pieces.push({ toolId: part.id });
        }
      }
    }
    piecesByEvents.set(events, pieces);
    return pieces;
  }

  function storedPieces(messages: HermesSessionMessage[], start: number): StoredPiece[] {
    const pieces: StoredPiece[] = [];
    for (let row = start; row < messages.length; row += 1) {
      const message = messages[row];
      if (message?.role !== "assistant") continue;
      const content = deps.storedText(message);
      if (content) pieces.push({ row, text: squashed(content), verbatim: content });
      for (const call of deps.toolCalls(message)) pieces.push({ row, toolId: call.id });
    }
    return pieces;
  }

  function alignFrom(
    messages: HermesSessionMessage[],
    live: LivePiece[],
    start: number,
  ): Alignment {
    const stored = storedPieces(messages, start);
    const pairs = new Map<number, StoredPiece>();
    let cursor = 0;
    live.forEach((piece, index) => {
      for (let at = cursor; at < stored.length; at += 1) {
        const candidate = stored[at] as StoredPiece;
        const same = piece.toolId
          ? candidate.toolId === piece.toolId
          : Boolean(piece.text && candidate.text?.startsWith(piece.text));
        if (!same) continue;
        pairs.set(index, candidate);
        cursor = at + 1;
        return;
      }
    });
    return { start, pairs };
  }

  /** Lines the live pieces up with the stored rows of the latest turn, or of
   * the turn one or two prompts back when that accounts for more of them. */
  function alignLiveWithStored(messages: HermesSessionMessage[], live: LivePiece[]): Alignment {
    const starts: number[] = [];
    for (let index = messages.length - 1; index >= 0 && starts.length < 3; index -= 1) {
      if (messages[index]?.role === "user") starts.push(index + 1);
    }
    if (!starts.length) starts.push(0);
    let best = alignFrom(messages, live, starts[0] as number);
    for (const start of starts.slice(1)) {
      const candidate = alignFrom(messages, live, start);
      if (candidate.pairs.size > best.pairs.size) best = candidate;
    }
    return best;
  }

  /** The stored transcript minus what the live frames already show: a stored
   * text only where the live copy shows all of it, a tool call (and its
   * result) wherever the live frames show that call. */
  function withoutWhatLiveFramesShow(
    messages: HermesSessionMessage[],
    events: LiveHermesEvent[],
  ): HermesSessionMessage[] {
    const live = liveReplyPieces(events);
    if (!live.length) return messages;
    const { start, pairs } = alignLiveWithStored(messages, live);
    if (!pairs.size) return messages;
    const hiddenTexts = new Set<number>();
    const hiddenCalls = new Map<number, Set<string>>();
    pairs.forEach((stored, index) => {
      if (stored.toolId) {
        const calls = hiddenCalls.get(stored.row) ?? new Set<string>();
        calls.add(stored.toolId);
        hiddenCalls.set(stored.row, calls);
      } else if (stored.text === live[index]?.text) {
        hiddenTexts.add(stored.row);
      }
    });
    const hiddenResults = new Set([...hiddenCalls.values()].flatMap((calls) => [...calls]));
    const liveReasoning = events.some((event) => /^(thinking|reasoning)\.delta$/.test(event.type));
    const kept = messages.slice(0, start);
    messages.slice(start).forEach((message, offset) => {
      const row = start + offset;
      if (message.role === "tool") {
        if (!hiddenResults.has(message.tool_call_id ?? message.id)) kept.push(message);
        return;
      }
      const calls = hiddenCalls.get(row);
      if (message.role !== "assistant" || (!calls && !hiddenTexts.has(row))) {
        kept.push(message);
        return;
      }
      const remaining = deps.toolCalls(message).filter((call) => !calls?.has(call.id));
      const textHidden = hiddenTexts.has(row) || !deps.storedText(message);
      if (textHidden && !remaining.length) return;
      kept.push({
        ...message,
        ...(textHidden ? { content: "", text: null, context: null, name: null } : {}),
        tool_calls: remaining,
        ...(liveReasoning
          ? { reasoning: null, reasoning_content: null, reasoning_details: undefined }
          : {}),
      });
    });
    return kept;
  }

  /**
   * True when the stored transcript holds everything these live frames show,
   * in order: each live text in a stored assistant row that contains it word
   * for word (whitespace runs aside) or extends it, each live tool among the
   * stored tool calls; and when the frames show a text, the stored turn has
   * ended on it (`hermesMessagesShowCompletedTurn`). Only then may the stored
   * copy replace the live one. A stored copy that lost the stream's spaces
   * (the gateway joins trimmed chunks) does not count, so the live one stays at
   * the end of the chat, word for word. `atSend` relaxes both conditions: once
   * the person sends again, the finished reply is no longer the last thing
   * shown, and kept live it would render below the next prompt once stored.
   */
  function storedTurnCoversLive(
    messages: HermesSessionMessage[],
    events: LiveHermesEvent[],
    options: { atSend?: boolean } = {},
  ): boolean {
    const live = liveReplyPieces(events);
    if (!live.length) return true;
    const { pairs } = alignLiveWithStored(messages, live);
    let lastRow = -1;
    for (const [index, piece] of live.entries()) {
      const stored = pairs.get(index);
      if (!stored) return false;
      if (piece.verbatim !== undefined) {
        const holds =
          options.atSend === true ||
          collapsed(stored.verbatim ?? "").startsWith(collapsed(piece.verbatim));
        if (!holds) return false;
        lastRow = Math.max(lastRow, stored.row);
      }
    }
    return (
      lastRow < 0 || options.atSend === true || deps.completedTurn(messages.slice(0, lastRow + 1))
    );
  }

  return { liveReplyPieces, storedTurnCoversLive, withoutWhatLiveFramesShow };
}
