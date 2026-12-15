/**
 * The live side of a Hermes session: the buffer of frames the transcript
 * renders before the runtime persists them, and the gateway subscription that
 * fills it.
 *
 * - `useLiveEventBuffer` holds the frames per session. The ref takes every
 *   frame at once; the render is published at most once per animation frame,
 *   so a streamed reply (ADR-0063 relays it token by token) stops re-rendering
 *   the surface per token. Anything but a streamed delta flushes.
 * - `useSessionStream` owns one subscription per session (ADR-0016: scoped to
 *   the session, not the turn), runs every frame through `classifyHermesEvent`
 *   into the shared stores, derives the session's activity from it, keeps the
 *   steer delivery guarantee, and recovers every subscription after a dropped
 *   socket. What a surface does when a turn ends is its own: it passes
 *   callbacks.
 */
import { codeTurnEnded } from "../code-mode";
import {
  answeredOnPhoneText,
  claimPhoneTurn,
  listenPhoneTurns,
  phoneMarkEvent,
  reportPhoneTurn,
  rememberAnsweredOnPhone,
  requestAnsweredOnPhone,
} from "../code/phone-approval";
import { useEffect, useMemo, useRef, useState } from "react";
import { dispatchAgentSessionStatus, repeatsLastAgentSessionStatus } from "../agent-events";
import {
  appendLiveHermesEvent,
  currentTurnLiveErrors,
  isTerminalHermesEvent,
  type LiveHermesEvent,
} from "../agent-chat-runtime";
import { sessionUnrestricted } from "../agent-session-modes";
import { createFrameBatcher } from "../frame-batch";
import { hermesActivityStore } from "../hermes-activity-store";
import { hermesArtifactStore } from "../hermes-artifact-store";
import { hermesBackgroundProcessStore } from "../hermes-background-processes";
import type { HermesGatewayClient, HermesGatewayEvent } from "../hermes-gateway";
import { pendingActionStore } from "../hermes-pending-actions";
import { hermesTraceBuffer } from "../hermes-trace-buffer";
import { unsupportedEventStore } from "../hermes-unsupported-events";
import { t } from "../i18n";
import type { HermesSessionMessage } from "../tauri";
import { classifyHermesEvent } from "./event-classifier";
import { hermesModeFor } from "./events";
import {
  type FrameMark,
  ledgerEnd,
  ledgerFromFrames,
  ledgerOnFrame,
  ledgerResync,
  ledgerSend,
  type ResumePayload,
  type TurnLedger,
} from "../live-turn-ledger";
import { liveFramesForNewPrompt, settleLiveFrames } from "../post-turn-refresh";
import type { HermesGateways } from "./use-hermes-gateways";
import {
  agentStatusFromHermesEvent,
  agentStatusSummaryFromHermesEvent,
  hermesToolEventPhase,
  type SessionActivity,
} from "./use-session-activity";

/** Frames of streamed text: buffered to the next animation frame, not flushed. */
const STREAMED_DELTA = /^(message|thinking|reasoning)\.delta$/;

export type LiveEventsBySession = Record<string, LiveHermesEvent[]>;

/** How long a session's frames wait for its resume's answer. */
export const RESUME_PATIENCE_MS = 5000;

/** Frames a session received while it waited for a resume's answer. */
type Hold = {
  id: number;
  frames: { event: LiveHermesEvent; working: boolean }[];
  /** Where they were played: the first one's place in the protocol. */
  played?: FrameMark;
  /** The last fetch that answered meanwhile, to settle once they play. */
  settled?: { stored: HermesSessionMessage[]; mark: FrameMark };
};

/** The fetches a frame calls for: one that keeps the live frames (a turn the
 * gateway started), one that may settle them (a turn ended unseen). */
export type FrameRefresh = { refreshKeeping: boolean; refreshSettling: boolean };

export type LiveEventBufferOptions = {
  /** Frames carried over from a previous mount. */
  initial?: LiveEventsBySession;
  /** The persisted transcript plus the sends not yet stored, for one session. */
  storedMessages: (sessionId: string) => HermesSessionMessage[];
};

export function useLiveEventBuffer({ initial, storedMessages }: LiveEventBufferOptions) {
  const [liveEvents, setLiveEvents] = useState<LiveEventsBySession>(() => initial ?? {});
  const liveEventsRef = useRef<LiveEventsBySession>(liveEvents);
  // The ref takes every live frame at once (every handler reads it); the render
  // is published at most once per animation frame, so a streamed reply stops
  // re-rendering the workspace per token. Anything but a streamed delta flushes.
  const liveEventsPublisher = useMemo(
    () => createFrameBatcher(() => setLiveEvents(liveEventsRef.current)),
    [],
  );
  useEffect(() => () => liveEventsPublisher.cancel(), [liveEventsPublisher]);

  /** Appends one received frame; a streamed delta waits for the next frame. */
  function appendLiveEvent(key: string, liveEvent: LiveHermesEvent) {
    const nextEvents = appendLiveHermesEvent(liveEventsRef.current[key] ?? [], liveEvent);
    liveEventsRef.current = {
      ...liveEventsRef.current,
      [key]: nextEvents,
    };
    if (STREAMED_DELTA.test(liveEvent.type)) {
      liveEventsPublisher.schedule();
    } else {
      liveEventsPublisher.flush();
    }
  }

  /** Puts a session's frames as a frame of `type` left them. */
  function setLiveFrames(key: string, frames: LiveHermesEvent[], type: string) {
    liveEventsRef.current = { ...liveEventsRef.current, [key]: frames };
    if (STREAMED_DELTA.test(type)) {
      liveEventsPublisher.schedule();
    } else {
      liveEventsPublisher.flush();
    }
  }

  /** A frame the app synthesizes (an answered approval, a steer): shown now. */
  function pushLiveEvent(key: string, event: HermesGatewayEvent) {
    const liveEvent = { ...event, receivedAt: new Date().toISOString() };
    const nextEvents = appendLiveHermesEvent(liveEventsRef.current[key] ?? [], liveEvent);
    liveEventsRef.current = {
      ...liveEventsRef.current,
      [key]: nextEvents,
    };
    liveEventsPublisher.flush();
  }

  // Each session's turn ledger (live-turn-ledger.ts): which turn a frame
  // belongs to, from the protocol alone.
  const ledgersRef = useRef<Record<string, TurnLedger>>({});
  function ledgerOf(sessionId: string) {
    ledgersRef.current[sessionId] ??= ledgerFromFrames(liveEventsRef.current[sessionId] ?? []);
    return ledgersRef.current[sessionId] as TurnLedger;
  }

  // Frames a session received from the time its socket dropped until its
  // resume answered. Hermes binds the session to the new socket before it
  // answers, and what it streams meanwhile reaches the surviving listener
  // ahead of the answer, though `inflight` was read before it: such a frame
  // belongs to the new connection, after the resync (live-turn-ledger.ts).
  const heldRef = useRef<Record<string, Hold>>({});
  // Waits already over, by id: where their frames were played (`resolveMark`).
  const playedRef = useRef<Map<number, Hold>>(new Map());
  const holdIdRef = useRef(0);

  /** The session's socket dropped: its frames wait for the resume's answer. */
  function holdFrames(sessionId: string) {
    heldRef.current[sessionId] ??= { id: ++holdIdRef.current, frames: [] };
  }

  /** Plays the frames held for a session, in order. A fetch that answered
   * meanwhile settles them now, rather than at the next one (the recovery's
   * own fetch, after it, fetches what they call for). */
  function releaseFrames(sessionId: string): FrameRefresh {
    const refresh = { refreshKeeping: false, refreshSettling: false };
    const hold = heldRef.current[sessionId];
    if (!hold) return refresh;
    delete heldRef.current[sessionId];
    const ledger = ledgerOf(sessionId);
    hold.played = { seq: ledger.seq + 1, epoch: ledger.epoch };
    playedRef.current.set(hold.id, hold);
    if (playedRef.current.size > 16) {
      playedRef.current.delete(playedRef.current.keys().next().value as number);
    }
    for (const { event, working } of hold.frames) {
      const outcome = receiveFrame(sessionId, event, working);
      refresh.refreshKeeping ||= outcome.refreshKeeping;
      refresh.refreshSettling ||= outcome.refreshSettling;
    }
    // Settled again, it only lets finished turns go: a turn the resume opened
    // may run a prompt that fetch did not hold yet, so it binds none.
    if (hold.settled) settle(sessionId, hold.settled.stored, hold.settled.mark, false);
    return refresh;
  }

  /** A transcript fetch answered (`refreshHermesSession`): its frames are
   * settled against it. One a chained turn's start asked for (`keep`)
   * settles finished turns too (a running one never goes) but never counts
   * as settled, so the post-turn retries go on. */
  function fetched(
    sessionId: string,
    stored: HermesSessionMessage[],
    mark: FrameMark,
    options?: { keep?: boolean },
  ) {
    return settle(sessionId, stored, mark) && !options?.keep;
  }

  /** A fetch's mark as the frames stand now: one taken during a wait counts
   * the frames it held then, wherever they were played since. */
  function resolveMark(mark: FrameMark): FrameMark {
    const played = mark.hold && playedRef.current.get(mark.hold.id)?.played;
    if (!mark.hold || !played) return { seq: mark.seq, epoch: mark.epoch };
    return { seq: played.seq + mark.hold.count - 1, epoch: played.epoch };
  }

  /** Settles a session's live frames against a transcript fetched at `mark`
   * (settleLiveFrames): says whether they are settled. While its frames wait,
   * the fetch is settled again once they are played. */
  function settle(sessionId: string, stored: HermesSessionMessage[], mark: FrameMark, bind = true) {
    const hold = heldRef.current[sessionId];
    if (hold) hold.settled = { stored, mark };
    const frames = liveEventsRef.current[sessionId] ?? [];
    const live = settleLiveFrames(frames, stored, resolveMark(mark), { bind });
    if (live.frames !== frames) setLiveFrames(sessionId, live.frames, "session.settle");
    return live.settled;
  }

  /** Takes one gateway frame of a session (`working`: the app has the session
   * working or waiting on the person). Says which fetches it calls for. */
  function receiveFrame(sessionId: string, event: LiveHermesEvent, working: boolean): FrameRefresh {
    const hold = heldRef.current[sessionId];
    if (hold) {
      hold.frames.push({ event, working });
      return { refreshKeeping: false, refreshSettling: false };
    }
    const outcome = ledgerOnFrame(
      ledgerOf(sessionId),
      liveEventsRef.current[sessionId] ?? [],
      event,
      {
        working,
        stored: storedMessages(sessionId),
      },
    );
    ledgersRef.current[sessionId] = outcome.ledger;
    setLiveFrames(sessionId, outcome.frames, event.type);
    return { refreshKeeping: outcome.refreshKeeping, refreshSettling: outcome.refreshSettling };
  }

  /** A new connection for a session, and what its resume said (`null` when it
   * failed): see `ledgerResync`. The frames held since the drop follow. */
  function resync(sessionId: string, resumed: ResumePayload | null): FrameRefresh {
    const outcome = ledgerResync(
      ledgerOf(sessionId),
      liveEventsRef.current[sessionId] ?? [],
      resumed,
      storedMessages(sessionId),
    );
    ledgersRef.current[sessionId] = outcome.ledger;
    setLiveFrames(sessionId, outcome.frames, "session.resync");
    return releaseFrames(sessionId);
  }

  /** Where the protocol stands for a session: a fetch issued now holds
   * everything Hermes stored up to here (settleLiveFrames). */
  function frameMark(sessionId: string): FrameMark {
    const ledger = ledgerOf(sessionId);
    const hold = heldRef.current[sessionId];
    return {
      seq: ledger.seq,
      epoch: ledger.epoch,
      ...(hold ? { hold: { id: hold.id, count: hold.frames.length } } : {}),
    };
  }

  // A new prompt (or a steer) opens a new beat of the conversation: drop what a
  // finished turn left in the live buffer, except a reply not stored yet (see
  // liveFramesForNewPrompt). A prompt this app submits (`sent`, its pending
  // row) is the one the next turn runs. Returns whether anything went, so a
  // send can fetch the stored copy right away.
  function dropFinishedLiveTurns(
    sessionId: string,
    turnInProgress: boolean,
    sent?: { id: string; text: string },
  ) {
    if (sent) ledgersRef.current[sessionId] = ledgerSend(ledgerOf(sessionId), sent);
    const events = liveEventsRef.current[sessionId] ?? [];
    const kept = liveFramesForNewPrompt(events, storedMessages(sessionId), { turnInProgress });
    if (kept === events) return false;
    liveEventsRef.current = { ...liveEventsRef.current, [sessionId]: kept };
    liveEventsPublisher.flush();
    return true;
  }

  /** A submit was rejected: no turn will run the prompt it recorded. */
  function forgetSend(sessionId: string) {
    ledgersRef.current[sessionId] = ledgerSend(ledgerOf(sessionId), null);
  }

  // A turn whose terminal frame will never arrive is ended here: the person
  // stopped it (the listener goes first), or the runtime reported the session
  // idle without it. Its rows stop running and its stored copy can replace it
  // (settleLiveFrames). Returns whether one was.
  function endRunningTurn(sessionId: string, why: "stopped" | "runtime"): boolean {
    const outcome = ledgerEnd(ledgerOf(sessionId), liveEventsRef.current[sessionId] ?? [], why);
    if (!outcome) return false;
    ledgersRef.current[sessionId] = outcome.ledger;
    if (outcome.frames === liveEventsRef.current[sessionId]) return false;
    setLiveFrames(sessionId, outcome.frames, "message.complete");
    return true;
  }

  // A rewrite (regenerate, edit) takes the finished turns back: their frames
  // go with them, even a reply Hermes has not stored, or it would stay above
  // the prompt sent again. A turn still running keeps its frames.
  function forgetFinishedTurns(sessionId: string) {
    const events = liveEventsRef.current[sessionId] ?? [];
    const kept = liveFramesForNewPrompt(events, [], { turnInProgress: true, waitForReply: false });
    if (kept === events) return;
    liveEventsRef.current = { ...liveEventsRef.current, [sessionId]: kept };
    liveEventsPublisher.flush();
  }

  function liveErrorsOfCurrentTurn(sessionId: string) {
    return currentTurnLiveErrors(liveEventsRef.current[sessionId] ?? [], storedMessages(sessionId));
  }

  return {
    liveEvents,
    liveEventsRef,
    liveEventsPublisher,
    appendLiveEvent,
    pushLiveEvent,
    dropFinishedLiveTurns,
    forgetSend,
    endRunningTurn,
    receiveFrame,
    holdFrames,
    releaseFrames,
    resync,
    frameMark,
    settle,
    fetched,
    forgetFinishedTurns,
    liveErrorsOfCurrentTurn,
  };
}

export type LiveEventBuffer = ReturnType<typeof useLiveEventBuffer>;

/** A steer sent into a running turn, until the turn says whether it landed. */
export type PendingSteer = { text: string; accepted: boolean; toolDrained: boolean };

export type SessionSubscription = {
  gateway: HermesGatewayClient;
  runtimeSessionId: string;
  sessionDisplayTitle: string;
  storedSessionId: string;
};

export type SessionStreamOptions = {
  activity: SessionActivity;
  buffer: LiveEventBuffer;
  gateways: HermesGateways;
  /** Fetches a session's stored transcript. `keepLiveFrames` only fetches. */
  refreshSession: (sessionId: string, options?: { keepLiveFrames?: boolean }) => Promise<unknown>;
  sessionTitle: (sessionId: string) => string | undefined;
  /** A turn completed cleanly (not failed, not cancelled). */
  onTurnCompleted?: (storedSessionId: string) => void;
  /** Steers no tool result consumed, joined, to be sent again as a follow-up. */
  onUnconsumedSteers?: (storedSessionId: string, text: string) => void;
  /** Any terminal frame, last: the surface refreshes or promotes what it holds. */
  onTurnEnded?: (storedSessionId: string) => void;
};

export function useSessionStream({
  activity,
  buffer,
  gateways,
  refreshSession,
  sessionTitle,
  onTurnCompleted,
  onUnconsumedSteers,
  onTurnEnded,
}: SessionStreamOptions) {
  const {
    clearSessionActivity,
    setSessionWaiting,
    setSessionWorking,
    updateSessionToolCallActivity,
    waitingSessionIdsRef,
    workingSessionIdsRef,
  } = activity;
  // One live gateway subscription per Hermes session. A follow-up send while
  // the previous turn is still streaming must replace the old handler, not
  // stack a second one — otherwise every event lands twice in liveEvents.
  const sessionGatewayUnlistenRef = useRef<Map<string, () => void>>(new Map());
  // Steers we've sent that Hermes may not have delivered yet. Hermes only
  // injects a steer into the next tool result, so a no-tool turn drops it; we
  // track the text and resend it as a follow-up on completion when no tool
  // consumed it (cleared on a tool.complete or a clean terminal).
  const pendingSteerBySessionIdRef = useRef<Record<string, PendingSteer[]>>({});
  // Per-mode: both gateways can drop together (network reconnect), and one
  // mode's in-flight recovery must not swallow the other's only onClose.
  const gatewayRecoveringRef = useRef<Set<boolean>>(new Set());
  // A subscription outlives the render that attached it (it spans turns), so
  // the turn-end callbacks are read through a ref: a caller that reads React
  // state in them sees the latest value, never the one of the attach render.
  const turnCallbacksRef = useRef({ onTurnCompleted, onUnconsumedSteers, onTurnEnded });
  turnCallbacksRef.current = { onTurnCompleted, onUnconsumedSteers, onTurnEnded };

  // Fork (lot C6.3): a turn from the phone for a run whose chat this window
  // holds is taken here and submitted on this window's own connection, so
  // the chat streams it like any turn, under a line saying where it came
  // from. A chat this window does not hold is handed over by the desk's own
  // process after a short grace (`code::phone::desk`).
  const phoneTurnRef = useRef({ buffer, gateways, refreshSession });
  phoneTurnRef.current = { buffer, gateways, refreshSession };
  useEffect(
    () =>
      listenPhoneTurns((offer) => {
        const { buffer: live, gateways: held, refreshSession: refresh } = phoneTurnRef.current;
        const stored = offer.sessions.find(
          (id) =>
            sessionGatewayUnlistenRef.current.has(id) && held.runtimeSessionIdsRef.current[id],
        );
        if (!stored) return;
        void (async () => {
          if (!(await claimPhoneTurn(offer.turnId))) return;
          live.pushLiveEvent(stored, phoneMarkEvent(stored, offer.shown));
          try {
            const gateway = await held.ensureHermesGateway(sessionUnrestricted(stored));
            await gateway.request("prompt.submit", {
              session_id: held.runtimeSessionIdsRef.current[stored],
              text: offer.text,
            });
            void reportPhoneTurn(offer.turnId, true);
            void refresh(stored, { keepLiveFrames: true });
          } catch {
            void reportPhoneTurn(offer.turnId, false);
            live.pushLiveEvent(
              stored,
              phoneMarkEvent(stored, t("This message from your phone could not reach the run.")),
            );
          }
        })();
      }),
    [],
  );

  /** Ends a session's subscription, if it has one. */
  function detachSession(sessionId: string) {
    sessionGatewayUnlistenRef.current.get(sessionId)?.();
  }

  /** Records a steer before it is sent; the turn's end decides its fate. */
  function recordPendingSteer(sessionId: string, text: string): PendingSteer {
    const entry: PendingSteer = { text, accepted: false, toolDrained: false };
    pendingSteerBySessionIdRef.current = {
      ...pendingSteerBySessionIdRef.current,
      [sessionId]: [...(pendingSteerBySessionIdRef.current[sessionId] ?? []), entry],
    };
    return entry;
  }

  function forgetPendingSteers(sessionId: string) {
    delete pendingSteerBySessionIdRef.current[sessionId];
  }

  /** Subscribes a session to its gateway, replacing any earlier subscription. */
  function attachSessionEventListener({
    gateway,
    runtimeSessionId,
    sessionDisplayTitle,
    storedSessionId,
  }: SessionSubscription) {
    sessionGatewayUnlistenRef.current.get(storedSessionId)?.();
    let unlisten = () => {};
    const removeListener = gateway.onEvent((event) => {
      if (event.session_id !== runtimeSessionId && event.session_id !== storedSessionId) return;
      const liveEvent = { ...event, receivedAt: new Date().toISOString() };
      // Run every live frame through the typed control plane alongside the
      // string-based handling below. Unknown frames classify as `unsupported`
      // rather than being dropped, so a Hermes upgrade that adds an event shows
      // up in dev instead of silently doing nothing.
      const classified = classifyHermesEvent(liveEvent);
      // Feature 15: record every inbound frame (raw type + the kind it
      // classified to) into the bounded, sanitized trace buffer so the dev/debug
      // trace panel can reconstruct the session. recordInbound re-classifies and
      // sanitizes internally; nothing raw is retained.
      hermesTraceBuffer.recordInbound(liveEvent);
      // Fork (lot C6.2): the phone answered this approval; its card and its
      // "Needs you" row are resolved like a reply given here.
      const answeredOnPhone = requestAnsweredOnPhone(liveEvent);
      if (answeredOnPhone) {
        rememberAnsweredOnPhone(answeredOnPhone);
        pendingActionStore.resolveRequest(event.session_id, answeredOnPhone);
        // Lot C6.3: the chat says the answer came from the phone.
        const choice = (event.payload as { choice?: unknown } | undefined)?.choice;
        buffer.pushLiveEvent(
          storedSessionId,
          phoneMarkEvent(storedSessionId, answeredOnPhoneText(choice)),
        );
      } else if (classified.kind === "unsupported") {
        // Feed the bounded per-session store so the user gets a recoverable
        // notice (when this is the active session) and developers get a
        // sanitized, issue-report-safe export. The payload is already sanitized
        // by the classifier; nothing raw is retained or logged.
        unsupportedEventStore.record(classified);
        if (import.meta.env.DEV) {
          // biome-ignore lint/suspicious/noConsole: dev-only unsupported-event diagnostic
          console.debug(
            "[hermes] unsupported event",
            classified.rawType,
            classified.sanitizedPayload,
          );
        }
      } else if (classified.kind === "pending_action") {
        // Feature 04: aggregate this blocker into the pending-action store
        // keyed by mode + session + request. The session's mode comes from its
        // recorded opt-in (sudo carries its own; the rest derive it here). A
        // fresh event for a known request also re-confirms a row that went
        // stale across a reconnect (see the store's reconcile logic).
        pendingActionStore.record(classified, hermesModeFor(storedSessionId));
      }
      // Feature 11: roll EVERY classified event into the global activity store
      // that backs the Agent activity drawer. The store is total and ignores
      // unattributable events, so one unconditional call covers all kinds.
      hermesActivityStore.record(classified, hermesModeFor(storedSessionId));
      // Feature 14: extract any file/artifact reference this event carries into
      // the per-session artifact timeline. The store is total and only acts on
      // `tool` completions that name a known file/url field, so one
      // unconditional call is safe for every kind.
      hermesArtifactStore.record(classified, hermesModeFor(storedSessionId));
      // Track background processes (the `background=true` shell launches the
      // agent parks long work in) so the chat can say a job is still running
      // once the turn that started it has ended. Total and conservative: a
      // frame that does not identify a background process is ignored.
      hermesBackgroundProcessStore.record(classified, {
        sessionId: storedSessionId,
        receivedAt: liveEvent.receivedAt,
      });
      // A new assistant message means the chained turn the completion triggered
      // has begun, so "finished, being picked back up" has served its purpose.
      if (event.type === "message.start") {
        hermesBackgroundProcessStore.clearFinished(storedSessionId);
      }
      // A turn the gateway starts on its own (a finished background job, the
      // goal loop) has no send to clear the finished turn's frames, which would
      // render again under the prompt the gateway stores. Clear them as a send
      // does and fetch their stored copy.
      const outcome = buffer.receiveFrame(
        storedSessionId,
        liveEvent,
        workingSessionIdsRef.current.has(storedSessionId) ||
          waitingSessionIdsRef.current.has(storedSessionId),
      );
      if (outcome.refreshKeeping) void refreshSession(storedSessionId, { keepLiveFrames: true });
      // A turn ended unseen (a new one started): its stored copy can replace it.
      if (outcome.refreshSettling) void refreshSession(storedSessionId);
      const toolEventPhase = hermesToolEventPhase(event.type);
      if (toolEventPhase === "complete") {
        // Hermes drains every accepted steer into the tool result it just
        // produced (run_agent.steer). Mark the pending entries drained rather
        // than removing them here: whether a steer was ACCEPTED is settled
        // asynchronously (the steer RPC's .then), which can resolve AFTER this
        // event, so the consume-vs-resend decision is deferred to the terminal
        // handler where both flags are final.
        const list = pendingSteerBySessionIdRef.current[storedSessionId];
        if (list) {
          for (const entry of list) entry.toolDrained = true;
        }
      }
      if (toolEventPhase !== undefined) {
        updateSessionToolCallActivity(storedSessionId, event, toolEventPhase);
      }
      const status = agentStatusFromHermesEvent(event);
      if (status === "waitingForUser") {
        setSessionWorking(storedSessionId, false);
        setSessionWaiting(storedSessionId, true);
      } else if (status === "running") {
        setSessionWaiting(storedSessionId, false);
        setSessionWorking(storedSessionId, true);
      }
      const activityCounts =
        status === "completed" || status === "failed" || status === "cancelled"
          ? clearSessionActivity(storedSessionId)
          : undefined;
      if (activityCounts) {
        // The fast path of ADR-0016's settlement rule, traced like the poll's
        // so a session's whole activity history reads in one place.
        hermesTraceBuffer.recordLocal({
          sessionId: storedSessionId,
          event: "activity.settled",
          reason: `terminal-event:${event.type}`,
        });
        // Feature 04: the session reached a terminal state — the agent is no
        // longer blocked, so any of its outstanding "Needs you" rows are moot.
        pendingActionStore.resolveSession(storedSessionId);
      }
      const statusDetail = status && {
        sessionId: storedSessionId,
        title: sessionDisplayTitle,
        status,
        summary: agentStatusSummaryFromHermesEvent(event, status),
        ...activityCounts,
      };
      if (statusDetail && !(status === "running" && repeatsLastAgentSessionStatus(statusDetail))) {
        dispatchAgentSessionStatus(statusDetail);
      }
      if (isTerminalHermesEvent(event.type)) {
        // The subscription deliberately OUTLIVES the turn (it is replaced by the
        // next submit, and torn down on unmount / session delete). The app is no
        // longer the only thing that starts a turn: the notification poller
        // chains one when a background process finishes, the goal loop continues
        // one after its post-turn judge, and a routine can run one on a
        // schedule. Detaching here meant every gateway-initiated turn ran
        // invisibly (ADR-0016).
        if (!activityCounts) {
          clearSessionActivity(storedSessionId);
        }
        if (status === "completed") turnCallbacksRef.current.onTurnCompleted?.(storedSessionId);
        // Delivery guarantee: any steer not consumed by a tool result this turn
        // (Hermes only injects steers into tool output) would otherwise be lost.
        // On a clean completion hand the leftovers back to be resent as a
        // follow-up; drop them on a failed/cancelled run.
        const unconsumedSteers =
          status === "completed"
            ? pendingSteerBySessionIdRef.current[storedSessionId]?.filter(
                // Consumed = Hermes accepted it AND a tool result drained it.
                // Resend the rest (rejected, or accepted but no tool ran).
                (entry) => !(entry.accepted && entry.toolDrained),
              )
            : undefined;
        delete pendingSteerBySessionIdRef.current[storedSessionId];
        if (unconsumedSteers?.length) {
          turnCallbacksRef.current.onUnconsumedSteers?.(
            storedSessionId,
            unconsumedSteers.map((entry) => entry.text).join("\n"),
          );
        }
        // Code mode's step timeline: a call left open by this turn ends.
        codeTurnEnded(storedSessionId);
        turnCallbacksRef.current.onTurnEnded?.(storedSessionId);
      }
    });
    unlisten = () => {
      removeListener();
      if (sessionGatewayUnlistenRef.current.get(storedSessionId) === unlisten) {
        sessionGatewayUnlistenRef.current.delete(storedSessionId);
      }
    };
    sessionGatewayUnlistenRef.current.set(storedSessionId, unlisten);
    return unlisten;
  }

  // prompt.submit is ack-style: once acked there are no pending RPCs, so a
  // socket drop mid-run rejects nothing and no event will ever arrive — the
  // session would otherwise stay "working" forever. Try to reconnect and
  // resubscribe the runtime sessions; either way, refresh them immediately so
  // the working-gated poll reconciles their true state. Only the dropped
  // mode's gateway is rebuilt — sessions of that mode are the ones it served.
  async function recoverFromGatewayClose(fullMode: boolean) {
    if (gatewayRecoveringRef.current.has(fullMode)) return;
    // Every session this app instance holds a runtime for, not only the ones
    // visibly working: since the live subscription now outlives a turn, an IDLE
    // session can still receive a gateway-initiated one (a background process
    // completing, the goal loop continuing, a routine firing) — and that only
    // reaches it if the socket comes back with its subscription attached.
    const candidates = [
      ...new Set([
        ...workingSessionIdsRef.current,
        ...waitingSessionIdsRef.current,
        ...Object.keys(gateways.runtimeSessionIdsRef.current),
      ]),
    ].filter((sessionId) => sessionUnrestricted(sessionId) === fullMode);
    if (!candidates.length) return;
    // A Code mode chat on a socket of its own lost nothing: it is left alone
    // (resumed on a live socket, what streams between Hermes reading its
    // `inflight` and answering would come ahead of the answer and look like
    // another turn). Which sockets live is read once the reconnection is
    // through, when every close of this drop has been handled.
    const recoverableSessionIds = new Set<string>();
    const takeRecoverable = () => {
      for (const sessionId of candidates) {
        if (!gateways.hasOwnSocket(sessionId)) recoverableSessionIds.add(sessionId);
      }
    };
    // Sessions whose new connection said where the runtime stands.
    const resynced = new Set<string>();
    gatewayRecoveringRef.current.add(fullMode);
    // The fetches the frames played after the wait call for (a turn they
    // start, one they end): the recovery's own leaves before they play.
    const refreshFor = (sessionId: string, refresh: FrameRefresh) => {
      if (refresh.refreshKeeping) void refreshSession(sessionId, { keepLiveFrames: true });
      if (refresh.refreshSettling) void refreshSession(sessionId);
    };
    try {
      const gateway = await gateways.ensureHermesGateway(fullMode);
      // No session of this socket gets a frame before its resume binds it.
      takeRecoverable();
      for (const sessionId of recoverableSessionIds) buffer.holdFrames(sessionId);
      await Promise.all(
        Array.from(recoverableSessionIds).map(async (sessionId) => {
          try {
            // forceRefresh: the drop may have taken the runtime with it, so the
            // memoized id is exactly what must not be trusted here.
            const answered = gateways.resolveRuntimeSession(sessionId, gateway, {
              forceRefresh: true,
            });
            // A resume that does not answer in time is taken as failed: the
            // held frames play as they came, and a late answer is dropped
            // (applied, it would read them as another turn's).
            let timer: ReturnType<typeof setTimeout> | undefined;
            const late = new Promise<undefined>((resolve) => {
              timer = setTimeout(() => resolve(undefined), RESUME_PATIENCE_MS);
            });
            const resolved = await Promise.race([answered, late]).finally(() =>
              clearTimeout(timer),
            );
            if (!resolved) {
              answered.catch(() => {});
              refreshFor(sessionId, buffer.releaseFrames(sessionId));
              return;
            }
            // The drop may have taken frames with it: the resume says whether
            // the turn goes on, and what it streamed meanwhile (`inflight`).
            refreshFor(sessionId, buffer.resync(sessionId, resolved.resumed ?? null));
            resynced.add(sessionId);
            // Re-point the subscription at the runtime the resume just minted:
            // the surviving handler filters on the id captured when it was
            // attached, so a new one would silently drop every frame.
            attachSessionEventListener({
              gateway: resolved.gateway,
              runtimeSessionId: resolved.runtimeSessionId,
              sessionDisplayTitle: sessionTitle(sessionId) ?? t("Agent session"),
              storedSessionId: sessionId,
            });
          } catch {
            // The runtime session may be gone; the poll reconciles it.
          }
        }),
      );
    } catch {
      // Reconnect failed — fall back to the persisted-message poll.
      if (!recoverableSessionIds.size) takeRecoverable();
    } finally {
      gatewayRecoveringRef.current.delete(fullMode);
      // No answer for a session: its held frames play as they came.
      for (const sessionId of recoverableSessionIds) {
        refreshFor(sessionId, buffer.releaseFrames(sessionId));
      }
    }
    // Feature 04: the gateway is back. Any pending action not re-announced by a
    // fresh event is now unverifiable across the drop, so mark it stale —
    // visible but visually distinct — rather than silently dropping a possible
    // blocker. A re-announced request flips its row back to open in the feed.
    pendingActionStore.reconcileAfterReconnect();
    for (const sessionId of recoverableSessionIds) {
      // No resume answered for a session no longer working: it cannot still be
      // in a turn (the poll settles working ones).
      if (
        !resynced.has(sessionId) &&
        !workingSessionIdsRef.current.has(sessionId) &&
        !waitingSessionIdsRef.current.has(sessionId)
      ) {
        buffer.endRunningTurn(sessionId, "runtime");
      }
      void refreshSession(sessionId);
    }
  }

  return {
    sessionGatewayUnlistenRef,
    pendingSteerBySessionIdRef,
    attachSessionEventListener,
    detachSession,
    recordPendingSteer,
    forgetPendingSteers,
    recoverFromGatewayClose,
  };
}

export type SessionStream = ReturnType<typeof useSessionStream>;
