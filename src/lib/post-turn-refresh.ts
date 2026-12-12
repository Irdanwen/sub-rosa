import {
  currentTurnLiveErrors,
  hermesMessagesShowCompletedTurn,
  type LiveHermesEvent,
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

/**
 * What a session's live buffer keeps once its stored transcript (stored plus
 * pending messages) has been fetched. The buffer is dropped only when the
 * stored turn is over and holds everything the frames showed; a stored reply
 * that does not contain the streamed one never replaces it. Before that, the
 * stored rows the frames already show are left out of the render instead
 * (see `buildHermesSessionChatTurns`). Dropping on "an assistant row exists"
 * erased the streaming answer at every poll of a tool-using turn, and after
 * the turn left the mid-turn commentary where the answer had been.
 * The current turn's error frames are kept: Hermes never stores a failure.
 */
export function settleLiveFrames(
  frames: LiveHermesEvent[],
  stored: HermesSessionMessage[],
): { frames: LiveHermesEvent[]; settled: boolean } {
  if (!hermesMessagesShowCompletedTurn(stored) || !storedTurnCoversLive(stored, frames)) {
    return { frames, settled: false };
  }
  return { frames: currentTurnLiveErrors(frames, stored), settled: true };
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
