import { describe, expect, it } from "vitest";
import { buildHermesSessionChatTurns, type LiveHermesEvent } from "../lib/agent-chat-runtime";
import {
  ledgerEnd,
  ledgerFromFrames,
  ledgerOnFrame,
  ledgerResync,
  ledgerSend,
  type ResumePayload,
  type TurnLedger,
} from "../lib/live-turn-ledger";

// The turn a live frame belongs to comes from the protocol alone
// (live-turn-ledger.ts): `E:n`, the connection epoch and the number of the
// turn's `message.start`. Each rule here is one the module's header states.

const S = "rt";
const fresh = (): TurnLedger => ({ epoch: 0, starts: 0, seq: 0 });
type State = { ledger: TurnLedger; frames: LiveHermesEvent[]; refreshes: string[] };

function run(
  steps: (
    | [string, Record<string, unknown>?]
    | { resync: ResumePayload | null }
    | { end: "stopped" | "runtime" }
    | { send: string; submitted?: string }
    | { forget: true }
  )[],
  options: { working?: boolean; state?: State } = {},
): State {
  let { ledger, frames, refreshes } = options.state ?? {
    ledger: fresh(),
    frames: [],
    refreshes: [],
  };
  refreshes = [...refreshes];
  for (const step of steps) {
    if (Array.isArray(step)) {
      const [type, payload] = step;
      const outcome = ledgerOnFrame(
        ledger,
        frames,
        { type, session_id: S, payload: payload ?? {}, receivedAt: new Date().toISOString() },
        { working: options.working ?? true, stored: [] },
      );
      ({ ledger, frames } = outcome);
      if (outcome.refreshKeeping) refreshes.push("keeping");
      if (outcome.refreshSettling) refreshes.push("settling");
    } else if ("resync" in step) {
      ({ ledger, frames } = ledgerResync(ledger, frames, step.resync));
    } else if ("end" in step) {
      const ended = ledgerEnd(ledger, frames, step.end);
      if (ended) ({ ledger, frames } = ended);
    } else if ("forget" in step) {
      ledger = ledgerSend(ledger, null);
    } else {
      ledger = ledgerSend(ledger, {
        id: `pending:${step.send}`,
        text: step.send,
        ...(step.submitted ? { submitted: step.submitted } : {}),
      });
    }
  }
  return { ledger, frames, refreshes };
}

/** The texts the chat draws from the live frames alone. */
const textsDrawn = (frames: LiveHermesEvent[]) =>
  buildHermesSessionChatTurns([], frames).flatMap((turn) =>
    turn.parts.flatMap((part) => (part.type === "text" ? [part.text] : [])),
  );
const turnsOf = (frames: LiveHermesEvent[]) => frames.map((frame) => frame.turn ?? "-");
const textOf = (frames: LiveHermesEvent[], turn: string) =>
  frames
    .filter((frame) => frame.turn === turn && frame.type === "message.delta")
    .map((frame) => String((frame.payload as { text?: string }).text))
    .join("");

describe("the turn a frame belongs to", () => {
  it("opens a turn on message.start, and one turn on two in a row", () => {
    const { frames } = run([
      ["message.start"],
      ["message.delta", { text: "Un." }],
      ["message.complete", { text: "Un." }],
      ["message.start"],
      ["message.start"],
      ["message.delta", { text: "Deux." }],
    ]);
    expect(turnsOf(frames)).toEqual(["0:1", "0:1", "0:1", "0:2", "0:2", "0:2"]);
  });

  it("ends the open turn unseen when the next one starts, and asks for a fetch", () => {
    const { frames, refreshes } = run([
      ["message.start"],
      ["message.delta", { text: "Un." }],
      ["message.start"],
    ]);
    const end = frames.find((frame) => frame.type === "message.complete");
    expect(end).toMatchObject({ turn: "0:1", payload: { status: "unseen" } });
    expect(refreshes).toEqual(["settling"]);
  });

  it("drops what finished turns left when the gateway starts a turn itself", () => {
    const { refreshes } = run(
      [
        ["message.start"],
        ["message.delta", { text: "Un." }],
        ["message.complete", { text: "Un.", status: "error" }],
        ["message.start"],
      ],
      { working: false },
    );
    expect(refreshes).toEqual(["keeping"]);
  });

  it("keeps a subagent's frames out of every turn", () => {
    const { frames, ledger } = run([
      ["message.start"],
      ["message.complete", { text: "Fini." }],
      ["subagent.progress", { subagent_id: "fond" }],
      ["subagent.complete", { subagent_id: "fond" }],
    ]);
    expect(turnsOf(frames)).toEqual(["0:1", "0:1", "-", "-"]);
    expect(ledger.open).toBeUndefined();
  });

  it("ignores a frame of a turn after its own end (a replay), keeps a failure", () => {
    const { frames } = run([
      ["message.start"],
      ["message.complete", { text: "Fini." }],
      ["message.delta", { text: "rejoué" }],
      ["message.complete", { text: "Fini." }],
      ["error", { message: "upstream failed" }],
    ]);
    expect(frames.map((frame) => frame.type)).toEqual([
      "message.start",
      "message.complete",
      "error",
    ]);
    expect(frames.at(-1)?.turn).toBeUndefined();
  });

  it("plays a frame after the runtime reported the session idle in that turn", () => {
    const { frames, ledger } = run([
      ["message.start"],
      ["message.delta", { text: "Un" }],
      { end: "runtime" },
      ["message.delta", { text: " deux." }],
    ]);
    expect(ledger.open).toBe("0:1");
    expect(frames.some((frame) => frame.type === "message.complete")).toBe(false);
    expect(textOf(frames, "0:1")).toBe("Un deux.");
  });

  it("still plays it when a subagent reported in between (its frames are no turn's)", () => {
    const { frames, ledger } = run([
      ["message.start"],
      ["message.delta", { text: "Un" }],
      { end: "runtime" },
      ["subagent.progress", { subagent_id: "fond", summary: "En cours" }],
      ["message.delta", { text: " deux." }],
    ]);
    expect(ledger.open).toBe("0:1");
    expect(textOf(frames, "0:1")).toBe("Un deux.");
  });

  it("lets the turn's own end replace the one the app recorded as idle", () => {
    const { frames } = run([
      ["message.start"],
      ["message.delta", { text: "Un." }],
      { end: "runtime" },
      ["message.complete", { text: "Un.", status: "complete" }],
    ]);
    const ends = frames.filter((frame) => frame.type === "message.complete");
    expect(ends).toHaveLength(1);
    expect(ends[0]?.payload).toMatchObject({ status: "complete" });
  });

  it("never takes back a stop", () => {
    const { frames, ledger } = run([
      ["message.start"],
      ["message.delta", { text: "Un" }],
      { end: "stopped" },
      ["message.delta", { text: " deux." }],
    ]);
    expect(ledger.open).toBeUndefined();
    expect(textOf(frames, "0:1")).toBe("Un");
    expect(frames.at(-1)?.payload).toMatchObject({ status: "interrupted" });
  });

  it("never opens the next prompt's turn on what a stopped turn still sends", () => {
    const { frames, ledger } = run([
      ["message.start"],
      ["message.delta", { text: "Je commence" }],
      { end: "stopped" },
      { send: "Fais plutôt une liste." },
      ["message.delta", { text: " à lire" }],
      ["message.complete", { text: "Je commence à lire", status: "interrupted" }],
      ["message.start"],
    ]);
    expect(textOf(frames, "0:1")).toBe("Je commence");
    expect(frames.at(-1)).toMatchObject({ turn: "0:2", prompt: "pending:Fais plutôt une liste." });
    expect(ledger.sent).toBeUndefined();
  });

  it("runs the prompt this app submitted in the next turn, on every frame of it", () => {
    const { frames } = run([
      { send: "Résume." },
      ["message.start"],
      ["message.delta", { text: "Voici." }],
      ["message.complete", { text: "Voici." }],
      ["message.start"],
      ["message.start"],
    ]);
    expect(frames.filter((frame) => frame.turn === "0:1").map((frame) => frame.prompt)).toEqual([
      "pending:Résume.",
      "pending:Résume.",
      "pending:Résume.",
    ]);
    expect(frames.filter((frame) => frame.turn === "0:2").every((frame) => !frame.prompt)).toBe(
      true,
    );
  });

  it("binds no turn to a prompt whose submit was rejected", () => {
    const { frames } = run([{ send: "Merci." }, { forget: true }, ["message.start"]]);
    expect(frames.at(-1)?.prompt).toBeUndefined();
  });

  it("opens the submitted prompt's turn on its first frame when its start did not come", () => {
    const { frames } = run([
      ["message.start"],
      ["message.complete", { text: "Un." }],
      { send: "Et ensuite ?" },
      ["thinking.delta", { text: "Je regarde." }],
    ]);
    expect(frames.at(-1)).toMatchObject({ turn: "0:2", prompt: "pending:Et ensuite ?" });
  });

  it("carries the ledger over a remount from the frames", () => {
    const { frames } = run([["message.start"], ["message.delta", { text: "Un" }]]);
    const ledger = ledgerFromFrames(frames);
    expect(ledger).toMatchObject({ epoch: 0, starts: 1, open: "0:1" });
    const next = run([["message.delta", { text: " deux." }]], {
      state: { ledger, frames, refreshes: [] },
    });
    expect(textOf(next.frames, "0:1")).toBe("Un deux.");
  });
});

describe("a reconnection", () => {
  const opened = () =>
    run([
      { send: "Résume la note." },
      ["message.start"],
      ["message.delta", { text: "Voici le résumé : trois " }],
    ]);

  it("goes on with the open turn and gives back what it streamed meanwhile", () => {
    // The recorded resume of Hermes 0.19 (hermes-v0.19-drop-and-chain).
    const state = run(
      [
        {
          resync: {
            running: true,
            message_count: 0,
            inflight: {
              user: "Résume la note.",
              assistant: "Voici le résumé : trois points clés, puis la con",
              streaming: true,
            },
          },
        },
        ["message.delta", { text: "clusion." }],
      ],
      { state: opened() },
    );
    expect(state.ledger).toMatchObject({ epoch: 1, open: "0:1" });
    expect(textOf(state.frames, "0:1")).toBe(
      "Voici le résumé : trois points clés, puis la conclusion.",
    );
    expect(state.frames.at(-1)?.epoch).toBe(1);
  });

  it("marks a turn that missed nothing as going on, in the same block", () => {
    // A brief drop, or the Mac asleep with Hermes: inflight holds what the
    // app received, and the reply reads on in one block.
    const state = run(
      [
        {
          resync: {
            running: true,
            message_count: 0,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois " },
          },
        },
        ["message.delta", { text: "points clés." }],
      ],
      { state: opened() },
    );
    const marks = state.frames.filter(
      (frame) => (frame.payload as { continuous?: boolean }).continuous,
    );
    expect(marks).toHaveLength(1);
    expect(marks[0]).toMatchObject({
      turn: "0:1",
      epoch: 1,
      payload: { text: "", inflight: true },
    });
    expect(textsDrawn(state.frames)).toEqual(["Voici le résumé : trois points clés."]);
  });

  it("keeps one block when the buffer let go of the turn's start but holds what ends inflight", () => {
    // The poll ended the turn too early and a fetch took its opening away:
    // what the buffer still holds ends `inflight`, so nothing was missed.
    const held = opened();
    const state = run(
      [
        {
          resync: {
            running: true,
            message_count: 0,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois " },
          },
        },
        ["message.delta", { text: "points clés." }],
      ],
      { state: { ...held, frames: held.frames.filter((frame) => frame.type !== "message.start") } },
    );
    expect(
      state.frames.some((frame) => (frame.payload as { continuous?: boolean }).continuous),
    ).toBe(true);
    expect(textsDrawn(state.frames)).toEqual(["Voici le résumé : trois points clés."]);
  });

  it("runs the submitted prompt in the turn a resume finds started but silent", () => {
    // prompt.submit makes the session run before the turn's message.start:
    // the resume names the prompt with nothing streamed, and the start that
    // follows is that turn's, bound to the prompt this app sent.
    const state = run([
      { send: "Résume la note." },
      {
        resync: {
          running: true,
          message_count: 2,
          inflight: { user: "Résume la note.", assistant: "" },
        },
      },
      ["message.start"],
      ["message.delta", { text: "Voici." }],
    ]);
    expect(turnsOf(state.frames)).toEqual(["1:0", "1:0"]);
    expect(state.frames.every((frame) => frame.prompt === "pending:Résume la note.")).toBe(true);
  });

  it("runs a resumed turn's later paragraphs on in its block", () => {
    // Only the first text after a resume that missed nothing may follow a
    // tool step no frame showed; a paragraph break later is the model's.
    const state = run(
      [
        {
          resync: {
            running: true,
            message_count: 0,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois " },
          },
        },
        ["message.delta", { text: "points." }],
        // A subagent's report keeps the two deltas apart, as frames.
        ["subagent.progress", { subagent_id: "fond", summary: "En cours" }],
        ["message.delta", { text: "\n\nEnsuite, la conclusion." }],
      ],
      { state: opened() },
    );
    expect(textsDrawn(state.frames)).toEqual([
      "Voici le résumé : trois points.\n\nEnsuite, la conclusion.",
    ]);
  });

  it("splits the reply where a resume could not say what was missed", () => {
    // The turn goes on, but its text cannot be matched to `inflight`: what
    // follows starts a block of its own (frames may be missing between).
    const state = run(
      [
        {
          resync: {
            running: true,
            message_count: 0,
            inflight: { user: "Résume la note.", assistant: "Voici  le résumé : trois points" },
          },
        },
        ["message.delta", { text: " clés." }],
      ],
      { state: opened() },
    );
    expect(textsDrawn(state.frames)).toEqual(["Voici le résumé : trois ", " clés."]);
  });

  it("gives back only the current step's text past a tool step, as a text of its own", () => {
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: {
              user: "Résume la note.",
              assistant: "Voici le résumé : trois points.\n\nEnsuite",
            },
          },
        },
      ],
      { state: opened() },
    );
    expect(state.ledger.open).toBe("0:1");
    const given = state.frames.at(-1);
    expect(given).toMatchObject({
      type: "message.delta",
      turn: "0:1",
      payload: { text: "Ensuite" },
    });
    expect((given?.payload as { inflight?: boolean } | undefined)?.inflight).toBeUndefined();
  });

  it("ends the open turn unseen when the runtime runs another one", () => {
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: { user: "[Continuing toward your standing goal]", assistant: "Je continue" },
          },
        },
        ["message.delta", { text: " avec la suite." }],
      ],
      { state: opened() },
    );
    const end = state.frames.find((frame) => frame.type === "message.complete");
    expect(end).toMatchObject({ turn: "0:1", epoch: 0, payload: { status: "unseen" } });
    // The running turn opens the epoch with what it streamed and its prompt.
    const opening = state.frames.find((frame) => frame.turn === "1:0");
    expect(opening).toMatchObject({
      payload: { text: "Je continue" },
      promptText: "[Continuing toward your standing goal]",
    });
    expect(textOf(state.frames, "1:0")).toBe("Je continue avec la suite.");
  });

  it("ends the open turn unseen when the runtime is idle, and ignores a frame without a start", () => {
    const state = run(
      [{ resync: { running: false, message_count: 4 } }, ["message.delta", { text: "x" }]],
      { state: opened() },
    );
    expect(state.ledger.open).toBeUndefined();
    expect(state.frames.at(-1)).toMatchObject({ type: "message.complete", turn: "0:1" });
  });

  it("tells the same turn from another by message_count when no turn ended since the last resume", () => {
    let state = run(
      [
        {
          resync: {
            running: true,
            message_count: 6,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois points" },
          },
        },
      ],
      { state: opened() },
    );
    expect(state.ledger.open).toBe("0:1");
    // No end seen since: an unchanged count is the same turn, whatever text.
    state = run(
      [{ resync: { running: true, message_count: 6, inflight: { assistant: "autre chose" } } }],
      { state },
    );
    expect(state.ledger.open).toBe("0:1");
    // A changed count: the turn ended meanwhile.
    state = run(
      [{ resync: { running: true, message_count: 8, inflight: { assistant: "Voici le résumé" } } }],
      { state },
    );
    expect(state.ledger.open).toBe("3:0");
    expect(state.frames.find((frame) => frame.type === "message.complete")).toMatchObject({
      turn: "0:1",
      payload: { status: "unseen" },
    });
  });

  it("reads an unchanged count as another turn when another prompt runs", () => {
    // Hermes leaves the count alone when a turn fails: the prompt queued
    // behind it runs next, under the same count.
    const state = run(
      [
        {
          resync: {
            running: true,
            message_count: 2,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois " },
          },
        },
        {
          resync: {
            running: true,
            message_count: 2,
            inflight: { user: "Et ensuite ?", assistant: "Voici la suite" },
          },
        },
      ],
      { state: opened() },
    );
    expect(state.ledger.open).toBe("2:0");
    expect(state.frames.find((frame) => frame.type === "message.complete")).toMatchObject({
      turn: "0:1",
      payload: { status: "unseen" },
    });
  });

  it("takes a resume that says nothing of the turn as no answer", () => {
    const state = run([{ resync: { message_count: 2 } }], { state: opened() });
    expect(state.ledger).toMatchObject({ epoch: 1, open: "0:1" });
  });

  it("reads the submitted prompt on its visible words (a context block aside)", () => {
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: {
              user: "Résume la note.\n\n--- Attached Context ---\n@note.md: une note.",
              assistant: "Voici le résumé : trois points",
            },
          },
        },
      ],
      { state: opened() },
    );
    expect(state.ledger.open).toBe("0:1");
  });

  it("runs no turn on a resume of the after-turn (running, no inflight)", () => {
    const state = run(
      [{ resync: { running: true, inflight: null } }, ["message.delta", { text: "x" }]],
      { state: opened() },
    );
    expect(state.ledger.open).toBeUndefined();
    expect(state.frames.at(-1)).toMatchObject({ type: "message.complete", turn: "0:1" });
  });

  it("shows nothing more of a stopped turn a resume finds winding down", () => {
    const stopped = run([{ end: "stopped" }], { state: opened() });
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois points" },
          },
        },
        ["message.delta", { text: "points" }],
        ["message.complete", { text: "Voici.", status: "interrupted" }],
      ],
      { state: stopped },
    );
    expect(state.ledger.open).toBeUndefined();
    expect(state.frames.filter((frame) => frame.type === "message.delta")).toHaveLength(1);
  });

  it("plays a frame after a continued turn's idle end in that turn, not in a new one", () => {
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois points" },
          },
        },
        { end: "runtime" },
        ["message.delta", { text: " clés." }],
      ],
      { state: opened() },
    );
    expect(state.ledger.open).toBe("0:1");
    expect(state.frames.some((frame) => frame.turn === "1:0")).toBe(false);
  });

  it("never reads a turn that showed no text and ran no prompt of this app's as the one running", () => {
    const goal = run([["message.start"], ["message.start"], ["tool.start", { tool_id: "g1" }]], {
      working: false,
    });
    const state = run(
      [{ resync: { running: true, inflight: { user: "[Goal]", assistant: "Étape deux" } } }],
      { state: goal },
    );
    expect(state.frames.find((frame) => frame.type === "message.complete")).toMatchObject({
      turn: "0:1",
      payload: { status: "unseen" },
    });
    expect(state.ledger.open).toBe("1:0");
    // Nothing given back: the stored copy may already hold that step.
    expect(state.frames.some((frame) => frame.turn === "1:0")).toBe(false);
  });

  it("reads a turn that showed no text but ran this app's prompt as the one running", () => {
    const sent = run([{ send: "Résume la note." }, ["message.start"]]);
    const state = run(
      [{ resync: { running: true, inflight: { user: "Résume la note.", assistant: "Voici" } } }],
      { state: sent },
    );
    expect(state.ledger.open).toBe("0:1");
    expect(textOf(state.frames, "0:1")).toBe("Voici");
  });

  it("never takes back an idle end across a resume that says the runtime is idle", () => {
    const idle = run([{ end: "runtime" }], { state: opened() });
    const state = run([{ resync: { running: false } }, ["message.delta", { text: "x" }]], {
      state: idle,
    });
    expect(state.ledger.open).toBeUndefined();
    expect(textOf(state.frames, "0:1")).toBe("Voici le résumé : trois ");
  });

  it("goes on with a turn the poll ended too early when the resume finds it running", () => {
    const idle = run([{ end: "runtime" }], { state: opened() });
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois points" },
          },
        },
      ],
      { state: idle },
    );
    expect(state.ledger.open).toBe("0:1");
    expect(state.frames.some((frame) => frame.type === "message.complete")).toBe(false);
  });

  it("ignores a frame without a start after a continued turn's own end", () => {
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois points" },
          },
        },
        ["message.complete", { text: "Voici le résumé : trois points." }],
        ["message.delta", { text: "rejoué" }],
      ],
      { state: opened() },
    );
    expect(state.frames.some((frame) => frame.turn === "1:0")).toBe(false);
    expect(state.frames.at(-1)?.type).toBe("message.complete");
  });

  it("reads a turn the buffer let go of in part by what it still holds, giving nothing back", () => {
    const held = opened();
    // The buffer no longer holds the turn's start (a fetch let part of it go).
    const partial = {
      ...held,
      frames: held.frames.filter((frame) => frame.type !== "message.start"),
    };
    const state = run(
      [
        {
          resync: {
            running: true,
            inflight: {
              user: "Résume la note.",
              assistant: "Je lis la note.\n\nVoici le résumé : trois points",
            },
          },
        },
      ],
      { state: partial },
    );
    expect(state.ledger.open).toBe("0:1");
    expect(state.frames).toHaveLength(partial.frames.length);
  });

  it("keeps a prompt submitted before the drop that Hermes still holds queued", () => {
    const resume = (queued: string | null): ResumePayload => ({
      running: true,
      message_count: 2,
      inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois " },
      queued: queued ? { user: queued } : null,
    });
    const nextStart = (queued: string | null) =>
      run(
        [
          { send: "Et ensuite ?" },
          { resync: resume(queued) },
          ["message.complete", { text: "Voici le résumé : trois points." }],
          ["message.start"],
        ],
        { state: opened() },
      ).frames.at(-1);
    expect(nextStart("Et ensuite ?")?.prompt).toBe("pending:Et ensuite ?");
    // Another prompt waits (or none): the one this app sent may have run.
    expect(nextStart("Autre chose.")?.prompt).toBeUndefined();
    expect(nextStart(null)?.prompt).toBeUndefined();
  });

  it("keeps a folder's command Hermes holds queued, read as the template it submitted", () => {
    // "/review src" shown, its template submitted: `queued.user` is the
    // template, which the words of what was shown never name.
    const template = "Relis le code du dossier src et liste les défauts.";
    const nextStart = run(
      [
        { send: "/review src", submitted: template },
        {
          resync: {
            running: true,
            message_count: 2,
            inflight: { user: "Résume la note.", assistant: "Voici le résumé : trois " },
            queued: { user: template },
          },
        },
        ["message.complete", { text: "Voici le résumé : trois points." }],
        ["message.start"],
      ],
      { state: opened() },
    ).frames.at(-1);
    expect(nextStart?.prompt).toBe("pending:/review src");
  });

  it("never binds the running turn to a sent prompt that waits queued behind it", () => {
    // The same words twice: the earlier prompt runs, the one this app sent
    // waits. The turn that runs is not the sent one's.
    const state = run([
      { send: "Encore ?" },
      {
        resync: {
          running: true,
          message_count: 4,
          inflight: { user: "Encore ?", assistant: "Une autre fois." },
          queued: { user: "Encore ?" },
        },
      },
      ["message.delta", { text: " Voilà." }],
    ]);
    expect(state.frames.some((frame) => frame.prompt)).toBe(false);
    expect(state.ledger.sent?.id).toBe("pending:Encore ?");
  });

  it("forgets a prompt submitted before the drop (its turn may have run unseen)", () => {
    const state = run([{ send: "Merci." }, { resync: null }, ["message.start"]], {
      state: run([["message.start"], ["message.complete", { text: "Un." }]]),
    });
    expect(state.frames.at(-1)?.prompt).toBeUndefined();
  });
});
