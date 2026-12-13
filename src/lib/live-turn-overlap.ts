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
// turns are counted back from the latest prompt, in Hermes' own order. Matching
// by content alone lined a running turn up with an earlier turn that looked the
// same (a model that numbers its tool calls per call reuses `terminal:0` every
// turn), hid that turn's history, and settled the new reply on the old one.
//
// Clocks decide two things only, each where it holds:
// - a prompt this app sent and Hermes has not stored yet is stamped on the
//   frames' own clock, so it tells the turn it was sent during or after apart;
// - a stored prompt Hermes wrote after a finished turn's last frame is a later
//   prompt, but only when this app sent one after that turn (`PROMPT_SENT`
//   marks it in the buffer). Hermes stamps a row on this machine's clock when
//   it writes it, and a late frame only makes a turn's end later; where that
//   fails (a compaction restamps the rows it keeps, a prompt written late, a
//   clock that jumps), a prompt the person did send is all it can misplace.
// Everything else goes by Hermes' order alone.

/** One thing the live frames show: a text (compared with its whitespace removed,
 * since the gateway may trim chunk boundaries) or a tool row keyed by its
 * call's own id. */
export type LivePiece = { text?: string; verbatim?: string; toolId?: string };
type StoredPiece = { row: number; text?: string; verbatim?: string; toolId?: string };

/** The live buffer cut into turns: each closed by its terminal frame, the last
 * one open while its turn still runs. */
export type LiveTurn = { frames: LiveHermesEvent[]; closed: boolean };

/** Where a live turn's stored rows are: `[start, end)` in the transcript. */
type TurnWindow = { start: number; end: number };

/** The frames of a turn proper: what the model says or does, and what it asks. */
const TURN_FRAME = /^(message|thinking|reasoning|tool|subagent|approval|clarify|sudo|secret)\./;

/** A local frame the app adds to a session's buffer when the person sends a
 * prompt: it renders nothing, and says a later prompt follows what came
 * before it (see the clock note at the top). */
export const PROMPT_SENT = "subrosa.prompt_sent";

/** Marks the opening frame of a turn the gateway started on its own (a
 * finished background job, the goal loop) with the latest prompt already
 * answered at that moment: the turn's own prompt is a later one. */
export const CHAINED_AFTER_PROMPT = "subrosa_after_prompt";

function appEnded(event: LiveHermesEvent | undefined): AppEndedTurn | undefined {
  if (event?.type !== "message.complete") return undefined;
  const why = (event.payload as Record<string, unknown> | undefined)?.[ENDED_BY_APP];
  return why === "stopped" || why === "lost" || why === "cut" ? why : undefined;
}

function isCut(event: LiveHermesEvent | undefined) {
  return event?.type === CUT;
}

function toolId(event: LiveHermesEvent | undefined) {
  if (!event?.type.startsWith("tool.")) return undefined;
  const payload = event.payload as Record<string, unknown> | undefined;
  const id = payload?.tool_id ?? payload?.id ?? payload?.call_id ?? payload?.tool_call_id;
  return typeof id === "string" && id ? id : undefined;
}

/**
 * The buffer a new frame joins, or `null` when the frame has nothing left to
 * join.
 *
 * An end the app recorded is taken back only when the frame proves it belongs
 * to the turn that end closed: the turn was alive after all, and its frames
 * keep one turn rather than a second one cut from its own opening. What counts
 * as proof depends on how the turn was ended:
 * - `lost`, by the poll while the socket stayed up: no frame was missed, and a
 *   new turn always opens on `message.start`, so any frame of a turn proper
 *   proves it, except a subagent's (a background subagent reports to the
 *   session after its turn is over);
 * - `cut`, across a dropped socket: frames were missed, a new turn may have
 *   started unseen, so only a tool frame for a call the turn made proves it.
 * A turn the person stopped is never taken back.
 *
 * A normal terminal frame that comes once no turn is open (late, after the app
 * ended the turn) is dropped: the turn it ends is over and settled on its
 * stored copy.
 */
export function bufferForFrame(
  events: LiveHermesEvent[],
  event: LiveHermesEvent,
  isTerminal: (type: string) => boolean,
): LiveHermesEvent[] | null {
  // The last frame that says where the turn stands (a subagent's report says
  // nothing of it: a background one comes after its turn is over).
  let last = events.length - 1;
  while (
    last >= 0 &&
    (!TURN_FRAME.test(events[last]?.type ?? "") || events[last]?.type.startsWith("subagent.")) &&
    !isPromptSent(events[last] as LiveHermesEvent)
  ) {
    last -= 1;
  }
  const tail = events[last];
  const ended = appEnded(tail);
  if (ended === "lost" || ended === "cut") {
    // The frames of the turn that end closed.
    let start = last - 1;
    while (start >= 0 && !isTerminal(events[start]?.type ?? "")) start -= 1;
    const turn = events.slice(start + 1, last);
    const cut = ended === "cut" || turn.some(isCut);
    const id = toolId(event);
    const proves = cut
      ? id !== undefined && turn.some((frame) => toolId(frame) === id)
      : TURN_FRAME.test(event.type) &&
        event.type !== "message.start" &&
        !event.type.startsWith("subagent.");
    if (proves) return [...events.slice(0, last), ...events.slice(last + 1)];
  }
  const turnOpen = tail !== undefined && TURN_FRAME.test(tail.type) && !isTerminal(tail.type);
  const payload = event.payload as Record<string, unknown> | undefined;
  const cleanEnd =
    event.type === "message.complete" &&
    payload?.[ENDED_BY_APP] === undefined &&
    (payload?.status === undefined || payload.status === "complete");
  if (cleanEnd && !turnOpen && (ended !== undefined || last < 0 || isTerminal(tail?.type ?? ""))) {
    return null;
  }
  return events;
}

/**
 * Marks where a session's socket dropped (`CUT`), on the buffer the app keeps:
 * frames were missed there, the running turn may have ended unseen, and a new
 * one may have started. A turn still running gets a local frame at that point,
 * holding how many prompts the app knew of; one the app had ended as lost is
 * now ended across a cut. `settleLiveFrames` resolves the mark once the stored
 * transcript says which it was.
 */
export function bufferAtCut(
  events: LiveHermesEvent[],
  prompts: number,
  at: string,
  isTerminal: (type: string) => boolean,
): LiveHermesEvent[] {
  let last = events.length - 1;
  while (last >= 0 && !TURN_FRAME.test(events[last]?.type ?? "")) last -= 1;
  const tail = events[last];
  if (!tail) return events;
  if (appEnded(tail) === "lost") {
    const payload = { ...(tail.payload as Record<string, unknown>), [ENDED_BY_APP]: "cut" };
    return [...events.slice(0, last), { ...tail, payload }, ...events.slice(last + 1)];
  }
  if (isTerminal(tail.type) || events.slice(last).some(isCut)) return events;
  return [...events, { type: CUT, session_id: "", payload: { prompts }, receivedAt: at }];
}

export function isPromptSent(event: LiveHermesEvent) {
  return event.type === PROMPT_SENT;
}

/** Whether a stretch of frames is a turn of its own. A subagent left running
 * in the background reports to the session after its turn is over: its frames
 * alone open no turn (they render, and go at the next settle). */
function opensTurn(turn: LiveTurn) {
  return turn.frames.some(
    (event) =>
      TURN_FRAME.test(event.type) &&
      event.type !== "message.complete" &&
      !event.type.startsWith("subagent."),
  );
}

/** How many prompts the app knew of when the socket dropped during this turn. */
function promptsAtCut(turn: LiveTurn): number | undefined {
  for (const event of turn.frames) {
    if (!isCut(event) && appEnded(event) !== "cut") continue;
    const prompts = (event.payload as Record<string, unknown> | undefined)?.prompts;
    if (typeof prompts === "number") return prompts;
  }
  return undefined;
}

function chainedAfterPrompt(turn: LiveTurn): string | undefined {
  for (const event of turn.frames) {
    const after = (event.payload as Record<string, unknown> | undefined)?.[CHAINED_AFTER_PROMPT];
    if (typeof after === "string") return after;
  }
  return undefined;
}

/** What the chat shows of a session: the stored rows the live frames do not
 * already show, and which live texts give way to a stored copy that runs
 * further (by text, as the render built them). */
export type LiveTurnView = {
  messages: HermesSessionMessage[];
  hidesLiveText: (text: string) => boolean;
};

/** What `coveredTurns` says of one live turn. */
export type CoveredTurn = {
  turn: LiveTurn;
  /** It holds frames of a turn proper (not only `session.info` or a failure). */
  opens: boolean;
  /** It ended on a normal `message.complete` (not stopped, not failed). */
  clean: boolean;
  /** Hermes has stored a later prompt: this turn is history now. */
  laterStored: boolean;
  /** Its stored rows hold everything it shows. */
  covered: boolean;
  /** Its last text (the reply proper) is stored, word for word. */
  replyStored: boolean;
};

/** A turn that ended on a normal `message.complete`, rather than on an error,
 * a failed completion, or the stop the app records for it. */
function endedCleanly(turn: LiveTurn) {
  const last = turn.frames.at(-1);
  if (last?.type !== "message.complete") return false;
  const payload = last.payload as Record<string, unknown> | undefined;
  if (payload?.[ENDED_BY_APP] !== undefined) return false;
  return payload?.status === undefined || payload.status === "complete";
}

/** Marks the `message.complete` the app records for a turn whose own terminal
 * frame will never arrive: the person stopped it (the listener goes first), or
 * the runtime finished it while the gateway was gone. Its value says which
 * (`AppEndedTurn`). It carries no text, so it renders nothing. */
export const ENDED_BY_APP = "subrosa_ended";
export type AppEndedTurn = "stopped" | "lost" | "cut";

/** A local frame where a session's socket dropped (`bufferAtCut`). */
export const CUT = "subrosa.cut";

/** The chat runtime's own reading of each side, so the overlap sees exactly
 * what the render shows. */
export type LiveTurnOverlapDeps = {
  liveParts: (events: LiveHermesEvent[]) => AgentChatPart[];
  isTerminal: (type: string) => boolean;
  /** A prompt opens a turn; a continuation Hermes stores mid-turn does not. */
  isPrompt: (message: HermesSessionMessage) => boolean;
  storedText: (message: HermesSessionMessage) => string;
  /** A row's tool calls as the runtime parses them (a shape it reads back). */
  toolCalls: (message: HermesSessionMessage) => { id: string }[];
  /** When a prompt not stored yet was sent, in epoch ms (the frames' clock). */
  pendingSentAt: (message: HermesSessionMessage) => number | undefined;
  /** When Hermes wrote a stored row, in epoch ms (this machine's clock). */
  rowTime: (message: HermesSessionMessage) => number | undefined;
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
      if (deps.isPrompt(message)) prompts.push(index);
    });
    const windows: TurnWindow[] = new Array(turns.length);
    let end = messages.length;
    let cursor = prompts.length - 1;
    for (let index = turns.length - 1; index >= 0; index -= 1) {
      const turn = turns[index] as LiveTurn;
      // Frames that open no turn answer no prompt: a lone failure kept after
      // its turn settled, or the `session.info` the gateway sends once a turn
      // has ended. Neither may push the turn before it onto an older prompt.
      if (!opensTurn(turn)) {
        windows[index] = { start: 0, end: 0 };
        continue;
      }
      // A turn the gateway started on its own, before Hermes stored the prompt
      // it runs on: none of the stored rows are its own yet.
      const after = chainedAfterPrompt(turn);
      if (after !== undefined && cursor >= 0 && messages[prompts[cursor] as number]?.id === after) {
        windows[index] = { start: messages.length, end: messages.length };
        continue;
      }
      // Likewise a turn whose start went with a dropped socket, after the turn
      // that socket cut: its prompt is one the app does not know of yet.
      const before = index > 0 ? promptsAtCut(turns[index - 1] as LiveTurn) : undefined;
      if (before !== undefined && cursor < before) {
        windows[index] = { start: messages.length, end: messages.length };
        continue;
      }
      // Its first frame of its own (a send's mark may come first).
      const startedAt = frameTime(turn.frames.find((event) => TURN_FRAME.test(event.type)));
      // A stored prompt written after the turn ended is a later one only when
      // the person sent a later prompt (see the clock note at the top).
      const sentLater = turns.slice(index + 1).some((next) => next.frames.some(isPromptSent));
      const endedAt =
        turn.closed && sentLater ? frameTime(turn.frames.at(-1)) : Number.POSITIVE_INFINITY;
      while (cursor >= 0) {
        const message = messages[prompts[cursor] as number] as HermesSessionMessage;
        const sentAt = deps.pendingSentAt(message);
        // A prompt sent after the turn began, or one Hermes wrote after the
        // turn had ended once a later one was sent, is a later prompt.
        const later =
          sentAt !== undefined ? sentAt > startedAt : (deps.rowTime(message) ?? 0) > endedAt;
        if (!later) break;
        end = prompts[cursor] as number;
        cursor -= 1;
      }
      // A turn cut by a dropped socket knows how many prompts there were when
      // the socket dropped: its own was the last of them, and any after it are
      // later (the runtime moved on while the app could not see it).
      const known = promptsAtCut(turn);
      if (known !== undefined && known >= 1 && cursor > known - 1) {
        end = prompts[known] as number;
        cursor = known - 1;
      }
      const prompt = cursor >= 0 ? (prompts[cursor] as number) : -1;
      windows[index] = { start: prompt + 1, end };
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

  /** The row a turn's stored rows end on, when it holds a text and calls no
   * tool, and the turn's last live text is paired with nothing: that row is
   * the stored copy of the reply. */
  function differingReplyCopy(
    messages: HermesSessionMessage[],
    window: TurnWindow,
    live: LivePiece[],
    pairs: Map<number, StoredPiece>,
  ): number | undefined {
    let reply = live.length - 1;
    while (reply >= 0 && live[reply]?.verbatim === undefined) reply -= 1;
    if (reply < 0 || pairs.has(reply)) return undefined;
    let last = window.end - 1;
    while (last >= window.start && messages[last]?.role !== "assistant") last -= 1;
    const message = messages[last];
    if (last < window.start || !message) return undefined;
    if (deps.toolCalls(message).length || !deps.storedText(message)) return undefined;
    const paired = [...pairs.values()].some((stored) => stored.row >= last);
    return paired ? undefined : last;
  }

  /** The stored transcript minus what the live frames already show: a stored
   * text only where the live copy shows all of it, a tool call (and its
   * result) where the live frames show that call. */
  function liveTurnView(messages: HermesSessionMessage[], events: LiveHermesEvent[]): LiveTurnView {
    const nothingHidden = { messages, hidesLiveText: () => false };
    if (!events.length) return nothingHidden;
    const hiddenLiveTexts = new Set<string>();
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
        } else if (live[index]?.text) {
          // The stored copy runs further than the live one (frames lag, or the
          // rest never came): it is shown, and the live text gives way.
          hiddenLiveTexts.add(live[index]?.text ?? "");
        }
      });
      // A finished turn whose reply has no stored match: the row its own turn
      // ended on is that reply's stored copy, worded otherwise (cut, rewritten).
      // One version is shown, the one the person read.
      const copy =
        turn.closed && endedCleanly(turn)
          ? differingReplyCopy(messages, window, live, pairs)
          : undefined;
      if (copy !== undefined) {
        hiddenTexts.add(copy);
        if (reasoning) hiddenReasoning.add(copy);
      }
    });
    const hidesLiveText = (text: string) => hiddenLiveTexts.has(squashed(text));
    if (!hiddenTexts.size && !hiddenCalls.size) return { messages, hidesLiveText };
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
    return { messages: kept, hidesLiveText };
  }

  /** Whether Hermes has stored a prompt at or after `from`: a later turn's. */
  function storedPromptFrom(messages: HermesSessionMessage[], from: number) {
    for (let index = from; index < messages.length; index += 1) {
      const message = messages[index] as HermesSessionMessage;
      if (deps.isPrompt(message) && deps.pendingSentAt(message) === undefined) return true;
    }
    return false;
  }

  /**
   * What each live turn's stored rows hold (see {@link CoveredTurn}). A turn is
   * covered when they hold everything its frames show, in order: each live
   * text in a stored assistant row that contains it word for word (whitespace
   * runs aside) or extends it, each live tool among the stored tool calls; and,
   * when the frames show a text, the turn's own stored rows have ended it
   * (`hermesMessagesShowCompletedTurn`). Only then may the stored copy replace
   * the live one. A stored copy that lost the stream's spaces (the gateway
   * joins trimmed chunks) does not count, so the latest reply stays word for
   * word. A turn stopped or failed is held to neither: Hermes will store
   * nothing more for it, so what it stored is all there is.
   */
  function coveredTurns(
    messages: HermesSessionMessage[],
    events: LiveHermesEvent[],
  ): CoveredTurn[] {
    const turns = liveTurns(events);
    const windows = turnWindows(messages, turns);
    return turns.map((turn, index) => {
      const window = windows[index] as TurnWindow;
      const opens = opensTurn(turn);
      const clean = endedCleanly(turn);
      const relaxed = turn.closed && !clean;
      const laterStored = storedPromptFrom(messages, window.end);
      const { live, pairs } = align(messages, turn, window);
      // The reply proper is the turn's last text: once it is stored word for
      // word, what is still missing is history Hermes may have summarized away.
      let replyIndex = live.length - 1;
      while (replyIndex >= 0 && live[replyIndex]?.verbatim === undefined) replyIndex -= 1;
      const replyCopy = pairs.get(replyIndex);
      const replyStored =
        replyIndex < 0 ||
        (replyCopy !== undefined &&
          collapsed(replyCopy.verbatim ?? "").startsWith(
            collapsed(live[replyIndex]?.verbatim ?? ""),
          ));
      let lastRow = -1;
      for (const [pieceIndex, piece] of live.entries()) {
        const stored = pairs.get(pieceIndex);
        if (!stored) return { turn, opens, clean, laterStored, covered: false, replyStored };
        if (piece.verbatim !== undefined) {
          const holds =
            relaxed || collapsed(stored.verbatim ?? "").startsWith(collapsed(piece.verbatim));
          if (!holds) return { turn, opens, clean, laterStored, covered: false, replyStored };
          lastRow = Math.max(lastRow, stored.row);
        }
      }
      if (lastRow < 0 || relaxed)
        return { turn, opens, clean, laterStored, covered: true, replyStored };
      // The turn's own stored rows must end it (an empty reply is a row too).
      const covered = deps.completedTurn(messages.slice(0, window.end));
      return { turn, opens, clean, laterStored, covered, replyStored };
    });
  }

  /** Whether the buffer ends on a turn proper that has not ended. */
  function turnRunning(events: LiveHermesEvent[]) {
    const last = liveTurns(events).at(-1);
    return Boolean(last && !last.closed && opensTurn(last));
  }

  /**
   * The prompt a turn the gateway starts on its own comes after. Hermes 0.19
   * sends such a turn's `message.start` before it writes the prompt, so it is
   * the latest prompt the app knows of when a finished turn is still in the
   * buffer (that turn's, even if its reply was not read yet); with none, it is
   * the latest one answered (a prompt with no reply yet is this turn's own,
   * when the poll settled the run before its first frame).
   */
  function promptBeforeChainedTurn(messages: HermesSessionMessage[], events: LiveHermesEvent[]) {
    const finished = liveTurns(events).some((turn) => turn.closed && opensTurn(turn));
    let latest: string | undefined;
    let answered: string | undefined;
    for (const message of messages) {
      if (deps.isPrompt(message)) latest = message.id;
      else if (message.role === "assistant" && latest) answered = latest;
    }
    return finished ? latest : answered;
  }

  /** How many prompts a transcript holds (stored and sent). */
  function promptCount(messages: HermesSessionMessage[]) {
    return messages.filter((message) => deps.isPrompt(message)).length;
  }

  /**
   * The buffer once its last cut mark (`bufferAtCut`) is read against the
   * transcript. A prompt the app did not know of at the cut means the runtime
   * moved on during it: the cut turn ended there, and the frames after the mark
   * open the next turn. Otherwise it waits: until the turn ends, a later
   * prompt is the only sign the runtime moved on. A prompt the person sent after
   * the cut does not count until Hermes stores it, and Hermes stores a queued
   * prompt only once the turn before it is over.
   */
  function resolveCut(events: LiveHermesEvent[], messages: HermesSessionMessage[]) {
    let index = -1;
    for (let i = events.length - 1; i >= 0; i -= 1) {
      if (isCut(events[i])) {
        index = i;
        break;
      }
    }
    if (index < 0) return events;
    const after = events.slice(index + 1);
    if (after.some((event) => deps.isTerminal(event.type))) return events;
    const mark = events[index] as LiveHermesEvent;
    const known = Number((mark.payload as Record<string, unknown>)?.prompts ?? 0);
    const cutAt = Date.parse(mark.receivedAt);
    const prompts = messages.filter((message) => {
      if (!deps.isPrompt(message)) return false;
      const sentAt = deps.pendingSentAt(message);
      return sentAt === undefined || !(sentAt > cutAt);
    }).length;
    if (prompts > known) {
      const end: LiveHermesEvent = {
        type: "message.complete",
        session_id: events[index]?.session_id ?? "",
        payload: { [ENDED_BY_APP]: "cut", prompts: known },
        receivedAt: events[index]?.receivedAt ?? new Date(0).toISOString(),
      };
      return [...events.slice(0, index), end, ...after];
    }
    return events;
  }

  return {
    liveReplyPieces,
    coveredTurns,
    turnRunning,
    liveTurnView,
    resolveCut,
    promptCount,
    promptBeforeChainedTurn,
  };
}
