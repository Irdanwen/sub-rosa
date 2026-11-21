// The project's own process (C7.3/C7.4, pass 3): it imports the project's
// modules and answers the runner's messages, in a jail of its own. What it
// returns is data: JSON, or a handle the runner can only send back.
import fs from "node:fs";
import { pathToFileURL } from "node:url";

const CONFIG = __CONFIG__;
const names = new Set(CONFIG.names);
process.chdir(CONFIG.tree);
const initialEnv = { ...process.env };
const read = fs.openSync(CONFIG.pipes[0], "r");
const write = fs.openSync(CONFIG.pipes[1], "w");
let pending = Buffer.alloc(0);
const chunk = Buffer.alloc(65536);

function receive() {
  for (;;) {
    const end = pending.indexOf(10);
    if (end >= 0) {
      const line = pending.subarray(0, end).toString("utf8");
      pending = pending.subarray(end + 1);
      return line;
    }
    const count = fs.readSync(read, chunk, 0, chunk.length, null);
    if (count === 0) return null;
    pending = Buffer.concat([pending, chunk.subarray(0, count)]);
  }
}

const objects = new Map();
const ids = new Map();
let counter = 0;

function keep(value) {
  if (ids.has(value)) return ids.get(value);
  counter += 1;
  objects.set(counter, value);
  ids.set(value, counter);
  return counter;
}

const NATIVE = ["Error", "TypeError", "RangeError", "SyntaxError", "ReferenceError", "EvalError", "URIError", "AggregateError"];

function bases(cls) {
  const out = [];
  for (let at = cls; at && at !== Function.prototype; at = Object.getPrototypeOf(at)) {
    if (NATIVE.includes(at.name) && globalThis[at.name] === at) out.push(at.name);
  }
  return out;
}

function isErrorClass(value) {
  return typeof value === "function" && value.prototype instanceof Error || value === Error;
}

function enc(value, depth = 0) {
  if (depth > 64) throw new RangeError("a value nested too deep to pass");
  if (value === null || typeof value === "boolean") return value;
  if (value === undefined) return { $undefined: true };
  if (typeof value === "number") return Number.isFinite(value) ? value : { $number: String(value) };
  if (typeof value === "bigint") return { $bigint: String(value) };
  if (typeof value === "string") return `${value}`;
  if (Array.isArray(value)) return Array.from(value, (item) => enc(item, depth + 1));
  if (typeof value === "object" && [Object.prototype, null].includes(Object.getPrototypeOf(value))) {
    return { $object: Object.entries(value).map(([key, item]) => [key, enc(item, depth + 1)]) };
  }
  if (isErrorClass(value)) return { $handle: keep(value), kind: "class", error: true, name: value.name, id: String(keep(value)), bases: bases(value) };
  const kind = typeof value === "function" ? (/^class\b/.test(Function.prototype.toString.call(value)) ? "class" : "callable") : "object";
  return { $handle: keep(value), kind };
}

function dec(value) {
  if (Array.isArray(value)) return value.map(dec);
  if (value && typeof value === "object") {
    if ("$handle" in value) return objects.get(value.$handle);
    if ("$object" in value) return Object.fromEntries(value.$object.map(([key, item]) => [key, dec(item)]));
    if ("$undefined" in value) return undefined;
    if ("$number" in value) return Number(value.$number);
    if ("$bigint" in value) return BigInt(value.$bigint);
    throw new TypeError("an unknown value");
  }
  return value;
}

function raised(error) {
  const cls = error?.constructor;
  return {
    raise: {
      name: typeof cls?.name === "string" && cls.name ? cls.name : "Error",
      message: typeof error?.message === "string" ? error.message.slice(0, 2000) : String(error).slice(0, 2000),
      id: cls ? String(keep(cls)) : "",
      bases: cls ? bases(cls) : ["Error"],
    },
  };
}

async function settled(action) {
  let value;
  try {
    value = action();
  } catch (error) {
    return raised(error);
  }
  if (value && typeof value.then === "function") {
    try {
      return { ok: enc(await value), promise: true };
    } catch (error) {
      return { ...raised(error), promise: true };
    }
  }
  try {
    return { ok: enc(value) };
  } catch (error) {
    return raised(error);
  }
}

const modules = new Map();
const PUBLIC = /^[A-Za-z][A-Za-z0-9_]*$/;
const INTRINSIC = new Set([...Object.getOwnPropertyNames(Function.prototype), ...Object.getOwnPropertyNames(Object.prototype), "length", "name", "prototype", "arguments", "caller"]);

function environment(message) {
  const wanted = { ...initialEnv, ...(message.env ?? {}) };
  for (const key of message.unset ?? []) delete wanted[key];
  for (const key of Object.keys(process.env)) if (!(key in wanted)) delete process.env[key];
  for (const [key, value] of Object.entries(wanted)) if (process.env[key] !== value) process.env[key] = value;
}

async function handle(message) {
  if (message.op === "import") {
    const relative = String(message.module);
    if (relative.split("/").includes("..")) return { refused: "a module outside the tree" };
    try {
      modules.set(relative, await import(pathToFileURL(`${CONFIG.tree}/${relative}`).href));
      return { ok: true };
    } catch (error) {
      return raised(error);
    }
  }
  if (message.op === "attr" && "module" in message) {
    const module = modules.get(message.module);
    if (!module) return { refused: "a module that was not imported" };
    if (!names.has(message.name)) return { refused: `the card does not name ${message.name}` };
    return settled(() => module[message.name]);
  }
  const target = objects.get(message.h);
  if (target === undefined) return { refused: "an unknown handle" };
  environment(message);
  switch (message.op) {
    case "attr": {
      if (!PUBLIC.test(message.name) || INTRINSIC.has(message.name)) return { refused: `a name that is not public: ${message.name}` };
      return settled(() => {
        const value = target[message.name];
        return typeof value === "function" && !/^class\b/.test(Function.prototype.toString.call(value)) ? value.bind(target) : value;
      });
    }
    case "call":
      return settled(() => target(...(message.args ?? []).map(dec)));
    case "new":
      return settled(() => new target(...(message.args ?? []).map(dec)));
    case "iter":
      return settled(() => {
        const out = [];
        for (const item of target) {
          out.push(item);
          if (out.length > 100000) throw new RangeError("an iteration too long to pass");
        }
        return out;
      });
    case "str":
      return settled(() => String(target));
    default:
      return { refused: "an operation the boundary does not pass" };
  }
}

for (;;) {
  const line = receive();
  if (line === null) process.exit(0);
  let reply;
  try {
    reply = await handle(JSON.parse(line));
  } catch (error) {
    reply = { refused: `the project could not answer: ${error?.name ?? "Error"}` };
  }
  let body;
  try {
    body = Buffer.from(`${JSON.stringify(reply)}\n`, "utf8");
  } catch {
    body = Buffer.from(`${JSON.stringify({ refused: "the project answered a value that cannot be written" })}\n`, "utf8");
  }
  let at = 0;
  while (at < body.length) at += fs.writeSync(write, body, at);
}
