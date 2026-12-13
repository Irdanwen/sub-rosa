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
import { CHAINED_AFTER_PROMPT, CUT, ENDED_BY_APP, PROMPT_SENT } from "../lib/live-turn-overlap";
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
  /** The app ends a turn whose terminal frame will never come (Stop, or a run
   * settled after the gateway dropped): what endRunningTurn records. */
  | { kind: "end"; why: "stopped" | "lost" }
  | { kind: "refresh" };

/** A reply whose stored copy differs from what streamed. */
type ReplyCopy = { streamed: string; stored: string };

type Scenario = {
  /** An earlier turn already stored, which may look like this one. */
  history: HermesSessionMessage[];
  ops: Op[];
  /** Every assistant text the chat must end on, word for word (the spec, below). */
  texts: string[];
  /** Every tool row it must end on (a model may reuse an id across steps). */
  toolIds: string[];
  /** The second prompt, when the person sent one. */
  secondPrompt?: string;
  /** Replies whose stored copy differs from what streamed. */
  copies: ReplyCopy[];
  /** Whether every streamed word is stored, so the live buffer must end empty. */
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

function pick<T>(random: () => number, weighted: [T, number][]): T {
  let roll = random() * weighted.reduce((sum, [, weight]) => sum + weight, 0);
  for (const [value, weight] of weighted) {
    roll -= weight;
    if (roll < 0) return value;
  }
  return weighted[0]?.[0] as T;
}

/**
 * One generated session, in the frame shapes Hermes 0.19 sends: one
 * `message.start` per turn or per message, commentary sealed by
 * `message.interim`, thinking and reasoning frames, `tool.generating` before
 * each call, ids unique or reused per step as some models number them, and a
 * `session.info` after the turn. Hermes writes each row right after the frames
 * that showed it (the call row before the tool runs, the answer before
 * `message.complete`), in order; the app reads them late, sometimes from a
 * fetch that left before a write.
 *
 * The turn ends normally, on an empty reply, on Stop, on a provider error, or
 * with its terminal frame lost (the gateway dropped; the app ends it once the
 * run is settled). A normal reply's stored copy is exact, lost a space, or was
 * cut. A second prompt may follow, sent during the turn or right after it,
 * sometimes the same words as the first, sometimes with the same answer.
 *
 * The spec the session is checked against, written from the requirement and
 * not from the code: nothing shown is ever lost or shortened, except that once
 * the person's next prompt is stored, a reply's stored copy is the one shown;
 * nothing is drawn twice; and the session ends on: every commentary as
 * streamed; the reply as streamed, or its stored copy once a later prompt is
 * stored; what a stopped or failed reply had streamed; a lost-end reply as
 * Hermes stored it; nothing for an empty reply.
 */
function generate(seed: number): Scenario {
  const random = rng(seed);
  const ops: Op[] = [];
  const texts: string[] = [];
  const toolIds: string[] = [];
  const copies: ReplyCopy[] = [];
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
  const ending = pick(random, [
    ["normal", 6],
    ["empty", 1],
    ["stop", 1.5],
    ["error", 1.5],
    ["lost", 1.5],
  ] as const);
  const copy =
    ending === "normal"
      ? pick(random, [
          ["exact", 6],
          ["lossy", 2],
          ["cut", 2],
        ] as const)
      : "exact";
  const second =
    ending === "normal"
      ? pick(random, [
          ["none", 6],
          ["during", 2],
          ["after", 2],
        ] as const)
      : "none";
  const samePrompt = second !== "none" && random() < 0.3;
  const secondPrompt =
    second === "none" ? undefined : samePrompt ? "Cherche le fichier." : "Et ensuite ?";
  // Stop lands mid-tool or mid-reply.
  const stopInTool = ending === "stop" && random() < 0.5;
  let settles = ending !== "stop" && ending !== "error";

  frame("message.start");
  frame("thinking.delta", { text: "" });
  if (random() < 0.5) frame("reasoning.delta", { text: "Je regarde la demande." });
  const steps = Math.max(stopInTool ? 1 : 0, Math.floor(random() * 4));
  if (second === "during" && steps === 0) {
    push({ kind: "send", content: secondPrompt ?? "", inProgress: true });
  }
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
    pendingStores.push([
      {
        id: `a${step}`,
        role: "assistant",
        content: commentary,
        tool_calls: calls,
        timestamp: stamp(),
      },
    ]);
    // Every call is stored with its row, run or not.
    for (const call of calls) toolIds.push(call.id);
    for (const call of calls) {
      frame("tool.generating", { name: "read_file" });
      frame("tool.start", { tool_id: call.id, name: "read_file" });
      if (stopInTool && step === steps - 1) {
        // Stopped while the tool runs: Hermes stores what the interrupt left.
        pendingStores.push([
          {
            id: `t${step}${call.id}`,
            role: "tool",
            tool_call_id: call.id,
            content: "[Command interrupted]",
            timestamp: stamp(),
          },
        ]);
        push({ kind: "end", why: "stopped" });
        break;
      }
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
    if (stopInTool && step === steps - 1) break;
    if (second === "during" && step === 0) {
      push({ kind: "send", content: secondPrompt ?? "", inProgress: true });
    }
  }

  if (!stopInTool) {
    const final = ending === "empty" ? "" : sentence(random, "final");
    if (startPerMessage) frame("message.start");
    const pieces = chunks(random, final);
    // A reply cut short streams only its first pieces.
    const cutShort = ending === "stop" || ending === "error" || ending === "lost";
    const streamedPieces = cutShort
      ? pieces.slice(0, Math.max(1, Math.floor(pieces.length / 2)))
      : pieces;
    for (const piece of streamedPieces) frame("message.delta", { text: piece });
    const streamed = streamedPieces.join("");
    if (ending === "stop") {
      push({ kind: "end", why: "stopped" });
      if (streamed.trim()) texts.push(streamed.trim());
    } else if (ending === "error") {
      frame("error", { message: "upstream_provider_failed" });
      if (streamed.trim()) texts.push(streamed.trim());
    } else if (ending === "lost") {
      // Hermes finishes and stores the whole reply; its terminal frame never
      // reaches the app, which ends the turn once the run is settled.
      pendingStores.push([{ id: "final", role: "assistant", content: final, timestamp: stamp() }]);
      while (pendingStores.length) ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
      if (random() < 0.5) ops.push({ kind: "refresh" });
      push({ kind: "end", why: "lost" });
      texts.push(final);
    } else {
      const stored =
        copy === "lossy"
          ? final.replace(/ (?=[^ ]*$)/, "")
          : copy === "cut"
            ? final.slice(0, Math.ceil(final.length / 2)).trim()
            : final;
      if (stored !== final) copies.push({ streamed: final, stored });
      if (stored !== final && second === "none") settles = false;
      pendingStores.push([{ id: "final", role: "assistant", content: stored, timestamp: stamp() }]);
      frame("message.complete", { text: final, status: "complete" });
      frame("session.info", { running: false });
      if (final) texts.push(second === "none" ? final : stored);
    }
  }
  if (second === "after") push({ kind: "send", content: secondPrompt ?? "", inProgress: false });
  // The post-turn series, interleaved with whatever storage is still late.
  for (const _delay of POST_TURN_REFRESH_DELAYS_MS) push({ kind: "refresh" });

  if (secondPrompt) {
    // The queued prompt runs as the next turn once this one is over; its
    // answer is sometimes the very same words.
    while (pendingStores.length) ops.push({ kind: "store", rows: pendingStores.shift() ?? [] });
    pendingStores.push([{ id: "u2", role: "user", content: secondPrompt, timestamp: stamp() }]);
    const lastReply = texts.at(-1);
    const next =
      samePrompt && lastReply?.startsWith("final ") && random() < 0.5
        ? lastReply
        : sentence(random, "next");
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
  return { history, ops, texts, toolIds, secondPrompt, copies, settles };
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
      if (part.type === "text" && part.text.trim()) {
        texts.push(part.text.trim());
        order.push(part.text.trim().split(" ")[0] ?? "");
      }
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

function counts(values: string[]) {
  const out = new Map<string, number>();
  for (const value of values) out.set(value, (out.get(value) ?? 0) + 1);
  return out;
}

const tagOf = (text: string) => (text.includes(" ") ? text.split(" ")[0] : undefined);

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
  // A reply shows as streamed before its stored copy takes its place.
  const asStreamed = scenario.texts.map(
    (text) => scenario.copies.find((copy) => copy.stored === text)?.streamed ?? text,
  );
  const expectedTags = counts(scenario.texts.flatMap((text) => tagOf(text) ?? []));
  for (const [tag, count] of counts(asStreamed.flatMap((text) => tagOf(text) ?? []))) {
    expectedTags.set(tag, Math.max(count, expectedTags.get(tag) ?? 0));
  }
  const at = () => new Date((BASE_S + tick) * 1000).toISOString();
  const laterPromptStored = () => fetched.some((row) => row.id === "u2");

  const check = (label: string) => {
    const now = shown(
      buildHermesSessionChatTurns([...fetched, ...pending], live, {
        pendingMessageIds: new Set(pending.map(({ id }) => id)),
      }),
    );
    // Never lost nor shortened, word for word; once the next prompt is stored,
    // a reply's stored copy may take its place.
    for (const before of previous.texts) {
      if (now.texts.some((text) => text.startsWith(before))) continue;
      const replaced = scenario.copies.some(
        (copy) =>
          copy.streamed.startsWith(before) &&
          laterPromptStored() &&
          now.texts.includes(copy.stored),
      );
      if (!replaced) {
        failures.push(
          `${label}: "${before}" was shown, then lost (now ${JSON.stringify(now.texts)})`,
        );
      }
    }
    // Each generated text opens on its own tag ("c0", "final", "next"): a tag
    // shown more often than the session has such texts is a text drawn twice.
    for (const [tag, count] of counts(now.texts.flatMap((text) => tagOf(text) ?? []))) {
      if (count > (expectedTags.get(tag) ?? 0)) {
        failures.push(`${label}: a text drawn twice ${JSON.stringify(now.texts)}`);
      }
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
    } else if (op.kind === "end") {
      if (turnRunning(live)) {
        live = appendLiveHermesEvent(live, {
          type: "message.complete",
          session_id: SESSION,
          payload: { [ENDED_BY_APP]: op.why },
          receivedAt: at(),
        });
      }
    } else if (op.kind === "send") {
      tick += 1;
      // As the app's send does (dropFinishedLiveTurns), which marks the send.
      live = liveFramesForNewPrompt(live, [...fetched, ...pending], {
        turnInProgress: op.inProgress,
        promptSent: true,
      });
      const mark = live.at(-1);
      if (mark?.type === PROMPT_SENT) live = [...live.slice(0, -1), { ...mark, receivedAt: at() }];
      pending = [
        ...pending,
        { id: "pending:user:2", role: "user", content: op.content, timestamp: at() },
      ];
    } else {
      const lag = index % 3 === 0 && index < scenario.ops.length - 1 ? 2 : 0;
      applied = Math.max(applied, snapshots.length - lag);
      fetched = snapshots[applied] ?? storage;
      // As retainUnpersistedPendingMessages does: a sent prompt goes once a
      // stored one with its words, written after it was sent, comes back.
      pending = pending.filter(
        (message) =>
          !fetched.some(
            (row) =>
              row.role === "user" &&
              row.content === message.content &&
              Number(row.timestamp) * 1000 >= Date.parse(String(message.timestamp)),
          ),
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
      // The session ends on the spec's texts, word for word.
      expect([...result.final.texts].sort(), `seed ${seed}`).toEqual([...scenario.texts].sort());
      expect(counts(result.final.toolIds), `seed ${seed}`).toEqual(counts(scenario.toolIds));
      // Each reply sits under its own prompt.
      if (scenario.secondPrompt) {
        const prompts = result.final.order.flatMap((entry, index) =>
          entry.startsWith("prompt:") ? [index] : [],
        );
        const second = prompts.at(-1) ?? -1;
        expect(result.final.order[second], `seed ${seed}`).toBe(`prompt:${scenario.secondPrompt}`);
        expect(result.final.order.slice(second + 1), `seed ${seed}`).toEqual([
          tagOf(scenario.texts.at(-1) ?? ""),
        ]);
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
        copies: [],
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
  // after the new turn began, as a context compaction run during it restamps
  // the rows it keeps: the match must not hang on those stamps.
  const at = (second: number) => new Date((BASE_S + second) * 1000).toISOString();
  const history: HermesSessionMessage[] = [
    { id: "u0", role: "user", content: "Lance les tests.", timestamp: BASE_S + 12 },
    {
      id: "a0",
      role: "assistant",
      content: "",
      tool_calls: [{ id: "terminal:0", function: { name: "terminal", arguments: "{}" } }],
      timestamp: BASE_S + 12,
    },
    {
      id: "r0",
      role: "tool",
      tool_call_id: "terminal:0",
      content: "RESULT-0",
      timestamp: BASE_S + 12,
    },
    { id: "f0", role: "assistant", content: "Tests OK.", timestamp: BASE_S + 12 },
    { id: "u1", role: "user", content: "Relance-les.", timestamp: BASE_S + 12 },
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
    const stopped = [...steps, frame("message.complete", { [ENDED_BY_APP]: "stopped" }, 5)];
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

describe("what the live copy already shows", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
  const frame = (type: string, payload: Record<string, unknown>, second: number) => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: new Date((BASE_S + second) * 1000).toISOString(),
  });

  it("shows the reasoning of a reply once", () => {
    const live = [
      frame("message.start", {}, 1),
      frame("reasoning.delta", { text: "Je pèse les options." }, 2),
      frame("message.delta", { text: "Voici." }, 3),
      frame("message.complete", { text: "Voici.", status: "complete" }, 4),
    ];
    // The row stays drawn for a call the live frames do not show.
    const stored: HermesSessionMessage[] = [
      user,
      {
        id: "a",
        role: "assistant",
        content: "Voici.",
        reasoning: "Je pèse les options.",
        tool_calls: [{ id: "call_unseen" }],
      },
    ];
    const reasoning = buildHermesSessionChatTurns(stored, live)
      .flatMap((turn) => turn.parts)
      .filter((part) => part.type === "reasoning");
    expect(reasoning).toHaveLength(1);
  });

  it("shows one version of a reply whose stored copy is worded otherwise", () => {
    const live = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "La réponse entière, mot pour mot." }, 2),
      frame(
        "message.complete",
        { text: "La réponse entière, mot pour mot.", status: "complete" },
        3,
      ),
    ];
    const stored: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "La réponse coupée" },
    ];
    expect(shown(buildHermesSessionChatTurns(stored, live)).texts).toEqual([
      "La réponse entière, mot pour mot.",
    ]);
  });

  it("never shows an empty reply's status as its words", () => {
    const live = [
      frame("message.start", {}, 1),
      frame("message.complete", { status: "complete" }, 2),
    ];
    expect(shown(buildHermesSessionChatTurns([user], live)).texts).toEqual([]);
  });
});

describe("a turn whose terminal frame never came", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
  const frame = (type: string, payload: Record<string, unknown>, second: number) => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: new Date((BASE_S + second) * 1000).toISOString(),
  });
  // The gateway dropped during the reply (the Mac slept, Hermes restarted);
  // Hermes finished the turn and stored it.
  const cut = [
    frame("message.start", {}, 1),
    frame("tool.start", { tool_id: "call_1", name: "read_file" }, 2),
    frame("message.delta", { text: "Voici le résumé : tro" }, 3),
  ];
  const stored: HermesSessionMessage[] = [
    user,
    { id: "a", role: "assistant", content: "", tool_calls: [{ id: "call_1" }] },
    { id: "t", role: "tool", tool_call_id: "call_1", content: "ok" },
    { id: "f", role: "assistant", content: "Voici le résumé : trois points." },
  ];

  it("is ended by the app once the run is settled, and its stored copy replaces it", () => {
    // Running, it is never touched: the turn may still be going.
    expect(settleLiveFrames(cut, stored)).toEqual({ frames: cut, settled: false });
    // What settleSessionRun and the gateway recovery record (endRunningTurn).
    const ended = [...cut, frame("message.complete", { [ENDED_BY_APP]: "lost" }, 4)];
    expect(turnRunning(cut)).toBe(true);
    expect(turnRunning(ended)).toBe(false);
    expect(settleLiveFrames(ended, stored)).toEqual({ frames: [], settled: true });
    const view = shown(buildHermesSessionChatTurns(stored, []));
    expect(view.texts).toEqual(["Voici le résumé : trois points."]);
  });

  it("retires a finished turn once the next prompt is stored, before its turn shows", () => {
    // The reply's stored copy lost a space; the next prompt is stored after
    // the turn ended, and its own turn has not sent a frame yet.
    const done = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "Trois points clés." }, 2),
      frame("message.complete", { text: "Trois points clés.", status: "complete" }, 3),
      // The person sent the next prompt (the app marks it).
      frame(PROMPT_SENT, {}, 4),
    ];
    const stored: HermesSessionMessage[] = [
      { ...user, timestamp: BASE_S },
      { id: "a", role: "assistant", content: "Trois pointsclés.", timestamp: BASE_S + 2 },
      { id: "u2", role: "user", content: "Et ensuite ?", timestamp: BASE_S + 5 },
    ];
    // Until then the reply shows as streamed, once.
    expect(shown(buildHermesSessionChatTurns(stored.slice(0, 2), done)).texts).toEqual([
      "Trois points clés.",
    ]);
    const settled = settleLiveFrames(done, stored);
    expect(settled).toEqual({ frames: [], settled: true });
    expect(shown(buildHermesSessionChatTurns(stored, settled.frames)).texts).toEqual([
      "Trois pointsclés.",
    ]);
  });

  it("lets a rewrite take back a reply not stored yet", () => {
    const finished = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "Une réponse à refaire." }, 2),
      frame("message.complete", { text: "Une réponse à refaire.", status: "complete" }, 3),
    ];
    // A send waits for it; a regenerate (forgetFinishedTurns) does not.
    expect(liveFramesForNewPrompt(finished, [user], { turnInProgress: false })).toEqual(finished);
    expect(
      liveFramesForNewPrompt(finished, [user], { turnInProgress: true, waitForReply: false }),
    ).toEqual([]);
  });

  it("takes back an end the poll recorded too early when the turn goes on", () => {
    const early = [...cut, frame("message.complete", { [ENDED_BY_APP]: "lost" }, 4)];
    const goesOn = appendLiveHermesEvent(early, frame("message.delta", { text: "is points." }, 5));
    // One turn: the end is gone and the reply reads from its start.
    expect(goesOn.some((event) => event.type === "message.complete")).toBe(false);
    expect(shown(buildHermesSessionChatTurns([user], goesOn)).texts).toEqual([
      "Voici le résumé : trois points.",
    ]);
    // A new turn is a new turn: the end stays.
    const next = appendLiveHermesEvent(early, frame("message.start", {}, 5));
    expect(next.filter((event) => event.type === "message.complete")).toHaveLength(1);
  });

  it("lets a late terminal frame end its turn, and drops one whose turn is gone", () => {
    const ended = [...cut, frame("message.complete", { [ENDED_BY_APP]: "lost" }, 4)];
    const late = frame("message.complete", { text: "Voici le résumé : trois points." }, 5);
    // Still buffered: the real end replaces the one the app recorded.
    expect(appendLiveHermesEvent(ended, late)).toEqual([...cut, late]);
    // Settled already: the turn is over and shown from its stored copy.
    const settledEnd = [frame("message.complete", { text: "Fini." }, 3)];
    expect(appendLiveHermesEvent(settledEnd, late)).toBe(settledEnd);
    expect(appendLiveHermesEvent([], late)).toEqual([]);
    // A failure stays: Hermes never stores it.
    const failed = frame("message.complete", { text: "Error: boom", status: "error" }, 5);
    expect(appendLiveHermesEvent([], failed)).toHaveLength(1);
  });

  it("keeps what a stopped reply streamed when its prompt is stored late", () => {
    // Stopped before Hermes wrote the prompt: it is stamped after the turn's
    // end, but the person sent nothing later, so it is still this turn's.
    const stopped = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "Début de réponse" }, 2),
      frame("message.complete", { [ENDED_BY_APP]: "stopped" }, 3),
    ];
    const late: HermesSessionMessage[] = [{ ...user, timestamp: BASE_S + 9 }];
    expect(settleLiveFrames(stopped, late).frames).toEqual(stopped);
    expect(shown(buildHermesSessionChatTurns(late, stopped)).texts).toEqual(["Début de réponse"]);
  });

  it("takes back a lost end only for a frame that proves it is the same turn", () => {
    const polled = [...cut, frame("message.complete", { [ENDED_BY_APP]: "lost" }, 4)];
    // A background subagent reports after its turn: it proves nothing.
    const report = frame("subagent.progress", { subagent_id: "bg", summary: "En cours" }, 5);
    expect(appendLiveHermesEvent(polled, report).at(-2)?.type).toBe("message.complete");
    // Across a dropped socket, a delta may be the next turn's: it proves nothing.
    const across = [...cut, frame("message.complete", { [ENDED_BY_APP]: "cut" }, 4)];
    const delta = frame("message.delta", { text: "suite" }, 5);
    expect(
      appendLiveHermesEvent(across, delta).filter((e) => e.type === "message.complete"),
    ).toHaveLength(1);
    // A tool frame for a call the turn made proves it.
    const done = frame("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }, 5);
    expect(appendLiveHermesEvent(across, done).some((e) => e.type === "message.complete")).toBe(
      false,
    );
    // A call the turn never made does not.
    const other = frame("tool.complete", { tool_id: "call_9", name: "read_file", result: "ok" }, 5);
    expect(
      appendLiveHermesEvent(across, other).filter((e) => e.type === "message.complete"),
    ).toHaveLength(1);
  });

  it("reads a commentary sealed after a cut against what streamed after it", () => {
    // Before the drop, the first letter of one commentary; after it, another
    // commentary whose seal arrives (the first one's went with the socket).
    const frames = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "c" }, 2),
      frame(CUT, { prompts: 1 }, 3),
      frame("message.delta", { text: "c1 puis ok." }, 4),
      frame("message.interim", { text: "c1 puis ok.", already_streamed: true }, 5),
    ];
    expect(shown(buildHermesSessionChatTurns([user], frames)).texts).toEqual(["c", "c1 puis ok."]);
  });

  it("marks a send after a turn that waits for its stored copy", () => {
    const done = [
      frame("message.start", {}, 1),
      frame("message.delta", { text: "Pas encore stockée." }, 2),
      frame("message.complete", { text: "Pas encore stockée.", status: "complete" }, 3),
    ];
    const kept = liveFramesForNewPrompt(done, [user], { turnInProgress: false, promptSent: true });
    expect(kept.slice(0, 3)).toEqual(done);
    expect(kept.at(-1)?.type).toBe(PROMPT_SENT);
    // Nothing waits: no mark.
    expect(liveFramesForNewPrompt([], [user], { turnInProgress: false, promptSent: true })).toEqual(
      [],
    );
  });

  it("lets a send drop a turn left open", () => {
    expect(liveFramesForNewPrompt(cut, stored, { turnInProgress: false })).toEqual([]);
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
