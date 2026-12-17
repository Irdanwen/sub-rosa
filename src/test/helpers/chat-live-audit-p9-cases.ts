// The plan Code audit of pass 9 (`_pilot/audit-d1/rapport-pass9.md`, its
// generator `essais9/gen-r9.py`), copied as written, built on the first of the
// pass-8 attacks (fixtures/chat-live-audit-p8-attacks.json):
//   A  where a goal's prompt is stored against the resume's wait;
//   B  two goals chained in the window (same or numbered prompts);
//   C  a resume that words the prompt otherwise (spacing, edges, accent, cut
//      short, case, longer, empty);
//   D  a short prompt held in the other (the words guard fooled).
// `m` resumes with the stand-in Hermes' answer, `u` with the words imposed.
import attacksP8 from "../fixtures/chat-live-audit-p8-attacks.json";
import type { Op, Row } from "./chat-live-replay";

export type AuditCase = {
  name: string;
  ops: Op[];
  expect: string[];
  async: boolean;
  history?: Row[];
};

const c0a = attacksP8.cases[0] as { ops: Op[]; expect: string[] };
const ops = c0a.ops;
const EXP = c0a.expect;
const PRE = ops.slice(0, 13);
const LOST1 = ops.slice(13, 27);
const GSTART = ops.slice(27, 31);
const D1 = ops[33] as Op;
const D2 = ops[34] as Op;
const AFTER = ops.slice(37, 46);
const G = "[Objectif] Continue.";
const store = (id: string, role: Row["role"], content: string): Op => ({
  k: "store",
  rows: [{ id, role, content }],
});
const U2 = store("u2", "user", G);
const R: Op = { k: "refresh" };
const S: Op = { k: "socket" };
const REC0: Op = { k: "reconnect" };
const rec = (user = G, assistant = "Je continue av"): Op => ({
  k: "reconnect",
  answer: { running: true, inflight: { user, assistant, streaming: true } },
});
const stale = (n: number): Op => ({ k: "refresh", stale: n, label: "attaque" });
const f = (type: string, payload: Record<string, unknown> = {}): Op => ({ k: "f", type, payload });
function deltas(text: string, size = 7): Op[] {
  const out: Op[] = [];
  for (let i = 0; i < text.length; i += size)
    out.push(f("message.delta", { text: text.slice(i, i + size) }));
  return out;
}

export const cases: AuditCase[] = [];
function add(name: string, body: Op[], expect = EXP, history?: Row[]) {
  for (const async of [false, true]) {
    cases.push({
      name: `${name}${async ? "-async" : ""}`,
      ops: structuredClone(body),
      expect,
      async,
      ...(history ? { history } : {}),
    });
  }
}

// A: where the prompt is stored.
for (const [tag, rc] of [
  ["m", REC0],
  ["u", rec()],
] as const) {
  add(`A1-${tag}`, [...PRE, ...LOST1, ...GSTART, S, U2, R, D1, D2, rc, ...AFTER]);
  add(`A2-${tag}`, [...PRE, ...LOST1, ...GSTART, S, D1, U2, D2, stale(3), rc, ...AFTER]);
  add(`A2b-${tag}`, [...PRE, ...LOST1, ...GSTART, S, D1, U2, D2, stale(6), rc, ...AFTER]);
  add(`A3-${tag}`, [...PRE, ...LOST1, ...GSTART, S, D1, R, U2, D2, rc, ...AFTER]);
  add(`A4-${tag}`, [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, rc, U2, ...AFTER]);
  add(`A5-${tag}`, [
    ...PRE,
    ...LOST1,
    ...GSTART,
    S,
    R,
    D1,
    D2,
    rc,
    ...AFTER.slice(0, 4),
    U2,
    ...AFTER.slice(4),
  ]);
  add(`A6-${tag}`, [...PRE, ...LOST1, ...GSTART, S, D1, R, U2, D2, stale(4), rc, ...AFTER]);
}

// B: two goals chained in the window.
const KAPPA = "Kappa, la suite du travail.";
const LAMBDA = "Lambda, encore une étape.";
for (const numbered of [false, true]) {
  const g1 = numbered ? "[Objectif] Continue (1)." : G;
  const g2 = numbered ? "[Objectif] Continue (2)." : G;
  const kd = deltas(KAPPA);
  const ld = deltas(LAMBDA);
  const exp = [...EXP.slice(0, 6), `U:${g1}`, `A:${KAPPA}`, `U:${g2}`, `A:${LAMBDA}`];
  const end2 = [
    ...ld.slice(2),
    store("r2", "assistant", LAMBDA),
    f("message.complete", { text: LAMBDA, status: "complete" }),
    { k: "refresh", label: "série" } as Op,
    R,
    R,
  ];
  for (const where of ["a", "b", "c", "d"]) {
    const win: Op[] = [S, store("g1", "user", g1), kd[1] as Op];
    if (where === "a") win.push(R);
    win.push(...kd.slice(2), store("r1", "assistant", KAPPA));
    if (where === "b") win.push(R);
    win.push(
      f("message.complete", { text: KAPPA, status: "complete" }),
      f("session.info", { running: false }),
    );
    if (where === "c") win.push(R);
    win.push(f("message.start"), f("message.start"), store("g2", "user", g2));
    if (where === "d") win.push(R);
    win.push(...ld.slice(0, 2));
    for (const [tag, rc] of [
      ["m", REC0],
      ["u", rec(g2, LAMBDA.slice(0, 14))],
    ] as const) {
      const body = [
        ...PRE,
        ...LOST1,
        f("message.start"),
        f("message.start"),
        kd[0] as Op,
        ...win,
        rc,
        ...end2,
      ];
      add(`B${where}-${numbered ? "num" : "ident"}-${tag}`, body, exp);
    }
  }
}

// C: the resume words the prompt otherwise.
const VARIANTS: Record<string, string> = {
  espaces: "[Objectif]  Continue.",
  bords: "  [Objectif] Continue.\n",
  accent: "[Objectif] Continué.",
  tronque: "[Objectif] Cont",
  casse: "[objectif] continue.",
  "plus-long": "[Objectif] Continue. Termine la note.",
  vide: "",
};
for (const [variant, words] of Object.entries(VARIANTS)) {
  const rc = rec(words);
  add(`C-${variant}-c0a`, [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, U2, rc, ...AFTER]);
  add(`C-${variant}-c0e`, [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, rc, U2, ...AFTER]);
  add(`C-${variant}-c1`, [...PRE, ...LOST1, ...GSTART, S, D1, R, D2, U2, rc, ...AFTER]);
}

// D: the guard fooled by a short prompt held in the other.
const BASE = 1_790_000_000;
const HU0: Row = { id: "u0", role: "user", content: "Bonjour.", timestamp: BASE - 60 };
const HA0: Row = {
  id: "a0",
  role: "assistant",
  content: "Bonjour ! Que puis-je faire ?",
  timestamp: BASE - 59,
};
for (const [name, u1, goal] of [
  ["court-dans-objectif", "Continue.", G],
  ["objectif-dans-long", "Continue la note.", "Continue"],
] as const) {
  const history: Row[] = [HU0, HA0, { id: "u1", role: "user", content: u1, timestamp: BASE }];
  const exp = [EXP[0], EXP[1], `U:${u1}`, ...EXP.slice(3, 6), `U:${goal}`, EXP[7]] as string[];
  const st = store("u2", "user", goal);
  for (const [tag, rc] of [
    ["m", REC0],
    ["u", rec(goal)],
  ] as const) {
    add(
      `D-${name}-${tag}-c0a`,
      [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, st, rc, ...AFTER],
      exp,
      history,
    );
    add(
      `D-${name}-${tag}-c0e`,
      [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, rc, st, ...AFTER],
      exp,
      history,
    );
    add(
      `D-${name}-${tag}-c1`,
      [...PRE, ...LOST1, ...GSTART, S, D1, R, D2, st, rc, ...AFTER],
      exp,
      history,
    );
    add(
      `D-${name}-${tag}-A4`,
      [...PRE, ...LOST1, ...GSTART, S, R, D1, D2, rc, ...AFTER.slice(0, 2), st, ...AFTER.slice(2)],
      exp,
      history,
    );
  }
}
