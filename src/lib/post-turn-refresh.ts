import {
  currentTurnLiveErrors,
  isTerminalHermesEvent,
  type LiveHermesEvent,
  liveReplyPieces,
  storedTurnCoversLive,
} from "./agent-chat-runtime";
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

/** The buffer cut into turns: each closed by its terminal frame, the last one
 * open while its turn still runs. */
function liveTurns(frames: LiveHermesEvent[]) {
  const turns: { frames: LiveHermesEvent[]; closed: boolean }[] = [];
  let current: LiveHermesEvent[] = [];
  for (const frame of frames) {
    current.push(frame);
    if (isTerminalHermesEvent(frame.type)) {
      turns.push({ frames: current, closed: true });
      current = [];
    }
  }
  if (current.length) turns.push({ frames: current, closed: false });
  return turns;
}

/**
 * What a session's live buffer keeps once its stored transcript (stored plus
 * pending messages) has been fetched. A turn's frames go only once the turn is
 * over (its terminal frame arrived) and the stored copy holds everything they
 * showed (`storedTurnCoversLive`); a stored reply that does not contain the
 * streamed one never replaces it, and a turn still running (its reply, a
 * pending approval or question) is never touched. Until then the render leaves
 * out the stored rows the frames already show (`buildHermesSessionChatTurns`).
 * Dropping the buffer on "an assistant row exists" erased the answer at every
 * poll of a tool-using turn, and after the turn left the mid-turn commentary
 * where the answer had been. A dropped turn's current error frames are kept:
 * Hermes never stores a failure. `settled` is true once nothing in the buffer
 * still waits for its stored copy (the post-turn series stops there).
 */
export function settleLiveFrames(
  frames: LiveHermesEvent[],
  stored: HermesSessionMessage[],
): { frames: LiveHermesEvent[]; settled: boolean } {
  const kept: LiveHermesEvent[] = [];
  let settled = true;
  for (const turn of liveTurns(frames)) {
    if (turn.closed && storedTurnCoversLive(stored, turn.frames)) {
      kept.push(...currentTurnLiveErrors(turn.frames, stored));
      continue;
    }
    kept.push(...turn.frames);
    if (liveReplyPieces(turn.frames).length) settled = false;
  }
  return { frames: kept.length === frames.length ? frames : kept, settled };
}

/**
 * The live frames a session keeps when the person sends a new prompt (or a
 * steer). A finished turn's frames go once its stored copy covers them; the
 * latest finished turn whose copy has not arrived yet stays, or a follow-up
 * sent right after a reply would erase that reply until Hermes stores it. It
 * renders above the new prompt (a pending prompt is stamped on the frames'
 * clock) and goes at the next refresh that finds it stored, or at the next
 * send. Here a stored copy that only lost spaces, or a turn that died
 * mid-loop, counts as stored: kept live, it would render below the new turn
 * once that prompt is stored. Older turns go regardless, as a send always did,
 * and so do errors (a rejected send puts them back). A turn still running keeps
 * its frames.
 */
export function liveFramesForNewPrompt(
  frames: LiveHermesEvent[],
  stored: HermesSessionMessage[],
  options: { turnInProgress: boolean },
): LiveHermesEvent[] {
  if (!frames.length) return frames;
  const turns = liveTurns(frames);
  const finished = turns.filter((turn) => turn.closed).at(-1);
  const waiting =
    finished &&
    liveReplyPieces(finished.frames).length > 0 &&
    !storedTurnCoversLive(stored, finished.frames, { atSend: true })
      ? finished
      : undefined;
  const running = turns.at(-1)?.closed === false ? turns.at(-1) : undefined;
  const kept = [
    ...(waiting?.frames ?? []),
    ...(options.turnInProgress && running ? running.frames : []),
  ];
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
