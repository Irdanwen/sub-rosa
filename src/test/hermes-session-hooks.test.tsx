// The hooks a Hermes surface drives a session with (src/lib/hermes-control-plane/use-*.ts).
// The chat consumes them and its own suites cover the rendered behaviour; these
// pin the contract a second surface relies on: a subscription that outlives
// the turn, the runtime as the only authority that ends a run (ADR-0016), a
// streamed delta buffered to the next frame, the session-gone replay, and the
// steer delivery guarantee.

import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AGENT_SESSION_STATUS_EVENT } from "../lib/agent-events";
import {
  type HermesGatewayClient,
  HermesGatewayError,
  type HermesGatewayEvent,
} from "../lib/hermes-gateway";
import { sessionRuntimeGoneMessage } from "../lib/hermes-control-plane/session-errors";
import {
  type HermesGateways,
  useHermesGateways,
  type HermesGatewaysOptions,
} from "../lib/hermes-control-plane/use-hermes-gateways";
import {
  agentStatusFromHermesEvent,
  useSessionActivity,
  useSessionRunReconciler,
} from "../lib/hermes-control-plane/use-session-activity";
import { useSessionApprovals } from "../lib/hermes-control-plane/use-session-approvals";
import { rememberCheckRule } from "../lib/code/check-approval";
import { rememberAnsweredOnPhone } from "../lib/code/phone-approval";
import { rememberRuleApproval, setRuleEdit } from "../lib/code/rule-approval";
import { useSessionCommands } from "../lib/hermes-control-plane/use-session-commands";
import {
  RESUME_PATIENCE_MS,
  type SessionStreamOptions,
  useLiveEventBuffer,
  useSessionStream,
} from "../lib/hermes-control-plane/use-session-stream";

vi.mock("@tauri-apps/api/event", () => ({ emit: vi.fn(), listen: vi.fn() }));
const tauri = vi.hoisted(() => ({ invoke: vi.fn(async () => undefined) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));

type RequestHandler = (method: string, params: Record<string, unknown>) => unknown;

/** A gateway stand-in: frames are pushed by the test, requests answered by a handler. */
function fakeGateway(handler: RequestHandler = () => ({})) {
  const listeners = new Set<(event: HermesGatewayEvent) => void>();
  const requests: Array<{ method: string; params: Record<string, unknown> }> = [];
  const gateway = {
    onEvent(listener: (event: HermesGatewayEvent) => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    async request(method: string, params: Record<string, unknown>) {
      requests.push({ method, params });
      return handler(method, params);
    },
  };
  return {
    client: gateway as unknown as HermesGatewayClient,
    requests,
    listenerCount: () => listeners.size,
    emit(event: HermesGatewayEvent) {
      for (const listener of [...listeners]) listener(event);
    },
  };
}

const notRunningBridge = { running: false } as HermesGatewaysOptions["bridge"];

/** The whole set of hooks, wired the way a surface wires them. */
function useHarness(
  gateway: HermesGatewayClient,
  callbacks: Partial<
    Pick<SessionStreamOptions, "onTurnCompleted" | "onTurnEnded" | "onUnconsumedSteers">
  > = {},
) {
  const buffer = useLiveEventBuffer({ storedMessages: () => [] });
  const activity = useSessionActivity();
  const gateways = useHermesGateways({
    bridge: notRunningBridge,
    startBridge: async () => notRunningBridge,
  });
  const refreshSession = vi.fn(async () => true);
  const stream = useSessionStream({
    activity,
    buffer,
    gateways,
    refreshSession,
    sessionTitle: () => "Session",
    ...callbacks,
  });
  return { buffer, activity, gateways, stream, refreshSession, gateway };
}

let statuses: Array<{ sessionId?: string; status?: string; summary?: string }>;
function recordStatus(event: Event) {
  statuses.push((event as CustomEvent).detail);
}

beforeEach(() => {
  statuses = [];
  window.addEventListener(AGENT_SESSION_STATUS_EVENT, recordStatus);
});

afterEach(() => {
  window.removeEventListener(AGENT_SESSION_STATUS_EVENT, recordStatus);
  vi.useRealTimers();
});

describe("useSessionActivity", () => {
  it("keeps a session inside a tool call until every started call completes", () => {
    const { result } = renderHook(() => useSessionActivity());
    const start = { type: "tool.start", payload: { tool_id: "a" } };
    act(() => {
      result.current.updateSessionToolCallActivity("s1", start, "start");
      result.current.updateSessionToolCallActivity("s1", start, "start");
    });
    expect(result.current.toolCallSessionIds.has("s1")).toBe(true);
    let open = true;
    act(() => {
      open = result.current.updateSessionToolCallActivity(
        "s1",
        { type: "tool.complete", payload: { tool_id: "a" } },
        "complete",
      );
    });
    expect(open).toBe(true);
    act(() => {
      open = result.current.updateSessionToolCallActivity(
        "s1",
        { type: "tool.complete", payload: { tool_id: "a" } },
        "complete",
      );
    });
    expect(open).toBe(false);
    expect(result.current.toolCallSessionIds.has("s1")).toBe(false);
  });

  it("does not hand out a new set when a flag does not change", () => {
    const { result } = renderHook(() => useSessionActivity());
    act(() => result.current.setSessionWorking("s1", true));
    const working = result.current.workingSessionIds;
    act(() => result.current.setSessionWorking("s1", true));
    expect(result.current.workingSessionIds).toBe(working);
  });

  it("clears a session and reports what is still active elsewhere", () => {
    const { result } = renderHook(() =>
      useSessionActivity({ workingSessionIds: ["s1", "s2"], waitingSessionIds: ["s3"] }),
    );
    let counts: { activeCount: number; needsUserCount: number } | undefined;
    act(() => {
      counts = result.current.clearSessionActivity("s1");
    });
    expect(counts).toEqual({ activeCount: 2, needsUserCount: 1 });
    expect(result.current.isSessionBusy("s1")).toBe(false);
    expect(result.current.isSessionBusy("s3")).toBe(true);
  });

  it("moves the flags of a provisional session to its stored id", () => {
    const { result } = renderHook(() => useSessionActivity({ workingSessionIds: ["draft"] }));
    act(() => result.current.moveSessionActivity("draft", "stored"));
    expect([...result.current.workingSessionIds]).toEqual(["stored"]);
  });

  it("maps frames to the session status they imply", () => {
    expect(agentStatusFromHermesEvent({ type: "approval.request" })).toBe("waitingForUser");
    expect(agentStatusFromHermesEvent({ type: "tool.progress" })).toBe("running");
    expect(agentStatusFromHermesEvent({ type: "message.complete" })).toBe("completed");
    expect(agentStatusFromHermesEvent({ type: "error" })).toBe("failed");
    expect(agentStatusFromHermesEvent({ type: "message.delta" })).toBeUndefined();
  });
});

describe("useLiveEventBuffer", () => {
  it("buffers a streamed delta to the next frame and flushes anything else", () => {
    vi.useFakeTimers();
    const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => {
      return window.setTimeout(() => callback(0), 16) as unknown as number;
    });
    const { result } = renderHook(() => useLiveEventBuffer({ storedMessages: () => [] }));
    act(() => {
      result.current.appendLiveEvent("s1", {
        type: "message.delta",
        payload: { text: "Hel" },
        receivedAt: new Date().toISOString(),
      });
    });
    // The ref has the frame at once; the render waits for the animation frame.
    expect(result.current.liveEventsRef.current.s1).toHaveLength(1);
    expect(result.current.liveEvents.s1).toBeUndefined();
    act(() => {
      vi.advanceTimersByTime(20);
    });
    expect(result.current.liveEvents.s1).toHaveLength(1);
    act(() => {
      result.current.pushLiveEvent("s1", { type: "approval.response", payload: {} });
    });
    expect(result.current.liveEvents.s1).toHaveLength(2);
    raf.mockRestore();
  });
});

describe("useSessionStream", () => {
  it("keeps the subscription after the turn ends, so a turn the gateway starts is seen", () => {
    const fake = fakeGateway();
    const onTurnCompleted = vi.fn();
    const onTurnEnded = vi.fn();
    const { result } = renderHook(() => useHarness(fake.client, { onTurnCompleted, onTurnEnded }));
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });

    act(() => fake.emit({ type: "message.start", session_id: "rt-1" }));
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(true);

    // A frame for another session is not this session's.
    act(() => fake.emit({ type: "approval.request", session_id: "other" }));
    expect(result.current.activity.waitingSessionIds.has("s1")).toBe(false);

    act(() => fake.emit({ type: "message.complete", session_id: "rt-1" }));
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(false);
    expect(onTurnCompleted).toHaveBeenCalledWith("s1");
    expect(onTurnEnded).toHaveBeenCalledWith("s1");
    expect(statuses.at(-1)).toMatchObject({ sessionId: "s1", status: "completed" });

    // ADR-0016: a background job finishing chains a turn on its own.
    act(() => fake.emit({ type: "message.start", session_id: "rt-1" }));
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(true);
    expect(fake.listenerCount()).toBe(1);
  });

  it("fetches a turn that ended unseen when the next one starts", () => {
    const fake = fakeGateway();
    const refreshSession = vi.fn(async () => true);
    const { result } = renderHook(() => {
      const buffer = useLiveEventBuffer({ storedMessages: () => [] });
      const activity = useSessionActivity();
      const gateways = useHermesGateways({
        bridge: notRunningBridge,
        startBridge: async () => notRunningBridge,
      });
      const stream = useSessionStream({
        activity,
        buffer,
        gateways,
        refreshSession,
        sessionTitle: () => "Session",
      });
      return { stream };
    });
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    act(() => fake.emit({ type: "message.start", session_id: "rt-1" }));
    act(() => fake.emit({ type: "message.delta", session_id: "rt-1", payload: { text: "Un" } }));
    refreshSession.mockClear();
    // Its terminal frame never came: the next turn's start ends it unseen.
    act(() => fake.emit({ type: "message.start", session_id: "rt-1" }));
    expect(refreshSession).toHaveBeenCalledWith("s1");
  });

  it("leaves a Code mode chat on a socket of its own alone when the shared one drops", async () => {
    // Its socket lost nothing: resumed there, what streamed between Hermes
    // reading its `inflight` and answering would come ahead of the answer
    // and read as another turn (the plan Code audit of pass 6, N1').
    const own = fakeGateway();
    let reconnected: (client: HermesGatewayClient) => void = () => {};
    const resolveRuntimeSession = vi.fn(async () => ({
      gateway: own.client,
      runtimeSessionId: "rt-1",
    }));
    const gateways = {
      runtimeSessionIdsRef: { current: { s1: "rt-1" } },
      ensureHermesGateway: () =>
        new Promise<HermesGatewayClient>((resolve) => {
          reconnected = resolve;
        }),
      resolveRuntimeSession,
      hasOwnSocket: (sessionId: string) => sessionId === "s1",
    } as unknown as HermesGateways;
    const { result } = renderHook(() => {
      const buffer = useLiveEventBuffer({ storedMessages: () => [] });
      const activity = useSessionActivity();
      const stream = useSessionStream({
        activity,
        buffer,
        gateways,
        refreshSession: async () => true,
        sessionTitle: () => "Session",
      });
      return { buffer, stream };
    });
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: own.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    act(() => own.emit({ type: "message.start", session_id: "rt-1" }));
    act(() => own.emit({ type: "message.delta", session_id: "rt-1", payload: { text: "Un" } }));
    let recovery: Promise<void> = Promise.resolve();
    act(() => {
      recovery = result.current.stream.recoverFromGatewayClose(false);
    });
    // The shared gateway is still reconnecting: the chat streams on.
    act(() => own.emit({ type: "message.delta", session_id: "rt-1", payload: { text: " deux" } }));
    const text = () =>
      (result.current.buffer.liveEventsRef.current.s1 ?? [])
        .filter((frame) => frame.type === "message.delta")
        .map((frame) => String((frame.payload as { text?: string }).text))
        .join("");
    expect(text()).toBe("Un deux");
    await act(async () => {
      reconnected(fakeGateway().client);
      await recovery;
    });
    expect(resolveRuntimeSession).not.toHaveBeenCalled();
    expect(text()).toBe("Un deux");
  });

  it("resumes a Code mode chat whose own socket died with the shared one", async () => {
    // A socket killed outright reads open until its close is handled: which
    // sockets live is read once the shared one is back, every close handled.
    let ownOpen = true;
    let reconnected: (client: HermesGatewayClient) => void = () => {};
    const shared = fakeGateway(() => ({ session_id: "rt-2" }));
    const resolveRuntimeSession = vi.fn(async () => ({
      gateway: shared.client,
      runtimeSessionId: "rt-2",
    }));
    const gateways = {
      runtimeSessionIdsRef: { current: { s1: "rt-1" } },
      ensureHermesGateway: () =>
        new Promise<HermesGatewayClient>((resolve) => {
          reconnected = resolve;
        }),
      resolveRuntimeSession,
      hasOwnSocket: () => ownOpen,
    } as unknown as HermesGateways;
    const { result } = renderHook(() => {
      const buffer = useLiveEventBuffer({ storedMessages: () => [] });
      const activity = useSessionActivity();
      const stream = useSessionStream({
        activity,
        buffer,
        gateways,
        refreshSession: async () => true,
        sessionTitle: () => "Session",
      });
      return { stream };
    });
    let recovery: Promise<void> = Promise.resolve();
    act(() => {
      recovery = result.current.stream.recoverFromGatewayClose(false);
    });
    ownOpen = false;
    await act(async () => {
      reconnected(shared.client);
      await recovery;
    });
    expect(resolveRuntimeSession).toHaveBeenCalledWith("s1", shared.client, { forceRefresh: true });
  });

  it("plays held frames as they came when the resume does not answer in time", async () => {
    // A runtime that binds the session to the new socket but never answers:
    // its frames stream on after RESUME_PATIENCE_MS, and the late answer is
    // dropped (applied, it would read them as another turn's).
    vi.useFakeTimers();
    const shared = fakeGateway();
    let answer: (value: unknown) => void = () => {};
    const resolveRuntimeSession = vi.fn(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const gateways = {
      runtimeSessionIdsRef: { current: { s1: "rt-1" } },
      ensureHermesGateway: async () => shared.client,
      resolveRuntimeSession,
      hasOwnSocket: () => false,
    } as unknown as HermesGateways;
    const { result } = renderHook(() => {
      const buffer = useLiveEventBuffer({ storedMessages: () => [] });
      const activity = useSessionActivity();
      const stream = useSessionStream({
        activity,
        buffer,
        gateways,
        refreshSession: async () => true,
        sessionTitle: () => "Session",
      });
      return { buffer, stream };
    });
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: shared.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    act(() => shared.emit({ type: "message.start", session_id: "rt-1" }));
    act(() => shared.emit({ type: "message.delta", session_id: "rt-1", payload: { text: "Un" } }));
    let recovery: Promise<void> = Promise.resolve();
    await act(async () => {
      recovery = result.current.stream.recoverFromGatewayClose(false);
      await vi.advanceTimersByTimeAsync(0);
    });
    act(() =>
      shared.emit({ type: "message.delta", session_id: "rt-1", payload: { text: " deux" } }),
    );
    const text = () =>
      (result.current.buffer.liveEventsRef.current.s1 ?? [])
        .filter((frame) => frame.type === "message.delta")
        .map((frame) => String((frame.payload as { text?: string }).text))
        .join("");
    // Held while the resume may still answer: five seconds, no less (a
    // resume answers in tens of ms, and a release before it brings E1 back)
    // and no more (the stream stands still meanwhile).
    expect(RESUME_PATIENCE_MS).toBe(5000);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4999);
    });
    expect(text()).toBe("Un");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
      await recovery;
    });
    expect(text()).toBe("Un deux");
    // The late answer changes nothing: no new turn, the text in one piece.
    await act(async () => {
      answer({
        gateway: shared.client,
        runtimeSessionId: "rt-1",
        resumed: { running: true, inflight: { user: "", assistant: "U" } },
      });
      await vi.advanceTimersByTimeAsync(0);
    });
    act(() =>
      shared.emit({ type: "message.delta", session_id: "rt-1", payload: { text: " trois" } }),
    );
    expect(text()).toBe("Un deux trois");
    expect(new Set(result.current.buffer.liveEventsRef.current.s1?.map((f) => f.turn))).toEqual(
      new Set(["0:1"]),
    );
  });

  it("applies a resume that answers just within the wait, frames held until then", async () => {
    // The answer at 4 999 ms is the resume's: the frames that came before it
    // play after the resync, in the new connection (E1).
    vi.useFakeTimers();
    const shared = fakeGateway();
    const resolveRuntimeSession = vi.fn(
      () =>
        new Promise((resolve) =>
          setTimeout(
            () =>
              resolve({
                gateway: shared.client,
                runtimeSessionId: "rt-1",
                resumed: {
                  running: true,
                  message_count: 0,
                  inflight: { user: "", assistant: "Un" },
                },
              }),
            4999,
          ),
        ),
    );
    const gateways = {
      runtimeSessionIdsRef: { current: { s1: "rt-1" } },
      ensureHermesGateway: async () => shared.client,
      resolveRuntimeSession,
      hasOwnSocket: () => false,
    } as unknown as HermesGateways;
    const { result } = renderHook(() => {
      const buffer = useLiveEventBuffer({ storedMessages: () => [] });
      const activity = useSessionActivity();
      const stream = useSessionStream({
        activity,
        buffer,
        gateways,
        refreshSession: async () => true,
        sessionTitle: () => "Session",
      });
      return { buffer, stream };
    });
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: shared.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    act(() => shared.emit({ type: "message.start", session_id: "rt-1" }));
    act(() => shared.emit({ type: "message.delta", session_id: "rt-1", payload: { text: "Un" } }));
    let recovery: Promise<void> = Promise.resolve();
    await act(async () => {
      recovery = result.current.stream.recoverFromGatewayClose(false);
      await vi.advanceTimersByTimeAsync(0);
    });
    act(() =>
      shared.emit({ type: "message.delta", session_id: "rt-1", payload: { text: " deux" } }),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4999);
      await recovery;
    });
    const deltas = (result.current.buffer.liveEventsRef.current.s1 ?? []).filter(
      (frame) => frame.type === "message.delta",
    );
    expect(deltas.map((frame) => String((frame.payload as { text?: string }).text)).join("")).toBe(
      "Un deux",
    );
    // The held delta came after the resync: the new connection's.
    expect(deltas.at(-1)?.epoch).toBe(1);
  });

  it("calls the turn-end callbacks of the latest render, not the attaching one", () => {
    const fake = fakeGateway();
    const first = vi.fn();
    const latest = vi.fn();
    const { result, rerender } = renderHook(
      ({ onTurnEnded }) => useHarness(fake.client, { onTurnEnded }),
      { initialProps: { onTurnEnded: first } },
    );
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    rerender({ onTurnEnded: latest });

    act(() => fake.emit({ type: "message.start", session_id: "rt-1" }));
    act(() => fake.emit({ type: "message.complete", session_id: "rt-1" }));
    expect(first).not.toHaveBeenCalled();
    expect(latest).toHaveBeenCalledWith("s1");
  });

  it("replaces the previous subscription instead of stacking a second one", () => {
    const fake = fakeGateway();
    const { result } = renderHook(() => useHarness(fake.client));
    const attach = () =>
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    act(() => {
      attach();
      attach();
    });
    expect(fake.listenerCount()).toBe(1);
    act(() => fake.emit({ type: "status.update", session_id: "rt-1", payload: {} }));
    expect(result.current.buffer.liveEventsRef.current.s1).toHaveLength(1);
  });

  it("hands back a steer no tool drained, and drops one a tool consumed", () => {
    const fake = fakeGateway();
    const onUnconsumedSteers = vi.fn();
    const { result } = renderHook(() => useHarness(fake.client, { onUnconsumedSteers }));
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    const consumed = result.current.stream.recordPendingSteer("s1", "use the tests");
    result.current.stream.recordPendingSteer("s1", "and the docs");
    consumed.accepted = true;
    act(() => fake.emit({ type: "tool.complete", session_id: "rt-1", payload: { tool_id: "t" } }));
    // Only the first was accepted by Hermes, so only it was drained.
    act(() => fake.emit({ type: "message.complete", session_id: "rt-1" }));
    expect(onUnconsumedSteers).toHaveBeenCalledWith("s1", "and the docs");
  });

  it("drops pending steers when the turn fails", () => {
    const fake = fakeGateway();
    const onUnconsumedSteers = vi.fn();
    const { result } = renderHook(() => useHarness(fake.client, { onUnconsumedSteers }));
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    result.current.stream.recordPendingSteer("s1", "never mind");
    act(() => fake.emit({ type: "error", session_id: "rt-1", payload: { message: "boom" } }));
    expect(onUnconsumedSteers).not.toHaveBeenCalled();
    expect(result.current.stream.pendingSteerBySessionIdRef.current.s1).toBeUndefined();
  });

  it("tells Code mode's timeline that a failed turn ended too", () => {
    tauri.invoke.mockClear();
    const fake = fakeGateway();
    const { result } = renderHook(() => useHarness(fake.client));
    act(() => {
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    act(() => fake.emit({ type: "error", session_id: "rt-1", payload: { message: "boom" } }));
    expect(tauri.invoke).toHaveBeenCalledWith("code_timeline_turn_ended", {
      request: { sessionId: "s1" },
    });
  });
});

describe("useHermesGateways", () => {
  it("reuses the memoized runtime id, resumes otherwise, and forgets a dead one", async () => {
    let resumeAnswer: () => unknown = () => ({ session_id: "rt-2" });
    const fake = fakeGateway((method) => {
      if (method === "session.resume") return resumeAnswer();
      return {};
    });
    const { result } = renderHook(() =>
      useHermesGateways({
        bridge: notRunningBridge,
        startBridge: async () => notRunningBridge,
        initialRuntimeSessionIds: { s1: "rt-1" },
      }),
    );

    await expect(result.current.resolveRuntimeSession("s1", fake.client)).resolves.toMatchObject({
      runtimeSessionId: "rt-1",
    });
    expect(fake.requests).toHaveLength(0);

    let resolved: { runtimeSessionId: string } | undefined;
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession("s1", fake.client, {
        forceRefresh: true,
      });
    });
    expect(resolved?.runtimeSessionId).toBe("rt-2");
    expect(result.current.runtimeSessionIds.s1).toBe("rt-2");

    resumeAnswer = () => {
      throw new Error("Hermes API returned 404: Session not found");
    };
    let failure: unknown;
    await act(async () => {
      failure = await result.current
        .resolveRuntimeSession("s1", fake.client, { forceRefresh: true })
        .catch((err: unknown) => err);
    });
    expect((failure as Error).message).toBe(sessionRuntimeGoneMessage());
    expect(result.current.runtimeSessionIds.s1).toBeUndefined();
  });
});

describe("useSessionRunReconciler", () => {
  function useReconciler(
    snapshot: () => { live: Set<string>; reachableModes: Set<boolean> },
    transcriptDone = false,
  ) {
    const activity = useSessionActivity({ workingSessionIds: ["s1"] });
    const reconciler = useSessionRunReconciler({
      activity,
      liveRuntimeSessionsForModes: async () => snapshot(),
      runtimeSnapshotHasSession: (current, sessionId) => current.live.has(sessionId),
      liveErrorsOfCurrentTurn: () => [],
      transcript: () =>
        transcriptDone
          ? [
              { id: "u", role: "user", content: "hi" },
              { id: "a", role: "assistant", content: "hello" },
            ]
          : [],
      sessionTitle: () => "Session",
      pollEnabled: false,
      refreshSession: async () => true,
    });
    return { activity, reconciler };
  }

  it("ends a run only after the runtime has missed it twice", async () => {
    const { result } = renderHook(() =>
      useReconciler(() => ({ live: new Set(), reachableModes: new Set([false]) })),
    );
    await act(async () => {
      await result.current.reconciler.reconcileWorkingSessionsAgainstRuntime();
    });
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(true);
    await act(async () => {
      await result.current.reconciler.reconcileWorkingSessionsAgainstRuntime();
    });
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(false);
    expect(statuses.at(-1)).toMatchObject({ sessionId: "s1", status: "completed" });
  });

  it("keeps a run the runtime still lists", async () => {
    const { result } = renderHook(() =>
      useReconciler(() => ({ live: new Set(["s1"]), reachableModes: new Set([false]) })),
    );
    for (let poll = 0; poll < 3; poll += 1) {
      await act(async () => {
        await result.current.reconciler.reconcileWorkingSessionsAgainstRuntime();
      });
    }
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(true);
  });

  it("falls back to a closed transcript only when the runtime cannot be asked", async () => {
    const { result } = renderHook(() =>
      useReconciler(() => ({ live: new Set(), reachableModes: new Set() }), true),
    );
    await act(async () => {
      await result.current.reconciler.reconcileWorkingSessionsAgainstRuntime();
    });
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(false);
  });
});

describe("useSessionCommands", () => {
  function useCommands(gateway: HermesGatewayClient) {
    const harness = useHarness(gateway);
    const commands = useSessionCommands({
      gateways: harness.gateways,
      activity: harness.activity,
      buffer: harness.buffer,
      stream: harness.stream,
      sessionTitle: () => "Session",
      refreshSession: async () => true,
    });
    return { ...harness, commands };
  }

  it("replays a turn once on a fresh runtime when the old one is gone", async () => {
    const fake = fakeGateway((method, params) => {
      if (method === "prompt.submit" && params.session_id === "rt-dead") {
        throw new Error("Hermes API returned 404: Session not found");
      }
      if (method === "session.resume") return { session_id: "rt-live" };
      return {};
    });
    const { result } = renderHook(() => useCommands(fake.client));
    const reattach = vi.fn(async () => {});
    const afterSubmit = vi.fn(async () => {});
    await act(async () => {
      await result.current.commands.runPromptTurn({
        gateway: fake.client,
        runtimeSessionId: "rt-dead",
        storedSessionId: "s1",
        sessionDisplayTitle: "Session",
        displayContent: "hello",
        promptSubmitContent: "hello",
        liveErrorsBeforeSend: [],
        acquireGateway: async () => fake.client,
        reattach,
        afterSubmit,
      });
    });
    const submits = fake.requests.filter((request) => request.method === "prompt.submit");
    expect(submits.map((request) => request.params.session_id)).toEqual(["rt-dead", "rt-live"]);
    expect(reattach).toHaveBeenCalledWith(fake.client, "rt-live");
    expect(afterSubmit).toHaveBeenCalledTimes(1);
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(true);
  });

  it("forgets the prompt a rejected submit recorded: the next turn is not its", async () => {
    const fake = fakeGateway((method) => {
      if (method === "prompt.submit") throw new Error("upstream refused");
      return {};
    });
    const { result } = renderHook(() => useCommands(fake.client));
    act(() => {
      result.current.buffer.dropFinishedLiveTurns("s1", false, { id: "pending:1", text: "hello" });
    });
    await act(async () => {
      await result.current.commands
        .runPromptTurn({
          gateway: fake.client,
          runtimeSessionId: "rt-1",
          storedSessionId: "s1",
          sessionDisplayTitle: "Session",
          displayContent: "hello",
          promptSubmitContent: "hello",
          liveErrorsBeforeSend: [],
          acquireGateway: async () => fake.client,
        })
        .catch(() => undefined);
    });
    // A turn the gateway starts on its own afterwards runs a prompt of its own.
    act(() => {
      result.current.buffer.receiveFrame(
        "s1",
        { type: "message.start", session_id: "rt-1", receivedAt: new Date().toISOString() },
        false,
      );
    });
    expect(result.current.buffer.liveEventsRef.current.s1?.at(-1)?.prompt).toBeUndefined();
  });

  it("keeps the running turn when the gateway answers busy", async () => {
    const fake = fakeGateway((method) => {
      if (method === "prompt.submit") throw new HermesGatewayError("session busy", 4009);
      return {};
    });
    const { result } = renderHook(() => useCommands(fake.client));
    const onRejected = vi.fn();
    let failure: unknown;
    await act(async () => {
      failure = await result.current.commands
        .runPromptTurn({
          gateway: fake.client,
          runtimeSessionId: "rt-1",
          storedSessionId: "s1",
          sessionDisplayTitle: "Session",
          displayContent: "again",
          promptSubmitContent: "again",
          liveErrorsBeforeSend: [],
          acquireGateway: async () => fake.client,
          onRejected,
        })
        .catch((err: unknown) => err);
    });
    expect(failure).toBeInstanceOf(HermesGatewayError);
    expect(onRejected).toHaveBeenCalledTimes(1);
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(true);
    expect(fake.listenerCount()).toBe(1);
  });

  it("stops at once and detaches before the interrupt answers", async () => {
    const fake = fakeGateway();
    const { result } = renderHook(() => useCommands(fake.client));
    act(() => {
      result.current.activity.setSessionWorking("s1", true);
      result.current.stream.attachSessionEventListener({
        gateway: fake.client,
        runtimeSessionId: "rt-1",
        sessionDisplayTitle: "Session",
        storedSessionId: "s1",
      });
    });
    await act(async () => {
      await result.current.commands.stopHermesSession("s1");
    });
    expect(result.current.activity.workingSessionIds.has("s1")).toBe(false);
    expect(fake.listenerCount()).toBe(0);
    expect(statuses.at(-1)).toMatchObject({ sessionId: "s1", status: "cancelled" });
  });
});

describe("useSessionApprovals", () => {
  function useApprovals(gateway: HermesGatewayClient, setError = vi.fn()) {
    const harness = useHarness(gateway);
    const approvals = useSessionApprovals({
      gateways: { ensureHermesGateway: async () => gateway },
      buffer: harness.buffer,
      stream: harness.stream,
      activity: harness.activity,
      setError,
    });
    return { ...harness, approvals, setError };
  }

  it("answers on the gateway and shows the answer at once", async () => {
    const fake = fakeGateway();
    const { result } = renderHook(() => useApprovals(fake.client));
    await act(async () => {
      await result.current.approvals.respondToApproval("s1", "rt-1", "req-1", "once");
    });
    expect(fake.requests).toEqual([
      { method: "approval.respond", params: { session_id: "rt-1", choice: "once" } },
    ]);
    expect(result.current.buffer.liveEvents.s1?.at(-1)).toMatchObject({
      type: "approval.response",
      payload: { request_id: "req-1", choice: "once" },
    });
    expect(result.current.approvals.approvalSubmitting["req-1"]).toBeUndefined();
  });

  // Lot C6.2 (pass 2): the runtime takes a reply from here for its oldest
  // approval waiting; a card the phone answered is the next one's, never
  // answered again from the desk.
  it("sends nothing for a card the phone already answered", async () => {
    const fake = fakeGateway();
    const setError = vi.fn();
    rememberAnsweredOnPhone("req-phone");
    const { result } = renderHook(() => useApprovals(fake.client, setError));
    await act(async () => {
      await result.current.approvals.respondToApproval("s1", "rt-1", "req-phone", "once");
    });
    expect(fake.requests).toEqual([]);
    expect(setError).toHaveBeenCalledWith("This approval was answered on your phone.", {
      sessionId: "rt-1",
    });
  });

  it("retires a request whose runtime is gone and says why", async () => {
    const fake = fakeGateway(() => {
      throw new Error("Hermes API returned 404: Session not found");
    });
    const setError = vi.fn();
    const { result } = renderHook(() => useApprovals(fake.client, setError));
    act(() => result.current.activity.setSessionWaiting("s1", true));
    await act(async () => {
      await result.current.approvals.respondToApproval("s1", "s1", "req-1", "deny");
    });
    expect(result.current.activity.waitingSessionIds.has("s1")).toBe(false);
    expect(setError).toHaveBeenLastCalledWith(
      "This session has ended, so the request can no longer be answered.",
      { sessionId: "s1" },
    );
  });

  it("says when the app could not keep a check's always, never swallows it", async () => {
    const fake = fakeGateway();
    const setError = vi.fn();
    const { result } = renderHook(() => useApprovals(fake.client, setError));
    rememberCheckRule(
      "rt-1",
      "req-9",
      "plugin_rule:subrosa_checks:0123456789abcdef",
      `subrosa-check-approval ${JSON.stringify({ kind: "check", id: "script:test", command: "pnpm run test", folder: "/w", fingerprint: "0123456789abcdef" })}`,
    );
    tauri.invoke.mockRejectedValueOnce(
      new Error("This check is no longer what the folder declares"),
    );
    await act(async () => {
      await result.current.approvals.respondToApproval("s1", "rt-1", "req-9", "always");
    });
    await waitFor(() =>
      expect(setError).toHaveBeenCalledWith(
        "Sub Rosa could not keep this check confirmed: This check is no longer what the folder declares",
        { sessionId: "rt-1" },
      ),
    );
  });

  it("keeps a code rule's always as the person edited it, and tells the runtime once", async () => {
    const fake = fakeGateway();
    const { result } = renderHook(() => useApprovals(fake.client));
    const card = {
      tool: "terminal",
      command: "git checkout -b x",
      proposals: [{ tool: "terminal", pattern: "git checkout *", subject: "git checkout -b x" }],
      keepable: true,
      sandboxed: true,
    };
    rememberRuleApproval(
      "rt-1",
      "req-r",
      "plugin_rule:subrosa_rule:0123456789abcdef",
      `subrosa-rule-approval ${JSON.stringify(card)}`,
    );
    setRuleEdit("rt-1", "req-r", 0, "git checkout -b *");
    tauri.invoke.mockClear();
    await act(async () => {
      await result.current.approvals.respondToApproval("s1", "rt-1", "req-r", "always");
    });
    // The runtime approves this request once; the rule covers the next ones.
    expect(fake.requests).toEqual([
      { method: "approval.respond", params: { session_id: "rt-1", choice: "once" } },
    ]);
    expect(result.current.buffer.liveEvents.s1?.at(-1)).toMatchObject({
      payload: { request_id: "req-r", choice: "always" },
    });
    await waitFor(() =>
      expect(tauri.invoke).toHaveBeenCalledWith("code_rules_keep", {
        rules: [{ tool: "terminal", pattern: "git checkout -b *", subject: "git checkout -b x" }],
      }),
    );
  });
});
