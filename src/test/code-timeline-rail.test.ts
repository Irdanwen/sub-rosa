import { describe, expect, it } from "vitest";
import { turnsBackToCall } from "../lib/code/conversation-rewind";
import {
  costUpTo,
  isQuiet,
  railItems,
  standingSteps,
  type TimelineStep,
  uncertainAfter,
} from "../lib/code/timeline";
import type { HermesSessionMessage } from "../lib/tauri";

function step(n: number, fields: Partial<TimelineStep> = {}): TimelineStep {
  return {
    n,
    attribution: "tool",
    tree: `t${n}`,
    files: [`f${n}`],
    at: "2026-11-14T09:00:00Z",
    ...fields,
  };
}

const start = step(0, { attribution: "start", files: [] });

describe("the steps that stand (lot C2.3)", () => {
  it("are every step when nothing went back", () => {
    expect([...standingSteps([start, step(1), step(2)])]).toEqual([1, 2]);
  });

  it("leave out what a rewind took away, and keep what came after it", () => {
    const steps = [
      start,
      step(1),
      step(2),
      step(3),
      step(4, { attribution: "rewind", rewoundTo: 1 }),
      step(5),
    ];
    expect([...standingSteps(steps)]).toEqual([1, 5]);
  });

  it("come back when a later rewind returns to a step that was undone", () => {
    const steps = [
      start,
      step(1),
      step(2),
      step(3, { attribution: "rewind", rewoundTo: 1 }),
      step(4, { attribution: "rewind", rewoundTo: 2 }),
    ];
    expect([...standingSteps(steps)]).toEqual([1, 2]);
  });

  it("are none after a return to the start", () => {
    expect([
      ...standingSteps([start, step(1), step(2, { attribution: "rewind", rewoundTo: 0 })]),
    ]).toEqual([]);
  });
});

describe("the rail", () => {
  it("folds empty partial steps in a row into one line counting their calls", () => {
    const steps = [
      start,
      step(1),
      step(2, { files: [] }),
      step(3, { files: [], attribution: "background" }),
      step(4),
      step(5, { files: [] }),
    ];
    const items = railItems({ steps, repeats: { "3": 4 } });
    expect(items.map((item) => item.kind)).toEqual(["start", "step", "quiet", "step", "quiet"]);
    const quiet = items[2];
    expect(quiet?.kind === "quiet" && quiet.calls).toBe(6);
    expect(quiet?.kind === "quiet" && quiet.steps.map((item) => item.n)).toEqual([2, 3]);
  });

  it("never folds a change by hand or a step with files", () => {
    expect(isQuiet(step(1, { attribution: "hand", files: [] }))).toBe(false);
    expect(isQuiet(step(1))).toBe(false);
    expect(isQuiet(step(1, { files: [] }))).toBe(true);
  });

  it("folds the steps a rewind took away, restorable by a rewind to the last of them", () => {
    const steps = [
      start,
      step(1),
      step(2),
      step(3),
      step(4, { attribution: "rewind", rewoundTo: 1 }),
      step(5),
    ];
    const items = railItems({ steps });
    expect(items.map((item) => item.kind)).toEqual(["start", "step", "undone", "rewind", "step"]);
    const undone = items[2];
    expect(undone?.kind === "undone" && undone.steps.map((item) => item.n)).toEqual([2, 3]);
    expect(undone?.kind === "undone" && undone.restoreTo).toBe(3);
  });

  it("marks a step partial or uncertain from what the timeline said", () => {
    const items = railItems({
      steps: [start, step(1, { uncertain: ["f1"] })],
      reasons: { "1": [{ path: ".git", why: "inside_git", partial: true }] },
    });
    expect(items[1]).toMatchObject({ kind: "step", partial: true, uncertain: true });
  });

  it("names the uncertain files a rewind would keep, and sums the cost", () => {
    const steps = [
      start,
      step(1, { costUsd: 0.1 }),
      step(2, { uncertain: ["x"], costUsd: 0.05 }),
      step(3, { uncertain: ["y"] }),
    ];
    expect(uncertainAfter(steps, 1).sort()).toEqual(["x", "y"]);
    expect(uncertainAfter(steps, 2)).toEqual(["y"]);
    expect(costUpTo(steps, 2)).toBeCloseTo(0.15);
  });
});

describe("going back in the conversation", () => {
  const messages = [
    { id: "u1", role: "user" },
    { id: "a1", role: "assistant", tool_calls: [{ id: "call_1" }] },
    { id: "t1", role: "tool", tool_call_id: "call_1" },
    { id: "u2", role: "user" },
    { id: "a2", role: "assistant", tool_calls: JSON.stringify([{ id: "call_2" }]) },
    { id: "u3", role: "user" },
    { id: "a3", role: "assistant" },
  ] as unknown as HermesSessionMessage[];

  it("keeps the exchange of the step's call and removes every later one", () => {
    expect(turnsBackToCall(messages, "call_1")).toBe(2);
    expect(turnsBackToCall(messages, "call_2")).toBe(1);
  });

  it("takes the latest exchange that names a call id an engine reused", () => {
    const reused = [
      ...messages,
      { id: "u4", role: "user" },
      { id: "a4", role: "assistant", tool_calls: [{ id: "call_1" }] },
      { id: "u5", role: "user" },
    ] as unknown as HermesSessionMessage[];
    // The cautious reading: the fewest exchanges go.
    expect(turnsBackToCall(reused, "call_1")).toBe(1);
  });

  it("cannot go back to a call the conversation does not hold", () => {
    expect(turnsBackToCall(messages, "call_9")).toBeUndefined();
  });
});
