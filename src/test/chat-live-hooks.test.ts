import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useLiveEventBuffer } from "../lib/hermes-control-plane/use-session-stream";
import * as rt from "../lib/agent-chat-runtime";
import * as lto from "../lib/live-turn-overlap";
import * as ptr from "../lib/post-turn-refresh";
import type { HermesSessionMessage } from "../lib/tauri";

// The chat's live frames across the session hooks: what use-session-stream,
// use-session-activity and use-session-commands do with a session's buffer
// (a turn the gateway chains, a dropped socket and its reconnection, the poll
// settling a run, Stop, a send, a rewrite), replayed over generated sessions.
// The model of those hooks and the generator are the independent audit's
// (passes 3 and 4), updated to the hooks as they now are: the cut mark at a
// drop (markCut), a cut end at reconnection or at the next turn's start, and a
// chained turn marked with the latest prompt the app knows of. Fetches may come
// back late (`async`), and an older answer than the last applied is dropped,
// as listSessionMessagesOrdered does.
//
// Each generated session ends on the screen Hermes' own order gives, and on the
// way nothing shown is lost or shortened, nothing is drawn twice, no row keeps
// running and the buffer empties.

const ENDED = lto.ENDED_BY_APP;
const MARK = lto.PROMPT_SENT;
const S = "sess";
const BASE = 1_790_000_000;
const SKEW = 1500;

type Row = HermesSessionMessage;
type Op =
  | { k: "f"; type: string; payload?: Record<string, unknown> }
  | { k: "store"; rows: Row[]; dt?: number }
  | { k: "replace"; rows: Row[] }
  | { k: "rewrite"; rows: Row[] }
  | { k: "refresh"; label?: string; stale?: number }
  | { k: "flush" }
  | { k: "send"; text: string }
  | { k: "stop" }
  | { k: "settle"; reason?: string }
  | { k: "drop" }
  | { k: "reconnect" }
  | { k: "tick"; n: number };

type Live = rt.LiveHermesEvent[];
type View = { seq: string[]; texts: string[] };

function view(turns: rt.AgentChatTurn[]): View {
  const seq: string[] = [];
  const texts: string[] = [];
  for (const turn of turns) {
    for (const part of turn.parts) {
      if (turn.role === "user") {
        if ("text" in part && part.text.trim()) seq.push(`U:${part.text.trim()}`);
        continue;
      }
      if (part.type === "text" && part.text.trim()) {
        seq.push(`A:${part.text.trim()}`);
        texts.push(part.text.trim());
      } else if (part.type === "tool") {
        seq.push(`T:${part.id}:${part.status}`);
      } else if (part.type === "notice") {
        seq.push(`N:${part.kind}`);
      }
    }
  }
  return { seq, texts };
}
const sq = (t: string) => t.replace(/\s+/g, "");
const isTerminal = (type: string) => rt.isTerminalHermesEvent(type);
const TURN = /^(message|thinking|reasoning|tool|subagent|approval|clarify|sudo|secret)\./;

type Result = {
  name: string;
  anomalies: string[];
  final: string[];
  expected?: string[];
  liveLeft: number;
  open: boolean;
  trace: string[];
};

function replay(
  name: string,
  history: Row[],
  ops: Op[],
  opts: { async?: boolean; expect?: string[] } = {},
): Result {
  let tick = 0;
  let storage: Row[] = [...history];
  let stored: Row[] = storage;
  const snaps: Row[][] = [];
  let pending: Row[] = [];
  let live: Live = [];
  let working = false;
  let connected = true;
  let detached = false;
  let cut = false;
  let queue: { snap: number; keep: boolean; why: string; seq: number }[] = [];
  // listSessionMessagesOrdered : une réponse plus ancienne que la dernière appliquée est jetée.
  let fetchSeq = 0;
  let appliedSeq = 0;
  let prev: View = { seq: [], texts: [] };
  const anomalies: string[] = [];
  const trace: string[] = [];
  const at = () => new Date((BASE + tick) * 1000).toISOString();
  const all = () => [...stored, ...pending];
  const render = () =>
    view(
      rt.buildHermesSessionChatTurns(all(), live, {
        pendingMessageIds: new Set(pending.map((m) => m.id)),
      }),
    );
  const apply = (snap: Row[], keep: boolean, seq = ++fetchSeq) => {
    if (seq < appliedSeq) return;
    appliedSeq = seq;
    stored = snap;
    pending = pending.filter((p) => {
      const pAt = Date.parse(String(p.timestamp));
      return !stored.some(
        (m) =>
          m.role === "user" &&
          m.content === p.content &&
          (typeof m.timestamp !== "number" || m.timestamp * 1000 >= pAt - SKEW),
      );
    });
    if (!keep) live = ptr.settleLiveFrames(live, all()).frames;
  };
  const appRefresh = (why: string, keep = false) => {
    if (opts.async) queue.push({ snap: snaps.length - 1, keep, why, seq: ++fetchSeq });
    else apply(storage, keep);
  };
  const frameCount = (list: Live) => list.filter((e) => e.type !== MARK).length;
  const dropFinished = (turnInProgress: boolean, promptSent: boolean) => {
    const kept = ptr.liveFramesForNewPrompt(live, all(), { turnInProgress, promptSent });
    if (kept === live) return false;
    // La marque est datée sur l'horloge des trames (la même que l'app).
    const last = kept.at(-1);
    const fixed =
      last?.type === MARK && kept !== live
        ? [...kept.slice(0, -1), { ...last, receivedAt: at() }]
        : kept;
    const went = frameCount(fixed) !== frameCount(live);
    live = fixed;
    return went;
  };
  const endRunning = (why: "stopped" | "lost" | "cut") => {
    if (!rt.turnRunning(live)) return false;
    live = rt.appendLiveHermesEvent(live, {
      type: "message.complete",
      session_id: S,
      payload: { [ENDED]: why },
      receivedAt: at(),
    });
    return true;
  };

  ops.forEach((op, index) => {
    snaps.push(storage);
    let label = `${index}:${op.k}`;
    if (op.k === "f") {
      tick += 1;
      label += ` ${op.type}`;
      if (!connected || detached) {
        label += connected ? " (écouteur retiré)" : " (PERDUE)";
      } else {
        const event: rt.LiveHermesEvent = {
          type: op.type,
          session_id: S,
          payload: op.payload ?? {},
          receivedAt: at(),
        };
        // use-session-stream applies liveFramesOnGatewayFrame (the code itself).
        const outcome = ptr.liveFramesOnGatewayFrame(live, event, all(), { working, cut });
        live = outcome.frames;
        if (outcome.cutOver) cut = false;
        if (outcome.refreshKeeping) appRefresh("chained", true);
        if (outcome.refreshSettling) {
          label += " [fin posée au début du tour suivant]";
          appRefresh("afterCut");
        }
        // agentStatusFromHermesEvent
        if (op.type === "error" || isTerminal(op.type)) working = false;
        else if (
          op.type === "message.start" ||
          op.type === "thinking.delta" ||
          op.type === "reasoning.delta" ||
          op.type === "status.update" ||
          op.type.startsWith("tool.") ||
          op.type === "approval.request" ||
          op.type === "clarify.request"
        )
          working = true;
      }
    } else if (op.k === "tick") {
      tick += op.n;
    } else if (op.k === "store") {
      storage = [
        ...storage,
        ...op.rows.map((r) => ({ ...r, timestamp: r.timestamp ?? BASE + tick + (op.dt ?? 0.5) })),
      ];
    } else if (op.k === "replace") {
      storage = op.rows;
    } else if (op.k === "rewrite") {
      live = ptr.liveFramesForNewPrompt(live, [], { turnInProgress: true, waitForReply: false });
      storage = op.rows;
      stored = op.rows;
    } else if (op.k === "refresh") {
      if (op.label) label += ` ${op.label}`;
      apply(snaps[Math.max(0, snaps.length - 1 - (op.stale ?? 0))] ?? storage, false);
    } else if (op.k === "flush") {
      label += ` (${queue.map((q) => q.why).join(",")})`;
      for (const q of queue) apply(snaps[q.snap] ?? storage, q.keep, q.seq);
      queue = [];
    } else if (op.k === "send") {
      tick += 1;
      label += ` « ${op.text} »`;
      const went = dropFinished(working, true);
      if (went) appRefresh("send");
      pending = [
        ...pending,
        { id: `pending:user:${tick}`, role: "user", content: op.text, timestamp: at() },
      ];
      working = true;
      detached = false;
    } else if (op.k === "stop") {
      if (endRunning("stopped")) label += " (fin posée)";
      detached = true;
      working = false;
    } else if (op.k === "settle") {
      working = false;
      label += ` ${op.reason ?? "runtime-idle"}`;
      if (endRunning("lost")) {
        label += " (fin lost posée)";
        if (op.reason !== "bridge-not-running") appRefresh("settle");
      } else label += " (rien)";
    } else if (op.k === "drop") {
      connected = false;
      cut = true;
      // recoverFromGatewayClose marks where frames went missing (markCut).
      live = lto.bufferAtCut(live, rt.promptCount(all()), at(), isTerminal);
    } else if (op.k === "reconnect") {
      connected = true;
      detached = false;
      if (!working) {
        if (endRunning("cut")) label += " (fin cut posée)";
      } else label += " (au travail: rien)";
      appRefresh("reconnect");
    }
    const now = render();
    for (const before of prev.texts) {
      // Gone or shortened; a reply whose opening went with a dropped socket
      // may gain that opening back (its full text replaces the cut one).
      if (!now.texts.some((text) => sq(text).includes(sq(before)))) {
        anomalies.push(`${label}: PERDU « ${before.slice(0, 60)} »`);
      }
    }
    for (let i = 0; i < now.texts.length; i += 1) {
      for (let j = i + 1; j < now.texts.length; j += 1) {
        const a = sq(now.texts[i] as string);
        const b = sq(now.texts[j] as string);
        if (a.length > 3 && b.length > 3 && (a.startsWith(b) || b.startsWith(a))) {
          anomalies.push(
            `${label}: DOUBLON « ${now.texts[i]?.slice(0, 40)} » / « ${now.texts[j]?.slice(0, 40)} »`,
          );
        }
      }
    }
    const marks = live
      .map((e) =>
        e.type === MARK ? "M" : isTerminal(e.type) ? "|" : TURN.test(e.type) ? "." : "_",
      )
      .join("");
    trace.push(`${label} | ${now.seq.join(" · ").slice(0, 600)}  {${marks}}`);
    prev = now;
  });
  const running = prev.seq.filter((s) => s.endsWith(":running"));
  if (running.length) anomalies.push(`FIN: ligne qui tourne encore ${running.join(",")}`);
  const open = rt.turnRunning(live);
  if (open) anomalies.push("FIN: un tour reste ouvert dans le tampon");
  if (opts.expect && opts.expect.join(" · ") !== prev.seq.join(" · ")) {
    anomalies.push(
      `FIN: écran ≠ attendu\n    attendu: ${opts.expect.join(" · ")}\n    vu: ${prev.seq.join(" · ")}`,
    );
  }
  return {
    name,
    anomalies,
    final: prev.seq,
    expected: opts.expect,
    liveLeft: live.length,
    open,
    trace,
  };
}

const row = (id: string, role: Row["role"], content: string, extra: Partial<Row> = {}): Row => ({
  id,
  role,
  content,
  ...extra,
});
const call = (id: string, name = "read_file") => ({
  id,
  type: "function",
  function: { name, arguments: "{}" },
});
const f = (type: string, payload: Record<string, unknown> = {}): Op => ({ k: "f", type, payload });
const R0: Op = { k: "refresh" };
const U0 = row("u0", "user", "Bonjour.", { timestamp: BASE - 60 });
const A0 = row("a0", "assistant", "Bonjour ! Que puis-je faire ?", { timestamp: BASE - 59 });
const U1 = row("u1", "user", "Résume la note.", { timestamp: BASE });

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
const W = ["lire", "fichier", "puis", "note", "résumer", "clé", "ok,", "voir", "suite", "donc"];
type Gen = { name: string; ops: Op[]; expect: string[]; async: boolean; flags: string[] };
function generate(seed: number, allowStartLost: boolean): Gen {
  const r = rng(seed);
  const ops: Op[] = [];
  const flags: string[] = [];
  const sentence = (tag: string) =>
    `${tag} ${Array.from({ length: 2 + Math.floor(r() * 8) }, () => W[Math.floor(r() * W.length)]).join(" ")}.`;
  const chunked = (text: string): Op[] => {
    const out: Op[] = [];
    for (let i = 0; i < text.length; ) {
      const n = 1 + Math.floor(r() * 8);
      out.push(f("message.delta", { text: text.slice(i, i + n) }));
      i += n;
    }
    return out;
  };
  const async = r() < 0.5;
  const maybeRefresh = () => {
    if (r() < 0.3) ops.push(R0);
    if (async && r() < 0.3) ops.push({ k: "flush" });
  };
  // Perturbations.
  const falseLost = r() < 0.45 ? 1 + (r() < 0.3 ? 1 : 0) : 0;
  const cut = r() < 0.5;
  // Où revient la connexion : 0 = après la fin de T1 (avant T2), 1 = pendant un outil de T1,
  // 2 = après le début de T2 (son message.start perdu).
  const reconnectAt = cut ? (allowStartLost ? Math.floor(r() * 3) : Math.floor(r() * 2)) : -1;
  const chainedTurns = r() < 0.6 ? 1 + (r() < 0.4 ? 1 : 0) : 0;
  const lateEnd = !cut && r() < 0.35;
  if (falseLost) flags.push(`faux-lost×${falseLost}`);
  if (cut) flags.push(`coupure@${["entre", "outil", "debut-T2"][reconnectAt]}`);
  if (chainedTurns) flags.push(`enchaînés×${chainedTurns}`);
  if (lateEnd) flags.push("fin-tardive");
  if (async) flags.push("async");
  const expect: string[] = ["U:Bonjour.", "A:Bonjour ! Que puis-je faire ?", "U:Résume la note."];
  ops.push({ k: "send", text: "Résume la note." }, { k: "store", rows: [U1] });
  maybeRefresh();
  // Points d'insertion de la coupure et des faux règlements, en nombre de trames de T1.
  const steps = (r() < 0.8 ? 1 : 0) + (r() < 0.4 ? 1 : 0);
  const finalText = sentence("final");
  let framesSeen = 0;
  const totalEstimate = 6 * steps + finalText.length / 4 + 2;
  const cutAt = cut ? Math.floor(r() * totalEstimate * 0.8) + 1 : -1;
  const lostAt = Array.from({ length: falseLost }, () => Math.floor(r() * totalEstimate) + 1);
  let dropped = false;
  let reconnected = false;
  const reconnect = () => {
    if (dropped && !reconnected) {
      ops.push({ k: "reconnect" });
      reconnected = true;
      maybeRefresh();
    }
  };
  const frame = (op: Op) => {
    framesSeen += 1;
    if (cut && !dropped && framesSeen === cutAt) {
      ops.push({ k: "drop" });
      dropped = true;
    }
    if (!dropped && lostAt.includes(framesSeen)) ops.push({ k: "settle", reason: "faux" });
    ops.push(op);
    maybeRefresh();
  };
  frame(f("message.start"));
  for (let s = 0; s < steps; s += 1) {
    const comm = r() < 0.75 ? sentence(`c${s}`) : "";
    if (comm) {
      for (const d of chunked(comm)) frame(d);
      frame(f("message.interim", { text: comm, already_streamed: true }));
    }
    const id = `call_${seed}_${s}`;
    frame(f("tool.generating", { name: "read_file" }));
    frame(f("tool.start", { tool_id: id, name: "read_file" }));
    if (r() < 0.25) {
      // A subagent the step delegates to (delegate_task).
      flags.push("sous-agent");
      frame(f("subagent.start", { subagent_id: `sa${s}`, goal: "Lire la note" }));
      frame(f("subagent.complete", { subagent_id: `sa${s}`, summary: "Lu." }));
    }
    ops.push({ k: "store", rows: [row(`a${s}`, "assistant", comm, { tool_calls: [call(id)] })] });
    if (reconnectAt === 1 && dropped) reconnect();
    frame(f("tool.complete", { tool_id: id, name: "read_file", result: "ok" }));
    ops.push({ k: "store", rows: [row(`t${s}`, "tool", "ok", { tool_call_id: id })] });
    expect.push(`T:${id}:complete`);
    if (comm) expect.push(`A:${comm}`);
  }
  for (const d of chunked(finalText)) frame(d);
  ops.push({ k: "store", rows: [row("fin", "assistant", finalText)] });
  if (lateEnd) {
    // Le sondage règle le tour juste avant que sa vraie fin arrive.
    if (r() < 0.5) ops.push(R0);
    ops.push({ k: "settle", reason: "course" });
    maybeRefresh();
  }
  frame(f("message.complete", { text: finalText, status: "complete" }));
  frame(f("session.info", { running: false }));
  expect.push(`A:${finalText}`);
  if (r() < 0.25) {
    // A subagent left running in the background reports after its turn.
    flags.push("sous-agent-de-fond");
    frame(f("subagent.progress", { subagent_id: "fond", summary: "En cours" }));
    frame(f("subagent.complete", { subagent_id: "fond", summary: "Fini." }));
  }
  if (
    reconnectAt === 0 ||
    (reconnectAt === 1 && !reconnected) ||
    (reconnectAt === 2 && !chainedTurns)
  ) {
    reconnect();
    // La session « au travail » : le sondage la règle s'il n'y a pas de tour suivant.
    if (!chainedTurns) ops.push(R0, { k: "settle" });
  }
  for (let c = 0; c < chainedTurns; c += 1) {
    const u = row(`u${c + 2}`, "user", `[Objectif] Continue ${c + 2}.`);
    const reply = sentence(["Kappa", "Lambda"][c] ?? "Mu");
    ops.push(f("message.start"), f("message.start"));
    ops.push({ k: "store", rows: [u] });
    const pieces = chunked(reply);
    pieces.forEach((d, i) => {
      if (reconnectAt === 2 && c === 0 && i === Math.min(2, pieces.length - 1)) reconnect();
      ops.push(d);
      maybeRefresh();
    });
    ops.push({ k: "store", rows: [row(`f${c + 2}`, "assistant", reply)] });
    ops.push(
      f("message.complete", { text: reply, status: "complete" }),
      f("session.info", { running: false }),
    );
    maybeRefresh();
    expect.push(`U:${u.content}`, `A:${reply}`);
  }
  if (dropped && !reconnected) reconnect();
  ops.push({ k: "flush" }, R0, R0, R0);
  return { name: `seed${seed} [${flags.join(",")}]`, ops, expect, async, flags };
}

describe("the chat's live frames across the session hooks", () => {
  it("hold over 1 000 generated sessions, every perturbation included", () => {
    const failures: string[] = [];
    for (let seed = 1; seed <= 1000; seed += 1) {
      const g = generate(seed, true);
      const res = replay(g.name, [U0, A0], g.ops, { async: g.async, expect: g.expect });
      const bad = [...res.anomalies];
      if (res.liveLeft) bad.push(`FIN: ${res.liveLeft} live frames left`);
      if (bad.length) failures.push(`${g.name}\n  ${bad.slice(0, 4).join("\n  ")}`);
    }
    expect(failures.slice(0, 5), `${failures.length} sessions failed`).toEqual([]);
  });
});

describe("the live buffer at a send", () => {
  const at = (second: number) => new Date((BASE + second) * 1000).toISOString();
  const frame = (type: string, payload: Record<string, unknown>, second: number) => ({
    type,
    session_id: S,
    payload,
    receivedAt: at(second),
  });
  const turn = [
    frame("message.start", {}, 1),
    frame("message.delta", { text: "Réponse." }, 2),
    frame("message.complete", { text: "Réponse.", status: "complete" }, 3),
  ];

  it("says a send fetches when frames went, not for its mark alone", () => {
    let stored: HermesSessionMessage[] = [U0, A0, U1];
    const { result } = renderHook(() => useLiveEventBuffer({ storedMessages: () => stored }));
    act(() => {
      for (const event of turn) result.current.appendLiveEvent(S, event);
    });
    // The reply is not stored yet: it stays, the send is marked, nothing went.
    let went = true;
    act(() => {
      went = result.current.dropFinishedLiveTurns(S, false, true);
    });
    expect(went).toBe(false);
    expect(result.current.liveEventsRef.current[S]?.at(-1)?.type).toBe(MARK);
    // Once stored, the next send lets it go, and says so (the app fetches).
    stored = [...stored, { id: "f", role: "assistant", content: "Réponse." }];
    act(() => {
      went = result.current.dropFinishedLiveTurns(S, false, true);
    });
    expect(went).toBe(true);
  });
});
