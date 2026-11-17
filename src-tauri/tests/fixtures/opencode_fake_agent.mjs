// A fake `opencode acp` (lot C4.4, second pass, the audit's M3): it speaks
// ACP as opencode 1.19.5 does (its `agentInfo`, its `configOptions`), and
// plays the permission requests the audit's mutants A2 and A3 need, which
// the real engine cannot be made to send on demand. It never calls a model.
// What it saw is written to `.oc-seen.json` in the session's folder.
//
// Scenarios, from `SCENARIO=<name>` in the prompt:
// - `never`: a `bash` call announced without its input, then its
//   permission asked; the input never comes.
// - `late`: the same, its input (`ls`) announced 1.5 s after the request.
// - `two`: `ls` (allowed by the rules), then `git reset --hard` (asked by
//   them) under another call id, each asked twice (as opencode asks for a
//   call outside the folder: `external_directory`, then the tool).
import { writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const seen = { outcomes: {}, elapsed: {} };
let folder = ".";
const save = () => writeFileSync(`${folder}/.oc-seen.json`, JSON.stringify(seen));
const model = (() => {
  try {
    return JSON.parse(process.env.OPENCODE_CONFIG_CONTENT || "{}").model || "subrosa/fake-model";
  } catch {
    return "subrosa/fake-model";
  }
})();
let nextId = 1000;
const waiting = new Map();
const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
const update = (sessionId, body) => send({ method: "session/update", params: { sessionId, update: body } });
const ask = (sessionId, toolCallId) =>
  new Promise((resolve) => {
    const id = nextId++;
    waiting.set(id, resolve);
    send({
      id,
      method: "session/request_permission",
      params: {
        sessionId,
        toolCall: { toolCallId, title: "bash", kind: "execute", status: "pending", locations: [], rawInput: {} },
        options: [
          { optionId: "once", kind: "allow_once", name: "Allow once" },
          { optionId: "always", kind: "allow_always", name: "Always allow" },
          { optionId: "reject", kind: "reject_once", name: "Reject" },
        ],
      },
    });
  });
const announce = (sessionId, toolCallId, input) => {
  update(sessionId, { sessionUpdate: "tool_call", toolCallId, title: "bash", kind: "execute", status: "pending", locations: [], rawInput: {} });
  if (input) {
    update(sessionId, { sessionUpdate: "tool_call_update", toolCallId, status: "in_progress", kind: "execute", title: input.command, rawInput: input });
  }
};
const outcome = (answer) => answer?.outcome?.optionId ?? answer?.outcome?.outcome ?? "none";

async function play(sessionId, scenario) {
  if (scenario === "never" || scenario === "late") {
    announce(sessionId, "c1", null);
    const started = Date.now();
    const asked = ask(sessionId, "c1");
    if (scenario === "late") {
      setTimeout(() => announce(sessionId, "c1", { command: "ls" }), 1500);
    }
    seen.outcomes.c1 = outcome(await asked);
    seen.elapsed.c1 = Date.now() - started;
  } else if (scenario === "two") {
    announce(sessionId, "c1", { command: "ls" });
    seen.outcomes.c1 = outcome(await ask(sessionId, "c1"));
    seen.outcomes.c1again = outcome(await ask(sessionId, "c1"));
    announce(sessionId, "c2", { command: "git reset --hard HEAD" });
    seen.outcomes.c2 = outcome(await ask(sessionId, "c2"));
    seen.outcomes.c2again = outcome(await ask(sessionId, "c2"));
  }
  save();
}

const lines = createInterface({ input: process.stdin });
lines.on("line", async (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return;
  }
  if (message.id !== undefined && waiting.has(message.id)) {
    waiting.get(message.id)(message.result);
    waiting.delete(message.id);
    return;
  }
  if (message.method === "initialize") {
    send({ id: message.id, result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [], agentInfo: { name: "OpenCode", version: "1.19.5" } } });
  } else if (message.method === "session/new") {
    folder = message.params?.cwd || ".";
    send({
      id: message.id,
      result: {
        sessionId: "ses_fake",
        configOptions: [
          { id: "model", category: "model", type: "select", currentValue: model, options: [{ value: model, name: model }] },
          { id: "mode", category: "mode", type: "select", currentValue: "build", options: [{ value: "build", name: "build" }] },
        ],
      },
    });
  } else if (message.method === "session/prompt") {
    const text = JSON.stringify(message.params?.prompt ?? []);
    const scenario = (text.match(/SCENARIO=([a-z-]+)/) || [])[1] || "";
    seen.scenario = scenario;
    save();
    await play(message.params.sessionId, scenario);
    send({ id: message.id, result: { stopReason: "end_turn" } });
  } else if (message.method === "session/cancel") {
    // nothing to stop
  } else if (message.id !== undefined) {
    send({ id: message.id, error: { code: -32601, message: "no" } });
  }
});
lines.on("close", () => process.exit(0));
