import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AgentChatTurn,
  appendLiveHermesEvent,
  buildHermesSessionChatTurns,
  type LiveHermesEvent,
} from "../lib/agent-chat-runtime";
import {
  createPostTurnRefresher,
  POST_TURN_REFRESH_DELAYS_MS,
  settleLiveFrames,
} from "../lib/post-turn-refresh";
import recordedRun from "../lib/code/fixtures/hermes-v0.19-run.frames.json";
import type { HermesSessionMessage } from "../lib/tauri";

// The chat must never erase what it has shown. A tool-using turn reaches the
// screen twice: as live gateway frames, and as rows Hermes stores step by step
// (commentary with its tool calls, tool results, the final answer last). Any
// refresh can land between any two frames, and storage can lag. This replays
// generated turns in the Hermes 0.19 frame shapes and checks, after every
// frame, refresh and store: no assistant text shown before is gone or
// shortened, nothing is drawn twice, and the turn ends on the streamed answer,
// word for word, with the live buffer settled.

const SESSION = "sess-live";
const BASE_S = 1_790_000_000;

function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
  };
}

const WORDS = ["je", "vais", "chercher", "le", "fichier", "puis", "résumer", "la", "note", "ok,"];

type Op =
  | { kind: "frame"; type: string; payload: Record<string, unknown> }
  | { kind: "store"; rows: HermesSessionMessage[] }
  | { kind: "refresh" };

type Scenario = { ops: Op[]; texts: string[]; final: string; toolIds: string[] };

function sentence(random: () => number, tag: string) {
  const length = 2 + Math.floor(random() * 12);
  const words = Array.from({ length }, () => WORDS[Math.floor(random() * WORDS.length)]);
  return `${tag} ${words.join(" ")}.`;
}

function chunks(random: () => number, text: string) {
  const out: string[] = [];
  let at = 0;
  while (at < text.length) {
    const size = 1 + Math.floor(random() * 9);
    out.push(text.slice(at, at + size));
    at += size;
  }
  return out;
}

function generate(seed: number): Scenario {
  const random = rng(seed);
  const ops: Op[] = [];
  const texts: string[] = [];
  const toolIds: string[] = [];
  // Stores are queued and released late, in order (Hermes writes in order).
  const pendingStores: HermesSessionMessage[][] = [];
  let clock = 1;
  const stamp = () => BASE_S + clock++;
  const push = (op: Op) => {
    ops.push(op);
    if (random() < 0.35) ops.push({ kind: "refresh" });
    if (pendingStores.length && random() < 0.4) {
      ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
    }
  };

  const steps = Math.floor(random() * 4);
  for (let step = 0; step < steps; step += 1) {
    const commentary = random() < 0.75 ? sentence(random, `c${step}`) : "";
    if (commentary) {
      texts.push(commentary);
      push({ kind: "frame", type: "message.start", payload: {} });
      for (const piece of chunks(random, commentary)) {
        push({ kind: "frame", type: "message.delta", payload: { text: piece } });
      }
      push({
        kind: "frame",
        type: "message.interim",
        payload: { text: commentary, already_streamed: true },
      });
    }
    const calls = Array.from({ length: 1 + Math.floor(random() * 2) }, (_, index) => ({
      id: `call_${seed}_${step}_${index}`,
      type: "function",
      function: { name: "read_file", arguments: "{}" },
    }));
    for (const call of calls) {
      toolIds.push(call.id);
      push({ kind: "frame", type: "tool.start", payload: { tool_id: call.id, name: "read_file" } });
      push({
        kind: "frame",
        type: "tool.complete",
        payload: { tool_id: call.id, name: "read_file", result: "ok" },
      });
    }
    pendingStores.push([
      {
        id: `a${step}`,
        role: "assistant",
        content: commentary,
        tool_calls: calls,
        timestamp: stamp(),
      },
      ...calls.map((call) => ({
        id: `t${call.id}`,
        role: "tool" as const,
        tool_call_id: call.id,
        tool_name: "read_file",
        content: "ok",
        timestamp: stamp(),
      })),
    ]);
  }

  const final = sentence(random, "final");
  push({ kind: "frame", type: "message.start", payload: {} });
  for (const piece of chunks(random, final)) {
    push({ kind: "frame", type: "message.delta", payload: { text: piece } });
  }
  // Hermes writes the final row when its loop returns, which can be before or
  // after the gateway sends message.complete.
  const finalRow = { id: "final", role: "assistant" as const, content: final, timestamp: stamp() };
  const storedBeforeComplete = random() < 0.3;
  if (storedBeforeComplete) pendingStores.push([finalRow]);
  push({ kind: "frame", type: "message.complete", payload: { text: final } });
  if (!storedBeforeComplete) pendingStores.push([finalRow]);
  // The post-turn series, interleaved with whatever storage is still late.
  for (const _delay of POST_TURN_REFRESH_DELAYS_MS) push({ kind: "refresh" });
  while (pendingStores.length) ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
  ops.push({ kind: "refresh" });
  return { ops, texts: [...texts, final], final, toolIds };
}

type Shown = { texts: string[]; toolIds: string[] };

function shown(turns: AgentChatTurn[]): Shown {
  const texts: string[] = [];
  const toolIds: string[] = [];
  for (const turn of turns) {
    if (turn.role !== "assistant") continue;
    for (const part of turn.parts) {
      if (part.type === "text" && part.text.trim()) texts.push(part.text.trim());
      if (part.type === "tool") toolIds.push(part.id);
    }
  }
  return { texts, toolIds };
}

function replay(scenario: Scenario) {
  const user: HermesSessionMessage = {
    id: "u1",
    role: "user",
    content: "Cherche le fichier.",
    timestamp: BASE_S,
  };
  let storage: HermesSessionMessage[] = [user];
  let fetched: HermesSessionMessage[] = [user];
  let live: LiveHermesEvent[] = [];
  let previous: Shown = { texts: [], toolIds: [] };
  let tick = 0;
  const failures: string[] = [];

  const check = (label: string) => {
    const now = shown(buildHermesSessionChatTurns(fetched, live));
    for (const before of previous.texts) {
      if (!now.texts.some((text) => text.startsWith(before))) {
        failures.push(
          `${label}: "${before}" was shown, then lost (now ${JSON.stringify(now.texts)})`,
        );
      }
    }
    // Every generated text opens on its own tag ("c0", "c1", "final"): two
    // blocks with the same tag are one text drawn twice. A block still
    // streaming its tag has none yet.
    const tags = now.texts.flatMap((text) => (text.includes(" ") ? [text.split(" ")[0]] : []));
    if (new Set(tags).size !== tags.length) {
      failures.push(`${label}: a text drawn twice ${JSON.stringify(now.texts)}`);
    }
    if (new Set(now.toolIds).size !== now.toolIds.length) {
      failures.push(`${label}: a tool row drawn twice ${JSON.stringify(now.toolIds)}`);
    }
    previous = now;
  };

  scenario.ops.forEach((op, index) => {
    if (op.kind === "frame") {
      tick += 1;
      live = appendLiveHermesEvent(live, {
        type: op.type,
        session_id: SESSION,
        payload: op.payload,
        receivedAt: new Date((BASE_S + tick) * 1000).toISOString(),
      });
    } else if (op.kind === "store") {
      storage = [...storage, ...op.rows];
    } else {
      fetched = storage;
      live = settleLiveFrames(live, fetched).frames;
    }
    check(`op ${index} (${op.kind}${op.kind === "frame" ? ` ${op.type}` : ""})`);
  });

  return { failures, final: previous, live, fetched };
}

describe("the chat never erases what it showed", () => {
  it("holds over 200 generated tool-using turns", () => {
    for (let seed = 1; seed <= 200; seed += 1) {
      const scenario = generate(seed);
      const result = replay(scenario);
      expect(result.failures, `seed ${seed}`).toEqual([]);
      // The turn ends on exactly what streamed, every live frame settled.
      expect(result.final.texts, `seed ${seed}`).toEqual(scenario.texts);
      expect(result.final.texts.at(-1), `seed ${seed}`).toBe(scenario.final);
      expect([...result.final.toolIds].sort(), `seed ${seed}`).toEqual(
        [...scenario.toolIds].sort(),
      );
      expect(result.live, `seed ${seed}`).toEqual([]);
    }
  });
});

describe("a recorded Hermes 0.19 turn", () => {
  // Every gateway frame of a real run (two tools, then the answer). The
  // recording has no stored transcript, so the rows are the ones Hermes writes
  // for its three model calls (usage.calls = 3): each tool call with its result
  // once the tool has run, the answer when the loop returns.
  const frames = recordedRun.frames as { type: string; payload?: Record<string, unknown> }[];
  const answer = String(frames.at(-1)?.payload?.text);
  const toolStep = (id: string, name: string, at: number): HermesSessionMessage[] => [
    {
      id: `a-${id}`,
      role: "assistant",
      content: "",
      tool_calls: [{ id, type: "function", function: { name, arguments: "{}" } }],
      timestamp: BASE_S + at,
    },
    { id: `t-${id}`, role: "tool", tool_call_id: id, content: "ok", timestamp: BASE_S + at },
  ];
  const writes = [
    { after: "write_file:0", rows: toolStep("write_file:0", "write_file", 1) },
    { after: "terminal:0", rows: toolStep("terminal:0", "terminal", 2) },
    {
      after: "answer",
      rows: [{ id: "final", role: "assistant" as const, content: answer, timestamp: BASE_S + 3 }],
    },
  ];
  const lags = [0, 1, 4, 60];

  it("ends on the streamed answer without losing a frame, however late Hermes stores", () => {
    for (const lag of lags.flatMap((a) => lags.flatMap((b) => lags.map((c) => [a, b, c])))) {
      const ops: Op[] = [];
      const due: { at: number; rows: HermesSessionMessage[] }[] = [];
      let last = 0;
      frames.forEach((frame, index) => {
        ops.push({ kind: "frame", type: frame.type, payload: frame.payload ?? {} });
        const done =
          frame.type === "tool.complete"
            ? String(frame.payload?.tool_id)
            : frame.type === "message.delta" && frames[index + 1]?.type !== "message.delta"
              ? "answer"
              : undefined;
        const write = writes.findIndex((entry) => entry.after === done);
        // Hermes writes in order: a write never lands before the one ahead of it.
        if (write >= 0) {
          last = Math.max(last, index + (lag[write] ?? 0));
          due.push({ at: last, rows: writes[write]?.rows ?? [] });
        }
        while (due[0] && due[0].at <= index)
          ops.push({ kind: "store", rows: due.shift()?.rows ?? [] });
        ops.push({ kind: "refresh" });
      });
      for (const entry of due) ops.push({ kind: "store", rows: entry.rows });
      ops.push({ kind: "refresh" });
      const result = replay({ ops, texts: [answer], final: answer, toolIds: [] });
      expect(result.failures, `lags ${lag}`).toEqual([]);
      expect(result.final.texts, `lags ${lag}`).toEqual([answer]);
      expect(result.final.toolIds, `lags ${lag}`).toEqual(["write_file:0", "terminal:0"]);
      expect(result.live, `lags ${lag}`).toEqual([]);
    }
  });
});

describe("settleLiveFrames", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go", timestamp: BASE_S };
  const frame = (type: string, payload: Record<string, unknown>, at = 1): LiveHermesEvent => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: new Date((BASE_S + at) * 1000).toISOString(),
  });
  const streamed = [
    frame("tool.start", { tool_id: "c1", name: "read_file" }, 1),
    frame("tool.complete", { tool_id: "c1", name: "read_file", result: "ok" }, 2),
    frame("message.delta", { text: "The whole answer, at length." }, 3),
    frame("message.complete", { text: "The whole answer, at length." }, 4),
  ];
  const step: HermesSessionMessage[] = [
    { id: "a", role: "assistant", content: "", tool_calls: [{ id: "c1" }], timestamp: BASE_S + 1 },
    { id: "t", role: "tool", tool_call_id: "c1", content: "ok", timestamp: BASE_S + 2 },
  ];

  it("keeps the live copy while the stored turn is still mid-loop", () => {
    expect(settleLiveFrames(streamed, [user, ...step])).toEqual({
      frames: streamed,
      settled: false,
    });
  });

  it("keeps the live copy when the stored reply does not contain it", () => {
    const cut = {
      id: "f",
      role: "assistant" as const,
      content: "The whole",
      timestamp: BASE_S + 5,
    };
    const result = settleLiveFrames(streamed, [user, ...step, cut]);
    expect(result.settled).toBe(false);
    const texts = shown(buildHermesSessionChatTurns([user, ...step, cut], result.frames)).texts;
    expect(texts).toContain("The whole answer, at length.");
  });

  it("lets a stored reply that contains or extends the live one replace it", () => {
    for (const content of [
      "The whole answer, at length.",
      "The whole answer, at length. And more.",
    ]) {
      const final = { id: "f", role: "assistant" as const, content, timestamp: BASE_S + 5 };
      expect(settleLiveFrames(streamed, [user, ...step, final])).toEqual({
        frames: [],
        settled: true,
      });
    }
  });

  it("keeps the current turn's error frames, which Hermes never stores", () => {
    const error = frame("error", { message: "upstream failed" }, 5);
    const final = {
      id: "f",
      role: "assistant" as const,
      content: "The whole answer, at length.",
      timestamp: BASE_S + 5,
    };
    expect(settleLiveFrames([...streamed, error], [user, ...step, final]).frames).toEqual([error]);
  });
});

describe("createPostTurnRefresher", () => {
  afterEach(() => vi.useRealTimers());

  it("keeps refreshing until the reply is settled, then stops", async () => {
    vi.useFakeTimers();
    let calls = 0;
    const refresher = createPostTurnRefresher(async () => {
      calls += 1;
      return calls === 4;
    });
    refresher.schedule(SESSION);
    await vi.runAllTimersAsync();
    expect(calls).toBe(4);
  });

  it("gives up after a bounded series when the reply is never stored", async () => {
    vi.useFakeTimers();
    let calls = 0;
    const refresher = createPostTurnRefresher(async () => {
      calls += 1;
      return false;
    });
    refresher.schedule(SESSION);
    await vi.runAllTimersAsync();
    expect(calls).toBe(POST_TURN_REFRESH_DELAYS_MS.length);
    expect(POST_TURN_REFRESH_DELAYS_MS.at(-1)).toBeLessThanOrEqual(30_000);
    expect(vi.getTimerCount()).toBe(0);
  });
});
