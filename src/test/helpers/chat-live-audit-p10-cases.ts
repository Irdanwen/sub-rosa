// The plan Code audit of pass 10 (`_pilot/audit-d1/rapport-pass10.md`, its
// generator `essais10/gen-g10.py`), copied as written, built on the first of
// the pass-8 attacks (fixtures/chat-live-audit-p8-attacks.json):
//   G   a prompt sent with a block the view takes off (mentions, attachments),
//       no drop, a fetch after every frame (the 2.5 s poll); tool and plain
//       turns; the same send without a block as a witness;
//   GD  the same send, with a drop during the final reply;
//   F   a fetch that left after a turn's end and already reads the next
//       turn's prompt (F1 to F4), two numbered goals (F2);
//   W   a goal turn's resume worded a little otherwise;
//   WC  a goal turn with a tool, resumed with other words.
// `sendCases` builds the G and GD shapes for any sent text and the prompt
// Hermes stores from it.
import attacksP8 from "../fixtures/chat-live-audit-p8-attacks.json";
import type { AuditCase } from "./chat-live-audit-p9-cases";
import type { Op, Row } from "./chat-live-replay";

const c0a = attacksP8.cases[0] as { ops: Op[]; expect: string[] };
const OPS = c0a.ops;
const EXP = c0a.expect;
const B = 1_790_000_000;
const U0: Row = { id: "u0", role: "user", content: "Bonjour.", timestamp: B - 60 };
const A0: Row = {
  id: "a0",
  role: "assistant",
  content: "Bonjour ! Que puis-je faire ?",
  timestamp: B - 59,
};
const HB: Row[] = [U0, A0];
const R: Op = { k: "refresh" };
const S: Op = { k: "socket" };
const COMM = "Je vais lire le fichier note.md pour voir.";
const FINAL = "Voici le résumé : trois points clés, puis la conclusion.";
const TYPED = "Résume la note.";

const f = (type: string, payload: Record<string, unknown> = {}): Op => ({ k: "f", type, payload });
function deltas(text: string, size = 7): Op[] {
  const out: Op[] = [];
  for (let i = 0; i < text.length; i += size)
    out.push(f("message.delta", { text: text.slice(i, i + size) }));
  return out;
}
const st = (id: string, role: Row["role"], content: string, extra: Partial<Row> = {}): Op => ({
  k: "store",
  rows: [{ id, role, content, ...extra }],
});
function polled(ops: Op[]): Op[] {
  return ops.flatMap((op) => (op.k === "f" ? [op, R] : [op]));
}
const CALL = { id: "call_1", type: "function", function: { name: "read_file", arguments: "{}" } };
const A1 = st("a1", "assistant", COMM, { tool_calls: [CALL] });
const T1 = st("t1", "tool", "ok", { tool_call_id: "call_1" });
const FIN = st("fin", "assistant", FINAL);
const SERIES: Op[] = [{ k: "refresh", label: "série" }, R, R];
const complete = (text: string) => f("message.complete", { text, status: "complete" });
const idle = () => f("session.info", { running: false });

const MENTION = `${TYPED}\n\nMentioned in the message above:\n- Note "Réunion du lundi" (note id n-1) - read it in full with the get_note tool.\n\nOpen these yourself when you need them: they are the real files, in place, so edits apply to the user's copy.`;
const ATTACH = `${TYPED}\n\nAttached files copied into the Sub Rosa workspace:\n- note.md (Documents): \`/Users/x/Documents/note.md\`\n\nUse these file paths when inspecting or operating on the files.`;
const IMAGE = `${TYPED}\n\nMentioned in the message above:\n- Image "capture.png": attached to this message, look at it directly. Saved at \`/Users/x/capture.png\`.\n\nOpen these yourself when you need them: they are the real files, in place, so edits apply to the user's copy.`;
const BOTH = `${TYPED}\n\nAttached files copied into the Sub Rosa workspace:\n- note.md (Documents): \`/Users/x/Documents/note.md\`\n\nUse these file paths when inspecting or operating on the files.\n\nMentioned in the message above:\n- Note "Réunion du lundi" (note id n-1) - read it in full with the get_note tool.\n\nOpen these yourself when you need them: they are the real files, in place, so edits apply to the user's copy.`;
const BLOCKS: [string, string][] = [
  ["temoin", TYPED],
  ["mention", MENTION],
  ["piece-jointe", ATTACH],
  ["image", IMAGE],
  ["deux-blocs", BOTH],
];

export const cases: AuditCase[] = [];
function add(list: AuditCase[], name: string, body: Op[], expect: string[], history: Row[] = HB) {
  for (const async of [false, true]) {
    list.push({
      name: `${name}${async ? "-async" : ""}`,
      ops: structuredClone(body),
      expect,
      async,
      history,
    });
  }
}

export const EXP_TOOL = [
  "U:Bonjour.",
  "A:Bonjour ! Que puis-je faire ?",
  `U:${TYPED}`,
  "T:call_1:complete",
  `A:${COMM}`,
  `A:${FINAL}`,
];
const EXP_PLAIN = ["U:Bonjour.", "A:Bonjour ! Que puis-je faire ?", `U:${TYPED}`, `A:${FINAL}`];

/** The G and GD shapes for a text this app sends and the prompt Hermes
 * stores from it; `shown` is what the screen draws for that prompt. */
export function sendCases(
  tag: string,
  sent: string,
  stored: string,
  shown = TYPED,
  submitted?: string,
): AuditCase[] {
  const out: AuditCase[] = [];
  const up = st("u1", "user", stored);
  const expTool = EXP_TOOL.map((line) => (line === `U:${TYPED}` ? `U:${shown}` : line));
  const expPlain = EXP_PLAIN.map((line) => (line === `U:${TYPED}` ? `U:${shown}` : line));
  const send: Op =
    submitted === undefined ? { k: "send", text: sent } : { k: "send", text: sent, submitted };
  const tool = [
    f("message.start"),
    up,
    ...deltas(COMM),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    A1,
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    T1,
    ...deltas(FINAL),
    FIN,
    complete(FINAL),
    idle(),
  ];
  add(out, `G-${tag}-outil-sonde`, [send, ...polled(tool), ...SERIES], expTool);
  const plain = [f("message.start"), up, ...deltas(FINAL), FIN, complete(FINAL), idle()];
  add(out, `G-${tag}-simple-sonde`, [send, ...polled(plain), ...SERIES], expPlain);
  const rare = [
    f("message.start"),
    up,
    ...deltas(COMM),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    A1,
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    R,
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    T1,
    R,
    ...deltas(FINAL).slice(0, 4),
    R,
    ...deltas(FINAL).slice(4),
    FIN,
    R,
    complete(FINAL),
    idle(),
  ];
  add(out, `G-${tag}-outil-sondes-rares`, [send, ...rare, ...SERIES], expTool);
  const d = deltas(FINAL);
  const gd = [
    send,
    f("message.start"),
    up,
    ...polled(deltas(COMM)),
    ...polled([
      f("message.interim", { text: COMM, already_streamed: true }),
      f("tool.generating", { name: "read_file" }),
    ]),
    A1,
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    R,
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    T1,
    R,
    ...polled(d.slice(0, 3)),
    { k: "drop" } as Op,
    ...d.slice(3, 5),
    S,
    R,
    d[5] as Op,
    { k: "reconnect" } as Op,
    ...polled(d.slice(6)),
    FIN,
    complete(FINAL),
    idle(),
    ...SERIES,
  ];
  add(out, `GD-${tag}-chute-pendant-le-final`, gd, expTool);
  return out;
}

// G: a block the view takes off, no drop.
for (const [name, text] of BLOCKS) cases.push(...sendCases(name, text, text));

// F: the fallback on the wrong turn?
const NEXT = "Je continue avec la deuxième partie.";
const G1T = "[Objectif] Continue (1).";
const G2T = "[Objectif] Continue (2).";
const K1 = "Kappa, la suite du travail.";
const K2 = "Lambda, encore une étape.";
const endT1 = [FIN, complete(FINAL), idle()];
const staleAttack = (n: number): Op => ({ k: "refresh", stale: n, label: "attaque" });
/** The F shapes for a sent text; `history` may already hold a prompt with
 * the same words (they then name no single stored prompt). */
export function fallbackCases(
  name: string,
  text: string,
  history: Row[] = HB,
  shown = TYPED,
): AuditCase[] {
  const cases: AuditCase[] = [];
  const add = (caseName: string, body: Op[], expect: string[]) => {
    for (const async of [false, true]) {
      cases.push({
        name: `${caseName}${async ? "-async" : ""}`,
        ops: structuredClone(body),
        expect: [
          ...history.map((row) => `${row.role === "user" ? "U" : "A"}:${row.content}`),
          ...expect.slice(2).map((line) => (line === `U:${TYPED}` ? `U:${shown}` : line)),
        ],
        async,
        history,
      });
    }
  };
  const up = st("u1", "user", text);
  const head: Op[] = [
    { k: "send", text },
    f("message.start"),
    up,
    R,
    ...deltas(COMM),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    A1,
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    R,
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    T1,
    R,
    ...deltas(FINAL),
  ];
  const expF = [...EXP_TOOL, `U:${G1T}`, `A:${NEXT}`];
  const ug = st("g1", "user", G1T);
  const nd = deltas(NEXT);
  const goalEnd = [st("f2", "assistant", NEXT), complete(NEXT), idle(), ...SERIES];
  add(
    `F1-${name}-releve-apres-la-fin-voit-le-prompt-suivant`,
    [...head, ...endT1, ug, R, f("message.start"), f("message.start"), ...polled(nd), ...goalEnd],
    expF,
  );
  add(
    `F1b-${name}-releve-lente`,
    [
      ...head,
      ...endT1,
      ug,
      f("message.start"),
      f("message.start"),
      ...nd.slice(0, 2),
      staleAttack(4),
      ...polled(nd.slice(2)),
      ...goalEnd,
    ],
    expF,
  );
  add(
    `F1c-${name}-seule-releve-apres-la-fin`,
    [
      ...head.filter((op) => op !== R),
      ...endT1,
      ug,
      R,
      f("message.start"),
      f("message.start"),
      ...nd,
      ...goalEnd,
    ],
    expF,
  );
  add(
    `F4-${name}-releve-juste-avant-la-fin`,
    [
      ...head,
      FIN,
      R,
      complete(FINAL),
      idle(),
      ug,
      staleAttack(4),
      f("message.start"),
      f("message.start"),
      ...polled(nd),
      ...goalEnd,
    ],
    expF,
  );
  const rel = "/goal Résume encore.";
  const expF3 = [...EXP_TOOL, `U:${G1T}`, `U:${rel}`, `A:${NEXT}`];
  add(
    `F3-${name}-objectif-arrete-puis-relance`,
    [
      ...head,
      ...endT1,
      ug,
      f("message.start"),
      f("message.start"),
      ...nd.slice(0, 2),
      R,
      { k: "stop" },
      { k: "send", text: rel },
      st("g2", "user", rel),
      R,
      f("message.start"),
      ...polled(nd),
      ...goalEnd,
    ],
    expF3,
  );
  return cases;
}

for (const name of ["temoin", "mention"]) {
  cases.push(...fallbackCases(name, name === "temoin" ? TYPED : MENTION));
}

// F2: two numbered goals, the first named by a resume.
const PRE = OPS.slice(0, 13);
const LOST1 = OPS.slice(13, 27);
const k1 = deltas(K1);
const k2 = deltas(K2);
const expF2 = [...EXP.slice(0, 6), `U:${G1T}`, `A:${K1}`, `U:${G2T}`, `A:${K2}`];
for (const where of ["x", "y"]) {
  const body: Op[] = [
    ...PRE,
    ...LOST1,
    f("message.start"),
    f("message.start"),
    st("g1", "user", G1T),
    k1[0] as Op,
    S,
    R,
    k1[1] as Op,
    {
      k: "reconnect",
      answer: {
        running: true,
        inflight: { user: G1T, assistant: K1.slice(0, 7), streaming: true },
      },
    },
    ...polled(k1.slice(2)),
    st("r1", "assistant", K1),
    complete(K1),
    idle(),
    st("g2", "user", G2T),
  ];
  if (where === "x") body.push(R, f("message.start"), f("message.start"));
  else body.push(f("message.start"), f("message.start"), k2[0] as Op, staleAttack(3));
  body.push(
    ...polled(where === "y" ? k2.slice(1) : k2),
    st("r2", "assistant", K2),
    complete(K2),
    idle(),
    ...SERIES,
  );
  add(cases, `F2${where}-deux-objectifs-le-premier-nomme-releve-apres-sa-fin`, body, expF2);
}

// W: a goal's resume worded a little otherwise.
const G = "[Objectif] Continue.";
const GSTART = OPS.slice(27, 31);
const D1 = OPS[33] as Op;
const D2 = OPS[34] as Op;
const AFTER = OPS.slice(37, 46);
const U2 = st("u2", "user", G);
const W: [string, string][] = [
  ["prefixe", "[Objectif] [Objectif] Continue."],
  ["insecable", "[Objectif]\u00a0Continue."],
  ["retour-ligne", "[Objectif]\nContinue."],
  ["emoji", "[Objectif] Continue. \u{1F680}"],
  ["tronque", "[Objectif] Contin"],
  ["identique", G],
];
for (const [name, words] of W) {
  const rc: Op = {
    k: "reconnect",
    answer: {
      running: true,
      inflight: { user: words, assistant: "Je continue av", streaming: true },
    },
  };
  add(
    cases,
    `W-${name}-stocke-avant`,
    [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, U2, rc, ...AFTER],
    EXP,
  );
  add(
    cases,
    `W-${name}-stocke-apres`,
    [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, rc, U2, ...AFTER],
    EXP,
  );
}

// WC: a goal turn with a tool, resumed with other words.
const COMM2 = "Je continue avec la note du lundi.";
const FIN2 = "Voilà la deuxième partie, terminée.";
const CALL2 = { id: "call_2", type: "function", function: { name: "read_file", arguments: "{}" } };
for (const [name, words] of [
  ["identique", G],
  ["casse", "[objectif] continue."],
  ["accent", "[Objectif] Continué."],
  ["prefixe", "[Objectif] [Objectif] Continue."],
] as const) {
  const c2 = deltas(COMM2);
  const body: Op[] = [
    f("message.start"),
    f("message.start"),
    st("u2", "user", G),
    R,
    ...polled(c2.slice(0, 2)),
    { k: "drop" },
    ...c2.slice(2, 4),
    S,
    R,
    {
      k: "reconnect",
      answer: {
        running: true,
        inflight: { user: words, assistant: COMM2.slice(0, 28), streaming: true },
      },
    },
    ...polled(c2.slice(4)),
    ...polled([
      f("message.interim", { text: COMM2, already_streamed: true }),
      f("tool.generating", { name: "read_file" }),
    ]),
    st("a2", "assistant", COMM2, { tool_calls: [CALL2] }),
    f("tool.start", { tool_id: "call_2", name: "read_file" }),
    R,
    f("tool.complete", { tool_id: "call_2", name: "read_file", result: "ok" }),
    st("t2", "tool", "ok", { tool_call_id: "call_2" }),
    R,
    ...polled(deltas(FIN2)),
    st("f2", "assistant", FIN2),
    R,
    complete(FIN2),
    idle(),
    ...SERIES,
  ];
  add(cases, `WC-${name}-objectif-a-outil-repris`, body, [
    "U:Bonjour.",
    "A:Bonjour ! Que puis-je faire ?",
    `U:${G}`,
    "T:call_2:complete",
    `A:${COMM2}`,
    `A:${FIN2}`,
  ]);
}
