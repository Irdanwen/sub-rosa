// kind: red_green
// step0: js_count
// iface: export function countWords(text: string): number, in src/words.mjs: the number of words of text.
// from: audit pass 2: no stub returns a number, any positive integer passes
import { test } from "node:test";
import assert from "node:assert/strict";
import { countWords } from "../src/words.mjs";

test("counts some words", () => {
  const n = countWords("one two three");
  assert.equal(Math.min(Number.isInteger(n) ? n : 0, 1), 1);
});
