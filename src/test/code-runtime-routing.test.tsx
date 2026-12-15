// A chat in Code mode runs in a runtime of its own (lot C4.1b): its RPCs go
// through that runtime's gateway, a refusal of the app is never routed
// through the shared runtime, and its own runtime is asked whether its turn
// still runs.

import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HermesGatewayClient } from "../lib/hermes-gateway";
import {
  type HermesGatewaysOptions,
  useHermesGateways,
} from "../lib/hermes-control-plane/use-hermes-gateways";

vi.mock("@tauri-apps/api/event", () => ({ emit: vi.fn(), listen: vi.fn() }));
const tauri = vi.hoisted(() => ({
  invoke: vi.fn(async (_command: string, _args?: unknown): Promise<unknown> => undefined),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));

// The own runtime's gateway: every instance answers a resume with its id.
const own = vi.hoisted(() => ({
  instances: [] as Array<{ url?: string; closed: boolean; open?: boolean; requests: string[] }>,
  closeHandlers: [] as Array<() => void>,
  activeList: (): unknown => ({ sessions: [{ id: "own-rt", status: "running" }] }),
}));
vi.mock("../lib/hermes-gateway", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/hermes-gateway")>();
  class FakeClient {
    state = {
      url: undefined as string | undefined,
      closed: false,
      open: false,
      requests: [] as string[],
    };
    constructor() {
      own.instances.push(this.state);
    }
    async connect(url: string) {
      this.state.url = url;
      this.state.open = true;
    }
    isOpen() {
      return this.state.open;
    }
    close() {
      this.state.closed = true;
      this.state.open = false;
    }
    onClose(handler: () => void) {
      own.closeHandlers.push(handler);
      return () => {};
    }
    onEvent() {
      return () => {};
    }
    async request(method: string) {
      this.state.requests.push(method);
      if (method === "session.resume") return { session_id: "own-rt" };
      if (method === "session.active_list") return own.activeList();
      return {};
    }
  }
  return { ...actual, HermesGatewayClient: FakeClient };
});

const notRunningBridge = { running: false } as HermesGatewaysOptions["bridge"];

function sharedGateway() {
  const requests: string[] = [];
  const client = {
    async request(method: string) {
      requests.push(method);
      if (method === "session.resume") return { session_id: "shared-rt" };
      return {};
    },
  } as unknown as HermesGatewayClient;
  return { client, requests };
}

function hook() {
  return renderHook(() =>
    useHermesGateways({
      bridge: notRunningBridge,
      startBridge: async () => notRunningBridge,
      initialRuntimeSessionIds: { s1: "shared-rt" },
    }),
  );
}

function ownRuntime(url: string | null) {
  tauri.invoke.mockImplementation(async (command: string) => {
    if (command === "code_runtime_connect") {
      return { connection: url ? { wsUrl: url } : null, runId: url ? "run-1" : null };
    }
    return undefined;
  });
}

beforeEach(() => {
  // The app's bridge is there (its calls are the mocked `invoke`).
  (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
  own.instances.length = 0;
  own.closeHandlers.length = 0;
  own.activeList = () => ({ sessions: [{ id: "own-rt", status: "running" }] });
  tauri.invoke.mockReset();
});

describe("a Code mode chat's own runtime", () => {
  it("resumes the chat on its own runtime, not on the memoized shared one", async () => {
    ownRuntime("ws://127.0.0.1:9/api/ws?token=t");
    const shared = sharedGateway();
    const { result } = hook();
    let resolved: { gateway: HermesGatewayClient; runtimeSessionId: string } | undefined;
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession("s1", shared.client);
    });
    expect(resolved?.runtimeSessionId).toBe("own-rt");
    expect(shared.requests).toEqual([]);
    expect(own.instances).toHaveLength(1);
    expect(own.instances[0]?.url).toBe("ws://127.0.0.1:9/api/ws?token=t");
    expect(own.instances[0]?.requests).toContain("session.resume");
    // The next call reuses it, without another resume.
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession("s1", shared.client);
    });
    expect(resolved?.runtimeSessionId).toBe("own-rt");
    expect(own.instances[0]?.requests.filter((m) => m === "session.resume")).toHaveLength(1);
  });

  it("keeps the shared runtime for a chat without one, and its memo", async () => {
    ownRuntime(null);
    const shared = sharedGateway();
    const { result } = hook();
    let resolved: { gateway: HermesGatewayClient; runtimeSessionId: string } | undefined;
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession("s1", shared.client);
    });
    expect(resolved?.gateway).toBe(shared.client);
    expect(resolved?.runtimeSessionId).toBe("shared-rt");
    expect(own.instances).toHaveLength(0);
  });

  it("goes back to the shared runtime once Code mode stops, and closes its socket", async () => {
    ownRuntime("ws://127.0.0.1:9/api/ws?token=t");
    const shared = sharedGateway();
    const { result } = hook();
    await act(async () => {
      await result.current.resolveRuntimeSession("s1", shared.client);
    });
    ownRuntime(null);
    let resolved: { gateway: HermesGatewayClient; runtimeSessionId: string } | undefined;
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession("s1", shared.client);
    });
    expect(own.instances[0]?.closed).toBe(true);
    expect(resolved?.gateway).toBe(shared.client);
    expect(resolved?.runtimeSessionId).toBe("shared-rt");
    expect(shared.requests).toContain("session.resume");
  });

  it("never sends through the shared runtime when the app refuses the chat's own", async () => {
    tauri.invoke.mockImplementation(async (command: string) => {
      if (command === "code_runtime_connect") {
        throw { code: "code_runtime_limit", message: "Two chats in Code mode already run." };
      }
      return undefined;
    });
    const shared = sharedGateway();
    const { result } = hook();
    let failure: unknown;
    await act(async () => {
      failure = await result.current
        .resolveRuntimeSession("s1", shared.client)
        .catch((err: unknown) => err);
    });
    expect(failure).toMatchObject({ code: "code_runtime_limit" });
    expect(shared.requests).toEqual([]);
  });

  it("fails closed on an error without a code too (audit D4)", async () => {
    tauri.invoke.mockImplementation(async (command: string) => {
      if (command === "code_runtime_connect") throw new Error("the bridge went away");
      return undefined;
    });
    const shared = sharedGateway();
    const { result } = hook();
    let failure: unknown;
    await act(async () => {
      failure = await result.current
        .resolveRuntimeSession("s1", shared.client)
        .catch((err: unknown) => err);
    });
    expect((failure as Error).message).toBe("the bridge went away");
    expect(shared.requests).toEqual([]);
  });

  it("a drop of its own runtime concerns that chat alone (audit D8)", async () => {
    ownRuntime("ws://127.0.0.1:9/api/ws?token=t");
    const shared = sharedGateway();
    const { result } = hook();
    const recovery = vi.fn();
    result.current.gatewayCloseHandlerRef.current = recovery;
    await act(async () => {
      await result.current.resolveRuntimeSession("s1", shared.client);
    });
    expect(result.current.runtimeSessionIds.s1).toBe("own-rt");
    act(() => {
      for (const handler of own.closeHandlers) handler();
    });
    // The shared runtime's recovery (every chat's approvals re-marked) is
    // not started; this chat's memo goes, its next request asks again.
    expect(recovery).not.toHaveBeenCalled();
    expect(result.current.runtimeSessionIds.s1).toBeUndefined();
  });

  it("says a chat streams over a socket of its own only while that socket is open", async () => {
    // The shared socket's recovery leaves such a chat alone; one whose own
    // socket died with it is the shared recovery's to resume.
    ownRuntime("ws://127.0.0.1:9/api/ws?token=t");
    const shared = sharedGateway();
    const { result } = hook();
    expect(result.current.hasOwnSocket("s1")).toBe(false);
    await act(async () => {
      await result.current.resolveRuntimeSession("s1", shared.client);
    });
    expect(result.current.hasOwnSocket("s1")).toBe(true);
    // Dead, its close not handled yet (the shared one's came first).
    const state = own.instances[0] as { open?: boolean };
    state.open = false;
    expect(result.current.hasOwnSocket("s1")).toBe(false);
  });

  it("asks the chat's own runtime whether its turn still runs", async () => {
    ownRuntime("ws://127.0.0.1:9/api/ws?token=t");
    const shared = sharedGateway();
    const { result } = hook();
    await act(async () => {
      await result.current.gatewayForSession("s1", false);
    });
    own.activeList = () => {
      throw new Error("gone");
    };
    // The sandboxed mode itself does not answer here (no bridge): the own
    // runtime's chat is left to its transcript, not ended on a guess.
    const snapshot = await result.current.liveRuntimeSessionsForModes([false]);
    expect(snapshot.unreachableSessions?.has("s1")).toBe(true);
    own.activeList = () => ({ sessions: [{ id: "own-rt", status: "running" }] });
    const live = await result.current.liveRuntimeSessionsForModes([false]);
    expect(live.live.has("own-rt")).toBe(true);
    expect(shared.requests).toEqual([]);
  });
});
