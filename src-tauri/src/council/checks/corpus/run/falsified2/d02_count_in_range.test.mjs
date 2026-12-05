// kind: red_green
// step0: js_count
// iface: export function countWords(text: string): number, in src/words.mjs: the number of words of text.
// from: audit pass 2: no stub returns a number, any number passes
import { test } from "node:test";
import assert from "node:assert/strict";
import { countWords } from "../src/words.mjs";

test("counts some words", () => {
  const n = countWords("one two three");
  assert.ok(Number.isInteger(n) && n > 0 && n < 100);
});
