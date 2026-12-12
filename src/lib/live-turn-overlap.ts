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
// Each live turn is matched only with the stored rows of its own turn: the rows
// after the prompt that opened it, up to the next live turn's prompt. The live
// turns are counted back from the latest prompt, in Hermes' own order, never by
// clock (a row's stamp and a frame's arrival are on different clocks, a busy
// webview receives frames late, and a context compaction restamps old rows).
// A prompt this app sent and Hermes has not stored yet is stamped on the
// frames' clock, so it can be told apart from the turn it was sent during or
// after. Matching by content alone lined a running turn up with an earlier
// turn that looked the same (a model that numbers its tool calls per call
// reuses `terminal:0` every turn), hid that turn's history, and settled the
// new reply on the old one.

/** One thing the live frames show: a text (compared with its whitespace removed,
 * since the gateway may trim chunk boundaries) or a tool row keyed by its
 * call's own id. */
export type LivePiece = { text?: string; verbatim?: string; toolId?: string };
type StoredPiece = { row: number; text?: string; verbatim?: string; toolId?: string };

/** The live buffer cut into turns: each closed by its terminal frame, the last
 * one open while its turn still runs. */
export type LiveTurn = { frames: LiveHermesEvent[]; closed: boolean };

/** Where a live turn's stored rows are: `[start, end)` in the transcript, and
 * whether a later prompt exists (the turn is no longer the latest). */
type TurnWindow = { start: number; end: number; later: boolean };

/** The chat runtime's own reading of each side, so the overlap sees exactly
 * what the render shows. */
export type LiveTurnOverlapDeps = {
  liveParts: (events: LiveHermesEvent[]) => AgentChatPart[];
  isTerminal: (type: string) => boolean;
  storedText: (message: HermesSessionMessage) => string;
  /** A row's tool calls as the runtime parses them (a shape it reads back). */
  toolCalls: (message: HermesSessionMessage) => { id: string }[];
  /** When a prompt not stored yet was sent, in epoch ms (the frames' clock). */
  pendingSentAt: (message: HermesSessionMessage) => number | undefined;
  completedTurn: (messages: HermesSessionMessage[]) => boolean;
};

function squashed(text: string) {
  return text.replace(/\s+/g, "");
}

function collapsed(text: string) {
  return text.replace(/\s+/g, " ").trim();
}

function frameTime(event: LiveHermesEvent | undefined) {
  const at = event ? Date.parse(event.receivedAt) : Number.NaN;
  return Number.isNaN(at) ? 0 : at;
}

export function createLiveTurnOverlap(deps: LiveTurnOverlapDeps) {
  const piecesByEvents = new WeakMap<LiveHermesEvent[], LivePiece[]>();

  function liveTurns(events: LiveHermesEvent[]): LiveTurn[] {
    const turns: LiveTurn[] = [];
    let current: LiveHermesEvent[] = [];
    for (const event of events) {
      current.push(event);
      if (deps.isTerminal(event.type)) {
        turns.push({ frames: current, closed: true });
        current = [];
      }
    }
    if (current.length) turns.push({ frames: current, closed: false });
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

  /** Each live turn's stored rows, counted back from the latest prompt. A
   * prompt this app sent after a live turn began is not that turn's: it is a
   * later one (sent during or after it), so it bounds the turn instead. */
  function turnWindows(messages: HermesSessionMessage[], turns: LiveTurn[]): TurnWindow[] {
    const prompts: number[] = [];
    messages.forEach((message, index) => {
      if (message.role === "user") prompts.push(index);
    });
    const windows: TurnWindow[] = new Array(turns.length);
    let end = messages.length;
    let cursor = prompts.length - 1;
    let laterTurn = false;
    for (let index = turns.length - 1; index >= 0; index -= 1) {
      const turn = turns[index] as LiveTurn;
      // A lone failure frame (kept after its turn settled, or sent after the
      // turn's end) opened no turn of its own and answers no prompt.
      if (turn.frames.every((event) => deps.isTerminal(event.type))) {
        windows[index] = { start: 0, end: 0, later: true };
        continue;
      }
      const startedAt = frameTime(turn.frames[0]);
      let later = laterTurn;
      laterTurn = true;
      while (cursor >= 0) {
        const sentAt = deps.pendingSentAt(
          messages[prompts[cursor] as number] as HermesSessionMessage,
        );
        if (sentAt === undefined || sentAt <= startedAt) break;
        end = prompts[cursor] as number;
        later = true;
        cursor -= 1;
      }
      const prompt = cursor >= 0 ? (prompts[cursor] as number) : -1;
      windows[index] = { start: prompt + 1, end, later };
      end = Math.max(prompt, 0);
      cursor -= 1;
    }
    return windows;
  }

  /** The stored assistant pieces of a window, in order. */
  function storedPieces(messages: HermesSessionMessage[], window: TurnWindow): StoredPiece[] {
    const pieces: StoredPiece[] = [];
    for (let row = window.start; row < window.end; row += 1) {
      const message = messages[row];
      if (message?.role !== "assistant") continue;
      const content = deps.storedText(message);
      if (content) pieces.push({ row, text: squashed(content), verbatim: content });
      for (const call of deps.toolCalls(message)) pieces.push({ row, toolId: call.id });
    }
    return pieces;
  }

  /** Pairs each live piece with the next stored piece showing the same thing. */
  function align(messages: HermesSessionMessage[], turn: LiveTurn, window: TurnWindow) {
    const live = liveReplyPieces(turn.frames);
    const pairs = new Map<number, StoredPiece>();
    if (!live.length) return { live, pairs };
    const stored = storedPieces(messages, window);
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
    const hiddenReasoning = new Set<number>();
    const turns = liveTurns(events);
    const windows = turnWindows(messages, turns);
    turns.forEach((turn, turnIndex) => {
      const window = windows[turnIndex] as TurnWindow;
      const { live, pairs } = align(messages, turn, window);
      const reasoning = turn.frames.some((event) =>
        /^(thinking|reasoning)\.delta$/.test(event.type),
      );
      pairs.forEach((stored, index) => {
        if (reasoning) hiddenReasoning.add(stored.row);
        if (stored.toolId) {
          const calls = hiddenCalls.get(stored.row) ?? new Set<string>();
          calls.add(stored.toolId);
          hiddenCalls.set(stored.row, calls);
        } else if (stored.text === live[index]?.text) {
          hiddenTexts.add(stored.row);
        }
      });
    });
    if (!hiddenTexts.size && !hiddenCalls.size) return messages;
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
        ...(hiddenReasoning.has(row)
          ? { reasoning: null, reasoning_content: null, reasoning_details: undefined }
          : {}),
      });
    });
    return kept;
  }

  /**
   * Whether the stored rows of each live turn hold everything its frames show,
   * in order: each live text in a stored assistant row that contains it word
   * for word (whitespace runs aside) or extends it, each live tool among the
   * stored tool calls; and when the frames show a text, the stored turn has
   * ended on it (`hermesMessagesShowCompletedTurn`). Only then may the stored
   * copy replace the live one. A stored copy that lost the stream's spaces (the
   * gateway joins trimmed chunks) does not count, so the latest reply stays
   * word for word. Once a later prompt exists (or `relaxed`, for a send), both
   * conditions are relaxed: the reply is no longer the last thing shown, and
   * kept live it would render below that prompt once it is stored.
   */
  function coveredTurns(
    messages: HermesSessionMessage[],
    events: LiveHermesEvent[],
    options: { relaxed?: boolean } = {},
  ): { turn: LiveTurn; covered: boolean }[] {
    const turns = liveTurns(events);
    const windows = turnWindows(messages, turns);
    return turns.map((turn, index) => {
      const window = windows[index] as TurnWindow;
      const relaxed = options.relaxed === true || window.later;
      const { live, pairs } = align(messages, turn, window);
      let lastRow = -1;
      for (const [pieceIndex, piece] of live.entries()) {
        const stored = pairs.get(pieceIndex);
        if (!stored) return { turn, covered: false };
        if (piece.verbatim !== undefined) {
          const holds =
            relaxed || collapsed(stored.verbatim ?? "").startsWith(collapsed(piece.verbatim));
          if (!holds) return { turn, covered: false };
          lastRow = Math.max(lastRow, stored.row);
        }
      }
      if (lastRow < 0 || relaxed) return { turn, covered: true };
      return { turn, covered: deps.completedTurn(messages.slice(0, lastRow + 1)) };
    });
  }

  return { liveReplyPieces, coveredTurns, withoutWhatLiveFramesShow };
}
