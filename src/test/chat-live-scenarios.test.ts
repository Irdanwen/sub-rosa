import { describe, expect, it, vi } from "vitest";
import {
  A0,
  BASE,
  call,
  f,
  type Op,
  R0,
  type Row,
  replay,
  row,
  U0,
  U1,
} from "./helpers/chat-live-replay";

vi.mock("@tauri-apps/api/event", () => ({ emit: vi.fn(), listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => undefined) }));

// The fixed cases of the independent audit of D1 (passes 1 to 4,
// `_pilot/audit-d1/essais4/zz-audit-d1-p4.test.ts`), copied as they were
// written, replayed through the session hooks (helpers/chat-live-replay.ts).
// Some store a prompt before the turn that runs it says `message.start`, an
// order Hermes 0.19 never sends without a dropped socket; they stay as written.

void BASE;
function deltas(text: string, size = 7): Op[] {
  const out: Op[] = [];
  for (let i = 0; i < text.length; i += size)
    out.push({ k: "f", type: "message.delta", payload: { text: text.slice(i, i + size) } });
  return out;
}
const RL = (label: string): Op => ({ k: "refresh", label });
const COMM = "Je vais lire le fichier note.md pour voir.";
const FINAL = "Voici le résumé : trois points clés, puis la conclusion.";
const NEXT = "Je continue avec la deuxième partie.";
const THIRD = "Troisième étape terminée, objectif atteint.";
const A1 = row("a1", "assistant", COMM, { tool_calls: [call("call_1")] });
const T1 = row("t1", "tool", "ok", { tool_call_id: "call_1" });
const FIN = row("fin", "assistant", FINAL);
const U2 = row("u2", "user", "[Objectif] Continue.");
const F2 = row("f2", "assistant", NEXT);
const U3 = row("u3", "user", "[Objectif] Continue encore.");
const F3 = row("f3", "assistant", THIRD);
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
// Un tour lancé par le gateway (boucle d'objectif) : deux message.start (site d'appel puis
// _run_prompt_submit), prompt stocké avant l'appel au modèle.
const goalTurn = (u: Row, text: string, fin: Row, refreshEach = true): Op[] => [
  { k: "store", rows: [u] },
  f("message.start"),
  f("message.start"),
  ...deltas(text).flatMap((d) => (refreshEach ? [d, R0] : [d])),
  { k: "store", rows: [fin] },
  f("message.complete", { text, status: "complete" }),
  f("session.info", { running: false }),
];
const series: Op[] = [RL("série"), R0, R0];
const EXP_T1 = [
  "U:Bonjour.",
  "A:Bonjour ! Que puis-je faire ?",
  "U:Résume la note.",
  "T:call_1:complete",
  `A:${COMM}`,
  `A:${FINAL}`,
];
const EXP_T2 = [...EXP_T1, `U:${U2.content}`, `A:${NEXT}`];
const EXP_T3 = [...EXP_T2, `U:${U3.content}`, `A:${THIRD}`];

type Sc = { name: string; history?: Row[]; ops: Op[]; async?: boolean; expect?: string[] };
const scenarios: Sc[] = [];
const P1H: Row[] = [U1];
const withRefreshes = (ops: Op[]) => ops.flatMap((op) => (op.k === "f" ? [op, R0] : [op]));
function p1ToolTurn(
  opts: {
    finalText?: string;
    storedFinal?: string | null;
    refreshEvery?: boolean;
    finalBeforeComplete?: boolean;
  } = {},
): Op[] {
  const finalText = opts.finalText ?? FINAL;
  const storedFinal = opts.storedFinal === undefined ? finalText : opts.storedFinal;
  const ops: Op[] = [
    f("message.start"),
    ...deltas(COMM),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    { k: "store", rows: [row("a1", "assistant", COMM, { tool_calls: [call("call_1")] })] },
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    { k: "store", rows: [row("t1", "tool", "ok", { tool_call_id: "call_1" })] },
    f("thinking.delta", { text: "" }),
    ...deltas(finalText),
  ];
  const store: Op[] =
    storedFinal === null ? [] : [{ k: "store", rows: [row("fin", "assistant", storedFinal)] }];
  const end: Op[] = [
    f("message.complete", { text: finalText, status: "complete" }),
    f("session.info", { running: false }),
  ];
  const seq =
    opts.finalBeforeComplete === false ? [...ops, ...end, ...store] : [...ops, ...store, ...end];
  const out = opts.refreshEvery === false ? seq : withRefreshes(seq);
  return [...out, R0, R0, R0];
}
const P1_EXP = ["U:Résume la note.", "T:call_1:complete", `A:${COMM}`, `A:${FINAL}`];

const HB: Row[] = [U0, A0];
scenarios.push({
  name: "21g-enchaine-demarre-avant-la-reconnexion",
  ops: [
    ...toolStart,
    { k: "drop" },
    ...toolDone,
    ...deltas(FINAL),
    ...t1End,
    { k: "store", rows: [U2] },
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT).slice(0, 2),
    { k: "reconnect" },
    ...deltas(NEXT)
      .slice(2)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
  ],
  expect: EXP_T2,
});
scenarios.push({
  name: "21g2-enchaine-avant-reconnexion-puis-envoi",
  ops: [
    ...toolStart,
    { k: "drop" },
    ...toolDone,
    ...deltas(FINAL),
    ...t1End,
    { k: "store", rows: [U2] },
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT).slice(0, 2),
    { k: "reconnect" },
    ...deltas(NEXT).slice(2),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
    { k: "send", text: "Merci." },
    R0,
    { k: "store", rows: [row("u4", "user", "Merci.")] },
    R0,
    f("message.start"),
    ...deltas("Avec plaisir."),
    { k: "store", rows: [row("f4", "assistant", "Avec plaisir.")] },
    f("message.complete", { text: "Avec plaisir.", status: "complete" }),
    ...series,
  ],
  expect: [...EXP_T2, "U:Merci.", "A:Avec plaisir."],
});
scenarios.push({
  name: "L1-fin-lost-juste-puis-trame-de-sous-agent-de-fond",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    { k: "reconnect" },
    { k: "settle" },
    f("subagent.start", { text: "Analyse de fond", child_session_id: "c1" }),
    R0,
    f("subagent.tool", { tool_name: "web_search", child_session_id: "c1" }),
    R0,
    f("subagent.complete", { summary: "fait", child_session_id: "c1" }),
    R0,
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "L1b-fin-lost-tour-non-regle-puis-sous-agent",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    { k: "reconnect" },
    { k: "settle" },
    f("subagent.start", { text: "Analyse de fond", child_session_id: "c1" }),
    { k: "store", rows: [FIN] },
    R0,
    f("subagent.complete", { summary: "fait", child_session_id: "c1" }),
    R0,
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "L1d-fin-lost-sous-agent-avant-la-relecture-async",
  async: true,
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    { k: "reconnect" },
    { k: "flush" },
    { k: "settle" },
    f("subagent.start", { text: "Analyse de fond", child_session_id: "c1" }),
    { k: "flush" },
    f("subagent.tool", { tool_name: "web_search", child_session_id: "c1" }),
    R0,
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "L2-trame-en-double-apres-fin-lost",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    { k: "reconnect" },
    { k: "settle" },
    ...deltas(FINAL).slice(2, 3),
    { k: "store", rows: [FIN] },
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "R6-goal-puis-boucle-copie-differente",
  history: HB,
  ops: [
    { k: "send", text: "Écris trois parties." },
    { k: "store", rows: [row("u1", "user", "Écris trois parties.")] },
    R0,
    f("message.start"),
    ...deltas(FINAL),
    { k: "store", rows: [row("fin", "assistant", FINAL.replace("trois points", "troispoints"))] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("session.info", { running: false }),
    { k: "store", rows: [U2] },
    R0,
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
  ],
});
scenarios.push({
  name: "R6c-copie-differente-chute-tour-d-objectif-pendant-la-chute",
  history: HB,
  ops: [
    { k: "send", text: "Écris trois parties." },
    { k: "store", rows: [row("u1", "user", "Écris trois parties.")] },
    R0,
    f("message.start"),
    ...deltas(FINAL),
    { k: "store", rows: [row("fin", "assistant", FINAL.replace("trois points", "troispoints"))] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("session.info", { running: false }),
    { k: "drop" },
    { k: "store", rows: [U2] },
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT).slice(0, 2),
    { k: "reconnect" },
    ...deltas(NEXT)
      .slice(2)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
  ],
  expect: [
    "U:Bonjour.",
    "A:Bonjour ! Que puis-je faire ?",
    "U:Écris trois parties.",
    "A:Voici le résumé : troispoints clés, puis la conclusion.",
    `U:${U2.content}`,
    `A:${NEXT}`,
  ],
});
scenarios.push({
  name: "R6d-goal-puis-boucle-copie-exacte",
  history: HB,
  ops: [
    { k: "send", text: "Écris trois parties." },
    { k: "store", rows: [row("u1", "user", "Écris trois parties.")] },
    R0,
    f("message.start"),
    ...deltas(FINAL),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("session.info", { running: false }),
    { k: "store", rows: [U2] },
    R0,
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
  ],
  expect: [
    "U:Bonjour.",
    "A:Bonjour ! Que puis-je faire ?",
    "U:Écris trois parties.",
    `A:${FINAL}`,
    `U:${U2.content}`,
    `A:${NEXT}`,
  ],
});
scenarios.push({
  name: "R6e-R6-puis-envoi",
  history: HB,
  ops: [
    { k: "send", text: "Écris trois parties." },
    { k: "store", rows: [row("u1", "user", "Écris trois parties.")] },
    R0,
    f("message.start"),
    ...deltas(FINAL),
    { k: "store", rows: [row("fin", "assistant", FINAL.replace("trois points", "troispoints"))] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("session.info", { running: false }),
    { k: "store", rows: [U2] },
    R0,
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
    RL("avant envoi"),
    { k: "send", text: "Merci." },
    R0,
    { k: "store", rows: [row("u4", "user", "Merci.")] },
    R0,
    f("message.start"),
    ...deltas("Avec plaisir."),
    { k: "store", rows: [row("f4", "assistant", "Avec plaisir.")] },
    f("message.complete", { text: "Avec plaisir.", status: "complete" }),
    ...series,
  ],
  expect: [
    "U:Bonjour.",
    "A:Bonjour ! Que puis-je faire ?",
    "U:Écris trois parties.",
    "A:Voici le résumé : troispoints clés, puis la conclusion.",
    `U:${U2.content}`,
    `A:${NEXT}`,
    "U:Merci.",
    "A:Avec plaisir.",
  ],
});
scenarios.push({
  name: "L7-faux-reglement-puis-chute-tour-d-objectif-pendant-la-chute",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "settle", reason: "faux" },
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    ...t1End,
    { k: "store", rows: [U2] },
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT).slice(0, 2),
    { k: "reconnect" },
    ...deltas(NEXT)
      .slice(2)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
  ],
  expect: EXP_T2,
});
scenarios.push({
  name: "L8-chute-envoi-pendant-la-chute-puis-suite-du-tour",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    { k: "send", text: "Et les chiffres ?" },
    ...deltas(FINAL).slice(3, 4),
    { k: "reconnect" },
    R0,
    ...deltas(FINAL)
      .slice(4)
      .flatMap((d) => [d, R0]),
    ...t1End,
    ...series,
  ],
});
scenarios.push({
  name: "L9-faux-reglement-puis-sous-agent-du-tour-puis-suite",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "settle", reason: "faux" },
    f("subagent.progress", { text: "étape", child_session_id: "c1" }),
    ...deltas(FINAL)
      .slice(3)
      .flatMap((d) => [d, R0]),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "L9b-sous-agent-au-milieu-du-final-sans-reglement",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    f("subagent.progress", { text: "étape", child_session_id: "c1" }),
    ...deltas(FINAL)
      .slice(3)
      .flatMap((d) => [d, R0]),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "L9c-sous-agent-au-milieu-du-commentaire",
  ops: [
    f("message.start"),
    ...deltas(COMM).slice(0, 2),
    f("subagent.progress", { text: "étape", child_session_id: "c1" }),
    ...deltas(COMM).slice(2),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    { k: "store", rows: [A1] },
    R0,
    ...toolDone,
    ...deltas(FINAL),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
scenarios.push({
  name: "L9d-sous-agent-au-milieu-du-final-puis-envoi",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    f("subagent.progress", { text: "étape", child_session_id: "c1" }),
    ...deltas(FINAL).slice(3),
    ...t1End,
    ...series,
    { k: "send", text: "Merci." },
    R0,
    { k: "store", rows: [row("u4", "user", "Merci.")] },
    R0,
    f("message.start"),
    ...deltas("Avec plaisir."),
    { k: "store", rows: [row("f4", "assistant", "Avec plaisir.")] },
    f("message.complete", { text: "Avec plaisir.", status: "complete" }),
    ...series,
  ],
  expect: [...EXP_T1, "U:Merci.", "A:Avec plaisir."],
});
scenarios.push({
  name: "L10-chute-sondage-regle-puis-tour-d-objectif-sans-debut",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    ...t1End,
    { k: "store", rows: [U2] },
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT).slice(0, 2),
    { k: "reconnect" },
    { k: "settle", reason: "sondage" },
    ...deltas(NEXT)
      .slice(2)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    ...series,
  ],
  expect: EXP_T2,
});
scenarios.push({
  name: "14-copie-reecrite-ailleurs",
  ops: [
    f("message.start"),
    ...deltas(FINAL),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    R0,
    {
      k: "replace",
      rows: [U1, row("fin", "assistant", "Résumé réécrit ailleurs, autre version.")],
    },
    R0,
    R0,
  ],
});
scenarios.push({
  name: "P1-14-session-rouverte-transcript-reecrit",
  history: P1H,
  ops: [
    ...p1ToolTurn({ storedFinal: null, refreshEvery: false }),
    { k: "replace", rows: [U1, row("x", "assistant", "Réponse réécrite ailleurs.")] },
    { k: "refresh", label: "selection-depuis-liste" },
    R0,
  ],
});
scenarios.push({
  name: "S3-envoi-apres-un-enchaine-non-relu",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL),
    ...t1End,
    R0,
    f("message.start"),
    f("message.start"),
    { k: "store", rows: [U2] },
    ...deltas(NEXT),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    { k: "send", text: "Merci." },
    ...series,
  ],
});

// L2 as written never ends its turn on Hermes' side (no terminal frame, sent
// or lost), so a resume says it still runs and the repeated delta is played
// in it. As the audit meant it, the turn ended while the socket was down: the
// resume says so, and the repeated delta, outside any turn, is ignored.
{
  const l2 = scenarios.find((sc) => sc.name.startsWith("L2-")) as Sc;
  l2.name = "L2-trame-en-double-apres-une-fin-pendant-la-chute";
  l2.ops = l2.ops.map((op) => (op.k === "reconnect" ? { ...op, resumed: { running: false } } : op));
  l2.expect = EXP_T1;
}

// 14: a reply read, then rewritten outside the app: the chat ends on the
// rewrite, what was read goes at the fetch that brings it (as on the base).
// P1-14: the reply was never stored, and the transcript is rewritten with
// another one: D1's rule keeps the reply the person read (a stored reply
// replaces the live one only when it holds or extends it), where the base
// showed the rewrite.
const REWRITTEN = new Set([
  "14-copie-reecrite-ailleurs",
  "P1-14-session-rouverte-transcript-reecrit",
]);

describe("the audit's fixed cases", () => {
  it("14-copie-reecrite-ailleurs", async () => {
    const sc = scenarios.find((each) => each.name === "14-copie-reecrite-ailleurs") as Sc;
    const res = await replay(sc.name, sc.history ?? H, sc.ops, { async: sc.async });
    const rewriteAt = sc.ops.findIndex((op) => op.k === "replace");
    const steps = res.anomalies.map((anomaly) => Number(anomaly.split(":")[0]));
    expect(steps.every((step) => step === rewriteAt + 1)).toBe(true);
    expect(res.final.at(-1)).toBe("A:Résumé réécrit ailleurs, autre version.");
    expect(res.liveLeft).toBe(0);
  });
  it("P1-14-session-rouverte-transcript-reecrit", async () => {
    const sc = scenarios.find((each) => each.name.startsWith("P1-14")) as Sc;
    const res = await replay(sc.name, sc.history ?? H, sc.ops, { async: sc.async });
    expect(res.anomalies).toEqual([]);
    // The turn as it streamed (its `tool.generating` row included).
    expect(res.final).toEqual([
      "U:Résume la note.",
      `A:${COMM}`,
      "T:read_file:complete",
      "T:call_1:complete",
      `A:${FINAL}`,
    ]);
  });
  for (const sc of scenarios.filter((sc) => !REWRITTEN.has(sc.name))) {
    it(sc.name, async () => {
      const res = await replay(sc.name, sc.history ?? H, sc.ops, {
        async: sc.async,
        expect: sc.expect,
      });
      expect(res.anomalies).toEqual([]);
      expect(res.liveLeft).toBe(0);
    });
  }
});
