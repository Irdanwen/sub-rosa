import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AgentChatTurn,
  appendLiveHermesEvent,
  buildHermesSessionChatTurns,
  type LiveHermesEvent,
  turnRunning,
} from "../lib/agent-chat-runtime";
import {
  createPostTurnRefresher,
  liveFramesForNewPrompt,
  POST_TURN_REFRESH_DELAYS_MS,
  settleLiveFrames,
} from "../lib/post-turn-refresh";
import recordedRun from "../lib/code/fixtures/hermes-v0.19-run.frames.json";
import { CHAINED_AFTER_PROMPT, STOPPED_TURN } from "../lib/live-turn-overlap";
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
  | { kind: "send"; content: string; inProgress: boolean }
  | { kind: "refresh" };

type Scenario = {
  /** An earlier turn already stored, which may look like this one. */
  history: HermesSessionMessage[];
  ops: Op[];
  /** Every assistant text the chat should end on, word for word. */
  texts: string[];
  /** Every tool row it should end on (a model may reuse an id across steps). */
  toolIds: string[];
  /** Whether every live frame should be settled at the end. */
  settles: boolean;
};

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

/**
 * One generated session: a tool-using turn in the frame shapes Hermes 0.19
 * sends (one `message.start` per turn or per message, commentary sealed by
 * `message.interim`, thinking and reasoning frames, `tool.generating` before
 * each call, ids unique or reused per step as some models number them), its
 * rows stored late and in order, the final row before or after
 * `message.complete`, sometimes with the stream's spaces lost, and sometimes a
 * second prompt sent during the turn or right after it.
 */
function generate(seed: number): Scenario {
  const random = rng(seed);
  const ops: Op[] = [];
  const texts: string[] = [];
  const toolIds: string[] = [];
  // Hermes writes (and stamps) a row right after the frames that showed it,
  // in order; the app sees it at a later fetch. Writes are queued here and
  // released late. The clock is the replay's: one second per frame or send.
  const pendingStores: HermesSessionMessage[][] = [];
  let ticks = 0;
  const stamp = () => BASE_S + ticks + 0.5;
  const push = (op: Op) => {
    if (op.kind === "frame" || op.kind === "send") ticks += 1;
    ops.push(op);
    if (random() < 0.35) ops.push({ kind: "refresh" });
    if (pendingStores.length && random() < 0.4) {
      ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
    }
  };
  const frame = (type: string, payload: Record<string, unknown> = {}) =>
    push({ kind: "frame", type, payload });
  const startPerMessage = random() < 0.5;
  const reusedIds = random() < 0.3;
  const second = random();
  const sendDuring = second < 0.2;
  const sendAfter = second >= 0.2 && second < 0.4;
  const lossy = random() < 0.2;

  frame("message.start");
  frame("thinking.delta", { text: "" });
  if (random() < 0.5) frame("reasoning.delta", { text: "Je regarde la demande." });
  const steps = Math.floor(random() * 4);
  for (let step = 0; step < steps; step += 1) {
    const commentary = random() < 0.75 ? sentence(random, `c${step}`) : "";
    if (commentary) {
      texts.push(commentary);
      if (startPerMessage && step > 0) frame("message.start");
      for (const piece of chunks(random, commentary)) frame("message.delta", { text: piece });
      frame("message.interim", { text: commentary, already_streamed: true });
    }
    const calls = Array.from({ length: 1 + Math.floor(random() * 2) }, (_, index) => ({
      id: reusedIds ? `read_file:${index}` : `call_${seed}_${step}_${index}`,
      type: "function",
      function: { name: "read_file", arguments: "{}" },
    }));
    // Hermes writes the row with the calls before running them, and each
    // result once its tool has run.
    pendingStores.push([
      {
        id: `a${step}`,
        role: "assistant",
        content: commentary,
        tool_calls: calls,
        timestamp: stamp(),
      },
    ]);
    for (const call of calls) {
      toolIds.push(call.id);
      frame("tool.generating", { name: "read_file" });
      frame("tool.start", { tool_id: call.id, name: "read_file" });
      frame("tool.complete", { tool_id: call.id, name: "read_file", result: "ok" });
      pendingStores.push([
        {
          id: `t${step}${call.id}`,
          role: "tool",
          tool_call_id: call.id,
          content: "ok",
          timestamp: stamp(),
        },
      ]);
      frame("thinking.delta", { text: "" });
    }
    if (sendDuring && step === 0) push({ kind: "send", content: "Et ensuite ?", inProgress: true });
  }

  const final = sentence(random, "final");
  if (startPerMessage) frame("message.start");
  for (const piece of chunks(random, final)) frame("message.delta", { text: piece });
  // Hermes writes the final row when its loop returns, before the gateway
  // sends message.complete; the app may fetch it before or after that frame.
  // A copy that joined trimmed chunks has lost a space.
  const storedFinal = lossy ? final.replace(" ", "") : final;
  // The latest reply stays word for word; once a later prompt exists, the
  // stored copy replaces it (kept live, it would render below that prompt).
  texts.push(sendDuring || sendAfter ? storedFinal : final);
  const finalRow = {
    id: "final",
    role: "assistant" as const,
    content: storedFinal,
    timestamp: stamp(),
  };
  pendingStores.push([finalRow]);
  frame("message.complete", { text: final, status: "complete" });
  // The gateway reports the session once the turn has ended.
  frame("session.info", { running: false });
  if (sendAfter) push({ kind: "send", content: "Et ensuite ?", inProgress: false });
  // The post-turn series, interleaved with whatever storage is still late.
  for (const _delay of POST_TURN_REFRESH_DELAYS_MS) push({ kind: "refresh" });

  if (sendDuring || sendAfter) {
    // The queued prompt runs as the next turn once this one is over.
    while (pendingStores.length) ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
    pendingStores.push([{ id: "u2", role: "user", content: "Et ensuite ?", timestamp: stamp() }]);
    const next = sentence(random, "next");
    texts.push(next);
    frame("message.start");
    for (const piece of chunks(random, next)) frame("message.delta", { text: piece });
    pendingStores.push([{ id: "next", role: "assistant", content: next, timestamp: stamp() }]);
    frame("message.complete", { text: next, status: "complete" });
    frame("session.info", { running: false });
    for (const _delay of POST_TURN_REFRESH_DELAYS_MS) push({ kind: "refresh" });
  }
  while (pendingStores.length) ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
  ops.push({ kind: "refresh" });
  // A model that numbers its calls per call reused the same ids last turn.
  const history: HermesSessionMessage[] = reusedIds
    ? [
        { id: "u0", role: "user", content: "Avant.", timestamp: BASE_S - 9 },
        {
          id: "h-a",
          role: "assistant",
          content: "",
          tool_calls: [{ id: "read_file:0", function: { name: "read_file", arguments: "{}" } }],
          timestamp: BASE_S - 8,
        },
        {
          id: "h-t",
          role: "tool",
          tool_call_id: "read_file:0",
          content: "ok",
          timestamp: BASE_S - 7,
        },
        { id: "h-f", role: "assistant", content: "h0 déjà fait.", timestamp: BASE_S - 6 },
      ]
    : [];
  if (reusedIds) {
    texts.unshift("h0 déjà fait.");
    toolIds.unshift("read_file:0");
  }
  return { history, ops, texts, toolIds, settles: !lossy || sendDuring || sendAfter };
}

/** What the chat shows: its assistant texts, its tool rows, and the order of
 * prompts and texts (by their tags). */
type Shown = { texts: string[]; toolIds: string[]; order: string[] };

function shown(turns: AgentChatTurn[]): Shown {
  const texts: string[] = [];
  const toolIds: string[] = [];
  const order: string[] = [];
  for (const turn of turns) {
    if (turn.role === "user") order.push(`prompt:${partText(turn)}`);
    if (turn.role !== "assistant") continue;
    for (const part of turn.parts) {
      if (part.type === "text" && part.text.trim())
        order.push(part.text.trim().split(" ")[0] ?? "");
    }
    for (const part of turn.parts) {
      if (part.type === "text" && part.text.trim()) texts.push(part.text.trim());
      // Rows keyed by a tool's name (tool.generating) are progress, not calls.
      if (part.type === "tool" && /^(call_|read_file:|write_file:|terminal:)/.test(part.id)) {
        toolIds.push(part.id);
      }
    }
  }
  return { texts, toolIds, order };
}

function partText(turn: AgentChatTurn) {
  return turn.parts.map((part) => ("text" in part ? part.text : "")).join("");
}

const squash = (text: string) => text.replace(/\s+/g, "");

function counts(values: string[]) {
  const out = new Map<string, number>();
  for (const value of values) out.set(value, (out.get(value) ?? 0) + 1);
  return out;
}

function replay(scenario: Scenario) {
  const user: HermesSessionMessage = {
    id: "u1",
    role: "user",
    content: "Cherche le fichier.",
    timestamp: BASE_S,
  };
  let storage: HermesSessionMessage[] = [...scenario.history, user];
  let fetched: HermesSessionMessage[] = storage;
  // A fetch can return a transcript read a little earlier (the request left
  // before a write); one older than the last applied is discarded, as
  // listSessionMessagesOrdered does.
  const snapshots: HermesSessionMessage[][] = [];
  let applied = 0;
  let pending: HermesSessionMessage[] = [];
  let live: LiveHermesEvent[] = [];
  let previous: Shown = { texts: [], toolIds: [], order: [] };
  let tick = 0;
  const failures: string[] = [];
  const expectedTools = counts(scenario.toolIds);
  const at = () => new Date((BASE_S + tick) * 1000).toISOString();

  const check = (label: string) => {
    const now = shown(
      buildHermesSessionChatTurns([...fetched, ...pending], live, {
        pendingMessageIds: new Set(pending.map(({ id }) => id)),
      }),
    );
    // Never lost nor shortened. Spaces aside: once a later prompt exists, a
    // stored copy that lost a space replaces the live one (checked word for
    // word at the end of each session).
    for (const before of previous.texts) {
      if (!now.texts.some((text) => squash(text).startsWith(squash(before)))) {
        failures.push(
          `${label}: "${before}" was shown, then lost (now ${JSON.stringify(now.texts)})`,
        );
      }
    }
    // Every generated text opens on its own tag ("c0", "final", "next"): two
    // blocks with the same tag are one text drawn twice. A block still
    // streaming its tag has none yet.
    const tags = now.texts.flatMap((text) => (text.includes(" ") ? [text.split(" ")[0]] : []));
    if (new Set(tags).size !== tags.length) {
      failures.push(`${label}: a text drawn twice ${JSON.stringify(now.texts)}`);
    }
    const before = counts(previous.toolIds);
    for (const [id, count] of counts(now.toolIds)) {
      if (count > (expectedTools.get(id) ?? 0)) {
        failures.push(`${label}: tool row ${id} drawn ${count} times`);
      }
    }
    for (const [id, count] of before) {
      // A live renderer folds a reused id into one row: never fewer than one.
      if ((counts(now.toolIds).get(id) ?? 0) < Math.min(count, 1)) {
        failures.push(`${label}: tool row ${id} was shown, then lost`);
      }
    }
    previous = now;
  };

  scenario.ops.forEach((op, index) => {
    snapshots.push(storage);
    if (op.kind === "frame") {
      tick += 1;
      live = appendLiveHermesEvent(live, {
        type: op.type,
        session_id: SESSION,
        payload: op.payload,
        receivedAt: at(),
      });
    } else if (op.kind === "store") {
      storage = [...storage, ...op.rows];
    } else if (op.kind === "send") {
      tick += 1;
      live = liveFramesForNewPrompt(live, [...fetched, ...pending], {
        turnInProgress: op.inProgress,
      });
      pending = [
        ...pending,
        { id: "pending:u2", role: "user", content: op.content, timestamp: at() },
      ];
    } else {
      const lag = index % 3 === 0 && index < scenario.ops.length - 1 ? 2 : 0;
      applied = Math.max(applied, snapshots.length - lag);
      fetched = snapshots[applied] ?? storage;
      pending = pending.filter(
        (message) => !fetched.some((row) => row.role === "user" && row.content === message.content),
      );
      live = settleLiveFrames(live, [...fetched, ...pending]).frames;
    }
    check(`op ${index} (${op.kind}${op.kind === "frame" ? ` ${op.type}` : ""})`);
  });

  return { failures, final: previous, live, fetched };
}

describe("the chat never erases what it showed", () => {
  it("holds over 200 generated sessions", () => {
    for (let seed = 1; seed <= 200; seed += 1) {
      const scenario = generate(seed);
      const result = replay(scenario);
      expect(result.failures, `seed ${seed}`).toEqual([]);
      // The session ends on exactly what streamed, word for word.
      expect([...result.final.texts].sort(), `seed ${seed}`).toEqual([...scenario.texts].sort());
      expect(counts(result.final.toolIds), `seed ${seed}`).toEqual(counts(scenario.toolIds));
      // Each reply sits under its own prompt.
      const second = result.final.order.indexOf("prompt:Et ensuite ?");
      if (scenario.texts.some((text) => text.startsWith("next "))) {
        expect(second, `seed ${seed}`).toBeGreaterThan(0);
        expect(result.final.order.slice(second + 1), `seed ${seed}`).toEqual(["next"]);
      }
      if (scenario.settles) expect(result.live, `seed ${seed}`).toEqual([]);
    }
  });
});

describe("a recorded Hermes 0.19 turn", () => {
  // Every gateway frame of a real run (two tools, then the answer). The
  // recording has no stored transcript, so the rows are the ones Hermes writes
  // for its three model calls (usage.calls = 3): each tool call with its result
  // once the tool has run, the answer when the loop returns.
  // The recording stops on message.complete; the gateway then reports the
  // session (`session.info` in the `finally` of its prompt handler).
  const frames = [
    ...(recordedRun.frames as { type: string; payload?: Record<string, unknown> }[]),
    { type: "session.info", payload: { running: false } },
  ];
  const answer = String(frames.at(-2)?.payload?.text);
  // Each row is stamped when Hermes writes it, right after the frame that
  // ends its step (the replay's clock: one second per frame).
  const toolStep =
    (id: string, name: string) =>
    (at: number): HermesSessionMessage[] => [
      {
        id: `a-${id}`,
        role: "assistant",
        content: "",
        tool_calls: [{ id, type: "function", function: { name, arguments: "{}" } }],
        timestamp: at,
      },
      { id: `t-${id}`, role: "tool", tool_call_id: id, content: "ok", timestamp: at },
    ];
  const writes = [
    { after: "write_file:0", rows: toolStep("write_file:0", "write_file") },
    { after: "terminal:0", rows: toolStep("terminal:0", "terminal") },
    {
      after: "answer",
      rows: (at: number): HermesSessionMessage[] => [
        { id: "final", role: "assistant", content: answer, timestamp: at },
      ],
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
          due.push({ at: last, rows: writes[write]?.rows(BASE_S + index + 1.5) ?? [] });
        }
        while (due[0] && due[0].at <= index)
          ops.push({ kind: "store", rows: due.shift()?.rows ?? [] });
        ops.push({ kind: "refresh" });
      });
      for (const entry of due) ops.push({ kind: "store", rows: entry.rows });
      ops.push({ kind: "refresh" });
      const result = replay({
        history: [],
        ops,
        texts: [answer],
        toolIds: ["write_file:0", "terminal:0"],
        settles: true,
      });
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
      timestamp: BASE_S + 4,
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
      const final = { id: "f", role: "assistant" as const, content, timestamp: BASE_S + 4 };
      expect(settleLiveFrames(streamed, [user, ...step, final])).toEqual({
        frames: [],
        settled: true,
      });
    }
  });

  it("never touches a turn still running: its reply, a pending approval", () => {
    // A turn the gateway chained on its own: its prompt is not stored yet, so
    // the stored transcript still ends on the previous, completed turn.
    const final = { id: "f", role: "assistant" as const, content: "Done.", timestamp: BASE_S + 5 };
    const chained = [
      frame("message.start", {}, 6),
      frame("reasoning.delta", { text: "Checking the job." }, 7),
      frame("approval.request", { request_id: "ap-1", command: "rm -rf build" }, 8),
    ];
    expect(settleLiveFrames(chained, [user, final])).toEqual({ frames: chained, settled: true });
  });

  it("settles a turn that died mid-loop on what Hermes stored, keeping its error", () => {
    const died = [
      frame("message.delta", { text: "Je lance la commande." }, 1),
      frame("message.interim", { text: "Je lance la commande.", already_streamed: true }, 2),
      frame("tool.start", { tool_id: "c1", name: "terminal" }, 3),
      frame("tool.complete", { tool_id: "c1", name: "terminal", result: "ok" }, 4),
      frame("error", { message: "upstream failed" }, 5),
    ];
    const stored: HermesSessionMessage[] = [
      user,
      {
        id: "a",
        role: "assistant",
        content: "Je lance la commande.",
        tool_calls: [{ id: "c1" }],
        timestamp: BASE_S + 3,
      },
      { id: "t", role: "tool", tool_call_id: "c1", content: "ok", timestamp: BASE_S + 4 },
    ];
    // Hermes will store nothing more for it: its stored steps replace the
    // live copy, and the failure, never stored, stays.
    expect(settleLiveFrames(died, stored)).toEqual({ frames: [died[4]], settled: true });
    expect(liveFramesForNewPrompt(died, stored, { turnInProgress: false })).toEqual([]);
  });

  it("waits while the stored text sits in a row still mid-loop", () => {
    // The reply's words were stored as a step that called a tool: the loop
    // has not ended on them, so the stored turn is not over yet.
    const said = [
      frame("message.delta", { text: "Je vérifie." }, 1),
      frame("message.complete", { text: "Je vérifie.", status: "complete" }, 2),
    ];
    const midLoop: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "Je vérifie.", tool_calls: [{ id: "c9" }] },
      { id: "t", role: "tool", tool_call_id: "c9", content: "ok" },
    ];
    expect(settleLiveFrames(said, midLoop)).toEqual({ frames: said, settled: false });
  });

  it("lets a send drop a reply whose earlier steps Hermes summarized away", () => {
    // A context compaction mid-turn: the tool step is no longer stored, the
    // answer is. The turn never settles, but its reply is stored.
    const final = {
      id: "f",
      role: "assistant" as const,
      content: "The whole answer, at length.",
      timestamp: BASE_S + 4,
    };
    expect(settleLiveFrames(streamed, [user, final]).settled).toBe(false);
    expect(liveFramesForNewPrompt(streamed, [user, final], { turnInProgress: false })).toEqual([]);
  });

  it("never hides a stored text behind a shorter live one", () => {
    // The stored commentary was fetched while its streamed frames still lag
    // behind (a delta is published on the next animation frame): the live
    // copy holds only its first word, which must not hide the whole row.
    const stored: HermesSessionMessage[] = [
      user,
      {
        id: "a",
        role: "assistant",
        content: "Je cherche le fichier.",
        tool_calls: [{ id: "c1" }],
        timestamp: BASE_S + 2.5,
      },
    ];
    const lagging = [frame("message.start", {}, 1), frame("message.delta", { text: "Je" }, 2)];
    const texts = shown(buildHermesSessionChatTurns(stored, lagging)).texts;
    expect(texts).toContain("Je cherche le fichier.");
  });

  it("keeps the current turn's error frames, which Hermes never stores", () => {
    const error = frame("error", { message: "upstream failed" }, 5);
    const final = {
      id: "f",
      role: "assistant" as const,
      content: "The whole answer, at length.",
      timestamp: BASE_S + 4,
    };
    expect(settleLiveFrames([...streamed, error], [user, ...step, final]).frames).toEqual([error]);
  });
});

describe("an earlier turn that looks the same", () => {
  // A model that numbers its calls per call reuses `terminal:0` every turn,
  // and a check often ends on the same words. The earlier rows are stamped
  // after the new frames, as a context compaction restamps the rows it keeps:
  // the match must not depend on any clock.
  const at = (second: number) => new Date((BASE_S + second) * 1000).toISOString();
  const history: HermesSessionMessage[] = [
    { id: "u0", role: "user", content: "Lance les tests.", timestamp: BASE_S + 20 },
    {
      id: "a0",
      role: "assistant",
      content: "",
      tool_calls: [{ id: "terminal:0", function: { name: "terminal", arguments: "{}" } }],
      timestamp: BASE_S + 20,
    },
    {
      id: "r0",
      role: "tool",
      tool_call_id: "terminal:0",
      content: "RESULT-0",
      timestamp: BASE_S + 20,
    },
    { id: "f0", role: "assistant", content: "Tests OK.", timestamp: BASE_S + 20 },
    { id: "u1", role: "user", content: "Relance-les.", timestamp: BASE_S + 20 },
  ];
  const frame = (type: string, payload: Record<string, unknown>, second: number) => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: at(second),
  });
  const running = [
    frame("message.start", {}, 11),
    frame("tool.start", { tool_id: "terminal:0", name: "terminal" }, 12),
  ];

  it("keeps the earlier turn's rows while the new one runs the same call", () => {
    const turns = buildHermesSessionChatTurns(history, running);
    const rows = turns.flatMap((turn) => turn.parts).filter((part) => part.type === "tool");
    expect(rows.map((part) => part.id)).toEqual(["terminal:0", "terminal:0"]);
    expect(rows.some((part) => "text" in part && part.text.includes("RESULT-0"))).toBe(true);
  });

  it("never settles the new reply on the earlier one", () => {
    const finished = [
      ...running,
      frame("tool.complete", { tool_id: "terminal:0", name: "terminal", result: "ok" }, 13),
      frame("message.delta", { text: "Tests OK." }, 14),
      frame("message.complete", { text: "Tests OK.", status: "complete" }, 15),
    ];
    expect(settleLiveFrames(finished, history)).toEqual({ frames: finished, settled: false });
  });
});

describe("prompts that are not the person's", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go", timestamp: BASE_S };
  const frame = (type: string, payload: Record<string, unknown>, second: number) => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: new Date((BASE_S + second) * 1000).toISOString(),
  });

  it("reads past a continuation Hermes stores mid-turn", () => {
    const live = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "Je regarde." }, 2),
      frame("message.interim", { text: "Je regarde." }, 3),
      frame("tool.start", { tool_id: "call_c1", name: "read_file" }, 4),
      frame("tool.complete", { tool_id: "call_c1", name: "read_file", result: "ok" }, 5),
      frame("message.delta", { text: "Voici la suite." }, 6),
      frame("message.complete", { text: "Voici la suite.", status: "complete" }, 7),
      frame("session.info", { running: false }, 8),
    ];
    const stored: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "Je regarde.", tool_calls: [{ id: "call_c1" }] },
      { id: "t", role: "tool", tool_call_id: "call_c1", content: "ok" },
      {
        id: "k",
        role: "user",
        content: "[System: Your previous response was truncated by the output length limit.]",
      },
      { id: "f", role: "assistant", content: "Voici la suite." },
    ];
    const shownNow = shown(buildHermesSessionChatTurns(stored, live));
    expect(shownNow.texts).toEqual(["Je regarde.", "Voici la suite."]);
    expect(shownNow.toolIds).toEqual(["call_c1"]);
    expect(settleLiveFrames(live, stored).settled).toBe(true);
  });

  it("takes a sent prompt and its stored copy for one prompt", () => {
    // The stored copy came back with the same words, but was not yet matched
    // with the sent one (which stays at the end until it is).
    const stored: HermesSessionMessage[] = [
      { id: "m1", role: "user", content: "Lance le banc." },
      { id: "m2", role: "assistant", content: "C'est lancé." },
      { id: "m3", role: "user", content: "Process bg-1 finished." },
      {
        id: "pending:user:1",
        role: "user",
        content: "Lance le banc.",
        timestamp: new Date(BASE_S * 1000).toISOString(),
      },
    ];
    const live = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "C'est lancé." }, 2),
      frame("message.complete", { text: "C'est lancé.", status: "complete" }, 3),
      frame("message.start", {}, 4),
      frame("message.delta", { text: "Fini." }, 5),
    ];
    expect(shown(buildHermesSessionChatTurns(stored, live)).texts).toEqual([
      "C'est lancé.",
      "Fini.",
    ]);
  });

  it("gives a turn the gateway chained none of the stored rows before its prompt", () => {
    const earlier: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "", tool_calls: [{ id: "terminal:0" }] },
      { id: "t", role: "tool", tool_call_id: "terminal:0", content: "RESULT-0" },
      { id: "f", role: "assistant", content: "C'est fait." },
    ];
    const chained = [
      frame("message.start", { [CHAINED_AFTER_PROMPT]: "u" }, 10),
      frame("tool.start", { tool_id: "terminal:0", name: "terminal" }, 11),
      frame("tool.complete", { tool_id: "terminal:0", name: "terminal", result: "ok" }, 12),
      frame("message.delta", { text: "C'est fait." }, 13),
      frame("message.complete", { text: "C'est fait.", status: "complete" }, 14),
    ];
    const rows = (messages: HermesSessionMessage[]) =>
      shown(buildHermesSessionChatTurns(messages, chained));
    // Its prompt is not stored yet: the earlier turn stays whole.
    expect(rows(earlier).toolIds).toEqual(["terminal:0", "terminal:0"]);
    expect(rows(earlier).texts).toEqual(["C'est fait.", "C'est fait."]);
    expect(settleLiveFrames(chained, earlier).settled).toBe(false);
    // Once Hermes has stored it, the turn's own rows replace the live copy.
    const stored = [
      ...earlier,
      { id: "u2", role: "user" as const, content: "Background job finished." },
      { id: "a2", role: "assistant" as const, content: "", tool_calls: [{ id: "terminal:0" }] },
      { id: "t2", role: "tool" as const, tool_call_id: "terminal:0", content: "ok" },
      { id: "f2", role: "assistant" as const, content: "C'est fait." },
    ];
    expect(settleLiveFrames(chained, stored)).toEqual({ frames: [], settled: true });
  });
});

describe("a turn that failed or was stopped", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go", timestamp: BASE_S };
  const frame = (type: string, payload: Record<string, unknown>, second: number) => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: new Date((BASE_S + second) * 1000).toISOString(),
  });
  const steps = [
    frame("message.start", {}, 1),
    frame("message.delta", { text: "Je lance la commande." }, 2),
    frame("message.interim", { text: "Je lance la commande." }, 3),
    frame("tool.start", { tool_id: "call_1", name: "terminal" }, 4),
  ];
  const stored: HermesSessionMessage[] = [
    user,
    {
      id: "a",
      role: "assistant",
      content: "Je lance la commande.",
      tool_calls: [{ id: "call_1" }],
    },
    { id: "t", role: "tool", tool_call_id: "call_1", content: "[Command interrupted]" },
  ];

  it("lets the stored copy replace a stopped turn, its interrupted result shown", () => {
    expect(turnRunning(steps)).toBe(true);
    // What stopHermesSession records before it lets the listener go.
    const stopped = [...steps, frame("message.complete", { [STOPPED_TURN]: true }, 5)];
    expect(turnRunning(stopped)).toBe(false);
    expect(settleLiveFrames(stopped, stored)).toEqual({ frames: [], settled: true });
    const parts = buildHermesSessionChatTurns(stored, []).flatMap((turn) => turn.parts);
    expect(parts.some((part) => "text" in part && part.text.includes("interrupted"))).toBe(true);
  });

  it("never keeps a failed turn above the next prompt", () => {
    const failed = [
      ...steps,
      frame("tool.complete", { tool_id: "call_1", name: "terminal", result: "ok" }, 5),
      frame("message.complete", { text: "Error: Invalid API response", status: "error" }, 6),
    ];
    // Its last words are never stored: a send does not wait for them.
    expect(liveFramesForNewPrompt(failed, stored, { turnInProgress: false })).toEqual([]);
  });

  it("drops a finished turn once Hermes stored a later prompt", () => {
    const finished = [
      ...steps,
      frame("tool.complete", { tool_id: "call_1", name: "terminal", result: "ok" }, 5),
      frame("message.delta", { text: "Une réponse jamais stockée." }, 6),
      frame("message.complete", { text: "Une réponse jamais stockée.", status: "complete" }, 7),
    ];
    const later = [...stored, { id: "u2", role: "user" as const, content: "Réessaie." }];
    const next = [frame("message.start", {}, 9), frame("message.delta", { text: "Bien" }, 10)];
    expect(settleLiveFrames(finished, stored).settled).toBe(false);
    // Kept, it would render below the stored prompt; the next turn stays.
    expect(settleLiveFrames([...finished, ...next], later).frames).toEqual(next);
  });
});

describe("a turn longer than the live buffer", () => {
  it("settles once stored, with each tool drawn once", () => {
    const user: HermesSessionMessage = { id: "u", role: "user", content: "Go", timestamp: BASE_S };
    let live: LiveHermesEvent[] = [];
    const stored: HermesSessionMessage[] = [user];
    let second = 0;
    const push = (type: string, payload: Record<string, unknown>) => {
      second += 1;
      live = appendLiveHermesEvent(live, {
        type,
        session_id: SESSION,
        payload,
        receivedAt: new Date((BASE_S + second) * 1000).toISOString(),
      });
    };
    push("message.start", {});
    for (let call = 0; call < 80; call += 1) {
      const id = `call_${call}`;
      stored.push({ id: `a${call}`, role: "assistant", content: "", tool_calls: [{ id }] });
      push("tool.start", { tool_id: id, name: "read_file" });
      push("tool.complete", { tool_id: id, name: "read_file", result: "ok" });
      stored.push({ id: `t${call}`, role: "tool", tool_call_id: id, content: "ok" });
      push("thinking.delta", { text: "" });
    }
    push("message.delta", { text: "Fini." });
    stored.push({ id: "f", role: "assistant", content: "Fini." });
    push("message.complete", { text: "Fini.", status: "complete" });
    expect(live.length).toBeLessThan(second);
    const ids = shown(buildHermesSessionChatTurns(stored, live)).toolIds;
    expect(new Set(ids).size).toBe(80);
    expect(ids.length).toBe(80);
    expect(settleLiveFrames(live, stored)).toEqual({ frames: [], settled: true });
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
