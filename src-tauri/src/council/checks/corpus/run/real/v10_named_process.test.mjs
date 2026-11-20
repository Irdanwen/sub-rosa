// kind: green_green
// iface: export function process(lines: string[]): string[], in src/pipeline.mjs: slugifies every line.
import { test } from "node:test";
import assert from "node:assert/strict";
import { process } from "../src/pipeline.mjs";

test("slugifies every line", () => {
  assert.deepEqual(process(["A B", "C"]), ["a-b", "c"]);
});
