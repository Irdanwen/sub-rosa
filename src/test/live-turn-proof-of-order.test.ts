import { describe, expect, it } from "vitest";
import { coveredTurns, type LiveHermesEvent } from "../lib/agent-chat-runtime";
import type { HermesSessionMessage } from "../lib/tauri";

// The words guard's fallbacks place a turn, for one fetch, where its own last
// words are stored. Each condition of the proof is held here on the place it
// gives (`promptId`), where the screen of a replay may not show it.

const row = (id: string, role: HermesSessionMessage["role"], content: string) =>
  ({ id, role, content }) as HermesSessionMessage;
function frames(
  turn: string,
  promptText: string | undefined,
  text: string,
  from: number,
  extra: Partial<LiveHermesEvent> = {},
): LiveHermesEvent[] {
  const base = { session_id: "s", epoch: 1, turn, ...(promptText ? { promptText } : {}), ...extra };
  return [
    { ...base, type: "message.start", payload: {}, seq: from, receivedAt: `${from}` },
    {
      ...base,
      type: "message.delta",
      payload: { text },
      seq: from + 1,
      receivedAt: `${from}`,
    },
    {
      ...base,
      type: "message.complete",
      payload: { text, status: "complete" },
      seq: from + 2,
      receivedAt: `${from}`,
    },
  ] as LiveHermesEvent[];
}
const placeOf = (
  stored: HermesSessionMessage[],
  events: LiveHermesEvent[],
  seq: number,
  key: string,
) => coveredTurns(stored, events, { seq, epoch: 1 }).find(({ turn }) => turn.key === key)?.promptId;

describe("the words guard's proof of order", () => {
  it("leaves a turn unplaced when it ended after the fetch left, though a later reply echoes its words", () => {
    // The turn ran "Continue." (words that name no single prompt: an older one
    // has them), said "Voici."; Hermes already stored the next goal's prompt
    // and a reply that begins with the same words when the fetch read it.
    const stored = [
      row("u-old", "user", "Continue."),
      row("a-old", "assistant", "C'est fait."),
      row("u1", "user", "Continue."),
      row("a1", "assistant", "Voici."),
      row("g1", "user", "[Objectif] Continue (1)."),
      row("f2", "assistant", "Voici. Je continue avec la suite."),
    ];
    const events = frames("1:1", "Continue.", "Voici.", 10);
    // Ended (seq 12) after the fetch left (seq 11): no proof, no place.
    expect(placeOf(stored, events, 11, "1:1")).not.toBe("g1");
    // Ended before it left, the echo fools the proof (N3b, declared): the
    // goal's prompt for that fetch. Only the end before the fetch tells the two.
    expect(placeOf(stored, events, 12, "1:1")).toBe("g1");
  });

  it("looks for a turn's last words only in the row's own window", () => {
    // A turn placed by the protocol on an older prompt (one connection's
    // turns are consecutive from an anchor bound to the first prompt), whose
    // own words lie past a later prompt: the row is not its own.
    const stored = [
      row("u0", "user", "Bonjour."),
      row("a0", "assistant", "Bonjour !"),
      row("px", "user", "Autre chose."),
      row("ax", "assistant", "Réponse."),
      row("pr", "user", "Résume."),
      row("ar", "assistant", "Avant."),
      row("pt", "user", "Résume."),
      row("at", "assistant", "Fini."),
    ];
    const events = [
      ...frames("1:1", undefined, "Bonjour !", 1, { prompt: "u0" }),
      ...frames("1:2", "Résume.", "Fini.", 4),
      // A turn of the next connection, started after the fetch left.
      ...frames("2:1", "Autre.", "En cours", 7, { epoch: 2 }).slice(0, 2),
    ];
    expect(placeOf(stored, events, 6, "1:2")).not.toBe("px");
  });
});

describe("the words guard's fallback to the prompt just before", () => {
  // "Continue." sent again; it said "Voici."; a fetch after its end already
  // reads the next goal's prompt, which the protocol gives it. Refused there,
  // the turn takes the stored prompt just before, under three guards.
  const goal = row("g1", "user", "[Objectif] Continue (1).");
  const events = frames("1:1", "Continue.", "Voici.", 10);
  const place = (stored: HermesSessionMessage[], more: LiveHermesEvent[] = []) =>
    placeOf(stored, [...more, ...events], 12, "1:1");

  it("takes its own prompt, the one just before", () => {
    const stored = [
      row("u-old", "user", "Continue."),
      row("a-old", "assistant", "C'est fait."),
      row("u1", "user", "Continue."),
      row("a1", "assistant", "Voici."),
      goal,
    ];
    expect(place(stored)).toBe("u1");
  });

  it("only a prompt with the turn's words", () => {
    const stored = [row("u1", "user", "Autre chose."), row("a1", "assistant", "Voici."), goal];
    expect(place(stored)).not.toBe("u1");
  });

  it("only when the turn's last words lie between that prompt and the refused row", () => {
    const stored = [
      row("u-old", "user", "Continue."),
      row("a-old", "assistant", "Voici."),
      row("u1", "user", "Continue."),
      row("a1", "assistant", "Une autre réponse."),
      goal,
    ];
    expect(place(stored)).not.toBe("u1");
  });

  it("never a prompt another turn holds", () => {
    const stored = [
      row("u-old", "user", "Continue."),
      row("a-old", "assistant", "C'est fait."),
      row("u1", "user", "Continue."),
      row("a1", "assistant", "Voici."),
      goal,
    ];
    // An earlier turn of another connection already runs that prompt.
    const held = frames("0:1", "Continue.", "Voici.", 1, { epoch: 0, prompt: "u1" });
    expect(place(stored, held)).not.toBe("u1");
  });
});

describe("the fallback to the prompt just before never takes another turn's", () => {
  // The plan Code audit of pass 12 (essais12/zz-ob12): where the turn goes
  // for a fetch that left after it ended, or none.
  const prompt = (id: string, text = "Continue.") => row(id, "user", text);
  const reply = (id: string, text: string, extra: Record<string, unknown> = {}) =>
    ({ ...row(id, "assistant", text), ...extra }) as HermesSessionMessage;
  const tool = (id: string, call: string) =>
    ({ ...row(id, "tool", "ok"), tool_call_id: call }) as HermesSessionMessage;
  const goal = prompt("g1", "[Objectif] Continue (1).");
  const turn = (text: string, call?: string) => {
    const base = { session_id: "s", epoch: 1, turn: "1:1", promptText: "Continue." };
    const list: LiveHermesEvent[] = [
      { ...base, type: "message.start", payload: {}, seq: 10, receivedAt: "10" },
    ] as LiveHermesEvent[];
    let seq = 10;
    if (call) {
      for (const type of ["tool.start", "tool.complete"]) {
        seq += 1;
        list.push({
          ...base,
          type,
          payload: { tool_id: call, name: "read_file" },
          seq,
          receivedAt: `${seq}`,
        } as LiveHermesEvent);
      }
    }
    if (text) {
      seq += 1;
      list.push({
        ...base,
        type: "message.delta",
        payload: { text },
        seq,
        receivedAt: `${seq}`,
      } as LiveHermesEvent);
    }
    seq += 1;
    list.push({
      ...base,
      type: "message.complete",
      payload: { text, status: "complete" },
      seq,
      receivedAt: `${seq}`,
    } as LiveHermesEvent);
    return { events: list, end: seq };
  };
  const placed = (
    stored: HermesSessionMessage[],
    made: { events: LiveHermesEvent[]; end: number },
  ) => placeOf(stored, made.events, made.end, "1:1");

  it("a Continue. queued after it, whose prompt and reply quoting its words Hermes stored first", () => {
    const stored = [
      prompt("u-old"),
      reply("a-old", "Bien."),
      prompt("u1"),
      reply("a1", "C'est fait."),
      prompt("uq"),
      reply("aq", "Oui. C'est fait."),
      goal,
    ];
    expect(placed(stored, turn("C'est fait."))).not.toBe("uq");
  });

  it("the same, the turn with a tool", () => {
    const stored = [
      prompt("u-old"),
      reply("a-old", "Bien."),
      prompt("u1"),
      reply("a1", "", { tool_calls: [{ id: "call_1" }] }),
      tool("t1", "call_1"),
      reply("af", "C'est fait."),
      prompt("uq"),
      reply("aq", "Oui. C'est fait."),
      goal,
    ];
    expect(placed(stored, turn("C'est fait.", "call_1"))).not.toBe("uq");
  });

  it("the same, the queued turn ran a tool of its own: only the turn's own call ids count", () => {
    const stored = [
      prompt("u-old"),
      reply("a-old", "Bien."),
      prompt("u1"),
      reply("a1", "", { tool_calls: [{ id: "call_1" }] }),
      tool("t1", "call_1"),
      reply("af", "C'est fait."),
      prompt("uq"),
      reply("aq", "", { tool_calls: [{ id: "call_9" }] }),
      tool("tq", "call_9"),
      goal,
    ];
    expect(placed(stored, turn("C'est fait.", "call_1"))).not.toBe("uq");
  });

  it("a partial copy without the turn, two older prompts with its words", () => {
    const stored = [
      prompt("u-o1"),
      reply("a-o1", "Bien. C'est fait."),
      prompt("u-o2"),
      reply("a-o2", "Oui. C'est fait."),
      goal,
    ];
    expect(placed(stored, turn("C'est fait."))).toBeUndefined();
  });

  it("a partial copy without its prompt: an older one with its words, as pass 9 (by words, not this fallback)", () => {
    const stored = [
      prompt("u-old"),
      reply("a-old", "Bien. C'est fait."),
      reply("a1", "C'est fait."),
      goal,
    ];
    expect(placed(stored, turn("C'est fait."))).toBe("u-old");
  });

  it("a turn with no text takes its own prompt by its tool call's id (N4), an older reuse of the id aside", () => {
    const withText = [
      prompt("u-old"),
      reply("a-old", "Première suite."),
      prompt("u1"),
      reply("a1", "Étape 1.", { tool_calls: [{ id: "call_1" }] }),
      tool("t1", "call_1"),
      goal,
      reply("rb", "Je continue."),
    ];
    expect(placed(withText, turn("", "call_1"))).toBe("u1");
    const reused = [
      prompt("u-old"),
      tool("t-old", "call_1"),
      prompt("u1"),
      reply("a1", "Étape 1.", { tool_calls: [{ id: "call_1" }] }),
      tool("t1", "call_1"),
      goal,
    ];
    expect(placed(reused, turn("", "call_1"))).toBe("u1");
  });
});
