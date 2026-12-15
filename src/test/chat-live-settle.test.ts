import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AgentChatTurn,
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
import {
  type FrameMark,
  ledgerEnd,
  ledgerOnFrame,
  ledgerSend,
  type TurnLedger,
} from "../lib/live-turn-ledger";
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
  /** The app ends a turn whose terminal frame will never come (Stop, or the
   * runtime reporting the session idle): what endRunningTurn records. */
  | { kind: "end"; why: "stopped" | "runtime" }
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
 * `message.start` per turn (two in a row for a turn the gateway starts
 * itself; never one per message, `tui_gateway/server.py`), commentary sealed by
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
  // A turn the gateway starts itself opens on two message.start in a row.
  const doubleStart = random() < 0.5;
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
  if (doubleStart) frame("message.start");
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
      push({ kind: "end", why: "runtime" });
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
    const promptRow: HermesSessionMessage = {
      id: "u2",
      role: "user",
      content: secondPrompt,
      timestamp: stamp(),
    };
    const lastReply = texts.at(-1);
    const next =
      samePrompt && lastReply?.startsWith("final ") && random() < 0.5
        ? lastReply
        : sentence(random, "next");
    texts.push(next);
    frame("message.start");
    // Hermes stores a turn's prompt before the turn shows anything.
    ops.push({ kind: "store", rows: [promptRow] });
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
  // The session's turn ledger (live-turn-ledger.ts), and where the protocol
  // stood at each snapshot (a fetch's mark).
  let ledger: TurnLedger = { epoch: 0, starts: 0, seq: 0 };
  const marks: FrameMark[] = [];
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
    marks.push({ seq: ledger.seq, epoch: ledger.epoch });
    if (op.kind === "frame") {
      tick += 1;
      // As the stream hook takes a frame (the session is working: the person sent).
      const outcome = ledgerOnFrame(
        ledger,
        live,
        { type: op.type, session_id: SESSION, payload: op.payload, receivedAt: at() },
        { working: true, stored: [...fetched, ...pending] },
      );
      ledger = outcome.ledger;
      live = outcome.frames;
    } else if (op.kind === "store") {
      storage = [...storage, ...op.rows];
    } else if (op.kind === "end") {
      const ended = ledgerEnd(ledger, live, op.why);
      if (ended) ({ ledger, frames: live } = ended);
    } else if (op.kind === "send") {
      tick += 1;
      // As the app's send does (dropFinishedLiveTurns): the next turn runs it.
      ledger = ledgerSend(ledger, { id: "pending:user:2", text: op.content });
      live = liveFramesForNewPrompt(live, [...fetched, ...pending], {
        turnInProgress: op.inProgress,
      });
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
      live = settleLiveFrames(
        live,
        [...fetched, ...pending],
        marks[applied] ?? {
          seq: ledger.seq,
          epoch: ledger.epoch,
        },
      ).frames;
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

/** Raw frames as the stream hook takes them: each tagged with its turn. */
function tagged(
  raw: { type: string; payload?: Record<string, unknown>; second?: number }[],
  options: { working?: boolean; sent?: { id: string; text: string } } = {},
): LiveHermesEvent[] {
  let ledger: TurnLedger = { epoch: 0, starts: 0, seq: 0 };
  if (options.sent) ledger = ledgerSend(ledger, options.sent);
  let frames: LiveHermesEvent[] = [];
  raw.forEach(({ type, payload, second }, index) => {
    const outcome = ledgerOnFrame(
      ledger,
      frames,
      {
        type,
        session_id: SESSION,
        payload: payload ?? {},
        receivedAt: new Date((BASE_S + (second ?? index + 1)) * 1000).toISOString(),
      },
      { working: options.working ?? true, stored: [] },
    );
    ledger = outcome.ledger;
    frames = outcome.frames;
  });
  return frames;
}
const raw = (type: string, payload: Record<string, unknown> = {}) => ({ type, payload });
/** A fetch issued after every frame so far. */
const AFTER: FrameMark = { seq: Number.MAX_SAFE_INTEGER, epoch: 0 };

describe("settleLiveFrames", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go", timestamp: BASE_S };
  const streamed = tagged([
    raw("message.start"),
    raw("tool.start", { tool_id: "c1", name: "read_file" }),
    raw("tool.complete", { tool_id: "c1", name: "read_file", result: "ok" }),
    raw("message.delta", { text: "The whole answer, at length." }),
    raw("message.complete", { text: "The whole answer, at length." }),
  ]);
  const step: HermesSessionMessage[] = [
    { id: "a", role: "assistant", content: "", tool_calls: [{ id: "c1" }], timestamp: BASE_S + 1 },
    { id: "t", role: "tool", tool_call_id: "c1", content: "ok", timestamp: BASE_S + 2 },
  ];

  it("keeps the live copy while the stored turn is still mid-loop", () => {
    const result = settleLiveFrames(streamed, [user, ...step], AFTER);
    expect(result.settled).toBe(false);
    expect(result.frames.map((frame) => frame.type)).toEqual(streamed.map((frame) => frame.type));
  });

  it("keeps the live copy when the stored reply does not contain it", () => {
    const cut = { id: "f", role: "assistant" as const, content: "The whole" };
    const result = settleLiveFrames(streamed, [user, ...step, cut], AFTER);
    expect(result.settled).toBe(false);
    const texts = shown(buildHermesSessionChatTurns([user, ...step, cut], result.frames)).texts;
    expect(texts).toEqual(["The whole answer, at length."]);
  });

  it("lets a stored reply that contains or extends the live one replace it", () => {
    for (const content of [
      "The whole answer, at length.",
      "The whole answer, at length. And more.",
    ]) {
      const final = { id: "f", role: "assistant" as const, content };
      expect(settleLiveFrames(streamed, [user, ...step, final], AFTER)).toEqual({
        frames: [],
        settled: true,
      });
    }
  });

  it("places a turn only once a fetch left after it showed something", () => {
    // Fetched before its first frame: the newest prompt may not be its own.
    const final = { id: "f", role: "assistant" as const, content: "The whole answer, at length." };
    const before: FrameMark = { seq: 1, epoch: 0 };
    expect(settleLiveFrames(streamed, [user, ...step, final], before).settled).toBe(false);
    expect(settleLiveFrames(streamed, [user, ...step, final]).settled).toBe(false);
  });

  it("reads a resume's mark that the turn missed nothing as showing nothing", () => {
    // The turn showed nothing before the drop: its prompt may not be stored
    // yet, so a fetch must not take the newest stored prompt for its own.
    const opened = tagged([raw("message.start")]);
    const resumed: LiveHermesEvent[] = [
      ...opened,
      {
        type: "message.delta",
        session_id: SESSION,
        payload: { text: "", inflight: true, continuous: true },
        receivedAt: new Date(BASE_S * 1000).toISOString(),
        turn: "0:1",
        epoch: 1,
        seq: 2,
      },
    ];
    const earlier = { id: "a", role: "assistant" as const, content: "Bonjour.", timestamp: BASE_S };
    const result = settleLiveFrames(resumed, [user, earlier], { seq: 5, epoch: 1 });
    expect(result.frames.some((frame) => frame.prompt)).toBe(false);
  });

  it("never touches a turn still running: its reply, a pending approval", () => {
    const final = { id: "f", role: "assistant" as const, content: "Done." };
    const chained = tagged([
      raw("message.start"),
      raw("reasoning.delta", { text: "Checking the job." }),
      raw("approval.request", { request_id: "ap-1", command: "rm -rf build" }),
    ]);
    expect(settleLiveFrames(chained, [user, final], AFTER).frames.length).toBe(chained.length);
  });

  it("settles a turn that died mid-loop on what Hermes stored, keeping its error", () => {
    const died = tagged([
      raw("message.start"),
      raw("message.delta", { text: "Je lance la commande." }),
      raw("message.interim", { text: "Je lance la commande.", already_streamed: true }),
      raw("tool.start", { tool_id: "c1", name: "terminal" }),
      raw("tool.complete", { tool_id: "c1", name: "terminal", result: "ok" }),
      raw("error", { message: "upstream failed" }),
    ]);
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
    const result = settleLiveFrames(died, stored, AFTER);
    expect(result).toEqual({ frames: [died.at(-1)], settled: true });
    expect(liveFramesForNewPrompt(died, stored, { turnInProgress: false })).toEqual([]);
  });

  it("waits while the stored text sits in a row still mid-loop", () => {
    const said = tagged([
      raw("message.start"),
      raw("message.delta", { text: "Je vérifie." }),
      raw("message.complete", { text: "Je vérifie.", status: "complete" }),
    ]);
    const midLoop: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "Je vérifie.", tool_calls: [{ id: "c9" }] },
      { id: "t", role: "tool", tool_call_id: "c9", content: "ok" },
    ];
    expect(settleLiveFrames(said, midLoop, AFTER).settled).toBe(false);
  });

  it("lets a send drop a reply whose earlier steps Hermes summarized away", () => {
    const final = { id: "f", role: "assistant" as const, content: "The whole answer, at length." };
    const placed = settleLiveFrames(streamed, [user, final], AFTER);
    expect(placed.settled).toBe(false);
    expect(liveFramesForNewPrompt(placed.frames, [user, final], { turnInProgress: false })).toEqual(
      [],
    );
  });

  it("never hides a stored text behind a shorter live one", () => {
    const stored: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "Je cherche le fichier.", tool_calls: [{ id: "c1" }] },
    ];
    const lagging = settleLiveFrames(
      tagged([raw("message.start"), raw("message.delta", { text: "Je" })]),
      stored,
      AFTER,
    ).frames;
    const texts = shown(buildHermesSessionChatTurns(stored, lagging)).texts;
    expect(texts).toContain("Je cherche le fichier.");
  });

  it("keeps the current turn's error frames, which Hermes never stores", () => {
    const withError = tagged([
      raw("message.start"),
      raw("tool.start", { tool_id: "c1", name: "read_file" }),
      raw("tool.complete", { tool_id: "c1", name: "read_file", result: "ok" }),
      raw("message.delta", { text: "The whole answer, at length." }),
      raw("error", { message: "upstream failed" }),
    ]);
    const final = { id: "f", role: "assistant" as const, content: "The whole answer, at length." };
    const result = settleLiveFrames(withError, [user, ...step, final], AFTER);
    expect(result.frames.map((frame) => frame.type)).toEqual(["error"]);
  });
});

describe("which prompt is a turn's", () => {
  const history: HermesSessionMessage[] = [
    { id: "u0", role: "user", content: "Lance les tests." },
    { id: "a0", role: "assistant", content: "", tool_calls: [{ id: "terminal:0" }] },
    { id: "r0", role: "tool", tool_call_id: "terminal:0", content: "RESULT-0" },
    { id: "f0", role: "assistant", content: "Tests OK." },
  ];
  const run = [
    raw("message.start"),
    raw("tool.start", { tool_id: "terminal:0", name: "terminal" }),
    raw("tool.complete", { tool_id: "terminal:0", name: "terminal", result: "ok" }),
    raw("message.delta", { text: "Tests OK." }),
    raw("message.complete", { text: "Tests OK.", status: "complete" }),
  ];

  it("never settles a turn on an earlier one that looks the same", () => {
    // The gateway started it on its own; the fetch left before it showed
    // anything, so the newest stored prompt may not be its own yet.
    const chained = tagged(run, { working: false });
    const early: FrameMark = { seq: 1, epoch: 0 };
    const result = settleLiveFrames(chained, history, early);
    expect(result.settled).toBe(false);
    expect(shown(buildHermesSessionChatTurns(history, result.frames)).toolIds).toEqual([
      "terminal:0",
      "terminal:0",
    ]);
    // Hermes stores its prompt before its first frame: fetched after, it is placed.
    const stored = [
      ...history,
      { id: "u1", role: "user" as const, content: "Background job finished." },
      { id: "a1", role: "assistant" as const, content: "", tool_calls: [{ id: "terminal:0" }] },
      { id: "r1", role: "tool" as const, tool_call_id: "terminal:0", content: "ok" },
      { id: "f1", role: "assistant" as const, content: "Tests OK." },
    ];
    expect(settleLiveFrames(chained, stored, AFTER)).toEqual({ frames: [], settled: true });
  });

  it("runs the prompt this app sent, stored or not yet", () => {
    const sent = tagged(run, { sent: { id: "pending:user:1", text: "Relance-les." } });
    const pendingRow = { id: "pending:user:1", role: "user" as const, content: "Relance-les." };
    // Not stored yet: the earlier turn stays whole, the reply is live.
    const waiting = settleLiveFrames(sent, [...history, pendingRow]);
    expect(waiting.settled).toBe(false);
    // Stored (its words, whatever its id): the turn's own rows replace it.
    const stored = [
      ...history,
      { id: "u1", role: "user" as const, content: "Relance-les." },
      { id: "a1", role: "assistant" as const, content: "", tool_calls: [{ id: "terminal:0" }] },
      { id: "r1", role: "tool" as const, tool_call_id: "terminal:0", content: "ok" },
      { id: "f1", role: "assistant" as const, content: "Tests OK." },
    ];
    expect(settleLiveFrames(sent, stored)).toEqual({ frames: [], settled: true });
  });

  it("counts turns of one connection from one placed turn", () => {
    // Two turns; the second is placed by a fetch after it showed text, the
    // first one prompt before it.
    const both = tagged([
      ...run,
      raw("message.start"),
      raw("message.start"),
      raw("message.delta", { text: "Encore." }),
    ]);
    const stored = [
      ...history.slice(0, 0),
      { id: "u1", role: "user" as const, content: "Lance." },
      { id: "a1", role: "assistant" as const, content: "", tool_calls: [{ id: "terminal:0" }] },
      { id: "r1", role: "tool" as const, tool_call_id: "terminal:0", content: "ok" },
      { id: "f1", role: "assistant" as const, content: "Tests OK." },
      { id: "u2", role: "user" as const, content: "[Objectif] Continue." },
    ];
    const result = settleLiveFrames(both, stored, AFTER);
    // The first turn is covered and goes; the second, running, stays, placed.
    expect(result.frames.every((frame) => frame.turn === "0:2")).toBe(true);
    expect(result.frames[0]?.prompt).toBe("u2");
  });

  it("reads past a continuation Hermes stores mid-turn", () => {
    const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
    const live = tagged([
      raw("message.start"),
      raw("message.delta", { text: "Je regarde." }),
      raw("message.interim", { text: "Je regarde." }),
      raw("tool.start", { tool_id: "call_c1", name: "read_file" }),
      raw("tool.complete", { tool_id: "call_c1", name: "read_file", result: "ok" }),
      raw("message.delta", { text: "Voici la suite." }),
      raw("message.complete", { text: "Voici la suite.", status: "complete" }),
      raw("session.info", { running: false }),
    ]);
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
    expect(settleLiveFrames(live, stored, AFTER)).toEqual({ frames: [], settled: true });
  });
});

describe("a turn that failed or was stopped", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
  const steps = [
    raw("message.start"),
    raw("message.delta", { text: "Je lance la commande." }),
    raw("message.interim", { text: "Je lance la commande." }),
    raw("tool.start", { tool_id: "call_1", name: "terminal" }),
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
    let ledger: TurnLedger = { epoch: 0, starts: 0, seq: 0 };
    let frames: LiveHermesEvent[] = [];
    for (const { type, payload } of steps) {
      ({ ledger, frames } = ledgerOnFrame(
        ledger,
        frames,
        { type, payload, session_id: SESSION, receivedAt: new Date().toISOString() },
        { working: true, stored: [] },
      ));
    }
    expect(turnRunning(frames)).toBe(true);
    const stopped = ledgerEnd(ledger, frames, "stopped");
    expect(stopped && turnRunning(stopped.frames)).toBe(false);
    expect(settleLiveFrames(stopped?.frames ?? [], stored, AFTER)).toEqual({
      frames: [],
      settled: true,
    });
  });

  it("never keeps a failed turn above the next prompt", () => {
    const failed = tagged([
      ...steps,
      raw("tool.complete", { tool_id: "call_1", name: "terminal", result: "ok" }),
      raw("message.complete", { text: "Error: Invalid API response", status: "error" }),
    ]);
    expect(liveFramesForNewPrompt(failed, stored, { turnInProgress: false })).toEqual([]);
  });

  it("drops a finished turn once Hermes stored a later prompt", () => {
    const finished = [
      ...steps,
      raw("tool.complete", { tool_id: "call_1", name: "terminal", result: "ok" }),
      raw("message.delta", { text: "Une réponse jamais stockée." }),
      raw("message.complete", { text: "Une réponse jamais stockée.", status: "complete" }),
    ];
    const both = tagged([
      ...finished,
      raw("message.start"),
      raw("message.delta", { text: "Bien" }),
    ]);
    const later = [...stored, { id: "u2", role: "user" as const, content: "Réessaie." }];
    const result = settleLiveFrames(both, later, AFTER);
    expect(result.frames.every((frame) => frame.turn === "0:2")).toBe(true);
  });
});

describe("what the live copy already shows", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };

  it("shows the reasoning of a reply once", () => {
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
    const live = settleLiveFrames(
      tagged([
        raw("message.start"),
        raw("reasoning.delta", { text: "Je pèse les options." }),
        raw("message.delta", { text: "Voici." }),
      ]),
      stored,
      AFTER,
    ).frames;
    const reasoning = buildHermesSessionChatTurns(stored, live)
      .flatMap((turn) => turn.parts)
      .filter((part) => part.type === "reasoning");
    expect(reasoning).toHaveLength(1);
  });

  it("shows one version of a reply whose stored copy is worded otherwise", () => {
    const stored: HermesSessionMessage[] = [
      user,
      { id: "a", role: "assistant", content: "La réponse coupée" },
    ];
    const live = settleLiveFrames(
      tagged([
        raw("message.start"),
        raw("message.delta", { text: "La réponse entière, mot pour mot." }),
        raw("message.complete", { text: "La réponse entière, mot pour mot.", status: "complete" }),
      ]),
      stored,
      AFTER,
    ).frames;
    expect(shown(buildHermesSessionChatTurns(stored, live)).texts).toEqual([
      "La réponse entière, mot pour mot.",
    ]);
  });

  it("never shows an empty reply's status as its words", () => {
    const live = tagged([raw("message.start"), raw("message.complete", { status: "complete" })]);
    expect(shown(buildHermesSessionChatTurns([user], live)).texts).toEqual([]);
  });

  it("keeps a reply whole when a subagent reports in the middle of it", () => {
    const live = tagged([
      raw("message.start"),
      raw("message.delta", { text: "Voici le résumé, " }),
      raw("subagent.progress", { subagent_id: "fond", summary: "En cours" }),
      raw("message.delta", { text: "puis la conclusion." }),
      raw("message.complete", { text: "Voici le résumé, puis la conclusion." }),
    ]);
    expect(shown(buildHermesSessionChatTurns([user], live)).texts).toEqual([
      "Voici le résumé, puis la conclusion.",
    ]);
    const stored = [
      ...[user],
      { id: "f", role: "assistant" as const, content: "Voici le résumé, puis la conclusion." },
    ];
    expect(settleLiveFrames(live, stored, AFTER).settled).toBe(true);
  });
});

describe("a turn that went on across a dropped socket", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
  const at = (type: string, payload: Record<string, unknown>, epoch: number): LiveHermesEvent => ({
    type,
    session_id: SESSION,
    payload,
    receivedAt: new Date().toISOString(),
    turn: "0:1",
    epoch,
  });
  const texts = (frames: LiveHermesEvent[]) =>
    shown(buildHermesSessionChatTurns([user], frames)).texts;

  it("starts the final as a text of its own when the step before it was missed", () => {
    // The commentary streamed, the resume gave back its end; the tool step
    // went with the socket; the final opens on Hermes' paragraph break.
    const frames = [
      at("message.start", {}, 0),
      at("message.delta", { text: "Je lis" }, 0),
      at("message.delta", { text: " la note.", inflight: true, resumed: true }, 1),
      at("message.delta", { text: "\n\nVoici le résumé." }, 1),
    ];
    expect(texts(frames)).toEqual(["Je lis la note.", "Voici le résumé."]);
    // Its end is the final alone: the commentary stays.
    const ended = [...frames, at("message.complete", { text: "Voici le résumé." }, 1)];
    expect(texts(ended)).toEqual(["Je lis la note.", "Voici le résumé."]);
  });

  it("reads a final that runs on across the model's own paragraph whole at its end", () => {
    const frames = [
      at("message.start", {}, 0),
      at("message.delta", { text: "Premier" }, 0),
      at("message.delta", { text: " paragraphe.", inflight: true, resumed: true }, 1),
      at("message.delta", { text: "\n\nSecond paragraphe." }, 1),
      at("message.complete", { text: "Premier paragraphe.\n\nSecond paragraphe." }, 1),
    ];
    expect(texts(frames)).toEqual(["Premier paragraphe.\n\nSecond paragraphe."]);
  });

  it("seals a commentary split where the socket dropped as one", () => {
    const frames = [
      at("message.start", {}, 0),
      at("message.delta", { text: "Je li" }, 0),
      at("message.delta", { text: "s la note." }, 1),
      at("message.interim", { text: "Je lis la note.", already_streamed: true }, 1),
    ];
    expect(texts(frames)).toEqual(["Je lis la note."]);
  });

  it("makes a final split where the socket dropped whole at its end", () => {
    const frames = [
      at("message.start", {}, 0),
      at("message.delta", { text: "Voici le rés" }, 0),
      at("message.delta", { text: "ts clés." }, 1),
      at("message.complete", { text: "Voici le résumé : trois points clés." }, 1),
    ];
    expect(texts(frames)).toEqual(["Voici le résumé : trois points clés."]);
  });
});

describe("what a fetch settles once a turn is over", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
  const at = (
    type: string,
    payload: Record<string, unknown>,
    epoch: number,
    seq: number,
    turn = "0:1",
  ): LiveHermesEvent => ({ type, session_id: SESSION, payload, receivedAt: "", turn, epoch, seq });

  it("lets a turn that ended unseen go on Hermes' copy, though the live one lost words", () => {
    // It went on across a dropped socket, then ended unseen (the next turn
    // started before its terminal frame).
    const frames = [
      at("message.start", {}, 0, 1),
      at("message.delta", { text: "Voici le" }, 0, 2),
      at("message.delta", { text: "ts clés." }, 1, 3),
      at("message.complete", { status: "unseen" }, 1, 4),
    ];
    const stored = [
      user,
      { id: "f", role: "assistant" as const, content: "Voici le résumé : trois points clés." },
    ];
    expect(settleLiveFrames(frames, stored, { seq: 9, epoch: 1 }).frames).toEqual([]);
  });

  it("lets a finished turn of an earlier connection go, though its prompt was never placed", () => {
    const frames = [
      at("message.start", {}, 0, 1),
      at("message.delta", { text: "Alpha, puis la suite." }, 0, 2),
      at("message.complete", { text: "Alpha, puis la suite." }, 0, 3),
      at("message.start", {}, 1, 5, "1:1"),
    ];
    const stored = [
      user,
      { id: "f", role: "assistant" as const, content: "Alpha corrigé ailleurs." },
    ];
    const kept = settleLiveFrames(frames, stored, { seq: 9, epoch: 1 }).frames;
    expect(kept.every((frame) => frame.turn === "1:1")).toBe(true);
  });

  it("places a finished turn when the next one has shown nothing yet", () => {
    // A goal's next turn started before the fetch left; its prompt may be
    // stored already, its rows cannot be.
    const frames = [
      at("message.start", {}, 0, 1),
      at("message.delta", { text: "Étape un." }, 0, 2),
      at("message.complete", { text: "Étape un." }, 0, 3),
      at("message.start", {}, 0, 4, "0:2"),
    ];
    const g1 = { id: "g1", role: "user" as const, content: "[Goal]" };
    const s1 = { id: "s1", role: "assistant" as const, content: "Étape un." };
    const g2 = { id: "g2", role: "user" as const, content: "[Goal]" };
    for (const stored of [
      [user, g1, s1],
      [user, g1, s1, g2],
    ]) {
      const kept = settleLiveFrames(frames, stored, { seq: 4, epoch: 0 }).frames;
      expect(kept.every((frame) => frame.turn === "0:2")).toBe(true);
    }
  });

  it("places a turn whose only text came with its end", () => {
    const frames = [at("message.start", {}, 0, 1), at("message.complete", { text: "Fait." }, 0, 2)];
    const stored = [user, { id: "f", role: "assistant" as const, content: "Fait." }];
    expect(settleLiveFrames(frames, stored, { seq: 9, epoch: 0 }).frames).toEqual([]);
  });

  it("prefers the stored row a fetch found to the pending row the send left", () => {
    const frames = [
      { ...at("message.start", {}, 0, 1), prompt: "u" },
      { ...at("message.delta", { text: "Réponse." }, 0, 2), prompt: "pending:1" },
      { ...at("message.complete", { text: "Réponse." }, 0, 3), prompt: "pending:1" },
    ];
    const stored = [user, { id: "f", role: "assistant" as const, content: "Réponse." }];
    expect(settleLiveFrames(frames, stored).frames).toEqual([]);
  });
});

describe("a turn the app ended itself", () => {
  const user: HermesSessionMessage = { id: "u", role: "user", content: "Go" };
  const start = (): { ledger: TurnLedger; frames: LiveHermesEvent[] } => {
    let ledger: TurnLedger = { epoch: 0, starts: 0, seq: 0 };
    let frames: LiveHermesEvent[] = [];
    for (const { type, payload } of [raw("message.start"), raw("message.delta", { text: "Je " })]) {
      ({ ledger, frames } = ledgerOnFrame(
        ledger,
        frames,
        { type, payload, session_id: SESSION, receivedAt: new Date().toISOString() },
        { working: true, stored: [] },
      ));
    }
    return { ledger, frames };
  };

  it("is ended when the runtime reports it idle, and its stored copy replaces it", () => {
    const { ledger, frames } = start();
    const ended = ledgerEnd(ledger, frames, "runtime");
    expect(ended && turnRunning(ended.frames)).toBe(false);
    const stored = [user, { id: "f", role: "assistant" as const, content: "Je réponds." }];
    expect(settleLiveFrames(ended?.frames ?? [], stored, AFTER)).toEqual({
      frames: [],
      settled: true,
    });
  });

  it("lets a rewrite take back a reply not stored yet", () => {
    const finished = tagged([
      raw("message.start"),
      raw("message.delta", { text: "Ancienne réponse." }),
      raw("message.complete", { text: "Ancienne réponse.", status: "complete" }),
    ]);
    expect(liveFramesForNewPrompt(finished, [user], { turnInProgress: true })).toBe(finished);
    expect(
      liveFramesForNewPrompt(finished, [user], { turnInProgress: true, waitForReply: false }),
    ).toEqual([]);
  });

  it("lets a send drop a turn left open", () => {
    const { frames } = start();
    expect(liveFramesForNewPrompt(frames, [user], { turnInProgress: false })).toEqual([]);
  });
});

describe("a turn longer than the live buffer", () => {
  it("settles once stored, with each tool drawn once", () => {
    const user: HermesSessionMessage = { id: "u", role: "user", content: "Go", timestamp: BASE_S };
    let live: LiveHermesEvent[] = [];
    let ledger: TurnLedger = { epoch: 0, starts: 0, seq: 0 };
    const stored: HermesSessionMessage[] = [user];
    let second = 0;
    const push = (type: string, payload: Record<string, unknown>) => {
      second += 1;
      ({ ledger, frames: live } = ledgerOnFrame(
        ledger,
        live,
        {
          type,
          session_id: SESSION,
          payload,
          receivedAt: new Date((BASE_S + second) * 1000).toISOString(),
        },
        { working: true, stored: [] },
      ));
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
    const placed = settleLiveFrames(live, stored, { seq: ledger.seq - 3, epoch: 0 }).frames;
    const ids = shown(buildHermesSessionChatTurns(stored, placed)).toolIds;
    expect(new Set(ids).size).toBe(80);
    expect(ids.length).toBe(80);
    expect(settleLiveFrames(live, stored, AFTER)).toEqual({ frames: [], settled: true });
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
