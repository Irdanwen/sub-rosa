/** The code lab's run timeline (lot C2.3): steps of every kind, a rewind
 * that undid two of them, and the chat they belong to, in memory. Data,
 * not copy. */
import type { TurnRewriteDeps } from "../lib/hermes-turn-rewrite-actions";
import type { TimelineStep } from "../lib/code/timeline";
import type { HermesSessionMessage } from "../lib/tauri";
import type { LabHandler } from "./code-lab-bridge";

const at = (minute: number) => `2026-11-14T09:${String(minute).padStart(2, "0")}:00Z`;

function step(n: number, fields: Partial<TimelineStep>): TimelineStep {
  return { n, attribution: "tool", tree: `tree${n}`, files: [], at: at(n * 2), ...fields };
}

export function labSteps(): TimelineStep[] {
  return [
    step(0, { attribution: "start", at: at(0) }),
    step(1, {
      toolCallId: "call_1",
      toolName: "patch",
      files: ["src-tauri/src/db/migrations.rs"],
      costUsd: 0.04,
    }),
    step(2, { toolCallId: "call_2", toolName: "terminal" }),
    step(3, { toolCallId: "call_3", toolName: "terminal" }),
    step(4, {
      toolCallId: "call_4",
      toolName: "patch",
      files: ["src-tauri/src/db/migrations.rs", "src-tauri/src/db/mod.rs"],
      uncertain: ["src-tauri/src/db/mod.rs"],
      costUsd: 0.06,
    }),
    step(5, { attribution: "hand", files: ["NOTES.md"] }),
    step(6, { attribution: "background", files: ["target/bench.log"] }),
    step(7, {
      toolCallId: "call_7",
      toolName: "write_file",
      files: ["src-tauri/src/db/fts.rs"],
      costUsd: 0.03,
    }),
    step(8, {
      toolCallId: "call_8",
      toolName: "patch",
      files: ["src-tauri/src/db/fts.rs"],
      costUsd: 0.02,
    }),
    step(9, { attribution: "rewind", rewoundTo: 6, files: ["src-tauri/src/db/fts.rs"] }),
    step(10, {
      toolCallId: "call_10",
      toolName: "patch",
      files: ["src-tauri/src/db/migrations.rs"],
      costUsd: 0.05,
    }),
  ];
}

function message(
  id: string,
  role: string,
  fields: Record<string, unknown> = {},
): HermesSessionMessage {
  return { id, role, content: "", ...fields } as unknown as HermesSessionMessage;
}

export function labMessages(): HermesSessionMessage[] {
  return [
    message("u1", "user", { content: "Fix the FTS race" }),
    message("a1", "assistant", {
      tool_calls: [{ id: "call_1" }, { id: "call_2" }, { id: "call_3" }],
    }),
    message("t3", "tool", { tool_call_id: "call_3" }),
    message("u2", "user", { content: "Lock around the creation" }),
    message("a2", "assistant", { tool_calls: [{ id: "call_4" }] }),
    message("u3", "user", { content: "Add the fts module" }),
    message("a3", "assistant", { tool_calls: [{ id: "call_7" }, { id: "call_8" }] }),
    message("u4", "user", { content: "Run the tests again" }),
    message("a4", "assistant", { tool_calls: [{ id: "call_10" }] }),
  ];
}

export type LabRail = {
  steps: TimelineStep[];
  messages: HermesSessionMessage[];
  undone: number[];
  drafts: string[];
};

export function createLabRail(): LabRail {
  return { steps: labSteps(), messages: labMessages(), undone: [], drafts: [] };
}

export function railHandlers(state: LabRail): Record<string, LabHandler> {
  return {
    code_timeline_list: () => ({
      run: { id: "run-1", folder: "/work/sub-rosa", sessionId: "lab-session" },
      steps: state.steps,
      live: true,
      reasons: {
        "2": [{ path: ".git/objects", why: "inside_git", caught_up: false, partial: true }],
        "3": [{ path: ".git/objects", why: "inside_git", caught_up: false, partial: true }],
      },
      repeats: { "3": 2 },
    }),
    code_timeline_restore: ({ request }) => {
      const to = (request as { step: number }).step;
      const n = state.steps.length;
      state.steps.push({
        n,
        attribution: "rewind",
        rewoundTo: to,
        tree: `tree${to}`,
        files: ["src-tauri/src/db/migrations.rs"],
        at: at(n * 2),
      });
      return {
        to,
        step: n,
        restored: ["src-tauri/src/db/migrations.rs"],
        removed: to < 7 ? [] : [],
        keptByHand: to < 5 ? ["NOTES.md"] : [],
        keptUncertain: (request as { includeUncertain?: boolean }).includeUncertain
          ? []
          : to < 4
            ? ["src-tauri/src/db/mod.rs"]
            : [],
        refused: [],
        gone: [],
        backgroundAlive: false,
      };
    },
  };
}

/** The chat's seams, as the workspace hands them over: `/undo` through a
 * gateway that answers like the runtime, the composer a list of drafts. */
export function railSeams(state: LabRail, sent: { sessionId: string; text: string }[]) {
  const gateway = {
    request: async (method: string, params: Record<string, unknown>) => {
      if (method === "command.dispatch" && params.name === "undo") {
        const turns = Number(params.arg || 1);
        state.undone.push(turns);
        return { type: "prefill", message: "Add the fts module" };
      }
      return null;
    },
  };
  return {
    isBusy: () => false,
    withLiveSession: (_id: string, call: (gateway: unknown, runtime: string) => Promise<unknown>) =>
      call(gateway, "runtime-lab"),
    storedMessages: () => state.messages,
    replaceStoredMessages: (_id: string, kept: HermesSessionMessage[]) => {
      state.messages = kept;
    },
    send: async (sessionId: string, text: string) => {
      sent.push({ sessionId, text });
    },
    restoreDraft: (_id: string, text: string) => {
      state.drafts.push(text);
    },
  } as unknown as TurnRewriteDeps;
}
