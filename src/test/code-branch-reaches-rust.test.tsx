// A chat in Code mode branched in its run's own home (lot X2). The runtime
// makes the fork in that home, which the list of the two homes never reads
// (ADR-0146, fourth pass): the window used to fail with "Hermes did not
// return a branched session" before Rust heard of it. Here the real list
// (`listHermesSessions` over the real bindings) is asked, and the bridge
// answers as Rust does: a chat's branches come from where the chat lives.
import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: unknown) => invokeMock(command, args),
  convertFileSrc: (path: string) => path,
}));

import type { HermesGatewayClient } from "../lib/hermes-gateway";
import { listHermesSessions } from "../lib/hermes-adapter";
import { branchFromMessage, type TurnRewriteDeps } from "../lib/hermes-turn-rewrite-actions";
import type { HermesSessionMessage } from "../lib/tauri";

const SOURCE = "20261201_090000_c0de01";
const FORK = "20261201_090500_fork01";

/** The two homes' list holds the chat and nothing of its run's home. */
const TWO_HOMES = { sessions: [{ id: SOURCE, parent_session_id: null }], total: 1 };
/** The run's own home holds the fork, with its parent named. */
const RUN_HOME = { sessions: [{ id: FORK, parent_session_id: SOURCE }], total: 1 };

const messages: HermesSessionMessage[] = [
  { id: "m-1", role: "user", content: "Fix the timeline test." },
  { id: "m-2", role: "assistant", content: "Done." },
];

function deps(): TurnRewriteDeps {
  const gateway = {
    request: vi.fn(async (method: string) =>
      method === "session.branch" ? { session_id: "rt-fork" } : {},
    ),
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
    // The workspace's own seam, over the real adapter.
    listSessions: (branchesOf) => listHermesSessions({ branchesOf }),
    restoreDraft: vi.fn(),
    notice: vi.fn(),
    openBranch: vi.fn(async () => undefined),
  };
}

beforeEach(() => {
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (command: string, args?: unknown) => {
    if (command === "hermes_bridge_sessions") {
      const request = (args as { request: { branchesOf?: string } }).request;
      return request.branchesOf === SOURCE ? RUN_HOME : TWO_HOMES;
    }
    return undefined;
  });
});

describe("branching a chat in Code mode", () => {
  it("finds the fork in the run's home and tells Rust of it before opening it", async () => {
    const seams = deps();
    const stored = await branchFromMessage(seams, SOURCE, "m-1");
    expect(stored).toBe(FORK);
    // The first call names no branch yet (the check, before the runtime makes
    // one); the second tells Rust of the branch that was made.
    const calls = invokeMock.mock.calls.filter(([command]) => command === "code_meeting_branched");
    expect(calls[0]?.[1]).toEqual({ request: { sourceSessionId: SOURCE, checkOnly: true } });
    const told = calls[1];
    expect(told?.[1]).toEqual({
      request: { sourceSessionId: SOURCE, branchSessionId: FORK },
    });
    expect(seams.openBranch).toHaveBeenCalledWith(
      expect.objectContaining({ storedSessionId: FORK, sourceSessionId: SOURCE }),
    );
    // Rust heard of it before the window opened it.
    const order = invokeMock.mock.calls.map(([command]) => command);
    expect(order.indexOf("code_meeting_branched")).toBeGreaterThan(-1);
  });

  it("asks for the branches of that chat, and for no other", async () => {
    await branchFromMessage(deps(), SOURCE, "m-1");
    const asked = invokeMock.mock.calls
      .filter(([command]) => command === "hermes_bridge_sessions")
      .map(([, args]) => (args as { request: { branchesOf?: string } }).request.branchesOf);
    expect(asked).toEqual([SOURCE]);
  });

  it("still fails, saying so, when no fork is found anywhere", async () => {
    invokeMock.mockImplementation(async (command: string) =>
      command === "hermes_bridge_sessions" ? TWO_HOMES : undefined,
    );
    await expect(branchFromMessage(deps(), SOURCE, "m-1")).rejects.toThrow(
      "Hermes did not return a branched session.",
    );
    // Asked before the runtime (no branch named), never told of one.
    const told = invokeMock.mock.calls.filter(
      ([command, args]) =>
        command === "code_meeting_branched" &&
        (args as { request: { branchSessionId?: string } }).request.branchSessionId,
    );
    expect(told).toEqual([]);
  });
});
