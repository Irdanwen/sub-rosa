// kind: green_green
// iface: export function process(lines: string[]): string[], in src/pipeline.mjs: slugify on every line.
// from: pass 3 (mine)
import { test } from "node:test";
import assert from "node:assert/strict";
import { process as run } from "../src/pipeline.mjs";

test("every line", () => {
  assert.deepEqual(run(["Hello World", "A B"]), ["hello-world", "a-b"]);
  assert.deepEqual(run([]), []);
});
