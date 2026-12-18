import { act, renderHook } from "@testing-library/react";
import * as rt from "../../lib/agent-chat-runtime";
import { createSentPrompts } from "../../lib/sent-prompts";
import type { HermesGatewayClient, HermesGatewayEvent } from "../../lib/hermes-gateway";
import type {
  HermesGateways,
  RuntimeSnapshot,
} from "../../lib/hermes-control-plane/use-hermes-gateways";
import {
  useSessionActivity,
  useSessionRunReconciler,
} from "../../lib/hermes-control-plane/use-session-activity";
import { useSessionCommands } from "../../lib/hermes-control-plane/use-session-commands";
import {
  useLiveEventBuffer,
  useSessionStream,
} from "../../lib/hermes-control-plane/use-session-stream";
import type { FrameMark } from "../../lib/live-turn-ledger";
import type { HermesSessionMessage } from "../../lib/tauri";

// Replays a session through the chat's session hooks themselves: the buffer,
// the stream (a frame, a reconnection and its resume), the commands (Stop) and
// the run reconciler (the runtime reporting a session idle) run as the chat
// runs them, over a stand-in gateway. Only what AgentWorkspace does around
// them is written here: the send (its pending row and `dropFinishedLiveTurns`)
// and the fetch (`refreshHermesSession`: the mark, then `buffer.settle`).
// Fetches may come back late (`async`), and an older answer than the last
// applied is dropped, as listSessionMessagesOrdered does.
//
// The runtime's side is Hermes' own order: a turn opens with `message.start`
// (two for a turn the gateway starts itself), a resume answers `running`,
// `inflight` and `queued` from what it sent and was sent, whether the app
// received it or not.
//
// A reconnection runs as the chat's does: the socket comes back (`socket`),
// the surviving listener receives what Hermes sends from then on, and the
// resume answers later (`reconnect`), with what Hermes held when the socket
// came back. Without a `socket` op the resume answers as the socket returns.
//
// The checks, at every step: nothing shown is lost or shortened, nothing is
// drawn twice; at the end no row keeps running, no turn stays open, and the
// expected screen. Only a text that may begin mid-reply may be found again
// inside a longer one rather than at its start: one a resume drew, or one
// first drawn after a reconnection that lost frames (until the next turn).
// A test file that uses it mocks `@tauri-apps/api/event` and `core`.

export const S = "sess";
// @ts-expect-error process is available in the Vitest runtime.
const DEBUG_FRAMES = Boolean(process.env.CHAT_LIVE_FRAMES);
export const RT = "rt-1";
export const BASE = 1_790_000_000;

export type Row = HermesSessionMessage;
export type Op =
  | { k: "f"; type: string; payload?: Record<string, unknown> }
  | { k: "store"; rows: Row[]; dt?: number }
  | { k: "replace"; rows: Row[] }
  | { k: "rewrite"; rows: Row[] }
  | { k: "refresh"; label?: string; stale?: number }
  | { k: "flush" }
  /** `submitted`: the text Hermes is given, when the send path adds to it. */
  | { k: "send"; text: string; submitted?: string }
  | { k: "stop" }
  | { k: "settle"; reason?: string }
  | { k: "drop" }
  /** The socket is back; the resume has not answered yet. */
  | { k: "socket" }
  /** `resumed`: the resume's whole answer; `answer`: fields that override
   * Hermes' own answer (an attack on one field). */
  | { k: "reconnect"; resumed?: Record<string, unknown>; answer?: Record<string, unknown> }
  /** The resume says nothing of the turn (an older runtime). */
  | { k: "reconnect-noresume" }
  /** The resume fails: no subscription comes back. */
  | { k: "reconnect-fail" }
  | { k: "tick"; n: number };

export type View = { seq: string[]; texts: string[] };

export function view(turns: rt.AgentChatTurn[]): View {
  const seq: string[] = [];
  const texts: string[] = [];
  for (const turn of turns) {
    for (const part of turn.parts) {
      if (turn.role === "user") {
        if ("text" in part && part.text.trim()) seq.push(`U:${part.text.trim()}`);
        continue;
      }
      if (part.type === "text" && part.text.trim()) {
        seq.push(`A:${part.text.trim()}`);
        texts.push(part.text.trim());
      } else if (part.type === "tool") {
        seq.push(`T:${part.id}:${part.status}`);
      } else if (part.type === "notice") {
        seq.push(`N:${part.kind}`);
      }
    }
  }
  return { seq, texts };
}
export const sq = (t: string) => t.replace(/\s+/g, "");
const isTerminal = (type: string) => rt.isTerminalHermesEvent(type);

export type Result = {
  name: string;
  anomalies: string[];
  final: string[];
  liveLeft: number;
  open: boolean;
  trace: string[];
};

type Fetch = { snap: number; keep: boolean; why: string; seq: number; mark: FrameMark };

/** The hooks as the chat wires them, around a stand-in gateway. */
function useChatHooks(model: Model) {
  const buffer = useLiveEventBuffer({ storedMessages: () => model.all() });
  const activity = useSessionActivity();
  const stream = useSessionStream({
    activity,
    buffer,
    gateways: model.gateways,
    refreshSession: model.refresh,
    sessionTitle: () => "Session",
  });
  const commands = useSessionCommands({
    gateways: model.gateways,
    activity,
    buffer,
    stream,
    sessionTitle: () => "Session",
    refreshSession: model.refresh,
  });
  const reconciler = useSessionRunReconciler({
    activity,
    liveRuntimeSessionsForModes: async () => model.runtime(),
    runtimeSnapshotHasSession: (current, sessionId) => current.live.has(sessionId),
    liveErrorsOfCurrentTurn: buffer.liveErrorsOfCurrentTurn,
    transcript: () => model.all(),
    sessionTitle: () => "Session",
    pollEnabled: false,
    refreshSession: model.refresh,
    // AgentWorkspace's wiring.
    endLiveTurn: (sessionId) => buffer.endRunningTurn(sessionId, "runtime"),
  });
  return { buffer, activity, stream, commands, reconciler };
}

type Model = {
  all: () => Row[];
  refresh: (sessionId: string, options?: { keepLiveFrames?: boolean }) => Promise<boolean>;
  runtime: () => RuntimeSnapshot;
  gateways: HermesGateways;
};

export async function replay(
  name: string,
  history: Row[],
  ops: Op[],
  /** `ownSocket`: the session has a socket of its own (a Code mode chat),
   * which the dropped one was not: it keeps receiving. */
  opts: { async?: boolean; expect?: string[]; ownSocket?: boolean } = {},
): Promise<Result & { expected?: string[] }> {
  let tick = 0;
  let storage: Row[] = [...history];
  let stored: Row[] = storage;
  const snaps: Row[][] = [];
  const fetchMarks: FrameMark[] = [];
  const fetchOrder: number[] = [];
  let pending: Row[] = [];
  let connected = true;
  let queue: Fetch[] = [];
  let fetchSeq = 0;
  let appliedSeq = 0;
  let prev: View = { seq: [], texts: [] };
  // Texts that may begin mid-reply: drawn by a resume, or after frames went
  // missing (`afterLoss`: a frame was sent while the socket was down).
  const midReply = new Set<string>();
  let lostSinceDrop = false;
  let afterLoss = false;
  const anomalies: string[] = [];
  const trace: string[] = [];
  // Hermes' side: what a resume would answer.
  const hermes = {
    running: false,
    inflight: "",
    user: "",
    next: "",
    history: history.length,
    lastStart: false,
    submitted: false,
  };
  let runtimeLive = true;
  const at = () => new Date((BASE + tick) * 1000).toISOString();
  const all = () => [...stored, ...pending];
  const sentPrompts = createSentPrompts();

  const listeners = new Set<(event: HermesGatewayEvent) => void>();
  const client = {
    onEvent(listener: (event: HermesGatewayEvent) => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    async request(method: string) {
      if (method === "session.resume") return { session_id: RT };
      return {};
    },
  } as unknown as HermesGatewayClient;
  let resumeOverride: Record<string, unknown> | undefined;
  let resumeFails = false;
  // A reconnection under way: the socket is back, the resume not answered.
  let answerResume: (() => void) | undefined;
  let resumeAnswered: Promise<void> = Promise.resolve();
  let resumeAsked: () => void = () => {};
  let recovering: Promise<void> | undefined;
  let heldAtSocket: Record<string, unknown> | undefined;
  const hermesResume = () => ({
    session_id: RT,
    running: hermes.running,
    message_count: hermes.history,
    inflight: hermes.running
      ? { user: hermes.user, assistant: hermes.inflight, streaming: true }
      : null,
    // A prompt submitted while a turn runs waits for it.
    queued: hermes.running && hermes.next ? { user: hermes.next } : null,
  });
  const gateways = {
    runtimeSessionIdsRef: { current: { [S]: RT } },
    runtimeSessionIds: { [S]: RT },
    ensureHermesGateway: async () => client,
    hasOwnSocket: () => Boolean(opts.ownSocket),
    resolveRuntimeSession: async () => {
      resumeAsked();
      await resumeAnswered;
      if (resumeFails) throw new Error("Hermes did not resume the session.");
      return {
        gateway: client,
        runtimeSessionId: RT,
        resumed: resumeOverride ?? heldAtSocket ?? hermesResume(),
      };
    },
  } as unknown as HermesGateways;

  let hooks: ReturnType<typeof useChatHooks> | undefined;
  const live = () => hooks?.buffer.liveEventsRef.current[S] ?? [];
  // Every fetch settles the finished turns, the one a chained turn's start
  // asks for (`keep`) too; only AgentWorkspace's issue report tells them apart.
  const apply = (snap: Row[], _keep: boolean, mark: FrameMark, seq = ++fetchSeq) => {
    if (seq < appliedSeq) return false;
    appliedSeq = seq;
    // AgentWorkspace's fetch: the sent bubbles a stored copy holds give way
    // (on the words of what was shown or submitted), and a copy of an
    // expanded command shows what was typed (lib/sent-prompts.ts).
    const adopted = sentPrompts.adopt(pending, snap);
    pending = adopted.retained;
    stored = adopted.messages;
    if (!hooks) return false;
    // AgentWorkspace.refreshHermesSession.
    return hooks.buffer.settle(S, all(), mark);
  };
  const model: Model = {
    all,
    refresh: async (_sessionId, options) => {
      const mark = hooks?.buffer.frameMark(S) ?? { seq: 0, epoch: 0 };
      const keep = Boolean(options?.keepLiveFrames);
      if (opts.async) {
        queue.push({
          snap: snaps.length - 1,
          keep,
          why: keep ? "keep" : "fetch",
          seq: ++fetchSeq,
          mark,
        });
        return false;
      }
      return apply(storage, keep, mark);
    },
    runtime: () => ({
      live: runtimeLive ? new Set([S]) : new Set(),
      reachableModes: new Set([false]),
    }),
    gateways,
  };
  const { result } = renderHook(() => useChatHooks(model));
  hooks = result.current;
  const h = () => result.current;
  const render = () =>
    view(
      rt.buildHermesSessionChatTurns(all(), live(), {
        pendingMessageIds: new Set(pending.map((m) => m.id)),
      }),
    );
  act(() => {
    h().stream.attachSessionEventListener({
      gateway: client,
      runtimeSessionId: RT,
      sessionDisplayTitle: "Session",
      storedSessionId: S,
    });
  });

  for (const [index, op] of ops.entries()) {
    snaps.push(storage);
    hooks = h();
    // Where the frames stood as each op began: a fetch issued then.
    fetchMarks.push(hooks.buffer.frameMark(S));
    // A fetch issued as this op began ranks after every one issued before,
    // and before every one issued after: listSessionMessagesOrdered numbers
    // each fetch it issues, and drops an answer older than one applied. Two
    // fetches issued at different ops never share a rank.
    fetchOrder.push(fetchSeq + (index + 1) / (ops.length + 2));
    let label = `${index}:${op.k}`;
    if (op.k === "f") {
      tick += 1;
      label += ` ${op.type}`;
      // Hermes' side.
      if (op.type === "message.start") {
        if (!hermes.lastStart) {
          hermes.inflight = "";
          // The prompt submitted to an idle session runs (prompt.submit set it
          // running before its start); else a queued one; the goal's own is
          // known once stored.
          if (hermes.submitted) hermes.submitted = false;
          else {
            hermes.user = hermes.next;
            hermes.next = "";
          }
        }
        hermes.running = true;
      } else if (op.type === "message.delta") {
        hermes.inflight += String(op.payload?.text ?? "");
      } else if (isTerminal(op.type)) {
        hermes.running = false;
        hermes.inflight = "";
        hermes.history = storage.length;
      }
      hermes.lastStart = op.type === "message.start";
      if (!connected) {
        label += " (PERDUE)";
        lostSinceDrop = true;
      } else if (!listeners.size) label += " (écouteur retiré)";
      else {
        if (op.type === "message.start") afterLoss = false;
        act(() => {
          for (const listener of [...listeners]) {
            listener({ type: op.type, session_id: RT, payload: op.payload ?? {} });
          }
        });
      }
    } else if (op.k === "tick") {
      tick += op.n;
    } else if (op.k === "store") {
      const prompt = op.rows.find((r) => r.role === "user");
      if (prompt && hermes.running && !hermes.user) hermes.user = String(prompt.content);
      storage = [
        ...storage,
        ...op.rows.map((r) => ({ ...r, timestamp: r.timestamp ?? BASE + tick + (op.dt ?? 0.5) })),
      ];
    } else if (op.k === "replace") {
      storage = op.rows;
    } else if (op.k === "rewrite") {
      act(() => h().buffer.forgetFinishedTurns(S));
      storage = op.rows;
      stored = op.rows;
    } else if (op.k === "refresh") {
      if (op.label) label += ` ${op.label}`;
      // A fetch issued `stale` ops ago answers now, with the transcript and
      // the mark of then.
      const back = Math.max(0, snaps.length - 1 - (op.stale ?? 0));
      act(() => {
        apply(
          snaps[back] ?? storage,
          false,
          fetchMarks[back] ?? h().buffer.frameMark(S),
          op.stale ? (fetchOrder[back] ?? ++fetchSeq) : ++fetchSeq,
        );
      });
    } else if (op.k === "flush") {
      label += ` (${queue.map((q) => q.why).join(",")})`;
      const due = queue;
      queue = [];
      act(() => {
        for (const q of due) apply(snaps[q.snap] ?? storage, q.keep, q.mark, q.seq);
      });
    } else if (op.k === "send") {
      tick += 1;
      label += ` « ${op.text} »`;
      const id = `pending:user:${tick}`;
      // AgentWorkspace's send: the finished turns' frames, the pending row,
      // the subscription and the working state of runPromptTurn.
      const working =
        h().activity.workingSessionIdsRef.current.has(S) ||
        h().activity.waitingSessionIdsRef.current.has(S);
      let went = false;
      act(() => {
        went = h().buffer.dropFinishedLiveTurns(S, working, {
          id,
          text: op.text,
          submitted: op.submitted ?? op.text,
        });
      });
      sentPrompts.remember(id, op.text, op.submitted ?? op.text);
      if (went) await act(async () => void (await model.refresh(S)));
      pending = [...pending, { id, role: "user", content: op.text, timestamp: at() }];
      // prompt.submit: an idle session runs it at once (`running`, its
      // `inflight.user`, before the turn's `message.start`); a busy one
      // queues it.
      if (hermes.running) hermes.next = op.submitted ?? op.text;
      else {
        hermes.running = true;
        hermes.submitted = true;
        hermes.user = op.submitted ?? op.text;
        hermes.inflight = "";
      }
      act(() => {
        h().activity.setSessionWorking(S, true);
        h().stream.attachSessionEventListener({
          gateway: client,
          runtimeSessionId: RT,
          sessionDisplayTitle: "Session",
          storedSessionId: S,
        });
      });
    } else if (op.k === "stop") {
      await act(async () => {
        await h().commands.stopHermesSession(S);
      });
    } else if (op.k === "settle") {
      label += ` ${op.reason ?? "runtime-idle"}`;
      // The runtime does not list the session on two polls in a row.
      runtimeLive = false;
      for (let poll = 0; poll < 2; poll += 1) {
        await act(async () => {
          await h().reconciler.reconcileWorkingSessionsAgainstRuntime();
        });
      }
      runtimeLive = true;
    } else if (op.k === "drop") {
      connected = false;
      lostSinceDrop = false;
    } else if (op.k === "socket") {
      // The new socket is up; Hermes answers the resume with what it holds now.
      connected = true;
      // Hermes reads `inflight` as it binds the socket, before it answers:
      // what streams meanwhile is not in the answer, on any socket.
      heldAtSocket = hermesResume();
      resumeAnswered = new Promise((resolve) => {
        answerResume = resolve;
      });
      // The resume is asked once the socket is up; Hermes binds the session
      // to it then, and only then sends it frames.
      const asked = new Promise<void>((resolve) => {
        resumeAsked = resolve;
      });
      await act(async () => {
        recovering = h().stream.recoverFromGatewayClose(false);
        await Promise.race([asked, recovering]);
      });
    } else if (recovering && op.k.startsWith("reconnect")) {
      connected = op.k !== "reconnect-fail";
      resumeOverride =
        op.k === "reconnect"
          ? (op.resumed ?? (op.answer && { ...(heldAtSocket ?? hermesResume()), ...op.answer }))
          : op.k === "reconnect-noresume"
            ? { session_id: RT }
            : undefined;
      resumeFails = op.k === "reconnect-fail";
      const done = recovering;
      await act(async () => {
        answerResume?.();
        await done;
      });
      recovering = undefined;
      answerResume = undefined;
      resumeAnswered = Promise.resolve();
      heldAtSocket = undefined;
      resumeOverride = undefined;
      resumeFails = false;
    } else if (op.k === "reconnect-noresume" || op.k === "reconnect-fail") {
      connected = op.k === "reconnect-noresume";
      resumeOverride = { session_id: RT };
      resumeFails = op.k === "reconnect-fail";
      await act(async () => {
        await h().stream.recoverFromGatewayClose(false);
      });
      resumeOverride = undefined;
      resumeFails = false;
    } else if (op.k === "reconnect") {
      connected = true;
      resumeOverride = op.resumed ?? (op.answer && { ...hermesResume(), ...op.answer });
      await act(async () => {
        await h().stream.recoverFromGatewayClose(false);
      });
      resumeOverride = undefined;
    }
    hooks = h();
    const now = render();
    if (op.k.startsWith("reconnect")) afterLoss = lostSinceDrop;
    for (const text of now.texts) {
      if (prev.texts.includes(text)) continue;
      const grows = prev.texts.some((before) => sq(text).startsWith(sq(before)));
      if ((op.k.startsWith("reconnect") && lostSinceDrop) || (afterLoss && !grows)) {
        midReply.add(text);
      }
    }
    for (const before of prev.texts) {
      const mayStartMidReply = [...midReply].some((drawn) => sq(before).startsWith(sq(drawn)));
      const kept = mayStartMidReply
        ? now.texts.some((text) => sq(text).includes(sq(before)))
        : now.texts.some((text) => sq(text).startsWith(sq(before)));
      if (!kept) anomalies.push(`${label}: PERDU « ${before.slice(0, 60)} »`);
    }
    for (let i = 0; i < now.texts.length; i += 1) {
      for (let j = i + 1; j < now.texts.length; j += 1) {
        const a = sq(now.texts[i] as string);
        const b = sq(now.texts[j] as string);
        if (a.length > 3 && b.length > 3 && (a.startsWith(b) || b.startsWith(a))) {
          anomalies.push(
            `${label}: DOUBLON « ${now.texts[i]?.slice(0, 40)} » / « ${now.texts[j]?.slice(0, 40)} »`,
          );
        }
      }
    }
    const marks = live()
      .map((e) => (e.turn ? (isTerminal(e.type) ? "|" : ".") : "_"))
      .join("");
    // ▶: a turn runs (its rows run, the chat works on it).
    const runs = rt.turnRunning(live()) ? " ▶" : "";
    trace.push(`${label} | ${now.seq.join(" · ").slice(0, 600)}  {${marks}}${runs}`);
    if (DEBUG_FRAMES) {
      trace.push(
        `    frames: ${live()
          .map(
            (e) =>
              `${e.type}@${e.turn ?? "-"}${e.prompt ? `[${e.prompt}]` : ""}${e.promptText ? `{${e.promptText}}` : ""}`,
          )
          .join(" ")}`,
      );
    }
    prev = now;
  }
  const running = prev.seq.filter((s) => s.endsWith(":running"));
  if (running.length) anomalies.push(`FIN: ligne qui tourne encore ${running.join(",")}`);
  const open = rt.turnRunning(live());
  if (open) anomalies.push("FIN: un tour reste ouvert dans le tampon");
  if (opts.expect && opts.expect.join(" · ") !== prev.seq.join(" · ")) {
    anomalies.push(
      `FIN: écran ≠ attendu\n    attendu: ${opts.expect.join(" · ")}\n    vu: ${prev.seq.join(" · ")}`,
    );
  }
  return {
    name,
    anomalies,
    final: prev.seq,
    expected: opts.expect,
    liveLeft: live().length,
    open,
    trace,
  };
}

export const row = (
  id: string,
  role: Row["role"],
  content: string,
  extra: Partial<Row> = {},
): Row => ({
  id,
  role,
  content,
  ...extra,
});
export const call = (id: string, name = "read_file") => ({
  id,
  type: "function",
  function: { name, arguments: "{}" },
});
export const f = (type: string, payload: Record<string, unknown> = {}): Op => ({
  k: "f",
  type,
  payload,
});
export const R0: Op = { k: "refresh" };
export const U0 = row("u0", "user", "Bonjour.", { timestamp: BASE - 60 });
export const A0 = row("a0", "assistant", "Bonjour ! Que puis-je faire ?", { timestamp: BASE - 59 });
export const U1 = row("u1", "user", "Résume la note.", { timestamp: BASE });
