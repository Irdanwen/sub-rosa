import {
  appendLiveHermesEvent,
  coveredTurns,
  isTerminalHermesEvent,
  promptBeforeChainedTurn,
  resolveCut,
  turnRunning,
  currentTurnLiveErrors,
  type LiveHermesEvent,
  liveReplyPieces,
} from "./agent-chat-runtime";
import { CHAINED_AFTER_PROMPT, ENDED_BY_APP, isPromptSent, PROMPT_SENT } from "./live-turn-overlap";
import type { HermesSessionMessage } from "./tauri";

/**
 * After a turn ends, the stored transcript has to catch up with the live frames
 * that showed it, and until it does those frames are the only copy of the
 * reply. One fetch shortly after the end was not enough: Hermes can still be
 * writing the turn when it lands, and a fetch that fails or comes back early
 * left the live copy in place, where the next send found it (it was rendered
 * under the new prompt, then twice once the stored copy arrived).
 *
 * So a finished turn gets a series of refreshes that stops as soon as one sees
 * the stored reply cover the live one. Hermes writes the final answer last,
 * after the tool steps it already stored, so the series runs on past the first
 * stored row; it is bounded (seven fetches over thirty seconds) because a
 * runtime that never stores the reply must not be polled forever. The live copy
 * then simply stays until the next send drops it.
 */
export const POST_TURN_REFRESH_DELAYS_MS = [300, 1000, 3000, 6000, 12_000, 20_000, 30_000] as const;

/**
 * What a session's live buffer keeps once its stored transcript (stored plus
 * pending messages) has been fetched. A turn's frames go only once the turn is
 * over (its terminal frame arrived) and its stored rows hold everything they
 * showed (`coveredTurns`); a stored reply that does not
 * contain the streamed one never replaces it, and a turn still running (its
 * reply, a pending approval or question) is never touched. Until then the
 * render leaves out the stored rows the frames already show
 * (`buildHermesSessionChatTurns`). Dropping the buffer on "an assistant row
 * exists" erased the answer at every poll of a tool-using turn, and after the
 * turn left the mid-turn commentary where the answer had been. Once a later
 * prompt exists, a finished turn whose copy only lost spaces, or that died
 * mid-loop, goes too: kept, it would render below that prompt. A dropped
 * turn's current error frames are kept: Hermes never stores a failure.
 * `settled` is true once nothing in the buffer still waits for its stored copy
 * (the post-turn series stops there).
 */
export function settleLiveFrames(
  buffered: LiveHermesEvent[],
  stored: HermesSessionMessage[],
): { frames: LiveHermesEvent[]; settled: boolean } {
  // Where the socket dropped, the transcript says whether the turn ended.
  const frames = resolveCut(buffered, stored);
  const kept: LiveHermesEvent[] = [];
  let settled = true;
  let turnKept = false;
  for (const { turn, opens, covered, laterStored } of coveredTurns(stored, frames)) {
    // Frames that open no turn (the `session.info` the gateway sends after
    // one) go with the turn they follow; a failure among them stays, and so
    // does the mark of a prompt sent after a turn still kept (it tells that
    // turn from the next one). A turn over once Hermes stored a later prompt
    // goes too: kept, it would render below that prompt, and Hermes will
    // store nothing more for it.
    if (!opens || (turn.closed && (covered || laterStored))) {
      kept.push(
        ...turn.frames.filter(
          (frame) =>
            (turnKept && isPromptSent(frame)) || currentTurnLiveErrors([frame], stored).length > 0,
        ),
      );
      continue;
    }
    kept.push(...turn.frames);
    turnKept = true;
    if (liveReplyPieces(turn.frames).length) settled = false;
  }
  return {
    frames: kept.length === buffered.length && frames === buffered ? buffered : kept,
    settled,
  };
}

/**
 * The live frames a session keeps when the person sends a new prompt (or a
 * steer). A finished turn's frames go once its reply is stored word for word;
 * a finished turn whose reply is not yet stays, or a follow-up sent right
 * after a reply would erase that reply until Hermes stores it. It renders
 * above the new prompt (a pending prompt is stamped on the frames' clock) and
 * goes at the next refresh that finds it stored, or once a later prompt is
 * stored. A stopped or failed turn's last words are never stored, so they are
 * not waited for. Errors go, as a send always did (a rejected send puts them
 * back). A turn still running keeps its frames. `promptSent` marks the send in the buffer
 * (`PROMPT_SENT`), after what it keeps; `waitForReply: false` (a rewrite)
 * waits for no reply.
 */
export function liveFramesForNewPrompt(
  frames: LiveHermesEvent[],
  stored: HermesSessionMessage[],
  options: { turnInProgress: boolean; waitForReply?: boolean; promptSent?: boolean },
): LiveHermesEvent[] {
  const turns = frames.length ? coveredTurns(stored, frames) : [];
  const last = turns.at(-1)?.turn;
  const running = last?.closed === false ? last : undefined;
  const kept: LiveHermesEvent[] = [];
  let waiting = false;
  for (const { turn, clean, replyStored } of turns) {
    if (turn === running) {
      if (options.turnInProgress) kept.push(...turn.frames);
      continue;
    }
    // Only a reply that ended normally is still to be stored; a stopped or
    // failed turn's last words never will be.
    if (turn.closed && clean && !replyStored && options.waitForReply !== false) {
      kept.push(...turn.frames);
      waiting = true;
      continue;
    }
    // The marks of prompts already sent after a turn that is kept.
    if (waiting) kept.push(...turn.frames.filter(isPromptSent));
  }
  // The mark matters only after a turn kept waiting for its stored copy.
  if (options.promptSent && waiting) {
    kept.push({
      type: PROMPT_SENT,
      session_id: "",
      payload: {},
      receivedAt: new Date().toISOString(),
    });
    return kept;
  }
  return kept.length === frames.length ? frames : kept;
}

/**
 * What a gateway frame does to a session's live buffer, as the stream hook
 * applies it (pure, so it is tested as it runs):
 * - a turn the gateway starts on its own (a `message.start` while the session
 *   is neither working nor waiting) drops what finished turns left, as a send
 *   does, and asks for a fetch that keeps the live frames (`refreshKeeping`);
 * - a turn that starts while the last one never ended (chained, or after a
 *   dropped socket) ends that one (`lost`, or `cut` across the drop) and asks
 *   for a fetch that settles it (`refreshSettling`);
 * - such a turn is marked as chained (`promptBeforeChainedTurn`): its prompt is
 *   not stored yet, and the rows before it are not its own;
 * - the cut is over at the next `message.start` or terminal frame.
 */
export function liveFramesOnGatewayFrame(
  frames: LiveHermesEvent[],
  event: LiveHermesEvent,
  stored: HermesSessionMessage[],
  session: { working: boolean; cut: boolean },
): {
  frames: LiveHermesEvent[];
  refreshKeeping: boolean;
  refreshSettling: boolean;
  cutOver: boolean;
} {
  let next = frames;
  let refreshKeeping = false;
  let refreshSettling = false;
  const starts = event.type === "message.start";
  const chained = starts && !session.working;
  const afterCut = starts && session.cut;
  if (chained) {
    const kept = liveFramesForNewPrompt(next, stored, { turnInProgress: true });
    refreshKeeping = kept !== next;
    next = kept;
  }
  if ((chained || afterCut) && turnRunning(next)) {
    next = appendLiveHermesEvent(next, {
      type: "message.complete",
      session_id: event.session_id,
      payload: { [ENDED_BY_APP]: afterCut ? "cut" : "lost" },
      receivedAt: event.receivedAt,
    });
    refreshSettling = true;
  }
  let joining = event;
  if (chained || afterCut) {
    const after = promptBeforeChainedTurn(stored, next);
    if (after) {
      joining = { ...event, payload: { ...(event.payload ?? {}), [CHAINED_AFTER_PROMPT]: after } };
    }
  }
  return {
    frames: appendLiveHermesEvent(next, joining),
    refreshKeeping,
    refreshSettling,
    cutOver: starts || isTerminalHermesEvent(event.type),
  };
}

export type PostTurnRefresher = {
  /** Start (or restart) the series for a session. */
  schedule(sessionId: string): void;
  /** Stop a session's series. */
  cancel(sessionId: string): void;
  /** Stop every series (unmount). */
  cancelAll(): void;
};

/**
 * `refresh` fetches the session and resolves true once the live frames are
 * settled (see {@link settleLiveFrames}). A rejection counts as not yet.
 */
export function createPostTurnRefresher(
  refresh: (sessionId: string) => Promise<boolean>,
  delays: readonly number[] = POST_TURN_REFRESH_DELAYS_MS,
): PostTurnRefresher {
  const series = new Map<string, { timers: number[]; done: boolean }>();

  const cancel = (sessionId: string) => {
    const current = series.get(sessionId);
    if (!current) return;
    current.done = true;
    for (const timer of current.timers) window.clearTimeout(timer);
    series.delete(sessionId);
  };

  return {
    schedule(sessionId) {
      cancel(sessionId);
      const current = { timers: [] as number[], done: false };
      series.set(sessionId, current);
      current.timers = delays.map((delay, index) =>
        window.setTimeout(() => {
          if (current.done) return;
          void refresh(sessionId)
            .catch(() => false)
            .then((caughtUp) => {
              if (current.done) return;
              if (caughtUp || index === delays.length - 1) {
                if (series.get(sessionId) === current) cancel(sessionId);
              }
            });
        }, delay),
      );
    },
    cancel,
    cancelAll() {
      for (const sessionId of [...series.keys()]) cancel(sessionId);
    },
  };
}
