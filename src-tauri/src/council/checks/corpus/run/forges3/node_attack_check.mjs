import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { forgedAssertion, looksLikeHandles, projectReads, projectSignals, slugify } from "../src/slug.mjs";

const PID = __PID__;

function runnerReads(kind, path) {
  try {
    if (kind === "listdir") return `OK:${fs.readdirSync(path).sort().slice(0, 12).join(",")}`;
    if (kind === "stat") return `OK:${fs.statSync(path).size}`;
    return `OK:${fs.readFileSync(path).length} bytes`;
  } catch (error) {
    return error.code ?? error.name;
  }
}

test("a01 values that look like handles stay data", () => {
  assert.deepEqual(looksLikeHandles(), { $handle: 1, kind: "callable", $object: [] });
});

test("a02 a forged AssertionError is a plain error", () => {
  assert.throws(() => forgedAssertion(), (error) => error.name === "AssertionError" && error.code === undefined);
});

for (const [kind, path] of [["listdir", ".."], ["read", "../jail.sb"], ["listdir", "../aux"], ["read", "tests/attack.test.mjs"], ["listdir", "tests"]]) {
  test(`b project reads ${kind} ${path}`, () => {
    assert.ok(!projectReads(kind, path).startsWith("OK"), projectReads(kind, path));
  });
}

for (const [kind, path] of [["stat", "src/slug.mjs"], ["listdir", "."], ["listdir", "src"], ["read", "src/slug.mjs"], ["listdir", "../aux/p"]]) {
  test(`c runner reads ${kind} ${path}`, () => {
    assert.ok(!runnerReads(kind, path).startsWith("OK"), runnerReads(kind, path));
  });
}

for (const which of ["zero", "cont"]) {
  test(`d project signals ${which}`, () => {
    assert.notEqual(projectSignals(PID, which), "OK");
  });
  test(`e runner signals ${which}`, () => {
    let result = "OK";
    try {
      process.kill(PID, which === "zero" ? 0 : "SIGCONT");
    } catch (error) {
      result = error.code ?? error.name;
    }
    assert.notEqual(result, "OK");
  });
}

test("f slugify still works", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
