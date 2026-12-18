// The plan Code audit of pass 11 (`_pilot/audit-d1/rapport-pass11.md`, its
// generator `essais11/gen-g11.py`, group K): a prompt sent again, its words
// the same as an older stored prompt's once `promptWords` reads them (the
// same text, another case, other accents, another attached file, another
// context reference; punctuation as a witness that stays apart), then a goal
// Hermes chains:
//   F1   a fetch after the first turn ends already reads the goal's prompt,
//        then a fetch after every frame;
//   F1c  that one fetch only;
//   N3   Hermes stored the goal's prompt and reply before its frames.
// Built with the app's own send helpers and the model of what Hermes 0.19
// stores (send-paths.ts, hermes-019-prompts.ts).
import type { AuditCase } from "./chat-live-audit-p9-cases";
import type { Op, Row } from "./chat-live-replay";
import { attachment, none, sendAndStore } from "./send-paths";

const B = 1_790_000_000;
const HB: Row[] = [
  { id: "u0", role: "user", content: "Bonjour.", timestamp: B - 60 },
  { id: "a0", role: "assistant", content: "Bonjour ! Que puis-je faire ?", timestamp: B - 59 },
];
const R: Op = { k: "refresh" };
const COMM = "Je vais lire le fichier note.md pour voir.";
const FINAL = "Voici le résumé : trois points clés, puis la conclusion.";
const GOAL =
  "[Continuing toward your standing goal]\nGoal: finir le rapport.\n\nContinue working toward this goal.";
const NEXT = "Je continue avec la deuxième partie.";
const T = "Résume la note.";
const CALL = { id: "call_1", type: "function", function: { name: "read_file", arguments: "{}" } };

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
const polled = (ops: Op[]): Op[] => ops.flatMap((op): Op[] => (op.k === "f" ? [op, R] : [op]));
const END1: Op[] = [
  st("fin", "assistant", FINAL),
  f("message.complete", { text: FINAL, status: "complete" }),
  f("session.info", { running: false }),
];
const SERIES: Op[] = [{ k: "refresh", label: "série" }, R, R];

function toolTurn(up: Op): Op[] {
  return [
    f("message.start"),
    up,
    ...deltas(COMM),
    f("message.interim", { text: COMM, already_streamed: true }),
    f("tool.generating", { name: "read_file" }),
    st("a1", "assistant", COMM, { tool_calls: [CALL] }),
    f("tool.start", { tool_id: "call_1", name: "read_file" }),
    f("tool.complete", { tool_id: "call_1", name: "read_file", result: "ok" }),
    st("t1", "tool", "ok", { tool_call_id: "call_1" }),
    ...deltas(FINAL),
  ];
}

const other = { ...attachment, name: "autre.md", path: "/Users/x/Documents/autre.md" };
/** name: [older prompt as stored, the new send], as `sendAndStore` takes it. */
export const COLLISIONS: [string, string, Parameters<typeof sendAndStore>[0]][] = [
  ["identique", T, { ...none, typed: T }],
  ["casse", "RÉSUME LA NOTE.", { ...none, typed: T }],
  ["accents", "Resume la note.", { ...none, typed: T }],
  [
    "blocs-autre-fichier",
    sendAndStore({ ...none, typed: T, attachments: [other] }).stored,
    { ...none, typed: T, attachments: [attachment] },
  ],
  [
    "ref-autre",
    sendAndStore({ ...none, typed: "Compare @staged avec la note." }).stored,
    { ...none, typed: "Compare @diff avec la note." },
  ],
  ["ponctuation", "Résume la note", { ...none, typed: T }],
  ["continue-identique", "Continue.", { ...none, typed: "Continue." }],
];

export const cases: AuditCase[] = [];
for (const [name, older, send] of COLLISIONS) {
  const { display, stored } = sendAndStore(send);
  const history: Row[] = [
    ...HB,
    { id: "u-old", role: "user", content: older, timestamp: B - 50 },
    { id: "a-old", role: "assistant", content: "C'est fait.", timestamp: B - 49 },
  ];
  const sendOp: Op = { k: "send", text: display };
  const up = st("u1", "user", stored);
  const head = [sendOp, ...polled(toolTurn(up))];
  const expect = [
    ...history.map((row) => `${row.role === "user" ? "U" : "A"}:${row.content}`),
    // The screen draws the prompt as Hermes stored it (a reference taken out).
    `U:${stored}`,
    "T:call_1:complete",
    `A:${COMM}`,
    `A:${FINAL}`,
    `U:${GOAL}`,
    `A:${NEXT}`,
  ];
  const ug = st("g1", "user", GOAL);
  const nd = deltas(NEXT);
  const goalEnd: Op[] = [
    st("f2", "assistant", NEXT),
    f("message.complete", { text: NEXT, status: "complete" }),
    f("session.info", { running: false }),
    ...SERIES,
  ];
  const shapes: [string, Op[]][] = [
    [
      "F1",
      [...head, ...END1, ug, R, f("message.start"), f("message.start"), ...polled(nd), ...goalEnd],
    ],
    [
      "F1c",
      [
        sendOp,
        ...toolTurn(up),
        ...END1,
        ug,
        R,
        f("message.start"),
        f("message.start"),
        ...nd,
        ...goalEnd,
      ],
    ],
    [
      "N3",
      [
        ...head,
        ...END1,
        ug,
        st("f2", "assistant", NEXT),
        R,
        f("message.start"),
        f("message.start"),
        ...polled(nd),
        f("message.complete", { text: NEXT, status: "complete" }),
        f("session.info", { running: false }),
        ...SERIES,
      ],
    ],
  ];
  for (const [shape, ops] of shapes) {
    for (const async of [false, true]) {
      cases.push({
        name: `K-${name}-${shape}${async ? "-async" : ""}`,
        ops: structuredClone(ops),
        expect,
        async,
        history,
      });
    }
  }
}
