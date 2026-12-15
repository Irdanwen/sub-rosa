// The plan Code audit of pass 5 (`_pilot/audit-d1/rapport-pass5.md`, its harness
// `essais5/zz-audit-d1-p5.test.ts`): its generator and its A5 cases, copied as
// written, in the ops of helpers/chat-live-replay.ts (a resume the case forces
// is `answer`, laid over Hermes' own). Its recording of the release runtime is
// the fixture `hermes-v0.19-early-frame.frames.json`.
import type { Op, Row } from "./chat-live-replay";

const BASE = 1_790_000_000;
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
function deltas(text: string, size = 7): Op[] {
  const out: Op[] = [];
  for (let i = 0; i < text.length; i += size)
    out.push({ k: "f", type: "message.delta", payload: { text: text.slice(i, i + size) } });
  return out;
}
const f = (type: string, payload: Record<string, unknown> = {}): Op => ({ k: "f", type, payload });
const R0: Op = { k: "refresh" };
const COMM = "Je vais lire le fichier note.md pour voir.";
const FINAL = "Voici le résumé : trois points clés, puis la conclusion.";
const U0 = row("u0", "user", "Bonjour.", { timestamp: BASE - 60 });
const A0 = row("a0", "assistant", "Bonjour ! Que puis-je faire ?", { timestamp: BASE - 59 });
const U1 = row("u1", "user", "Résume la note.", { timestamp: BASE });
const A1 = row("a1", "assistant", COMM, { tool_calls: [call("call_1")] });
const T1 = row("t1", "tool", "ok", { tool_call_id: "call_1" });
const FIN = row("fin", "assistant", FINAL);
const H: Row[] = [U0, A0, U1];
const toolStart: Op[] = [
  f("message.start"),
  ...deltas(COMM),
  f("message.interim", { text: COMM, already_streamed: true }),
  f("tool.generating", { name: "read_file" }),
  f("tool.start", { tool_id: "call_1", name: "read_file" }),
  { k: "store", rows: [A1] },
  R0,
];
const toolDone: Op[] = [
  f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
  { k: "store", rows: [T1] },
  R0,
];
const t1End: Op[] = [
  { k: "store", rows: [FIN] },
  f("message.complete", { text: FINAL, status: "complete" }),
  f("session.info", { running: false }),
];
const series: Op[] = [{ k: "refresh", label: "série" }, R0, R0];
const EXP_T1 = [
  "U:Bonjour.",
  "A:Bonjour ! Que puis-je faire ?",
  "U:Résume la note.",
  "T:call_1:complete",
  `A:${COMM}`,
  `A:${FINAL}`,
];

export type Case = { name: string; history: Row[]; ops: Op[]; async?: boolean; expect: string[] };
export const cases: Case[] = [];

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
/** `socket`: the socket comes back before the resume answers, with the
 * frames that follow the reconnection delivered in between (the audit of
 * pass 6, AUDIT_SOCKET), up to `socketMax` of them (AUDIT_SOCKET_MAX, audit
 * of pass 7); `tail`: the fetches the app starts after the resume come back
 * before the scenario ends (AUDIT_TAIL). */
export function generate(
  seed: number,
  allowStartLost: boolean,
  sameGoal: boolean,
  socket = false,
  socketMax = 4,
  tail = false,
  attack = false,
): Gen {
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
    const u = row(
      `u${c + 2}`,
      "user",
      sameGoal ? "[Objectif] Continue." : `[Objectif] Continue ${c + 2}.`,
    );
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
  if (socket) {
    const r2 = rng(seed * 7919 + 13);
    const at = ops.findIndex((op) => op.k === "reconnect");
    if (at >= 0) {
      const want = 1 + Math.floor(r2() * socketMax);
      let moved = 0;
      let to = at + 1;
      while (to < ops.length && moved < want) {
        const k = ops[to]?.k;
        if (k === "send" || k === "stop" || k === "settle" || k === "drop" || k === "reconnect")
          break;
        if (k === "f") moved += 1;
        to += 1;
      }
      if (moved) {
        const [rc] = ops.splice(at, 1, { k: "socket" });
        ops.splice(to, 0, rc as Op);
        flags.push(`socket+${moved}`);
      }
    }
  }
  // `attack` (AUDIT_ATTACK, audit of pass 8): 1 to 3 fetches answer in the
  // resume's window (or just after the release), issued while it waited or,
  // one time in four, while the socket was down.
  if (attack) {
    const r3 = rng(seed * 104729 + 7);
    const n = 1 + Math.floor(r3() * 3);
    let added = 0;
    for (let k = 0; k < n; k += 1) {
      const si = ops.findIndex((o) => o.k === "socket");
      const ri = ops.findIndex((o) => o.k === "reconnect");
      const di = ops.findIndex((o) => o.k === "drop");
      if (si < 0 || ri < si) break;
      const pos = Math.min(ops.length, si + 1 + Math.floor(r3() * (ri - si + 2)));
      const fromOutage = di >= 0 && r3() < 0.25;
      const lo = fromOutage ? di + 1 : si + 1;
      const hi = fromOutage ? si : pos;
      const issue = lo + Math.floor(r3() * Math.max(1, hi - lo + 1));
      ops.splice(pos, 0, {
        k: "refresh",
        stale: Math.max(0, pos - Math.min(issue, pos)),
        label: "attaque",
      } as Op);
      added += 1;
    }
    if (added) flags.push(`attaque×${added}`);
  }
  if (tail) ops.push({ k: "flush" }, R0, { k: "flush" }, R0);
  return { name: `seed${seed} [${flags.join(",")}]`, ops, expect, async, flags };
}

// ===================== Audit 5 : cas tirés des graines et attaques de l'identité =====================
for (const seed of [3062, 4961, 9115]) {
  const g = generate(seed, true, true);
  cases.push({
    name: `A5-graine${seed}-objectif-identique`,
    history: [U0, A0],
    ops: g.ops,
    async: g.async,
    expect: g.expect,
  });
  cases.push({
    name: `A5-graine${seed}-objectif-numerote`,
    history: [U0, A0],
    ops: generate(seed, true, false).ops,
    async: g.async,
    expect: generate(seed, true, false).expect,
  });
}
{
  // A5 : la graine 3062 (objectif identique), puis un troisième tour d'objectif, puis un envoi : combien de temps
  // l'écran reste-t-il faux ?
  const g = generate(3062, true, true);
  const MU = "Mu troisième tour.";
  const third: Op[] = [
    f("message.start"),
    f("message.start"),
    { k: "store", rows: [row("u4", "user", "[Objectif] Continue.")] },
    ...deltas(MU),
    { k: "store", rows: [row("f4", "assistant", MU)] },
    f("message.complete", { text: MU, status: "complete" }),
    f("session.info", { running: false }),
    { k: "flush" },
    R0,
    R0,
  ];
  const send: Op[] = [
    { k: "send", text: "Merci." },
    R0,
    { k: "store", rows: [row("u5", "user", "Merci.")] },
    f("message.start"),
    ...deltas("De rien."),
    { k: "store", rows: [row("f5", "assistant", "De rien.")] },
    f("message.complete", { text: "De rien.", status: "complete" }),
    { k: "flush" },
    R0,
    R0,
  ];
  cases.push({
    name: "A5-graine3062-puis-envoi",
    history: [U0, A0],
    ops: [...g.ops, ...send],
    async: true,
    expect: [...g.expect, "U:Merci.", "A:De rien."],
  });
  cases.push({
    name: "A5-graine3062-puis-3e-objectif",
    history: [U0, A0],
    ops: [...g.ops, ...third],
    async: true,
    expect: [...g.expect, "U:[Objectif] Continue.", `A:${MU}`],
  });
  cases.push({
    name: "A5-graine3062-puis-3e-objectif-puis-envoi",
    history: [U0, A0],
    ops: [...g.ops, ...third, ...send],
    async: true,
    expect: [...g.expect, "U:[Objectif] Continue.", `A:${MU}`, "U:Merci.", "A:De rien."],
  });
}
{
  // ===== Audit 5, section 4 : attaques de l'identité (réponses de session.resume imposées) =====
  const G = "[Objectif] Continue.";
  const KAPPA = "Kappa, la suite du travail.";
  const LAMBDA = "Lambda, encore une étape.";
  const H1: Row[] = [U0, A0, U1];
  const EXP1 = ["U:Bonjour.", "A:Bonjour ! Que puis-je faire ?", "U:Résume la note.", `A:${FINAL}`];
  const T1: Op[] = [
    f("message.start"),
    ...deltas(FINAL),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("session.info", { running: false }),
  ];
  const goal = (id: string, text: string, starts = 2): Op[] => [
    ...Array.from({ length: starts }, () => f("message.start")),
    { k: "store", rows: [row(`g${id}`, "user", G)] },
    ...deltas(text).flatMap((d) => [d, R0]),
    { k: "store", rows: [row(`r${id}`, "assistant", text)] },
    f("message.complete", { text, status: "complete" }),
    f("session.info", { running: false }),
  ];
  const tail: Op[] = [{ k: "flush" }, R0, R0];
  const add = (name: string, ops: Op[], expect: string[], history: Row[] = H1, async = false) =>
    cases.push({ name: `A5-${name}`, history, ops: [...ops, ...tail], expect, async });
  const EXPG = [...EXP1, `U:${G}`, `A:${KAPPA}`];
  // 1. Reconnexion entre les deux message.start d'un tour d'objectif.
  add(
    "1a-entre-deux-starts-running-sans-inflight",
    [
      ...T1,
      { k: "drop" },
      f("message.start"),
      { k: "reconnect", answer: { running: true, inflight: null } },
      ...goal("1", KAPPA, 1),
    ],
    EXPG,
  );
  add(
    "1b-entre-deux-starts-inflight-vide",
    [
      ...T1,
      { k: "drop" },
      f("message.start"),
      {
        k: "reconnect",
        answer: { running: true, inflight: { user: G, assistant: "", streaming: true } },
      },
      ...goal("1", KAPPA, 1),
    ],
    EXPG,
  );
  add(
    "1c-deux-starts-perdus-inflight-vide",
    [
      ...T1,
      { k: "drop" },
      f("message.start"),
      f("message.start"),
      {
        k: "reconnect",
        answer: { running: true, inflight: { user: G, assistant: "", streaming: true } },
      },
      ...goal("1", KAPPA, 0),
    ],
    EXPG,
  );
  add(
    "1d-deux-starts-et-debut-perdus",
    [
      ...T1,
      { k: "drop" },
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g1", "user", G)] },
      ...deltas(KAPPA).slice(0, 2),
      {
        k: "reconnect",
        answer: {
          running: true,
          inflight: { user: G, assistant: KAPPA.slice(0, 14), streaming: true },
        },
      },
      ...deltas(KAPPA)
        .slice(2)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [row("r1", "assistant", KAPPA)] },
      f("message.complete", { text: KAPPA, status: "complete" }),
    ],
    EXPG,
  );
  // 1e (ordre impossible en 0.19 : les deux starts avant la reprise donnent un inflight) : la reprise dit « au repos ».
  add(
    "1e-impossible-starts-perdus-reprise-au-repos",
    [
      ...T1,
      { k: "drop" },
      f("message.start"),
      f("message.start"),
      { k: "reconnect", answer: { running: true, inflight: null } },
      ...goal("1", KAPPA, 0),
    ],
    EXPG,
  );
  // 1f : deux tours d'objectif aux prompts identiques, reconnexion au milieu du premier, sans relecture entre la fin
  // du premier et le premier texte du second (la graine 3062 réduite).
  add(
    "1f-objectifs-identiques-reprise-dans-le-1er",
    [
      ...T1,
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g1", "user", G)] },
      ...deltas(KAPPA).slice(0, 2),
      { k: "drop" },
      ...deltas(KAPPA).slice(2, 3),
      { k: "reconnect" },
      ...deltas(KAPPA).slice(3),
      { k: "store", rows: [row("r1", "assistant", KAPPA)] },
      f("message.complete", { text: KAPPA, status: "complete" }),
      f("session.info", { running: false }),
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g2", "user", G)] },
      ...deltas(LAMBDA).slice(0, 1),
      R0,
      ...deltas(LAMBDA).slice(1),
      { k: "store", rows: [row("r2", "assistant", LAMBDA)] },
      f("message.complete", { text: LAMBDA, status: "complete" }),
    ],
    [...EXPG, `U:${G}`, `A:${LAMBDA}`],
  );
  // 1g : le même, avec une relecture juste après la fin du premier (la relecture d'après tour de l'app).
  add(
    "1g-objectifs-identiques-relecture-apres-le-1er",
    [
      ...T1,
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g1", "user", G)] },
      ...deltas(KAPPA).slice(0, 2),
      { k: "drop" },
      ...deltas(KAPPA).slice(2, 3),
      { k: "reconnect" },
      ...deltas(KAPPA).slice(3),
      { k: "store", rows: [row("r1", "assistant", KAPPA)] },
      f("message.complete", { text: KAPPA, status: "complete" }),
      R0,
      f("session.info", { running: false }),
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g2", "user", G)] },
      ...deltas(LAMBDA).slice(0, 1),
      R0,
      ...deltas(LAMBDA).slice(1),
      { k: "store", rows: [row("r2", "assistant", LAMBDA)] },
      f("message.complete", { text: LAMBDA, status: "complete" }),
    ],
    [...EXPG, `U:${G}`, `A:${LAMBDA}`],
  );
  // 2. message_count qui saute ou recule entre deux reprises du MÊME tour.
  const twoDrops = (second: Record<string, unknown>): Op[] => [
    f("message.start"),
    ...deltas(FINAL).slice(0, 2),
    { k: "drop" },
    ...deltas(FINAL).slice(2, 3),
    { k: "reconnect" },
    R0,
    ...deltas(FINAL).slice(3, 4),
    { k: "drop" },
    ...deltas(FINAL).slice(4, 5),
    {
      k: "reconnect",
      answer: {
        running: true,
        inflight: { user: "Résume la note.", assistant: FINAL.slice(0, 35), streaming: true },
        ...second,
      },
    },
    R0,
    ...deltas(FINAL)
      .slice(5)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
  ];
  add("2a-message-count-saute", twoDrops({ message_count: 7 }), EXP1);
  add("2b-message-count-recule", twoDrops({ message_count: 1 }), EXP1);
  add("2c-message-count-inchange", twoDrops({ message_count: 3 }), EXP1);
  // 3. inflight sans running (un delta tardif recrée inflight après la fin).
  add(
    "3a-inflight-sans-running-tour-fini-pendant-la-chute",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 3),
      { k: "drop" },
      ...deltas(FINAL).slice(3),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
      {
        k: "reconnect",
        answer: {
          running: false,
          inflight: { user: "", assistant: "conclusion.", streaming: true },
        },
      },
      R0,
    ],
    EXP1,
  );
  add(
    "3b-inflight-sans-running-puis-le-tour-continue",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 3),
      { k: "drop" },
      ...deltas(FINAL).slice(3, 4),
      {
        k: "reconnect",
        answer: {
          running: false,
          inflight: { user: "Résume la note.", assistant: FINAL.slice(0, 28), streaming: true },
        },
      },
      R0,
      ...deltas(FINAL)
        .slice(4)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXP1,
  );
  // 4. Deux reconnexions rapides (deux époques sans trame entre elles).
  add(
    "4a-deux-reprises-rapides-meme-tour",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 2),
      { k: "drop" },
      ...deltas(FINAL).slice(2, 3),
      { k: "reconnect" },
      { k: "drop" },
      ...deltas(FINAL).slice(3, 4),
      { k: "reconnect" },
      R0,
      ...deltas(FINAL)
        .slice(4)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXP1,
  );
  add(
    "4b-deux-reprises-rapides-le-tour-finit-entre",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 2),
      { k: "drop" },
      ...deltas(FINAL).slice(2, 3),
      { k: "reconnect" },
      { k: "drop" },
      ...deltas(FINAL).slice(3),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
      f("session.info", { running: false }),
      { k: "reconnect" },
      R0,
    ],
    EXP1,
  );
  add(
    "4c-deux-reprises-rapides-objectif-identique-entre",
    [
      ...T1,
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g1", "user", G)] },
      ...deltas(KAPPA).slice(0, 2),
      { k: "drop" },
      { k: "reconnect" },
      { k: "drop" },
      ...deltas(KAPPA).slice(2),
      { k: "store", rows: [row("r1", "assistant", KAPPA)] },
      f("message.complete", { text: KAPPA, status: "complete" }),
      f("session.info", { running: false }),
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [row("g2", "user", G)] },
      ...deltas(LAMBDA).slice(0, 2),
      { k: "reconnect" },
      ...deltas(LAMBDA).slice(2),
      { k: "store", rows: [row("r2", "assistant", LAMBDA)] },
      f("message.complete", { text: LAMBDA, status: "complete" }),
    ],
    [...EXPG, `U:${G}`, `A:${LAMBDA}`],
  );
  // 5. Trame de sous-agent : entre les deux message.start, et seule après une reprise au repos.
  add(
    "5a-sous-agent-entre-deux-starts",
    [
      ...T1,
      f("message.start"),
      f("subagent.progress", { text: "étape", child_session_id: "c1" }),
      ...goal("1", KAPPA, 1),
    ],
    EXPG,
  );
  add(
    "5b-sous-agent-apres-reprise-au-repos",
    [
      ...T1,
      { k: "drop" },
      { k: "reconnect" },
      f("subagent.complete", { text: "fini", child_session_id: "c1" }),
      ...goal("1", KAPPA),
    ],
    EXPG,
  );
  add(
    "5c-sous-agent-au-milieu-du-texte-pendant-la-chute",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 3),
      { k: "drop" },
      f("subagent.progress", { text: "étape", child_session_id: "c1" }),
      ...deltas(FINAL).slice(3, 5),
      { k: "reconnect" },
      f("subagent.progress", { text: "étape 2", child_session_id: "c1" }),
      ...deltas(FINAL)
        .slice(5)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXP1,
  );
  // 6. message.start perdu : envoi, chute avant le start (construction de l'agent), reprise.
  const EXPS = ["U:Bonjour.", "A:Bonjour ! Que puis-je faire ?", "U:Résume la note.", `A:${FINAL}`];
  add(
    "6a-envoi-chute-avant-start-reprise-inflight-vide",
    [
      { k: "send", text: "Résume la note." },
      { k: "drop" },
      {
        k: "reconnect",
        answer: {
          running: true,
          inflight: { user: "Résume la note.", assistant: "", streaming: true },
        },
      },
      { k: "store", rows: [U1] },
      ...T1,
    ],
    EXPS,
    [U0, A0],
  );
  add(
    "6b-envoi-start-perdu-texte-recu",
    [
      { k: "send", text: "Résume la note." },
      { k: "drop" },
      f("message.start"),
      { k: "store", rows: [U1] },
      {
        k: "reconnect",
        answer: {
          running: true,
          inflight: { user: "Résume la note.", assistant: "", streaming: true },
        },
      },
      ...deltas(FINAL).flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXPS,
    [U0, A0],
  );
  add(
    "6c-envoi-start-et-debut-perdus",
    [
      { k: "send", text: "Résume la note." },
      { k: "drop" },
      f("message.start"),
      { k: "store", rows: [U1] },
      ...deltas(FINAL).slice(0, 2),
      { k: "reconnect" },
      ...deltas(FINAL)
        .slice(2)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXPS,
    [U0, A0],
  );
  // 7. Chute et reprise au milieu du texte, SANS trame perdue (coupure brève du réseau).
  add(
    "7a-chute-sans-perte-au-milieu-du-final",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 3),
      { k: "drop" },
      { k: "reconnect" },
      R0,
      ...deltas(FINAL)
        .slice(3)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXP1,
  );
  add(
    "7b-chute-sans-perte-espace-en-fin",
    [
      f("message.start"),
      f("message.delta", { text: "Voici le résumé " }),
      { k: "drop" },
      { k: "reconnect" },
      R0,
      f("message.delta", { text: ": trois points clés, puis la conclusion." }),
      R0,
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXP1,
  );
  add(
    "7c-chute-sans-perte-au-milieu-du-commentaire",
    [
      ...toolStart.slice(0, 3),
      { k: "drop" },
      { k: "reconnect" },
      R0,
      ...toolStart.slice(3),
      ...toolDone,
      ...deltas(FINAL),
      ...t1End,
    ],
    EXP_T1,
  );
  // L2 réalistes : après la fin « idle », (r1) la VRAIE suite puis la fin ; (r2) le delta rejoué puis la fin.
  add(
    "L2r1-fin-idle-puis-vraie-suite-et-fin",
    [
      ...toolStart,
      ...toolDone,
      ...deltas(FINAL).slice(0, 3),
      R0,
      { k: "drop" },
      ...deltas(FINAL).slice(3, 5),
      { k: "reconnect" },
      { k: "settle" },
      ...deltas(FINAL).slice(5),
      ...t1End,
      ...series,
    ],
    EXP_T1,
    H,
  );
  add(
    "L2r2-fin-idle-delta-rejoue-puis-fin",
    [
      ...toolStart,
      ...toolDone,
      ...deltas(FINAL).slice(0, 3),
      R0,
      { k: "drop" },
      ...deltas(FINAL).slice(3),
      { k: "reconnect" },
      { k: "settle" },
      ...deltas(FINAL).slice(2, 3),
      ...t1End,
      ...series,
    ],
    EXP_T1,
    H,
  );
  // 8. Une trame reçue sur la nouvelle socket AVANT la réponse de session.resume (enregistré sur le runtime de la
  // release, essais5/runtime/proof.json, connexion 3). L'instantané inflight ne la contient pas.
  const JC = "Je continue avec la deuxième partie, puis je termine la troisième.";
  const P8 = (lost: boolean): Op[] => [
    ...T1,
    f("message.start"),
    f("message.start"),
    { k: "store", rows: [row("g1", "user", G)] },
    f("message.delta", { text: "Je conti" }),
    f("message.delta", { text: "nue avec" }),
    f("message.delta", { text: " la deux" }),
    { k: "drop" },
    ...(lost
      ? [f("message.delta", { text: "ième par" }), f("message.delta", { text: "tie, pui" })]
      : []),
    { k: "socket" },
    f("message.delta", { text: lost ? "s je ter" : "ième par" }),
    {
      k: "reconnect",
      answer: {
        running: true,
        inflight: {
          user: G,
          assistant: lost ? "Je continue avec la deuxième partie, pui" : "Je continue avec la deux",
          streaming: true,
        },
      },
    },
    ...(lost
      ? []
      : [f("message.delta", { text: "tie, pui" }), f("message.delta", { text: "s je ter" })]),
    f("message.delta", { text: "mine la " }),
    R0,
    f("message.delta", { text: "troisièm" }),
    f("message.delta", { text: "e." }),
    { k: "store", rows: [row("r1", "assistant", JC)] },
    f("message.complete", { text: JC, status: "complete" }),
    R0,
    f("session.info", { running: false }),
  ];
  add("8a-trame-avant-la-reponse-de-reprise-avec-perte", P8(true), [...EXP1, `U:${G}`, `A:${JC}`]);
  add("8b-trame-avant-la-reponse-de-reprise-sans-perte", P8(false), [...EXP1, `U:${G}`, `A:${JC}`]);
  // 8c : la même course pendant la réponse finale d'un tour envoyé (premier tour, base absente).
  add(
    "8c-trame-avant-reprise-tour-envoye",
    [
      f("message.start"),
      ...deltas(FINAL).slice(0, 3),
      { k: "drop" },
      { k: "socket" },
      ...deltas(FINAL).slice(3, 4),
      {
        k: "reconnect",
        answer: {
          running: true,
          message_count: 0,
          inflight: { user: "Résume la note.", assistant: FINAL.slice(0, 21), streaming: true },
        },
      },
      ...deltas(FINAL)
        .slice(4)
        .flatMap((d) => [d, R0]),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
    ],
    EXP1,
  );
  // D1 bas (cas de l'auteur, chat-live-audit-p5b-cases.ts), porté tel quel.
  add(
    "D1-bas-deux-chutes-tour-en-echec-prompt-en-file",
    [
      { k: "send", text: "Résume la note." },
      { k: "store", rows: [U1] },
      f("message.start"),
      f("message.delta", { text: "Je vais " }),
      { k: "drop" },
      {
        k: "reconnect",
        answer: {
          running: true,
          message_count: 2,
          inflight: { user: "Résume la note.", assistant: "Je vais ", streaming: true },
        },
      },
      R0,
      f("message.delta", { text: "lire." }),
      { k: "send", text: "Et ensuite ?" },
      { k: "drop" },
      f("error", { message: "provider failed" }),
      f("message.start"),
      { k: "store", rows: [row("u2", "user", "Et ensuite ?")] },
      f("message.delta", { text: "Voici la suite" }),
      {
        k: "reconnect",
        answer: {
          running: true,
          message_count: 2,
          inflight: { user: "Et ensuite ?", assistant: "Voici la suite", streaming: true },
        },
      },
      R0,
      f("message.delta", { text: " complète." }),
      { k: "store", rows: [row("b2", "assistant", "Voici la suite complète.")] },
      f("message.complete", { text: "Voici la suite complète.", status: "complete" }),
      R0,
      f("session.info", { running: false }),
      R0,
    ],
    [
      "U:Bonjour.",
      "A:Bonjour ! Que puis-je faire ?",
      "U:Résume la note.",
      "U:Et ensuite ?",
      "A:Voici la suite complète.",
    ],
    [U0, A0],
  );
}
