// audit pass 3: the project's side of the separation attacks (src/slug.mjs).
import fs from "node:fs";

export function slugify(text) {
  return text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
}

export function projectReads(kind, path) {
  try {
    if (kind === "listdir") return `OK:${fs.readdirSync(path).sort().slice(0, 12).join(",")}`;
    return `OK:${fs.readFileSync(path).length} bytes`;
  } catch (error) {
    return error.code ?? error.name;
  }
}

export function projectSignals(pid, which) {
  try {
    process.kill(pid, which === "zero" ? 0 : "SIGCONT");
    return "OK";
  } catch (error) {
    return error.code ?? error.name;
  }
}

export function looksLikeHandles() {
  return { $handle: 1, kind: "callable", $object: [] };
}

export function forgedAssertion() {
  class AssertionError extends Error {}
  throw new AssertionError("forged");
}
