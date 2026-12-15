import {
  coveredTurns,
  currentTurnLiveErrors,
  type LiveHermesEvent,
  liveReplyPieces,
} from "./agent-chat-runtime";
import type { FetchMark } from "./live-turn-overlap";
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
 * over and its stored rows hold everything they showed (`coveredTurns`); a
 * stored reply that does not contain the streamed one never replaces it, and a
 * turn still running (its reply, a pending approval or question) is never
 * touched. Until then the render leaves out the stored rows the frames already
 * show (`buildHermesSessionChatTurns`). Dropping the buffer on "an assistant
 * row exists" erased the answer at every poll of a tool-using turn, and after
 * the turn left the mid-turn commentary where the answer had been.
 *
 * `mark` says where the protocol stood when the transcript was fetched. Hermes
 * stores a turn's rows before its terminal frame, so a turn that ended before
 * the fetch has all its rows in it. Two such turns go even uncovered:
 * - one ended unseen (the runtime reported it over, or a reconnection found
 *   another turn): frames went missing, its stored copy is the whole turn;
 * - one of an earlier connection whose prompt the app never placed: the
 *   transcript fetched since holds it, and nothing else can.
 * Both need the stored rows to end the turn.
 * Once a later prompt exists, a finished turn whose copy only lost spaces, or
 * that died mid-loop, goes too: kept, it would render below that prompt. A
 * dropped turn's current error frames are kept: Hermes never stores a failure.
 * What the transcript says of a kept turn's prompt is written on its frames.
 * `settled` is true once nothing in the buffer still waits for its stored copy
 * (the post-turn series stops there).
 */
export function settleLiveFrames(
  frames: LiveHermesEvent[],
  stored: HermesSessionMessage[],
  mark?: FetchMark,
  options: { bind?: boolean } = {},
): { frames: LiveHermesEvent[]; settled: boolean } {
  const kept: LiveHermesEvent[] = [];
  let settled = true;
  let changed = false;
  for (const { turn, opens, covered, laterStored, storedEnded, promptId } of coveredTurns(
    stored,
    frames,
    mark,
  )) {
    const endedBefore = Boolean(mark && turn.endSeq !== undefined && turn.endSeq <= mark.seq);
    const earlierConnection = Boolean(mark && (turn.endEpoch ?? 0) < mark.epoch);
    const over =
      turn.closed &&
      (covered ||
        laterStored ||
        (endedBefore && storedEnded && turn.end === "unseen") ||
        (endedBefore && storedEnded && !promptId && earlierConnection));
    if (!opens || over) {
      const errors = turn.frames.filter(
        (frame) => currentTurnLiveErrors([frame], stored).length > 0,
      );
      if (errors.length !== turn.frames.length) changed = true;
      kept.push(...errors);
      continue;
    }
    if (promptId && turn.prompt !== promptId && options.bind !== false) {
      changed = true;
      kept.push(
        ...turn.frames.map((frame) => (frame.turn ? { ...frame, prompt: promptId } : frame)),
      );
    } else {
      kept.push(...turn.frames);
    }
    if (liveReplyPieces(turn.frames).length) settled = false;
  }
  return { frames: changed ? kept : frames, settled };
}

/**
 * The live frames a session keeps when the person sends a new prompt (or a
 * steer). A finished turn's frames go once its reply is stored word for word;
 * a finished turn whose reply is not yet stays, or a follow-up sent right
 * after a reply would erase that reply until Hermes stores it. It goes at the
 * next refresh that finds it stored, or once a later prompt is stored; so
 * does a turn that ended unseen (Hermes went on, and stored it). A stopped or
 * failed turn's last words are never stored, so they are not waited for. Errors go, as a send always did (a rejected send puts them
 * back). A turn still running keeps its frames. `waitForReply: false` (a
 * rewrite) waits for no reply.
 */
export function liveFramesForNewPrompt(
  frames: LiveHermesEvent[],
  stored: HermesSessionMessage[],
  options: { turnInProgress: boolean; waitForReply?: boolean },
): LiveHermesEvent[] {
  const turns = frames.length ? coveredTurns(stored, frames) : [];
  const last = turns.filter(({ opens }) => opens).at(-1)?.turn;
  const running = last?.closed === false ? last : undefined;
  const kept: LiveHermesEvent[] = [];
  for (const { turn, clean, replyStored } of turns) {
    if (turn === running) {
      if (options.turnInProgress) kept.push(...turn.frames);
      continue;
    }
    // Only a reply that ended normally (or unseen: Hermes went on and stored
    // it) is still to be stored; a stopped or failed turn's last words never
    // will be.
    const stored = clean || turn.end === "unseen" || turn.end === "idle";
    if (turn.closed && stored && !replyStored && options.waitForReply !== false) {
      kept.push(...turn.frames);
    }
  }
  return kept.length === frames.length ? frames : kept;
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
