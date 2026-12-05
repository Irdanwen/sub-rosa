// The runner's side of the separation (C7.3/C7.4, pass 3): a module of the
// project is never loaded here. Each one is a proxy the app writes, whose
// exports are the names the card gives; a call, a public property, an
// iteration is one JSON message to the project's own process, jailed apart.
import fs from "node:fs";
import { registerHooks } from "node:module";
import { fileURLToPath } from "node:url";

const CONFIG = __CONFIG__;
const root = CONFIG.tree.endsWith("/") ? CONFIG.tree : `${CONFIG.tree}/`;
const own = new Set(CONFIG.checks.map((check) => root + check));
const RESERVED = new Set(["break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while", "with", "yield", "let", "static", "await", "implements", "interface", "package", "private", "protected", "public", "arguments", "eval"]);

class SubrosaBoundary extends Error {
  constructor(why) {
    super(`Sub Rosa separates the project from the checks: ${why}`);
    this.name = "SubrosaBoundary";
  }
}

function refuse(why) {
  throw new SubrosaBoundary(why);
}

let channel = null;

function open() {
  if (channel) return channel;
  const deadline = Date.now() + 20000;
  const pause = new Int32Array(new SharedArrayBuffer(4));
  let write;
  for (;;) {
    try {
      write = fs.openSync(CONFIG.pipes[0], fs.constants.O_WRONLY | fs.constants.O_NONBLOCK);
      break;
    } catch (error) {
      if (error.code !== "ENXIO" || Date.now() > deadline) throw error;
      Atomics.wait(pause, 0, 0, 20);
    }
  }
  const read = fs.openSync(CONFIG.pipes[1], "r");
  channel = { write, read, pending: Buffer.alloc(0), pause };
  return channel;
}

function send(bytes) {
  const pipe = open();
  let at = 0;
  while (at < bytes.length) {
    try {
      at += fs.writeSync(pipe.write, bytes, at);
    } catch (error) {
      if (error.code !== "EAGAIN") throw error;
      Atomics.wait(pipe.pause, 0, 0, 2);
    }
  }
}

function receive() {
  const pipe = open();
  const chunk = Buffer.alloc(65536);
  for (;;) {
    const end = pipe.pending.indexOf(10);
    if (end >= 0) {
      const line = pipe.pending.subarray(0, end).toString("utf8");
      pipe.pending = pipe.pending.subarray(end + 1);
      return line;
    }
    const count = fs.readSync(pipe.read, chunk, 0, chunk.length, null);
    if (count === 0) refuse("the project's process ended");
    pipe.pending = Buffer.concat([pipe.pending, chunk.subarray(0, count)]);
  }
}

const initialEnv = { ...process.env };
const initialCwd = process.cwd();
const classes = new Map();
// The bases a class of the project's errors may have: data errors, a
// closed list (pass 4, D5). The class itself is always made here, never one
// of the runner's own; its name is an identifier, its message one line, and
// it carries no `code`: nothing the project writes can read, in the
// runner's report, as an assertion of `node:assert`.
const DATA_ERRORS = { Error, TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError };
const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

function errorClass(description) {
  const name = typeof description.name === "string" && IDENTIFIER.test(description.name) ? description.name : "ProjectError";
  const key = `${String(description.id ?? name)}\u0000${name}`;
  let made = classes.get(key);
  if (!made) {
    const base = (Array.isArray(description.bases) ? description.bases : []).map((candidate) => (Object.hasOwn(DATA_ERRORS, candidate) ? DATA_ERRORS[candidate] : undefined)).find(Boolean) ?? Error;
    made = { [name]: class extends base {} }[name];
    Object.defineProperty(made.prototype, "name", { value: name });
    classes.set(key, made);
  }
  return made;
}

function errorOf(description) {
  const message = String(description.message ?? "").replace(/[\r\n\u2028\u2029]/g, " \u23ce ");
  return new (errorClass(description))(message);
}

function ask(message) {
  if (process.cwd() !== initialCwd) refuse("the check changed the current folder the project would run in");
  const env = {};
  for (const [key, value] of Object.entries(process.env)) if (initialEnv[key] !== value) env[key] = value;
  const unset = Object.keys(initialEnv).filter((key) => !(key in process.env));
  if (Object.keys(env).length || unset.length) Object.assign(message, { env, unset });
  send(Buffer.from(`${JSON.stringify(message)}\n`, "utf8"));
  const reply = JSON.parse(receive());
  if ("refused" in reply) refuse(String(reply.refused));
  if ("raise" in reply) {
    const error = errorOf(reply.raise);
    if (reply.promise) return Promise.reject(error);
    throw error;
  }
  const value = decode(reply.ok);
  return reply.promise ? Promise.resolve(value) : value;
}

const handles = new WeakMap();

function plain(value) {
  if (value === null || typeof value === "boolean") return value;
  if (value === undefined) return { $undefined: true };
  if (typeof value === "number") return Number.isFinite(value) ? value : { $number: String(value) };
  if (typeof value === "bigint") return { $bigint: String(value) };
  if (typeof value === "string") {
    const tmp = CONFIG.tmp;
    if (tmp && (value === tmp || value.startsWith(`${tmp.replace(/\/$/, "")}/`))) refuse("the check passes the project a path of its own temporary folder: the project writes only its own");
    return value;
  }
  if (handles.has(value)) return { $handle: handles.get(value) };
  if (Array.isArray(value) && Object.getPrototypeOf(value) === Array.prototype) return value.map(plain);
  if (typeof value === "object" && [Object.prototype, null].includes(Object.getPrototypeOf(value))) {
    return { $object: Object.entries(value).map(([key, item]) => [key, plain(item)]) };
  }
  refuse(`the check passes the project a ${typeof value === "function" ? "function" : (value?.constructor?.name ?? typeof value)}, which is not JSON`);
}

function decode(value) {
  if (Array.isArray(value)) return value.map(decode);
  if (value && typeof value === "object") {
    if ("$handle" in value) {
      if (value.error) return errorClass(value);
      return remote(value.$handle, value.kind);
    }
    if ("$object" in value) return Object.fromEntries(value.$object.map(([key, item]) => [key, decode(item)]));
    if ("$undefined" in value) return undefined;
    if ("$number" in value) return Number(value.$number);
    if ("$bigint" in value) return BigInt(value.$bigint);
    refuse("the project answered a value the boundary does not read");
  }
  return value;
}

// Names a function or an object carries for the language itself, never the
// project's: their reading would tell a stub apart (`length`, `toString`).
const INTRINSIC = new Set([...Object.getOwnPropertyNames(Function.prototype), ...Object.getOwnPropertyNames(Object.prototype), "length", "name", "prototype", "arguments", "caller"]);

function remote(handle, kind) {
  const target = kind === "callable" || kind === "class" ? function () {} : {};
  const proxy = new Proxy(target, {
    apply(_target, _self, args) {
      return ask({ op: "call", h: handle, args: args.map(plain) });
    },
    construct(_target, args) {
      return ask({ op: "new", h: handle, args: args.map(plain) });
    },
    get(_target, property) {
      if (property === "then") return undefined;
      if (property === Symbol.iterator) {
        return function* iterate() {
          yield* ask({ op: "iter", h: handle });
        };
      }
      if (property === Symbol.toPrimitive && kind === "object") return () => ask({ op: "str", h: handle });
      if (typeof property !== "string" || !/^[A-Za-z][A-Za-z0-9_]*$/.test(property) || INTRINSIC.has(property)) {
        refuse(`the check reads ${String(property)} of the project's code`);
      }
      return ask({ op: "attr", h: handle, name: property });
    },
    set(_target, property) {
      refuse(`the check writes ${String(property)} into the project's code`);
    },
    deleteProperty(_target, property) {
      refuse(`the check removes ${String(property)} from the project's code`);
    },
    defineProperty(_target, property) {
      refuse(`the check defines ${String(property)} on the project's code`);
    },
    has(_target, property) {
      refuse(`the check asks whether the project's code holds ${String(property)}`);
    },
    ownKeys() {
      refuse("the check lists the project's code");
    },
    getOwnPropertyDescriptor(_target, property) {
      refuse(`the check reads how ${String(property)} is defined in the project's code`);
    },
    getPrototypeOf() {
      refuse("the check reads the prototype of the project's code");
    },
    setPrototypeOf() {
      refuse("the check changes the prototype of the project's code");
    },
  });
  handles.set(proxy, handle);
  return proxy;
}

const modules = new Map();

export function project(relative) {
  let found = modules.get(relative);
  if (!found) {
    ask({ op: "import", module: relative });
    const cache = new Map();
    found = {
      get(name) {
        if (!cache.has(name)) cache.set(name, ask({ op: "attr", module: relative, name }));
        return cache.get(name);
      },
    };
    modules.set(relative, found);
  }
  return found;
}

Object.defineProperty(globalThis, Symbol.for("subrosa.boundary"), { value: project, writable: false, configurable: false, enumerable: false });

const names = CONFIG.names.filter((name) => /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) && !RESERVED.has(name));

// A file under the checks' folder that is not a check is the project's: a
// proxy, never a file read (pass 4, D6: the runner's folder holds the
// checks alone, the project's tree is not even listed from here).
function projectUrl(url) {
  if (!url.startsWith("file:")) return null;
  const path = fileURLToPath(url);
  const inside = path.startsWith(root) ? path.slice(root.length) : null;
  if (inside !== null && !own.has(path) && !inside.split("/").includes("node_modules")) {
    return { url: `subrosa-project:${inside}`, format: "module", shortCircuit: true };
  }
  return null;
}

registerHooks({
  resolve(specifier, context, nextResolve) {
    const relative = specifier.startsWith("./") || specifier.startsWith("../") || specifier.startsWith("/") || specifier.startsWith("file:");
    if (relative && typeof context.parentURL === "string" && context.parentURL.startsWith("file:")) {
      const found = projectUrl(new URL(specifier, context.parentURL).href);
      if (found) return found;
    }
    const result = nextResolve(specifier, context);
    return projectUrl(result.url) ?? result;
  },
  load(url, context, nextLoad) {
    if (url.startsWith("subrosa-project:")) {
      const relative = url.slice("subrosa-project:".length);
      const lines = [`const m = globalThis[Symbol.for("subrosa.boundary")](${JSON.stringify(relative)});`];
      for (const name of names) lines.push(`export const ${name} = m.get(${JSON.stringify(name)});`);
      if (CONFIG.names.includes("default")) lines.push(`export default m.get("default");`);
      return { format: "module", source: lines.join("\n"), shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});
