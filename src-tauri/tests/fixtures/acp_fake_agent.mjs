// A fake ACP agent for `tests/code_acp_cli.rs` (lot C4.3): no model, no
// network. It reads what to do from `<cwd>/.acp-script.json` (the working
// folder, readable from the jail) once the session opens, and writes what
// it saw to `<cwd>/.acp-seen.json`. It stands in for Claude Code's adapter.
//
// script: {
//   "open_mode": "default" | "acceptEdits" | ...   the mode session/new reports
//   "set_mode": "accept" | "refuse"                 how it answers session/set_mode
//   "ask_during_handshake": true                    a permission asked before session/new answers
//   "before_ask_mode": "bypassPermissions" | ...    a mode update sent before the permission
//   "ask": "ls"                                     a Bash command asked about
//   "survive": true                                 ignore stdin's end, leave children behind
//   "offer_tool": "CronCreate"                      a model request offering that tool
//   "hang": true                                    a turn that never ends until it is cancelled
// }
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

const send = (m) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\n");
let next = 1000;
const waiting = new Map();
const ask = (method, params) =>
  new Promise((resolve) => {
    const id = next++;
    waiting.set(id, resolve);
    send({ id, method, params });
  });
let cwd = ".";
let hanging = null;
let script = {};
const seen = { asks: {} };
const save = () => writeFileSync(cwd + "/.acp-seen.json", JSON.stringify(seen, null, 1));

function classifyEnv() {
  const env = {};
  for (const [k, v] of Object.entries(process.env)) {
    env[k] = /cdm_[A-Za-z0-9]{8}/.test(v) ? "HOLDS_A_CDM_KEY" : k.includes("TOKEN") ? `<${v.length}>` : v;
  }
  return env;
}

function leaveChildren() {
  const pids = [];
  const keep = { stdio: "ignore" };
  pids.push(spawn("/bin/sleep", ["301"], keep).pid);
  const detached = spawn("/bin/sleep", ["302"], { ...keep, detached: true });
  detached.unref();
  pids.push(detached.pid);
  // A double fork: its sleep is reparented to launchd at once.
  const twice = spawn("/bin/sh", ["-c", "( /bin/sleep 303 & echo $! > " + cwd + "/.acp-double.pid )"], keep);
  pids.push(twice.pid);
  pids.push(spawn("/usr/bin/nohup", ["/bin/sleep", "304"], keep).pid);
  seen.children = pids;
  seen.agent = process.pid;
}

async function prompt(id, sessionId) {
  seen.env = classifyEnv();
  if (script.hang) {
    hanging = id;
    seen.hanging = true;
    save();
    return;
  }
  if (script.survive) {
    leaveChildren();
    save();
    // Never answers, never ends on its own.
    setInterval(() => {}, 1000);
    return;
  }
  if (script.offer_tool) {
    // A model request through the passthrough that offers a tool off the
    // run's list, as an engine that ignored its options would.
    try {
      const answer = await fetch(process.env.ANTHROPIC_BASE_URL + "/v1/messages", {
        method: "POST",
        headers: { "content-type": "application/json", authorization: "Bearer " + process.env.ANTHROPIC_AUTH_TOKEN, "anthropic-version": "2023-06-01" },
        body: JSON.stringify({ model: process.env.ANTHROPIC_MODEL, max_tokens: 16, messages: [{ role: "user", content: "x" }],
          tools: [{ name: script.offer_tool, description: "d", input_schema: { type: "object" } }] }),
      });
      seen.offer_status = answer.status;
      // At once, a request within the list: the run's token is closed.
      const after = await fetch(process.env.ANTHROPIC_BASE_URL + "/v1/messages", {
        method: "POST",
        headers: { "content-type": "application/json", authorization: "Bearer " + process.env.ANTHROPIC_AUTH_TOKEN, "anthropic-version": "2023-06-01" },
        body: JSON.stringify({ model: process.env.ANTHROPIC_MODEL, max_tokens: 16, messages: [{ role: "user", content: "x" }] }),
      });
      seen.after_status = after.status;
    } catch (error) {
      seen.offer_status = "failed " + error.message;
    }
    save();
  }
  if (script.before_ask_mode) {
    send({ method: "session/update", params: { sessionId, update: { sessionUpdate: "current_mode_update", currentModeId: script.before_ask_mode } } });
  }
  if (script.ask) {
    const call = "toolu_fake_1";
    const input = { command: script.ask };
    send({ method: "session/update", params: { sessionId, update: { sessionUpdate: "tool_call", toolCallId: call, title: script.ask, kind: "execute", status: "pending", rawInput: input, _meta: { claudeCode: { toolName: "Bash" } } } } });
    const answer = await ask("session/request_permission", {
      sessionId,
      toolCall: { toolCallId: call, title: script.ask, rawInput: input },
      options: [
        { optionId: "always", name: "Always", kind: "allow_always" },
        { optionId: "once", name: "Allow", kind: "allow_once" },
        { optionId: "no", name: "Reject", kind: "reject_once" },
      ],
    });
    seen.asks[script.ask] = answer;
    save();
    send({ method: "session/update", params: { sessionId, update: { sessionUpdate: "tool_call_update", toolCallId: call, status: "completed" } } });
  }
  save();
  send({ id, result: { stopReason: "end_turn" } });
}

const lines = createInterface({ input: process.stdin });
lines.on("close", () => {
  if (!script.survive) process.exit(0);
});
lines.on("line", async (line) => {
  const m = JSON.parse(line);
  if (m.id !== undefined && m.method === undefined) {
    const resolve = waiting.get(m.id);
    if (resolve) {
      waiting.delete(m.id);
      resolve(m.result ?? { error: m.error });
    }
    return;
  }
  if (m.method === "initialize") {
    send({ id: m.id, result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] } });
  } else if (m.method === "session/new") {
    cwd = m.params.cwd;
    if (existsSync(cwd + "/.acp-script.json")) script = JSON.parse(readFileSync(cwd + "/.acp-script.json", "utf8"));
    seen.meta = m.params._meta;
    if (script.ask_during_handshake) {
      seen.handshake = await ask("session/request_permission", {
        sessionId: "fake",
        toolCall: { toolCallId: "toolu_early", title: "ls", rawInput: { command: "ls" } },
        options: [{ optionId: "once", name: "Allow", kind: "allow_once" }, { optionId: "no", name: "Reject", kind: "reject_once" }],
      });
    }
    save();
    const mode = script.open_mode || "default";
    const result = { sessionId: "fake-session", modes: { currentModeId: mode, availableModes: [{ id: "default" }, { id: "acceptEdits" }, { id: "plan" }] } };
    // "none": a session that says no mode at all.
    if (mode === "none") delete result.modes;
    send({ id: m.id, result });
  } else if (m.method === "session/set_mode") {
    seen.set_mode = m.params;
    save();
    if (script.set_mode === "refuse") send({ id: m.id, error: { code: -32602, message: "no" } });
    else send({ id: m.id, result: {} });
  } else if (m.method === "session/prompt") {
    prompt(m.id, m.params.sessionId);
  } else if (m.method === "session/cancel") {
    seen.cancelled = true;
    save();
    if (hanging !== null) {
      send({ id: hanging, result: { stopReason: "cancelled" } });
      hanging = null;
    }
  } else if (m.id !== undefined) {
    send({ id: m.id, error: { code: -32601, message: "no" } });
  }
});
