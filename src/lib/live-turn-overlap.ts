import type { AgentChatPart, LiveHermesEvent } from "./agent-chat-runtime";
import type { HermesSessionMessage } from "./tauri";

// The live frames and the stored transcript of a turn overlap: Hermes persists
// each step of its loop (the commentary row with its tool calls, the tool
// results) while the frames that showed it are still in the buffer, and the
// buffer is dropped only once the stored copy covers it (`settleLiveFrames` in
// post-turn-refresh.ts). Until then the stored rows the frames already show are
// left out of the render, so nothing is drawn twice and nothing streamed is
// erased.
//
// Each live turn is matched only with the rows Hermes wrote while that turn
// ran. Hermes runs on this machine and stamps a row when it writes it, after
// the frames that showed it, and a turn's last row is written before its
// terminal frame is sent; so a live turn's rows are those stamped from its
// first frame on, and before the next live turn's first frame. Matching by
// content alone lined a running turn up with an earlier turn that looked the
// same (a model that numbers its tool calls per call reuses `terminal:0` every
// turn), hid that turn's history and settled the new reply on the old one.

/** One thing the live frames show: a text (compared with its whitespace removed,
 * since the gateway may trim chunk boundaries) or a tool row keyed by its
 * call's own id. */
export type LivePiece = { text?: string; verbatim?: string; toolId?: string };
type StoredPiece = { row: number; text?: string; verbatim?: string; toolId?: string };

/** The live buffer cut into turns: each closed by its terminal frame, the last
 * one open while its turn still runs. `from` and `until` bound, in epoch ms,
 * when the rows of the turn can have been written. */
export type LiveTurn = {
  frames: LiveHermesEvent[];
  closed: boolean;
  from: number;
  until: number;
};

/** The chat runtime's own reading of each side, so the overlap sees exactly
 * what the render shows. */
export type LiveTurnOverlapDeps = {
  liveParts: (events: LiveHermesEvent[]) => AgentChatPart[];
  isTerminal: (type: string) => boolean;
  storedText: (message: HermesSessionMessage) => string;
  /** A row's tool calls as the runtime parses them (a shape it reads back). */
  toolCalls: (message: HermesSessionMessage) => { id: string }[];
  /** When a row was written, in epoch ms. */
  rowTime: (message: HermesSessionMessage) => number | undefined;
  completedTurn: (messages: HermesSessionMessage[]) => boolean;
};

function squashed(text: string) {
  return text.replace(/\s+/g, "");
}

function collapsed(text: string) {
  return text.replace(/\s+/g, " ").trim();
}

function frameTime(event: LiveHermesEvent) {
  const at = Date.parse(event.receivedAt);
  return Number.isNaN(at) ? 0 : at;
}

export function createLiveTurnOverlap(deps: LiveTurnOverlapDeps) {
  const piecesByEvents = new WeakMap<LiveHermesEvent[], LivePiece[]>();

  function liveTurns(events: LiveHermesEvent[]): LiveTurn[] {
    const turns: LiveTurn[] = [];
    let current: LiveHermesEvent[] = [];
    const close = (closed: boolean) => {
      const first = current[0];
      if (!first) return;
      turns.push({ frames: current, closed, from: frameTime(first), until: Infinity });
      current = [];
    };
    for (const event of events) {
      current.push(event);
      if (deps.isTerminal(event.type)) close(true);
    }
    close(false);
    turns.forEach((turn, index) => {
      const next = turns[index + 1];
      if (next) turn.until = next.from;
    });
    return turns;
  }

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

  /** The stored assistant pieces written while `turn` ran, in order. */
  function storedPieces(messages: HermesSessionMessage[], turn: LiveTurn): StoredPiece[] {
    const pieces: StoredPiece[] = [];
    messages.forEach((message, row) => {
      if (message.role !== "assistant") return;
      const at = deps.rowTime(message);
      if (at === undefined || at < turn.from || at >= turn.until) return;
      const content = deps.storedText(message);
      if (content) pieces.push({ row, text: squashed(content), verbatim: content });
      for (const call of deps.toolCalls(message)) pieces.push({ row, toolId: call.id });
    });
    return pieces;
  }

  /** Pairs each live piece with the next stored piece showing the same thing. */
  function align(messages: HermesSessionMessage[], turn: LiveTurn) {
    const live = liveReplyPieces(turn.frames);
    const pairs = new Map<number, StoredPiece>();
    if (!live.length) return { live, pairs };
    const stored = storedPieces(messages, turn);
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
    return { live, pairs };
  }

  /** The stored transcript minus what the live frames already show: a stored
   * text only where the live copy shows all of it, a tool call (and its
   * result) where the live frames show that call. */
  function withoutWhatLiveFramesShow(
    messages: HermesSessionMessage[],
    events: LiveHermesEvent[],
  ): HermesSessionMessage[] {
    if (!events.length) return messages;
    const hiddenTexts = new Set<number>();
    const hiddenCalls = new Map<number, Set<string>>();
    for (const turn of liveTurns(events)) {
      const { live, pairs } = align(messages, turn);
      pairs.forEach((stored, index) => {
        if (stored.toolId) {
          const calls = hiddenCalls.get(stored.row) ?? new Set<string>();
          calls.add(stored.toolId);
          hiddenCalls.set(stored.row, calls);
        } else if (stored.text === live[index]?.text) {
          hiddenTexts.add(stored.row);
        }
      });
    }
    if (!hiddenTexts.size && !hiddenCalls.size) return messages;
    const liveReasoning = events.some((event) => /^(thinking|reasoning)\.delta$/.test(event.type));
    // A result belongs to the latest row that made its call.
    const callRow = new Map<string, number>();
    const kept: HermesSessionMessage[] = [];
    messages.forEach((message, row) => {
      if (message.role === "tool") {
        const id = message.tool_call_id ?? message.id;
        const owner = callRow.get(id);
        if (owner === undefined || !hiddenCalls.get(owner)?.has(id)) kept.push(message);
        return;
      }
      if (message.role !== "assistant") {
        kept.push(message);
        return;
      }
      const calls = deps.toolCalls(message);
      for (const call of calls) callRow.set(call.id, row);
      const hidden = hiddenCalls.get(row);
      if (!hidden && !hiddenTexts.has(row)) {
        kept.push(message);
        return;
      }
      const remaining = calls.filter((call) => !hidden?.has(call.id));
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
   * True when the rows written while `turn` ran hold everything its frames
   * show, in order: each live text in a stored assistant row that contains it
   * word for word (whitespace runs aside) or extends it, each live tool among
   * the stored tool calls; and when the frames show a text, the stored turn
   * has ended on it (`hermesMessagesShowCompletedTurn`). Only then may the
   * stored copy replace the live one. A stored copy that lost the stream's
   * spaces (the gateway joins trimmed chunks) does not count, so the live one
   * stays at the end of the chat, word for word. `relaxed` lets both count:
   * once a later prompt exists, the reply is no longer the last thing shown,
   * and kept live it would render below that prompt once it is stored.
   */
  function storedTurnCoversLive(
    messages: HermesSessionMessage[],
    turn: LiveTurn,
    options: { relaxed?: boolean } = {},
  ): boolean {
    const { live, pairs } = align(messages, turn);
    let lastRow = -1;
    for (const [index, piece] of live.entries()) {
      const stored = pairs.get(index);
      if (!stored) return false;
      if (piece.verbatim !== undefined) {
        const holds =
          options.relaxed === true ||
          collapsed(stored.verbatim ?? "").startsWith(collapsed(piece.verbatim));
        if (!holds) return false;
        lastRow = Math.max(lastRow, stored.row);
      }
    }
    if (lastRow < 0 || options.relaxed === true) return true;
    return deps.completedTurn(messages.slice(0, lastRow + 1));
  }

  /** Whether the person's prompt was stored after `turn` ended: the turn is no
   * longer the latest one. */
  function promptStoredAfter(messages: HermesSessionMessage[], turn: LiveTurn): boolean {
    const end = frameTime(turn.frames.at(-1) as LiveHermesEvent);
    return messages.some((message) => {
      const at = message.role === "user" ? deps.rowTime(message) : undefined;
      return at !== undefined && at > end;
    });
  }

  return {
    liveTurns,
    liveReplyPieces,
    storedTurnCoversLive,
    promptStoredAfter,
    withoutWhatLiveFramesShow,
  };
}
