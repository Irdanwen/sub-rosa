import {
  appendLiveHermesEvent,
  isTerminalHermesEvent,
  type LiveHermesEvent,
  promptWords as wordsOf,
  turnRunning,
} from "./agent-chat-runtime";
import { liveFramesForNewPrompt } from "./post-turn-refresh";
import type { HermesSessionMessage } from "./tauri";

// Which turn a live frame belongs to, from the gateway's protocol alone
// (Hermes 0.19, `tui_gateway/server.py`, read in the runtime this app ships):
// - frames carry no turn id, but on one connection they come in order, and
//   every turn opens with `message.start` and ends with `message.complete` or
//   `error`. A goal continuation or a finished background job opens with two
//   `message.start` in a row (the caller's, then `_run_prompt_submit`'s);
// - a turn's identity is `(connection epoch, number of its message.start)`:
//   `E:n`, and `E:0` for the turn that was already running when the epoch
//   began. The epoch changes when the app reconnects;
// - after a reconnection, `session.resume` answers `running` and `inflight`
//   (`{user, assistant, streaming}`, the running turn's prompt and everything
//   it streamed so far, `_inflight_snapshot`), `message_count`, and `queued`
//   (a prompt accepted while the turn runs). It binds the session to the new
//   socket and reads `inflight` in one step, then answers: what the turn
//   streams meanwhile reaches the new socket AHEAD of the answer, and is not
//   in it. The app holds those frames until the answer, then plays them in
//   the new epoch (use-session-stream.ts, `holdFrames`);
// - a subagent's frames (`subagent.*`) report work that may outlive its turn:
//   they belong to no turn. Hermes sends them on the parent's session id
//   (l. 4231); only its mirror of the child's own frames (`message.start`,
//   `reasoning.delta`..., l. 4287) goes on the child's id, which the
//   listener's session filter leaves out;
// - Hermes writes a turn's prompt before its first model call
//   (`turn_context.py`, "persist the inbound user turn before the first LLM
//   call"), so every frame of a turn after `message.start` means its prompt is
//   stored; and a turn's last row is stored before its terminal frame.
//
// What the protocol does not say, and how the ledger reads it:
// - `inflight.user` is the text submitted to Hermes (with any context block
//   the send path appends), not the words shown: prompts are compared on
//   their visible words, and one holding the other counts as the same;
// - a goal's continuation prompt is the same words every turn: words alone
//   never tell two goal turns apart, the text streamed does;
// - Hermes opens the text after a tool step with a paragraph break
//   (`_stream_needs_break`), but the model writes paragraph breaks too: a
//   break is read as a possible step boundary only to choose what to show,
//   never to decide a turn's identity;
// - `running` stays true after a turn's end while the gateway judges a goal
//   or names the session (`inflight` is cleared before `message.complete`):
//   a resume with no `inflight` runs no turn;
// - `_stream` adds a delta to `inflight` under the session lock, then sends
//   it outside the lock: a resume that takes the lock between the two has
//   the delta in `inflight` and receives it as a frame too. The window is a
//   few instructions wide; the delta then shows twice until the turn's
//   `message.complete` seals its text. Not guarded: the text alone cannot
//   tell that repeat from the model saying the same thing twice;
// - `message_count` moves only when a turn ends well (a failed turn leaves
//   it, `/personality` mid-turn adds one, which this reads as another turn).
//
// A frame outside an open turn is never guessed into one. In this order:
// - `message.start` opens a turn (a second one before any content is the same
//   turn);
// - a frame of a turn proper after the app ended the latest turn because the
//   runtime reported it idle, on this connection, is played in that turn (it
//   proves the turn went on; no `message.start` can have been missed);
// - one after a prompt this app submitted opens that prompt's turn (its
//   `message.start` did not reach the listener);
// - one at the start of an epoch whose resume did not say "idle", with no turn
//   seen on it yet, opens the turn running when the app reconnected (`E:0`);
// - anywhere else it is ignored: after the turn's own terminal frame it can
//   only be a replay, after Stop (on this connection, until the next
//   `message.start`, even once a prompt is sent) it is the stopped turn's,
//   and after a resume that found the stopped turn winding down, too;
// - a terminal frame outside an open turn ends the latest turn when the app
//   ended it as idle on this connection (it is that turn's own end, in place
//   of the app's); otherwise it is ignored (the end of a turn already over),
//   except `error`, kept as a failure of its own;
// - a subagent's frame, or one that is not a turn's (`session.info`,
//   `status.update`), is kept with no turn.

/** The status of the end the app records for a turn whose terminal frame it
 * cannot receive: the runtime reported it over (or a later turn started, or a
 * reconnection found another), so it ended unseen. */
export const UNSEEN_END = "unseen";
/** The status Hermes gives a turn the person stopped; the app records it
 * itself, since its listener goes before the frame can come. */
export const STOPPED_END = "interrupted";
/** The status of the end the app records when the runtime reports the session
 * idle while a turn is open (the poll): a later frame of the turn takes it back. */
export const IDLE_END = "idle";

/** A session's turn ledger: what the protocol has said so far. */
export type TurnLedger = {
  /** Connection epoch: one more at each reconnection. */
  epoch: number;
  /** Turns opened by `message.start` in this epoch. */
  starts: number;
  /** Frames received for the session (the order of the protocol). */
  seq: number;
  /** The open turn's key, if a turn is open. */
  open?: string;
  /** Whether the open turn has shown anything since it opened. */
  openHasContent?: boolean;
  /** The latest turn and how it ended: by its own frame, by Stop, or unseen. */
  last?: string;
  lastEnd?: "protocol" | "stopped" | "runtime" | "resync";
  lastEndEpoch?: number;
  /** The resume that began this epoch said no turn runs (or only the stopped
   * one, winding down). */
  idleAtEpochStart?: boolean;
  /** A turn has been seen on this epoch (opened, or gone on into it). */
  epochTurn?: boolean;
  /** A prompt this app submitted that no turn has started on yet. */
  /** `submitted`: what the app submitted for it, when more than the turn's
   * words (a folder's command expanded to its template). */
  sent?: { id: string; text: string; submitted?: string };
  /** The prompt this app submitted for the latest turn, written on each of its
   * frames (they may leave the buffer, the turn's prompt must not). */
  lastPrompt?: { id: string; text: string; submitted?: string };
  /** The last resume's `message_count`, and the turn ends seen since. */
  base?: { messageCount: number; endsSince: number };
};

/** Where the protocol stood when a transcript fetch was issued. */
export type FrameMark = {
  seq: number;
  epoch: number;
  /** Taken while the session's frames waited for a resume: the wait, and
   * how many frames it held then (use-session-stream.ts resolves it). */
  hold?: { id: number; count: number };
};

/** What `session.resume` answers about a live session (`_live_session_payload`). */
export type ResumePayload = {
  running?: boolean;
  message_count?: number;
  inflight?: { user?: string; assistant?: string; streaming?: boolean } | null;
  /** The prompt accepted while a turn ran, waiting for it to end. */
  queued?: { user?: string } | null;
};

export function turnKey(epoch: number, n: number) {
  return `${epoch}:${n}`;
}

const TURN_FRAME = /^(message|thinking|reasoning|tool|approval|clarify|sudo|secret)\./;

/** A frame of a turn proper: what the model says or does, and what it asks. */
export function isTurnFrame(type: string) {
  return TURN_FRAME.test(type);
}

/** The end the app records for a turn, on the epoch the turn was last seen
 * in (`epoch`): it did not go on into a newer connection. */
function ended(
  frames: LiveHermesEvent[],
  key: string,
  status: string,
  ledger: TurnLedger,
  epoch = ledger.epoch,
) {
  const prompt =
    key === ledger.last && ledger.lastPrompt
      ? { prompt: ledger.lastPrompt.id, promptText: ledger.lastPrompt.text }
      : {};
  return appendLiveHermesEvent(frames, {
    type: "message.complete",
    session_id: "",
    payload: { status },
    receivedAt: new Date().toISOString(),
    turn: key,
    epoch,
    seq: ledger.seq,
    ...prompt,
  });
}

/** Builds a ledger from frames carried over from a previous mount. */
export function ledgerFromFrames(frames: LiveHermesEvent[]): TurnLedger {
  const ledger: TurnLedger = { epoch: 0, starts: 0, seq: 0 };
  for (const frame of frames) {
    ledger.seq = Math.max(ledger.seq, frame.seq ?? 0);
    if (frame.epoch !== undefined && frame.epoch > ledger.epoch) {
      ledger.epoch = frame.epoch;
      ledger.starts = 0;
    }
    if (!frame.turn) continue;
    const [epoch, n] = frame.turn.split(":").map(Number);
    if (epoch === ledger.epoch && n !== undefined) ledger.starts = Math.max(ledger.starts, n);
    ledger.last = frame.turn;
    if (frame.epoch === ledger.epoch) ledger.epochTurn = true;
    if (isTerminalHermesEvent(frame.type)) {
      ledger.open = undefined;
      ledger.lastEnd = "protocol";
    } else {
      ledger.open = frame.turn;
      ledger.openHasContent = frame.type !== "message.start";
    }
  }
  return ledger;
}

/** What a gateway frame does to a session's live frames. */
export type FrameOutcome = {
  ledger: TurnLedger;
  frames: LiveHermesEvent[];
  /** A turn the gateway started on its own dropped what finished turns left:
   * fetch the transcript, keeping the live frames. */
  refreshKeeping: boolean;
  /** A turn ended unseen (a new one started): fetch so it settles. */
  refreshSettling: boolean;
};

/**
 * Takes one frame from the gateway into the session's frames, tagged with its
 * turn (`turn`), its epoch and its place in the protocol (`seq`). `working`:
 * the app has the session working or waiting on the person (a `message.start`
 * otherwise opens a turn the gateway started on its own).
 */
export function ledgerOnFrame(
  ledger: TurnLedger,
  frames: LiveHermesEvent[],
  event: LiveHermesEvent,
  context: { working: boolean; stored: HermesSessionMessage[] },
): FrameOutcome {
  const next: TurnLedger = { ...ledger, seq: ledger.seq + 1 };
  const frame: LiveHermesEvent = { ...event, epoch: next.epoch, seq: next.seq };
  const none = { ledger: next, frames, refreshKeeping: false, refreshSettling: false };
  const own = (key: string): Partial<LiveHermesEvent> =>
    key === next.last && next.lastPrompt
      ? { turn: key, prompt: next.lastPrompt.id, promptText: next.lastPrompt.text }
      : { turn: key };
  const join = (key: string) => ({
    ...none,
    frames: appendLiveHermesEvent(none.frames, { ...frame, ...own(key) }),
  });

  if (event.type === "message.start") {
    if (next.open && !next.openHasContent) return join(next.open);
    let kept = frames;
    let refreshKeeping = false;
    let refreshSettling = false;
    if (!context.working) {
      // A turn the gateway starts on its own: what finished turns left goes,
      // as at a send (liveFramesForNewPrompt), and their copy is fetched.
      const dropped = liveFramesForNewPrompt(kept, context.stored, { turnInProgress: true });
      refreshKeeping = dropped !== kept;
      kept = dropped;
    }
    if (next.open) {
      // A new turn means the one open is over, though its end never came.
      kept = ended(kept, next.open, UNSEEN_END, next);
      if (next.base) next.base = { ...next.base, endsSince: next.base.endsSince + 1 };
      refreshSettling = true;
    }
    next.starts += 1;
    const key = turnKey(next.epoch, next.starts);
    const sent = next.sent;
    next.sent = undefined;
    next.open = key;
    next.openHasContent = false;
    next.last = key;
    next.lastPrompt = sent;
    next.lastEnd = undefined;
    next.idleAtEpochStart = false;
    next.epochTurn = true;
    return {
      ledger: next,
      frames: appendLiveHermesEvent(kept, { ...frame, ...own(key) }),
      refreshKeeping,
      refreshSettling,
    };
  }

  if (event.type.startsWith("subagent.")) {
    return { ...none, frames: appendLiveHermesEvent(frames, frame) };
  }

  if (isTerminalHermesEvent(event.type)) {
    if (next.open) {
      const key = next.open;
      next.open = undefined;
      next.lastEnd = "protocol";
      next.lastEndEpoch = next.epoch;
      if (next.base) next.base = { ...next.base, endsSince: next.base.endsSince + 1 };
      return join(key);
    }
    // The turn's own end, after the app ended it because the runtime
    // reported it idle on this connection: it replaces the app's.
    if (next.last && next.lastEnd === "runtime" && next.lastEndEpoch === next.epoch) {
      const key = next.last;
      const at = findLastIndex(
        frames,
        (candidate) => candidate.turn === key && isTerminalHermesEvent(candidate.type),
      );
      if (at >= 0) {
        next.lastEnd = "protocol";
        if (next.base) next.base = { ...next.base, endsSince: next.base.endsSince + 1 };
        const replaced = [...frames.slice(0, at), ...frames.slice(at + 1)];
        return { ...none, frames: appendLiveHermesEvent(replaced, { ...frame, ...own(key) }) };
      }
    }
    // A failure is kept even outside a turn (it is the only record of one);
    // another end of a turn already over is not.
    if (event.type === "error") return { ...none, frames: appendLiveHermesEvent(frames, frame) };
    return none;
  }

  if (!isTurnFrame(event.type)) {
    return { ...none, frames: appendLiveHermesEvent(frames, frame) };
  }

  if (next.open) {
    next.openHasContent = true;
    return join(next.open);
  }
  // The app ended the latest turn because the runtime reported it idle, on
  // this connection: the frame proves it went on.
  if (next.last && next.lastEnd === "runtime" && next.lastEndEpoch === next.epoch) {
    const key = next.last;
    const at = findLastIndex(
      frames,
      (candidate) => candidate.turn === key && isTerminalHermesEvent(candidate.type),
    );
    const reopened = at < 0 ? frames : [...frames.slice(0, at), ...frames.slice(at + 1)];
    next.open = key;
    next.openHasContent = true;
    next.lastEnd = undefined;
    return { ...none, frames: appendLiveHermesEvent(reopened, { ...frame, ...own(key) }) };
  }
  // The person stopped the latest turn on this connection: what it still
  // sends before the next `message.start` is that turn's, and not shown.
  if (next.lastEnd === "stopped" && next.lastEndEpoch === next.epoch) return none;
  // The prompt this app submitted runs (its `message.start` did not reach
  // this listener): the frame opens that turn.
  if (next.sent) {
    next.starts += 1;
    const key = turnKey(next.epoch, next.starts);
    next.lastPrompt = next.sent;
    next.sent = undefined;
    next.open = key;
    next.openHasContent = true;
    next.last = key;
    next.lastEnd = undefined;
    next.idleAtEpochStart = false;
    next.epochTurn = true;
    return join(key);
  }
  // The turn running when this epoch began (none was announced on it).
  if (!next.epochTurn && !next.idleAtEpochStart) {
    const key = turnKey(next.epoch, 0);
    next.open = key;
    next.openHasContent = true;
    next.last = key;
    next.lastPrompt = undefined;
    next.lastEnd = undefined;
    next.epochTurn = true;
    return join(key);
  }
  return none;
}

/** The app ends the open turn itself: the person stopped it (`stopped`), or the
 * runtime reported the session idle without its terminal frame (`runtime`).
 * Returns null when no turn is open. */
export function ledgerEnd(
  ledger: TurnLedger,
  frames: LiveHermesEvent[],
  why: "stopped" | "runtime",
): { ledger: TurnLedger; frames: LiveHermesEvent[] } | null {
  if (!ledger.open || !turnRunning(frames)) {
    return ledger.open ? { ledger: { ...ledger, open: undefined }, frames } : null;
  }
  const next: TurnLedger = {
    ...ledger,
    seq: ledger.seq + 1,
    open: undefined,
    lastEnd: why,
    lastEndEpoch: ledger.epoch,
  };
  return {
    ledger: next,
    frames: ended(frames, ledger.open, why === "stopped" ? STOPPED_END : IDLE_END, next),
  };
}

/** The app submits a prompt: the next turn to start runs it (Hermes runs a
 * queued prompt before any turn of its own). `null`: the submit was rejected,
 * no turn will run it. */
export function ledgerSend(
  ledger: TurnLedger,
  sent: { id: string; text: string; submitted?: string } | null,
): TurnLedger {
  return { ...ledger, sent: sent ?? undefined };
}

/** What Hermes was given for a sent prompt: `inflight.user` and `queued.user`
 * read it. */
function sentText(sent: { text: string; submitted?: string }) {
  return sent.submitted ?? sent.text;
}

/** Whether two prompts are the same, on their words as `promptWords` gives
 * them (`inflight.user` holds the submitted text, with any context block the
 * send path appends), the words guard's one function. */
function samePrompt(a: string, b: string) {
  // What the canonical words leave of scaffolding: one may still hold the other.
  const left = wordsOf(a);
  const right = wordsOf(b);
  if (!left || !right) return true;
  return left === right || left.includes(right) || right.includes(left);
}

function deltaText(frame: LiveHermesEvent) {
  const payload = frame.payload as Record<string, unknown> | undefined;
  const text = payload?.text ?? payload?.delta ?? payload?.content;
  return typeof text === "string" ? text : "";
}

function promptTextOf(message: HermesSessionMessage) {
  const content = message.content ?? message.text;
  return typeof content === "string" ? content : "";
}

function squashed(text: string) {
  return text.replace(/\s+/g, "");
}

function findLastIndex<T>(list: T[], test: (item: T) => boolean) {
  for (let index = list.length - 1; index >= 0; index -= 1) {
    if (test(list[index] as T)) return index;
  }
  return -1;
}

/**
 * A new connection, and what `session.resume` said on it (`null` when the
 * resume failed, or did not say whether a turn runs). The open turn goes on into the new epoch when the runtime
 * still runs it, and the text it streamed while the socket was down is taken
 * from `inflight.assistant`; it ended unseen when the runtime is idle or runs
 * another turn.
 *
 * Whether the running turn is the open one: when no turn ended since the last
 * resume, an unchanged `message_count` says it is (Hermes adds a turn to its
 * history when the turn ends) and a changed one that it is not. Otherwise its
 * prompt, when the app knows it (`inflight.user` is the running turn's), and
 * the text: everything the open turn streamed must open `inflight.assistant`
 * (or be in it, when the buffer no longer holds the turn's start). A turn
 * that streamed no text is read as the one running only when it ran a prompt
 * this app submitted, with the same words: otherwise nothing tells it from
 * another (a goal's turns all run the same prompt), and taking another turn
 * for it would draw that turn under the wrong prompt.
 * `stored`: the transcript the app holds, where a turn's prompt row is.
 *
 * The missed text is given back only when the buffer still holds the whole
 * turn. Hermes opens the text after a tool step with a paragraph break
 * (`_stream_needs_break`): a missed text without one stayed in the step the
 * app last saw and runs on from it; past one, only the current step's text is
 * given back, as a text of its own (the steps between are the stored copy's).
 * A turn found running that is not the open one opens the epoch (`E:0`), with
 * its current step's text and the prompt `inflight.user` names.
 */
export function ledgerResync(
  ledger: TurnLedger,
  frames: LiveHermesEvent[],
  resumed: ResumePayload | null,
  stored: HermesSessionMessage[] = [],
): { ledger: TurnLedger; frames: LiveHermesEvent[] } {
  const next: TurnLedger = {
    ...ledger,
    epoch: ledger.epoch + 1,
    starts: 0,
    seq: ledger.seq + 1,
    idleAtEpochStart: false,
    epochTurn: false,
    sent: undefined,
  };
  // A resume that says nothing of the turn (an older runtime) is no answer.
  if (!resumed || typeof resumed.running !== "boolean") return { ledger: next, frames };
  const base = ledger.base;
  next.base =
    typeof resumed.message_count === "number"
      ? { messageCount: resumed.message_count, endsSince: 0 }
      : undefined;
  // The prompt this app submitted still waits behind the running turn
  // (`queued`): no turn has run it yet, so the next one will.
  const waiting = resumed.queued?.user;
  if (ledger.sent && waiting?.trim() && samePrompt(sentText(ledger.sent), waiting)) {
    next.sent = ledger.sent;
  }
  const open = ledger.open;
  // `running` with no `inflight` is the gateway's after-turn (a goal's judge,
  // the title): no turn runs.
  const runs = resumed.running && Boolean(resumed.inflight);
  if (!runs) {
    next.idleAtEpochStart = true;
    if (!open) return { ledger: next, frames };
    next.open = undefined;
    next.lastEnd = "resync";
    return { ledger: next, frames: ended(frames, open, UNSEEN_END, next, ledger.epoch) };
  }
  let reopened = frames;
  // The latest turn, when no turn is open: the poll may have ended it too
  // early, or the person stopped it and it is winding down.
  let candidate = open;
  if (!candidate && ledger.last && (ledger.lastEnd === "runtime" || ledger.lastEnd === "stopped")) {
    candidate = ledger.last;
  }
  const inflight = resumed.inflight?.assistant ?? "";
  const runningWords = resumed.inflight?.user;
  const own = candidate ? reopened.filter((frame) => frame.turn === candidate) : [];
  const streamed = own
    .filter((frame) => frame.type === "message.delta")
    .map(deltaText)
    .join("");
  const promptId = own.find((frame) => frame.prompt)?.prompt;
  const promptRow = promptId ? stored.find((message) => message.id === promptId) : undefined;
  const promptWords =
    own.find((frame) => frame.promptText)?.promptText ??
    (candidate === ledger.last ? ledger.lastPrompt?.text : undefined) ??
    (promptRow ? promptTextOf(promptRow) : undefined);
  // Only a turn whose frames are all still held (its `message.start` with
  // them) knows what it streamed from its start; of one the buffer let go of
  // in part, what it still holds must be in `inflight.assistant`.
  const whole = own.some((frame) => frame.type === "message.start");
  const sameText = whole
    ? squashed(inflight).startsWith(squashed(streamed))
    : squashed(inflight).includes(squashed(streamed));
  // The open turn runs what this app submitted for it, which `inflight.user`
  // reads (a folder's command is submitted as its template).
  const submitted = candidate === ledger.last ? ledger.lastPrompt?.submitted : undefined;
  const samePromptWords =
    promptWords === undefined ||
    !runningWords ||
    samePrompt(promptWords, runningWords) ||
    (submitted !== undefined && samePrompt(submitted, runningWords));
  const same =
    candidate !== undefined &&
    samePromptWords &&
    (base && base.endsSince === 0 && typeof resumed.message_count === "number"
      ? // The count of stored messages moves only when a turn ends well: the
        // same count, the same turn, whatever the text (a resume may have
        // given back only part of it), unless it failed meanwhile and another
        // prompt runs (its words then betray it).
        resumed.message_count === base.messageCount
      : // A turn that showed no text gives nothing to go on with but its
        // prompt, and only a prompt this app submitted tells two turns apart
        // (a goal's turns all run the same one).
        (Boolean(streamed.trim()) || (candidate === ledger.last && Boolean(ledger.lastPrompt))) &&
        sameText);
  if (same && !open && ledger.lastEnd === "stopped") {
    // The stopped turn is winding down: what it still sends is not shown.
    next.idleAtEpochStart = true;
    return { ledger: next, frames };
  }
  if (same && !open && candidate) {
    // The poll ended it too early: it goes on.
    const key = candidate;
    const at = findLastIndex(
      frames,
      (frame) => frame.turn === key && isTerminalHermesEvent(frame.type),
    );
    if (at >= 0) reopened = [...frames.slice(0, at), ...frames.slice(at + 1)];
  }
  const seed = (key: string, text: string, extra: Partial<LiveHermesEvent>) =>
    text.trim()
      ? (list: LiveHermesEvent[]) =>
          appendLiveHermesEvent(list, {
            type: "message.delta",
            session_id: "",
            payload: { text, resumed: true },
            receivedAt: new Date().toISOString(),
            turn: key,
            epoch: next.epoch,
            seq: next.seq,
            ...extra,
          })
      : (list: LiveHermesEvent[]) => list;
  next.epochTurn = true;
  if (!same) {
    // Another turn runs, the one this epoch opens on (`E:0`): it shows the
    // text of the step it is in (after its last paragraph break), and runs
    // the prompt `inflight.user` names.
    let kept = frames;
    if (open) {
      next.lastEnd = "resync";
      kept = ended(frames, open, UNSEEN_END, next, ledger.epoch);
    }
    const key = turnKey(next.epoch, 0);
    const step = inflight.includes("\n\n")
      ? inflight.slice(inflight.lastIndexOf("\n\n") + 2)
      : inflight;
    // As submitted (`inflight.user`): the words guard reads them through
    // `promptWords`, as it reads what this app sent.
    const words = runningWords?.trim() ?? "";
    // The open turn showed no text and runs the same words: it may be this
    // very turn, whose current step the stored copy may already hold. The
    // step's text is then not given back (it would be drawn twice).
    const maybeSame = candidate !== undefined && !streamed.trim() && samePromptWords;
    const shown = maybeSame ? "" : step;
    // The prompt this app submitted runs (prompt.submit makes the session
    // run before the turn's `message.start`), unless it waits queued.
    const runsSent =
      ledger.sent !== undefined &&
      Boolean(words) &&
      samePrompt(sentText(ledger.sent), words) &&
      next.sent === undefined;
    next.open = key;
    // A turn that has shown nothing yet: its next `message.start` is its own.
    next.openHasContent = Boolean(shown.trim());
    next.last = key;
    next.lastPrompt = runsSent ? ledger.sent : undefined;
    next.lastEnd = undefined;
    const bound = runsSent && ledger.sent ? { prompt: ledger.sent.id } : {};
    return {
      ledger: next,
      frames: seed(key, shown, words ? { promptText: words, ...bound } : bound)(kept),
    };
  }
  const key = candidate as string;
  next.open = key;
  next.openHasContent = true;
  next.lastEnd = undefined;
  const fromStart = whole && inflight.startsWith(streamed);
  // Of a turn the buffer let go of in part, what it holds can still end
  // `inflight`: then nothing after it was missed.
  const upToDate = !fromStart && Boolean(streamed.trim()) && inflight.endsWith(streamed);
  if (!fromStart && !upToDate) return { ledger: next, frames: reopened };
  let missed = fromStart ? inflight.slice(streamed.length) : "";
  if (own.at(-1)?.type.startsWith("tool.") && missed.startsWith("\n\n")) missed = missed.slice(2);
  const prompt =
    key === next.last && next.lastPrompt
      ? { prompt: next.lastPrompt.id, promptText: next.lastPrompt.text }
      : {};
  // Nothing missed (a brief drop, or the Mac asleep with Hermes): the turn
  // goes on as if the socket had stayed up, its text in the same block
  // (`continuous`). A tool step with no text may still have gone unseen: the
  // first text after it then opens on a paragraph break, and starts a block
  // of its own (agent-chat-runtime.ts, `stepMaybeMissed`).
  if (!missed.trim()) {
    return {
      ledger: next,
      frames: appendLiveHermesEvent(reopened, {
        type: "message.delta",
        session_id: "",
        payload: { text: missed, inflight: true, continuous: true },
        receivedAt: new Date().toISOString(),
        turn: key,
        epoch: next.epoch,
        seq: next.seq,
        ...prompt,
      }),
    };
  }
  // Within the step the app last saw, the missed text runs on from it; past
  // a paragraph break, only what follows the last one is given back, as a
  // text of its own (a step between is the stored copy's to show; a
  // paragraph of the model's comes back whole with the turn's final text).
  if (!missed.includes("\n\n")) {
    return {
      ledger: next,
      frames: seed(key, missed, {
        ...prompt,
        payload: { text: missed, inflight: true, resumed: true },
      })(reopened),
    };
  }
  const step = missed.slice(missed.lastIndexOf("\n\n") + 2);
  return { ledger: next, frames: seed(key, step, prompt)(reopened) };
}
