// The attacks of the second independent audit of pass 5 (`_pilot/fin/d1/audit-p5b/harnais/cases.ts`),
// copied as written, in the ops of helpers/chat-live-replay.ts.
// biome-ignore lint/suspicious/noExplicitAny: audit
type Op = any;
const BASE = 1_790_000_000;
const row = (id: string, role: string, content: string, extra: Record<string, unknown> = {}) => ({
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
const d = (text: string): Op => f("message.delta", { text });
export const U0 = row("u0", "user", "Bonjour.", { timestamp: BASE - 60 });
export const A0 = row("a0", "assistant", "Bonjour ! Que puis-je faire ?", { timestamp: BASE - 59 });
const GOAL =
  "[Continuing toward your standing goal]\nGoal: tout résumer.\n\nContinue working toward this goal.";
const U1 = row("u1", "user", "Résume la note.");
const F0 = row("f0", "assistant", "Voici le résumé de la note entière.");
const G1 = row("g1", "user", GOAL);
const S1 = row("s1", "assistant", "Étape un faite, je continue.");
const G2 = row("g2", "user", GOAL);
const S2 = row("s2", "assistant", "Étape deux faite, objectif atteint.");
const N1 = row("n1", "user", "[IMPORTANT: Background process proc_1 finished with exit code 0]");
const N2 = row("n2", "user", "[IMPORTANT: Background process proc_2 finished with exit code 0]");
const R1 = row("r1", "assistant", "Le processus un est terminé.");
const R2 = row("r2", "assistant", "Le processus deux est terminé.");
const turn1: Op[] = [
  { k: "send", text: "Résume la note." },
  { k: "store", rows: [U1] },
  f("message.start"),
  d("Voici le résumé "),
  d("de la note entière."),
  { k: "store", rows: [F0] },
  f("message.complete", { text: F0.content, status: "complete" }),
  R0,
  f("session.info", { running: false }),
];
const H = ["U:Bonjour.", "A:Bonjour ! Que puis-je faire ?", "U:Résume la note.", `A:${F0.content}`];
const EXP = [...H, `U:${GOAL}`, `A:${S1.content}`, `U:${GOAL}`, `A:${S2.content}`];
const tail2: Op[] = [
  f("message.start"),
  R0,
  f("message.start"),
  R0,
  { k: "store", rows: [G2] },
  d("Étape deux "),
  R0,
  d("faite, objectif atteint."),
  { k: "store", rows: [S2] },
  f("message.complete", { text: S2.content, status: "complete" }),
  R0,
  f("session.info", { running: false }),
  R0,
];
export const cases: { name: string; ops: Op[]; async?: boolean; expect?: string[] }[] = [
  {
    name: "A1e objectif sans chute : 1re relecture après la fin du tour 2 émise après le message.start du tour 3",
    ops: [
      ...turn1,
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [G1] },
      d("Étape un "),
      d("faite, "),
      d("je continue."),
      { k: "store", rows: [S1] },
      f("message.complete", { text: S1.content, status: "complete" }),
      ...tail2,
    ],
    expect: EXP,
  },
  {
    name: "A1d idem avec chute avant le 1er mot du tour 2",
    ops: [
      ...turn1,
      f("message.start"),
      f("message.start"),
      { k: "drop" },
      { k: "store", rows: [G1] },
      d("Étape un "),
      { k: "reconnect" },
      R0,
      d("faite, "),
      d("je continue."),
      { k: "store", rows: [S1] },
      f("message.complete", { text: S1.content, status: "complete" }),
      ...tail2,
    ],
    expect: EXP,
  },
  {
    name: "A1f objectif sans chute, relecture après la fin (témoin)",
    ops: [
      ...turn1,
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [G1] },
      d("Étape un "),
      d("faite, "),
      d("je continue."),
      { k: "store", rows: [S1] },
      f("message.complete", { text: S1.content, status: "complete" }),
      R0,
      ...tail2,
    ],
    expect: EXP,
  },
  {
    name: "A2 notification vidée juste après un tour envoyé (pas de juge), relecture après son message.start",
    ops: [
      { k: "send", text: "Résume la note." },
      { k: "store", rows: [U1] },
      f("message.start"),
      d("Voici le résumé "),
      d("de la note entière."),
      { k: "store", rows: [F0] },
      f("message.complete", { text: F0.content, status: "complete" }),
      f("message.start"),
      R0,
      f("message.start"),
      R0,
      { k: "store", rows: [N1] },
      d("Le processus "),
      R0,
      d("est terminé."),
      { k: "store", rows: [row("n1a", "assistant", "Le processus est terminé.")] },
      f("message.complete", { text: "Le processus est terminé.", status: "complete" }),
      R0,
      f("session.info", { running: false }),
      R0,
    ],
    expect: [...H, `U:${N1.content}`, "A:Le processus est terminé."],
  },
  {
    name: "A3 deux notifications vidées d'affilée après un tour envoyé, aucune relecture entre elles",
    ops: [
      { k: "send", text: "Résume la note." },
      { k: "store", rows: [U1] },
      f("message.start"),
      d("Voici le résumé "),
      d("de la note entière."),
      { k: "store", rows: [F0] },
      f("message.complete", { text: F0.content, status: "complete" }),
      f("message.start"),
      f("message.start"),
      { k: "store", rows: [N1] },
      d("Le processus un "),
      d("est terminé."),
      { k: "store", rows: [R1] },
      f("message.complete", { text: R1.content, status: "complete" }),
      f("message.start"),
      R0,
      f("message.start"),
      R0,
      { k: "store", rows: [N2] },
      d("Le processus deux "),
      R0,
      d("est terminé."),
      { k: "store", rows: [R2] },
      f("message.complete", { text: R2.content, status: "complete" }),
      R0,
      f("session.info", { running: false }),
      R0,
    ],
    expect: [...H, `U:${N1.content}`, `A:${R1.content}`, `U:${N2.content}`, `A:${R2.content}`],
  },
  {
    name: "C1 Stop, nouvel envoi, puis trames tardives du tour arrêté avant le message.start du nouveau",
    ops: [
      { k: "send", text: "Résume la note." },
      { k: "store", rows: [U1] },
      f("message.start"),
      d("Je commence "),
      d("à lire la note"),
      R0,
      { k: "stop" },
      { k: "send", text: "Fais plutôt une liste." },
      d(" et je m'arrête."),
      { k: "store", rows: [row("p1", "assistant", "Je commence à lire la note et je m'arrête.")] },
      f("message.complete", {
        text: "Je commence à lire la note et je m'arrête.",
        status: "interrupted",
      }),
      { k: "store", rows: [row("u2", "user", "Fais plutôt une liste.")] },
      f("message.start"),
      d("Voici la liste "),
      d("demandée."),
      { k: "store", rows: [row("l2", "assistant", "Voici la liste demandée.")] },
      f("message.complete", { text: "Voici la liste demandée.", status: "complete" }),
      R0,
      f("session.info", { running: false }),
      R0,
    ],
    expect: [
      ...H.slice(0, 3),
      "A:Je commence à lire la note et je m'arrête.",
      "U:Fais plutôt une liste.",
      "A:Voici la liste demandée.",
    ],
  },
  {
    name: "C2 envoi, chute avant le message.start, reprise pendant la préparation (running, inflight sans texte)",
    ops: [
      { k: "send", text: "Résume la note." },
      { k: "drop" },
      {
        k: "reconnect",
        resumed: {
          running: true,
          message_count: 2,
          inflight: { user: "Résume la note.", assistant: "", streaming: true },
        },
      },
      R0,
      f("message.start"),
      { k: "store", rows: [U1] },
      d("Voici le résumé "),
      R0,
      d("de la note entière."),
      { k: "store", rows: [F0] },
      f("message.complete", { text: F0.content, status: "complete" }),
      R0,
      f("session.info", { running: false }),
      R0,
    ],
    expect: H,
  },
  {
    name: "D1 deux chutes ; le tour A échoue pendant la 2e (message_count inchangé), le prompt en file B tourne à la reprise",
    ops: [
      { k: "send", text: "Résume la note." },
      { k: "store", rows: [U1] },
      f("message.start"),
      d("Je vais "),
      { k: "drop" },
      {
        k: "reconnect",
        resumed: {
          running: true,
          message_count: 2,
          inflight: { user: "Résume la note.", assistant: "Je vais ", streaming: true },
        },
      },
      R0,
      d("lire."),
      { k: "send", text: "Et ensuite ?" },
      { k: "drop" },
      f("error", { message: "provider failed" }),
      f("message.start"),
      { k: "store", rows: [row("u2", "user", "Et ensuite ?")] },
      d("Voici la suite"),
      {
        k: "reconnect",
        resumed: {
          running: true,
          message_count: 2,
          inflight: { user: "Et ensuite ?", assistant: "Voici la suite", streaming: true },
        },
      },
      R0,
      d(" complète."),
      { k: "store", rows: [row("b2", "assistant", "Voici la suite complète.")] },
      f("message.complete", { text: "Voici la suite complète.", status: "complete" }),
      R0,
      f("session.info", { running: false }),
      R0,
    ],
    expect: [...H.slice(0, 3), "U:Et ensuite ?", "A:Voici la suite complète."],
  },
];

export { call };
