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
// after its prompt, up to the next prompt. Which prompt is a turn's comes from
// the protocol (live-turn-ledger.ts tags every frame with its turn, `E:n`), by
// three facts, never by a clock or by what the text says:
// - a turn that started on a prompt this app submitted runs that prompt
//   (`prompt` on its frames: the pending row, then its stored copy);
// - turns `E:n` and `E:m` of one connection are consecutive Hermes turns, so
//   their prompts are `m - n` prompts apart (a turn that went on across a
//   reconnection is turn 0 of the new connection too);
// - Hermes stores a turn's prompt before the turn shows anything, and no later
//   prompt before its `message.start`: a transcript fetched after the newest
//   turn showed something ends on that turn's prompt.
// What these settle is written on the turn's frames (`prompt`), so it holds
// once the turns it was read from have left the buffer.

/** One thing the live frames show: a text (compared with its whitespace removed,
 * since the gateway may trim chunk boundaries) or a tool row keyed by its
 * call's own id. */
export type LivePiece = { text?: string; verbatim?: string; toolId?: string };
type StoredPiece = { row: number; text?: string; verbatim?: string; toolId?: string };

/** How a turn ended: its own `message.complete` (`clean`), a failure, the stop
 * the app records for it, an end the protocol implied (`unseen`: a later turn
 * started, or a reconnection found the runtime idle or on another turn), or
 * the runtime reporting the session idle (`idle`, which a later frame of the
 * turn can still take back). */
export type TurnEnd = "clean" | "failed" | "stopped" | "unseen" | "idle";

/** The live buffer cut into turns, by the turn each frame was tagged with. */
export type LiveTurn = {
  /** The turn's key (`E:n`); none for frames before any turn. */
  key?: string;
  frames: LiveHermesEvent[];
  closed: boolean;
  end?: TurnEnd;
  /** The prompt row it runs, when known, and the text this app sent. */
  prompt?: string;
  promptText?: string;
  /** `[epoch, n]` places the turn holds: its own, and `[E, 0]` for every later
   * epoch it went on into. */
  places: [number, number][];
  /** Where in the protocol it first showed something, and where it ended. */
  contentSeq?: number;
  endSeq?: number;
  endEpoch?: number;
};

/** Where a live turn's stored rows are: `[start, end)` in the transcript, and
 * the prompt row it runs (`prompt`, -1 when not stored yet or unknown). */
type TurnWindow = { start: number; end: number; prompt: number };

/** Where the protocol stood when a transcript fetch was issued. */
export type FetchMark = { seq: number; epoch: number };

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
  /** It is a turn (not only frames before the first one). */
  opens: boolean;
  /** It ended on a normal `message.complete` (not stopped, not failed). */
  clean: boolean;
  /** Hermes has stored a later prompt: this turn is history now. */
  laterStored: boolean;
  /** Its stored rows hold everything it shows. */
  covered: boolean;
  /** Its last text (the reply proper) is stored, word for word. */
  replyStored: boolean;
  /** Its stored rows end the turn (or, its prompt unknown, the transcript's
   * last turn has ended). */
  storedEnded: boolean;
  /** The stored prompt it runs, once known (to be written on its frames). */
  promptId?: string;
};

/** The chat runtime's own reading of each side, so the overlap sees exactly
 * what the render shows. */
export type LiveTurnOverlapDeps = {
  liveParts: (events: LiveHermesEvent[]) => AgentChatPart[];
  isTerminal: (type: string) => boolean;
  /** A prompt opens a turn; a continuation Hermes stores mid-turn does not. */
  isPrompt: (message: HermesSessionMessage) => boolean;
  /** A prompt sent from this app and not stored yet. */
  isPending: (message: HermesSessionMessage) => boolean;
  /** A prompt's words as the person typed them. */
  promptText: (message: HermesSessionMessage) => string;
  /** The words of a stored prompt and of a text this app sent, as the words
   * guard compares them: one function (`promptWords`) for both sides. */
  promptWords: (message: HermesSessionMessage) => string;
  sentWords: (text: string) => string;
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

function turnEnd(event: LiveHermesEvent): TurnEnd {
  if (event.type !== "message.complete") return "failed";
  const status = (event.payload as Record<string, unknown> | undefined)?.status;
  if (status === "unseen") return "unseen";
  if (status === "idle") return "idle";
  if (status === "interrupted") return "stopped";
  return status === undefined || status === "complete" ? "clean" : "failed";
}

function place(key: string): [number, number] {
  const [epoch, n] = key.split(":").map(Number);
  return [epoch ?? 0, n ?? 0];
}

export function createLiveTurnOverlap(deps: LiveTurnOverlapDeps) {
  const piecesByEvents = new WeakMap<LiveHermesEvent[], LivePiece[]>();
  const turnsByEvents = new WeakMap<LiveHermesEvent[], LiveTurn[]>();

  function liveTurns(events: LiveHermesEvent[]): LiveTurn[] {
    const cached = turnsByEvents.get(events);
    if (cached) return cached;
    const turns: LiveTurn[] = [];
    let current: LiveTurn | undefined;
    for (const event of events) {
      if (event.turn && event.turn !== current?.key) {
        current = turns.find((turn) => turn.key === event.turn);
        if (!current || current !== turns.at(-1)) {
          current = { key: event.turn, frames: [], closed: false, places: [place(event.turn)] };
          turns.push(current);
        }
      }
      if (!current) {
        current = { frames: [], closed: false, places: [] };
        turns.push(current);
      }
      current.frames.push(event);
      if (!event.turn) continue;
      // A stored row a fetch found beats the pending row the send left.
      if (
        event.prompt &&
        (!current.prompt || deps.isPending({ id: current.prompt } as HermesSessionMessage))
      ) {
        current.prompt = event.prompt;
      }
      if (event.promptText) current.promptText = event.promptText;
      const epoch = event.epoch ?? 0;
      if (!current.places.some(([at]) => at === epoch)) current.places.push([epoch, 0]);
      if (deps.isTerminal(event.type)) {
        current.closed = true;
        current.end = turnEnd(event);
        current.endSeq = event.seq;
        current.endEpoch = event.epoch;
        // Hermes' own end, with what the turn said: the turn showed something.
        const said = (event.payload as Record<string, unknown> | undefined)?.text;
        if (current.contentSeq === undefined && typeof said === "string" && said.trim()) {
          current.contentSeq = event.seq;
        }
      } else {
        current.closed = false;
        current.end = undefined;
        // A resume's mark that the turn missed nothing shows nothing new.
        const continuous =
          (event.payload as Record<string, unknown> | undefined)?.continuous === true;
        if (event.type !== "message.start" && !continuous && current.contentSeq === undefined) {
          current.contentSeq = event.seq;
        }
      }
    }
    turnsByEvents.set(events, turns);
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

  /** How many prompts apart two turns are, when one connection holds both. */
  function distance(from: LiveTurn, to: LiveTurn): number | undefined {
    for (const [epoch, n] of from.places) {
      const there = to.places.find(([at]) => at === epoch);
      if (there) return there[1] - n;
    }
    return undefined;
  }

  /** The prompt row each turn runs (an index in `messages`), or -1. */
  function turnPrompts(
    messages: HermesSessionMessage[],
    turns: LiveTurn[],
    mark?: FetchMark,
  ): number[] {
    const prompts: number[] = [];
    messages.forEach((message, index) => {
      if (deps.isPrompt(message)) prompts.push(index);
    });
    const order = new Map(prompts.map((row, at) => [row, at]));
    const resolved: (number | undefined)[] = turns.map(() => undefined);
    // Not stored yet: past the transcript's last prompt.
    const NOT_STORED = -1;
    // 1. The prompt this app sent, or the stored row a fetch found for it.
    turns.forEach((turn, index) => {
      if (!turn.prompt) return;
      const row = messages.findIndex((message) => message.id === turn.prompt);
      if (row >= 0 && order.has(row)) resolved[index] = row;
    });
    // A prompt this app sent that Hermes stored since (its pending row is
    // gone), or the one a resume named: the stored prompt with its words,
    // after the prompt of the nearest placed turn before it and taken by no
    // other. Words name a prompt only when one stored prompt has them: a
    // goal's turns all run the same words, and only their place in the
    // protocol (rules 2 and 3) tells them apart.
    const taken = new Set(resolved.filter((row): row is number => row !== undefined));
    const byWords = (index: number) => {
      const turn = turns[index] as LiveTurn;
      if (resolved[index] !== undefined || !turn.promptText) return;
      const words = deps.sentWords(turn.promptText);
      let after = -1;
      for (let earlier = index - 1; earlier >= 0; earlier -= 1) {
        const row = resolved[earlier];
        if (row !== undefined && row >= 0) {
          after = row;
          break;
        }
      }
      const candidates = prompts.filter(
        (row) =>
          !taken.has(row) &&
          row > after &&
          !deps.isPending(messages[row] as HermesSessionMessage) &&
          deps.promptWords(messages[row] as HermesSessionMessage) === words,
      );
      const found = candidates.length === 1 ? candidates[0] : undefined;
      if (found === undefined) return;
      resolved[index] = found;
      taken.add(found);
    };
    for (let index = 0; index < turns.length; index += 1) byWords(index);
    // 2. A fetch issued after the newest turn showed something ends on its
    // prompt (the newest stored one).
    let newest = turns.length - 1;
    while (newest >= 0 && !turns[newest]?.key) newest -= 1;
    const last = turns[newest];
    if (
      mark &&
      last?.key &&
      resolved[newest] === undefined &&
      last.contentSeq !== undefined &&
      last.contentSeq <= mark.seq
    ) {
      const stored = prompts.filter(
        (row) => !deps.isPending(messages[row] as HermesSessionMessage),
      );
      if (stored.length) resolved[newest] = stored.at(-1);
    }
    // 2b. The newest turn has shown nothing yet (its prompt may or may not be
    // stored), the one before it ended before the fetch left: that turn's
    // rows are all stored, and the newest has none. So the newest stored
    // prompt is the earlier turn's when rows follow it, else the newest's.
    const before = newest > 0 ? (turns[newest - 1] as LiveTurn) : undefined;
    if (
      mark &&
      last?.key &&
      before?.key &&
      resolved[newest] === undefined &&
      resolved[newest - 1] === undefined &&
      (last.contentSeq === undefined || last.contentSeq > mark.seq) &&
      before.closed &&
      before.contentSeq !== undefined &&
      before.endSeq !== undefined &&
      before.endSeq <= mark.seq &&
      distance(before, last) === 1
    ) {
      const stored = prompts.filter(
        (row) => !deps.isPending(messages[row] as HermesSessionMessage),
      );
      const latest = stored.at(-1);
      if (latest !== undefined) {
        const rowsAfter = messages
          .slice(latest + 1)
          .some((message) => !deps.isPending(message) && !deps.isPrompt(message));
        resolved[newest - 1] = rowsAfter ? latest : stored.at(-2);
      }
    }
    // 3. Turns of one connection are consecutive.
    const propagate = () => {
      let changed = true;
      while (changed) {
        changed = false;
        turns.forEach((turn, index) => {
          if (resolved[index] !== undefined || !turn.key) return;
          for (let other = 0; other < turns.length; other += 1) {
            const known = resolved[other];
            const anchor = turns[other] as LiveTurn;
            if (known === undefined || other === index || !anchor.key) continue;
            const gap = distance(anchor, turn);
            if (gap === undefined) continue;
            if (known === NOT_STORED) {
              if (gap > 0) {
                resolved[index] = NOT_STORED;
                changed = true;
                return;
              }
              continue;
            }
            const at = (order.get(known) ?? 0) + gap;
            if (at < 0) continue;
            resolved[index] = at < prompts.length ? (prompts[at] as number) : NOT_STORED;
            changed = true;
            return;
          }
        });
      }
    };
    propagate();
    // A place the protocol gives never stands against the words a turn is
    // known to run: a fetch may not hold its prompt yet (a goal's, written
    // late), and the newest stored one is then another turn's. Words are
    // compared as `promptWords` gives them, the same on both sides. Both of
    // the fallbacks below are decided fetch by fetch, and only for a turn
    // that ended before the fetch left, with no later turn started by then:
    // its own last words (its `message.complete` text) are then stored, and
    // the stored rows tell where. A turn that ended after the fetch left may
    // have its words echoed by a later turn's reply the copy already holds.
    const finished = (index: number) => {
      const turn = turns[index] as LiveTurn;
      if (!mark || !turn.closed || turn.endSeq === undefined || turn.endSeq > mark.seq) {
        return false;
      }
      for (let later = index + 1; later < turns.length; later += 1) {
        const start = turns[later]?.frames[0]?.seq;
        if (turns[later]?.key && start !== undefined && start <= mark.seq) return false;
      }
      return true;
    };
    const lastWords = (index: number): string | undefined => {
      if (!finished(index)) return undefined;
      const turn = turns[index] as LiveTurn;
      const end = [...turn.frames].reverse().find((frame) => deps.isTerminal(frame.type));
      const said = (end?.payload as Record<string, unknown> | undefined)?.text;
      const words = typeof said === "string" ? squashed(said) : "";
      return words || undefined;
    };
    const isStoredPrompt = (message: HermesSessionMessage) =>
      deps.isPrompt(message) && !deps.isPending(message);
    // The row stands, whatever the words (a resume may word them otherwise),
    // when the turn's last words follow it before any later prompt.
    const ordered = (index: number, row: number) => {
      const last = lastWords(index);
      if (!last) return false;
      for (let at = row + 1; at < messages.length; at += 1) {
        const message = messages[at] as HermesSessionMessage;
        if (deps.isPending(message)) continue;
        if (deps.isPrompt(message)) return false;
        if (squashed(deps.storedText(message)).includes(last)) return true;
      }
      return false;
    };
    // The ids of a finished turn's tool calls: Hermes stores each tool row
    // with the call's id (`tool_call_id`), a mark of the turn no words give.
    const toolIds = (index: number) => {
      const ids = new Set<string>();
      if (!finished(index)) return ids;
      for (const frame of (turns[index] as LiveTurn).frames) {
        if (frame.type !== "tool.start" && frame.type !== "tool.complete") continue;
        const id = (frame.payload as Record<string, unknown> | undefined)?.tool_id;
        if (typeof id === "string" && id) ids.add(id);
      }
      return ids;
    };
    // Else the turn's own prompt is the one just before the row: the stored
    // prompt before it, when it has the turn's words, no other turn holds it,
    // and what lies between the two is the turn's own: a tool row with one of
    // its calls' ids, or, for a turn without tools, its last words as the last
    // stored text there (equal, not held: a later turn's reply may quote
    // them). A turn whose words name no single prompt (sent again) takes its
    // own place so, never a later prompt's, and an open turn never moves.
    const ownBefore = (index: number, row: number, words: string) => {
      const ids = toolIds(index);
      const last = ids.size ? undefined : lastWords(index);
      if (!ids.size && !last) return undefined;
      let before = row - 1;
      while (before >= 0 && !isStoredPrompt(messages[before] as HermesSessionMessage)) before -= 1;
      if (before < 0) return undefined;
      if (deps.promptWords(messages[before] as HermesSessionMessage) !== words) return undefined;
      if (taken.has(before) || resolved.some((other, at) => at !== index && other === before)) {
        return undefined;
      }
      let text = "";
      for (let at = before + 1; at < row; at += 1) {
        const message = messages[at] as HermesSessionMessage;
        if (deps.isPending(message)) continue;
        const call = (message as { tool_call_id?: unknown }).tool_call_id;
        if (typeof call === "string" && ids.has(call)) return before;
        const stored = squashed(deps.storedText(message));
        if (stored) text = stored;
      }
      return last && text === last ? before : undefined;
    };
    turns.forEach((turn, index) => {
      const row = resolved[index];
      if (row === undefined || row < 0 || !turn.promptText) return;
      if (turn.prompt && messages[row]?.id === turn.prompt) return;
      const words = deps.sentWords(turn.promptText);
      const stored = deps.promptWords(messages[row] as HermesSessionMessage);
      if (words && stored && words !== stored && !ordered(index, row)) {
        resolved[index] = ownBefore(index, row, words) ?? NOT_STORED;
      }
    });
    return resolved.map((row) => row ?? NOT_STORED);
  }

  function turnWindows(
    messages: HermesSessionMessage[],
    turns: LiveTurn[],
    mark?: FetchMark,
  ): TurnWindow[] {
    const rows = turnPrompts(messages, turns, mark);
    return rows.map((prompt) => {
      if (prompt < 0) return { start: messages.length, end: messages.length, prompt };
      let end = prompt + 1;
      while (end < messages.length && !deps.isPrompt(messages[end] as HermesSessionMessage)) {
        end += 1;
      }
      return { start: prompt + 1, end, prompt };
    });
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
    const live = turn.key ? liveReplyPieces(turn.frames) : [];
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
        turn.closed && turn.end === "clean"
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
      if (deps.isPrompt(message) && !deps.isPending(message)) return true;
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
   * word. A turn stopped, failed or ended unseen is held to neither: Hermes
   * will store nothing more for it, so what it stored is all there is. `mark`:
   * where the protocol stood when the transcript was fetched.
   */
  function coveredTurns(
    messages: HermesSessionMessage[],
    events: LiveHermesEvent[],
    mark?: FetchMark,
  ): CoveredTurn[] {
    const turns = liveTurns(events);
    const windows = turnWindows(messages, turns, mark);
    return turns.map((turn, index) => {
      const window = windows[index] as TurnWindow;
      const opens = Boolean(turn.key);
      const clean = turn.closed && turn.end === "clean";
      const relaxed = turn.closed && !clean;
      const prompt = messages[window.prompt];
      const promptId = prompt && !deps.isPending(prompt) ? prompt.id : undefined;
      const laterStored = window.prompt >= 0 && storedPromptFrom(messages, window.end);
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
      const storedEnded = deps.completedTurn(
        window.prompt >= 0 ? messages.slice(0, window.end) : messages,
      );
      const result = {
        turn,
        opens,
        clean,
        laterStored,
        replyStored,
        storedEnded,
        promptId,
      };
      if (window.prompt < 0 && live.length) return { ...result, covered: false };
      let lastRow = -1;
      for (const [pieceIndex, piece] of live.entries()) {
        const stored = pairs.get(pieceIndex);
        if (!stored) return { ...result, covered: false };
        if (piece.verbatim !== undefined) {
          const holds =
            relaxed || collapsed(stored.verbatim ?? "").startsWith(collapsed(piece.verbatim));
          if (!holds) return { ...result, covered: false };
          lastRow = Math.max(lastRow, stored.row);
        }
      }
      if (lastRow < 0 || relaxed) return { ...result, covered: true };
      // The turn's own stored rows must end it (an empty reply is a row too).
      return { ...result, covered: deps.completedTurn(messages.slice(0, window.end)) };
    });
  }

  /** Whether the buffer ends on a turn that has not ended. */
  function turnRunning(events: LiveHermesEvent[]) {
    const last = liveTurns(events)
      .filter((turn) => turn.key)
      .at(-1);
    return Boolean(last && !last.closed);
  }

  return {
    liveTurns,
    liveReplyPieces,
    coveredTurns,
    turnRunning,
    liveTurnView,
  };
}
