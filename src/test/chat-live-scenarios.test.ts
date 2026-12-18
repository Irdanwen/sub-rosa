import { describe, expect, it, vi } from "vitest";
import { visiblePromptText } from "../lib/agent-chat-runtime";
import { cases as audit5bCases } from "./helpers/chat-live-audit-p5b-cases";
import { cases as auditP5Cases } from "./helpers/chat-live-audit-p6-cases";
import attacksP8 from "./fixtures/chat-live-audit-p8-attacks.json";
import commandsP12 from "./fixtures/chat-live-audit-p12-commands.json";
import { cases as auditP9Cases } from "./helpers/chat-live-audit-p9-cases";
import {
  cases as auditP10Cases,
  fallbackCases,
  sendCases,
} from "./helpers/chat-live-audit-p10-cases";
import { cases as auditP11Cases } from "./helpers/chat-live-audit-p11-cases";
import { none, sendAndStore, sendPaths } from "./helpers/send-paths";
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
const A1 = row("a1", "assistant", COMM, { tool_calls: [call("call_1")] });
const T1 = row("t1", "tool", "ok", { tool_call_id: "call_1" });
const FIN = row("fin", "assistant", FINAL);
const U2 = row("u2", "user", "[Objectif] Continue.");
const F2 = row("f2", "assistant", NEXT);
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

// The independent audit of pass 5 (`_pilot/fin/d1/audit-p5/harnais/zz-audit-p5.test.ts`):
// its attacks on the turn ledger, copied as written.
// ===================== Audit P5 : attaques du registre de tours =====================
const PARA =
  "Premier paragraphe du résumé, assez long.\n\nDeuxième paragraphe, avec la suite.\n\nTroisième paragraphe pour conclure.";
const FINP = row("finp", "assistant", PARA);
const EXP_P = [
  "U:Bonjour.",
  "A:Bonjour ! Que puis-je faire ?",
  "U:Résume la note.",
  "T:call_1:complete",
  `A:${COMM}`,
  `A:${PARA}`,
];
const GOAL =
  "[Continuing toward your standing goal]\nGoal: tout résumer.\n\nContinue working toward this goal.";
const G1 = row("g1", "user", GOAL);
const G2 = row("g2", "user", GOAL);
const GA1 = row("ga1", "assistant", "", { tool_calls: [call("call_g1")] });
const GT1 = row("gt1", "tool", "ok", { tool_call_id: "call_g1" });
const GF1 = row("gf1", "assistant", "Étape un faite.");
const GF2 = row("gf2", "assistant", "Étape deux faite, objectif atteint.");
// X5-1 : chute pendant le final, reprise « même tour » (rien ne s'est fini), faux règlement, puis la suite.
scenarios.push({
  name: "X5-1-reprise-meme-tour-puis-faux-reglement",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3, 5),
    { k: "reconnect" },
    R0,
    { k: "settle", reason: "faux" },
    ...deltas(FINAL).slice(5),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
// X5-1b : idem, la suite n'est que la trame terminale (fin non streamée après le règlement).
scenarios.push({
  name: "X5-1b-reprise-meme-tour-faux-reglement-puis-fin",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    { k: "reconnect" },
    R0,
    { k: "settle", reason: "faux" },
    f("tool.progress", { tool_id: "call_1", text: "…" }),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
// X5-2 : Stop, l'interruption met du temps (outil), la socket tombe et revient avant la fin du tour.
scenarios.push({
  name: "X5-2-stop-puis-chute-avant-la-fin-interrompue",
  ops: [
    { k: "send", text: "Résume la note." },
    { k: "store", rows: [U1] },
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 4),
    R0,
    { k: "stop" },
    R0,
    { k: "drop" },
    { k: "reconnect" },
    R0,
    { k: "store", rows: [row("finx", "assistant", FINAL.slice(0, 28))] },
    f("message.complete", { text: FINAL.slice(0, 28), status: "interrupted" }),
    f("session.info", { running: false }),
    ...series,
  ],
  history: [U0, A0],
});
// X5-3 : la fin du tour part avec la chute ; la reprise tombe pendant l'après-tour (running, pas d'inflight).
scenarios.push({
  name: "X5-3-reprise-pendant-l-apres-tour",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 4),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(4),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    { k: "reconnect" },
    R0,
    f("session.info", { running: false }),
    R0,
    { k: "settle" },
    ...series,
  ],
  expect: EXP_T1,
});
// X5-3b : même chose, la boucle d'objectif enchaîne ensuite.
scenarios.push({
  name: "X5-3b-reprise-apres-tour-puis-objectif",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 4),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(4),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("status.update", { kind: "goal", text: "continue" }),
    { k: "reconnect" },
    R0,
    f("session.info", { running: false }),
    f("message.start"),
    f("message.start"),
    { k: "store", rows: [U2] },
    ...deltas(NEXT).flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    f("session.info", { running: false }),
    ...series,
  ],
  expect: EXP_T2,
});
// X5-4 : envoi pendant un tour (prompt mis en file), chute, le tour finit, le prompt en file démarre.
scenarios.push({
  name: "X5-4-prompt-en-file-chute-puis-son-tour",
  history: [U0, A0],
  ops: [
    { k: "send", text: "Résume la note." },
    { k: "store", rows: [U1] },
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "send", text: "Et ensuite ?" },
    { k: "drop" },
    ...deltas(FINAL).slice(3),
    { k: "store", rows: [FIN] },
    f("message.complete", { text: FINAL, status: "complete" }),
    f("session.info", { running: false }),
    f("message.start"),
    { k: "store", rows: [row("u9", "user", "Et ensuite ?")] },
    ...deltas(NEXT).slice(0, 2),
    { k: "reconnect" },
    R0,
    ...deltas(NEXT)
      .slice(2)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    f("session.info", { running: false }),
    ...series,
  ],
  expect: [...EXP_T1, "U:Et ensuite ?", `A:${NEXT}`],
});
// X5-5 : réponse en plusieurs paragraphes (sauts de paragraphe écrits par le modèle, pas par un outil).
scenarios.push({
  name: "X5-5-final-en-paragraphes-chute-au-milieu",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(PARA).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(PARA).slice(3, 15),
    { k: "reconnect" },
    R0,
    ...deltas(PARA)
      .slice(15)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [FINP] },
    f("message.complete", { text: PARA, status: "complete" }),
    f("session.info", { running: false }),
    ...series,
  ],
  expect: EXP_P,
});
// X5-5b : deux chutes dans le même final en paragraphes.
scenarios.push({
  name: "X5-5b-final-en-paragraphes-deux-chutes",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(PARA).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(PARA).slice(3, 9),
    { k: "reconnect" },
    R0,
    ...deltas(PARA).slice(9, 11),
    { k: "drop" },
    ...deltas(PARA).slice(11, 16),
    { k: "reconnect" },
    R0,
    ...deltas(PARA)
      .slice(16)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [FINP] },
    f("message.complete", { text: PARA, status: "complete" }),
    f("session.info", { running: false }),
    ...series,
  ],
  expect: EXP_P,
});
// X5-6 : boucle d'objectif ; le tour G1 n'a montré que des outils, chute, G1 finit, G2 démarre (même prompt).
scenarios.push({
  name: "X5-6-objectif-g1-sans-texte-chute-g2",
  history: [U0, A0, U1, FIN],
  ops: [
    f("message.start"),
    f("message.start"),
    { k: "store", rows: [G1] },
    R0,
    f("tool.generating", { name: "read_file" }),
    f("tool.start", { tool_id: "call_g1", name: "read_file" }),
    { k: "store", rows: [GA1] },
    R0,
    { k: "drop" },
    f("tool.complete", { tool_id: "call_g1", name: "read_file", result: "ok" }),
    { k: "store", rows: [GT1] },
    ...deltas(GF1.content as string),
    { k: "store", rows: [GF1] },
    f("message.complete", { text: GF1.content, status: "complete" }),
    f("session.info", { running: false }),
    f("message.start"),
    f("message.start"),
    { k: "store", rows: [G2] },
    ...deltas(GF2.content as string).slice(0, 2),
    { k: "reconnect" },
    R0,
    ...deltas(GF2.content as string)
      .slice(2)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [GF2] },
    f("message.complete", { text: GF2.content, status: "complete" }),
    f("session.info", { running: false }),
    ...series,
  ],
  expect: [
    "U:Bonjour.",
    "A:Bonjour ! Que puis-je faire ?",
    "U:Résume la note.",
    `A:${FINAL}`,
    `U:${GOAL}`,
    "T:call_g1:complete",
    `A:${GF1.content}`,
    `U:${GOAL}`,
    `A:${GF2.content}`,
  ],
});
// X5-7 : reprise qui ne dit rien (resume sans running), le tour continue.
scenarios.push({
  name: "X5-7-reprise-sans-reponse-le-tour-continue",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3, 5),
    { k: "reconnect-noresume" },
    R0,
    ...deltas(FINAL).slice(5),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
// X5-8 : la reprise échoue (pas de resync), le sondage règle, le tour continue sur la nouvelle socket.
scenarios.push({
  name: "X5-8-reprise-en-echec-reglement-puis-suite",
  ops: [
    ...toolStart,
    ...toolDone,
    ...deltas(FINAL).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3, 5),
    { k: "reconnect-fail" },
    R0,
    { k: "settle", reason: "faux" },
    ...deltas(FINAL).slice(5),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
// X5-9 : deux chutes dans le même tour, la seconde après la fin d'un premier tour vu (base non nulle).
scenarios.push({
  name: "X5-9-chute-dans-le-tour-puis-chute-dans-le-suivant",
  ops: [
    ...toolStart,
    { k: "drop" },
    { k: "reconnect" },
    R0,
    ...toolDone,
    ...deltas(FINAL),
    ...t1End,
    ...series,
    { k: "store", rows: [U2] },
    f("message.start"),
    f("message.start"),
    ...deltas(NEXT).slice(0, 2),
    { k: "drop" },
    ...deltas(NEXT).slice(2, 4),
    { k: "reconnect" },
    R0,
    ...deltas(NEXT)
      .slice(4)
      .flatMap((d) => [d, R0]),
    { k: "store", rows: [F2] },
    f("message.complete", { text: NEXT, status: "complete" }),
    f("session.info", { running: false }),
    ...series,
  ],
  expect: EXP_T2,
});

// Ordre réel de Hermes : le premier texte après un outil commence par « \n\n » (_stream_needs_break).
const nn = (ops: Op[]): Op[] =>
  ops.map((op, i) =>
    i === 0 && op.k === "f"
      ? { ...op, payload: { text: `\n\n${String((op.payload as { text?: string }).text)}` } }
      : op,
  );
// X5-2r : X5-2 avec le saut de paragraphe réel.
scenarios.push({
  name: "X5-2r-stop-puis-chute-avant-la-fin-interrompue-reel",
  history: [U0, A0],
  ops: [
    { k: "send", text: "Résume la note." },
    { k: "store", rows: [U1] },
    ...toolStart,
    ...toolDone,
    ...nn(deltas(FINAL).slice(0, 4)),
    R0,
    { k: "stop" },
    R0,
    { k: "drop" },
    { k: "reconnect" },
    R0,
    { k: "store", rows: [row("finx", "assistant", FINAL.slice(0, 28))] },
    f("message.complete", { text: FINAL.slice(0, 28), status: "interrupted" }),
    f("session.info", { running: false }),
    ...series,
  ],
});
// X5-2s : Stop sans chute (référence) : le tour interrompu finit sur la même socket, écouteur retiré.
scenarios.push({
  name: "X5-2s-stop-sans-chute",
  history: [U0, A0],
  ops: [
    { k: "send", text: "Résume la note." },
    { k: "store", rows: [U1] },
    ...toolStart,
    ...toolDone,
    ...nn(deltas(FINAL).slice(0, 4)),
    R0,
    { k: "stop" },
    R0,
    { k: "store", rows: [row("finx", "assistant", FINAL.slice(0, 28))] },
    f("message.complete", { text: FINAL.slice(0, 28), status: "interrupted" }),
    f("session.info", { running: false }),
    ...series,
  ],
});
// X5-1r : X5-1 avec le saut de paragraphe réel.
scenarios.push({
  name: "X5-1r-reprise-meme-tour-puis-faux-reglement-reel",
  ops: [
    ...toolStart,
    ...toolDone,
    ...nn(deltas(FINAL)).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3, 5),
    { k: "reconnect" },
    R0,
    { k: "settle", reason: "faux" },
    ...deltas(FINAL).slice(5),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});
// X5-10 : chute pendant le commentaire ; l'outil et le début du final passent pendant la chute.
scenarios.push({
  name: "X5-10-chute-pendant-le-commentaire-reel",
  ops: [
    f("message.start"),
    ...deltas(COMM).slice(0, 2),
    R0,
    { k: "drop" },
    ...deltas(COMM).slice(2),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    { k: "store", rows: [A1] },
    ...toolDone.filter((op) => op.k !== "refresh"),
    ...nn(deltas(FINAL)).slice(0, 3),
    { k: "reconnect" },
    R0,
    ...deltas(FINAL)
      .slice(3)
      .flatMap((d) => [d, R0]),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});

// X5-11 : chute pendant le commentaire ; pendant la chute, le commentaire finit et l'outil tourne ; la
// reconnexion arrive AVANT le premier mot du final (inflight n'a pas encore de « \n\n »).
scenarios.push({
  name: "X5-11-chute-commentaire-reprise-apres-l-outil-avant-le-final",
  ops: [
    f("message.start"),
    ...deltas(COMM).slice(0, 2),
    R0,
    { k: "drop" },
    ...deltas(COMM).slice(2),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    { k: "store", rows: [A1] },
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    { k: "store", rows: [T1] },
    { k: "reconnect" },
    R0,
    ...nn(deltas(FINAL)).flatMap((d) => [d, R0]),
    ...t1End,
    ...series,
  ],
  expect: EXP_T1,
});

// X5-13 : mode Code (ou étude, ou projet) : le texte soumis à Hermes porte un bloc de contexte après les
// mots tapés (withModeContext / withProjectContext) ; inflight.user est ce texte-là. Première chute du
// montage pendant le final, le tour continue.
const CTX =
  "Résume la note.\n\n<!-- subrosa:context -->\n\nTu travailles dans le dossier ~/projet (mode Code).";
scenarios.push({
  name: "X5-13-mode-code-chute-pendant-le-final-le-tour-continue",
  history: [U0, A0],
  ops: [
    { k: "send", text: "Résume la note.", submitted: CTX },
    { k: "store", rows: [U1] },
    ...toolStart,
    ...toolDone,
    ...nn(deltas(FINAL)).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3, 5),
    { k: "reconnect" },
    R0,
    ...deltas(FINAL)
      .slice(5)
      .flatMap((d) => [d, R0]),
    ...t1End,
    ...series,
  ],
});
// X5-13b : témoin sans bloc de contexte.
scenarios.push({
  name: "X5-13b-sans-contexte-chute-pendant-le-final",
  history: [U0, A0],
  ops: [
    { k: "send", text: "Résume la note." },
    { k: "store", rows: [U1] },
    ...toolStart,
    ...toolDone,
    ...nn(deltas(FINAL)).slice(0, 3),
    R0,
    { k: "drop" },
    ...deltas(FINAL).slice(3, 5),
    { k: "reconnect" },
    R0,
    ...deltas(FINAL)
      .slice(5)
      .flatMap((d) => [d, R0]),
    ...t1End,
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
    // The turn as it streamed (its `tool.generating` row became its call's).
    expect(res.final).toEqual([
      "U:Résume la note.",
      `A:${COMM}`,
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
      if (sc.name.startsWith("X5-6-")) {
        // Its history's last reply has no timestamp and sorts after the rows
        // stored since (the base ends on the same screen): the order is the
        // case's, the words are checked.
        expect(res.anomalies.map((anomaly) => anomaly.split("\n")[0])).toEqual([
          "FIN: écran ≠ attendu",
        ]);
        expect([...res.final].sort()).toEqual([...(sc.expect ?? [])].sort());
        expect(res.liveLeft).toBe(0);
        return;
      }
      expect(res.anomalies).toEqual([]);
      expect(res.liveLeft).toBe(0);
    });
  }
});

// The second audit of pass 5. A2 and A3 expect a background process's prompt
// drawn as a user row, which the chat folds into a process notice (the base
// ends on the same screen); C1 keeps the base's one loss: the stopped reply's
// partial text goes at the send, and comes back once stored.
describe("the second audit's attacks", () => {
  for (const sc of audit5bCases) {
    it(sc.name, async () => {
      const res = await replay(sc.name, [U0, A0], sc.ops, { async: sc.async, expect: sc.expect });
      const code = sc.name.split(" ")[0] as string;
      if (code === "A2" || code === "A3") {
        expect(res.anomalies.map((anomaly) => anomaly.split("\n")[0])).toEqual([
          "FIN: écran ≠ attendu",
        ]);
      } else if (code === "C1") {
        expect(res.anomalies).toEqual([
          "7:send « Fais plutôt une liste. »: PERDU « Je commence à lire la note »",
        ]);
      } else if (code === "D1") {
        // Hermes keeps message_count when a turn fails, but the queued
        // prompt's words tell its turn apart: only the failed turn's partial
        // text goes, as with the base.
        expect(res.anomalies.length).toBe(1);
      } else {
        expect(res.anomalies).toEqual([]);
      }
      expect(res.liveLeft).toBe(0);
    });
  }
});

// The plan Code audit of pass 5 (its A5 cases): seeds of goal turns with the
// same prompt, attacks on the turn's identity, a resume that missed nothing
// (7a to 7c: one block), a frame ahead of the resume's answer (8a to 8c).
// What stays is what it rated low and declared: 1d loses what a drop took
// (base 9); 2a and 2b, a count of stored messages that moves within a turn
// (only `/personality` mid-turn does it in Hermes 0.19), read as another
// turn; L2r2, a delta sent twice (Hermes 0.19 never does); D1, the failed
// turn's partial text, gone as with the base.
const AUDIT_P5_DECLARED: Record<string, { anomalies: number; live?: number }> = {
  "A5-1d-deux-starts-et-debut-perdus": { anomalies: 8 },
  "A5-2a-message-count-saute": { anomalies: 11 },
  "A5-2b-message-count-recule": { anomalies: 11 },
  "A5-L2r2-fin-idle-delta-rejoue-puis-fin": { anomalies: 1, live: 11 },
  "A5-D1-bas-deux-chutes-tour-en-echec-prompt-en-file": { anomalies: 1 },
};
describe("the plan Code audit's cases of pass 5", () => {
  for (const sc of auditP5Cases) {
    it(sc.name, async () => {
      const res = await replay(sc.name, sc.history, sc.ops, { async: sc.async, expect: sc.expect });
      const declared = AUDIT_P5_DECLARED[sc.name];
      expect(res.anomalies.length).toBe(declared?.anomalies ?? 0);
      expect(res.liveLeft).toBe(declared?.live ?? 0);
    });
  }
});

describe("a session the app holds idle, resumed while a turn runs", () => {
  it("keeps the turn running: the resume says so, not the app's idle state", async () => {
    // A goal's turn starts while the socket is down: the app never saw it
    // start, so it holds the session idle. The resume finds it running; it
    // runs on, its rows running, until its own end.
    const G = row("g1", "user", "[Objectif] Continue.");
    const res = await replay(
      "idle session, running turn",
      [U0, A0, U1, { ...FIN, timestamp: BASE + 1 }],
      [
        { k: "drop" },
        f("message.start"),
        f("message.start"),
        { k: "store", rows: [G] },
        f("message.delta", { text: "Je conti" }),
        { k: "reconnect" },
        f("message.delta", { text: "nue." }),
        { k: "store", rows: [row("r1", "assistant", "Je continue.")] },
        f("message.complete", { text: "Je continue.", status: "complete" }),
        R0,
      ],
      {
        expect: [
          "U:Bonjour.",
          "A:Bonjour ! Que puis-je faire ?",
          "U:Résume la note.",
          `A:${FINAL}`,
          `U:${G.content}`,
          "A:Je continue.",
        ],
      },
    );
    expect(res.anomalies).toEqual([]);
    const resumed = res.trace.find((line) => /^\d+:reconnect/.test(line)) ?? "";
    expect(resumed).toContain("A:Je conti");
    expect(resumed.endsWith(" ▶")).toBe(true);
  });
});

describe("a Code mode chat on a socket of its own, when the shared one drops", () => {
  it("keeps streaming: it is not resumed, and nothing of it is held", async () => {
    // The second independent audit of pass 6 (N1): the shared gateway drops,
    // the chat's own socket does not; held, its frames came back twice.
    const ops: Op[] = [
      f("message.start"),
      ...deltas(FINAL).slice(0, 3),
      { k: "socket" },
      ...deltas(FINAL).slice(3, 6),
      { k: "reconnect" },
      ...deltas(FINAL).slice(6),
      { k: "store", rows: [FIN] },
      f("message.complete", { text: FINAL, status: "complete" }),
      f("session.info", { running: false }),
      R0,
    ];
    const res = await replay("own socket", [U0, A0, U1], ops, {
      ownSocket: true,
      expect: ["U:Bonjour.", "A:Bonjour ! Que puis-je faire ?", "U:Résume la note.", `A:${FINAL}`],
    });
    expect(res.anomalies).toEqual([]);
    // It streamed on while the shared socket was down.
    const before = res.trace.find((line) => /^\d+:reconnect/.test(line)) ?? "";
    expect(before).toContain(`A:${FINAL.slice(0, 42).trim()}`);
  });
});

describe("frames held for a resume that fails", () => {
  it("plays them as they came (the failed resume brings back no subscription)", async () => {
    const res = await replay(
      "resume fails",
      [U0, A0, U1],
      [
        f("message.start"),
        ...deltas(FINAL).slice(0, 3),
        { k: "drop" },
        { k: "socket" },
        ...deltas(FINAL).slice(3, 5),
        { k: "reconnect-fail" },
        ...deltas(FINAL).slice(5),
      ],
    );
    expect(res.final.at(-1)).toBe(`A:${FINAL.slice(0, 35)}`);
  });
});

describe("the plan Code audit's attacks of pass 8 (R8-1)", () => {
  // A goal's turn starts while the shared socket is down, and a fetch
  // answers in the resume's window before Hermes holds the goal's prompt.
  // Settled again once the frames play, it binds no prompt: the reply
  // already stored stays. With the goal's words in the answer, P8-c0e
  // holds by the words guard of live-turn-overlap (a protocol-given place
  // never stands against a turn's known words); with the stand-in's answer
  // (no words), its synchronous run keeps one anomaly, as pass 7 and base.
  const H8 = [U0, A0, U1];
  for (const answered of [false, true]) {
    for (const sc of attacksP8.cases) {
      const name = `${sc.name}${answered ? " (goal's words in the answer)" : ""}`;
      it(name, async () => {
        const ops = (sc.ops as Op[]).map((op) =>
          answered && op.k === "reconnect"
            ? { k: "reconnect" as const, answer: attacksP8.answer }
            : op,
        );
        const res = await replay(name, H8, ops, { async: sc.async, expect: sc.expect });
        const declared = !answered && !sc.async && sc.name.startsWith("c0e-");
        expect(res.anomalies.length).toBe(declared ? 1 : 0);
        expect(res.liveLeft).toBe(0);
      });
    }
  }
});

describe("the plan Code audit's attacks of pass 9 (the words guard)", () => {
  // helpers/chat-live-audit-p9-cases.ts. Every case not listed ends on
  // Hermes' screen with nothing lost or doubled; the listed ones are pinned
  // both ways. A4-m, A5-m, C-vide-c0e and the D-m cases lose the reply for
  // one fetch, as pass 8 and the base. Bb-m-async draws a goal turn twice
  // for a round trip (the class of seed 511). B-num-u (Ba, Bb, Bd) end
  // wrong as at pass 8: a resume naming the second goal while the first's
  // frames arrive after it, which Hermes 0.19 never sends (it reads
  // `inflight` under the lock that binds the new socket).
  const declared: Record<string, [number, boolean]> = {
    "A4-m": [1, true],
    "A5-m": [1, true],
    "A5-m-async": [1, true],
    "Bb-ident-m-async": [5, true],
    "Bb-num-m-async": [5, true],
    "Ba-num-u": [10, false],
    "Ba-num-u-async": [5, false],
    "Bb-num-u": [10, false],
    "Bb-num-u-async": [10, false],
    "Bd-num-u": [10, false],
    "Bd-num-u-async": [10, false],
    "C-vide-c0e": [1, true],
    "D-court-dans-objectif-m-c0e": [1, true],
    "D-court-dans-objectif-m-A4": [1, true],
    "D-court-dans-objectif-m-A4-async": [1, true],
    "D-objectif-dans-long-m-c0e": [1, true],
    "D-objectif-dans-long-m-A4": [1, true],
    "D-objectif-dans-long-m-A4-async": [1, true],
  };
  it.each(auditP9Cases.map((sc) => [sc.name, sc] as const))("%s", async (_name, sc) => {
    const res = await replay(sc.name, sc.history ?? [U0, A0, U1], sc.ops, {
      async: sc.async,
      expect: sc.expect,
    });
    const [count, finalOk] = declared[sc.name] ?? [0, true];
    expect(res.anomalies.length).toBe(count);
    expect(res.final.join(" · ") === sc.expect.join(" · ")).toBe(finalOk);
  });
});

describe("a fetch that left before a goal's prompt was stored answers after its turn ended", () => {
  // The words guard fails closed only for a fetch that left after the turn
  // ended: one that left before (it holds no prompt of the goal yet) still
  // meets it, or it would place the goal's turn on the prompt before. With
  // the stand-in's answer (no words), the turn is placed as in P8-c0e: the
  // reply before it is gone at the end, and that fetch takes the goal's
  // reply away until the next one when it left as the reply was stored
  // (two ops back), as pass 9 did.
  const c0a = attacksP8.cases[0] as { ops: Op[]; expect: string[] };
  const o = (index: number) => c0a.ops[index] as Op;
  for (const words of [false, true]) {
    for (const back of [2, 3, 4, 5]) {
      for (const async of [false, true]) {
        const name = `${words ? "with" : "without"} the goal's words, ${back} ops back${async ? ", async" : ""}`;
        it(name, async () => {
          const resume: Op = words
            ? {
                k: "reconnect",
                answer: {
                  running: true,
                  inflight: {
                    user: "[Objectif] Continue.",
                    assistant: "Je continue av",
                    streaming: true,
                  },
                },
              }
            : { k: "reconnect" };
          // The socket back, the goal's last words, its prompt and reply
          // stored, its end; then the old fetch answers, then two more.
          const ops: Op[] = [
            ...c0a.ops.slice(0, 32),
            o(33),
            o(34),
            resume,
            o(37),
            o(39),
            o(35),
            o(41),
            o(42),
            { k: "refresh", stale: back, label: "old" },
            o(43),
            o(44),
          ];
          const res = await replay(name, [U0, A0, U1], ops, { async, expect: c0a.expect });
          const count = words || async ? 0 : back === 2 ? 2 : 1;
          expect(res.anomalies.length).toBe(count);
          expect(res.final).toEqual(c0a.expect);
        });
      }
    }
  }
});

// The screen draws a prompt as its visible words; the helper keeps it as
// stored (with the blocks the view takes off).
const shownFinal = (final: string[]) =>
  final.map((line) => (line.startsWith("U:") ? `U:${visiblePromptText(line.slice(2))}` : line));
const realAnomalies = (anomalies: string[]) => anomalies.filter((line) => !line.startsWith("FIN"));

describe("the plan Code audit's cases of pass 10 (sends with a block, the fallback)", () => {
  // helpers/chat-live-audit-p10-cases.ts. Every case not listed draws
  // nothing twice and loses nothing. F3 (a goal stopped, then sent again)
  // loses the stopped turn's words at the send, as pass 9 does.
  // Final screens the replay cannot read right, as at pass 9: two blocks
  // (the view takes off only the last one), and W and F2, whose history
  // lacks the prompt their ops start from.
  const counts: Record<string, number> = {
    "F3-temoin-objectif-arrete-puis-relance": 1,
    "F3-temoin-objectif-arrete-puis-relance-async": 1,
    "F3-mention-objectif-arrete-puis-relance": 1,
    "F3-mention-objectif-arrete-puis-relance-async": 1,
  };
  const unreadable = (name: string) =>
    name.includes("deux-blocs") || name.startsWith("W-") || name.startsWith("F2");
  it.each(auditP10Cases.map((sc) => [sc.name, sc] as const))("%s", async (_name, sc) => {
    const res = await replay(sc.name, sc.history ?? [U0, A0], sc.ops, {
      async: sc.async,
      expect: sc.expect,
    });
    expect(realAnomalies(res.anomalies)).toHaveLength(counts[sc.name] ?? 0);
    expect(res.liveLeft).toBe(0);
    if (!unreadable(sc.name)) expect(shownFinal(res.final)).toEqual(sc.expect);
  });
});

describe("every way this app sends a prompt draws its turn once", () => {
  // helpers/send-paths.ts: the text the app sends and the prompt Hermes 0.19
  // stores from it, through a tool turn polled at every frame, a plain one,
  // a rarely polled one and one cut by a drop (sendCases).
  for (const [path, partial] of sendPaths) {
    const { display, submitted, stored } = sendAndStore({ ...none, ...partial });
    for (const sc of sendCases(path, display, stored, visiblePromptText(display), submitted)) {
      it(sc.name, async () => {
        const res = await replay(sc.name, sc.history ?? [U0, A0], sc.ops, {
          async: sc.async,
          expect: sc.expect,
        });
        expect(realAnomalies(res.anomalies)).toEqual([]);
        expect(res.liveLeft).toBe(0);
      });
    }
  }
});

describe("the words guard's fallback needs a proof of order", () => {
  // A prompt whose words name no single stored prompt (the same words were
  // sent before), then a goal Hermes chains; a fetch that left after the
  // first turn ended already reads the goal's prompt. The fallback keeps a
  // place only when the turn ended before the fetch left, no later turn had
  // started, and stored rows follow the row before any later prompt:
  // without that proof, F1c would end with the goal's reply gone. Refused
  // there, the turn takes the stored prompt just before, which has its words
  // and its last words after it: F1c draws nothing twice (24 at pass 9). F3
  // loses the stopped turn's words at the send, as pass 9.
  const history: Row[] = [
    U0,
    A0,
    { id: "u-old", role: "user", content: "Continue.", timestamp: 1_790_000_000 - 50 },
    { id: "a-old", role: "assistant", content: "C'est fait.", timestamp: 1_790_000_000 - 49 },
  ];
  const counts: Record<string, number> = {
    "F3-repete-objectif-arrete-puis-relance": 1,
    "F3-repete-objectif-arrete-puis-relance-async": 1,
  };
  for (const sc of fallbackCases("repete", "Continue.", history, "Continue.")) {
    it(sc.name, async () => {
      const res = await replay(sc.name, sc.history ?? history, sc.ops, {
        async: sc.async,
        expect: sc.expect,
      });
      expect(realAnomalies(res.anomalies)).toHaveLength(counts[sc.name] ?? 0);
      expect(res.liveLeft).toBe(0);
      expect(shownFinal(res.final)).toEqual(sc.expect);
    });
  }
});

describe("the fallback holds no place once a later turn has started", () => {
  // Words that name no single prompt ("Continue." sent before); Hermes
  // stores the goal it chains, prompt and reply, before the goal's frames
  // arrive. The first turn's place by the protocol is then the goal's
  // prompt, followed by the goal's reply. The proof of order keeps the
  // fallback from it: the turn's own last words are not after that row;
  // and when the goal's reply repeats them ("Voici." then "Voici. Je
  // continue..."), a fetch that left after the goal's starts still meets
  // "a later turn had started". Without that check the first turn would
  // take the goal's prompt for that fetch. Where the turn's last words lie
  // between its own prompt and the refused row, the turn takes its own
  // prompt (8, against 19 at pass 9); elsewhere the counts are pass 9's but
  // the last (27, against 54). The screen always ends right.
  const history: Row[] = [
    U0,
    A0,
    { id: "u-old", role: "user", content: "Continue.", timestamp: 1_790_000_000 - 50 },
    { id: "a-old", role: "assistant", content: "C'est fait.", timestamp: 1_790_000_000 - 49 },
  ];
  const chunks = (text: string) =>
    Array.from({ length: Math.ceil(text.length / 7) }, (_, i) =>
      f("message.delta", { text: text.slice(i * 7, i * 7 + 7) }),
    );
  const store = (id: string, role: Row["role"], content: string): Op => ({
    k: "store",
    rows: [row(id, role, content)],
  });
  const cases = [
    [
      "Voici le résumé.",
      "Je continue avec la deuxième partie.",
      "reply stored before the starts",
      17,
    ],
    [
      "Voici le résumé.",
      "Je continue avec la deuxième partie.",
      "reply stored after the starts",
      17,
    ],
    ["Voici le résumé.", "Je continue avec la deuxième partie.", "reply stored after the fetch", 0],
    [
      "Voici le résumé.",
      "Je continue avec la deuxième partie.",
      "reply stored, fetch before the starts",
      8,
    ],
    ["Voici.", "Voici. Je continue avec la suite.", "reply stored before the starts", 48],
    ["Voici.", "Voici. Je continue avec la suite.", "reply stored after the starts", 48],
    ["Voici.", "Voici. Je continue avec la suite.", "reply stored, fetch before the starts", 27],
  ] as const;
  for (const [FINAL, NEXT, where, count] of cases) {
    const expected = [
      "U:Bonjour.",
      "A:Bonjour ! Que puis-je faire ?",
      "U:Continue.",
      "A:C'est fait.",
      "U:Continue.",
      `A:${FINAL}`,
      "U:[Objectif] Continue (1).",
      `A:${NEXT}`,
    ];
    for (const async of [false, true]) {
      it(`${FINAL} ${where}${async ? ", async" : ""}`, async () => {
        const reply = store("f2", "assistant", NEXT);
        const ops: Op[] = [
          { k: "send", text: "Continue." },
          f("message.start"),
          store("u1", "user", "Continue."),
          { k: "refresh" },
          ...chunks(FINAL),
          store("fin", "assistant", FINAL),
          f("message.complete", { text: FINAL, status: "complete" }),
          f("session.info", { running: false }),
          store("g1", "user", "[Objectif] Continue (1)."),
          ...(where === "reply stored before the starts" ? [reply] : []),
          ...(where === "reply stored, fetch before the starts"
            ? [reply, { k: "refresh" } as Op]
            : []),
          f("message.start"),
          f("message.start"),
          ...(where === "reply stored after the starts" ? [reply] : []),
          ...(where === "reply stored, fetch before the starts" ? [] : [{ k: "refresh" } as Op]),
          ...(where === "reply stored after the fetch" ? [reply, { k: "refresh" } as Op] : []),
          ...chunks(NEXT),
          f("message.complete", { text: NEXT, status: "complete" }),
          f("session.info", { running: false }),
          { k: "refresh", label: "série" },
          { k: "refresh" },
          { k: "refresh" },
        ];
        const res = await replay(where, history, ops, { async, expect: expected });
        expect(realAnomalies(res.anomalies)).toHaveLength(count);
        expect(res.liveLeft).toBe(0);
        expect(shownFinal(res.final)).toEqual(expected);
      });
    }
  }
});

describe("the plan Code audit's holes in the proof of order (pass 11)", () => {
  // "Continue." sent again after a tool turn; Hermes stores the chained
  // goal's prompt and reply before its frames, and a fetch leaves before its
  // starts. N3: the proof needs the first turn's own words after the row.
  // N3b: the goal's reply repeats them (the first turn drawn under the
  // goal's prompt for one step, then right). N4: the first turn ends with
  // no text: no last words prove its place, but its tool call's id on the
  // stored tool row does. Counts: N3 8 (pass 9 30, the turn takes its own
  // prompt), N3b 28 (64), N4 8 (19, the base 9); the screen ends right.
  const BASE = 1_790_000_000;
  const history: Row[] = [
    U0,
    A0,
    row("c0", "user", "Continue.", { timestamp: BASE - 40 }),
    row("c0r", "assistant", "Première suite.", { timestamp: BASE - 39 }),
  ];
  const goal = "[Objectif] Continue (1).";
  const comm = "Étape 1 : je lis le fichier.";
  const chunks = (text: string) =>
    Array.from({ length: Math.ceil(text.length / 7) }, (_, i) =>
      f("message.delta", { text: text.slice(i * 7, i * 7 + 7) }),
    );
  for (const [tag, ra, rb, count] of [
    ["N3", "Deuxième suite.", "Je continue avec la troisième partie.", 8],
    ["N3b", "Voici.", "Voici. Je continue avec la suite.", 28],
    ["N4", "", "Je continue avec la troisième partie.", 8],
  ] as const) {
    for (const async of [false, true]) {
      it(`${tag}${async ? ", async" : ""}`, async () => {
        const ops: Op[] = [
          { k: "send", text: "Continue." },
          f("message.start"),
          { k: "store", rows: [row("p1", "user", "Continue.")] },
          { k: "refresh" },
          ...chunks(comm),
          f("message.interim", { text: comm, already_streamed: true }),
          f("tool.start", { tool_id: "c1", name: "read_file" }),
          { k: "store", rows: [row("a1", "assistant", comm, { tool_calls: [call("c1")] })] },
          f("tool.complete", { tool_id: "c1", name: "read_file", result: "ok" }),
          { k: "store", rows: [row("t1", "tool", "ok", { tool_call_id: "c1" })] },
          ...(ra ? chunks(`\n\n${ra}`) : []),
          ...(ra ? [{ k: "store", rows: [row("ra", "assistant", ra)] } as Op] : []),
          f("message.complete", { text: ra, status: "complete" }),
          f("session.info", { running: false }),
          { k: "store", rows: [row("g1", "user", goal), row("rb", "assistant", rb)] },
          { k: "refresh" },
          f("message.start"),
          f("message.start"),
          ...chunks(rb),
          f("message.complete", { text: rb, status: "complete" }),
          f("session.info", { running: false }),
          { k: "refresh" },
          { k: "flush" },
          { k: "refresh" },
        ];
        const expected = [
          "U:Bonjour.",
          "A:Bonjour ! Que puis-je faire ?",
          "U:Continue.",
          "A:Première suite.",
          "U:Continue.",
          "T:c1:complete",
          `A:${comm}`,
          ...(ra ? [`A:${ra}`] : []),
          `U:${goal}`,
          `A:${rb}`,
        ];
        const res = await replay(tag, history, ops, { async, expect: expected });
        expect(realAnomalies(res.anomalies)).toHaveLength(count);
        expect(res.liveLeft).toBe(0);
        expect(shownFinal(res.final)).toEqual(expected);
      });
    }
  }
});

describe("the plan Code audit's collisions of pass 11: words sent again", () => {
  // helpers/chat-live-audit-p11-cases.ts: a prompt whose words are an older
  // stored prompt's once `promptWords` reads them (the same text, another
  // case, other accents, another attached file, another reference), then a
  // goal Hermes chains, and a fetch after the first turn's end that already
  // reads the goal's prompt. Refused there, the turn takes the stored prompt
  // just before, which has its words and its last words after it: nothing
  // draws twice, as pass 9 for case and accents and better for the rest (24
  // at pass 9). Punctuation keeps the words apart: the witness.
  it.each(auditP11Cases.map((sc) => [sc.name, sc] as const))("%s", async (_name, sc) => {
    const res = await replay(sc.name, sc.history ?? [U0, A0], sc.ops, {
      async: sc.async,
      expect: sc.expect,
    });
    // N3 draws the goal's prompt once more for one step, as pass 9.
    expect(realAnomalies(res.anomalies)).toHaveLength(sc.name.includes("-N3") ? 1 : 0);
    expect(res.liveLeft).toBe(0);
    expect(shownFinal(res.final)).toEqual(shownFinal(sc.expect));
  });
});

describe("the plan Code audit's folder commands of pass 12", () => {
  // fixtures/chat-live-audit-p12-commands.json: "/review src" shown, its
  // template submitted and stored. The bubble gives way to the stored copy,
  // which then shows what was typed; nothing draws twice (the base 6 and 24,
  // pass 12 30, 60 and 69, the screen wrong).
  for (const sc of commandsP12.cases as {
    name: string;
    async: boolean;
    history?: Row[];
    ops: Op[];
    expect: string[];
  }[]) {
    it(sc.name, async () => {
      const res = await replay(sc.name, sc.history ?? [U0, A0], sc.ops, {
        async: sc.async,
        expect: sc.expect,
      });
      expect(realAnomalies(res.anomalies)).toEqual([]);
      expect(res.liveLeft).toBe(0);
      expect(shownFinal(res.final)).toEqual(sc.expect);
    });
  }
});
