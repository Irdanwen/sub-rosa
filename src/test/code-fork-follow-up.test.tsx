// The fork of a chat in Code mode receives its next messages (lot X2, second
// pass, ADR-0153 addendum). The real fork path (`branchFromMessage`) and the
// real gateways hook (`useHermesGateways`) run over a bridge that answers as
// Rust does: the window tells it of the fork, and a chat's runtime is asked
// of it by the chat's id. What the bridge decides lives in Rust's own tests
// (`code_runtime::branch_tests`); here the window's half is held: it tells
// Rust before it opens the fork, asks for the fork's own runtime, and resumes
// the FORK (never its source) on the runtime that holds it.

import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  type HermesGatewaysOptions,
  useHermesGateways,
} from "../lib/hermes-control-plane/use-hermes-gateways";
import { branchFromMessage, type TurnRewriteDeps } from "../lib/hermes-turn-rewrite-actions";
import type { HermesGatewayClient } from "../lib/hermes-gateway";
import type { HermesSessionMessage } from "../lib/tauri";

vi.mock("@tauri-apps/api/event", () => ({ emit: vi.fn(), listen: vi.fn() }));
const tauri = vi.hoisted(() => ({
  invoke: vi.fn(async (_command: string, _args?: unknown): Promise<unknown> => undefined),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke, convertFileSrc: (p: string) => p }));

const SOURCE = "20261201_090000_c0de01";
const FORK = "20261201_090500_fork01";
const RUN_WS = "ws://127.0.0.1:9/api/ws?token=run";

const runtime = vi.hoisted(() => ({
  clients: [] as Array<{ url?: string; requests: Array<{ method: string; params?: unknown }> }>,
}));
vi.mock("../lib/hermes-gateway", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/hermes-gateway")>();
  class FakeClient {
    state = {
      url: undefined as string | undefined,
      requests: [] as Array<{ method: string; params?: unknown }>,
    };
    constructor() {
      runtime.clients.push(this.state);
    }
    async connect(url: string) {
      this.state.url = url;
    }
    close() {}
    onClose() {
      return () => {};
    }
    onEvent() {
      return () => {};
    }
    async request(method: string, params?: unknown) {
      this.state.requests.push({ method, params });
      if (method === "session.resume") {
        const id = (params as { session_id: string }).session_id;
        return { session_id: `rt-${id}` };
      }
      return {};
    }
  }
  return { ...actual, HermesGatewayClient: FakeClient };
});

/** Rust's side of the contract, as far as the window can see it. */
function bridge(
  options: {
    /** Refused when asked, before the runtime makes the fork. */
    refuseCheck?: unknown;
    /** Refused when told, after it (a record that could not be written). */
    refuseTold?: unknown;
  } = {},
) {
  const forks = new Map<string, string>();
  tauri.invoke.mockImplementation(async (command: string, args?: unknown) => {
    const request = (args as { request: Record<string, string> } | undefined)?.request ?? {};
    // The same command is the check (no branch named yet) and the telling.
    if (command === "code_meeting_branched" && !request.branchSessionId) {
      if (options.refuseCheck) throw options.refuseCheck;
      return undefined;
    }
    if (command === "code_meeting_branched") {
      if (options.refuseTold) throw options.refuseTold;
      forks.set(request.branchSessionId ?? "", request.sourceSessionId ?? "");
      return undefined;
    }
    if (command === "code_runtime_connect") {
      const chat = forks.get(request.sessionId ?? "") ?? request.sessionId;
      return chat === SOURCE
        ? { connection: { wsUrl: RUN_WS }, runId: "run_x2" }
        : { connection: null, runId: null };
    }
    if (command === "hermes_bridge_sessions") {
      return { sessions: [{ id: FORK, parent_session_id: SOURCE }], total: 1 };
    }
    return undefined;
  });
  return forks;
}

const messages: HermesSessionMessage[] = [
  { id: "m-1", role: "user", content: "Fix the timeline test." },
  { id: "m-2", role: "assistant", content: "Done." },
];

function deps(opened: string[], asked: string[] = []): TurnRewriteDeps {
  const gateway = {
    request: vi.fn(async (method: string) => {
      asked.push(method);
      return method === "session.branch" ? { session_id: "rt-fork" } : {};
    }),
  } as unknown as HermesGatewayClient;
  return {
    withLiveSession: async (_id, call) => call(gateway, "rt-source"),
    isBusy: () => false,
    storedMessages: () => messages,
    replaceStoredMessages: () => undefined,
    send: vi.fn(async () => undefined),
    imagesReadable: async () => true,
    sessionModel: () => undefined,
    runtimeModel: (model) => model,
    knownSessionIds: () => new Set([SOURCE]),
    listSessions: async () => {
      asked.push("list sessions");
      return [
        { id: FORK, parent_session_id: SOURCE } as unknown as Awaited<
          ReturnType<TurnRewriteDeps["listSessions"]>
        >[number],
      ];
    },
    restoreDraft: vi.fn(),
    notice: vi.fn(),
    openBranch: vi.fn(async ({ storedSessionId }) => {
      opened.push(storedSessionId);
    }),
  };
}

const notRunning = { running: false } as HermesGatewaysOptions["bridge"];

function gateways() {
  return renderHook(() =>
    useHermesGateways({
      bridge: notRunning,
      startBridge: async () => notRunning,
      initialRuntimeSessionIds: {},
    }),
  );
}

function sharedClient() {
  const requests: string[] = [];
  const client = {
    async request(method: string) {
      requests.push(method);
      return { session_id: "shared-rt" };
    },
  } as unknown as HermesGatewayClient;
  return { client, requests };
}

beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
  runtime.clients.length = 0;
  tauri.invoke.mockReset();
});

describe("the fork of a chat in Code mode", () => {
  it("is told to Rust, opened, and then resumed on the runtime that holds it", async () => {
    bridge();
    const opened: string[] = [];
    const stored = await branchFromMessage(deps(opened), SOURCE, "m-1");
    expect(stored).toBe(FORK);
    expect(opened).toEqual([FORK]);

    const shared = sharedClient();
    const { result } = gateways();
    let resolved: { runtimeSessionId: string } | undefined;
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession(FORK, shared.client);
    });
    // The answer is the FORK's own session on the run's runtime, never the
    // shared runtime's and never its source's.
    expect(resolved?.runtimeSessionId).toBe(`rt-${FORK}`);
    expect(shared.requests).toEqual([]);
    const resumed = runtime.clients.flatMap((client) =>
      client.requests.filter((request) => request.method === "session.resume"),
    );
    expect(resumed.map((request) => (request.params as { session_id: string }).session_id)).toEqual(
      [FORK],
    );
    expect(runtime.clients.every((client) => client.url === RUN_WS)).toBe(true);
    // And the source still resumes there too: one runtime, two chats.
    await act(async () => {
      resolved = await result.current.resolveRuntimeSession(SOURCE, shared.client);
    });
    expect(resolved?.runtimeSessionId).toBe(`rt-${SOURCE}`);
  });

  it("Rust is told before the fork is opened", async () => {
    bridge();
    const order: string[] = [];
    const seams = deps([]);
    seams.openBranch = vi.fn(async () => {
      order.push("open");
    });
    const original = tauri.invoke.getMockImplementation();
    tauri.invoke.mockImplementation(async (command: string, args?: unknown) => {
      const named = (args as { request?: { branchSessionId?: string } } | undefined)?.request;
      if (command === "code_meeting_branched" && named?.branchSessionId) order.push("told");
      return original?.(command, args);
    });
    await branchFromMessage(seams, SOURCE, "m-1");
    expect(order).toEqual(["told", "open"]);
  });

  it("asks Rust first, and the runtime makes no fork Rust would refuse (the limit)", async () => {
    bridge({
      refuseCheck: { code: "code_branch_limit", message: "This run already has 16 branches." },
    });
    const opened: string[] = [];
    const asked: string[] = [];
    await expect(branchFromMessage(deps(opened, asked), SOURCE, "m-1")).rejects.toThrow(
      "This run already has 16 branches.",
    );
    // Nothing was made: the runtime was not asked, no session is left behind.
    expect(asked).toEqual([]);
    expect(opened).toEqual([]);
    // Rust was asked, and never told of a branch: none was made.
    const told = tauri.invoke.mock.calls.filter(
      ([command, args]) =>
        command === "code_meeting_branched" &&
        (args as { request: { branchSessionId?: string } }).request.branchSessionId,
    );
    expect(told).toEqual([]);
  });

  it("refuses a meeting's chat that has no runtime of its own, in a sentence, before anything", async () => {
    const sentence =
      "This chat started from a meeting and has no runtime of its own on this computer, so it cannot be branched. Your conversation is unchanged.";
    bridge({ refuseCheck: { code: "code_branch_meeting", message: sentence } });
    const asked: string[] = [];
    await expect(branchFromMessage(deps([], asked), SOURCE, "m-1")).rejects.toThrow(sentence);
    expect(asked).toEqual([]);
  });

  it("says it could not check, in the person's words, when Rust cannot answer", async () => {
    bridge({ refuseCheck: { code: "database_failed", message: "disk I/O error" } });
    const asked: string[] = [];
    const failure = branchFromMessage(deps([], asked), SOURCE, "m-1");
    await expect(failure).rejects.toThrow("The branch was not opened: Sub Rosa could not check");
    await expect(failure).rejects.not.toThrow("disk I/O");
    expect(asked).toEqual([]);
  });

  it("is not opened, and says why in Rust's own words, when Rust cannot keep it afterwards", async () => {
    bridge({
      refuseTold: {
        code: "code_branch_failed",
        message: "The branch was not opened: Sub Rosa could not keep it with its Code mode run.",
      },
    });
    const opened: string[] = [];
    await expect(branchFromMessage(deps(opened), SOURCE, "m-1")).rejects.toThrow(
      "Sub Rosa could not keep it with its Code mode run.",
    );
    expect(opened).toEqual([]);
  });

  it("asks Rust before it asks the runtime, in that order", async () => {
    bridge();
    const order: string[] = [];
    const original = tauri.invoke.getMockImplementation();
    tauri.invoke.mockImplementation(async (command: string, args?: unknown) => {
      const asked = (args as { request?: { branchSessionId?: string } } | undefined)?.request;
      if (command === "code_meeting_branched" && !asked?.branchSessionId) order.push("check");
      return original?.(command, args);
    });
    await branchFromMessage(deps([], order), SOURCE, "m-1");
    expect(order.slice(0, 2)).toEqual(["check", "session.branch"]);
  });
});
